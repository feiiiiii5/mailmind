# Concurrency

Every job that talks to an account's IMAP server runs through
`on_gate(gates, account, priority, wait, job)` (`mm_mailbox::gates`, over `mm_server::gates::AccountGates`): the
requests that open and file mail, undo, reconcile, a sweep, expiry, the body backfill, the outbox, a draft's push
and the command path. Each account has a gate of its own, so one account's slow or black-holed server holds up only
its own jobs. Waiting jobs go by priority, then in turn. A job that passes several accounts (a draft moved to another
account, which deletes its copy on one server and saves it on the other) runs through `on_gates(gates, accounts, ...)`
and takes only those accounts' gates, all together once every one is free, so two such jobs never each hold a gate
the other waits for; while it waits, a later job for any of its accounts waits behind it.

A job runs on its caller's thread. An account's jobs' kept connection is lent *inside* the gate. The 300 s
sync and IDLE's syncs take no gate: they borrow the account's other kept connection, the background's.
`Syncing::sync_guarded` (`mm_mailbox::syncing`) is
their single-flight: a sync asked for while one runs is recorded, and the running one goes round
again for it as it ends.

That flight is each account's own: a round syncs the accounts
not already syncing side by side, a thread each, and an account asked for while its sync runs goes round again as
it ends, so one slow server holds up no other account's sync. An Inbox's first scan stores its newest 500 messages
and leaves the rest to the `older-mail` lane (`Syncing::read_older`), which reads them newest first, 500 a step and
`OLDER_STEPS` steps of each folder a round, a thread an account, and takes no gate either. A first scan that leaves
older mail, the Inbox's or another folder's as it opens, sets the lane's round going at once, and so does an
account's next sync that works after a round of it met trouble that may pass. It runs in the read-only
profile too, where the sync doesn't: it only EXAMINEs and peeks and writes only the database, so a folder first
opened there is read to its oldest message. Opening an Inbox whose first scan hasn't begun joins the account's sync
(`InboxSync`) rather than scanning it again on the gate, so a message opens meanwhile.

- A job is a function, not a block: it returns what its caller needs instead of setting the
  caller's variables.
- Each names its account, or the accounts it passes (`on_gates`), and a `gates::Priority`: `Interactive`, `AfterUser`, `Sync` or
  `Maintenance`. A run over every account is not work across accounts: `/api/sweep` goes
  one job per account on its own gate, in turn (`mm_curation::sweeping`). Reconcile
  (`Reconciler::reconcile_account` in `mm_mailbox::reconcile`) goes further: one job per folder a sync has stored
  for the account (`reconciled_folders`), so it never holds a gate across folders.
- Background work passes `Wait::Not` and skips its turn on `Refused::Busy`, so it never stalls
  the user. The draft push job is the exception: it waits `PUSH_WAIT` (`mm_compose::drafting`) at `AfterUser`, so a draft closed reaches its server
  in seconds while the account is busy, and a person's own change still goes first. `Wait::For` refuses with `Busy` a job not let in by then, and it never runs.
  A job that waits on a gate from inside a job is refused (`Refused::Nested`) instead of hanging; one that
  takes another account's gate with `Wait::Not` may. A person's move tried after its answer yields first
  (`Gates::run_yielding`): it waits in the place it asked in from the start, but for `MailCommands::YIELD` it stands
  aside for a job a person waits on (`Interactive`), while background work asking then waits behind it or is turned
  away, and its `Wait` counts from the end of the yield. The yield and the waits count on the gates' time
  (`Seams::gate_time`): the system's monotonic clock in every program, which `mm-server/tests/answered_moves.rs` holds still to
  keep a try yielding until it has read a body. An Undo entry that names no account (a snooze) asks no
  server and takes no gate.
- Tests ask `Gates::held(account)`, and hold the gate on a thread of their own, which runs a job like any caller
  (`mm-server/tests/gates.rs`). A `Fault` with `stall` set black-holes a command of the fake IMAP server
  (`tests/fakes/imap_server.py`).

`mm_mailbox::warm` (multi-folder sync)
is **default-off** behind `MAILMIND_WARM_FOLDERS`, or an account's own `"warm_folders"` key while the variable is unset. Code must
work with it unset. An account's Trash is warmed apart from both: first, every round, where a program that reads its mail
over MCP asked for it and the process answers such programs (`mcp_wiring::accounts_read`).

`/mcp` answers eight requests at once (`mcp_wiring::AT_ONCE`); another waits 10 seconds for its turn, then gets a 503. Each
is answered on the blocking pool and holds its turn until that work ends, its client gone or not. At most four of them
fetch a body from a mail server (`FETCHES`), which can take minutes where one doesn't answer: one more waits 5 seconds,
then is told to ask again, so what reads only stored mail goes on.

Every account's connections are kept, with no switch (`mm_mailbox::kept`, bound in
`mm_server::app` and `kept_wiring`), two of them (`kept::Lane`). The jobs that hold an account's gate (a message opened,
a folder synced as a person opens it, a change and its undo, a folder made, renamed or deleted, the Trash found in the
server's LIST, the body backfill, the outbox's copy to Sent, a draft kept on the server) share one logged-in session,
the jobs', lent only to a job holding that gate (`Gates::holds`) and to one at a time. The sessions that hold no gate
(the background sync and IDLE's syncs, a first scan's older mail, a folder warmed, the folder rail's LIST and STATUS,
which `wiring::KeptSessions` opens) share the other, the background's, one at a time, so a long sync never keeps a
person's next job waiting for a connection, nor a job the sync. A job whose own is out (a second session inside it)
borrows the background's where it is free; only a session that finds each it may have out logs in for itself, and out
after. IDLE keeps one connection of its own an account (`mm_mailbox::realtime`), opened again only after it fails or a
renewal asks. Each kept connection is checked and replaced alike: a NOOP,
under ten seconds, checks it before each lending; one ten minutes old or lent 200 times is logged out and another
opened, and a Proton Bridge connection after 90 seconds or 40 lendings (`kept_wiring::keeping_of`). One kept that has
served its time is logged out within `kept::SWEEP_SECONDS` (30) by the `kept` job (`KeptServers::retire_spent`), rather
than left logged in until its next lending finds it spent. On Bridge the periodic sync, every five minutes, comes long
after its connection's 90 seconds: there only syncs that come close together (IDLE's) share a login, the periodic sync
logs in again, and the background connection is not held against Bridge's few between them. Each job starts as
on a new connection: a command that needs a folder is refused until the job selects one (an APPEND, which names its
own, goes on regardless), and a job that selected one gives it back with UNSELECT where the server offers it (RFC
3691, never CLOSE, which expunges), so the server holds no folder open between jobs. That is a round trip at the end of
each such job; a server without UNSELECT keeps the last job's folder selected. The connection remembers
that folder, whichever job selected it: a rename or delete of it, or of a folder it sits inside, ends what the job may
ask of it there, and the connection is logged out as it comes back rather than kept, since servers differ in what they
do with a session whose folder went. A lending that ends with the connection lost, a failure or a panic drops it. A
wake from sleep (`Host::woke`) drops every kept connection without a LOGOUT, as the server forgot them while the Mac
slept; an account changed or removed (`kept_wiring::KeptHeard`) logs its own out, now or as it comes back, even when the
removal comes as a job is logging it in. A quit (`Host::close`, and `mailmind-server` once it stops serving) logs them
all out together, each on a thread of its own, and waits `QUIT_SECONDS` (four) at most; `mailmind-server` stops so on
Ctrl-C's SIGINT or a SIGTERM, and exits 0. A kept connection sends ENABLE CONDSTORE for the first job that reads by
MODSEQ (a folder's sync), before that job's SELECT, where the server offers it; one whose server offers no UNSELECT,
where a job's folder stays selected after it, sends it as it opens, since ENABLE can't follow a SELECT.
`/api/debug/pool` says what is kept: each connection with its lane (`jobs` or `background`), how often it was lent and
its age, and how many of IDLE's workers hold a connection in IDLE now (one resting after a failure, or still logging
in, holds none); no account named.

IDLE's workers follow the configuration. `Realtime` (`mm_mailbox::realtime`) runs them on a `Supervisor`
(`mm_mailbox::idle_supervisor`), and says what a
worker does: which accounts, how each is reached, the IDLE loop and what a change does.
`Realtime::reconcile`, which the account events call (`idle_wiring::IdleHeard`),
retires the worker of an account removed, disabled or now reached another way (kind, host, port,
TLS, credential), and starts one for each account without one, up to `MAX_IDLE_ACCOUNTS`. An alias
or signature change leaves the worker be. A worker also checks its account after each IDLE cycle,
so an edit of the file, which publishes nothing, still reaches it. The command path gives up a queued
move whose account is gone, as the outbox does a send.

A worker whose connection failed rests (5 s, doubling to 5 minutes) and asks for a sync of its account once its next
connection is ready: the server answers again, and the sync says so. One whose connection served 10 s or more and was
lost connects again at once, with no rest (`Rests::at_once_after`), so a server gone
away is found gone within moments, and a connection the server dropped is back. Meanwhile every login, IDLE's and every job's,
goes through `ImapLogin::open` (`login_wiring`), which tells the sync of one that couldn't be made
(`Syncing::unreached`): trouble that may pass shows at once as trying again, the tabs hear `sync-trouble`, and the
sync runs now where this process runs one, rather than the status saying Synced until the next round, minutes on.
One dropped connection that connects again at once logs in, and shows nothing. While an account's trouble may pass, the
`retry` job tries its sync every 20 s (`Syncing::try_unreached`, `sync_health::RETRY_SECONDS`), so it says it synced within
moments of the server answering again, not when IDLE's rest or the next round ends, minutes on. A try that fails changes
nothing and says nothing: it counts no failed sync, so trouble shows as it would have. A sync that works after one that
failed, a try's or any other, and a person's Retry, hurry the account's IDLE worker (`server_back`, then
`Realtime::hurry`): one resting leaves its rest and connects now, its rests starting
over, so mail that comes once the server is back is heard without a Get New Mail. One serving on a connection is left be.

`Realtime::stop` and a retirement only interrupt a worker's session (`Interrupt::interrupt`, a
socket shutdown); the worker closes its own connection. Closing a socket another thread may be
about to wait on frees its descriptor number for the next socket opened.

`Environment::profile` (`mm-server/src/environment.rs`) reads the profile from `MAILMIND_PROFILE` (`full`, the default, or
`read-only`) and the older `MAILMIND_NOSYNC`, which still selects read-only and wins when the two
disagree. A value either doesn't take fails toward read-only, a profile name it doesn't know included.
`Environment::read_only` asks the profile.
