//! What MailMind's MCP server (`mm_mcp`) reads and keeps here: the stored mail as its tools ask for it, the consumers'
//! document, and the record of their calls. It writes nothing of the mail.
//!
//! A message here is every copy of it: one on its way out by a queued move is still told, after any copy that isn't,
//! where a list leaves it out. A list shows where mail will be. A consumer asks whether it came, and one that passed a
//! message's key while the move waited would never be told of it.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use mm_content::mime::tidied;
use mm_discovery::ports::FolderRoles;
use mm_discovery::query::QuerySpec;
use mm_kernel::errors::Fault;
use mm_kernel::seams::{Clock, Moment};
use mm_kernel::when;
use mm_mcp::arrivals::witness;
use mm_mcp::ports::{CallTrail, ConsumerDocument, FolderSync, Found, Header, Said, Scan, Scanned, Slot, StoredMail};
use rusqlite::types::Value as Sql;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde_json::{Value, json};

use crate::blocks;
use crate::db::Database;
use crate::discovery;
use crate::placeholders;

const CONSUMERS: &str = "mcp_consumers";
/// The calls' trail among the audit trails.
pub(crate) const TRAIL: &str = "mcp";
/// How long a call's record is kept: 30 days, in microseconds.
const KEPT_FOR: i64 = 30 * 86_400 * 1_000_000;
/// Characters read of each message's text in a conversation, before it is tidied: the tools show fewer.
const READ: i64 = 20_000;

/// Which copy stands for a message: one that isn't on its way out, the Inbox's, then the newest.
const COPY_ORDER: &str = "pending_removal IS NULL DESC, folder='INBOX' DESC, pk DESC";

/// What a header is read from, of `messages m`.
const COLUMNS: &str = "m.pk, m.message_key, m.account, m.folder, m.from_name, m.from_addr, m.recipients, m.subject, \
                       m.date_iso, m.ts, m.snippet, m.message_id, m.seen, m.flagged, m.answered, m.draft, m.is_junk, \
                       m.has_attach, m.thread_id";

fn header(r: &Row<'_>) -> rusqlite::Result<Header> {
    let on = |column: &str| r.get::<_, Option<i64>>(column).map(|value| value.unwrap_or(0) != 0);
    Ok(Header {
        key: r.get("message_key")?,
        account: r.get("account")?,
        folder: r.get("folder")?,
        from_name: r.get("from_name")?,
        from_address: r.get("from_addr")?,
        recipients: r.get("recipients")?,
        subject: r.get("subject")?,
        date: r.get("date_iso")?,
        ts: r.get("ts")?,
        snippet: r.get("snippet")?,
        message_id: r.get("message_id")?,
        seen: on("seen")?,
        flagged: on("flagged")?,
        answered: on("answered")?,
        draft: on("draft")?,
        junk: on("is_junk")?,
        has_attachments: on("has_attach")?,
        thread: r.get("thread_id")?,
    })
}

fn texts(accounts: &[String]) -> impl Iterator<Item = Sql> + '_ {
    accounts.iter().map(|account| Sql::Text(account.clone()))
}

/// These rows, in their order, of `accounts` alone.
fn headers_at(c: &Connection, accounts: &[String], rows: &[i64]) -> rusqlite::Result<Vec<Header>> {
    if accounts.is_empty() || rows.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!(
        "SELECT {COLUMNS} FROM messages m WHERE m.pk IN ({}) AND m.account IN ({}) AND m.message_key IS NOT NULL",
        placeholders(rows.len()),
        placeholders(accounts.len())
    );
    let given = rows.iter().map(|pk| Sql::Integer(*pk)).chain(texts(accounts));
    let mut by: HashMap<i64, Header> = c
        .prepare(&sql)?
        .query_map(params_from_iter(given), |r| Ok((r.get("pk")?, header(r)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows.iter().filter_map(|pk| by.remove(pk)).collect())
}

/// Who `key` is, in `accounts` alone: a witness says nothing of itself, but whether a guessed one is right would say
/// that another account is here and has the message guessed.
fn who(c: &Connection, accounts: &[String], key: i64) -> rusqlite::Result<Option<u64>> {
    let among = placeholders(accounts.len());
    let given = std::iter::once(Sql::Integer(key)).chain(texts(accounts));
    c.prepare(&format!("SELECT account, identity FROM message_identity WHERE key=? AND +account IN ({among})"))?
        .query_row(params_from_iter(given), |r| Ok(witness(&r.get::<_, String>(0)?, &r.get::<_, String>(1)?)))
        .optional()
}

/// The slots `chosen` picks of `message_identity`, in order, each with the copy that stands for it. A `+` keeps the
/// account out of the choice of index: the keys are read in their own order.
fn slots(c: &Connection, chosen: &str, given: Vec<Sql>) -> rusqlite::Result<Vec<Slot>> {
    let sql = format!(
        "SELECT i.key AS slot, i.account AS whose, i.identity, i.gone_at, {COLUMNS} FROM ({chosen}) i \
         LEFT JOIN messages m ON m.pk = (SELECT pk FROM messages WHERE message_key=i.key AND account=i.account \
         ORDER BY {COPY_ORDER} LIMIT 1) ORDER BY i.key"
    );
    c.prepare(&sql)?
        .query_map(params_from_iter(given), |r| {
            let copy: Option<i64> = r.get("pk")?;
            Ok(Slot {
                key: r.get("slot")?,
                witness: witness(&r.get::<_, String>("whose")?, &r.get::<_, String>("identity")?),
                gone_at: r.get("gone_at")?,
                header: copy.map(|_| header(r)).transpose()?,
            })
        })?
        .collect()
}

fn scanned(c: &Connection, scan: &Scan<'_>) -> rusqlite::Result<Scanned> {
    let among = placeholders(scan.accounts.len());
    let newest = c
        .prepare(&format!(
            "SELECT key, account, identity FROM message_identity WHERE +account IN ({among}) ORDER BY key DESC LIMIT 1"
        ))?
        .query_row(params_from_iter(texts(scan.accounts)), |r| {
            Ok((r.get(0)?, witness(&r.get::<_, String>(1)?, &r.get::<_, String>(2)?)))
        })
        .optional()?;
    let mut above = vec![Sql::Integer(scan.after)];
    above.extend(texts(scan.accounts));
    let dated = if let Some(since) = scan.since {
        above.push(Sql::Integer(since));
        "AND (gone_at IS NOT NULL OR EXISTS (SELECT 1 FROM messages d WHERE d.message_key=w.key AND \
         (d.ts IS NULL OR d.ts=0 OR d.ts>=?)))"
    } else {
        ""
    };
    above.push(Sql::Integer(i64::try_from(scan.limit).unwrap_or(i64::MAX)));
    let owed: Vec<Sql> = scan.owed.iter().map(|key| Sql::Integer(*key)).chain(texts(scan.accounts)).collect();
    Ok(Scanned {
        witness: who(c, scan.accounts, scan.after)?,
        newest,
        above: slots(
            c,
            &format!(
                "SELECT key, account, identity, gone_at FROM message_identity w \
                 WHERE key > ? AND +account IN ({among}) {dated} ORDER BY key LIMIT ?"
            ),
            above,
        )?,
        owed: if scan.owed.is_empty() {
            Vec::new()
        } else {
            let keys = placeholders(scan.owed.len());
            let chosen = format!(
                "SELECT key, account, identity, gone_at FROM message_identity \
                 WHERE key IN ({keys}) AND +account IN ({among})"
            );
            slots(c, &chosen, owed)?
        },
    })
}

impl StoredMail for Database {
    fn newest_copy(&self, accounts: &[String], key: i64) -> Result<Option<(i64, Header)>, Fault> {
        if accounts.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {COLUMNS} FROM messages m WHERE m.message_key=? AND m.account IN ({}) ORDER BY {COPY_ORDER} LIMIT 1",
            placeholders(accounts.len())
        );
        let given = std::iter::once(Sql::Integer(key)).chain(texts(accounts));
        self.read(|c| {
            c.prepare(&sql)?.query_row(params_from_iter(given), |r| Ok((r.get("pk")?, header(r)?))).optional()
        })
    }

    fn at(&self, accounts: &[String], rows: &[i64]) -> Result<Vec<Header>, Fault> {
        self.read(|c| headers_at(c, accounts, rows))
    }

    fn conversation(&self, account: &str, thread: &str, limit: usize) -> Result<(Vec<Said>, usize), Fault> {
        // The copies are numbered by row alone, so no body is read of one that isn't shown.
        let sql = format!(
            "SELECT {COLUMNS}, substr(m.body_text, 1, {READ}) AS said, n.many FROM (SELECT pk, COUNT(*) OVER () AS many \
             FROM (SELECT pk, ts, ROW_NUMBER() OVER (PARTITION BY message_key ORDER BY {COPY_ORDER}) AS nth \
             FROM messages WHERE account=? AND thread_id=? AND message_key IS NOT NULL) \
             WHERE nth=1 ORDER BY ts DESC, pk DESC LIMIT ?) n JOIN messages m ON m.pk=n.pk ORDER BY m.ts, m.pk"
        );
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let read: Vec<(Said, i64)> = self.read(|c| {
            c.prepare_cached(&sql)?
                .query_map(params![account, thread, limit], |r| {
                    let text = r.get::<_, Option<String>>("said")?.map(|text| tidied(&text));
                    Ok((Said { header: header(r)?, text }, r.get("many")?))
                })?
                .collect()
        })?;
        let many = read.first().map_or(0, |(_, many)| usize::try_from(*many).unwrap_or(0));
        Ok((read.into_iter().map(|(said, _)| said).collect(), many))
    }

    fn scan(&self, scan: &Scan<'_>) -> Result<Scanned, Fault> {
        if scan.accounts.is_empty() {
            return Ok(Scanned::default());
        }
        self.read(|c| {
            // One transaction, so a message moved between two statements is in neither place or both, never missed.
            let moment = c.unchecked_transaction()?;
            let found = scanned(&moment, scan)?;
            moment.finish()?;
            Ok(found)
        })
    }

    fn syncs(&self, accounts: &[String]) -> Result<Vec<FolderSync>, Fault> {
        if accounts.is_empty() {
            return Ok(Vec::new());
        }
        // `last_ok_ts` is kept of an Inbox alone, and stands for a sync that found nothing new too.
        let sql = format!(
            "SELECT account, folder, COALESCE(last_ok_ts, last_sync), last_error_kind FROM sync_state \
             WHERE account IN ({}) ORDER BY account, folder",
            placeholders(accounts.len())
        );
        self.read(|c| {
            c.prepare(&sql)?
                .query_map(params_from_iter(texts(accounts)), |r| {
                    Ok(FolderSync { account: r.get(0)?, folder: r.get(1)?, synced_at: r.get(2)?, failing: r.get(3)? })
                })?
                .collect()
        })
    }
}

impl Database {
    /// Whether the body of the copy at `pk` is stored, so reading it asks its server for nothing.
    pub fn mcp_body_stored(&self, pk: i64) -> Result<bool, Fault> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM messages m JOIN bodies b ON b.message_pk=m.pk \
                 WHERE m.pk=? AND m.body_fetched=1 AND length(b.raw) > 0)",
            )?
            .query_row([pk], |r| r.get(0))
        })
    }

    /// What `spec` finds in `accounts`, the best match first, or the newest where it names no words. None for a query
    /// the index won't take.
    pub fn mcp_search(
        &self,
        spec: &QuerySpec,
        accounts: &[String],
        limit: usize,
        offset: usize,
        roles: &dyn FolderRoles,
    ) -> Result<Option<Found>, Fault> {
        self.read(|c| {
            let Ok(mut rows) = discovery::rows_among(c, spec, accounts, limit, offset, roles) else { return Ok(None) };
            let more = rows.len() > limit;
            rows.truncate(limit);
            Ok(Some(Found { headers: headers_at(c, accounts, &rows)?, more }))
        })
    }
}

/// The consumers' document and the record of their calls, written at the time `clock` tells.
pub struct McpRecords {
    database: Arc<Database>,
    clock: Arc<dyn Clock>,
}

impl fmt::Debug for McpRecords {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("McpRecords(..)")
    }
}

impl McpRecords {
    pub fn new(database: Arc<Database>, clock: Arc<dyn Clock>) -> McpRecords {
        McpRecords { database, clock }
    }
}

impl ConsumerDocument for McpRecords {
    fn read(&self) -> Result<Option<String>, Fault> {
        self.database.read(|c| blocks::document_text(c, CONSUMERS))
    }

    fn change(&self, change: &mut dyn FnMut(Option<&str>) -> Option<String>) -> Result<(), Fault> {
        let now = when::iso(self.clock.now());
        self.database.write(|c| match change(blocks::document_text(c, CONSUMERS)?.as_deref()) {
            Some(text) => {
                let value: Value = serde_json::from_str(&text).map_err(|_| rusqlite::Error::InvalidQuery)?;
                blocks::write_document(c, CONSUMERS, &value, &now)
            }
            None => Ok(()),
        })
    }
}

impl CallTrail for McpRecords {
    fn called(&self, consumer: &str, tool: &str) -> Result<(), Fault> {
        let now = self.clock.now();
        let (ts, oldest) = (when::iso(now), when::iso(Moment::from_micros(now.micros() - KEPT_FOR)));
        let body = json!({"kind": "mcp", "ts": ts, "consumer": consumer, "tool": tool}).to_string();
        self.database.write(|c| {
            c.execute("DELETE FROM audit_events WHERE trail=? AND ts<?", params![TRAIL, oldest])?;
            c.execute("INSERT INTO audit_events(trail, ts, body) VALUES(?,?,?)", params![TRAIL, ts, body])?;
            Ok(())
        })
    }

    fn last_calls(&self) -> Result<BTreeMap<String, String>, Fault> {
        self.database.read(|c| {
            c.prepare_cached(
                "SELECT json_extract(body, '$.consumer'), MAX(ts) FROM audit_events WHERE trail=? \
                 AND json_extract(body, '$.consumer') IS NOT NULL GROUP BY 1",
            )?
            .query_map([TRAIL], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
        })
    }
}
