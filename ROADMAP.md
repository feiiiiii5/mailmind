# MailMind — Roadmap

Only outstanding work is listed, re-verified against the tree on 2026-11-14: shipped behaviour is
described in the README and in the code itself, not here. The app is the React one in `web/src`, at `/`,
served by `mailmind-server` (`just run`), and the Mac app over the same core. Each item says what is still missing
there or on the server. The Rust core's items and the clients' were added on 2026-11-13, from the tree; those the
Python app's removal left were added on 2026-12-04.

Each item links its GitHub issue, which closes when the item leaves this list, and says which items it waits on; the
issues carry the same links. Items cite functions and symbols rather
than line numbers, which drift. Value and effort are relative to this codebase — S = an afternoon, M = a few days,
L = a week-plus.

## The Rust core

The server is `core/crates/mm-server` ([docs/clients.md](docs/clients.md)); the Python app it replaced was removed on
2026-12-04, with its command line and the test suites that had it as their subject. What that left undone is here.

- **Mail for other programs, in every client** · high value · effort L · [#119](https://github.com/lanterno/mailmind/issues/119) — The
  core answers MCP's reading tools (`mm-mcp`, [docs/mcp.md](docs/mcp.md)), and only `mailmind-server` offers them yet. The
  apps are how a person gets them; the web page never is, since it is the webmail's, for a browser. Still missing, in
  this order:
  - **A background mode** (effort S): the engine with no page and no routes of the page's, syncing mail and answering `/mcp` on
    this machine alone, for a program that reads mail while no app is open. A mail watcher that runs every half hour is
    the first. `mailmind-server` always serves the page and its routes beside `/mcp` today.
  - **The Mac app**: it opens no port, so it needs one or a socket of its own, with who may read kept in its Settings.
  - **The desktop app on Linux and Windows**, once it reads real mail: it opens only the demo mailbox today
    (`shells/desktop`). Whether it then shares the background mode's engine, rather than keep a second copy of the mail,
    is to be decided.
  - **Tools that file or draft**, each asked for apart when a token is made.
  - **Android**, if a foreground service proves able to hold it.
- **Maintenance the command line did** · low value · effort S · [#87](https://github.com/lanterno/mailmind/issues/87) — Nothing moves every account's
  password into the Keychain at once, says whether each credential resolves without a sync, or shows AI spending by
  day as a table. Decide which are wanted, as subcommands of `mailmind-server` (as `db compact` and `db rethread`
  are) or in Settings.
- **What nothing holds the schema document to** · low value · effort S · [#88](https://github.com/lanterno/mailmind/issues/88) — `api/openapi.json` is kept by
  hand, and held to the router's paths, to each name a route reads and each kind it reads it as, the front's own
  routes (`x-front`) among them, and to each JSON answer the served suites get; a credential's `style`, a closed set
  the document names, is read as no credential at all where it is any other value, of any kind, as an edit that keeps
  the saved one. Two values are still handed on whole,
  so a name their use case reads that the document doesn't declare would go unseen. `/api/preferences/import`'s
  `held`, which the document declares as any object, while `preferences::importable` keeps each of its names that is a
  preference (`DEFAULTS`): pick those in the route (`Fields::picked`, as a composer's `attachments` and `resume` are)
  and declare them in `HeldPreferences`, each of any kind, since a value no preference can be is left out, not
  refused. And an account's `credential` (`credential::credential_from`, the test's `READ_BY_A_USE_CASE`), whose
  declared names are held only by their kinds: picking them would let a webmail person's edit through with one that
  names only what no style reads (`{"env": …}`), which `Directory::update_account` refuses as a credential that says
  anything at all, so that refusal would first have to say which names count.
- **Confine the child that draws a PDF** · medium value · effort M · (issue to open) — A PDF's preview is drawn by
  `mailmind-server pdf-pages` (`mm_server::pdf_pages`), held only to its memory (`Capped`), its time (`TIME`), an empty
  environment and `/` as its folder. It runs as the server's user and could still read the data folder and
  `MAILMIND_INSTALL_KEY_FILE`'s file, and hayro's libraries decode a stranger's bytes with unsafe code (zune-jpeg's SIMD,
  zlib-rs, hayro-syntax). Once it has read its PDF, deny it the filesystem and the network: Landlock and seccomp with
  `setrlimit` on Linux, a deny-all sandbox profile on macOS.
- **Step 5: the page on the core's views** · high value · effort L · [#90](https://github.com/lanterno/mailmind/issues/90) — Every
  list the page shows is the core's view now: a real folder and All inboxes, the views that aren't folders, a search
  and the brief's lists (`mm_server::views::Of`; `mm_app::ListView` over a `RowSource`, held by the server's
  `views` behind `/api/view/open`, `visible`, `changed` and `close`, read by the page's `features/mailbox/listView.ts`;
  [docs/clients.md](docs/clients.md#step-5-the-page-on-the-cores-views)). The windowing and the hearing of a change
  are the contract's (`ListView::changed` sends only what moved, `ViewBatch::moved`), and so are the rows: `mm_app`'s
  `MessageRow` (`ListView<MessageRow>`, made by `MessageRow::listed` from `Lists::held_rows`, `Lists::marked` and
  `Digest::list`, and by `MessageRow::found` from `Search::placed`, as a session's own lists make theirs), typed in the
  page by the contract's own TypeScript (`web/src/lib/core.ts`), so a field added to it
  reaches the page and the shells alike. They still reach the page over HTTP (`/api/view/*`), not through one of the
  contract's carriers (`mm_app::wire`). The page holds only the rows near the screen and says what shows as it scrolls (`useHeldScroll`,
  for `MessageList` and the lanes alike), each Inbox tab is a view of its own (`HeldList.only`, keeping the copy open in the reader, with every
  tab's count), and a list on screen hears a change from its view (`data.ts`'s `listsChanged`) rather than opening
  again, but for a draft saved, a message sent and the Outbox's retry or discard (`compose.ts`'s `draftsChanged` and
  `sent`, `Outbox.tsx`), which still open it again, as the open's catch-up sync brings in the new copy. The page files,
  moves, marks and snoozes mail through the contract's commands (`mm_app::Command`, which the server runs at
  `/api/command/*` through the Mailbox's filing and Attention's snoozing), over HTTP too: neither `mm_app::wire` nor
  `mm-ffi` carries a command, since a `Session` over a store alone reaches no mail server. Left, in order: have the
  server read again the folder a draft, a sent message or a move put back lands in, so those too are heard; carry the
  views to the page through `wire`'s requests (opening a held list with its tab and kept copy, hearing a change) rather
  than `/api/view/*`; then a conversation in the reader (`ConversationView`'s `useThread`, still read whole through
  `/api/thread`: its rows would be `MessageRow`, which says nothing yet of whether a message was answered, nor which is
  the one a reply answers, `reply_key`), the other commands (mute and unmute, Reply Later, a follow-up dismissed and Undo,
  which `actions.ts` still sends to their routes, and the tray's Retry and Discard, which `features/compose/Outbox.tsx`
  does), carrying the commands through the contract's carriers too (a `wire` request taking a `Command`, and
  `Command` with its parts through `mm-ffi`, once a session there reaches a mail server, so the Mac and Android apps
  send the contract's own type), and the other screens. The Mac app's window holds its lists as the core's views too
  (`MailListModel` over a `ListViewLink`, made by `Lists.held` and `Lists.view`: a folder, All inboxes with each tab a
  view of its own and the copy open kept, the views that aren't folders and a search), hearing a change rather than
  reading again, but for a draft saved or a message sent, which open it again as the page's do (`Mailbox.mailWritten`);
  left there: a search's view keeping the copy open in the reader (the server honours `keep` only for an Inbox tab's
  view, `OpenViewBody.only`, so a message read from an `is:unread` search leaves the results while the reader shows it,
  on the Mac as on the page), the lanes and the brief's lists (`LaneModel`, still read whole through
  `Lists.hits`), and its filing, flags and snoozes (`Mailbox`'s `Verbs`, `Attention`), which still ask the routes
  (`/api/archive`, `/api/bulk/*`, `/api/flag` and the rest) rather than `/api/command/*`. The iPhone and iPad app's
  lists (`Sources/Mobile/MobileMail.swift`: `/api/messages`, `/api/inboxes` and `/api/search` by offset and limit) and
  the Android app's lists and filing (`MailClient.kt`) still ask the routes too, which stay until nothing does.

## The clients

- **Why the iPhone smoke check once ended before its first rows** · medium value · effort S ·
  [#14](https://github.com/lanterno/mailmind/issues/14) — `just apple smoke` passes on CI's iPhone simulator, but in one
  of the nine runs that reached it since 2026-11-29 (47452095120) the app ended on its own, well inside the five
  minutes, with no word on standard output or error: no `first_rows_ms`, no `stuck:` line, no Swift or Rust panic
  message. The 72 seconds the log seemed to show were the simulator shutting down: simctl prints the app's pid only as
  it exits. That run kept nothing else, so its cause is unknown. The check now keeps the simulator's log of the app and
  any crash report (`shells/apple/Measure/smoke.sh`), and the app says each stage of its mailbox's opening and why it
  quits (`OpeningWatch`): find the cause from those the next time it fails.
- **Real app identifiers** · medium value · effort S · [#15](https://github.com/lanterno/mailmind/issues/15) — `app.mailmind` is a placeholder on Android
  (`shells/android/app/build.gradle.kts`, the Kotlin package in `core/crates/mm-ffi/uniffi.toml`); the Apple app is
  `io.github.lanterno.mailmind`. Android's needs the domain and the entity the store listings will name (#27).
- **Sign in with Google and Microsoft** · high value · effort L · [#47](https://github.com/lanterno/mailmind/issues/47) — Sign in in the browser, as Spark
  does, in place of an App Password: OAuth for an installed app and the token in the Keychain. `mm-imap` and `mm-smtp`
  already log in with a token, by OAUTHBEARER or XOAUTH2, as the webmail does. Microsoft can come first; Google waits
  on the owner: a Cloud project, restricted-scope verification for `https://mail.google.com/` (and perhaps the Gmail API
  in place of IMAP), and possibly a yearly security assessment.
- **Tauri's accepted advisories** · medium value · effort S · [#16](https://github.com/lanterno/mailmind/issues/16) — `shells/desktop/src-tauri/osv-scanner.toml` ignores one,
  chrono's unmaintained advisory (RUSTSEC-2026-0543), until 2027-02-24. Tauri 2.13 took the other seven out of the
  lockfile. chrono is locked but never built: serde_with, under tauri-utils, names it in a weak feature of its `std`,
  and Cargo locks what a weak feature names. Look at it again before then; it goes once serde_with or tauri-utils stops
  naming chrono.

## The webmail

Decided on 2026-12-06: one MailMind program on each customer's own server, beside its Stalwart mail server, serving
all of that customer's people, each with their own encrypted database. It is sold as a service, and our team installs
it (docs/installing.md): on the customer's server for most, on one we run for a customer we host, never shared between
customers. People sign in through Stalwart, and the customer's admin adds and removes people in Stalwart's own admin
page, with no step by us. The first customer pilots it. The phases run in order, each with a gate it must pass.

- **Run on Linux** · high value · effort S · [#96](https://github.com/lanterno/mailmind/issues/96) — the install key
  sealing its secrets, the image (`deploy/Dockerfile`), the compose file with Stalwart and `deploy/install.sh` are done,
  and CI builds and runs the image. Left: the gate, one person's MailMind on a Linux server against a test Stalwart,
  reached over an SSH tunnel.
- **A week's pilot at the first customer** · high value · effort S ·
  [#100](https://github.com/lanterno/mailmind/issues/100) — two people use the webmail beside the Mac app for a week,
  the customer's admin adds the next person alone, and `deploy/measure.sh` records memory and threads on the
  customer's server, to set how many people one install holds. Its gate: a week of daily use with no lost or misfiled
  mail; then everyone at the first customer is invited. Waits on #96 and the customer's mail server.
- **The webmail's backups can be deleted from the install** · medium value · effort S ·
  [#102](https://github.com/lanterno/mailmind/issues/102) — the token on the server can delete every backup in the
  install's R2 bucket, as restic's prune needs, and so can whoever holds root there. An R2 retention lock with pruning
  that respects it, or a second copy our team holds, which the install's token can't reach.

## The desktop app

- **Proton Mail is the Mac app's, through Bridge** — decided on 2026-11-08. Proton offers IMAP only through its Bridge,
  which has to run on the same computer as the app, so only a desktop app can count on it: the Mac app reaches Proton
  through Bridge, with the `proton` account type, the `proton_bridge` credential and the loopback handling.
- **A native Mac app now; the web shell on Windows and Linux** — decided on 2026-11-14 ([#26](https://github.com/lanterno/mailmind/issues/26)),
  and that day the owner chose to build the native Mac app now, in place of shipping the Tauri build first. On the Mac
  the native list opens in 218 ms and idles at 28 MB, against 724 ms and 83.9 MB for the same page in Tauri. It runs
  the core in its own process and reaches it through the routes the page calls, answered in-process, so every use case
  is the one the served suites hold; step 5's views and commands can replace them screen by screen later. Its
  identifier is `io.github.lanterno.mailmind`; it is signed ad hoc until there is a Developer ID (#42), and updates
  through Sparkle from the repo's GitHub Releases. Windows and Linux keep the web shell: CI's first
  measurements met the limits the owner set on 2026-12-10 (`budgets.toml`'s `[desktop]`, #12), so Linux's fallback, a
  GTK4 shell in Rust, is not needed while they hold.
- **Developer ID signing and notarization** · medium value · effort S · [#42](https://github.com/lanterno/mailmind/issues/42) — A developer
  with an Apple Developer account is on it. The `mac-release` environment and the update key's secret are set up;
  the Apple certificate, the notary key and the release workflow are left.

## Open decisions

These are carried forward from the original phase plan because they need a call, not an
implementation.

- **How aggressively to prefetch folders** · [#23](https://github.com/lanterno/mailmind/issues/23) — on-demand sync bounds disk and first-sync cost, but
  unified-inbox-across-accounts and global search both want broader coverage.
- **Where the data directory lives by default** · [#24](https://github.com/lanterno/mailmind/issues/24) — `MAILMIND_HOME` names one, and unset it is the repo
  folder, where it has always been. Left for later on 2026-11-03.
- **Default remote-image policy** · [#25](https://github.com/lanterno/mailmind/issues/25) — block-by-default with per-message "Load images" and a sender a person names
  kept for always (`POST /api/sender/images`; current, and the privacy-preserving choice) vs. allowing images unasked
  for known/personal senders.
- **Which secret scanner, in CI and before a commit** · [#71](https://github.com/lanterno/mailmind/issues/71) — gitleaks,
  trufflehog, or GitHub's own secret scanning and push protection (free for a public repository, nothing added to the
  repo); each needs the fakes' made-up keys allowed first.
- **The client's licence, a legal entity, and who runs the push relay** · [#27](https://github.com/lanterno/mailmind/issues/27) — the architecture document's risks section
  recommends an answer for each. The push relay waits on the iPhone app; the other two on the first store listing.

## Next up

1. **The webmail, phase 1** (high) — keys and secrets without a Keychain, and a container image
   ([#96](https://github.com/lanterno/mailmind/issues/96)); then the phases after it in order.
2. **Developer ID signing** (medium) — the Mac app signed and notarized
   ([#42](https://github.com/lanterno/mailmind/issues/42)), which a developer with an Apple account is doing.
