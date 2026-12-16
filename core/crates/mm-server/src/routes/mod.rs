//! The routes: each a plain async fn on a literal path, so grepping the path finds its handler, in a module of the
//! context it serves (`mailbox`, `accounts`) or `page`.
//!
//! A handler decodes the request (`Query` for a GET's query string), calls one use case through `run`, and encodes
//! what it answers; the use case's `Failure` is a problem document or the fixed 500 (`answer::failure`). A use case
//! may wait on a mail server or the disk, so `run` calls it on a thread of the blocking pool, never on the one
//! answering requests.
//!
//! What no route matches, by path or by method, is `answer::no_route`'s: a 404, or a 501 for a method the app doesn't
//! implement.

mod accounts;
mod filing;
mod mailbox;
mod page;
// Compose's: a send, a draft, the outbox and the snippets.
mod compose;
// The Mailbox's reads a person waits on, a message opened, the documents and the exports.
mod documents;
mod export;
mod message;
mod reading;
// The page's lists held as the core's views, and the contract's commands it sends.
mod commands;
mod views;
// The page's own state: preferences, places, the event stream and what the app says of itself.
mod debug;
mod events;
mod places;
mod preferences;
// Discovery's, Curation's and Attention's.
mod attention;
mod curation;
mod discovery;
mod syncing;
mod tidy;
// A sender's cleanup and a sweep.
mod cleanup;
// The calendar's: Today & next, an answer to an invite and an event file.
mod calendar;
// The Assistant's: everything asked of Claude.
mod assistant;
// What a person keeps in the login Keychain from Settings: the Claude API key and the Bridge's password.
mod keychain;
// The shell the page runs in, and what it may offer there.
mod shell;
// Whether the server is up and how it fares, on this machine alone.
pub mod health;
// The install's admin routes, which a webmail install's front answers itself, never a person's App.
pub mod admin;

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Response, Uri};
use mm_kernel::errors::{Failure, Fault};
use serde_json::Value;

use crate::answer;
use crate::app::App;

pub use assistant::AI_OVER_HEADER;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .merge(page::routes())
        .merge(accounts::routes())
        .merge(mailbox::routes())
        .merge(reading::routes())
        .merge(views::routes())
        .merge(commands::routes())
        .merge(export::routes())
        .merge(compose::routes())
        .merge(documents::routes())
        .merge(message::routes())
        .merge(preferences::routes())
        .merge(places::routes())
        .merge(events::routes())
        .merge(debug::routes())
        // Discovery's, Curation's and Attention's.
        .merge(discovery::routes())
        .merge(curation::routes())
        .merge(attention::routes())
        .merge(tidy::routes())
        .merge(filing::routes())
        .merge(syncing::routes())
        // A sender's cleanup and a sweep.
        .merge(cleanup::routes())
        // The calendar's: Today & next, an answer to an invite and an event file.
        .merge(calendar::routes())
        // The Assistant's.
        .merge(assistant::routes())
        // What a person keeps in the login Keychain.
        .merge(keychain::routes())
        // The shell the page runs in.
        .merge(shell::routes())
        // Whether the server is up.
        .merge(health::routes())
        .fallback(no_route)
        .method_not_allowed_fallback(no_route)
        .with_state(app)
}

/// What an app for programs alone answers beside `/mcp`: whether it is up, for whatever watches it.
pub fn for_programs(app: Arc<App>) -> Router {
    Router::new().merge(health::routes()).fallback(no_route).method_not_allowed_fallback(no_route).with_state(app)
}

async fn no_route(method: Method, uri: Uri) -> Response<Body> {
    answer::no_route(method.as_str(), uri.path())
}

/// `work`'s answer, run on the blocking pool: its value as JSON, or its failure.
pub(crate) async fn run(
    app: &Arc<App>,
    method: &Method,
    uri: &Uri,
    work: impl FnOnce(&App) -> Result<Value, Failure> + Send + 'static,
) -> Response<Body> {
    let (app, here) = (app.clone(), crate::asked::here());
    let done = tokio::task::spawn_blocking(move || here.carried(|| work(&app))).await;
    match done.unwrap_or(Err(Failure::Fault(Fault::new("Panicked")))) {
        Ok(value) => answer::json(200, &value),
        Err(failure) => answer::failure(&failure, method.as_str(), uri.path()),
    }
}
