//! What MailMind's MCP server reads and keeps of the database: mail in the accounts asked for and no other, the keys
//! since a cursor with those that left and came back, the consumers' document, and a record of calls that stays out of
//! the trails a person reads.

#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use mm_curation::ports::AuditTrail;
use mm_discovery::ports::FolderRoles;
use mm_discovery::query::QuerySpec;
use mm_kernel::seams::{Clock, Moment, Outside, Secret, Tripped};
use mm_mcp::arrivals::{Asked, Cursor, since};
use mm_mcp::consumers::{Consumers, New};
use mm_mcp::ports::{CallTrail, ConsumerDocument, FolderSync, Header, Scan, StoredMail};
use mm_store::curation::CurationStore;
use mm_store::mcp::McpRecords;
use mm_store::{Database, DbKey};

const ADA: &str = "ada@example.test";
const BOB: &str = "bob@example.test";
const NOW: i64 = 1_793_620_800;

#[derive(Debug)]
struct Open;

impl Outside for Open {
    fn open(&self, _path: &Path) -> Result<(), Tripped> {
        Ok(())
    }

    fn reach(&self, _host: &str) -> Result<(), Tripped> {
        Ok(())
    }

    fn run(&self, _program: &str) -> Result<(), Tripped> {
        Ok(())
    }
}

/// A clock a test moves by hand, in days.
#[derive(Debug, Default)]
struct Days(AtomicI64);

impl Clock for Days {
    fn now(&self) -> Moment {
        Moment::from_micros((NOW + self.0.load(Ordering::SeqCst) * 86_400) * 1_000_000)
    }
}

/// All Mail plays "all"; every other folder plays its own name.
#[derive(Debug)]
struct Roles;

impl FolderRoles for Roles {
    fn role(&self, _account: &str, folder: &str) -> String {
        self.role_by_name(folder)
    }

    fn role_by_name(&self, folder: &str) -> String {
        if folder == "All Mail" { "all".to_owned() } else { folder.to_lowercase() }
    }
}

/// Ada's message 1 is in All Mail and the Inbox, and 2 in the Archive; Bob's 3 is in his Inbox. Ada's 4 is on its way
/// out of her Inbox, and 5 has gone. Messages 1, 2 and 4 are one conversation, and so is Bob's, under the same name.
const MAIL: &str = "
INSERT INTO message_identity (key, account, identity, gone_at) VALUES
  (1, 'ada@example.test', '<1@x>', NULL), (2, 'ada@example.test', '<2@x>', NULL),
  (3, 'bob@example.test', '<3@x>', NULL), (4, 'ada@example.test', '<4@x>', NULL),
  (5, 'ada@example.test', '<5@x>', 1793620000);
INSERT INTO messages (pk, account, kind, folder, uid, from_addr, from_name, subject, snippet, ts, date_iso,
                      message_key, message_id, thread_id, seen, has_attach, pending_removal, body_text) VALUES
  (10, 'ada@example.test', 'imap', 'INBOX', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 100, 'd1', 1, '<1@x>', 't', 1, 1, NULL, 'One  two' || char(13,10,13,10,13,10) || 'three'),
  (11, 'ada@example.test', 'imap', 'All Mail', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 100, 'd1', 1, '<1@x>', 't', 1, 1, NULL, NULL),
  (12, 'ada@example.test', 'imap', 'Archive', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 200, 'd2', 2, '<2@x>', 't', 0, 0, NULL, NULL),
  (13, 'bob@example.test', 'imap', 'INBOX', 1, 'mae@example.test', 'Mae', 'Quokka', 'q', 300, 'd3', 3, '<3@x>', 't', 0, 0, NULL, NULL),
  (14, 'ada@example.test', 'imap', 'INBOX', 4, 'mae@example.test', 'Mae', 'Quokka', 'q', 400, 'd4', 4, '<4@x>', 't', 0, 0, 7, NULL);
INSERT INTO msg_fts (rowid, subject, from_name, from_addr, recipients, snippet, body_text)
  SELECT pk, subject, from_name, from_addr, '', snippet, '' FROM messages;
INSERT INTO sync_state (account, folder, last_sync, last_ok_ts, last_error_kind) VALUES
  ('ada@example.test', 'INBOX', '2026-11-01T00:00:00+00:00', '2026-11-02T00:00:00+00:00', 'unreachable'),
  ('ada@example.test', 'Trash', '2026-11-01T00:00:00+00:00', NULL, NULL),
  ('bob@example.test', 'INBOX', NULL, NULL, NULL);
";

struct World {
    _dir: tempfile::TempDir,
    database: Arc<Database>,
    clock: Arc<Days>,
    records: Arc<McpRecords>,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let database =
        Arc::new(Database::new(dir.path().join("mailmind.db"), DbKey::from_bytes([0x5e; 32]), Arc::new(Open)));
    let clock = Arc::new(Days::default());
    database.ready(&*clock).unwrap();
    database.write(|c| c.execute_batch(MAIL)).unwrap();
    let records = Arc::new(McpRecords::new(database.clone(), clock.clone()));
    World { _dir: dir, database, clock, records }
}

impl World {
    fn run(&self, sql: &str) {
        self.database.write(|c| c.execute_batch(sql)).unwrap();
    }
}

fn of(accounts: &[&str]) -> Vec<String> {
    accounts.iter().map(|one| (*one).to_owned()).collect()
}

fn keys(headers: &[Header]) -> Vec<i64> {
    headers.iter().map(|one| one.key).collect()
}

#[test]
fn a_message_is_read_as_its_inbox_copy_in_the_accounts_asked_alone() {
    let world = world();
    let (row, one) = world.database.newest_copy(&of(&[ADA]), 1).unwrap().unwrap();
    assert_eq!((row, one.folder.as_str(), one.seen, one.has_attachments), (10, "INBOX", true, true));
    assert_eq!((one.message_id.as_deref(), one.date.as_deref(), one.ts), (Some("<1@x>"), Some("d1"), Some(100)));
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 3).unwrap(), None);
    assert_eq!(world.database.newest_copy(&[], 1).unwrap(), None);
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 5).unwrap(), None);
    // One on its way out is still the message, until another copy is there.
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 4).unwrap().unwrap().0, 14);
    world.run(
        "INSERT INTO messages (pk, account, kind, folder, uid, message_key) \
         VALUES (15, 'ada@example.test', 'imap', 'Trash', 9, 4)",
    );
    assert_eq!(world.database.newest_copy(&of(&[ADA]), 4).unwrap().unwrap().0, 15);
    assert_eq!(keys(&world.database.at(&of(&[ADA]), &[12, 13, 10, 99]).unwrap()), [2, 1]);
}

#[test]
fn a_search_finds_each_message_once_in_the_accounts_asked_alone() {
    let world = world();
    let search = |q: &str, accounts: &[&str], limit, offset| {
        let spec = QuerySpec::parse_with(q, |_| None);
        let found = world.database.mcp_search(&spec, &of(accounts), limit, offset, &Roles).unwrap();
        found.map(|found| (keys(&found.headers), found.more))
    };
    for q in ["quokka", "is:unread", "from:mae"] {
        let (found, _) = search(q, &[ADA], 10, 0).unwrap();
        assert!(!found.contains(&3), "{q}: {found:?}");
    }
    assert_eq!(search("quokka", &[ADA], 10, 0), Some((vec![2, 1], false)));
    assert_eq!(search("quokka", &[ADA], 1, 0), Some((vec![2], true)));
    assert_eq!(search("quokka", &[ADA], 1, 1), Some((vec![1], false)));
    assert_eq!(search("is:unread", &[ADA, BOB], 10, 0), Some((vec![3, 2], false)));
    assert_eq!(search("has:attachment", &[ADA, BOB], 10, 0), Some((vec![1], false)));
    assert_eq!(search("account:bob@example.test", &[ADA], 10, 0), Some((vec![], false)));
    for q in ["quokka", "is:unread"] {
        assert_eq!(search(q, &[], 10, 0), Some((vec![], false)), "{q}");
    }
}

#[test]
fn a_conversation_is_its_accounts_messages_oldest_first_each_once() {
    let world = world();
    let (said, many) = world.database.conversation(ADA, "t", 10).unwrap();
    let told: Vec<(i64, &str)> = said.iter().map(|one| (one.header.key, one.header.folder.as_str())).collect();
    assert_eq!((told, many), (vec![(1, "INBOX"), (2, "Archive"), (4, "INBOX")], 3));
    assert_eq!((said[0].text.as_deref(), &said[1].text), (Some("One two\n\nthree"), &None));
    let (said, many) = world.database.conversation(ADA, "t", 2).unwrap();
    assert_eq!((said.iter().map(|one| one.header.key).collect::<Vec<_>>(), many), (vec![2, 4], 3));
    assert_eq!(world.database.conversation(BOB, "none", 2).unwrap(), (vec![], 0));
}

#[test]
fn a_scan_gives_the_keys_above_with_those_gone_and_those_on_their_way_out() {
    let world = world();
    let accounts = of(&[ADA]);
    let scan = Scan { accounts: &accounts, after: 1, limit: 10, owed: &[1, 3, 5, 77], since: None };
    let found = world.database.scan(&scan).unwrap();
    let told: Vec<(i64, bool)> = found.above.iter().map(|slot| (slot.key, slot.header.is_some())).collect();
    assert_eq!(told, [(2, true), (4, true), (5, false)]);
    assert_eq!(found.above[2].gone_at, Some(1_793_620_000));
    assert_eq!(found.owed.iter().map(|slot| slot.key).collect::<Vec<_>>(), [1, 5], "another account's is not told");
    assert_eq!(found.newest.unwrap(), (5, mm_mcp::arrivals::witness(ADA, "<5@x>")));
    assert_eq!(found.witness, Some(mm_mcp::arrivals::witness(ADA, "<1@x>")));
    let theirs = world.database.scan(&Scan { after: 3, ..scan.clone() }).unwrap();
    assert_eq!(theirs.witness, None, "who another account's key is, right or wrong, isn't told");
    let some = world.database.scan(&Scan { limit: 1, owed: &[], ..scan.clone() }).unwrap();
    assert_eq!(some.above.len(), 1);
    // Dated since 300: message 4, and 5, which has no copy to read a date of.
    let dated = world.database.scan(&Scan { since: Some(300), ..scan.clone() }).unwrap();
    assert_eq!(dated.above.iter().map(|slot| slot.key).collect::<Vec<_>>(), [4, 5]);
    world.run("UPDATE messages SET ts=0 WHERE pk=12");
    assert_eq!(world.database.scan(&Scan { since: Some(300), ..scan }).unwrap().above[0].key, 2);
    let none = world.database.scan(&Scan { accounts: &[], after: 0, limit: 10, owed: &[1], since: None }).unwrap();
    assert_eq!(none, mm_mcp::ports::Scanned::default());
}

#[test]
fn mail_deleted_in_another_client_is_told_once_its_trash_is_read() {
    let world = world();
    let accounts = of(&[ADA]);
    let ask = |cursor: Option<&Cursor>| {
        since(&*world.database, Asked { accounts: &accounts, cursor, since: None, limit: 50 }).unwrap()
    };
    let start = ask(None).cursor;
    world.run(
        "INSERT INTO message_identity (key, account, identity, gone_at) VALUES (6, 'ada@example.test', '<6@x>', 1793620700)",
    );
    let between = ask(Some(&start));
    assert_eq!((keys(&between.headers), between.cursor.passed, between.cursor.owed.clone()), (vec![], 6, vec![6]));
    world.run(
        "UPDATE message_identity SET gone_at=NULL WHERE key=6; \
         INSERT INTO messages (account, kind, folder, uid, message_key) VALUES ('ada@example.test', 'imap', 'Trash', 3, 6)",
    );
    let then = ask(Some(&between.cursor));
    assert_eq!((keys(&then.headers), then.headers[0].folder.as_str()), (vec![6], "Trash"));
    assert_eq!(keys(&ask(Some(&then.cursor)).headers), Vec::<i64>::new());
}

#[test]
fn each_folders_sync_is_told_for_the_accounts_asked() {
    let world = world();
    let sync = |folder: &str, at: &str, failing: Option<&str>| FolderSync {
        account: ADA.to_owned(),
        folder: folder.to_owned(),
        synced_at: Some(at.to_owned()),
        failing: failing.map(str::to_owned),
    };
    assert_eq!(
        world.database.syncs(&of(&[ADA])).unwrap(),
        [
            sync("INBOX", "2026-11-02T00:00:00+00:00", Some("unreachable")),
            sync("Trash", "2026-11-01T00:00:00+00:00", None)
        ]
    );
    assert_eq!(world.database.syncs(&[]).unwrap(), []);
}

#[test]
fn the_consumers_are_kept_and_changed_in_their_document() {
    let world = world();
    let consumers = Consumers::new(world.records.clone());
    assert_eq!(consumers.all().unwrap().len(), 0);
    consumers
        .add(&New {
            id: "c1",
            name: "watcher",
            token: &Secret::new("a-token".to_owned()),
            accounts: &of(&[ADA]),
            trash: true,
            created: "now",
        })
        .unwrap();
    assert_eq!(Consumers::new(world.records.clone()).with_token("a-token").unwrap().unwrap().id, "c1");
    let kept = world.records.read().unwrap().unwrap();
    assert!(!kept.contains("a-token"));
    assert!(consumers.revoke("watcher").unwrap());
    assert_eq!(consumers.with_token("a-token").unwrap(), None);
}

#[test]
fn calls_are_recorded_for_thirty_days_and_kept_from_the_trails_a_person_reads() {
    let world = world();
    world.run("INSERT INTO audit_events (trail, ts, body) VALUES ('sweep', '2026-01-01T00:00:00+00:00', '{\"kind\":\"sweep\"}')");
    world.records.called("c1", "search_mail").unwrap();
    world.clock.0.store(1, Ordering::SeqCst);
    world.records.called("c1", "new_mail").unwrap();
    world.records.called("c2", "new_mail").unwrap();
    let last = world.records.last_calls().unwrap();
    assert_eq!((last.len(), &last["c1"]), (2, &mm_kernel::when::iso(world.clock.now())));
    let kept = || -> i64 {
        world
            .database
            .read(|c| c.query_row("SELECT COUNT(*) FROM audit_events WHERE trail='mcp'", [], |r| r.get(0)))
            .unwrap()
    };
    assert_eq!(kept(), 3);
    world.clock.0.store(31, Ordering::SeqCst);
    world.records.called("c2", "new_mail").unwrap();
    assert_eq!(kept(), 3, "the first, past thirty days old, is gone");
    let trail = CurationStore::new(world.database.clone(), world.clock.clone());
    let (read, more) = trail.newest(10).unwrap();
    assert_eq!((read, more), (vec![serde_json::json!({"kind": "sweep"})], false), "the sweep's stays, however old");
}
