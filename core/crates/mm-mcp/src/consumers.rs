//! Who may ask: each consumer has a name, a token of its own and the accounts it may read.
//!
//! A token is kept only as its SHA-256, which is enough to know it again and nothing to anyone who reads it: a token is
//! 32 random bytes, so there is no guessing one from its digest. Every account a consumer may read is named: a consumer
//! with none reads nothing, and one whose account was removed doesn't read it again when it is added back.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use mm_kernel::errors::{Failure, Fault, Problem};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::ports::ConsumerDocument;

/// The longest a consumer's name may be.
const NAME_LONGEST: usize = 40;
/// The most consumers there may be.
const MOST: usize = 50;
/// The document is there and isn't a list of consumers: nobody is let in, and it isn't written over.
const UNREADABLE: Fault = Fault::new("ConsumersUnreadable");

/// A program or an agent that may read mail.
#[derive(Clone, PartialEq, Eq)]
pub struct Consumer {
    /// What the record of its calls names it by.
    pub id: String,
    pub name: String,
    /// The accounts it may read, by address.
    pub accounts: Vec<String>,
    /// It needs mail that was deleted, so its accounts' Trash is synced with their Inbox.
    pub trash: bool,
    pub created: String,
    digest: String,
}

/// Never the digest: it says nothing useful, and a log is no place for it.
impl fmt::Debug for Consumer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Consumer").field("id", &self.id).finish_non_exhaustive()
    }
}

impl Consumer {
    /// Those of `known` it may read, as `known` writes them.
    pub fn reads(&self, known: impl IntoIterator<Item = String>) -> Vec<String> {
        known.into_iter().filter(|address| named(&self.accounts, address)).collect()
    }
}

/// A consumer as it is added: the id and the token are drawn by whoever adds it.
#[derive(Debug)]
pub struct New<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub token: &'a mm_kernel::seams::Secret,
    pub accounts: &'a [String],
    pub trash: bool,
    pub created: &'a str,
}

fn named(accounts: &[String], address: &str) -> bool {
    accounts.iter().any(|account| account.eq_ignore_ascii_case(address))
}

fn digest_of(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Whether two digests are one, in a time that says nothing of where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && std::hint::black_box(a.bytes().zip(b.bytes()).fold(0, |differ, (a, b)| differ | (a ^ b))) == 0
}

fn read(text: Option<&str>) -> Result<Vec<Consumer>, Fault> {
    let Some(text) = text else { return Ok(Vec::new()) };
    let kept: Value = serde_json::from_str(text).map_err(|_| UNREADABLE)?;
    kept.get("consumers").and_then(Value::as_array).ok_or(UNREADABLE)?.iter().map(one).collect()
}

fn one(kept: &Value) -> Result<Consumer, Fault> {
    let text = |name: &str| kept.get(name).and_then(Value::as_str).map(str::to_owned).ok_or(UNREADABLE);
    let accounts = kept.get("accounts").and_then(Value::as_array).ok_or(UNREADABLE)?;
    Ok(Consumer {
        id: text("id")?,
        name: text("name")?,
        digest: text("token_sha256")
            .and_then(|digest| if digest.len() == 64 { Ok(digest) } else { Err(UNREADABLE) })?,
        accounts: accounts
            .iter()
            .map(|account| account.as_str().map(str::to_owned).ok_or(UNREADABLE))
            .collect::<Result<_, _>>()?,
        trash: kept.get("trash").and_then(Value::as_bool).ok_or(UNREADABLE)?,
        created: text("created")?,
    })
}

fn written(consumers: &[Consumer]) -> String {
    let each = consumers.iter().map(|c| {
        json!({"id": c.id, "name": c.name, "token_sha256": c.digest, "accounts": c.accounts, "trash": c.trash,
               "created": c.created})
    });
    json!({"consumers": each.collect::<Vec<_>>()}).to_string()
}

/// Every consumer there is, read afresh each time: one added or revoked by another process counts from the next call.
#[derive(Debug)]
pub struct Consumers {
    kept: Arc<dyn ConsumerDocument>,
}

impl Consumers {
    pub fn new(kept: Arc<dyn ConsumerDocument>) -> Consumers {
        Consumers { kept }
    }

    pub fn all(&self) -> Result<Vec<Consumer>, Fault> {
        read(self.kept.read()?.as_deref())
    }

    /// The consumer whose token this is.
    pub fn with_token(&self, token: &str) -> Result<Option<Consumer>, Fault> {
        let digest = digest_of(token);
        Ok(self.all()?.into_iter().fold(None, |found, one| if same(&one.digest, &digest) { Some(one) } else { found }))
    }

    /// Change them in one write block, unless `change` refuses.
    fn change(&self, mut change: impl FnMut(&mut Vec<Consumer>) -> Result<bool, Failure>) -> Result<bool, Failure> {
        let mut outcome = Ok(false);
        self.kept.change(&mut |text| {
            let (done, kept) = match read(text) {
                Ok(mut consumers) => {
                    let done = change(&mut consumers);
                    let kept = matches!(done, Ok(true)).then(|| written(&consumers));
                    (done, kept)
                }
                Err(fault) => (Err(fault.into()), None),
            };
            outcome = done;
            kept
        })?;
        outcome
    }

    /// Let a new one in. Its name is lowercase letters, digits and hyphens, and no other consumer's.
    pub fn add(&self, new: &New<'_>) -> Result<(), Failure> {
        let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if new.name.is_empty() || new.name.len() > NAME_LONGEST || !new.name.chars().all(fits) {
            return Err(Problem::refused(format!(
                "a consumer's name is lowercase letters, digits and hyphens, at most {NAME_LONGEST}"
            ))
            .into());
        }
        if new.accounts.is_empty() {
            return Err(Problem::refused("name each account it may read").into());
        }
        self.change(|consumers| {
            if consumers.iter().any(|c| c.name == new.name) {
                return Err(Problem::refused("there is a consumer of that name already: revoke it first").into());
            }
            if consumers.len() >= MOST {
                return Err(Problem::refused("there are too many consumers: revoke one first").into());
            }
            consumers.push(Consumer {
                id: new.id.to_owned(),
                name: new.name.to_owned(),
                accounts: new.accounts.to_vec(),
                trash: new.trash,
                created: new.created.to_owned(),
                digest: digest_of(new.token.expose()),
            });
            Ok(true)
        })
        .map(|_| ())
    }

    /// Let one in no longer: false when there is none of that name.
    pub fn revoke(&self, name: &str) -> Result<bool, Failure> {
        self.change(|consumers| {
            let before = consumers.len();
            consumers.retain(|c| c.name != name);
            Ok(consumers.len() < before)
        })
    }

    /// An account was removed: no consumer may read it, not even once it is added back.
    pub fn account_removed(&self, address: &str) -> Result<bool, Failure> {
        self.change(|consumers| {
            let mut changed = false;
            for consumer in consumers {
                let before = consumer.accounts.len();
                consumer.accounts.retain(|account| !account.eq_ignore_ascii_case(address));
                changed |= consumer.accounts.len() < before;
            }
            Ok(changed)
        })
    }

    /// The accounts some consumer reads, in lowercase, and whether one of them needs the account's Trash synced.
    pub fn accounts_read(&self) -> Result<BTreeMap<String, bool>, Fault> {
        let mut read = BTreeMap::new();
        for consumer in self.all()? {
            for account in consumer.accounts {
                *read.entry(account.to_ascii_lowercase()).or_default() |= consumer.trash;
            }
        }
        Ok(read)
    }
}
