# Architecture

Pipeline, roughly in data-flow order:

```
mailmind.config.json → mm-accounts → the Mailbox's Ingest → mm-curation's classifier → mm-store (the encrypted database)
                                                                ↓
                                              mm-assistant (the AI chosen) → mm-server + web/
```

Around that spine: `mm-mailbox` (IMAP writes, IDLE), `mm-compose`
(send), `mm-discovery` (FTS + operator grammar), `mm-calendar` (invites), and `mm-assistant`
(everything asked of the AI: Claude, or the provider a person chose).

`mm_discovery::query` reads a date with no zone at the person's own midnight. `mm_store::discovery::visible` leaves snoozed
mail out of a search and of what a command acts on, unless the query says `is:snoozed`. `mm_store::discovery::BM25` is the one
table of ranking weights, which Ask uses too. A message is one search result
however many folders hold it: among the copies the query found, the one in the Inbox, else any but All Mail's
(`in_folders_playing` in `mm-store/src/discovery.rs`, by the role the Mailbox gives each folder).

`mm_content::mime::fields` is the one way a sync reads a message's header fields: the first of a header given twice, each
value unfolded before anything decodes it, since an encoded word and an address list both go wrong across a fold. A
header byte that isn't UTF-8 reads as windows-1252 (`header_text`), never as U+FFFD, so two senders that differ only in
one stay two addresses for a rule to tell apart; the reader's To, Cc and Reply-To read such a byte the same way
(`header::unfolded`). Mail stored before this read each one as U+FFFD, so `Fields::read_before` keeps that reading of a
message's identity beside: `mint_key` and `is_known` find the message by it and give its identity the reading of now,
with its key. A sender rule written with U+FFFD names what it named then, each U+FFFD any character that isn't ASCII
(`rules::named_then`). A row stored then keeps the sender it was stored with; a copy stored afresh reads it as now.
`mm-content/src/mime/walk.rs` takes an attached email as one part of its message, as a reader does; what it holds isn't
the outer message's. `Fields::recipient_addrs` is To and Cc as bare addresses, lower-case, each once.

`message_labels` holds a Gmail copy's labels, read as a sync fetches it and going with the copy; `label:` searches it.

`messages.recipients` is the decoded To and Cc as text, for search. `message_recipients` holds each address of each copy,
written at ingest (`mm-store/src/mailbox_sync.rs`) and again when a body is stored (`mm-store/src/mailbox/bodies.rs`),
and goes with the copy. It is what `mm_discovery::known` asks.

The app is one view, a real folder-and-account client whose Inbox opens on today's brief
(`features/assistant/Brief.tsx`, built from the `/api/digest` items and the stored `/api/briefing` narrative; its
side column from `/api/upcoming` and `/api/waiting-on-others`).

## The server and its crates

The app lives in `core/crates`: the server is `mm-server`, over a crate for each context, `mm-store`, `mm-content` and
`mm-kernel`. [clients.md](clients.md) says how the same crates reach each shell.

- `mm_server::environment` declares every environment variable MailMind reads, `MAILMIND_*` and the two
  `ANTHROPIC_*` ones: `VARIABLES` is the one list of what each is for, and each has a method on `Environment` whose
  doc comment says how it reads and what a value it doesn't take reads as. It is the only module of the server and the
  crates under it that reads the environment, by convention: nothing checks it. `Environment::of_process` reads the
  process's once, and a test makes one of its own with `Environment::from_pairs`. Its `Debug` prints names, never a
  value. A new variable is declared there, and the README's table names it. `MAILMIND_TEST_CLOCK` and `MAILMIND_TEST_NOW`
  are a test's run alone, and stay out of `VARIABLES`.
- `environment::Settings` is the one source of the data paths: `Settings::db()` and `Settings::config()`.
  `Environment::settings` reads `MAILMIND_HOME`, which names the data directory, and nothing creates it. `App::assemble`
  is handed the settings, the port and the folder the page was built into, so no code reads a path from a global, and
  a test gives an app a data directory of its own. `mailmind-server [port]` names the port (8721 with none).
- `App` (`mm-server/src/app.rs`) holds what lives between requests: each context's use cases with their caches, the
  kept connections, the sync status, Undo's stack. `App::assemble` makes one, in the order they use each other, and a
  route reaches a use case through it and nowhere else (`app.attention.snoozing`, `app.compose`). A context never names
  another, so where one context's port is another's use case the glue is in `mm-server`: `wiring`, `sync_wiring`,
  `filing_wiring`, `command_wiring`, `login_wiring`, `account_wiring`, `arrival_wiring`, `plan_wiring`, `backfill_wiring`,
  `idle_wiring` and `kept_wiring`, with `bound` (Discovery, Curation, Attention), `reading`, `assistant_wiring`,
  `compose_wiring`, `cleanup_wiring` and `calendar_wiring` assembling a context's own. Nothing is global, and the app
  holds no test hooks: what a test must control comes in as `Seams` (the clock, the Keychain, `Outside`, the sanitizer,
  the nameservers, the model servers on this Mac, the time the IMAP gates count on). `mailmind-server` passes the real ones (`real::seams`), and the
  served suites' launcher (`mm-served`) a frozen clock, a Keychain of its own and a tripwire.
- There is no bus. A context says what happened through an events port of its own: the Mailbox's
  `mm_mailbox::sync_ports::Events` (`MailboxEvent`), Attention's `mm_attention::ports::Events` (`AttentionEvent`),
  Compose's `mm_compose::sending_ports::Events` (`ComposeEvent`: `Sent`, `Failed` and `DraftCopyRemoved`) and Accounts'
  `mm_accounts::ports::AccountEvents` (`AccountChange`). `mm-server/src/heard.rs` hears them: `Heard` lets go of the
  stats what happened made stale and tells the tabs, and `AccountsHeard` hands each account event to its logins, its
  syncs in flight and the sync status, then to IDLE's workers (`idle_wiring::IdleHeard`, which calls
  `Realtime::reconcile`) and the kept connections (`kept_wiring::KeptHeard`). `MailboxEvent::Restored` (a queued move
  that won't happen) refreshes the tabs as `Applied` does.
  `Workers::start` (`mm-server/src/workers.rs`) is the startup of the background work. Full, that is the outbox's and
  the command path's drains, the jobs and IDLE; read-only, the snooze job and the reading of a first scan's older
  mail. `Workers::for_programs` is the same for `mailmind-server mcp serve` ([MCP](mcp.md)), an App in `Mode::Programs`:
  what brings mail in, IDLE included, and nothing that changes a server's mail, sends, tells a person or asks the AI.
- `mailmind-server [port]` (`mm-server/src/main.rs`) is how the app runs, and `just run [port]` builds the page and the
  server first. It opens the data directory, makes or upgrades the database, assembles the `App` and serves it with
  axum over hyper's HTTP/1.1, bound to 127.0.0.1 (`Server::bind`). Every route is an `async fn`, and its use case runs
  on a thread of tokio's blocking pool (`routes::run`), never on the threads answering requests (see
  [Routing](routing.md)). `serve::answer` runs the perimeter (`mm_server::perimeter`, see
  [Security model](security.md)) before any of it, and before a body is read. A tab on the event stream holds no
  thread: its `TabStream` is polled for its next frame and the hub wakes it, and how many there are is what the hub
  lets listen (`events::MAX_LISTENERS`). `Server::run` stops accepting when it is told to stop, then waits up to its
  grace, 3 s in `mailmind-server`, for the requests being answered (`Work::settle`). The Mac app runs the same `App` in
  its own process, through `mm-host`, with no port open.
- One program serves many people in a webmail install ([installing](installing.md)): with `MAILMIND_SIGN_IN_ISSUER`
  set, `mailmind-server` is in people mode (`serve_people` in `main.rs`). `Server::run` takes a `Serving`: `One(App)`,
  the page on a person's own computer, answered by `serve::answer`; or `People(Front)`, an install's people.
  - `People` (`mm-server/src/people.rs`) holds them, each in a folder of their own, `people/<id>` in the data
    directory, named by their `PersonId`, with a database, a config and sealed secrets of their own. `People::person`
    opens a person's App once however many ask at once, with its router and its `Workers`; `open_known` opens every
    known person's as the install starts, `close` and `close_all` stop them, and a tombstoned folder is never opened.
    Each App is a whole `App`, as on a computer, over that person's folder: two people's share only the process and
    the seams theirs are made from (the clock, the sanitizer, the nameservers). Their seams are made for them (`real::seams_for_person`): a
    `PersonOutside` that reaches only their own folder and public hosts, a `LayeredKeychain` over their own sealed
    items, and no model servers on this machine. See [People in one program](security.md#people-in-one-program).
  - `front` (`mm-server/src/front.rs`) answers every request in people mode, before any person's App: the perimeter's
    checks that need no one signed in, the sign-in's own routes (`/auth/login`, `/auth/callback`, `/auth/logout`), the
    session the request's cookie names, the install's admin routes (`/api/admin/*`, `routes::admin`) for an admin's
    session, and then that person's App through `serve::answer_with`, with their session's CSRF token as its guard. Without a session the API answers the `sign-in` problem (401) and a page is sent to sign in.
    `Front::watch` checks each signed-in person is still there every minute, and `reconcile`
    (`mm-server/src/reconcile.rs`) keeps the folders in step with Stalwart's directory as the install starts and
    nightly.
  - `sessions` (`mm-server/src/sessions.rs`) keeps the sessions in memory alone, and the rate limits on the sign-in.
    A restart signs everyone out.
  - `app::Assembly` says how an App is assembled, beside its seams: the names it answers to (`Own`), its `Mode`
    (`Desktop`, or `Person` for a webmail person's) and, for a person, the AI limit their admin set. `App::assemble`
    keeps its signature and assembles a desktop one; `App::assemble_with` takes an `Assembly`. It is not part of `Seams`:
    a mode is what the app is, not how a test stands in for the world, and every test and launcher that writes a
    `Seams` (some thirty of them) would have had to name it.
  - `mm-stalwart` is the protocol crate for Stalwart, the mail server an install runs beside it, on `mm-net`: `oidc`,
    its OpenID provider (discovery on the back channel, `MAILMIND_SIGN_IN_VIA`, the code's exchange with PKCE, a
    refresh, userinfo and ES256 ID tokens), and `directory`, the install's people as the read-only API key lists them
    over JMAP. `mm-server`'s `install_tokens` keeps each person's tokens, through `oidc`, for their IMAP and SMTP logins.
- `Environment::profile` says how the process runs, `full` or `read-only` (see Writes,
  undo, and offline), and `Environment::read_only` is what the wiring asks.
- `mm_mailbox::gates` is the IMAP gate every live-IMAP job passes (see
  Concurrency): the `Gates` port, which `mm_server::gates::AccountGates` keeps, a gate for each account or one for all.
  `mm_mailbox::kept::KeptServers` holds the two connections kept for each account (`Lane`): one between the jobs on its
  gate, one between the sessions that take none, the sync's, the older mail's and the folder rail's (`Keeping` says for
  how long). `mm_mailbox::idle_supervisor::Supervisor` keeps
  one worker thread per key in line with what's wanted, and knows nothing of IMAP.
- `mm_server::workers::Jobs` runs the background jobs. A job is a round (a
  function doing one round of the work) on a lane of its own, a thread named `job:<name>`, so
  its rounds never overlap. A round may return the seconds until its next; one that fails or panics is
  logged and counted, and the job goes on. `Workers::start` is the job table: `snooze` and `older-mail` (a first scan's
  older mail, read a few steps a round) in
  every profile, then `sync`, `retry` (an account whose server didn't answer, tried every
  `sync_health::RETRY_SECONDS`), `reconcile`, `draft-push`, `expire`, `forget`, `backfill`, `assess`, `draft-ahead`, and
  `brief-ahead`, `review-ahead` and `tidy` (each only for a person who turned it on)
  in a full one. `assess` triages the mail that has no summary yet, outside the sync's round,
  and a sync that brought new mail kicks it (`AroundSync::new_mail`). With AI off, or triage held back
  by the cost governor (see [AI calls](ai.md)), it tries nothing: `Assessments::summarize_pending` returns 0
  at once, and a round (`Assessments::round`) that is only yielding to a click comes back in `ASSESS_YIELD` seconds.
  `/api/debug/jobs` shows each job's timing and last outcome, an error as its class name only.
  The served suites start no workers: their `work` line runs one pass of a job (`mm-testworld/src/jobs.rs`).
- `mm_kernel::log` is the log, and `mm_server::logging` where its lines go. A module logs with
  `log::warning(TAG, "%(job)s failed", &[(Field::Job, name)], Some(class))`. A message is a `&'static str`, so it is a
  literal. A value shows only under a name of `Field`,
  anything that looks like an address is withheld even there (`logging::shown`), and of an error only the class shows.
  A new name joins `Field` only if its value can never be a person's. A line goes to standard error for someone at a
  terminal (`WARNING [jobs] sync failed: ConnectionReset`), from the moment `logging::to_terminal` installs the sink.
  Once `logging::keep_in` has the data directory, it also goes as a JSON object to `mailmind.log` in it,
  rotated and readable by its owner only. `MAILMIND_LOG_LEVEL=debug` shows debug lines and a panic's own words at
  the terminal, never in the file. `mailmind-server` and the Mac app's host (`Host::open`) install it (see
  [clients.md](clients.md)). `/api/debug/health` says how the job
  lanes, IDLE's workers, the queues, the breaker and today's AI ledger stand, in ids and counts, and reading it
  doesn't count as someone here. Clippy's `print_stdout` is on for the workspace and `just core-verify` takes warnings as
  errors, so nothing prints with `println!`: a command's own output (`mailmind-server page-limits`, `db check-upgrade`)
  is written to standard output by name.
- `mm_kernel::events::Topic` is every topic the app tells the open tabs, and `Events` the port a use case that tells
  them something takes. An event's data is a JSON object of ids and counts. Nothing
  told this way is durable: work that must survive a crash is a queue row written with the change.
- `mm_server::events::Hub` is the hub behind `/api/events`, the live event stream. `Hub::publish`
  numbers each event `<run>-<n>` and keeps the last `RING` (512). A tab resumes after the `Last-Event-ID`
  its EventSource sends; one the hub can't resume (an earlier run, or further back than it keeps)
  gets one `resync`. `Topic` is a closed set, so nothing publishes a topic outside it. `useRealtime` in
  `web/src/app/realtime.ts` listens for each one, and for `resync` and `hello`: a new topic is added in both, by hand.
  Data carries ids and counts, never a subject. Golden files write the
  run as `<run>`.
- `mm_mailbox::workers::Queue` is what the outbox and the offline move queue give their worker, `run_forever`
  (see [Writes, undo, and offline](writes-and-undo.md)): rows a crash left running go back, then a pass whenever one is
  kicked or comes due. The rows are the store's (`mm-store/src/mailbox_commands.rs`, `mm-store/src/compose.rs`).
- `mm_assistant::flights::SingleFlight` makes each costly AI read once. Only one
  run goes at a time for each key. A caller that finds one going waits, then reads what it
  stored. The leader reads again before it makes, unless `recheck` false asks for a fresh one.
  The brief and delta (`Briefs`), the review (`Reviews`) and thread summaries (`ThreadDigest`) each hold one, and so
  does drafting ahead (`PreparedReplies`), whose `busy(key)` answers "generating".
- `mm-store` opens the database, runs its migrations (`migrate`), backs it up before one (`backup`) and checks an
  upgrade on a copy (`upgrade_check`, see [Schema migrations](migrations.md)), and holds `Database`, the one way to a
  connection: `Database::read`, and `Database::write` for one write block, BEGIN IMMEDIATE, committed as its work
  returns. A use case holds no SQL: it asks a port, and the store implements it, each context's SQL in a module of its
  name. The database is
  encrypted ([At rest](security.md#at-rest)): `DbKey` holds
  the key, which the server keeps in the login Keychain or reads from `MAILMIND_DB_KEY`
  (`mm-server/src/database_version.rs`), and a connection is keyed before anything reads it.
  `places` keeps the places the page's URLs name (`/p/<id>`), so that no URL holds anything of a person's
  ([At rest](security.md#at-rest)): `Places::keep` takes a batch the page sent, refusing it whole for an id the page couldn't
  have made, a route that isn't an object or runs past `MOST_BYTES` (4 KB), or more than `MOST_AT_ONCE` (64), and
  prunes to the `KEPT` (10,000) used last;
  `Places::opened` gives the route back for the page served at the place, and marks it used. Two tables hold what a
  context keeps whole or leaves behind:
  - `documents` keeps a document a context holds whole, as one row named for it (`rules`, `views`, `snippets`, `mcp_consumers`): its
    JSON, and a version that goes up with each write, so a reader that keeps one in memory asks only
    that (`mm-store/src/rule_book.rs`). `mm_store::blocks::document` gives the parsed value and `document_text` the
    text. A context's adapter names its own row, and reads,
    changes and writes it in one write block (`write_document`).
  - `audit_events` holds the audit trails: the `sweep` trail, what a sweep, expiry or a sender's cleanup
    trashed (`mm-store/src/curation_cleanup.rs`), and the `reconcile` trail, what a reconcile pruned
    (`mm-store/src/mailbox_commands.rs`), each record's JSON with its `ts` beside it. Curation's `AuditTrail` reads
    both, newest first, those of one moment in the order written. The `mcp` trail is there too, each call another
    program made ([MCP](mcp.md)), kept 30 days and left out of what `AuditTrail` reads.
- `mm_kernel::seams::Keychain` is the port to the login Keychain (`find`, `put`, `delete`), and
  `mm_server::login_keychain::LoginKeychain` the one reader and writer of it: generic passwords under the service
  `mailmind`, through `/usr/bin/security`. A secret goes to it on standard input (`security -i`, the secret in hex), never
  on a command line, and no message or log line holds one. `put` replaces what an item held (an account's password,
  an AI provider's API key) and reads back what it kept. A secret is printable ASCII (`keepable_secret`), as
  `security` prints any other in hex. A test's Keychain comes in through `Seams`, as `mm-served`'s file-backed one
  does.
- `mm_store::export` writes the file an export downloads, in a folder made for it, its owner's alone.
- `mm-content` is the library every context reads mail through, and it knows nothing of
  mailboxes or accounts: `mime` (a raw message as parts and header values, on mail-parser, and what a list shows and
  search indexes of it), `sanitize` (the HTML sanitizer, on html5ever's tokenizer, and the CSS one under it) and
  `frame` (a body as the document its frame loads). It depends on no other crate of the workspace.
- `mm-kernel` depends on no other crate of the workspace, and nothing in it reads the disk, the network or the clock. So
  far it holds `seams` (`Clock`, `Outside`, `Keychain` and `Secret`: how a program meets the world), `log`, `events`,
  `errors` (below), `identity` (what makes two rows copies of one message), `proposed` (what someone proposes for a
  calendar or a to-do list, read with care), `when`, `relative` (`rel_time`, `since`, `ago` and `rel_time_future`, each
  told the time now, and the person's zone where the day matters), `isoformat` and `zone` (a time as text, and the person's own zone), `addresses` (a typed recipient, split, validated
  and IDNA-normalized), `addressees` (whom a message went to, read back from its To and Cc as stored: a row of a
  person's own mail names the first two and counts the rest, held to the cases in `tests/fixtures/addressees.json`),
  `ai_provider` (the closed set of providers) and `verdict`, what the AI's verdict on a message asks of you: `needs_you`,
  `reply_worthy`, `commitment_worthy` and `safe_to_file`. Queries ask it, list rows in the API carry
  each answer, and the page reads those and never works them out. `parsed` reads a number off a file or a request:
  `as_int` gives None for what won't read, or for one past 2^53. `errors` holds what a use case answers when it can't
  do what was asked
  (see [Routing](routing.md)). `MessageKey` is a message's durable name, a type of its own; a pk stays an `i64`
  inside the core, and the API names none.
- The crate graph holds the shape, and cargo refuses a build that breaks it (`core/crates/*/Cargo.toml`). `mm-kernel`,
  `mm-content` and `mm-net` depend on no crate of the workspace. A context crate depends on `mm-kernel`, four of them
  (`mm-mailbox`, `mm-curation`, `mm-compose`, `mm-calendar`) on `mm-content` too, and never on another context. A
  protocol crate depends on `mm-net`, `mm-kernel` and at most the one context whose port it implements: `mm-imap` on
  `mm-mailbox`, `mm-claude` and `mm-openai` on `mm-assistant`, `mm-smtp`, `mm-oneclick` and `mm-stalwart` on none. `mm-mcp` depends
  on `mm-kernel` alone. `mm-store` depends on the contexts, on `mm-mcp` and on no protocol crate, so nothing in it can reach a server; `mm-server` depends on them all,
  and only it and `mm-host` on axum. A context crate has no SQLite to call: `rusqlite` is `mm-store`'s alone (a GentleMail
  account's ids too, in `mm_store::gentlemail`). `imap-proto` is reached only in `mm-imap`,
  `html5ever` only in `mm-content`. What the graph can't say is convention, with no check behind it: which
  module of `mm-store` writes a table, and that other contexts reach the Mailbox's stored mail only through the
  ports `mm-server` binds.
