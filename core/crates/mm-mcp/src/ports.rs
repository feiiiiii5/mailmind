//! What the tools need of the world: the mail as it is stored, a body from its server where it isn't, the accounts as
//! they are now, and a record of each call.
//!
//! Every read of mail is given the accounts it may read, and gives nothing of another: an empty list reads nothing.

use std::collections::BTreeMap;
use std::fmt;

use mm_kernel::errors::{Failure, Fault};

/// An account a consumer may read, as the Directory knows it now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub address: String,
    /// The name its person gave it.
    pub name: Option<String>,
    /// `gmail`, `proton`, `imap` and the rest.
    pub kind: String,
}

/// A stored copy of a message, as a list of messages says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    /// The message's key: the same for each of its copies, whichever folder each is in.
    pub key: i64,
    pub account: String,
    pub folder: String,
    pub from_name: Option<String>,
    pub from_address: Option<String>,
    /// To and Cc, as one text.
    pub recipients: Option<String>,
    pub subject: Option<String>,
    /// When it says it was sent, in ISO 8601.
    pub date: Option<String>,
    /// The same, in seconds since 1970: 0 or None where it gives no date that reads.
    pub ts: Option<i64>,
    pub snippet: Option<String>,
    pub message_id: Option<String>,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub junk: bool,
    pub has_attachments: bool,
    pub thread: Option<String>,
}

/// A message in a conversation: its text where MailMind has it already.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub header: Header,
    pub text: Option<String>,
}

/// A file a message carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub content_type: String,
    pub size: usize,
    /// It shows in the text, as a picture does, rather than beside it.
    pub inline: bool,
}

/// A message opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    pub header: Header,
    /// Its text, or its HTML's.
    pub text: String,
    /// It has more text than `text` holds.
    pub cut: bool,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub files: Vec<File>,
}

/// How a folder's syncs stand.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderSync {
    pub account: String,
    pub folder: String,
    /// When its mail was last read from the server.
    pub synced_at: Option<String>,
    /// The kind of failure the syncs since have met, for an Inbox: none is kept of another folder's.
    pub failing: Option<String>,
}

/// A page of what a search finds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub headers: Vec<Header>,
    pub more: bool,
}

/// What a scan for new mail asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan<'a> {
    pub accounts: &'a [String],
    /// The keys above this one, at most `limit` of them, in order.
    pub after: i64,
    pub limit: usize,
    /// And these, whatever they are above.
    pub owed: &'a [i64],
    /// Leave out, of the keys above `after`, mail dated before this, in seconds since 1970. Mail with no date that
    /// reads stays, and so does a key with no copy.
    pub since: Option<i64>,
}

/// What a scan finds, all of it as it stood at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scanned {
    /// Who the key `after` is (`arrivals::witness`), None where `accounts` have no such key.
    pub witness: Option<u64>,
    /// The accounts' newest key and who it is, None where they have none.
    pub newest: Option<(i64, u64)>,
    pub above: Vec<Slot>,
    /// Those of `owed` still known, in order.
    pub owed: Vec<Slot>,
}

/// A message's key, and its copy where it has one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slot {
    pub key: i64,
    pub witness: u64,
    /// When its last copy went, in seconds since 1970.
    pub gone_at: Option<i64>,
    pub header: Option<Header>,
}

/// The mail as the store keeps it.
pub trait StoredMail: Send + Sync + fmt::Debug {
    /// The copy of message `key` to read, in one of `accounts`: its Inbox's first, one on its way out last. The row's
    /// number stays in the core.
    fn newest_copy(&self, accounts: &[String], key: i64) -> Result<Option<(i64, Header)>, Fault>;
    /// These rows as they are now, in their order: one gone, or outside `accounts`, is left out.
    fn at(&self, accounts: &[String], rows: &[i64]) -> Result<Vec<Header>, Fault>;
    /// The newest `limit` messages of the conversation `thread` of `account`, oldest first, each once, and how many
    /// there are in all.
    fn conversation(&self, account: &str, thread: &str, limit: usize) -> Result<(Vec<Said>, usize), Fault>;
    fn scan(&self, scan: &Scan<'_>) -> Result<Scanned, Fault>;
    /// How each folder of `accounts` read so far stands.
    fn syncs(&self, accounts: &[String]) -> Result<Vec<FolderSync>, Fault>;
}

/// What the tools read, the store's mail and what is past it.
pub trait Mail: Send + Sync + fmt::Debug {
    /// Every account MailMind may use now: one removed or disabled isn't among them.
    fn accounts(&self) -> Result<Vec<Account>, Fault>;
    /// The part a folder plays: `inbox`, `trash`, `sent`, `custom` and the rest.
    fn role(&self, account: &str, folder: &str) -> String;
    fn stored(&self) -> &dyn StoredMail;
    /// What `query` finds in `accounts`. A query the index won't take is refused.
    fn search(&self, accounts: &[String], query: &str, limit: usize, offset: usize) -> Result<Found, Failure>;
    /// Message `key` of `accounts`, its body read from its server first where it isn't stored, marking nothing read.
    /// None where they hold no such message.
    fn open(&self, accounts: &[String], key: i64) -> Result<Option<Opened>, Failure>;
}

/// What is kept of who may ask: one text, which `consumers` writes and reads.
pub trait ConsumerDocument: Send + Sync + fmt::Debug {
    fn read(&self) -> Result<Option<String>, Fault>;
    /// Read it and keep what `change` makes of it, in one write block, so two changes at once lose neither. When
    /// `change` makes nothing, nothing is written.
    fn change(&self, change: &mut dyn FnMut(Option<&str>) -> Option<String>) -> Result<(), Fault>;
}

/// The record of who called what, and when: never what was asked or answered.
pub trait CallTrail: Send + Sync + fmt::Debug {
    fn called(&self, consumer: &str, tool: &str) -> Result<(), Fault>;
    /// When each consumer, by its id, last called anything.
    fn last_calls(&self) -> Result<BTreeMap<String, String>, Fault>;
}
