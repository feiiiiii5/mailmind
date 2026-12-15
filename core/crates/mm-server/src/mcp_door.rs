//! `/mcp`: the door another program on this machine reads the mail by, with a token of its own.
//!
//! It is the server's own, not a route: `Server::run` asks it before the perimeter, and only for an App of a person's
//! own machine with MAILMIND_MCP on. The Mac app's process and a webmail install never reach it, and with it off the
//! path is one no route answers. What the perimeter asks of a request it asks here too, but for the page's CSRF token
//! and Origin, which a program has none of. In their place is the consumer's bearer token, which no other page in the
//! browser knows, and which a form or a no-cors request couldn't send.
//!
//! A request is refused on its headers before its body is read, in this order: its size, the names it calls this server
//! by and where it comes from, its method, its token and its type.

use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, header};
use mm_kernel::errors::Fault;
use mm_kernel::log;
use mm_kernel::seams::Secret;
use mm_mcp::consumers::Consumer;
use mm_mcp::protocol::{Headers, Reply};

use crate::app::App;
use crate::mcp_wiring::Mcp;
use crate::{answer, perimeter, problem};

const TAG: &str = "mcp";
/// The path, as a request line must write it.
pub const PATH: &str = "/mcp";
/// The most a request's body may hold: 1 MB.
const BODY_MOST: usize = 1 << 20;
/// How long a body may take to come, and a request may wait for its turn.
const WAIT: Duration = Duration::from_secs(10);

/// Why a request isn't answered: its status, and a header that goes with it.
struct Refused(u16, &'static str, Option<(HeaderName, &'static str)>);

impl From<perimeter::Refusal> for Refused {
    fn from(refusal: perimeter::Refusal) -> Refused {
        Refused(refusal.status, refusal.error, None)
    }
}

/// Something here failed, which the log says and the answer doesn't.
fn failed(fault: Fault) -> Refused {
    log::error(TAG, "a program's request failed", &[], Some(fault.class));
    Refused(500, "request failed", None)
}

/// Answer a request to `PATH`.
pub(crate) async fn answer(app: &App, mcp: &Mcp, request: Request<Body>) -> Response<Body> {
    let _running = app.work.start();
    let mut response = match answered(app, mcp, request).await {
        Ok(Reply { status, body: Some(body) }) => answer::json(status, &body),
        Ok(Reply { status, body: None }) => {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::from_u16(status).unwrap_or_default();
            response
        }
        Err(Refused(status, said, with)) => {
            let mut response = answer::problem_document(status, &problem::blank(status, said));
            if let Some((name, value)) = with {
                response.headers_mut().insert(name, HeaderValue::from_static(value));
            }
            response
        }
    };
    perimeter::add_answer_headers(response.headers_mut(), PATH, false);
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn answered(app: &App, mcp: &Mcp, request: Request<Body>) -> Result<Reply, Refused> {
    let (head, body) = request.into_parts();
    let headers = &head.headers;
    let refusal =
        perimeter::refuse_body(headers, BODY_MOST as u64).or_else(|| perimeter::refuse_get(PATH, headers, &app.own));
    if let Some(refusal) = refusal {
        return Err(refusal.into());
    }
    if app.own.by_public_name(headers) {
        return Err(Refused(403, "programs read mail on this machine alone", None));
    }
    if head.method != Method::POST {
        return Err(Refused(405, "only POST is answered here", Some((header::ALLOW, "POST"))));
    }
    let turn = tokio::time::timeout(WAIT, mcp.room.clone().acquire_owned()).await;
    let Ok(Ok(turn)) = turn else { return Err(Refused(503, "too many requests at once: ask again", None)) };
    let consumer = admitted(mcp, headers).await?;
    let typed = headers.get(header::CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or_default();
    if !typed.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("application/json") {
        return Err(Refused(415, "the body must be application/json", None));
    }
    let body = match tokio::time::timeout(WAIT, to_bytes(body, BODY_MOST)).await {
        Ok(Ok(body)) => body,
        // The connection went, or it was longer than it may be without saying so.
        Ok(Err(_)) => return Err(Refused(413, "the body is too large, or didn't all come", None)),
        Err(_) => return Err(Refused(408, "the body took too long to come", None)),
    };
    let protocol = mcp.protocol.clone();
    let reply = tokio::task::spawn_blocking(move || {
        // Held until the work ends, even where its client has gone.
        let _turn = turn;
        let said = |name: &str| head.headers.get(name).and_then(|value| value.to_str().ok());
        let headers =
            Headers { version: said("mcp-protocol-version"), method: said("mcp-method"), name: said("mcp-name") };
        protocol.answer(&consumer, headers, &body)
    });
    reply.await.map_err(|_| failed(Fault::new("Panicked")))
}

/// The consumer whose token the request carries.
async fn admitted(mcp: &Mcp, headers: &HeaderMap) -> Result<Consumer, Refused> {
    let unknown = |said| Refused(401, said, Some((header::WWW_AUTHENTICATE, "Bearer realm=\"mailmind\"")));
    let token = bearer(headers).ok_or_else(|| unknown("a token is needed: mailmind-server mcp add gives one"))?;
    let consumers = mcp.consumers.clone();
    let found = tokio::task::spawn_blocking(move || consumers.with_token(token.expose())).await;
    found.unwrap_or(Err(Fault::new("Panicked"))).map_err(failed)?.ok_or_else(|| {
        log::warning(TAG, "a request was refused: no program has the token it gave", &[], None);
        unknown("the token isn't one in use")
    })
}

fn bearer(headers: &HeaderMap) -> Option<Secret> {
    let given = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = given.split_once(' ')?;
    let token = token.trim();
    (scheme.eq_ignore_ascii_case("bearer") && !token.is_empty()).then(|| Secret::new(token.to_owned()))
}
