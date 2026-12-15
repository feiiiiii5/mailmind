//! `mailmind-server mcp add|list|revoke`: who may read mail over MCP, kept by hand. A token is in its own file, which
//! its owner alone can read, and nowhere else; an account must be one MailMind reads; and what it can't do leaves
//! nothing behind.

#![allow(clippy::unwrap_used)]

mod stand_in;

use std::path::PathBuf;
use std::sync::Arc;

use mm_server::Seams;
use mm_server::environment::Environment;
use mm_server::mcp_command::{Refused, run};
use mm_store::mcp::McpRecords;
use stand_in::{ADA, BEA, Imap, Loopback, World};

fn world() -> World {
    stand_in::world(Imap::start(), &[ADA, BEA], &[("MAILMIND_MCP", "1")])
}

fn ask_with(world: &World, more: &[(&str, &str)], words: &[&str]) -> (Result<(), Refused>, String) {
    let hex = "5e".repeat(32);
    let mut pairs = vec![("MAILMIND_HOME", world.home.path().to_str().unwrap()), ("MAILMIND_DB_KEY", hex.as_str())];
    pairs.extend_from_slice(more);
    let seams = Seams {
        clock: world.clock.clone(),
        outside: Arc::new(Loopback),
        keychain: world.keychain.clone(),
        sanitizer: Arc::new(mm_server::real::Sanitizing),
        mail_hosts: Arc::new(mm_server::mail_hosts::NoLookups),
        local_ai: Arc::new(mm_server::local_ai::NoLocalServers),
        gate_time: Arc::new(mm_server::gates::Monotonic),
    };
    let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let mut said = String::new();
    let done = run(&args, &Environment::from_pairs(pairs), &seams, &mut |line| said.push_str(&format!("{line}\n")));
    (done, said)
}

fn ask(world: &World, words: &[&str]) -> (Result<(), Refused>, String) {
    ask_with(world, &[("MAILMIND_MCP", "1")], words)
}

fn file(world: &World, name: &str) -> PathBuf {
    world.home.path().join(name)
}

#[test]
fn a_program_added_has_a_token_in_its_own_file_and_the_running_server_knows_it() {
    let world = world();
    let to = file(&world, "watcher.token");
    let words = ["add", "watcher", "--account", "ADA@example.test", "--account", ADA, "--trash", "--to"];
    let (done, said) = ask(&world, &[&words[..], &[to.to_str().unwrap()]].concat());
    assert_eq!(done, Ok(()));
    let token = std::fs::read_to_string(&to).unwrap();
    let token = token.strip_suffix('\n').unwrap();
    assert_eq!(token.len(), 43);
    assert!(!said.contains(token) && said.contains(ADA), "{said}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&to).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let consumers = &world.app.mcp.as_ref().unwrap().consumers;
    let one = consumers.with_token(token).unwrap().unwrap();
    assert_eq!((one.name.as_str(), one.accounts.as_slice(), one.trash), ("watcher", &[ADA.to_owned()][..], true));

    let (done, said) = ask(&world, &["list"]);
    assert_eq!(done, Ok(()));
    assert!(said.starts_with("watcher: reads ada@example.test, with their Trash; added 2026-11-02T"), "{said}");
    assert!(said.contains("never in the last 30 days") && !said.contains(token), "{said}");
    let records = McpRecords::new(Arc::new(stand_in::database(world.home.path())), world.clock.clone());
    mm_mcp::ports::CallTrail::called(&records, &one.id, "new_mail").unwrap();
    assert!(ask(&world, &["list"]).1.contains("asked last at 2026-11-02T"));

    assert_eq!(ask(&world, &["revoke", "watcher"]).0, Ok(()));
    assert_eq!(consumers.with_token(token).unwrap(), None);
    assert_eq!(ask(&world, &["revoke", "watcher"]).0.unwrap_err().code(), 1);
    assert_eq!(ask(&world, &["list"]).1, "No program may read mail over MCP.\n");
}

#[test]
fn what_it_cannot_add_leaves_no_token_and_no_program() {
    let world = world();
    let to = file(&world, "t");
    let to = to.to_str().unwrap();
    for (words, why) in [
        (vec!["add", "watcher", "--account", "cy@example.test", "--to", to], "isn't an account MailMind reads"),
        (vec!["add", "The Watcher", "--account", ADA, "--to", to], "a consumer's name is"),
        (vec!["add", "watcher", "--account", ADA, "--to", "/nowhere/at/all"], "can't be written"),
    ] {
        let (done, said) = ask(&world, &words);
        let refused = done.unwrap_err();
        assert!(refused.words().contains(why) && refused.code() == 1, "{refused:?}");
        assert!(said.is_empty() && !file(&world, "t").exists(), "{words:?}");
    }
    assert_eq!(ask(&world, &["list"]).1, "No program may read mail over MCP.\n");
    std::fs::write(to, "mine").unwrap();
    let refused = ask(&world, &["add", "watcher", "--account", ADA, "--to", to]).0.unwrap_err();
    assert!(refused.words().contains("is there already"), "{refused:?}");
    assert_eq!(std::fs::read_to_string(to).unwrap(), "mine");
    // A second of the same name takes nothing from the first.
    let (one, two) = (file(&world, "one"), file(&world, "two"));
    assert_eq!(ask(&world, &["add", "watcher", "--account", ADA, "--to", one.to_str().unwrap()]).0, Ok(()));
    assert!(ask(&world, &["add", "watcher", "--account", ADA, "--to", two.to_str().unwrap()]).0.is_err());
    assert!(one.exists() && !two.exists());
}

#[test]
fn what_it_does_not_do_is_its_usage() {
    let world = world();
    for words in [
        &[][..],
        &["show"],
        &["list", "all"],
        &["revoke"],
        &["add", "watcher"],
        &["add", "watcher", "--to", "x"],
        &["add", "watcher", "--account", ADA],
        &["add", "watcher", "--account"],
        &["add", "--account", ADA, "--to", "x"],
        &["add", "watcher", "--account", ADA, "--to", "x", "--to", "y"],
        &["add", "watcher", "--account", ADA, "--to", "x", "--token", "y"],
    ] {
        let refused = ask(&world, words).0.unwrap_err();
        assert!(refused.code() == 2 && refused.words().starts_with("usage: "), "{words:?}");
    }
}

#[test]
fn it_says_when_the_server_would_answer_nobody_and_needs_a_database_and_one_person() {
    let world = world();
    let to = file(&world, "t");
    let words = ["add", "watcher", "--account", ADA, "--to", to.to_str().unwrap()];
    let (done, said) = ask_with(&world, &[], &words);
    assert_eq!(done, Ok(()));
    assert!(said.contains("MAILMIND_MCP is off here"), "{said}");
    let refused = ask_with(&world, &[("MAILMIND_SIGN_IN_ISSUER", "https://mail.example.test")], &["list"]).0;
    assert!(refused.unwrap_err().words().contains("webmail"));
    stand_in::database(world.home.path()).read(|c| c.execute_batch("PRAGMA user_version=3")).unwrap();
    assert!(ask(&world, &["list"]).0.unwrap_err().words().contains("isn't at this version"));
    std::fs::remove_file(file(&world, "mailmind.db")).unwrap();
    assert!(ask(&world, &["list"]).0.unwrap_err().words().contains("no database yet"));
    assert!(!file(&world, "mailmind.db").exists());
}
