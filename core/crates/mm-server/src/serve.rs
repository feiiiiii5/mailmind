//! The server: HTTP/1.1 on 127.0.0.1 only, each request through the perimeter, then a route.
//!
//! The perimeter runs on every request before any route and before a body is read, on the path as sent, never as
//! decoded: `/%61pi/folders` is no part of the API, and no route takes it for `/api/folders`. An answer, a refusal
//! included, carries the headers the perimeter adds, and no Server or Date header: it says what its route gave it.
//!
//! One path has a door of its own before all of that, where it is on: `/mcp`, for a program with a token (`mcp_door`).

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, Response, Uri};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use mm_kernel::log::{self, Field};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tower_service::Service;

use crate::answer;
use crate::app::{App, Mode};
use crate::front::Front;
use crate::mcp_door;
use crate::perimeter;
use crate::process_stats;

const TAG: &str = "http";

/// The requests being answered now: what a stop, or a test's `settle`, waits for.
#[derive(Debug, Default)]
pub struct Work {
    running: Mutex<usize>,
    idle: Condvar,
}

/// One request being answered, until it drops.
pub(crate) struct Running<'a>(&'a Work);

impl Work {
    pub(crate) fn start(&self) -> Running<'_> {
        if let Ok(mut running) = self.running.lock() {
            *running += 1;
        }
        Running(self)
    }

    /// Run `job` on a thread of its own, counted as a request being answered until it ends: work a request sets
    /// going and answers before it is done (`/api/refresh`'s sync), which a stop and `settle` wait for too.
    pub fn spawn(self: &Arc<Self>, job: impl FnOnce() + Send + 'static) {
        if let Ok(mut running) = self.running.lock() {
            *running += 1;
        }
        let work = self.clone();
        std::thread::spawn(move || {
            let _running = Running(&work);
            job();
        });
    }

    /// Wait until nothing is being answered, for at most `timeout`; how many requests still are.
    pub fn settle(&self, timeout: Duration) -> usize {
        let deadline = Instant::now() + timeout;
        let Ok(mut running) = self.running.lock() else { return 0 };
        while *running > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            running = match self.idle.wait_timeout(running, left) {
                Ok((running, _)) => running,
                Err(_) => return 0,
            };
        }
        *running
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if let Ok(mut running) = self.0.running.lock() {
            *running -= 1;
            if *running == 0 {
                self.0.idle.notify_all();
            }
        }
    }
}

/// The most a POST to `path` may carry, in bytes, judged by its Content-Length before the body is read: 38 MB where
/// mail and its attachments go up (compose's `MAX_SEND_POST`), 1 MB everywhere else. Any other method carries none.
pub fn body_cap(method: &Method, path: &str) -> u64 {
    match (method, path) {
        (&Method::POST, "/api/send" | "/api/draft") => 38 << 20,
        (&Method::POST, _) => 1 << 20,
        _ => 0,
    }
}

/// The request's path as its request line sent it: for an absolute-form target, the whole of it before the query.
pub(crate) fn path_as_sent(uri: &Uri) -> String {
    if uri.scheme().is_none() && uri.authority().is_none() {
        return uri.path().to_owned();
    }
    let whole = uri.to_string();
    whole.split_once('?').map_or(whole.clone(), |(path, _)| path.to_owned())
}

/// What a request is checked against: the server it must name (its Host, and its Origin), and the CSRF token a POST
/// must carry and the page it opens is given. The App's own (`App::own`, `App::csrf`) for the page on 127.0.0.1; a
/// session's once someone has signed in by a public name.
#[derive(Clone, Copy, Debug)]
pub struct Guard<'a> {
    pub own: &'a perimeter::Own,
    pub csrf: &'a str,
}

/// One request's answer: the perimeter's refusal, a 401 by the public name, or the route's answer, with the
/// perimeter's headers added. The
/// accept loop calls it with each request a connection reads, and an in-process caller (`mm-host`) with one of its
/// own making, so both pass the same perimeter and the same routes. It guards with the App's own Host and token, and
/// signs no one in, so a request by the public name is refused.
pub async fn answer(app: &App, routes: Router, request: Request<Body>) -> Response<Body> {
    let guard = Guard { own: &app.own, csrf: &app.csrf };
    answered(app, routes, request, guard, false).await
}

/// One request's answer, checked against `guard` rather than the App's own: what a session layer calls for someone
/// it has signed in, with their session's token. The route reads the guard's token from the request (`Token`).
pub async fn answer_with(app: &App, routes: Router, request: Request<Body>, guard: Guard<'_>) -> Response<Body> {
    answered(app, routes, request, guard, true).await
}

async fn answered(
    app: &App,
    routes: Router,
    mut request: Request<Body>,
    guard: Guard<'_>,
    signed_in: bool,
) -> Response<Body> {
    let _running = app.work.start();
    let method = request.method().clone();
    let path = path_as_sent(request.uri());
    let headers = request.headers();
    let by_public_name = guard.own.by_public_name(headers);
    let refusal = if method == Method::GET || method == Method::HEAD {
        perimeter::refuse_get(&path, headers, guard.own)
    } else {
        perimeter::refuse_post(&path, headers, guard.own, guard.csrf, body_cap(&method, &path))
    };
    // The health check answers on this machine alone, signed in or not.
    let refusal = refusal.or_else(|| {
        (path == crate::routes::health::PATH)
            .then(|| crate::routes::health::refuse_public_name(headers, guard.own))
            .flatten()
    });
    let origin_form = request.uri().scheme().is_none() && request.uri().authority().is_none();
    let mut response = match refusal {
        Some(refusal) => {
            answer::problem_document(refusal.status, &crate::problem::blank(refusal.status, refusal.error))
        }
        // By the public name a request must come from someone signed in: without a session layer it fails closed,
        // whatever it asks for.
        None if by_public_name && !signed_in => {
            answer::problem_document(401, &crate::problem::blank(401, "sign in first"))
        }
        // Only GET and POST have routes, and only a path that starts with `/` can match one.
        None if !(method == Method::GET || method == Method::POST) || !origin_form => {
            answer::no_route(method.as_str(), &path)
        }
        None => {
            // Someone is here: a request past the perimeter, for the cost governor's presence gate.
            app.assistant.touched(&path);
            request.extensions_mut().insert(perimeter::Token(guard.csrf.to_owned()));
            let mut routes = routes;
            match crate::asked::within(method.as_str(), &path, routes.call(request)).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        }
    };
    perimeter::add_answer_headers(response.headers_mut(), &path, by_public_name);
    response
}

/// What a server answers with: one App, the page's on this machine and the Mac app's; or the people a webmail
/// install serves, each with an App of their own, through the front that signs them in (`front`).
#[derive(Clone, Debug)]
pub enum Serving {
    One(Arc<App>),
    People(Arc<Front>),
}

impl From<Arc<App>> for Serving {
    fn from(app: Arc<App>) -> Serving {
        Serving::One(app)
    }
}

impl From<Arc<Front>> for Serving {
    fn from(front: Arc<Front>) -> Serving {
        Serving::People(front)
    }
}

/// A listening socket on 127.0.0.1 and the app it serves.
#[derive(Debug)]
pub struct Server {
    listener: TcpListener,
}

impl Server {
    /// Listen on 127.0.0.1:`port`, any free port for 0.
    pub async fn bind(port: u16) -> std::io::Result<Server> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await?;
        Ok(Server { listener })
    }

    pub fn port(&self) -> std::io::Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }

    /// Answer every connection with `serving` (an App, or the people an install serves) until `stop` says true; then
    /// wait up to `grace` for the requests being answered. People mode checks each signed-in person is still there
    /// meanwhile (`Front::watch`). Either says what the process holds in the log every so often (`process_stats`).
    pub async fn run(self, serving: impl Into<Serving>, mut stop: watch::Receiver<bool>, grace: Duration) {
        match serving.into() {
            Serving::One(app) => {
                let routes = match app.mode {
                    Mode::Programs => crate::routes::for_programs(app.clone()),
                    Mode::Desktop | Mode::Person => crate::routes::router(app.clone()),
                };
                let answering = app.clone();
                let accepting = tokio::spawn(accept(self.listener, app.port, move |request| {
                    let (app, routes) = (answering.clone(), routes.clone());
                    async move {
                        // A program reading mail over MCP, where that is on, has a door of its own.
                        match &app.mcp {
                            Some(mcp) if path_as_sent(request.uri()) == mcp_door::PATH => {
                                mcp_door::answer(&app, mcp, request).await
                            }
                            _ => answer(&app, routes, request).await,
                        }
                    }
                }));
                let logging = process_stats::keep_logging(app.outside.clone(), process_stats::EVERY, || 1);
                let _ = stop.wait_for(|stopped| *stopped).await;
                accepting.abort();
                logging.abort();
                let work = app.work.clone();
                let _ = tokio::task::spawn_blocking(move || work.settle(grace)).await;
            }
            Serving::People(front) => {
                let answering = front.clone();
                let accepting = tokio::spawn(accept(self.listener, front.own().port, move |request| {
                    let front = answering.clone();
                    async move { front.answer(request).await }
                }));
                let watching = front.watch(crate::front::LIVENESS_EVERY);
                let counted = front.people().clone();
                let logging = process_stats::keep_logging(front.outside().clone(), process_stats::EVERY, move || {
                    counted.opened().len()
                });
                let _ = stop.wait_for(|stopped| *stopped).await;
                accepting.abort();
                watching.abort();
                logging.abort();
                let people = front.people().clone();
                let _ = tokio::task::spawn_blocking(move || people.settle(grace)).await;
            }
        }
    }
}

/// Each connection, answered on a task of its own by `answering`.
async fn accept<F, Answered>(listener: TcpListener, port: u16, answering: F)
where
    F: Fn(Request<Body>) -> Answered + Clone + Send + Sync + 'static,
    Answered: Future<Output = Response<Body>> + Send + 'static,
{
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(e) => {
                let port = port.to_string();
                log::warning(
                    TAG,
                    "a connection on %(port)s wasn't accepted",
                    &[(Field::Port, &port)],
                    Some(io_class(&e)),
                );
                // Out of descriptors, say: give the connections being answered a moment to end.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let answering = answering.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request: Request<Incoming>| {
                let answered = answering(request.map(Body::new));
                async move { Ok::<_, Infallible>(answered.await) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .auto_date_header(false)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

fn io_class(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::ConnectionAborted => "ConnectionAborted",
        std::io::ErrorKind::ConnectionReset => "ConnectionReset",
        _ => "OSError",
    }
}
