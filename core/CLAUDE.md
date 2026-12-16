# core/: the Rust library every MailMind client runs

The design is the "MailMind client architecture" document. In short: everything two platforms would have to agree
on lives here, and each shell (Apple, Android, web) only shows it: the contexts and the store, the server the page
runs on (`mm-server`), the same app in the Mac app's own process (`mm-host`), and the first contract, one message
list served to every shell (`mm-app`), with the budgets measured.

## Commands

```bash
just core-verify        # format check, clippy with warnings as errors, every test
just budgets            # measure the core against ../budgets.toml (release build, 100,000 fictional messages)
just fixtures PATH [N]  # a fictional mailbox at PATH
just core-serve [N]     # the core over standard input and output, as JSON lines, on a fictional mailbox
just gen-bindings       # Swift and Kotlin bindings, into shells/apple/Generated and shells/android
```

## The crates

| Crate | What it is |
| --- | --- |
| `mm-kernel` | Names, refusals, problems and a message's identity, and the seams a program meets the world through (`Clock`, `Outside`, `Keychain`, the log). Nothing in it reads the disk, the network or the clock; nor do the context crates (`mm-accounts`, `mm-mailbox`, `mm-discovery`, `mm-curation`, `mm-compose`, `mm-assistant`) or `mm-content`. |
| `mm-store` | The encrypted database, and the only place the app opens a file: the database, `mailmind.config.json` and the page's build, each through `Outside`. It makes the database and upgrades it (`migrate`: the schema at 51, which the Python app left, then the migrations from 52, each after a `backup`), and tries an upgrade on a copy (`upgrade_check`). It implements the context crates' ports, with each context's SQL in a module of its name. |
| `mm-accounts` | The mail accounts and how MailMind reaches each: the config's entries, where a secret is, a loopback server's pinned certificate. |
| `mm-mailbox` | The mail on each server: how its copies thread into conversations, which folder plays which part, the folder rail, and what is stored counted: each inbox by bucket, a Gmail account's labels, each account's syncs. |
| `mm-net` | What every mail protocol shares: the TCP connection with its time limits, TLS on it (a certificate verified on the roots the system trusts off this machine, and pinned on it), the stream, and a domain's MX records asked of a nameserver (`dns`); and one HTTP exchange with an AI provider's API (`http`). |
| `mm-imap` | An account's IMAP server, as the Mailbox's `MailSession`, on `mm-net`. |
| `mm-smtp` | An account's SMTP server, as the outbox delivers through it, on `mm-net`: the certificate handed back for the caller's pin check before the login. |
| `mm-claude` | The Claude API, as the Assistant's language model, on `mm-net`: the Messages endpoint, its Message Batches, and the models a key may ask. |
| `mm-openai` | Every other AI provider (#49), as the Assistant's language model, on `mm-net`: OpenAI's Chat Completions for OpenAI, Gemini, a model on this Mac and any compatible service, a reasoning model's leading thinking dropped, and the models one lists. A key goes in the clear only to this machine. |
| `mm-stalwart` | The webmail's sign-in through Stalwart, the mail server an install runs beside it, on `mm-net` (`oidc`): discovery fetched on the back channel (`MAILMIND_SIGN_IN_VIA`) and its issuer checked against the one configured, the browser's endpoints left on the issuer's public name and the token endpoint, userinfo and the JWKS moved onto the back channel; the code's exchange with PKCE (S256) and a refresh, `client_secret_post`; userinfo saying whether a person is still there; ID tokens taken as ES256 only, from a key the JWKS names. |
| `mm-server` | The server: an HTTP adapter on axum that decodes a request, calls a context's use case and encodes the answer, behind the perimeter (`perimeter`). `environment` is the only module that reads the environment; `app` binds the contexts. The binary is `mailmind-server`, which makes or upgrades the database as it starts; `mailmind-server db check-upgrade` tries the upgrade on a copy first, `db compact` and `db rethread` are the database's upkeep, `db snapshot` a checked copy taken while the server runs (and `--all-people` any of them on every webmail person's database), `mailmind-server page-limits` prints the limits the page holds a person to, and `mailmind-server mcp` says which programs may read mail over MCP. With its default `pdf` feature (mm-host leaves it out), a PDF's preview is drawn by the server started again as `mailmind-server pdf-pages`, a child held to its memory and time (`pdf_pages`). |
| `mm-host` | The app in a shell's own process (the Mac app's): it opens a data folder, assembles `mm-server`'s `App` and starts its background work, answers a route through the same perimeter as the served app with no port open (a request may carry a person's leave to go over the day's AI limit, `request_over_limit`, and no other header of the shell's), hands the event stream to a subscriber, drops each account's kept IMAP connection on a wake (`woke`), and on `close` waits for the work requests set going, then logs those connections out. A home with a keychain stand-in (a demo's, a test's) gets the file-backed keychain and an outside that reaches only loopback, and asks no nameserver (`NoLookups`) and finds no model server on this Mac (`NoLocalServers`). Such a home whose variables also say `MAILMIND_TEST_CLOCK=paused` runs in `mm-testworld`'s test world (`Home::test_clock`, `Host::test_world`); a home with no stand-in is never asked. |
| `mm-served` | The server as the tests start it (`tests/support/served.py`'s line protocol): `mm-testworld`'s frozen clock and paused jobs, the tripwire `guard.py` is but for the model servers' ports (`Outside` is told no port), `fake_keychain`'s file, and the stand-in model servers `MAILMIND_TEST_LOCAL_AI` names in place of the ones on this Mac, through the server's seams. With `MAILMIND_TEST_LIVE` it is `just demo`'s server: the system's clock and the background work started, behind the same tripwire. Never shipped. |
| `mm-testworld` | A test world's time and jobs, shared by `mm-served` and `mm-host`: the test clock (`TestClock`, set and advanced), one pass of a paused job (`work`, as the served suites' `work` line names it), and `Controls`, which kicks and pumps jobs, settles, reads the events' high-water id and answers the `clock`, `work`, `settle` and `events` lines. An app run this way starts no workers. It is in `mm-host` only with its `test-world` feature (`mm-ffi`'s, which `just apple xcframework` turns on for MailMind Dev and the tests); the release leaves it out. |
| `mm-discovery` | Finding mail by what a person types: the search grammar, the Document Hub, what is said of a sender. |
| `mm-compose` | Drafts, building a message, the outbox and delivery: a message built, a send queued and delivered, a draft saved locally first and reopened from its own bytes, the outbox tray and the snippets. |
| `mm-assistant` | Everything asked of the AI, Claude or the provider a person chose (#49): the gateway and the cost governor every call goes through, the AI in force or why it is off, one price table across the providers, how AI stands with no call made, the models a provider offers, and the model servers running on this Mac (`local_servers`). |
| `mm-curation` | What stays in the inbox: the classifier, the rule sets it reads, and a sweep's plan from the stored inbox. |
| `mm-content` | What a message holds: its MIME parts (on mail-parser), its HTML made safe to show (html5ever's tokenizer), and the document its frame loads; and, under its `pdf` feature, which only `mm-server` turns on, a PDF's first pages drawn for its preview (on hayro). |
| `mm-mcp` | The tools other programs read the mail by, over MCP ([docs/mcp.md](../docs/mcp.md)): the five tools, the cursor `new_mail` goes by, who may call them (a token's digest, its accounts) and the protocol, a request's body in and an answer's out. No HTTP and no SQL: `mm-store` and `mm-server` answer its ports, and `mm-server` serves it at `/mcp` where `MAILMIND_MCP` is on, or alone with no page (`mailmind-server mcp serve`, `Mode::Programs`). |
| `mm-app` | The contract: `Session`, `ListView`, `ViewObserver`, and `RowSource`, where a view's rows come from: the store, or a program's own (`ListView::serving`, as `mm-server`'s `views` holds the page's lists), which a view is told has changed with `ListView::changed`, sending only what moved; `MessageRow`, the row every shell's list shows, the page's held lists' too, made from the columns the Mailbox reads of a copy (`MessageRow::listed`); and `Command`, what a shell asks to change of mail (filing rows, moving them, a mark, a snooze), which the program that reaches the mail runs (`mm-server`'s `/api/command/*`). `mm_app::wire` is the same contract as JSON lines, its views only. |
| `mm-ffi` | The contract for Swift and Kotlin, through UniFFI, and `mm-host` for Swift as `CoreHost` (the `host` feature, on by default; Android's build and its Kotlin bindings leave it out). The only crate that knows UniFFI exists. |
| `mm-fixtures` | The fictional mailbox the tests, the budgets and the shells' demo modes use. |
| `mm-daemon` | The core as a program: JSON lines over standard input and output, or a Unix socket. |
| `mm-budgets` | Measures the core against `../budgets.toml` and fails when it is over. |

## Rules

- **A shell never sees a row number.** Rows carry the message key (`message_identity.key`); `pk` stays in the store.
- **Refusals are values,** and their words never hold a person's data. Never echo a request back in one.
- **The database.** Open it only through `mm_store::Store`, which keys it before anything reads it: a raw 32-byte
  key and SQLCipher 4's defaults, as the tests' own reader of a database opens one (`tests/support/stored.py`).
- **Migrations are append-only.** A schema change is a new `Migration` at the end of `mm_store::migrate::MIGRATIONS`,
  idempotent at its place in the history. Never
  edit `schema_v51.sql` or a migration that shipped, never renumber or remove one ([docs/migrations.md](../docs/migrations.md)).
- **Keys.** A key never prints (`DbKey`'s `Debug` says `DbKey(..)`) and never goes on a command line: programs read
  `MAILMIND_DB_KEY`. Key bytes that cross from a shell are wiped once the core holds them.
- **The contract changes in `mm-app` first,** then in every carrier in the same change: `mm-ffi`, and `wire` with
  its TypeScript types. Run `just gen-bindings` and commit the generated diff on its own.
- **Budgets.** `just budgets` passes before a commit. A limit changes only in a commit that says why.
- **Fixtures are fictional.** Every address is at example.test.
- **`unsafe` is denied.** A crate that needs it allows it on one item, with a `SAFETY:` comment.
- **Commits** follow the root rules: tests in their own commit after the code, and a dependency change in its own
  commit with `Cargo.lock` in the next.
