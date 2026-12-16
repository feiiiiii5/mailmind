//! Who may ask: a token is known by its digest alone, one revoked is known no more, and a document that can't be read
//! lets nobody in and isn't written over.

#![allow(clippy::unwrap_used)]

mod fakes;

use fakes::{ADA, BOB, add, consumers, said};

#[test]
fn a_token_finds_its_consumer_and_no_other_does() {
    let (_, consumers) = consumers();
    add(&consumers, "watcher", "first-token", &[ADA], true).unwrap();
    add(&consumers, "notes", "second-token", &[ADA, BOB], false).unwrap();
    assert_eq!(consumers.with_token("first-token").unwrap().unwrap().name, "watcher");
    assert_eq!(consumers.with_token("second-token").unwrap().unwrap().accounts, [ADA, BOB]);
    for other in ["", "first", "first-token ", "FIRST-TOKEN"] {
        assert_eq!(consumers.with_token(other).unwrap(), None);
    }
}

#[test]
fn neither_the_token_nor_its_digest_prints_and_the_token_is_not_kept() {
    let (document, consumers) = consumers();
    add(&consumers, "watcher", "first-token", &[ADA], false).unwrap();
    let kept = document.0.lock().unwrap().clone().unwrap();
    assert!(kept.contains("token_sha256") && !kept.contains("first-token"), "{kept}");
    let printed = format!("{:?}", consumers.all().unwrap());
    assert!(printed.contains("id-of-watcher") && !printed.contains(ADA), "{printed}");
    let digest = serde_json::from_str::<serde_json::Value>(&kept).unwrap()["consumers"][0]["token_sha256"].clone();
    assert!(!printed.contains(digest.as_str().unwrap()), "{printed}");
}

#[test]
fn a_consumer_revoked_is_let_in_no_more() {
    let (_, consumers) = consumers();
    add(&consumers, "watcher", "t", &[ADA], false).unwrap();
    assert!(consumers.revoke("watcher").unwrap());
    assert_eq!(consumers.with_token("t").unwrap(), None);
    assert!(!consumers.revoke("watcher").unwrap());
}

#[test]
fn an_account_removed_is_read_no_more_even_once_added_back() {
    let (_, consumers) = consumers();
    add(&consumers, "watcher", "t", &[ADA, BOB], true).unwrap();
    assert!(consumers.account_removed("ADA@example.test").unwrap());
    assert!(!consumers.account_removed(ADA).unwrap());
    let one = consumers.with_token("t").unwrap().unwrap();
    assert_eq!(one.reads([ADA.to_owned(), BOB.to_owned()]), [BOB]);
    consumers.account_removed(BOB).unwrap();
    let one = consumers.with_token("t").unwrap().unwrap();
    assert!(one.reads([ADA.to_owned(), BOB.to_owned()]).is_empty(), "with none left it reads nothing");
}

#[test]
fn a_consumer_reads_only_accounts_that_are_there() {
    let one = fakes::consumer(&["Ada@Example.test", BOB]);
    assert_eq!(one.reads([ADA.to_owned()]), [ADA]);
}

#[test]
fn only_a_consumer_that_asks_for_deleted_mail_has_the_trash_synced() {
    let (_, consumers) = consumers();
    add(&consumers, "notes", "a", &[BOB], false).unwrap();
    let read = |of: &[(&str, bool)]| of.iter().map(|(a, t)| ((*a).to_owned(), *t)).collect();
    assert_eq!(consumers.accounts_read().unwrap(), read(&[(BOB, false)]));
    add(&consumers, "watcher", "b", &["Ada@example.test"], true).unwrap();
    add(&consumers, "other", "c", &[ADA], false).unwrap();
    assert_eq!(consumers.accounts_read().unwrap(), read(&[(ADA, true), (BOB, false)]));
}

#[test]
fn a_consumer_that_will_not_do_is_refused_and_nothing_is_kept() {
    let (document, consumers) = consumers();
    for name in ["", "Watcher", "a b", "é", &"a".repeat(41)] {
        assert!(said(add(&consumers, name, "t", &[ADA], false).unwrap_err()).starts_with("a consumer's name is"));
    }
    assert_eq!(said(add(&consumers, "watcher", "t", &[], false).unwrap_err()), "name each account it may read");
    assert_eq!(*document.0.lock().unwrap(), None);
    add(&consumers, "watcher", "t", &[ADA], false).unwrap();
    let again = said(add(&consumers, "watcher", "u", &[ADA], false).unwrap_err());
    assert_eq!(again, "there is a consumer of that name already: revoke it first");
    assert_eq!(consumers.all().unwrap().len(), 1);
    for n in 1..50 {
        add(&consumers, &format!("c{n}"), &format!("t{n}"), &[ADA], false).unwrap();
    }
    assert!(said(add(&consumers, "one-more", "v", &[ADA], false).unwrap_err()).contains("too many"));
}

#[test]
fn a_document_that_cannot_be_read_lets_nobody_in_and_is_not_written_over() {
    let whole = r#"{"id":"i","name":"n","token_sha256":"d","accounts":["a"],"trash":false,"created":"c"}"#;
    for damaged in ["", "[]", "{}", r#"{"consumers":[{}]}"#, &format!(r#"{{"consumers":[{whole}]}}"#)] {
        let (document, consumers) = consumers();
        *document.0.lock().unwrap() = Some(damaged.to_owned());
        assert_eq!(consumers.with_token("t").unwrap_err().class, "ConsumersUnreadable", "{damaged}");
        assert_eq!(said(add(&consumers, "watcher", "t", &[ADA], false).unwrap_err()), "fault ConsumersUnreadable");
        assert_eq!(said(consumers.account_removed(ADA).unwrap_err()), "fault ConsumersUnreadable");
        assert_eq!(document.0.lock().unwrap().as_deref(), Some(damaged));
    }
}
