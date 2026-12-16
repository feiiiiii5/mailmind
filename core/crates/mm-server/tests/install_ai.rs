//! A webmail install's one AI key and the limits its admin sets: a person's App spends with the install's key, read by
//! its fixed name whatever the person's file or the environment names; their daily limit is their own at most what the
//! admin lets them spend; a preference above that is refused; the install's retention is never under 7 days; and the
//! desktop's App goes on as it did. Claude is a stand-in on loopback, every keychain a stand-in in memory.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mm_kernel::seams::{Clock, Keychain, KeychainProblem, Moment, Outside, Secret, Tripped};
use mm_server::app::{Assembly, Mode};
use mm_server::environment::{Environment, Settings};
use mm_server::install_config::{AdminLimit, InstallConfig};
use mm_server::people::{LayeredKeychain, PersonId};
use mm_server::perimeter::Own;
use mm_server::real::Sanitizing;
use mm_server::{App, Seams, Server};
use serde_json::{Value, json};

const INSTALL_KEY: &str = "sk-ant-install-fictional";

#[derive(Debug)]
struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        // Monday 2 November 2026, noon UTC.
        Moment::from_micros(1_793_620_800_000_000)
    }
}

/// Opens any file and reaches only this machine.
#[derive(Debug)]
struct Loopback;

impl Outside for Loopback {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, host: &str) -> Result<(), Tripped> {
        if host == "127.0.0.1" { Ok(()) } else { Err(Tripped(host.to_owned())) }
    }

    fn run(&self, program: &str) -> Result<(), Tripped> {
        Err(Tripped(program.to_owned()))
    }
}

/// A keychain in memory.
#[derive(Debug, Default)]
struct Held(Mutex<HashMap<String, String>>);

impl Held {
    fn with(items: &[(&str, &str)]) -> Arc<Held> {
        let held = Held::default();
        held.0.lock().unwrap().extend(items.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())));
        Arc::new(held)
    }
}

impl Keychain for Held {
    fn find(&self, item: &str) -> Result<Option<Secret>, KeychainProblem> {
        Ok(self.0.lock().unwrap().get(item).map(|s| Secret::new(s.clone())))
    }

    fn put(&self, item: &str, secret: &Secret) -> Result<(), KeychainProblem> {
        self.0.lock().unwrap().insert(item.to_owned(), secret.expose().to_owned());
        Ok(())
    }

    fn delete(&self, item: &str) -> Result<bool, KeychainProblem> {
        Ok(self.0.lock().unwrap().remove(item).is_some())
    }
}

/// A request as Claude's stand-in read it: its request line, its API key and its JSON body.
#[derive(Clone, Debug)]
struct Heard {
    line: String,
    key: Option<String>,
}

/// Claude's stand-in on loopback, answering every request with `answer` and keeping what it heard.
fn claude(answer: Value) -> (String, Arc<Mutex<Vec<Heard>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let heard = Arc::new(Mutex::new(Vec::new()));
    let kept = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut read = Vec::new();
            let mut chunk = [0u8; 8192];
            let (end, length) = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break (0, 0);
                }
                read.extend_from_slice(&chunk[..n]);
                if let Some(end) = read.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&read[..end]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                        .unwrap_or(0);
                    break (end, length);
                }
            };
            while end > 0 && read.len() < end + 4 + length {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                read.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&read[..end]).into_owned();
            let mut lines = head.split("\r\n");
            let line = lines.next().unwrap_or_default().to_owned();
            let key = lines
                .filter_map(|l| l.split_once(':'))
                .find(|(n, _)| n.trim().eq_ignore_ascii_case("x-api-key"))
                .map(|(_, v)| v.trim().to_owned());
            kept.lock().unwrap().push(Heard { line, key });
            let said = answer.to_string();
            let reply = format!(
                "HTTP/1.0 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{said}",
                said.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    (url, heard)
}

/// A Claude message that says `said` as JSON.
fn message(said: &Value) -> Value {
    json!({"type": "message", "model": "claude-opus-5-5", "stop_reason": "end_turn",
           "content": [{"type": "text", "text": said.to_string()}], "usage": {"input_tokens": 12, "output_tokens": 3}})
}

struct Running {
    app: Arc<App>,
    port: u16,
    home: tempfile::TempDir,
    install: Arc<Held>,
    install_config: Arc<InstallConfig>,
    _install_home: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
}

/// A person's App (`Mode::Person`, its limit `install_config`'s for them) or the desktop's, over a home holding
/// `config`, in an install whose environment holds `pairs`, the install's sealed items `install` and the person's
/// own `own`.
fn running(
    mode: Mode,
    config: &Value,
    pairs: &[(&str, &str)],
    install: &[(&str, &str)],
    own: &[(&str, &str)],
) -> Running {
    // The install's home apart from the person's, so the install's file is never theirs.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("mailmind.config.json"), config.to_string()).unwrap();
    let install_config = Arc::new(InstallConfig::new(dir.path(), Arc::new(Loopback)));
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let server = runtime.block_on(Server::bind(0)).unwrap();
    let port = server.port().unwrap();
    let key = "5e".repeat(32);
    let environment = Environment::from_pairs([("MAILMIND_DB_KEY", key.as_str())].into_iter().chain(pairs.to_vec()));
    let (install, own) = (Held::with(install), Held::with(own));
    let keychain: Arc<dyn Keychain> = match mode {
        Mode::Person => Arc::new(LayeredKeychain::new(install.clone(), own)),
        Mode::Desktop | Mode::Programs => install.clone(),
    };
    let seams = Seams {
        clock: Arc::new(Frozen),
        outside: Arc::new(Loopback),
        keychain,
        sanitizer: Arc::new(Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let person = PersonId::parse(&"ad".repeat(16)).unwrap();
    let limit = matches!(mode, Mode::Person).then(|| AdminLimit::new(install_config.clone(), person));
    let assembly = Assembly { own: Own::loopback(port), mode, limit };
    let settings = Settings { home: home.path().to_path_buf() };
    let app = App::assemble_with(&environment, &settings, home.path().join("dist"), &assembly, &seams)
        .map_err(|not| not.why)
        .unwrap();
    let app = Arc::new(app);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    runtime.spawn(server.run(app.clone(), stopped, Duration::from_secs(1)));
    std::mem::forget(stop);
    Running { app, port, home, install, install_config, _install_home: dir, _runtime: runtime }
}

struct Answer {
    status: u16,
    body: Value,
}

impl Running {
    fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Answer {
        let own = format!("127.0.0.1:{}", self.port);
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let sent = body.map(Value::to_string).unwrap_or_default();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {own}\r\nSec-Fetch-Site: same-origin\r\n");
        if method == "POST" {
            head.push_str(&format!(
                "Origin: http://{own}\r\nX-CSRF-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
                self.app.csrf,
                sent.len()
            ));
        }
        head.push_str("Connection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(sent.as_bytes()).unwrap();
        let mut got = Vec::new();
        let _ = stream.read_to_end(&mut got);
        let end = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let line = String::from_utf8(got[..end].to_vec()).unwrap();
        let status = line.split(' ').nth(1).unwrap().parse().unwrap();
        Answer { status, body: serde_json::from_slice(&got[end + 4..]).unwrap_or(Value::Null) }
    }

    fn get(&self, path: &str) -> Answer {
        self.ask("GET", path, None)
    }

    fn post(&self, path: &str, body: &Value) -> Answer {
        self.ask("POST", path, Some(body))
    }

    /// The daily limit in force, in micro-dollars, as AI's status says it.
    fn limit_micros(&self) -> Value {
        self.get("/api/digest").body["ai"]["limit_micros"].clone()
    }

    /// The daily limit, in dollars, as the preferences say it.
    fn preferred_limit(&self) -> Value {
        self.get("/api/preferences").body["preferences"]["ai_daily_limit_usd"].clone()
    }

    /// The person's file as `config` says, in place of what it held.
    fn write_config(&self, config: &Value) {
        std::fs::write(self.home.path().join("mailmind.config.json"), config.to_string()).unwrap();
    }
}

fn person() -> PersonId {
    PersonId::parse(&"ad".repeat(16)).unwrap()
}

// -- the install's key ----------------------------------------------------------------------

#[test]
fn a_persons_app_spends_with_the_installs_key_whatever_their_file_or_the_environment_names() {
    let (url, heard) = claude(message(&json!({"text": "Hi."})));
    // Their file names a key of their own, and the install's environment holds another: neither is used.
    let config = json!({"preferences": {"ai_enabled": true},
                        "anthropic_api_key": {"keychain": "my-own-key", "version": 1}});
    let r = running(
        Mode::Person,
        &config,
        &[("ANTHROPIC_BASE_URL", url.as_str()), ("ANTHROPIC_API_KEY", "sk-ant-environment-fictional")],
        &[("anthropic-api-key", INSTALL_KEY)],
        &[("my-own-key", "sk-ant-mine-fictional")],
    );
    let ai = r.get("/api/digest").body["ai"].clone();
    assert_eq!((ai["engine"].clone(), ai["key_from"].clone()), (json!("api"), json!("the install")), "{ai}");

    let rewrite = json!({"text": "Hello there, how are you?", "op": "shorten"});
    let answered = r.post("/api/ai/rewrite", &rewrite);
    assert_eq!((answered.status, answered.body["text"].clone()), (200, json!("Hi.")), "{}", answered.body);
    let asked = heard.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].line, "POST /v1/messages HTTP/1.1");
    assert_eq!(asked[0].key.as_deref(), Some(INSTALL_KEY));
    let today = r.get("/api/debug/ai?days=1").body["days"][0].clone();
    assert_eq!(today["calls"], json!(1), "{today}");

    // A key the admin keeps again reaches the App at once; one taken out leaves AI off.
    r.install.put("anthropic-api-key", &Secret::new("sk-ant-install-fictional-two".into())).unwrap();
    assert_eq!(r.post("/api/ai/rewrite", &rewrite).status, 200);
    assert_eq!(heard.lock().unwrap().last().unwrap().key.as_deref(), Some("sk-ant-install-fictional-two"));
    r.install.delete("anthropic-api-key").unwrap();
    assert_eq!(r.get("/api/digest").body["ai"]["off"], json!("no-key"));
    assert_eq!(r.post("/api/ai/rewrite", &rewrite).status, 409);
    assert_eq!(heard.lock().unwrap().len(), 2, "nothing more was sent");
}

#[test]
fn a_persons_app_never_keeps_or_clears_the_installs_key() {
    let r = running(Mode::Person, &json!({}), &[], &[("anthropic-api-key", INSTALL_KEY)], &[]);
    let kept = r.post("/api/ai/key", &json!({"provider": "anthropic", "key": "sk-ant-mine-fictional"}));
    assert_ne!(kept.status, 200, "{}", kept.body);
    r.post("/api/ai/key/clear", &json!({"provider": "anthropic"}));
    assert_eq!(r.install.find("anthropic-api-key").unwrap().unwrap().expose(), INSTALL_KEY);
}

// -- the daily limit ------------------------------------------------------------------------

#[test]
fn the_limit_is_the_persons_own_at_most_what_the_admin_lets_them_spend() {
    let r = running(Mode::Person, &json!({}), &[], &[], &[]);
    // Nothing set anywhere: the install's default, $15.
    assert_eq!((r.limit_micros(), r.preferred_limit()), (json!(15_000_000), json!(15.0)));

    // The admin lets everyone spend $20, and this person $5.
    r.install_config.set_daily_limit_default(20.0).unwrap();
    assert_eq!(r.limit_micros(), json!(20_000_000), "with none of their own, the admin's");
    r.install_config.set_daily_limit(&person(), Some(5.0)).unwrap();
    assert_eq!((r.limit_micros(), r.preferred_limit()), (json!(5_000_000), json!(5.0)));

    // Their own below it holds; above it (a hand edit), the admin's.
    r.write_config(&json!({"ai_daily_limit_usd": 3}));
    assert_eq!((r.limit_micros(), r.preferred_limit()), (json!(3_000_000), json!(3.0)));
    r.write_config(&json!({"ai_daily_limit_usd": 12}));
    assert_eq!((r.limit_micros(), r.preferred_limit()), (json!(5_000_000), json!(5.0)));

    // Back to the install's default for them.
    r.install_config.set_daily_limit(&person(), None).unwrap();
    assert_eq!(r.limit_micros(), json!(12_000_000));
}

#[test]
fn a_preference_above_what_the_admin_lets_them_spend_is_refused() {
    let r = running(Mode::Person, &json!({}), &[], &[], &[]);
    r.install_config.set_daily_limit(&person(), Some(5.0)).unwrap();
    let over = r.post("/api/preferences", &json!({"ai_daily_limit_usd": 8}));
    assert_eq!(over.status, 400, "{}", over.body);
    assert_eq!(over.body["detail"], json!("That's more than your admin lets you spend on AI in a day."));
    assert_eq!(r.limit_micros(), json!(5_000_000), "nothing was kept");
    let config: Value =
        serde_json::from_slice(&std::fs::read(r.home.path().join("mailmind.config.json")).unwrap()).unwrap();
    assert!(config.get("ai_daily_limit_usd").is_none(), "{config}");

    let within = r.post("/api/preferences", &json!({"ai_daily_limit_usd": 4}));
    assert_eq!((within.status, within.body["preferences"]["ai_daily_limit_usd"].clone()), (200, json!(4.0)));
    assert_eq!(r.limit_micros(), json!(4_000_000));
    assert_eq!(r.post("/api/preferences", &json!({"ai_daily_limit_usd": 5})).status, 200, "the cap itself is fine");
}

#[test]
fn a_person_at_their_admins_limit_has_no_leave_to_go_over_it() {
    let (url, heard) = claude(message(&json!({"text": "Hi."})));
    let r = running(
        Mode::Person,
        &json!({"preferences": {"ai_enabled": true}}),
        &[("ANTHROPIC_BASE_URL", url.as_str())],
        &[("anthropic-api-key", INSTALL_KEY)],
        &[],
    );
    // A millionth of a dollar: the first call spends it.
    r.install_config.set_daily_limit(&person(), Some(0.000_001)).unwrap();
    let rewrite = json!({"text": "Hello there, how are you?", "op": "shorten"});
    assert_eq!(r.post("/api/ai/rewrite", &rewrite).status, 200);
    assert_eq!(r.post("/api/ai/rewrite", &rewrite).status, 402);

    let leave = rewrite.to_string();
    let own = format!("127.0.0.1:{}", r.port);
    let mut stream = TcpStream::connect(("127.0.0.1", r.port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let head = format!(
        "POST /api/ai/rewrite HTTP/1.1\r\nHost: {own}\r\nSec-Fetch-Site: same-origin\r\nOrigin: http://{own}\r\n\
         X-CSRF-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         X-MailMind-AI-Over-Limit: allow\r\nConnection: close\r\n\r\n{leave}",
        r.app.csrf,
        leave.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    let mut got = String::new();
    let _ = stream.read_to_string(&mut got);
    assert!(got.starts_with("HTTP/1.1 402 "), "{got}");
    let problem: Value = serde_json::from_str(got.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(problem["over_limit"], json!(true), "{problem}");
    assert_eq!(heard.lock().unwrap().len(), 1, "nothing more reached Claude on the install's key");
}

#[test]
fn an_admins_limit_that_cant_be_a_limit_is_refused_and_a_hand_edit_reads_as_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let install = InstallConfig::new(dir.path(), Arc::new(Loopback));
    for wrong in [0.0, -1.0, 1000.5, f64::NAN, f64::INFINITY] {
        assert!(install.set_daily_limit(&person(), Some(wrong)).is_err(), "{wrong}");
        assert!(install.set_daily_limit_default(wrong).is_err(), "{wrong}");
    }
    assert_eq!(install.daily_limit(&person()), 15.0);
    let edited = json!({"accounts": [], "install": {"ai": {"daily_limit_usd_default": "lots"},
                        "people": {"ad".repeat(16): {"daily_limit_usd": -3}}}});
    std::fs::write(dir.path().join("mailmind.config.json"), edited.to_string()).unwrap();
    assert_eq!(install.daily_limit(&person()), 15.0);
}

// -- retention ------------------------------------------------------------------------------

#[test]
fn retention_below_seven_days_is_raised_to_seven_read_or_written() {
    let dir = tempfile::tempdir().unwrap();
    let install = InstallConfig::new(dir.path(), Arc::new(Loopback));
    assert_eq!(install.retention_days(), 30, "unset");
    assert_eq!(install.set_retention_days(3).unwrap(), 7);
    assert_eq!(install.retention_days(), 7);
    let written: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("mailmind.config.json")).unwrap()).unwrap();
    assert_eq!(written["install"]["retention_days"], json!(7));
    assert_eq!(install.set_retention_days(45).unwrap(), 45);
    assert_eq!(install.retention_days(), 45);
    for (said, read) in [(json!(0), 7), (json!(2), 7), (json!("a week"), 30), (json!(-4), 30)] {
        let edited = json!({"accounts": [], "install": {"retention_days": said}});
        std::fs::write(dir.path().join("mailmind.config.json"), edited.to_string()).unwrap();
        assert_eq!(install.retention_days(), read, "{said}");
    }
}

#[test]
fn the_installs_settings_hold_no_secret_and_keep_the_rest_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("mailmind.config.json"), json!({"accounts": [], "other": 1}).to_string()).unwrap();
    let install = InstallConfig::new(dir.path(), Arc::new(Loopback));
    install.set_daily_limit(&person(), Some(7.5)).unwrap();
    install.set_retention_days(10).unwrap();
    let written: Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("mailmind.config.json")).unwrap()).unwrap();
    assert_eq!(
        written,
        json!({"accounts": [], "other": 1,
               "install": {"people": {"ad".repeat(16): {"daily_limit_usd": 7.5}}, "retention_days": 10}})
    );
}

// -- the desktop ----------------------------------------------------------------------------

#[test]
fn the_desktops_app_keeps_its_own_key_and_limit_as_it_did() {
    let (url, heard) = claude(message(&json!({"text": "Hi."})));
    let r = running(
        Mode::Desktop,
        &json!({"preferences": {"ai_enabled": true}}),
        &[("ANTHROPIC_BASE_URL", url.as_str()), ("ANTHROPIC_API_KEY", "sk-ant-environment-fictional")],
        &[],
        &[],
    );
    assert_eq!(r.get("/api/digest").body["ai"]["key_from"], json!("ANTHROPIC_API_KEY"));
    assert_eq!(r.post("/api/ai/rewrite", &json!({"text": "Hello there.", "op": "shorten"})).status, 200);
    assert_eq!(heard.lock().unwrap()[0].key.as_deref(), Some("sk-ant-environment-fictional"));

    // No cap but the page's own: a limit far above $15 is kept and in force.
    assert_eq!((r.limit_micros(), r.preferred_limit()), (json!(15_000_000), json!(15.0)));
    let set = r.post("/api/preferences", &json!({"ai_daily_limit_usd": 400}));
    assert_eq!((set.status, set.body["preferences"]["ai_daily_limit_usd"].clone()), (200, json!(400.0)));
    assert_eq!(r.limit_micros(), json!(400_000_000));
    assert_eq!(r.app.assistant.daily_limit_cap(), None);

    // A key it keeps in Settings is its own, and used.
    assert_eq!(r.post("/api/ai/key", &json!({"provider": "anthropic", "key": "sk-ant-kept-fictional"})).status, 200);
    assert_eq!(r.install.find("anthropic-api-key").unwrap().unwrap().expose(), "sk-ant-kept-fictional");
    assert_eq!(r.get("/api/digest").body["ai"]["key_from"], json!("mailmind.config.json"));
}
