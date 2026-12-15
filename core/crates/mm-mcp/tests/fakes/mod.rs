//! The ports in memory: a store of messages by key, with what a test puts there, and what was asked of it.

#![allow(dead_code, clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use mm_kernel::errors::{Failure, Fault, Problem};
use mm_kernel::seams::{Clock, Moment, Secret};
use mm_mcp::arrivals::witness;
use mm_mcp::consumers::{Consumer, Consumers, New};
use mm_mcp::ports::{
    Account, CallTrail, ConsumerDocument, FolderSync, Found, Header, Mail, Opened, Said, Scan, Scanned, Slot,
    StoredMail,
};

pub const ADA: &str = "ada@example.test";
pub const BOB: &str = "bob@example.test";
/// 2027-01-15T08:00:00Z.
pub const NOW: i64 = 1_800_000_000;

#[derive(Debug)]
pub struct Frozen;

impl Clock for Frozen {
    fn now(&self) -> Moment {
        Moment::from_micros(NOW * 1_000_000)
    }
}

/// A message as the store knows it: gone when it has no header.
#[derive(Clone, Debug)]
pub struct Kept {
    pub account: String,
    pub identity: String,
    pub gone_at: Option<i64>,
    pub header: Option<Header>,
}

/// The stored mail, by key.
#[derive(Debug, Default)]
pub struct Stored(pub Mutex<BTreeMap<i64, Kept>>);

pub fn header(key: i64, account: &str) -> Header {
    Header {
        key,
        account: account.to_owned(),
        folder: "INBOX".to_owned(),
        from_name: Some("Linus".to_owned()),
        from_address: Some("linus@example.test".to_owned()),
        subject: Some(format!("Message {key}")),
        date: Some("2027-01-14T08:00:00+00:00".to_owned()),
        ts: Some(NOW - 86_400),
        message_id: Some(format!("<{key}@example.test>")),
        ..Header::default()
    }
}

impl Stored {
    pub fn put(&self, key: i64, account: &str) {
        self.put_header(header(key, account));
    }

    pub fn put_header(&self, header: Header) {
        let (key, account) = (header.key, header.account.clone());
        let identity = format!("<{key}@example.test>");
        self.0.lock().unwrap().insert(key, Kept { account, identity, gone_at: None, header: Some(header) });
    }

    pub fn gone(&self, key: i64, at: i64) {
        let mut kept = self.0.lock().unwrap();
        let one = kept.get_mut(&key).unwrap();
        (one.gone_at, one.header) = (Some(at), None);
    }

    fn headers(&self, accounts: &[String]) -> Vec<Header> {
        let kept = self.0.lock().unwrap();
        kept.values().filter_map(|one| one.header.clone()).filter(|one| accounts.contains(&one.account)).collect()
    }
}

impl StoredMail for Stored {
    fn newest_copy(&self, accounts: &[String], key: i64) -> Result<Option<(i64, Header)>, Fault> {
        Ok(self.headers(accounts).into_iter().find(|one| one.key == key).map(|one| (key, one)))
    }

    fn at(&self, accounts: &[String], rows: &[i64]) -> Result<Vec<Header>, Fault> {
        Ok(self.headers(accounts).into_iter().filter(|one| rows.contains(&one.key)).collect())
    }

    fn conversation(&self, account: &str, thread: &str, limit: usize) -> Result<(Vec<Said>, usize), Fault> {
        let its = self.headers(&[account.to_owned()]).into_iter().filter(|one| one.thread.as_deref() == Some(thread));
        let mut all: Vec<Said> = its.map(|header| Said { text: header.snippet.clone(), header }).collect();
        let many = all.len();
        Ok((all.split_off(many.saturating_sub(limit)), many))
    }

    fn scan(&self, scan: &Scan<'_>) -> Result<Scanned, Fault> {
        let kept = self.0.lock().unwrap();
        let who = |one: &Kept| witness(&one.account, &one.identity);
        let slot = |(key, one): (&i64, &Kept)| Slot {
            key: *key,
            witness: who(one),
            gone_at: one.gone_at,
            header: one.header.clone(),
        };
        let its: Vec<(&i64, &Kept)> = kept.iter().filter(|(_, one)| scan.accounts.contains(&one.account)).collect();
        let wanted = |one: &Kept| match (&one.header, scan.since) {
            (Some(header), Some(since)) => header.ts.unwrap_or(0) == 0 || header.ts >= Some(since),
            _ => true,
        };
        Ok(Scanned {
            witness: its.iter().find(|(key, _)| **key == scan.after).map(|(_, one)| who(one)),
            newest: its.last().map(|(key, one)| (**key, who(one))),
            above: its
                .iter()
                .filter(|(key, one)| **key > scan.after && wanted(one))
                .take(scan.limit)
                .map(|one| slot(*one))
                .collect(),
            owed: its.iter().filter(|(key, _)| scan.owed.contains(key)).map(|one| slot(*one)).collect(),
        })
    }

    fn syncs(&self, accounts: &[String]) -> Result<Vec<FolderSync>, Fault> {
        let sync = |account: &String, folder: &str, failing: Option<&str>| FolderSync {
            account: account.clone(),
            folder: folder.to_owned(),
            synced_at: Some("2027-01-15T07:59:00+00:00".to_owned()),
            failing: failing.map(str::to_owned),
        };
        Ok(accounts
            .iter()
            .flat_map(|account| [sync(account, "INBOX", Some("unreachable")), sync(account, "Bin", None)])
            .collect())
    }
}

/// The mail the tools read: these accounts, and this body for each message.
#[derive(Debug, Default)]
pub struct Post {
    pub stored: Stored,
    pub accounts: Mutex<Vec<String>>,
    pub text: Mutex<String>,
    /// What each search was asked: its accounts, then its query.
    pub searched: Mutex<Vec<(Vec<String>, String)>>,
}

impl Mail for Post {
    fn accounts(&self) -> Result<Vec<Account>, Fault> {
        let one = |address: &String| Account { address: address.clone(), name: None, kind: "imap".to_owned() };
        Ok(self.accounts.lock().unwrap().iter().map(one).collect())
    }

    fn role(&self, _account: &str, folder: &str) -> String {
        match folder {
            "INBOX" => "inbox",
            "Bin" => "trash",
            _ => "custom",
        }
        .to_owned()
    }

    fn stored(&self) -> &dyn StoredMail {
        &self.stored
    }

    fn search(&self, accounts: &[String], query: &str, limit: usize, _offset: usize) -> Result<Found, Failure> {
        if query == "\"" {
            return Err(Problem::refused("bad query").into());
        }
        if query == "broken" {
            return Err(Fault::new("OperationalError").into());
        }
        self.searched.lock().unwrap().push((accounts.to_vec(), query.to_owned()));
        let mut headers = self.stored.headers(accounts);
        let more = headers.len() > limit;
        headers.truncate(limit);
        Ok(Found { headers, more })
    }

    fn open(&self, accounts: &[String], key: i64) -> Result<Option<Opened>, Failure> {
        let found = self.stored.newest_copy(accounts, key)?;
        let text = self.text.lock().unwrap().clone();
        Ok(found.map(|(_, header)| Opened {
            header,
            text,
            to: "Ada <ada@example.test>".to_owned(),
            ..Opened::default()
        }))
    }
}

/// The consumers' document.
#[derive(Debug, Default)]
pub struct Document(pub Mutex<Option<String>>);

impl ConsumerDocument for Document {
    fn read(&self) -> Result<Option<String>, Fault> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn change(&self, change: &mut dyn FnMut(Option<&str>) -> Option<String>) -> Result<(), Fault> {
        let mut kept = self.0.lock().unwrap();
        if let Some(text) = change(kept.as_deref()) {
            *kept = Some(text);
        }
        Ok(())
    }
}

/// The record of calls, which can be made to fail.
#[derive(Debug, Default)]
pub struct Trail {
    pub calls: Mutex<Vec<(String, String)>>,
    pub full: Mutex<bool>,
}

impl CallTrail for Trail {
    fn called(&self, consumer: &str, tool: &str) -> Result<(), Fault> {
        if *self.full.lock().unwrap() {
            return Err(Fault::new("DiskFull"));
        }
        self.calls.lock().unwrap().push((consumer.to_owned(), tool.to_owned()));
        Ok(())
    }

    fn last_calls(&self) -> Result<BTreeMap<String, String>, Fault> {
        Ok(BTreeMap::new())
    }
}

pub fn consumers() -> (Arc<Document>, Consumers) {
    let document = Arc::new(Document::default());
    (document.clone(), Consumers::new(document))
}

pub fn add(consumers: &Consumers, name: &str, token: &str, accounts: &[&str], trash: bool) -> Result<(), Failure> {
    let accounts: Vec<String> = accounts.iter().map(|one| (*one).to_owned()).collect();
    consumers.add(&New {
        id: &format!("id-of-{name}"),
        name,
        token: &Secret::new(token.to_owned()),
        accounts: &accounts,
        trash,
        created: "2027-01-15T08:00:00+00:00",
    })
}

/// A consumer that may read `accounts`.
pub fn consumer(accounts: &[&str]) -> Consumer {
    let (_, consumers) = consumers();
    add(&consumers, "watcher", "t", accounts, false).unwrap();
    consumers.all().unwrap().remove(0)
}

pub fn said(failure: Failure) -> String {
    match failure {
        Failure::Problem(problem) => problem.said,
        Failure::Fault(fault) => format!("fault {}", fault.class),
    }
}

pub fn keys(headers: &[Header]) -> Vec<i64> {
    headers.iter().map(|one| one.key).collect()
}

pub fn set(of: &[&str]) -> BTreeSet<String> {
    of.iter().map(|one| (*one).to_owned()).collect()
}
