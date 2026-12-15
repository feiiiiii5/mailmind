//! MailMind as an MCP server (`mm_mcp`), bound: its tools over the stored mail, the Directory's accounts, the
//! search's own grammar and the Mailbox's body fetch; who may call them; and the accounts' Trash synced where a
//! consumer needs it.
//!
//! A read here changes nothing. A message is never opened as the reader opens one (`Bodies::message_body`), which
//! takes a draft in hand; its body is fetched as a prefetch does, from a folder opened read-only, which marks nothing
//! read.

use std::collections::BTreeSet;
use std::sync::Arc;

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
/// Requests answered at once; another waits. Each can hold an account's connection as its body comes down.
const AT_ONCE: usize = 4;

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
        let mail = Arc::new(ServedMail { database, directory, fetch, roles: ListedRoles(folders), zone });
        Mcp {
            consumers,
            protocol: Arc::new(Protocol::new(Tools::new(mail, clock), trail, env!("CARGO_PKG_VERSION"))),
            room: Arc::new(Semaphore::new(AT_ONCE)),
        }
    }
}

/// The mail the tools read.
#[derive(Debug)]
struct ServedMail {
    database: Arc<Database>,
    directory: Arc<Directory>,
    fetch: Arc<dyn BodyFetch>,
    roles: ListedRoles,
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
        let Some(raw) = self.fetch.fetch(row).map_err(failure_of)? else { return Ok(None) };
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

/// The accounts, in lowercase, whose Trash a consumer needs. None when who they are can't be read: the round goes on.
pub(crate) fn needing_trash(consumers: Option<&Consumers>) -> BTreeSet<String> {
    let needing = consumers.map(Consumers::needing_trash).transpose();
    needing
        .unwrap_or_else(|fault| {
            log::warning(TAG, "which accounts' Trash to sync couldn't be read", &[], Some(fault.class));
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
