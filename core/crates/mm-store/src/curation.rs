//! What Curation reads and writes of the database: the rule book, kept as the `rules` document, stored mail by
//! sender, how stored mail is classified (`classified_from` and `set_classifications`), the classifier's version it
//! was last sorted under (the `classifier` document) and the audit trails.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use mm_curation::ports::{
    AuditTrail, Classified, InboxSender, NoisySender, Reclassified, Resorting, RuleBook, SenderMail,
};
use mm_curation::rulebook::Rules;
use mm_kernel::errors::{Failure, Fault};
use mm_kernel::seams::Clock;
use rusqlite::{Connection, Row};
use serde_json::Value;

use crate::blocks;
use crate::db::Database;

/// The rule book's name among the documents.
const RULES: &str = "rules";
/// The document that says which classifier's version stored mail was last sorted under (`resort`).
const CLASSIFIER: &str = "classifier";
const MALFORMED: Fault = Fault::new("MalformedRules");

/// Curation's view of the database.
pub struct CurationStore {
    pub(crate) db: Arc<Database>,
    pub(crate) clock: Arc<dyn Clock>,
}

impl fmt::Debug for CurationStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CurationStore(..)")
    }
}

impl CurationStore {
    pub fn new(db: Arc<Database>, clock: Arc<dyn Clock>) -> CurationStore {
        CurationStore { db, clock }
    }
}

/// The rules a document's text holds, the empty rule book when there is none, or None for text that isn't rules.
fn parsed(text: Option<String>) -> Option<Rules> {
    match text {
        None => Some(Rules::default()),
        Some(text) => Rules::normalized(&serde_json::from_str(&text).ok()?),
    }
}

impl RuleBook for CurationStore {
    fn load(&self) -> Result<Rules, Fault> {
        parsed(self.db.read(|c| blocks::document_text(c, RULES))?).ok_or(MALFORMED)
    }

    fn change(&self, apply: &mut dyn FnMut(&mut Rules) -> Result<(), Failure>) -> Result<(), Failure> {
        let now = mm_kernel::when::iso(self.clock.now());
        let mut failed: Option<Failure> = None;
        let written = self.db.write(|c| {
            let Some(mut rules) = parsed(blocks::document_text(c, RULES)?) else {
                failed = Some(MALFORMED.into());
                // Any error ends the block unwritten.
                return Err(rusqlite::Error::InvalidQuery);
            };
            if let Err(failure) = apply(&mut rules) {
                failed = Some(failure);
                return Err(rusqlite::Error::InvalidQuery);
            }
            blocks::write_document(c, RULES, &rules.for_saving(), &now)
        });
        match failed {
            Some(failure) => Err(failure),
            None => written.map_err(Failure::from),
        }
    }
}

const CLASSIFIED: &str = "pk, from_addr, from_name, subject, bucket, reason, list_unsub_method, list_unsub_raw";

fn classified(r: &Row) -> rusqlite::Result<Classified> {
    Ok(Classified {
        pk: r.get("pk")?,
        from_addr: r.get("from_addr")?,
        from_name: r.get("from_name")?,
        subject: r.get("subject")?,
        bucket: r.get("bucket")?,
        reason: r.get("reason")?,
        list_unsub_method: r.get("list_unsub_method")?,
        list_unsub_raw: r.get("list_unsub_raw")?,
    })
}

fn set_classifications(c: &Connection, changes: &[Reclassified]) -> rusqlite::Result<()> {
    let mut update = c.prepare_cached("UPDATE messages SET bucket=?, confidence=?, reason=?, is_junk=? WHERE pk=?")?;
    for ch in changes {
        update.execute(rusqlite::params![ch.bucket, ch.confidence, ch.reason, i64::from(ch.is_junk), ch.pk])?;
    }
    Ok(())
}

impl Resorting for CurationStore {
    fn sorted_under(&self) -> Result<i64, Fault> {
        let held = self.db.read(|c| blocks::document(c, CLASSIFIER))?;
        Ok(held.get("version").and_then(Value::as_i64).unwrap_or(1))
    }

    fn resort(
        &self,
        after: i64,
        limit: usize,
        sort: &dyn Fn(&Classified) -> Option<Reclassified>,
    ) -> Result<Option<(i64, usize)>, Fault> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.db.write(|c| {
            let rows: Vec<Classified> = c
                .prepare_cached(&format!("SELECT {CLASSIFIED} FROM messages WHERE pk>? ORDER BY pk LIMIT ?"))?
                .query_map(rusqlite::params![after, limit], classified)?
                .collect::<rusqlite::Result<_>>()?;
            let Some(last) = rows.last().map(|r| r.pk) else { return Ok(None) };
            let changes: Vec<Reclassified> = rows.iter().filter_map(sort).collect();
            set_classifications(c, &changes)?;
            Ok(Some((last, changes.len())))
        })
    }

    fn sorted(&self, version: i64) -> Result<(), Fault> {
        let now = mm_kernel::when::iso(self.clock.now());
        self.db.write(|c| blocks::write_document(c, CLASSIFIER, &serde_json::json!({"version": version}), &now))
    }
}

fn classified_from(c: &Connection, token: &str) -> rusqlite::Result<Vec<Classified>> {
    if token.contains('@') {
        c.prepare_cached(&format!("SELECT {CLASSIFIED} FROM messages WHERE lower(from_addr)=?"))?
            .query_map([token], classified)?
            .collect()
    } else {
        // The domain and its sub-domains; the classifier decides.
        c.prepare_cached(&format!(
            "SELECT {CLASSIFIED} FROM messages WHERE lower(from_addr) LIKE ? OR lower(from_addr) LIKE ?"
        ))?
        .query_map([format!("%@{token}"), format!("%.{token}")], classified)?
        .collect()
    }
}

impl SenderMail for CurationStore {
    fn inbox_senders(&self, account: &str) -> Result<Vec<InboxSender>, Fault> {
        self.db.read(|c| {
            c.prepare_cached(
                "SELECT lower(from_addr) addr, MAX(from_name) name, COUNT(*) n, MAX(ts) last, MAX(date_iso) iso \
                 FROM messages WHERE account=? AND folder='INBOX' AND from_addr!='' AND is_junk=0 \
                 AND pending_removal IS NULL GROUP BY lower(from_addr) ORDER BY last DESC",
            )?
            .query_map([account], |r| {
                Ok(InboxSender { addr: r.get("addr")?, name: r.get("name")?, n: r.get("n")?, iso: r.get("iso")? })
            })?
            .collect()
        })
    }

    fn classified_from(&self, token: &str) -> Result<Vec<Classified>, Fault> {
        self.db.read(|c| classified_from(c, token))
    }

    fn set_classifications(&self, changes: &[Reclassified]) -> Result<(), Fault> {
        self.db.write(|c| set_classifications(c, changes))
    }

    fn noisy_senders(&self, buckets: &[&str], min_count: i64) -> Result<Vec<NoisySender>, Fault> {
        let marks = vec!["?"; buckets.len()].join(",");
        let sql = format!(
            "SELECT lower(from_addr) addr, MAX(from_name) name, COUNT(*) n, \
             SUM(CASE WHEN seen=0 THEN 1 ELSE 0 END) unseen, MAX(ts) last_ts, MIN(ts) first_ts, \
             MAX(date_iso) last_iso, MAX(bucket) bucket \
             FROM messages WHERE from_addr!='' AND bucket IN ({marks}) GROUP BY lower(from_addr) HAVING n>=?"
        );
        let mut given: Vec<&dyn rusqlite::ToSql> = buckets.iter().map(|b| b as &dyn rusqlite::ToSql).collect();
        given.push(&min_count);
        self.db.read(|c| {
            c.prepare_cached(&sql)?
                .query_map(given.as_slice(), |r| {
                    Ok(NoisySender {
                        addr: r.get("addr")?,
                        name: r.get("name")?,
                        n: r.get("n")?,
                        unseen: r.get::<_, Option<i64>>("unseen")?.unwrap_or(0),
                        last_ts: r.get("last_ts")?,
                        last_iso: r.get("last_iso")?,
                        bucket: r.get("bucket")?,
                    })
                })?
                .collect()
        })
    }

    fn accounts_by_sender(&self, addrs: &[String]) -> Result<HashMap<String, Vec<(String, i64)>>, Fault> {
        let marks = vec!["?"; addrs.len()].join(",");
        let sql = format!(
            "SELECT lower(from_addr) addr, account, COUNT(*) n FROM messages WHERE lower(from_addr) IN ({marks}) \
             GROUP BY lower(from_addr), account"
        );
        let given: Vec<&dyn rusqlite::ToSql> = addrs.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
        let rows: Vec<(String, String, i64)> = self.db.read(|c| {
            c.prepare(&sql)?
                .query_map(given.as_slice(), |r| Ok((r.get("addr")?, r.get("account")?, r.get("n")?)))?
                .collect()
        })?;
        let mut by_sender: HashMap<String, Vec<(String, i64)>> = HashMap::new();
        for (addr, account, n) in rows {
            by_sender.entry(addr).or_default().push((account, n));
        }
        Ok(by_sender)
    }

    fn ways_out(&self, addrs: &[String]) -> Result<HashMap<String, String>, Fault> {
        use mm_curation::unsubscribe::WAYS_OUT;
        let marks = vec!["?"; addrs.len()].join(",");
        let ways = vec!["?"; WAYS_OUT.len()].join(",");
        let sql = format!(
            "SELECT addr, way FROM (SELECT lower(from_addr) addr, list_unsub_method way, \
             ROW_NUMBER() OVER (PARTITION BY lower(from_addr) ORDER BY ts DESC, pk DESC) newest \
             FROM messages WHERE lower(from_addr) IN ({marks}) AND list_unsub_method IN ({ways})) WHERE newest=1"
        );
        let mut given: Vec<&dyn rusqlite::ToSql> = addrs.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
        given.extend(WAYS_OUT.iter().map(|w| w as &dyn rusqlite::ToSql));
        self.db
            .read(|c| c.prepare(&sql)?.query_map(given.as_slice(), |r| Ok((r.get("addr")?, r.get("way")?)))?.collect())
    }
}

impl AuditTrail for CurationStore {
    fn newest(&self, n: i64) -> Result<(Vec<Value>, bool), Fault> {
        let events: Vec<Value> = self.db.read(|c| {
            c.prepare_cached("SELECT body FROM audit_events WHERE trail<>? ORDER BY ts DESC, id LIMIT ?")?
                .query_map(rusqlite::params![crate::mcp::TRAIL, n.saturating_add(1)], |r| r.get::<_, String>(0))?
                .map(|body| body.map(|b| serde_json::from_str(&b).unwrap_or(Value::Null)))
                .collect()
        })?;
        let more = events.len() as i64 > n;
        Ok((events.into_iter().take(usize::try_from(n).unwrap_or(0)).collect(), more))
    }
}
