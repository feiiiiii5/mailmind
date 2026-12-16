//! MailMind as an MCP server (`mm_mcp`), bound: its tools over the stored mail, the Directory's accounts, the
//! search's own grammar and the Mailbox's body fetch; who may call them; and the accounts' Trash synced where a
//! consumer needs it.
//!
//! A read here changes nothing. A message is never opened as the reader opens one (`Bodies::message_body`), which
//! takes a draft in hand; its body is fetched as a prefetch does, from a folder opened read-only, which marks nothing
//! read.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use mm_accounts::Directory;
use mm_accounts::ports::{AccountChange, AccountEvents};
use mm_content::mime;
use mm_discovery::ports::FolderRoles;
use mm_discovery::query::QuerySpec;
use mm_discovery::search::placed;
use mm_kernel::errors::{Failure, Fault, Kind, Problem};
use mm_kernel::log;
use mm_kernel::seams::Clock;
use mm_kernel::zone::Zone;
use mm_mailbox::bodies::failure_of;
use mm_mailbox::folders::Folders;
use mm_mailbox::ports::BodyFetch;
use mm_mcp::consumers::Consumers;
use mm_mcp::ports::{Account, File, Found, Mail, Opened, StoredMail};
use mm_mcp::protocol::Protocol;
use mm_mcp::tools::Tools;
use mm_store::Database;
use mm_store::mcp::McpRecords;
use tokio::sync::Semaphore;

use crate::bound::ListedRoles;

const TAG: &str = "mcp";
const POISONED: Fault = Fault::new("PoisonedLock");
/// Requests answered at once; another waits.
const AT_ONCE: usize = 8;
/// Of those, how many may fetch a body from a mail server: each may wait a minute and more on one that doesn't answer,
/// and the rest, which read only what is stored, mustn't wait for it too.
const FETCHES: usize = 4;
/// How long one more fetch waits for another to end, less than a request waits for its turn (`mcp_door`).
const FETCH_WAIT: Duration = Duration::from_secs(5);

/// What the door (`mcp_door`) answers with: None in an App while MAILMIND_MCP is off.
#[derive(Debug)]
pub struct Mcp {
    pub consumers: Arc<Consumers>,
    pub protocol: Arc<Protocol>,
    pub(crate) room: Arc<Semaphore>,
}

/// What an `Mcp` is made of.
pub(crate) struct McpParts {
    pub database: Arc<Database>,
    pub directory: Arc<Directory>,
    pub folders: Arc<Folders>,
    pub fetch: Arc<dyn BodyFetch>,
    pub clock: Arc<dyn Clock>,
    pub zone: Arc<dyn Zone>,
}

/// Who may call the tools, as the database keeps them.
pub(crate) fn consumers(database: &Arc<Database>, clock: &Arc<dyn Clock>) -> Arc<Consumers> {
    Arc::new(Consumers::new(Arc::new(McpRecords::new(database.clone(), clock.clone()))))
}

impl Mcp {
    pub(crate) fn assemble(parts: McpParts, consumers: Arc<Consumers>) -> Mcp {
        let McpParts { database, directory, folders, fetch, clock, zone } = parts;
        let trail = Arc::new(McpRecords::new(database.clone(), clock.clone()));
        let roles = ServedRoles { listed: ListedRoles(folders), directory: directory.clone() };
        let mail = Arc::new(ServedMail { database, directory, fetch, fetches: Fetches::default(), roles, zone });
        Mcp {
            consumers,
            protocol: Arc::new(Protocol::new(Tools::new(mail), trail, env!("CARGO_PKG_VERSION"))),
            room: Arc::new(Semaphore::new(AT_ONCE)),
        }
    }
}

/// The part each folder plays: as its server's LIST said last, and Trash for the one the account names, which is the one
/// its mail is deleted to whatever the server calls it.
#[derive(Debug)]
struct ServedRoles {
    listed: ListedRoles,
    directory: Arc<Directory>,
}

impl FolderRoles for ServedRoles {
    fn role(&self, account: &str, folder: &str) -> String {
        let listed = self.listed.role(account, folder);
        let named = || matches!(self.directory.get(account), Ok(Some(its)) if its.trash == folder);
        if listed == "custom" && named() { "trash".to_owned() } else { listed }
    }

    fn role_by_name(&self, folder: &str) -> String {
        self.listed.role_by_name(folder)
    }
}

/// The bodies being fetched now.
#[derive(Debug, Default)]
struct Fetches {
    going: Mutex<usize>,
    ended: Condvar,
}

/// One of them, until it drops.
struct Fetch<'a>(&'a Fetches);

impl Fetches {
    /// A place among them, waited for as long as `FETCH_WAIT`.
    fn begin(&self) -> Result<Fetch<'_>, Failure> {
        let going = self.going.lock().map_err(|_| POISONED)?;
        let (mut going, waited) =
            self.ended.wait_timeout_while(going, FETCH_WAIT, |going| *going >= FETCHES).map_err(|_| POISONED)?;
        if waited.timed_out() {
            let said = "other messages are still being fetched from their mail servers: ask again in a moment";
            return Err(Problem::new(Kind::Busy, said).into());
        }
        *going += 1;
        Ok(Fetch(self))
    }
}

impl Drop for Fetch<'_> {
    fn drop(&mut self) {
        if let Ok(mut going) = self.0.going.lock() {
            *going -= 1;
        }
        self.0.ended.notify_one();
    }
}

/// The mail the tools read.
#[derive(Debug)]
struct ServedMail {
    database: Arc<Database>,
    directory: Arc<Directory>,
    fetch: Arc<dyn BodyFetch>,
    fetches: Fetches,
    roles: ServedRoles,
    /// A date in a query that names no zone is in this one, as it is in the page's own search.
    zone: Arc<dyn Zone>,
}

impl Mail for ServedMail {
    fn accounts(&self) -> Result<Vec<Account>, Fault> {
        let accounts = self.directory.accounts()?.into_iter();
        Ok(accounts.map(|a| Account { address: a.email, name: a.alias, kind: a.kind }).collect())
    }

    fn role(&self, account: &str, folder: &str) -> String {
        self.roles.role(account, folder)
    }

    fn stored(&self) -> &dyn StoredMail {
        &*self.database
    }

    fn search(&self, accounts: &[String], query: &str, limit: usize, offset: usize) -> Result<Found, Failure> {
        let spec = QuerySpec::parse(query, |wall| placed(&*self.zone, wall));
        let found = self.database.mcp_search(&spec, accounts, limit, offset, &self.roles)?;
        Ok(found.ok_or_else(|| Problem::refused("bad query"))?)
    }

    fn open(&self, accounts: &[String], key: i64) -> Result<Option<Opened>, Failure> {
        let Some((row, _)) = self.database.newest_copy(accounts, key)? else { return Ok(None) };
        let fetching = if self.database.mcp_body_stored(row)? { None } else { Some(self.fetches.begin()?) };
        let fetched = self.fetch.fetch(row);
        drop(fetching);
        let Some(raw) = fetched.map_err(failure_of)? else { return Ok(None) };
        if raw.is_empty() {
            return Err(Problem::new(Kind::Unreachable, "its mail server didn't give this message").into());
        }
        // Read after the body, which says whether it carries files.
        let Some(header) = self.database.at(accounts, &[row])?.pop() else { return Ok(None) };
        let parsed = mime::parse(&raw);
        let text = mime::body_text_of(&parsed);
        Ok(Some(Opened {
            header,
            cut: text.chars().count() >= mime::FTS_CAP,
            text: mime::tidied(&text),
            files: parsed
                .attachments
                .into_iter()
                .map(|a| File { name: a.filename, content_type: a.content_type, size: a.size, inline: a.is_inline })
                .collect(),
            to: parsed.to,
            cc: parsed.cc,
            reply_to: parsed.reply_to,
        }))
    }
}

/// The accounts a consumer reads, in lowercase, and whether its Trash is needed. None when who they are can't be read:
/// the round goes on.
pub(crate) fn accounts_read(consumers: Option<&Consumers>) -> BTreeMap<String, bool> {
    let read = consumers.map(Consumers::accounts_read).transpose();
    read.unwrap_or_else(|fault| {
        log::warning(TAG, "which accounts programs read couldn't be read", &[], Some(fault.class));
        None
    })
    .unwrap_or_default()
}

/// What happened to an account, heard by whoever heard it before, and an account removed then taken from every
/// consumer, so one added again under its address is read by none of them. With MAILMIND_MCP off too: they are kept.
#[derive(Debug)]
pub(crate) struct ConsumersHeard {
    pub first: Arc<dyn AccountEvents>,
    pub consumers: Arc<Consumers>,
}

impl AccountEvents for ConsumersHeard {
    fn publish(&self, change: AccountChange) {
        let removed = match &change {
            AccountChange::Removed(email) => Some(email.clone()),
            _ => None,
        };
        self.first.publish(change);
        if let Some(Err(failure)) = removed.map(|email| self.consumers.account_removed(&email)) {
            let class = match failure {
                Failure::Fault(fault) => fault.class,
                Failure::Problem(_) => "Problem",
            };
            log::error(TAG, "an account removed is still named by a consumer", &[], Some(class));
        }
    }
}
