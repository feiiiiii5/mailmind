//! New mail since a cursor.
//!
//! A message's key (`message_identity.key`) only ever grows and is never given twice, so the keys above the last one
//! told are the mail that came since. Two things a bare key would get wrong, the cursor carries:
//!
//! - **Mail gone when its key was passed.** Mail deleted in another client leaves the Inbox at one sync and is found in
//!   the Trash at a later one, under the key it had. A consumer that asked in between has passed that key. So a key
//!   passed with no copy is owed: the cursor names it, and the message is told once a copy of it is back.
//! - **A database that isn't the one it was made from.** A new database, or a backup put back, gives the same keys to
//!   other mail. So the cursor holds who its key was (`witness`), and one that no longer fits is lost: the answer says
//!   so and gives a new one, rather than passing mail in silence.
//!
//! A consumer may be told a message twice (it asked again with a cursor it had used, or lost one), and never misses one
//! that MailMind stored and still has.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mm_kernel::errors::Fault;
use sha2::{Digest, Sha256};

use crate::ports::{Header, Scan, Slot, StoredMail};

/// How long a key passed with no copy is owed: a Trash is synced within minutes of the Inbox, and a folder its server
/// numbered afresh is read back within hours.
pub const OWED_FOR: i64 = 2 * 86_400;
/// The most keys a cursor owes, the newest kept.
pub const OWED_MOST: usize = 256;
/// The longest text read as a cursor.
const LONGEST: usize = 8 * 1024;
const VERSION: &str = "1";

/// Who message `identity` of `account` is, in a number that says nothing of either.
pub fn witness(account: &str, identity: &str) -> u64 {
    let mut digest = Sha256::new();
    digest.update(account.as_bytes());
    digest.update([0]);
    digest.update(identity.as_bytes());
    digest.finalize().iter().take(8).fold(0, |n, byte| (n << 8) | u64::from(*byte))
}

/// Where a consumer got to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The last key passed, 0 before any.
    pub passed: i64,
    pub witness: u64,
    /// The keys passed while they had no copy.
    pub owed: Vec<i64>,
}

impl Cursor {
    /// The cursor as a consumer keeps it, which it can only give back.
    pub fn text(&self) -> String {
        let owed: Vec<String> = self.owed.iter().map(i64::to_string).collect();
        URL_SAFE_NO_PAD.encode(format!("{VERSION}.{}.{:x}.{}", self.passed, self.witness, owed.join(",")))
    }

    /// A cursor `text` wrote, or None for anything else.
    pub fn read(text: &str) -> Option<Cursor> {
        if text.len() > LONGEST {
            return None;
        }
        let plain = String::from_utf8(URL_SAFE_NO_PAD.decode(text).ok()?).ok()?;
        let mut parts = plain.split('.');
        let (version, passed, witness, owed) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        if version != VERSION || parts.next().is_some() {
            return None;
        }
        let key = |text: &str| text.parse::<i64>().ok().filter(|key| *key >= 0);
        let owed = match owed {
            "" => Vec::new(),
            listed => listed.split(',').map(key).collect::<Option<Vec<i64>>>()?,
        };
        if owed.len() > OWED_MOST {
            return None;
        }
        Some(Cursor { passed: key(passed)?, witness: u64::from_str_radix(witness, 16).ok()?, owed })
    }
}

/// What came since a cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrived {
    pub headers: Vec<Header>,
    pub cursor: Cursor,
    /// There was more than was asked for: ask again with this cursor at once.
    pub more: bool,
    /// The cursor given no longer fits this database, so mail may have come that isn't told here.
    pub lost: bool,
}

/// What a consumer asks: from where, how many at most, and how old mail it still wants.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    pub accounts: &'a [String],
    pub cursor: Option<&'a Cursor>,
    pub since: Option<i64>,
    pub limit: usize,
    /// The time now, in seconds since 1970.
    pub now: i64,
}

/// The mail that came to `asked.accounts` since its cursor, oldest first, and the cursor to ask with next. With no
/// cursor, none, and the cursor that starts from here; or with `since` too, all the mail dated since then.
pub fn since(stored: &dyn StoredMail, asked: Asked<'_>) -> Result<Arrived, Fault> {
    let start = Cursor::default();
    let from = asked.cursor.unwrap_or(&start);
    let scanned = stored.scan(&Scan {
        accounts: asked.accounts,
        after: from.passed,
        limit: asked.limit,
        owed: &from.owed,
        since: asked.since,
    })?;
    let newest = || match scanned.newest {
        Some((passed, witness)) => Cursor { passed, witness, owed: Vec::new() },
        None => Cursor::default(),
    };
    if asked.cursor.is_none() && asked.since.is_none() {
        return Ok(Arrived { cursor: newest(), ..Arrived::default() });
    }
    if from.passed > 0 && scanned.witness != Some(from.witness) {
        // With a day to start again from, it is told everything since then, and loses nothing.
        return Ok(match asked.since {
            Some(_) => Arrived { lost: true, ..since(stored, Asked { cursor: None, ..asked })? },
            None => Arrived { cursor: newest(), lost: true, ..Arrived::default() },
        });
    }
    let more = scanned.above.len() >= asked.limit.max(1);
    // With nothing left above, the keys `since` left out are passed too, so the next scan doesn't read them again.
    let mut cursor = match (more, scanned.above.last()) {
        (true, Some(last)) => Cursor { passed: last.key, witness: last.witness, owed: Vec::new() },
        _ if scanned.newest.is_some_and(|(key, _)| key > from.passed) => newest(),
        _ => Cursor { passed: from.passed, witness: from.witness, owed: Vec::new() },
    };
    let mut headers = Vec::new();
    for slot in scanned.owed.into_iter().chain(scanned.above) {
        match slot {
            Slot { header: Some(header), .. } => {
                if asked.since.is_none_or(|since| header.ts.unwrap_or(0) == 0 || header.ts >= Some(since)) {
                    headers.push(header);
                }
            }
            Slot { key, gone_at: Some(gone_at), .. } if gone_at > asked.now - OWED_FOR => cursor.owed.push(key),
            _ => {}
        }
    }
    let over = cursor.owed.len().saturating_sub(OWED_MOST);
    cursor.owed.drain(..over);
    Ok(Arrived { headers, cursor, more, lost: false })
}
