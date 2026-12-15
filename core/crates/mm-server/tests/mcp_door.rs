//! `/mcp` over a socket, as another program meets it, against a mail server that writes down what it is asked: who is
//! let in and what each refusal says, that a token opens its own accounts alone, that reading changes nothing on the
//! server, and that mail deleted before MailMind ever saw it is told where its Trash is asked for. And that with the
//! variable unset, or from the Mac app's process, there is no such path.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::Request;
use mm_kernel::seams::Secret;
use mm_mailbox::gates::{Priority, Wait};
use mm_mcp::consumers::New;
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, Settings};
use mm_server::perimeter::{Own, PublicName};
use mm_server::{App, Seams, Server, routes, serve};
use serde_json::{Value, json};
use stand_in::{ADA, BEA, Imap, Loopback, World, note, with_pdf};

const TOKEN: &str = "a-token-of-the-watchers-own";
const ON: [(&str, &str); 1] = [("MAILMIND_MCP", "1")];

/// `app` served on a port of its own, until this drops. Its Host is the one the app was made for.
struct Door {
    port: u16,
    host: String,
    _runtime: tokio::runtime::Runtime,
}

fn serve_app(app: &Arc<App>) -> Door {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let server = runtime.block_on(Server::bind(0)).unwrap();
    let port = server.port().unwrap();
    let (stop, stopped) = tokio::sync::watch::channel(false);
    runtime.spawn(server.run(app.clone(), stopped, Duration::from_secs(1)));
    std::mem::forget(stop);
    Door { port, host: format!("127.0.0.1:{}", app.own.port), _runtime: runtime }
}

struct Answer {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn has(&self, header: &str) -> bool {
        self.head.lines().any(|line| line.eq_ignore_ascii_case(header))
    }
}

impl Door {
    /// A request, its headers as given and no others but its body's length, unless `length` says not to send that.
    fn ask(&self, line: &str, headers: &[(&str, &str)], body: &[u8]) -> Answer {
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut sent = format!("{line} HTTP/1.1\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
        for (name, value) in headers {
            sent.push_str(&format!("{name}: {value}\r\n"));
        }
        sent.push_str("\r\n");
        stream.write_all(sent.as_bytes()).unwrap();
        let _ = stream.write_all(body);
        let mut got = Vec::new();
        let _ = stream.read_to_end(&mut got);
        let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8(got[..end].to_vec()).unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        Answer { status, head, body: got[end + 4..].to_vec() }
    }

    /// A POST that would be let in, with `change` made to its headers: a name given None is left out.
    fn post(&self, change: &[(&str, Option<&str>)], body: &Value) -> Answer {
        let bearer = format!("Bearer {TOKEN}");
        let mut headers = vec![
            ("Host", self.host.as_str()),
            ("Authorization", bearer.as_str()),
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
            ("MCP-Protocol-Version", "2025-11-25"),
        ];
        for (name, value) in change {
            headers.retain(|(given, _)| given != name);
            headers.extend(value.map(|value| (*name, value)));
        }
        self.ask("POST /mcp", &headers, body.to_string().as_bytes())
    }

    fn call(&self, tool: &str, arguments: Value) -> Result<Value, String> {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = self.post(&[], &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}));
        assert_eq!(answer.status, 200, "{}", String::from_utf8_lossy(&answer.body));
        let result = answer.json()["result"].clone();
        if result["isError"] == json!(true) {
            return Err(result["content"][0]["text"].as_str().unwrap().to_owned());
        }
        Ok(result["structuredContent"].clone())
    }
}

fn ping() -> Value {
    json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})
}

fn admit(app: &App, accounts: &[&str], trash: bool) {
    let accounts: Vec<String> = accounts.iter().map(|one| (*one).to_owned()).collect();
    let token = Secret::new(TOKEN.to_owned());
    let new = New { id: "c1", name: "watcher", token: &token, accounts: &accounts, trash, created: "now" };
    app.mcp.as_ref().unwrap().consumers.add(&new).unwrap();
}

/// Ada's and Bea's mail, synced, in an app that answers MCP.
fn world() -> World {
    let imap = Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1)), (2, with_pdf(2, "The plans are here.", 400))]);
    imap.add(ADA, "Trash", []);
    imap.add(BEA, "INBOX", [(1, with_pdf(7, "Bea's own.", 400))]);
    let world = stand_in::world(imap, &[ADA, BEA], &ON);
    world.app.syncing.sync_guarded(None);
    world
}

fn numbers(answer: &Value) -> Vec<i64> {
    answer["messages"].as_array().unwrap().iter().map(|one| one["message"].as_i64().unwrap()).collect()
}

fn subjects(answer: &Value) -> Vec<&str> {
    answer["messages"].as_array().unwrap().iter().map(|one| one["untrusted"]["subject"].as_str().unwrap()).collect()
}

#[test]
fn a_program_is_let_in_by_its_token_from_this_machine_and_no_other_way() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let ok = door.post(&[], &ping());
    assert_eq!((ok.status, &ok.json()["result"]), (200, &json!({})));
    assert!(ok.has("cache-control: no-store") && ok.has("x-content-type-options: nosniff"), "{}", ok.head);
    assert_eq!(door.post(&[("Authorization", Some(&format!("bearer  {TOKEN}")))], &ping()).status, 200);

    for token in [None, Some("Bearer "), Some("Bearer another"), Some("Basic YTpi"), Some(TOKEN)] {
        let refused = door.post(&[("Authorization", token)], &ping());
        assert_eq!(refused.status, 401, "{token:?}");
        assert!(refused.has("www-authenticate: Bearer realm=\"mailmind\""), "{}", refused.head);
        assert!(refused.has("cache-control: no-store"));
    }
    // What another page in the browser could send, token or not.
    for (name, value) in
        [("Host", "rebound.example.test"), ("Origin", "https://evil.example.test"), ("Sec-Fetch-Site", "cross-site")]
    {
        assert_eq!(door.post(&[(name, Some(value))], &ping()).status, 403, "{name}");
    }
    assert_eq!(door.post(&[("Content-Type", Some("text/plain"))], &ping()).status, 415);
    assert_eq!(door.post(&[("Content-Type", None)], &ping()).status, 415);
    assert_eq!(door.post(&[("Content-Type", Some("application/json; charset=utf-8"))], &ping()).status, 200);
    for method in ["GET", "DELETE", "OPTIONS", "PUT"] {
        let refused = door.ask(&format!("{method} /mcp"), &[("Host", &door.host)], b"");
        assert_eq!((refused.status, refused.has("allow: POST")), (405, true), "{method}");
    }
    let told = door.post(&[], &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    assert_eq!((told.status, told.body.len()), (202, 0));
}

#[test]
fn a_body_past_its_most_is_refused_whether_or_not_it_says_its_length() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let long = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {"x": "y".repeat(1 << 20)}});
    assert_eq!(door.post(&[], &long).status, 413);
    let mut stream = TcpStream::connect(("127.0.0.1", door.port)).unwrap();
    let head = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        door.host
    );
    stream.write_all(head.as_bytes()).unwrap();
    let chunk = format!("10000\r\n{}\r\n", "y".repeat(0x10000));
    for _ in 0..20 {
        if stream.write_all(chunk.as_bytes()).is_err() {
            break;
        }
    }
    let mut got = [0u8; 12];
    stream.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"HTTP/1.1 413");
}

#[test]
fn with_the_variable_unset_there_is_no_such_path() {
    let imap = Imap::start();
    imap.add(ADA, "INBOX", [(1, note(1))]);
    for more in [&[][..], &[("MAILMIND_MCP", "0")], &[("MAILMIND_MCP", "maybe")]] {
        let world = stand_in::world(imap.clone(), &[ADA], more);
        assert!(world.app.mcp.is_none());
        let door = serve_app(&world.app);
        let get = door.ask("GET /mcp", &[("Host", &door.host)], b"");
        assert_eq!((get.status, get.body.as_slice()), (404, &b"not found"[..]));
        assert_eq!(door.post(&[], &ping()).status, 403, "the page's own POSTs alone are answered");
    }
}

#[test]
fn the_mac_apps_process_has_no_such_path() {
    let world = world();
    let app = world.app.clone();
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("Host", "127.0.0.1:1")
        .header("Origin", "http://127.0.0.1:1")
        .header("Sec-Fetch-Site", "same-origin")
        .header("X-CSRF-Token", app.csrf.as_str())
        .header("Content-Length", "2")
        .body(Body::from("{}"))
        .unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let answered = runtime.block_on(serve::answer(&app, routes::router(app.clone()), request));
    assert_eq!(answered.status(), 404);
}

#[test]
fn by_a_public_name_no_program_is_answered_and_a_persons_app_never_serves_it() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let hex = "5e".repeat(32);
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", hex.as_str()), ("MAILMIND_MCP", "1")]);
    assert!(environment.mcp() && !environment.for_person().mcp());
    let own = Own::with_public(1, PublicName::parse("mail.example.test").unwrap());
    let assembly = Assembly { own, mode: Mode::Desktop, limit: None };
    let seams = Seams {
        clock: world.clock.clone(),
        outside: Arc::new(Loopback),
        keychain: world.keychain.clone(),
        sanitizer: Arc::new(mm_server::real::Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let settings = Settings { home: world.home.path().to_path_buf() };
    let app = App::assemble_with(&environment, &settings, world.home.path().join("dist"), &assembly, &seams).unwrap();
    let door = serve_app(&Arc::new(app));
    assert_eq!(door.post(&[], &ping()).status, 200);
    assert_eq!(door.post(&[("Host", Some("mail.example.test"))], &ping()).status, 403);
}

#[test]
fn a_token_reads_its_own_accounts_and_hears_nothing_of_another() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let listed = door.call("list_accounts", json!({})).unwrap();
    assert_eq!(listed["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(listed["accounts"][0]["account"], ADA);
    assert!(listed["accounts"][0]["inbox_synced_at"].as_str().unwrap().starts_with("2026-11-02T"), "{listed}");
    let found = door.call("search_mail", json!({"query": "from:lin"})).unwrap();
    let mut told = subjects(&found);
    told.sort_unstable();
    assert_eq!(told, ["Note 1", "Plans 2"]);
    assert!(numbers(&door.call("search_mail", json!({"query": format!("account:{BEA}")})).unwrap()).is_empty());
    let key: i64 = stand_in::database(world.home.path())
        .read(|c| c.query_row("SELECT message_key FROM messages WHERE account=?", [BEA], |r| r.get(0)))
        .unwrap();
    let nothing = "there is no such message in the accounts you may read";
    let mark = world.imap.mark();
    assert_eq!(door.call("read_message", json!({"message": key})).unwrap_err(), nothing);
    assert!(world.imap.since(mark, BEA).is_empty(), "nor is it fetched");
    assert_eq!(door.call("read_message", json!({"message": 999})).unwrap_err(), nothing);
    assert_eq!(subjects(&door.call("new_mail", json!({"since": "2026-01-01"})).unwrap()).len(), 2);
}

#[test]
fn a_message_is_read_whole_with_its_files_and_nothing_on_the_server_changes() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let found = door.call("search_mail", json!({"query": "subject:plans"})).unwrap();
    let mark = world.imap.mark();
    let read = door.call("read_message", json!({"message": numbers(&found)[0]})).unwrap();
    assert_eq!(read["untrusted"]["text"], "The plans are here.");
    assert_eq!(read["untrusted"]["files"][0]["name"], "plans.pdf");
    assert_eq!(read["untrusted"]["files"][0]["content_type"], "application/pdf");
    assert_eq!(
        (&read["unread"], &read["has_attachments"], &read["text_cut"]),
        (&json!(true), &json!(true), &json!(false))
    );
    let talk = door.call("read_conversation", json!({"message": numbers(&found)[0]})).unwrap();
    assert_eq!((subjects(&talk), &talk["earlier"]), (vec!["Plans 2"], &json!(0)));
    // The message is too long to have come whole with the sync, so it was fetched now, from a folder opened read-only.
    let asked = world.imap.since(mark, ADA);
    assert!(
        asked.iter().any(|c| c.starts_with("EXAMINE")) && asked.iter().any(|c| c.contains("BODY.PEEK[]")),
        "{asked:?}"
    );
    for command in asked {
        assert!(
            !command.contains("STORE") && !command.starts_with("SELECT") && !command.contains("BODY["),
            "{command}"
        );
    }
    let (changes, drafts): (i64, i64) = stand_in::database(world.home.path())
        .read(|c| {
            c.query_row("SELECT (SELECT COUNT(*) FROM mail_commands), (SELECT COUNT(*) FROM drafts)", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
        })
        .unwrap();
    assert_eq!((changes, drafts), (0, 0));
}

#[test]
fn a_server_that_cannot_be_reached_is_said_so() {
    let imap = Imap::start();
    let big = with_pdf(1, "Long.", 400);
    imap.add(ADA, "INBOX", [(1, big)]);
    let world = stand_in::world(imap, &[ADA], &ON);
    world.app.syncing.sync_guarded(None);
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let found = door.call("search_mail", json!({"query": "from:lin"})).unwrap();
    world.imap.away(true);
    let refused = door.call("read_message", json!({"message": numbers(&found)[0]})).unwrap_err();
    assert!(refused.contains("its mail server didn’t answer"), "{refused}");
    world.imap.away(false);
    let read = door.call("read_message", json!({"message": numbers(&found)[0]})).unwrap();
    assert_eq!(read["untrusted"]["text"], "Long.");
}

#[test]
fn mail_deleted_elsewhere_before_it_was_seen_is_told_where_its_trash_is_asked_for() {
    for trash in [true, false] {
        let world = world();
        admit(&world.app, &[ADA], trash);
        let door = serve_app(&world.app);
        let start = door.call("new_mail", json!({})).unwrap();
        assert!(numbers(&start).is_empty());
        world.imap.add(ADA, "INBOX", [(3, note(3))]);
        world.imap.add(ADA, "Trash", [(1, note(4))]);
        let mark = world.imap.mark();
        world.app.syncing.sync_guarded(None);
        let then = door.call("new_mail", json!({"cursor": start["cursor"]})).unwrap();
        let mut told = subjects(&then);
        told.sort_unstable();
        assert_eq!(told, if trash { vec!["Note 3", "Note 4"] } else { vec!["Note 3"] });
        let roles: Vec<&Value> = then["messages"].as_array().unwrap().iter().map(|one| &one["folder_role"]).collect();
        assert_eq!(roles.contains(&&json!("trash")), trash);
        assert_eq!(then["accounts"][0]["trash_synced_at"].is_string(), trash);
        // Bea's Trash, which nobody asks for, isn't read; nor is Ada's where nobody does.
        assert_eq!(world.imap.since(mark, ADA).iter().any(|c| c.contains("Trash")), trash);
        assert!(!world.imap.since(mark, BEA).iter().any(|c| c.contains("Trash") || c.starts_with("LIST")));
        let after = door.call("new_mail", json!({"cursor": then["cursor"]})).unwrap();
        assert!(numbers(&after).is_empty());
    }
}

#[test]
fn an_account_removed_is_read_no_more_even_once_it_is_added_again() {
    let world = world();
    admit(&world.app, &[ADA, BEA], true);
    let door = serve_app(&world.app);
    let seen = |door: &Door| door.call("list_accounts", json!({})).unwrap()["accounts"].as_array().unwrap().len();
    assert_eq!(seen(&door), 2);
    let config = world.home.path().join("mailmind.config.json");
    let before = std::fs::read(&config).unwrap();
    let asked = json!({"email": BEA}).as_object().unwrap().clone();
    world.app.connections.delete(&asked).unwrap();
    assert_eq!(seen(&door), 1);
    std::fs::write(&config, before).unwrap();
    assert_eq!(world.app.directory.accounts().unwrap().len(), 2);
    assert_eq!(seen(&door), 1);
}

#[test]
fn a_token_revoked_opens_nothing_from_the_next_request() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    assert_eq!(door.post(&[], &ping()).status, 200);
    world.app.mcp.as_ref().unwrap().consumers.revoke("watcher").unwrap();
    assert_eq!(door.post(&[], &ping()).status, 401);
}

#[test]
fn a_folders_part_is_known_with_no_page_ever_open_whatever_its_server_calls_it() {
    let imap = Imap::start();
    for (folder, mark) in [("Papierkorb", "\\Trash"), ("Gesendet", "\\Sent")] {
        imap.held().marked.insert(folder.to_owned(), mark);
    }
    for who in [ADA, BEA] {
        imap.add(who, "INBOX", [(1, note(1))]);
        imap.add(who, "Papierkorb", []);
        imap.add(who, "Gesendet", [(1, note(2))]);
    }
    // Bea's program doesn't ask for the Trash, and her Sent is synced by the variable.
    let world = stand_in::world(imap, &[ADA, BEA], &[("MAILMIND_MCP", "1"), ("MAILMIND_WARM_FOLDERS", BEA)]);
    admit(&world.app, &[ADA], true);
    let token = Secret::new("bea".to_owned());
    let reads = [BEA.to_owned()];
    let bea = New { id: "c2", name: "other", token: &token, accounts: &reads, trash: false, created: "now" };
    world.app.mcp.as_ref().unwrap().consumers.add(&bea).unwrap();
    let door = serve_app(&world.app);
    world.imap.add(ADA, "Papierkorb", [(1, note(3))]);
    (0..3).for_each(|_| world.app.syncing.sync_guarded(None));
    let told = door.call("new_mail", json!({"since": "2026-01-01"})).unwrap();
    let parts = |told: &Value| -> Vec<(String, String)> {
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        let all = told["messages"].as_array().unwrap().iter();
        all.map(|one| (text(&one["folder"]), text(&one["folder_role"]))).collect()
    };
    assert!(parts(&told).contains(&("Papierkorb".to_owned(), "trash".to_owned())), "{:?}", parts(&told));
    assert!(told["accounts"][0]["trash_synced_at"].is_string());
    let params = json!({"name": "new_mail", "arguments": {"since": "2026-01-01"}});
    let asked = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    let hers =
        door.post(&[("Authorization", Some("Bearer bea"))], &asked).json()["result"]["structuredContent"].clone();
    assert!(parts(&hers).contains(&("Gesendet".to_owned(), "sent".to_owned())), "{:?}", parts(&hers));
}

#[test]
fn mail_servers_that_dont_answer_hold_up_the_bodies_asked_of_them_and_nothing_else() {
    let world = world();
    admit(&world.app, &[ADA], false);
    let door = serve_app(&world.app);
    let plans = numbers(&door.call("search_mail", json!({"query": "subject:plans"})).unwrap())[0];
    let (held, holding) = std::sync::mpsc::channel();
    let (go, gone) = std::sync::mpsc::channel::<()>();
    let gates = world.app.gates.clone();
    std::thread::scope(|scope| {
        // Ada's server is at something that doesn't end, so each body asked of it waits.
        scope.spawn(move || {
            let mut job = || {
                held.send(()).unwrap();
                _ = gone.recv();
            };
            gates.run(ADA, Priority::Interactive, Wait::Ever, &mut job).unwrap();
        });
        holding.recv().unwrap();
        let door = &door;
        let reads: Vec<_> =
            (0..6).map(|_| scope.spawn(move || door.call("read_message", json!({"message": plans})))).collect();
        std::thread::sleep(Duration::from_millis(500));
        let asked = std::time::Instant::now();
        door.call("new_mail", json!({"since": "2026-01-01"})).unwrap();
        let stored = numbers(&door.call("search_mail", json!({"query": "subject:note"})).unwrap())[0];
        assert!(asked.elapsed() < Duration::from_secs(3), "what is stored is told at once");
        assert_eq!(door.call("read_message", json!({"message": stored})).unwrap()["message"], stored);
        std::thread::sleep(Duration::from_secs(6));
        go.send(()).unwrap();
        let read: Vec<_> = reads.into_iter().map(|one| one.join().unwrap()).collect();
        assert_eq!(read.iter().filter(|one| one.is_ok()).count(), 4, "{read:?}");
        let turned_away = read.into_iter().filter_map(Result::err).all(|said| said.contains("ask again in a moment"));
        assert!(turned_away);
    });
}
