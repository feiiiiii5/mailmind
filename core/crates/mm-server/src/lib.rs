//! The server: MailMind's HTTP API and its page, on the core's use cases.
//!
//! A request passes the perimeter (`perimeter`) before any route runs, and every answer carries its headers. A route
//! (`routes`) decodes the request, calls one use case of a context crate, and encodes what it answers: it holds no
//! SQL and no rules of its own. `app` binds the use cases to their adapters, `serve` is the accept loop, and
//! `environment` is the one place the environment is read.
//!
//! The app holds no test hooks. What a test must control comes in through `Seams`: the clock, the Keychain,
//! `Outside`, asked before a file is opened or a host reached, the sanitizer a body's HTML goes through, the
//! nameservers a domain's mail servers are asked of, and the time the IMAP gates' yields and waits count on.
//! `mailmind-server` passes the real ones (`real::seams`); the test launcher (`mm-served`) passes a frozen clock, a
//! Keychain of its own, a tripwire and a sanitizer it can take away. The one exception is `asked`, the names each route
//! reads of a request, recorded only in mm-served's build (the `asked` feature) and nothing in `mailmind-server`'s.

pub mod answer;
pub mod app;
pub mod asked;
pub mod body;
// The calendar's use cases, bound.
pub mod calendar_wiring;
// A sender's cleanup, its unsubscribe and a sweep, bound.
pub mod cleanup_wiring;
mod command_wiring;
pub mod environment;
pub mod events;
// The webmail's front: sign-in through Stalwart, a session on every request, and each person's App behind it.
pub mod front;
// A webmail person's tokens for their mailbox: refreshed one at a time, the rotated refresh token sealed before use.
pub mod gates;
pub mod install_tokens;
// A webmail install's own settings, which its admin sets: each person's AI limit, how long a removed person is kept.
pub mod install_config;
pub mod json;
// Where the log goes: standard error, and mailmind.log in the data folder.
pub mod logging;
pub mod page;
// The limits the page holds a person to, as `just gen-api` writes them for it.
pub mod page_limits;
pub mod perimeter;
pub mod problem;
// What the process holds, as Linux says it: its memory, its threads and its open files.
pub mod process_stats;
pub mod query;
pub mod reading;
pub mod real;
pub mod routes;
pub mod serve;
// The page's lists held as the core's views, a window at a time.
pub mod views;
// The people a webmail install serves, each in a folder and an App of their own; and what each App may touch.
pub mod people;
pub mod person_outside;
// The people kept in step with the install's directory: as it starts and nightly, doing nothing on a listing in doubt.
pub mod reconcile;
// Webmail sign-in sessions, in memory, and the rate limits on them and on the sign-in.
pub mod sessions;
mod sync_wiring;
mod wiring;
// Discovery's, Curation's and Attention's use cases bound.
pub mod bound;
// What the contexts ask of the Mailbox's filing and say happened, and the background work.
mod filing_wiring;
mod heard;
pub mod workers;
// The login Keychain, through /usr/bin/security; and the accounts' changes and their test login.
mod account_wiring;
#[cfg(target_os = "ios")]
mod ios_keychain;
pub mod login_keychain;
// The install's secrets sealed with its key, on a server with no Keychain (a webmail install).
pub mod sealed_keychain;
// `mailmind-server seal`: an install's secrets sealed from standard input.
pub mod seal_command;
// A domain's mail servers, asked of a nameserver.
pub mod mail_hosts;
// The model servers running on this Mac, asked for their models.
pub mod local_ai;
// 1Password, through its CLI: an account's password or the Claude API key, read once a process.
pub mod one_password;
// A PDF's first pages drawn for its preview, in a child process held to its memory and time.
pub mod pdf_pages;
// Compose's use cases bound: the sends, the drafts and the outbox that delivers them, and the outbox's worker.
pub mod compose_wiring;
mod outbox_worker;

// The database's key, and the database made if there is none, at the version this server reads; and `db
// check-upgrade`, what an upgrade would do to it.
mod database_version;
pub mod db_command;
// Every session's login, which a login its server refused waits out.
#[cfg(any(target_os = "macos", target_os = "android"))]
mod gentlemail;
#[cfg(any(target_os = "macos", target_os = "android"))]
mod gentlemail_session;
mod login_wiring;
// IDLE's workers bound: the accounts, their sessions, and their news syncing those accounts.
mod idle_wiring;
// Each account's connection kept between the jobs on its gate.
pub mod kept_wiring;
// A person's filters, as a sync stores new mail.
mod arrival_wiring;

// The Assistant's use cases bound: the language model for the key in force, the cost governor and every AI call.
pub mod assistant_wiring;

// The assistant's background work and Tidy's run, each a round the workers schedule.
pub mod background;
// A plan a bulk command's preview froze, carried out through the Mailbox's filing and Attention's snoozing.
mod plan_wiring;

// Folders beyond the Inbox warmed as a sync round ends, and the body backfill, bound.
mod backfill_wiring;

// MailMind as an MCP server: its tools bound, the door a program on this machine reads them by, and `mailmind-server
// mcp`, which says who may.
pub mod mcp_command;
pub mod mcp_door;
pub mod mcp_wiring;

pub use app::{App, Seams};
pub use database_version::{FailureKind, NotStarted, on_the_command_line};
pub use serve::{Server, Serving, Work};
