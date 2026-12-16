//! New mail since a cursor: nothing stored is missed, whatever left and came back in between, and a cursor from another
//! database is said to be lost.

#![allow(clippy::unwrap_used)]

mod fakes;

use fakes::{ADA, BOB, NOW, Stored, header, keys};
use mm_mcp::arrivals::{Arrived, Asked, Cursor, OWED_MOST, since};

fn ask(stored: &Stored, cursor: Option<&Cursor>, dated: Option<i64>, limit: usize) -> Arrived {
    since(stored, Asked { accounts: &[ADA.to_owned()], cursor, since: dated, limit }).unwrap()
}

fn next(stored: &Stored, cursor: &Cursor) -> Arrived {
    ask(stored, Some(cursor), None, 100)
}

#[test]
fn the_first_call_tells_nothing_and_starts_from_the_newest() {
    let stored = Stored::default();
    stored.put(1, ADA);
    stored.put(2, ADA);
    let first = ask(&stored, None, None, 100);
    assert_eq!((keys(&first.headers), first.cursor.passed, first.more, first.lost), (vec![], 2, false, false));
    stored.put(3, ADA);
    let then = next(&stored, &first.cursor);
    assert_eq!((keys(&then.headers), then.cursor.passed), (vec![3], 3));
    assert_eq!(keys(&next(&stored, &then.cursor).headers), Vec::<i64>::new());
}

#[test]
fn a_cursor_made_before_any_mail_tells_the_first_message() {
    let stored = Stored::default();
    let first = ask(&stored, None, None, 100);
    assert_eq!(first.cursor, Cursor::default());
    stored.put(1, ADA);
    assert_eq!(keys(&next(&stored, &first.cursor).headers), [1]);
}

#[test]
fn another_accounts_mail_is_never_told_and_holds_nothing_up() {
    let stored = Stored::default();
    stored.put(1, ADA);
    let first = ask(&stored, None, None, 100);
    stored.put(2, BOB);
    stored.put(3, ADA);
    stored.put(4, BOB);
    let then = next(&stored, &first.cursor);
    assert_eq!((keys(&then.headers), then.cursor.passed), (vec![3], 3));
}

#[test]
fn more_than_the_limit_is_told_over_several_calls_each_once() {
    let stored = Stored::default();
    let mut cursor = ask(&stored, None, None, 2).cursor;
    (1..=5).for_each(|key| stored.put(key, ADA));
    let mut told = Vec::new();
    loop {
        let page = ask(&stored, Some(&cursor), None, 2);
        told.extend(keys(&page.headers));
        cursor = page.cursor;
        if !page.more {
            break;
        }
    }
    assert_eq!(told, [1, 2, 3, 4, 5]);
}

#[test]
fn mail_deleted_before_it_was_told_is_told_once_it_is_found_in_the_trash() {
    let stored = Stored::default();
    let first = ask(&stored, None, None, 100);
    stored.put(1, ADA);
    stored.gone(1, NOW - 60);
    stored.put(2, ADA);
    let between = next(&stored, &first.cursor);
    assert_eq!((keys(&between.headers), between.cursor.owed.clone()), (vec![2], vec![1]));
    stored.put_header(mm_mcp::ports::Header { folder: "Trash".to_owned(), ..header(1, ADA) });
    let then = next(&stored, &between.cursor);
    assert_eq!((keys(&then.headers), then.headers[0].folder.as_str()), (vec![1], "Trash"));
    assert_eq!((then.cursor.passed, then.cursor.owed.clone()), (2, vec![]));
    assert_eq!(keys(&next(&stored, &then.cursor).headers), Vec::<i64>::new());
}

#[test]
fn a_message_gone_days_before_its_key_was_passed_is_owed_all_the_same_until_it_is_forgotten() {
    let stored = Stored::default();
    let first = ask(&stored, None, None, 100);
    stored.put(1, ADA);
    stored.gone(1, NOW - 20 * 86_400);
    let owing = next(&stored, &first.cursor);
    assert_eq!(owing.cursor.owed, [1]);
    stored.0.lock().unwrap().remove(&1);
    assert_eq!(next(&stored, &owing.cursor).cursor.owed, Vec::<i64>::new());
}

#[test]
fn what_is_owed_counts_to_the_limit_and_the_rest_is_told_by_the_next_call() {
    let stored = Stored::default();
    let first = ask(&stored, None, None, 100);
    (1..=5).for_each(|key| {
        stored.put(key, ADA);
        stored.gone(key, NOW);
    });
    let mut cursor = next(&stored, &first.cursor).cursor;
    (1..=7).for_each(|key| stored.put(key, ADA));
    let mut told = Vec::new();
    for more in [true, true, true, false] {
        let page = ask(&stored, Some(&cursor), None, 2);
        told.push(keys(&page.headers));
        assert_eq!(page.more, more, "{told:?}");
        cursor = Cursor::read(&page.cursor.text()).unwrap();
    }
    assert_eq!(told, [vec![1, 2], vec![3, 4], vec![5, 6], vec![7]]);
    assert!(cursor.owed.is_empty());
}

#[test]
fn with_its_accounts_away_a_cursor_waits_for_them() {
    let stored = Stored::default();
    stored.put(1, ADA);
    let cursor = ask(&stored, None, None, 100).cursor;
    let away = since(&stored, Asked { accounts: &[], cursor: Some(&cursor), since: None, limit: 100 }).unwrap();
    assert_eq!((away.cursor, away.lost), (cursor, false));
}

#[test]
fn a_cursor_cannot_ask_whether_another_account_has_a_message() {
    let stored = Stored::default();
    stored.put(1, ADA);
    stored.put(2, BOB);
    let guessed = Cursor { passed: 2, witness: mm_mcp::arrivals::witness(BOB, "<2@example.test>"), owed: vec![] };
    assert!(next(&stored, &guessed).lost, "a right guess is answered as a wrong one");
}

#[test]
fn a_cursor_owes_the_newest_keys_up_to_its_most_and_still_reads() {
    let stored = Stored::default();
    let first = ask(&stored, None, None, 5000);
    let last = OWED_MOST as i64 + 10;
    for key in 1..=last {
        stored.put(key, ADA);
        stored.gone(key, NOW);
    }
    let owing = ask(&stored, Some(&first.cursor), None, 5000).cursor;
    assert_eq!((owing.owed.len(), owing.owed[0], *owing.owed.last().unwrap()), (OWED_MOST, 11, last));
    assert!(owing.text().len() < 6_000, "a key is a few characters of it: {}", owing.text().len());
    assert_eq!(Cursor::read(&owing.text()), Some(owing));
}

#[test]
fn a_cursor_whose_key_is_another_message_now_is_lost_and_the_next_starts_again() {
    let stored = Stored::default();
    (1..=3).for_each(|key| stored.put(key, ADA));
    let cursor = ask(&stored, None, None, 100).cursor;
    let other = Stored::default();
    other.put(3, BOB);
    other.put(4, ADA);
    let lost = next(&other, &cursor);
    assert_eq!((keys(&lost.headers), lost.lost, lost.cursor.passed), (vec![], true, 4));
    assert!(!next(&other, &lost.cursor).lost);
    assert!(next(&Stored::default(), &cursor).lost);
}

#[test]
fn a_cursor_lost_with_a_day_to_start_from_tells_everything_since() {
    let stored = Stored::default();
    (1..=3).for_each(|key| stored.put(key, ADA));
    let cursor = ask(&stored, None, None, 100).cursor;
    let other = Stored::default();
    other.put(1, ADA);
    other.put_header(mm_mcp::ports::Header { ts: Some(5), ..header(2, ADA) });
    let lost = ask(&other, Some(&cursor), Some(NOW - 2 * 86_400), 100);
    assert_eq!((keys(&lost.headers), lost.lost, lost.cursor.passed), (vec![1], true, 2));
}

#[test]
fn since_leaves_out_mail_dated_before_it_and_passes_it() {
    let stored = Stored::default();
    let cursor = ask(&stored, None, None, 100).cursor;
    let dated = |key, ts| mm_mcp::ports::Header { ts, ..header(key, ADA) };
    stored.put_header(dated(1, Some(NOW - 10)));
    stored.put_header(dated(2, Some(0)));
    stored.put_header(dated(3, None));
    stored.put_header(dated(4, Some(5)));
    let told = ask(&stored, Some(&cursor), Some(NOW - 100), 100);
    assert_eq!((keys(&told.headers), told.cursor.passed), (vec![1, 2, 3], 4), "mail with no date is told");
}

#[test]
fn since_alone_tells_what_is_there_already() {
    let stored = Stored::default();
    (1..=3).for_each(|key| stored.put(key, ADA));
    let told = ask(&stored, None, Some(NOW - 2 * 86_400), 2);
    assert_eq!((keys(&told.headers), told.more), (vec![1, 2], true));
}

#[test]
fn a_cursor_reads_back_and_nothing_else_does() {
    let cursor = Cursor { passed: 91, witness: u64::MAX, owed: vec![4, 17, 91] };
    assert_eq!(Cursor::read(&cursor.text()), Some(cursor.clone()));
    assert!(!cursor.text().contains(['=', '+', '/']));
    use base64::Engine as _;
    let made = |plain: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(plain);
    assert!(Cursor::read(&made("1.9.a.3")).is_some());
    for not_one in ["", "!", "1.2.a.3", &"A".repeat(70_000)] {
        assert_eq!(Cursor::read(not_one), None, "{not_one}");
    }
    for plain in ["2.2.a.3", "1.2.a", "1.2.a.3.4", "1.-2.a.3", "1.2.g.3", "1.2.a.3,", "1.2.a.x", "1.2.a.3", "1..a."] {
        assert_eq!(Cursor::read(&made(plain)), None, "{plain}");
    }
    let too_many = vec!["1"; OWED_MOST + 1];
    assert_eq!(Cursor::read(&made(&format!("1.9999.a.{}", too_many.join(",")))), None);
}
