//! The environment, read here and nowhere else in the server: the variables `VARIABLES` declares. A variable this
//! server doesn't act on yet is still declared, so the table says what each one is for.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use mm_kernel::seams::Secret;

/// Location of the Mac connector's persistent remote-to-local UID mapping.
#[cfg(target_os = "macos")]
pub(crate) fn gentlemail_mapping_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/MailMind/GentleMail"))
}

/// The data directory (settings). Unset or empty, the repo root. It must exist.
pub const HOME: &str = "MAILMIND_HOME";
/// The key the database is encrypted with, 64 hex digits, in place of the Keychain's: for the tests, the demo and a
/// computer with no Keychain.
pub const DB_KEY: &str = "MAILMIND_DB_KEY";
/// The folder of the page's build that `mailmind-server` serves. Unset or empty, the repo's `web/dist`. A server
/// copied off the machine that built it needs it, since the repo's path is the build's.
pub const WEB_DIR: &str = "MAILMIND_WEB_DIR";
/// The file holding the install's key, 64 hex digits, on a server with no Keychain: the secrets MailMind keeps are
/// sealed with it in the data directory's `sealed` folder (`sealed_keychain`). A systemd unit hands it as a
/// credential, a container as a secret. Unset or empty, the login Keychain.
pub const INSTALL_KEY_FILE: &str = "MAILMIND_INSTALL_KEY_FILE";
/// The name the server is served by over https from beyond this machine, through a proxy that holds its TLS
/// (`perimeter::PublicName`): a host name with its port when that isn't 443. Unset or empty, loopback alone.
pub const PUBLIC_NAME: &str = "MAILMIND_PUBLIC_NAME";
/// The sign-in provider's issuer, its public origin as its ID tokens name it (`https://mail.<domain>`): set, the
/// server is a webmail install's, serving many people who each sign in (people mode). Unset or empty, one App.
pub const SIGN_IN_ISSUER: &str = "MAILMIND_SIGN_IN_ISSUER";
/// The back channel the server reaches the provider on, a loopback listener nothing public reaches. Unset or empty,
/// `DEFAULT_SIGN_IN_VIA`.
pub const SIGN_IN_VIA: &str = "MAILMIND_SIGN_IN_VIA";
/// The OAuth client id the provider knows this server by. Unset or empty, `DEFAULT_SIGN_IN_CLIENT`.
pub const SIGN_IN_CLIENT: &str = "MAILMIND_SIGN_IN_CLIENT";
/// The host each person's IMAP and SMTP reach, the install's mail server. Unset or empty, the issuer's host.
pub const MAIL_HOST: &str = "MAILMIND_MAIL_HOST";
/// The mail host's IMAP port, over TLS from the first byte. Unset or empty, 993.
pub const MAIL_IMAP_PORT: &str = "MAILMIND_MAIL_IMAP_PORT";
/// The mail host's SMTP submission port, over TLS from the first byte. Unset or empty, 465.
pub const MAIL_SMTP_PORT: &str = "MAILMIND_MAIL_SMTP_PORT";

/// On, the server answers MCP at `/mcp` (`mcp_door`): a program on this machine reads the mail of the accounts its
/// token is for (`mailmind-server mcp`). Unset, or anything but on, the path answers nothing.
pub const MCP: &str = "MAILMIND_MCP";

/// Where the provider is reached from this machine when `SIGN_IN_VIA` says nowhere: Stalwart's loopback listener.
pub const DEFAULT_SIGN_IN_VIA: &str = "http://127.0.0.1:8080";
/// The client id when `SIGN_IN_CLIENT` says none: the one the install provisions.
pub const DEFAULT_SIGN_IN_CLIENT: &str = "mailmind-webmail";

/// Every variable the app reads, and what it is for.
pub const VARIABLES: [(&str, &str); 27] = [
    (HOME, "The data directory (settings). Unset, the repo root. It must exist."),
    (WEB_DIR, "The folder of the page's build the server serves. Unset, the repo's web/dist. It must exist."),
    (
        INSTALL_KEY_FILE,
        "The file holding the install's key, which seals its secrets where there is no Keychain. Unset, the Keychain.",
    ),
    (
        PUBLIC_NAME,
        "The name the server is served by over https, through a proxy holding its TLS. Unset, loopback alone.",
    ),
    (
        SIGN_IN_ISSUER,
        "The sign-in provider's issuer, its public origin: set, people sign in and each has an App. Unset, one App.",
    ),
    (SIGN_IN_VIA, "Where the server reaches the sign-in provider, on loopback. Unset, http://127.0.0.1:8080."),
    (SIGN_IN_CLIENT, "The OAuth client id the sign-in provider knows the server by. Unset, mailmind-webmail."),
    (MAIL_HOST, "The host each person's IMAP and SMTP reach in people mode. Unset, the issuer's host."),
    (MAIL_IMAP_PORT, "The mail host's IMAP port, TLS from the first byte. Unset, 993."),
    (MAIL_SMTP_PORT, "The mail host's SMTP submission port, TLS from the first byte. Unset, 465."),
    (MCP, "Let programs on this machine read mail over MCP at /mcp, each with a token of its own. Unset, off."),
    ("MAILMIND_PROFILE", "How the process runs (profile): full, or read-only, which writes nothing outside."),
    ("MAILMIND_NOSYNC", "The older switch for the read-only profile, which wins over MAILMIND_PROFILE."),
    (
        "MAILMIND_POOL",
        "Keep an IMAP connection for each account named, for reads (mailbox.pool); this server keeps every account's.",
    ),
    ("MAILMIND_WARM_FOLDERS", "Sync each named account's Drafts, Archive and Sent with its INBOX."),
    ("MAILMIND_LOG_LEVEL", "debug shows debug lines and each error's text at the terminal, never in the file."),
    ("MAILMIND_RECONCILE_SECS", "About how long reconcile takes to go round every account."),
    ("MAILMIND_EXPIRE_SECS", "The seconds between the expiry rules' rounds."),
    ("MAILMIND_NO_DRAFT_TICK", "Draft no replies ahead (the draft-ahead job)."),
    ("MAILMIND_NO_BATCHES", "Triage a backlog one message at a time, at full price, rather than in batches."),
    ("MAILMIND_NO_SCHEMA", "Ask the model for free-form JSON rather than structured output."),
    ("MAILMIND_MODEL", "The Claude model every feature asks."),
    ("MAILMIND_PROTON_BRIDGE_PASS", "The Proton Bridge password, before any other source."),
    ("MAILMIND_PROTON_OP_ITEM", "The 1Password item holding the Proton Bridge password."),
    ("ANTHROPIC_API_KEY", "The Claude API key, when mailmind.config.json names none. Neither: AI is off."),
    ("ANTHROPIC_BASE_URL", "Where API calls go, in place of https://api.anthropic.com."),
    (DB_KEY, "The key the database is encrypted with, 64 hex digits, in place of the Keychain's."),
];

/// The variables a webmail person's App sees (`Environment::for_person`): how the process runs, never a secret, a
/// path or a name the install answers to. Every other variable in `VARIABLES` is `INSTALL_ONLY`.
pub const PERSON_VARIABLES: [&str; 12] = [
    "MAILMIND_PROFILE",
    "MAILMIND_NOSYNC",
    "MAILMIND_POOL",
    "MAILMIND_WARM_FOLDERS",
    "MAILMIND_LOG_LEVEL",
    "MAILMIND_RECONCILE_SECS",
    "MAILMIND_EXPIRE_SECS",
    "MAILMIND_NO_DRAFT_TICK",
    "MAILMIND_NO_BATCHES",
    "MAILMIND_NO_SCHEMA",
    "MAILMIND_MODEL",
    "ANTHROPIC_BASE_URL",
];

/// The process's own variables, outside `VARIABLES`, that a webmail person's App sees too: `TZ`, the zone the install
/// runs in, which a person's App takes for theirs where they chose none.
pub const PERSON_PROCESS_VARIABLES: [&str; 1] = ["TZ"];

/// The variables in `VARIABLES` the install alone reads, which a person's App never sees: its paths and its names,
/// and every secret (the database's key, the Claude API key, the Bridge's password and 1Password item), and how the
/// install signs people in and where its mail server is.
pub const INSTALL_ONLY: [&str; 15] = [
    HOME,
    WEB_DIR,
    INSTALL_KEY_FILE,
    PUBLIC_NAME,
    SIGN_IN_ISSUER,
    SIGN_IN_VIA,
    SIGN_IN_CLIENT,
    MAIL_HOST,
    MAIL_IMAP_PORT,
    MAIL_SMTP_PORT,
    MCP,
    DB_KEY,
    "MAILMIND_PROTON_BRIDGE_PASS",
    "MAILMIND_PROTON_OP_ITEM",
    "ANTHROPIC_API_KEY",
];

/// A test's run alone, never a person's, so not in `VARIABLES` (the table the README lists): `paused` gives the app
/// in a shell's process (`mm-host`) the test clock and paused jobs of `mm-testworld`, and only for a home with a
/// keychain stand-in. Unset, the system's clock and jobs that run by themselves.
pub const TEST_CLOCK: &str = "MAILMIND_TEST_CLOCK";
/// A test's run alone: where the test clock stands as the app starts, in ISO 8601 (`mm-served`, and `mm-host` under
/// `MAILMIND_TEST_CLOCK`). Unset, the host's clock stands where the system's did as it opened.
pub const TEST_NOW: &str = "MAILMIND_TEST_NOW";

/// The repo root, where the data lives when MAILMIND_HOME names nowhere: this crate's, three folders up.
pub fn repo_root() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(3).unwrap_or(crate_dir).to_path_buf()
}

/// A path made absolute: from the current directory, with `.` and `..` worked out from the text alone.
fn absolute(path: &str) -> std::io::Result<PathBuf> {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path)?.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    Ok(out)
}

/// How a webmail install signs people in and where their mail is, as `Environment::sign_in` reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignInSettings {
    /// The provider's issuer, its public origin, as its ID tokens name it.
    pub issuer: String,
    /// The back channel the server reaches the provider on.
    pub via: String,
    /// The OAuth client id the provider knows the server by.
    pub client: String,
    /// The host each person's IMAP and SMTP reach.
    pub mail_host: String,
    pub imap_port: u16,
    pub smtp_port: u16,
}

/// The host of an origin as the issuer is written: `https://` and a host with an optional port, or `http://` and a
/// loopback host, with nothing after it but an optional `/`. Lowered; None for anything else.
fn origin_host(origin: &str) -> Option<String> {
    let (tls, rest) = match origin.split_once("://")? {
        (scheme, rest) if scheme.eq_ignore_ascii_case("https") => (true, rest),
        (scheme, rest) if scheme.eq_ignore_ascii_case("http") => (false, rest),
        _ => return None,
    };
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '?', '#', '@', ' ']) || !authority.is_ascii() {
        return None;
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.ends_with(']') => {
            port.parse::<u16>().ok().filter(|port| *port > 0)?;
            host
        }
        _ => authority,
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let loopback = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    (!host.is_empty() && (tls || loopback)).then_some(host)
}

/// The environment as the process was given it, or as a caller says it is.
#[derive(Clone, Default)]
pub struct Environment {
    vars: HashMap<String, String>,
    /// The folder for temporary files a webmail person's App is given in place of the process's
    /// (`with_temporary`): their own, never the one every person shares.
    temporary: Option<PathBuf>,
}

/// Names only: a value may be a secret (the database's key, the Claude API key, a variable a credential names).
impl std::fmt::Debug for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<&str> = self.vars.keys().map(String::as_str).collect();
        names.sort_unstable();
        f.debug_struct("Environment").field("names", &names).finish()
    }
}

/// An account's credential that names a variable reads it here.
impl mm_accounts::ports::Variables for Environment {
    fn variable(&self, name: &str) -> Option<Secret> {
        self.credential(name)
    }
}

/// Where the app keeps its data, and where it is served.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// The data directory.
    pub home: PathBuf,
}

impl Settings {
    pub fn db(&self) -> PathBuf {
        self.home.join("mailmind.db")
    }

    pub fn config(&self) -> PathBuf {
        self.home.join("mailmind.config.json")
    }
}

impl Environment {
    /// The process's own, read once. A variable that isn't text reads as unset.
    pub fn of_process() -> Environment {
        Environment {
            vars: std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect(),
            temporary: None,
        }
    }

    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Environment {
        Environment { vars: pairs.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(), temporary: None }
    }

    /// What a webmail person's App sees of this environment: the variables `PERSON_VARIABLES` and
    /// `PERSON_PROCESS_VARIABLES` name, and nothing else. A secret, a path, a variable a credential would name, and anything a later variable adds is left out
    /// unless it joins that list. The folder for temporary files `with_temporary` gave it stays.
    #[must_use]
    pub fn for_person(&self) -> Environment {
        let kept = self.vars.iter().filter(|(name, _)| {
            PERSON_VARIABLES.contains(&name.as_str()) || PERSON_PROCESS_VARIABLES.contains(&name.as_str())
        });
        Environment {
            vars: kept.map(|(name, value)| (name.clone(), value.clone())).collect(),
            temporary: self.temporary.clone(),
        }
    }

    /// This environment with `folder` for its temporary files, whatever TMPDIR says: a webmail person's own
    /// (`people/<id>/tmp`), so no person's export is written where another's App could find it.
    #[must_use]
    pub fn with_temporary(mut self, folder: PathBuf) -> Environment {
        self.temporary = Some(folder);
        self
    }

    /// A variable as set, None when unset.
    pub fn raw(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str)
    }

    /// Settings from MAILMIND_HOME: empty counts as unset, a relative one is taken from the current directory, and a
    /// leading `~` is the home folder's. It must be a directory.
    pub fn settings(&self) -> Result<Settings, String> {
        let home = self.folder(HOME)?.unwrap_or_else(repo_root);
        Ok(Settings { home })
    }

    /// The page's build `mailmind-server` serves, from MAILMIND_WEB_DIR, read as MAILMIND_HOME is: empty counts as
    /// unset, which is the repo's `web/dist`, a relative one is taken from the current directory, a leading `~` is
    /// the home folder's, and it must be a directory.
    pub fn page_folder(&self) -> Result<PathBuf, String> {
        Ok(self.folder(WEB_DIR)?.unwrap_or_else(|| repo_root().join("web/dist")))
    }

    /// The directory variable `name` names, made absolute: None when it is unset or empty, and a refusal naming it
    /// when it names no directory.
    /// The file MAILMIND_INSTALL_KEY_FILE names, read as MAILMIND_HOME is, or None when it is unset or empty. It must be
    /// a file. What it holds is read by `sealed_keychain`, never here.
    pub fn install_key_file(&self) -> Result<Option<PathBuf>, String> {
        let raw = self.raw(INSTALL_KEY_FILE).unwrap_or_default();
        if raw.is_empty() {
            return Ok(None);
        }
        let file = absolute(&self.expand_home(raw)).map_err(|_| format!("{INSTALL_KEY_FILE} is not a file"))?;
        if !file.is_file() {
            return Err(format!("{INSTALL_KEY_FILE} is not a file: {}", file.display()));
        }
        Ok(Some(file))
    }

    /// MAILMIND_PUBLIC_NAME, read strictly (`PublicName::parse`): None when it is unset or empty, and a refusal naming
    /// the variable and saying what is wrong, never what it holds, when it is no public name.
    pub fn public_name(&self) -> Result<Option<crate::perimeter::PublicName>, String> {
        let raw = self.raw(PUBLIC_NAME).unwrap_or_default();
        if raw.is_empty() {
            return Ok(None);
        }
        crate::perimeter::PublicName::parse(raw)
            .map(Some)
            .map_err(|why| format!("{PUBLIC_NAME} is not a public host name: {why}"))
    }

    /// How the install signs people in, from MAILMIND_SIGN_IN_ISSUER and the variables beside it: None when the
    /// issuer is unset or empty, which is one App and no sign-in. The issuer must be an `https://` origin, or an
    /// `http://` one on loopback (a test's), written as the provider writes its own (lower case, with no `/` at its
    /// end): discovery's issuer, and every ID token's, must be it exactly. A port must be a whole number from 1 to
    /// 65535. A refusal names the variable and says what is wrong, never what it holds.
    pub fn sign_in(&self) -> Result<Option<SignInSettings>, String> {
        let given = |name: &str| self.raw(name).map(str::trim).filter(|value| !value.is_empty());
        let Some(issuer) = given(SIGN_IN_ISSUER) else { return Ok(None) };
        let host = origin_host(issuer)
            .ok_or_else(|| format!("{SIGN_IN_ISSUER} is not an https origin (https://mail.example.test)"))?;
        if issuer.ends_with('/') || issuer.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(format!(
                "{SIGN_IN_ISSUER} must be in lower case with no / at its end: the mail server's issuer is compared \
                 with it exactly"
            ));
        }
        let port = |name: &str, default: u16| match given(name) {
            None => Ok(default),
            Some(value) => value
                .parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| format!("{name} is not a port from 1 to 65535")),
        };
        Ok(Some(SignInSettings {
            issuer: issuer.to_owned(),
            via: given(SIGN_IN_VIA).unwrap_or(DEFAULT_SIGN_IN_VIA).to_owned(),
            client: given(SIGN_IN_CLIENT).unwrap_or(DEFAULT_SIGN_IN_CLIENT).to_owned(),
            mail_host: given(MAIL_HOST).map_or(host, str::to_owned),
            imap_port: port(MAIL_IMAP_PORT, 993)?,
            smtp_port: port(MAIL_SMTP_PORT, 465)?,
        }))
    }

    /// People mode: how people sign in, when MAILMIND_SIGN_IN_ISSUER says they do. It needs the install's key
    /// (MAILMIND_INSTALL_KEY_FILE), from which each person's is derived, and the public name people reach it by
    /// (MAILMIND_PUBLIC_NAME), and it refuses MAILMIND_DB_KEY: each person's database has a key of its own.
    pub fn people_mode(&self) -> Result<Option<SignInSettings>, String> {
        let Some(sign_in) = self.sign_in()? else { return Ok(None) };
        if self.install_key_file()?.is_none() {
            return Err(format!("{SIGN_IN_ISSUER} needs {INSTALL_KEY_FILE}: each person's key is derived from it"));
        }
        if self.public_name()?.is_none() {
            return Err(format!("{SIGN_IN_ISSUER} needs {PUBLIC_NAME}: people sign in by that name"));
        }
        if self.db_key().is_some() {
            return Err(format!("{SIGN_IN_ISSUER} refuses {DB_KEY}: each person's database has a key of its own"));
        }
        Ok(Some(sign_in))
    }

    /// `raw` with a leading `~` read as the home folder's.
    fn expand_home(&self, raw: &str) -> String {
        match (raw.strip_prefix('~'), self.raw("HOME")) {
            (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => format!("{home}{rest}"),
            _ => raw.to_owned(),
        }
    }

    fn folder(&self, name: &str) -> Result<Option<PathBuf>, String> {
        let raw = self.raw(name).unwrap_or_default();
        if raw.is_empty() {
            return Ok(None);
        }
        let expanded = self.expand_home(raw);
        let folder = absolute(&expanded).map_err(|_| format!("{name} is not a directory: {expanded}"))?;
        if !folder.is_dir() {
            return Err(format!("{name} is not a directory: {}", folder.display()));
        }
        Ok(Some(folder))
    }

    /// How the process runs: `read-only` when MAILMIND_NOSYNC is on, or is a value it doesn't take, or
    /// MAILMIND_PROFILE names no profile; else MAILMIND_PROFILE's, `full` when unset.
    pub fn profile(&self) -> &'static str {
        let given = |name: &str| mm_kernel::text::strip(self.raw(name).unwrap_or_default()).to_lowercase();
        if !matches!(given("MAILMIND_NOSYNC").as_str(), "" | "0" | "false" | "no" | "off") {
            return "read-only";
        }
        match given("MAILMIND_PROFILE").as_str() {
            "" | "full" => "full",
            _ => "read-only",
        }
    }

    /// The folder for temporary files: the one `with_temporary` gave, else the first of TMPDIR, TEMP and TMP that
    /// names a folder, else `/tmp`.
    pub fn temporary(&self) -> PathBuf {
        if let Some(folder) = &self.temporary {
            return folder.clone();
        }
        ["TMPDIR", "TEMP", "TMP"]
            .iter()
            .filter_map(|name| self.raw(name).filter(|v| !v.is_empty()))
            .map(PathBuf::from)
            .find(|folder| folder.is_dir())
            .unwrap_or_else(|| PathBuf::from("/tmp"))
    }

    /// Whether ANTHROPIC_API_KEY gives a key: set, and not blank.
    pub fn gives_anthropic_key(&self) -> bool {
        !mm_kernel::text::strip(self.raw("ANTHROPIC_API_KEY").unwrap_or_default()).is_empty()
    }

    /// `TZ`, which no MailMind variable is: the zone the C library takes for the person's own. None when it is
    /// unset.
    pub fn zone(&self) -> Option<&str> {
        self.raw("TZ")
    }

    /// The database key the environment gives, if it gives one.
    pub fn db_key(&self) -> Option<Secret> {
        self.raw(DB_KEY).filter(|k| !k.is_empty()).map(|k| Secret::new(k.to_owned()))
    }

    /// Whether this process only reads, writing nothing to a mail server: MAILMIND_NOSYNC on, or a value it doesn't
    /// take, wins; else MAILMIND_PROFILE, unset or empty `full`, and a name that is no profile read-only, so it
    /// fails safe.
    pub fn read_only(&self) -> bool {
        let given = |name: &str| self.raw(name).unwrap_or_default().trim().to_lowercase();
        let nosync = given("MAILMIND_NOSYNC");
        if !["", "0", "false", "no", "off"].contains(&nosync.as_str()) {
            return true;
        }
        let profile = given("MAILMIND_PROFILE");
        !(profile.is_empty() || profile == "full")
    }

    /// Whether MAILMIND_TEST_CLOCK asks for the test clock and paused jobs: `paused` (in any case, with spaces around)
    /// yes, unset or empty no, and any other value a refusal to start, naming the variable alone. Whoever reads it
    /// heeds it only for a test's home.
    pub fn test_clock_paused(&self) -> Result<bool, String> {
        match self.raw(TEST_CLOCK).map(|v| v.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") => Ok(false),
            Some("paused") => Ok(true),
            Some(_) => Err(format!("{TEST_CLOCK} is paused or unset")),
        }
    }

    /// MAILMIND_TEST_NOW as set: where a test clock stands as the app starts, in ISO 8601.
    pub fn test_now(&self) -> Option<&str> {
        self.raw(TEST_NOW).filter(|v| !v.is_empty())
    }

    /// MAILMIND_LOG_LEVEL `debug`, in any case, with spaces around: debug lines at the terminal, never in the file.
    /// Unset, `info` or any other value, info.
    pub fn log_debug(&self) -> bool {
        self.raw("MAILMIND_LOG_LEVEL").unwrap_or_default().trim().eq_ignore_ascii_case("debug")
    }

    /// MAILMIND_RECONCILE_SECS: about how long reconcile takes to go round every account, in seconds, 0 for never.
    /// Unset, empty or not a whole number, 1800.
    pub fn reconcile_secs(&self) -> i64 {
        let given = self.raw("MAILMIND_RECONCILE_SECS").map(str::trim).filter(|v| !v.is_empty());
        given.and_then(|v| v.parse().ok()).unwrap_or(1800)
    }

    /// MAILMIND_EXPIRE_SECS: the seconds between the expiry rules' rounds, 0 or below for none. Unset, empty or not a
    /// whole number, 3600.
    pub fn expire_secs(&self) -> i64 {
        let given = self.raw("MAILMIND_EXPIRE_SECS").map(str::trim).filter(|v| !v.is_empty());
        given.and_then(|v| v.parse().ok()).unwrap_or(3600)
    }

    // The Assistant's.

    /// ANTHROPIC_API_KEY, without the spaces around it: None when unset or blank.
    pub fn anthropic_key(&self) -> Option<Secret> {
        let key = mm_kernel::text::strip(self.raw("ANTHROPIC_API_KEY").unwrap_or_default());
        (!key.is_empty()).then(|| Secret::new(key.to_owned()))
    }

    /// ANTHROPIC_BASE_URL: where API calls go, None for the API's own address.
    pub fn anthropic_base_url(&self) -> Option<String> {
        self.raw("ANTHROPIC_BASE_URL").filter(|url| !url.is_empty()).map(str::to_owned)
    }

    /// MAILMIND_MODEL: the Claude model every feature asks, without the space around it (`mm_kernel::text::strip`);
    /// None for the default when unset or blank.
    pub fn model(&self) -> Option<String> {
        let model = mm_kernel::text::strip(self.raw("MAILMIND_MODEL")?);
        (!model.is_empty()).then(|| model.to_owned())
    }

    /// MAILMIND_NO_SCHEMA on: free-form JSON rather than structured output. A value it doesn't take is off.
    pub fn no_schema(&self) -> bool {
        ["1", "true", "yes", "on"]
            .contains(&self.raw("MAILMIND_NO_SCHEMA").unwrap_or_default().trim().to_lowercase().as_str())
    }

    /// MAILMIND_NO_BATCHES on: a backlog is triaged one message at a time, at full price, rather than sent as a batch.
    /// A value it doesn't take is off.
    pub fn no_batches(&self) -> bool {
        ["1", "true", "yes", "on"]
            .contains(&self.raw("MAILMIND_NO_BATCHES").unwrap_or_default().trim().to_lowercase().as_str())
    }

    /// MAILMIND_NO_DRAFT_TICK on: draft no replies ahead. A value it doesn't take is on, which drafts nothing.
    pub fn no_draft_tick(&self) -> bool {
        !["", "0", "false", "no", "off"]
            .contains(&self.raw("MAILMIND_NO_DRAFT_TICK").unwrap_or_default().trim().to_lowercase().as_str())
    }

    /// PATH: the folders a program named alone is looked for in, as 1Password's `op` is.
    pub fn program_path(&self) -> Option<&str> {
        self.raw("PATH")
    }

    /// Every variable but those `withheld`, for the environment of a program the server starts (`op`).
    pub fn passed_on(&self, withheld: &[&str]) -> Vec<(String, String)> {
        let kept = self.vars.iter().filter(|(name, _)| !withheld.contains(&name.as_str()));
        kept.map(|(name, value)| (name.clone(), value.clone())).collect()
    }

    /// What MAILMIND_PROTON_BRIDGE_PASS and MAILMIND_PROTON_OP_ITEM say of the Proton Bridge's password: the password
    /// itself, before any other source, and the 1Password item that holds it. Each empty is unset.
    pub fn bridge(&self) -> mm_accounts::bridge::BridgeGiven {
        let given = |name: &str| self.raw(name).filter(|value| !value.is_empty());
        mm_accounts::bridge::BridgeGiven {
            password: given("MAILMIND_PROTON_BRIDGE_PASS").map(|password| Secret::new(password.to_owned())),
            op_item: given("MAILMIND_PROTON_OP_ITEM").map(str::to_owned),
        }
    }

    /// The variable an account's or a setting's credential names (`{"env": NAME}` in mailmind.config.json), as set.
    pub fn credential(&self, name: &str) -> Option<Secret> {
        self.raw(name).map(|value| Secret::new(value.to_owned()))
    }

    /// MAILMIND_MCP on: programs on this machine may read mail over MCP. A value it doesn't take is off.
    pub fn mcp(&self) -> bool {
        ["1", "true", "yes", "on"].contains(&self.raw(MCP).unwrap_or_default().trim().to_lowercase().as_str())
    }

    /// MAILMIND_WARM_FOLDERS, when set and not blank: on (or `all`) for every account, off for none, else the
    /// addresses it lists. Unset, each account's entry in the file decides.
    pub fn warm_folders(&self) -> Option<mm_mailbox::warm::Which> {
        mm_mailbox::warm::Which::read(self.raw("MAILMIND_WARM_FOLDERS"))
    }
}
