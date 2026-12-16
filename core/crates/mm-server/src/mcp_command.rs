//! `mailmind-server mcp …`: which programs may read mail over MCP (`mcp_door`), kept by hand.
//!
//! - `add NAME --account ADDRESS… [--trash] --to FILE`: a new one, which may read the accounts named and no other. Its
//!   token is written to FILE, which must not be there yet and which its owner alone can read, and is shown nowhere:
//!   MailMind keeps only its digest, so a token lost is replaced by revoking its program and adding it again. With
//!   `--trash` those accounts' Trash is synced too, so it hears of mail that was deleted.
//! - `list`: each one, the accounts it may read, and when it last asked anything.
//! - `revoke NAME`: one that may ask no more, from its next request.
//! - `serve [PORT]`: the server for those programs alone, with no page, for while no app is open. `main` runs it
//!   (`Mode::Programs`).
//!
//! The first three work while the server runs, which reads who they are at each request, and need the database there
//! already, at this version: they make and upgrade none. A webmail install has none of this.
//!
//! It exits 0 when it did what was asked, 1 when it couldn't, and 2 when what was asked isn't something it does.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use mm_accounts::Directory;
use mm_kernel::errors::Failure;
use mm_kernel::seams::{Clock, Secret};
use mm_kernel::when;
use mm_mcp::consumers::{Consumers, New};
use mm_mcp::ports::CallTrail;
use mm_store::mcp::McpRecords;
use mm_store::{ConfigFile, Database, schema};

use crate::app::Seams;
use crate::environment::{Environment, MCP};

/// What `mcp serve` was given: the port it names, the server's own for none, or None when it isn't that.
pub fn serves(args: &[String], usual: u16) -> Option<u16> {
    match args {
        [serve] if serve == "serve" => Some(usual),
        [serve, port] if serve == "serve" => port.parse().ok(),
        _ => None,
    }
}

const USAGE: &str = "usage: mailmind-server mcp add NAME --account ADDRESS [--account ADDRESS…] [--trash] --to FILE, \
                     mailmind-server mcp list, mailmind-server mcp revoke NAME, or mailmind-server mcp serve [PORT]";

/// Why nothing was done.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Cannot(String),
    Usage(String),
}

impl Refused {
    pub fn code(&self) -> u8 {
        match self {
            Refused::Cannot(_) => 1,
            Refused::Usage(_) => 2,
        }
    }

    pub fn words(&self) -> &str {
        match self {
            Refused::Cannot(said) | Refused::Usage(said) => said,
        }
    }
}

fn cannot(said: impl Into<String>) -> Refused {
    Refused::Cannot(said.into())
}

/// `mailmind-server mcp …` as the process runs it: `args` are what follow `mcp`.
pub fn main(args: &[String]) -> ExitCode {
    let environment = Environment::of_process();
    let seams = environment.settings().and_then(|settings| crate::real::seams_for(&environment, &settings));
    let mut say = |line: &str| {
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    };
    match seams.map_err(Refused::Cannot).and_then(|seams| run(args, &environment, &seams, &mut say)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(refused) => {
            eprintln!("mailmind-server: {}", refused.words());
            ExitCode::from(refused.code())
        }
    }
}

/// A command as asked.
enum Asked {
    Add { name: String, accounts: Vec<String>, trash: bool, to: PathBuf },
    List,
    Revoke(String),
}

fn asked(args: &[String]) -> Option<Asked> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        ["list"] => Some(Asked::List),
        ["revoke", name] => Some(Asked::Revoke(name.to_owned())),
        ["add", name, ref rest @ ..] if !name.starts_with('-') => {
            let (mut accounts, mut trash, mut to) = (Vec::new(), false, None);
            let mut rest = rest.iter();
            while let Some(flag) = rest.next() {
                match *flag {
                    "--trash" if !trash => trash = true,
                    "--account" => accounts.push((*rest.next()?).to_owned()),
                    "--to" if to.is_none() => to = Some(PathBuf::from(rest.next()?)),
                    _ => return None,
                }
            }
            Some(Asked::Add { name: name.to_owned(), accounts, trash, to: to? })
                .filter(|asked| matches!(asked, Asked::Add { accounts, .. } if !accounts.is_empty()))
        }
        _ => None,
    }
}

/// Do what `args` ask, over the data `environment` names, saying it through `say`.
pub fn run(
    args: &[String],
    environment: &Environment,
    seams: &Seams,
    say: &mut dyn FnMut(&str),
) -> Result<(), Refused> {
    let asked = asked(args).ok_or_else(|| Refused::Usage(USAGE.to_owned()))?;
    if environment.sign_in().map_err(Refused::Cannot)?.is_some() {
        return Err(cannot("a webmail install's mail is each person's own: no program reads it over MCP"));
    }
    let settings = environment.settings().map_err(Refused::Cannot)?;
    let path = settings.db();
    const NOT_READY: &str =
        "the database isn't at this version: start mailmind-server, or mailmind-server mcp serve, then ask again";
    if seams.outside.open(&path).is_err() || !path.is_file() {
        return Err(cannot(
            "there is no database yet: start mailmind-server, or mailmind-server mcp serve, then ask again",
        ));
    }
    let key = crate::database_version::existing_key(environment, seams).map_err(Refused::Cannot)?;
    let database = Arc::new(Database::new(path, key, seams.outside.clone()));
    if database.version().map_err(|_| cannot("the database can't be read"))? != Some(schema::VERSION) {
        return Err(cannot(NOT_READY));
    }
    let records = Arc::new(McpRecords::new(database, seams.clock.clone()));
    let consumers = Consumers::new(records.clone());
    match asked {
        Asked::List => list(&consumers, &*records, say),
        Asked::Revoke(name) => {
            if !consumers.revoke(&name).map_err(said)? {
                return Err(cannot("there is no program of that name: mailmind-server mcp list names them"));
            }
            say(&format!("Revoked {name}: its token opens nothing now."));
            Ok(())
        }
        Asked::Add { name, accounts, trash, to } => {
            let config = Arc::new(ConfigFile::new(settings.config(), seams.outside.clone()));
            let directory = Directory::new(config, seams.keychain.clone(), seams.clock.clone());
            let accounts = known(&directory, &accounts)?;
            seams.outside.open(&to).map_err(|_| cannot("the token's file can't be written"))?;
            add(&consumers, &*seams.clock, &name, &accounts, trash, &to)?;
            say(&format!("Added {name}: it may read {}. Its token is in {}.", accounts.join(", "), to.display()));
            if !environment.mcp() {
                say(&format!(
                    "{MCP} is off here: programs are answered by mailmind-server mcp serve, or by mailmind-server \
                     started with {MCP}=1."
                ));
            }
            Ok(())
        }
    }
}

fn said(failure: Failure) -> Refused {
    match failure {
        Failure::Problem(problem) => cannot(problem.said),
        Failure::Fault(fault) => cannot(format!("who may read the mail can't be read or kept ({})", fault.class)),
    }
}

/// Each of `asked` as the Directory writes it, once: every one must be an account MailMind reads.
fn known(directory: &Directory, asked: &[String]) -> Result<Vec<String>, Refused> {
    let accounts = directory.accounts().map_err(|_| cannot("mailmind.config.json can't be read"))?;
    let mut named: Vec<String> = Vec::new();
    for address in asked {
        let found = accounts.iter().find(|account| account.email.eq_ignore_ascii_case(address));
        let found = found.ok_or_else(|| cannot(format!("{address} isn't an account MailMind reads")))?;
        if !named.contains(&found.email) {
            named.push(found.email.clone());
        }
    }
    Ok(named)
}

/// The token is on the disk before anyone may use it, and gone again where its program couldn't be added.
fn add(
    consumers: &Consumers,
    clock: &dyn Clock,
    name: &str,
    accounts: &[String],
    trash: bool,
    to: &Path,
) -> Result<(), Refused> {
    const NO_RANDOM: &str = "the system's random source failed";
    let token = Secret::new(crate::perimeter::new_token().map_err(|_| cannot(NO_RANDOM))?);
    let id = crate::bound::drawn(8).map_err(|_| cannot(NO_RANDOM))?;
    let id = format!("c{}", id.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    let line = zeroize::Zeroizing::new(format!("{}\n", token.expose()));
    crate::sealed_keychain::write_private(to, line.as_bytes()).map_err(|error| match error.kind() {
        std::io::ErrorKind::AlreadyExists => cannot("the token's file is there already: name a new one"),
        _ => cannot("the token's file can't be written"),
    })?;
    let created = when::iso(clock.now());
    let new = New { id: &id, name, token: &token, accounts, trash, created: &created };
    consumers.add(&new).map_err(|failure| {
        let _ = std::fs::remove_file(to);
        said(failure)
    })
}

fn list(consumers: &Consumers, trail: &dyn CallTrail, say: &mut dyn FnMut(&str)) -> Result<(), Refused> {
    let all = consumers.all().map_err(|fault| said(fault.into()))?;
    if all.is_empty() {
        say("No program may read mail over MCP.");
        return Ok(());
    }
    let last = trail.last_calls().map_err(|fault| said(fault.into()))?;
    for one in all {
        let reads = if one.accounts.is_empty() { "no account".to_owned() } else { one.accounts.join(", ") };
        let trash = if one.trash { ", with their Trash" } else { "" };
        let asked = last.get(&one.id).map_or("never in the last 30 days".to_owned(), |at| format!("last at {at}"));
        say(&format!("{}: reads {reads}{trash}; added {}; asked {asked}", one.name, one.created));
    }
    Ok(())
}
