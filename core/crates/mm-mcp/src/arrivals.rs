//! New mail since a cursor.
//!
//! A message's key (`message_identity.key`) only ever grows and is never given twice, so the keys above the last one
//! told are the mail that came since. Two things a bare key would get wrong, the cursor carries:
//!
//! - **Mail gone when its key was passed.** Mail deleted in another client leaves the Inbox at one sync and is found in
//!   the Trash at a later one, under the key it had. A consumer that asked in between has passed that key. So a key
//!   passed with no copy is owed: the cursor names it, and the message is told once a copy of it is back, for as long
//!   as the store knows the key (30 days).
//! - **A database that isn't the one it was made from.** A new database, or a backup put back, gives the same keys to
//!   other mail. So the cursor holds who its key was (`witness`), and one that no longer fits is lost: the answer says
//!   so and gives a new one, rather than passing mail in silence.
//!
//! A consumer may be told a message twice (it asked again with a cursor it had used, or lost one), and misses one that
//! MailMind stored and still has only where more than `OWED_MOST` have no copy at once.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use mm_kernel::errors::Fault;
use sha2::{Digest, Sha256};

use crate::ports::{Header, Scan, StoredMail};

/// The most keys a cursor owes, the newest kept: more than a person deletes elsewhere in the 30 days a key is known.
pub const OWED_MOST: usize = 2_000;
/// The longest text read as a cursor: `OWED_MOST` keys, however far apart.
const LONGEST: usize = 64 * 1024;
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
    /// The keys passed while they had no copy, or that an answer had no room for, in order: none is above `passed`.
    pub owed: Vec<i64>,
}

impl Cursor {
    /// The cursor as a consumer keeps it, which it can only give back.
    pub fn text(&self) -> String {
        // Each key as how far it is below the one after it, the last below `passed`: a few digits, not a whole key.
        let mut above = self.passed;
        let gaps = self.owed.iter().rev().map(|key| std::mem::replace(&mut above, *key) - key);
        let owed: Vec<String> = gaps.map(|gap| gap.to_string()).collect();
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
        let number = |text: &str| text.parse::<i64>().ok().filter(|number| *number >= 0);
        let passed = number(passed)?;
        let mut above = passed;
        let mut below = |gap: &str| {
            above = number(gap).map(|gap| above - gap).filter(|key| *key >= 0)?;
            Some(above)
        };
        let mut owed = match owed {
            "" => Vec::new(),
            listed => listed.split(',').map(&mut below).collect::<Option<Vec<i64>>>()?,
        };
        owed.reverse();
        if owed.len() > OWED_MOST {
            return None;
        }
        Some(Cursor { passed, witness: u64::from_str_radix(witness, 16).ok()?, owed })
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
}

/// The mail that came to `asked.accounts` since its cursor, oldest first, and the cursor to ask with next. With no
/// cursor, none, and the cursor that starts from here; or with `since` too, all the mail dated since then.
pub fn since(stored: &dyn StoredMail, asked: Asked<'_>) -> Result<Arrived, Fault> {
    let start = Cursor::default();
    let from = asked.cursor.unwrap_or(&start);
    if asked.accounts.is_empty() {
        // Its accounts are away (disabled, say). The cursor stands for when they are back.
        return Ok(Arrived { cursor: from.clone(), ..Arrived::default() });
    }
    let limit = asked.limit.max(1);
    let scanned = stored.scan(&Scan {
        accounts: asked.accounts,
        after: from.passed,
        limit,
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
    let wanted =
        |header: &Header| asked.since.is_none_or(|since| header.ts.unwrap_or(0) == 0 || header.ts >= Some(since));
    let (mut headers, mut owed) = (Vec::new(), Vec::new());
    // What is owed goes first. What there is no room for stays owed.
    let mut left = false;
    for slot in scanned.owed {
        match slot.header {
            Some(header) if !wanted(&header) => {}
            Some(header) if headers.len() < limit => headers.push(header),
            Some(_) => {
                left = true;
                owed.push(slot.key);
            }
            None if slot.gone_at.is_some() => owed.push(slot.key),
            None => {}
        }
    }
    let mut above = scanned.above;
    let room = limit - headers.len();
    let short = above.len() >= limit || above.len() > room;
    above.truncate(room);
    // With nothing left above, the keys `since` left out are passed too, so the next scan doesn't read them again.
    let (passed, witness) = match (short, above.last(), scanned.newest) {
        (true, Some(last), _) => (last.key, last.witness),
        (false, _, Some((key, witness))) if key > from.passed => (key, witness),
        _ => (from.passed, from.witness),
    };
    for slot in above {
        match slot.header {
            Some(header) if wanted(&header) => headers.push(header),
            None if slot.gone_at.is_some() => owed.push(slot.key),
            _ => {}
        }
    }
    owed.drain(..owed.len().saturating_sub(OWED_MOST));
    Ok(Arrived { headers, cursor: Cursor { passed, witness, owed }, more: short || left, lost: false })
}
