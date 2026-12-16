//! `mailmind-server mcp serve`: the engine alone, for the programs that read mail over MCP while no app is open. It brings
//! mail in by itself, answers those programs and whatever watches it, has no page and none of its routes, and asks a mail
//! server for no change.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use mm_kernel::errors::READ_ONLY;
use mm_kernel::seams::Secret;
use mm_mcp::consumers::New;
use mm_server::Server;
use mm_server::app::Mode;
use mm_server::mcp_command::serves;
use mm_server::workers::Workers;
use serde_json::{Value, json};
use stand_in::{ADA, Imap, note, until};

/// A request and its answer's status and body.
fn ask(port: u16, line: &str, headers: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    let long = body.len();
    let sent = format!("{line} HTTP/1.1\r\nHost: 127.0.0.1:1\r\nContent-Length: {long}\r\nConnection: close\r\n");
    stream.write_all(format!("{sent}{headers}\r\n{body}").as_bytes()).unwrap();
    let mut got = String::new();
    stream.read_to_string(&mut got).unwrap();
    let (head, body) = got.split_once("\r\n\r\n").unwrap();
    (head.split(' ').nth(1).unwrap().parse().unwrap(), body.to_owned())
}

fn new_mail(port: u16) -> Value {
    let headers =
        "Authorization: Bearer watcher\r\nContent-Type: application/json\r\nMCP-Protocol-Version: 2025-11-25\r\n";
    let params = json!({"name": "new_mail", "arguments": {"since": "2026-01-01"}});
    let asked = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}).to_string();
    let (status, body) = ask(port, "POST /mcp", headers, &asked);
    assert_eq!(status, 200, "{body}");
    serde_json::from_str::<Value>(&body).unwrap()["result"]["structuredContent"].clone()
}

#[test]
fn it_syncs_by_itself_answers_programs_alone_and_changes_nothing() {
    let imap = Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1))]);
    imap.add(ADA, "Trash", [(1, note(2))]);
    // MAILMIND_MCP isn't asked, this being what the mode is for; and it only ever reads, a full profile or not.
    let world = stand_in::world_in(Mode::Programs, imap, &[ADA], &[("MAILMIND_PROFILE", "full")]);
    let token = Secret::new("watcher".to_owned());
    let accounts = [ADA.to_owned()];
    let watcher = New { id: "c1", name: "watcher", token: &token, accounts: &accounts, trash: true, created: "now" };
    world.app.mcp.as_ref().unwrap().consumers.add(&watcher).unwrap();

    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let server = runtime.block_on(Server::bind(0)).unwrap();
    let port = server.port().unwrap();
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let serving = runtime.spawn(server.run(world.app.clone(), stopped, Duration::from_secs(1)));
    let workers = Workers::for_programs(&world.app, 1800);
    until(|| new_mail(port)["messages"].as_array().unwrap().len() == 2);
    let told = new_mail(port);
    assert!(told["accounts"][0]["inbox_synced_at"].is_string() && told["accounts"][0]["trash_synced_at"].is_string());

    let mut jobs = world.app.jobs.names();
    jobs.sort_unstable();
    assert_eq!(jobs, ["backfill", "forget", "kept", "older-mail", "reconcile", "retry", "sync"]);

    for path in ["/", "/all", "/api/folders", "/api/shell", "/assets/index.js", "/p/abc", "/favicon.ico"] {
        assert_eq!(ask(port, &format!("GET {path}"), "Sec-Fetch-Site: same-origin\r\n", "").0, 404, "{path}");
    }
    let page = format!(
        "Sec-Fetch-Site: same-origin\r\nOrigin: http://127.0.0.1:1\r\nX-CSRF-Token: {}\r\n",
        world.app.csrf.as_str()
    );
    assert_eq!(ask(port, "POST /api/refresh", &page, "{}").0, 404, "even one the page could send");
    let (status, health) = ask(port, "GET /healthz", "", "");
    assert_eq!((status, &serde_json::from_str::<Value>(&health).unwrap()["ok"]), (200, &json!(true)));

    // What comes while it runs is brought in with nobody asking.
    world.imap.add(ADA, "INBOX", [(2, note(3))]);
    world.app.jobs.kick("sync");
    until(|| new_mail(port)["messages"].as_array().unwrap().len() == 3);

    let seen = world.app.commands.accept_flags(1, &[("seen", true)], None);
    assert_eq!(seen.err(), Some(READ_ONLY), "and whatever asks inside the process is refused");

    stop.send(true).unwrap();
    runtime.block_on(serving).unwrap();
    workers.stop();
    let asked = world.imap.since(0, ADA);
    assert!(asked.iter().any(|command| command.starts_with("EXAMINE")));
    let reads = ["LOGIN", "LOGOUT", "NOOP", "IDLE", "DONE", "LIST", "STATUS", "EXAMINE", "UID SEARCH", "UID FETCH"];
    let other: Vec<_> = asked.iter().filter(|c| !reads.iter().any(|read| c.starts_with(read))).collect();
    assert!(other.is_empty(), "only these ask for no change: {other:?}");
    assert!(!asked.iter().any(|c| c.contains("BODY[")), "nothing is marked read: {asked:?}");
}

#[test]
fn it_is_asked_for_by_its_own_words_and_a_port() {
    let words = |words: &[&str]| serves(&words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>(), 8721);
    assert_eq!((words(&["serve"]), words(&["serve", "9000"])), (Some(8721), Some(9000)));
    for not_it in [&[][..], &["list"], &["serve", "x"], &["serve", "70000"], &["serve", "1", "2"], &["add", "serve"]] {
        assert_eq!(words(not_it), None, "{not_it:?}");
    }
}
