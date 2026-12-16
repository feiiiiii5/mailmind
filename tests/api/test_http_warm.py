"""Warming folders beyond the Inbox over HTTP (`warm.warm_tick`, `work warm`): off unless asked for. An account asking
(`"warm_folders": true` in the file, while MAILMIND_WARM_FOLDERS is unset) has its Drafts synced every round, its archive
every second and its Sent every third; a Gmail account's All Mail holds its Inbox, so it isn't warmed. The variable, when
set, decides over the file. A sync round warms as it ends, after the Inbox.

Mail lands on the server here without a sync, so only warming brings it in.
"""
import json
from datetime import datetime, timedelta, timezone

import pytest

from fixtures import world as w
import stored as store

LIKE = "ada-inbox-02-lunch-confirm.eml"


def asking(app, world, *emails):
    """These accounts' entries in the file ask to be warmed, written while the server is stopped."""
    path = world.dir / "mailmind.config.json"
    with app.stopped():
        written = json.loads(path.read_text())
        for entry in written["accounts"]:
            if entry["email"] in emails:
                entry["warm_folders"] = True
        path.write_text(json.dumps(written, indent=2))


def land(world, account, folder, tag):
    """One more message in `folder` on the server, which nothing here syncs. Its UID."""
    return world.server.deliver(account, folder, w.variant(LIKE, Message_ID=f"<{tag}@example.test>"))


def stored(account, folder, uid):
    c = store.conn()
    try:
        return c.execute("SELECT 1 FROM messages WHERE account=? AND folder=? AND uid=?",
                         (account, folder, uid)).fetchone() is not None
    finally:
        c.close()


def store_holds(account, folder):
    """How many of `account`'s messages are stored in `folder`."""
    c = store.conn()
    try:
        return c.execute("SELECT count(*) FROM messages WHERE account=? AND folder=?", (account, folder)).fetchone()[0]
    finally:
        c.close()


def examined(world, since, account):
    """The folders `account`'s sessions opened since `since`, in order."""
    return [str(c["args"][0]) for c in world.server.commands[since:]
            if c["user"] == account and c["command"] in ("SELECT", "EXAMINE")]


def logins(world, since):
    """Whose servers were asked anything since `since`."""
    return {c["user"] for c in world.server.commands[since:] if c["command"] == "LOGIN"}


@pytest.fixture
def warming_off(monkeypatch):
    """MAILMIND_WARM_FOLDERS=0 in the server's environment as it starts."""
    monkeypatch.setenv("MAILMIND_WARM_FOLDERS", "0")


@pytest.fixture
def warming_bea(monkeypatch):
    """MAILMIND_WARM_FOLDERS naming Bea, and an entry that is no address, which names no one."""
    monkeypatch.setenv("MAILMIND_WARM_FOLDERS", f" {w.BEA}, not-an-address ")


def test_nothing_beyond_the_inbox_is_warmed_unless_asked(app, world):
    uid = land(world, w.ADA, "Drafts", "draft-unasked")
    since = world.mark()
    app.work("warm")
    assert not stored(w.ADA, "Drafts", uid)
    assert world.server.commands[since:] == []             # not even a LIST


def test_an_account_asking_has_its_drafts_every_round_its_archive_every_second_and_its_sent_every_third(app, world):
    asking(app, world, w.ADA)
    since = world.mark()
    rounds, listed = [], []
    for n in range(1, 5):
        landed = {folder: land(world, w.ADA, folder, f"{folder.lower()}-{n}") for folder in ("Drafts", "Archive", "Sent")}
        began = world.mark()
        app.work("warm")
        rounds.append(sorted(folder for folder, uid in landed.items() if stored(w.ADA, folder, uid)))
        listed.append(bool([c for c in world.server.commands[began:] if c["command"] == "LIST"]))
    assert rounds == [["Drafts"], ["Archive", "Drafts"], ["Drafts", "Sent"], ["Archive", "Drafts"]]
    # Which folder plays each part was found in the first round and kept; and no one else was asked anything.
    assert listed == [True, False, False, False]
    assert logins(world, since) == {w.ADA}


def test_a_gmail_accounts_all_mail_holds_its_inbox_so_it_isnt_warmed(app, world):
    asking(app, world, w.CY)
    since = world.mark()
    for _ in range(6):
        app.work("warm")
    assert set(examined(world, since, w.CY)) == {"[Gmail]/Drafts", "[Gmail]/Sent Mail"}


def test_the_variable_off_warms_no_one_whatever_the_file_asks(warming_off, app, world):
    asking(app, world, w.ADA)
    uid = land(world, w.ADA, "Drafts", "draft-variable-off")
    since = world.mark()
    app.work("warm")
    assert not stored(w.ADA, "Drafts", uid)
    assert world.server.commands[since:] == []


def test_the_variable_names_the_accounts_warmed_over_the_file(warming_bea, app, world):
    asking(app, world, w.ADA)
    ada, bea = land(world, w.ADA, "Drafts", "draft-ada"), land(world, w.BEA, "Drafts", "draft-bea")
    since = world.mark()
    app.work("warm")
    assert (stored(w.ADA, "Drafts", ada), stored(w.BEA, "Drafts", bea)) == (False, True)
    assert logins(world, since) == {w.BEA}


def test_a_sync_round_warms_as_it_ends_after_the_inbox(app, world):
    asking(app, world, w.ADA)
    inbox, draft = land(world, w.ADA, "INBOX", "inbox-then-draft"), land(world, w.ADA, "Drafts", "draft-after-inbox")
    since = world.mark()
    assert app.post("/api/refresh", {}).json["ok"]
    app.settle()
    assert stored(w.ADA, "INBOX", inbox) and stored(w.ADA, "Drafts", draft)
    assert examined(world, since, w.ADA) == ["INBOX", "Drafts"]


def test_a_drafts_folder_another_client_renamed_is_forgotten_and_the_one_that_plays_it_now_warmed(app, world):
    asking(app, world, w.ADA)
    before = land(world, w.ADA, "Drafts", "draft-before")
    app.work("warm")                                       # the parts found: Drafts plays the drafts'
    assert stored(w.ADA, "Drafts", before)
    with world.server.lock:
        world.server.accounts[w.ADA].mailboxes.pop("Drafts")
    world.server.add_folder(w.ADA, "Drafts 2026", "\\Drafts")
    uid = land(world, w.ADA, "Drafts 2026", "draft-renamed")
    app.work("warm")                                       # Drafts found gone: forgotten, and the parts let go
    assert store_holds(w.ADA, "Drafts") == 0
    since = world.mark()
    app.work("warm")
    assert stored(w.ADA, "Drafts 2026", uid)
    assert "Drafts" not in examined(world, since, w.ADA), "a folder gone isn't asked for round after round"


BRIDGE_ARCHIVE = "Bridge-Archive"

def bridge_archive(world):
    with world.server.lock:
        world.server.accounts[w.ADA].mailboxes.pop("Archive")
    world.server.add_folder(w.ADA, BRIDGE_ARCHIVE, r"\Archive")
    now = datetime(2026, 11, 2, 12, tzinfo=timezone.utc)

    def deliver(tag, days, flags=()):
        return world.server.deliver(w.ADA, BRIDGE_ARCHIVE, w.variant(LIKE, Message_ID=f"<{tag}@example.test>"),
                                    flags=flags, when=now - timedelta(days=days))

    # Bridge gives existing mail its UIDs in reverse date order. Make the recent window
    # extend past a month, and make its highest UID an old message.
    recent = [deliver(f"bridge-{i}", i / 30) for i in range(1500)]
    old = deliver("bridge-old", 200)
    deleted = deliver("bridge-deleted", 0, flags=(r"\Deleted",))
    return recent, old, deleted, deliver


def test_a_first_warm_keeps_newest_by_arrival_instead_of_uid(app, world):
    asking(app, world, w.ADA)
    recent, old, deleted, _ = bridge_archive(world)
    app.work("warm")
    app.work("warm")

    assert stored(w.ADA, BRIDGE_ARCHIVE, recent[0])
    assert stored(w.ADA, BRIDGE_ARCHIVE, recent[-1])
    assert not stored(w.ADA, BRIDGE_ARCHIVE, old)
    assert not stored(w.ADA, BRIDGE_ARCHIVE, deleted)
    assert store_holds(w.ADA, BRIDGE_ARCHIVE) == 1500

    # Opening a warmed folder can still read below its arrival cursor.
    response = app.get(f"/api/messages?account={w.ADA}&folder={BRIDGE_ARCHIVE}")
    assert response.status == 200
    app.settle()
    assert stored(w.ADA, BRIDGE_ARCHIVE, old)


def test_a_legacy_uid_cut_fills_its_missing_mail_once_and_then_reads_new_uids(app, world):
    asking(app, world, w.ADA)
    recent, old, _, deliver = bridge_archive(world)
    app.work("sync", w.ADA, BRIDGE_ARCHIVE)
    assert stored(w.ADA, BRIDGE_ARCHIVE, old)
    assert not stored(w.ADA, BRIDGE_ARCHIVE, recent[0])
    c = store.conn()
    try:
        store.set_scan_state(c, w.ADA, BRIDGE_ARCHIVE, "recent")
        c.execute("UPDATE sync_state SET last_uid=? WHERE account=? AND folder=?", (old, w.ADA, BRIDGE_ARCHIVE))
        c.commit()
    finally:
        c.close()

    app.work("warm")
    app.work("warm")
    assert stored(w.ADA, BRIDGE_ARCHIVE, recent[0])
    assert stored(w.ADA, BRIDGE_ARCHIVE, recent[-1])

    assert stored(w.ADA, BRIDGE_ARCHIVE, old)

    # New UIDs still get read incrementally, even when their messages have older dates.
    arrived = deliver("bridge-late-import", 400)
    since = world.mark()
    app.work("warm")
    app.work("warm")
    assert stored(w.ADA, BRIDGE_ARCHIVE, arrived)
    assert not any("SINCE" in str(command["args"]) for command in world.server.commands[since:])
