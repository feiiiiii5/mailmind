# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

A `justfile` wraps everything below — `just` alone lists the recipes. The app is the Rust server
(`core/crates/mm-server`, the binary `mailmind-server`) and the page it serves (`web/`); it needs [Rust](https://rustup.rs)
and Node. The tests are pytest's, which drives the server as a program, so they need [uv](https://docs.astral.sh/uv/)
(`brew install uv`) too; `uv run` installs the test tools on first use.

```bash
just verify                       # lint + all tests + frontend check + audit — run before committing
just test                         # every test but the browser's; `just test -k hardening` picks by file or test name
just test-full                    # every test, plus the browser tests in Chromium (Playwright)
just e2e [-m feature]             # the end-to-end scenarios: the page on the server, on fictional mail
just mm up page                   # drive that page by hand, a verb at a time (`just mm shown`, `just mm down`)
just core-verify                  # the Rust crates: format, clippy with warnings as errors, their tests
just test-dovecot                 # mm-imap's session contract against Dovecot in Docker, then against the fake IMAP server
just test-stalwart                # Stalwart in Docker, provisioned as an install is, then the tests marked stalwart against it
just demo [port]                  # the whole app on fictional mail and fake servers: nothing of yours is read or changed
just dev [port]                   # read-only: writes nothing to a mail server, no background sync
just run [port]                   # build the page and the server, then the real thing (default http://127.0.0.1:8721)
just setup                        # install the test tools, node_modules and Chromium
```

```bash
core/target/release/mailmind-server [port]                 # the server as last built (`just run` builds it)
core/target/release/mailmind-server db check-upgrade       # try the next start's migrations on a copy; counts and checks
core/target/release/mailmind-server db compact             # give back the room deleted mail left in the database file
core/target/release/mailmind-server db rethread            # regroup every stored copy into conversations
core/target/release/mailmind-server db snapshot --to DIR    # a checked copy of the database, taken while the server runs
core/target/release/mailmind-server db … --all-people       # any db command, on every webmail person's database in turn
core/target/release/mailmind-server page-limits            # the limits the page holds a person to, as `just gen-api` writes them
core/target/release/mailmind-server seal ITEM              # seal one of an install's secrets from standard input (install.sh runs it)
core/target/release/mailmind-server mcp add|list|revoke    # which programs may read mail over MCP (docs/mcp.md)
core/target/release/mailmind-server mcp serve [port]       # the server for those programs alone: no page, changes nothing
```

There is no other command line: accounts and their passwords, an AI provider's key, AI mode, rules, sweeps and an export
are the page's and the Mac app's to ask, through the routes. `just test` (`uv run pytest -n auto`) runs a process for each
core; `just test -n0` runs them in one. [docs/testing.md](docs/testing.md) lists what to run first for a change.

## Constraints

- **Dependencies are declared and locked.** The server's are Rust crates, declared in `core/Cargo.toml` and locked in
  `core/Cargo.lock`; the page's are in `web/package.json` and its lock; the tests' Python packages (pytest, Playwright,
  sqlcipher3 to read a test's database and the like) are `pyproject.toml`'s dev group, locked with hashes in `uv.lock`.
  Each dependency change is its own commit, and the lock's change goes in the next.
- **The app exists only as built.** `web/index.html` and `web/src/main.tsx` are the React app, and `just build-web` writes it to
  `web/dist` (gitignored). `just run` builds it first, and an edit reaches the app only through a build. See
  [docs/frontend.md](docs/frontend.md).
- **Nothing personal is committed.** `mailmind.db` and its `backups/`, `mailmind.config.json` and `mailmind.log*` are gitignored.
  They live in the data directory: the repo root, unless `MAILMIND_HOME` names another.
  The repo is public — treat any real address, employer or message count as a leak.


## The shape of the code

`core/crates/` is the app, in Rust ([core/CLAUDE.md](core/CLAUDE.md) lists every crate). Each context is a crate holding its
model and its use cases, and says what it needs of the world as traits in its `ports`; none reads the disk, the network or
the clock, and none depends on another. `mm-kernel` is what they share (names, refusals, a message's identity, the seams
`Clock`, `Outside` and `Keychain`, the log), `mm-content` reads what a message holds, `mm-store` is the encrypted database
and implements the contexts' ports, and the protocols are crates of their own on `mm-net` (`mm-imap`, `mm-smtp`,
`mm-claude`, `mm-openai`). `mm-mcp` is the tools other programs read the mail by, the same in every client ([docs/mcp.md](docs/mcp.md)).
`mm-server` binds them (`app.rs` and the `*_wiring.rs` modules) and is the HTTP adapter, on axum;
`mm-host` runs the same app inside the Mac app's process.

| Context | What it is |
| --- | --- |
| `mm-accounts` | The mail accounts and how MailMind reaches each |
| `mm-mailbox` | The mail on each server and its folders: sync, filing, undo's reversals |
| `mm-discovery` | Finding mail by what a person types |
| `mm-curation` | What stays in your inbox: the classifier, rules, the Screener, sweeps, expiry, unsubscribe |
| `mm-attention` | What asks for you later: snooze, mute, reply later, follow-ups |
| `mm-calendar` | Invites, recurring series, Today & next, RSVP |
| `mm-compose` | Drafts, building a message, the outbox and delivery |
| `mm-assistant` | Everything asked of the AI: Claude, or the provider a person chose |

The page is `web/src`: `app/` composes the features, `features/<x>/` each hold one area and offer what others use through an `index.ts`,
and `lib/` is what they share. The features stand in one order (`ORDER` in `web/lint/slices.js`) and a feature imports only those before it.

`tests/` is the harness, in Python: `tests/api` asks the server's routes and `tests/e2e/browser` drives the page in Chromium,
each against the server as a program (`core/crates/mm-served`, through `tests/support/served.py`), and `tests/scenarios` are
the end-to-end scenarios. No test imports the app: one reads or seeds its database through `tests/support/stored.py`.

## Rules that hold everywhere

The docs below say why. These are the ones a change can break without noticing:

- **The environment and paths.** Only `mm_server::environment` reads the environment; a new variable joins `VARIABLES` there and
  the README's table. (`mm-daemon` and `mm-fixtures` read `MAILMIND_DB_KEY` for themselves.)
- **Logging.** `mm_kernel::log` (`info`, `warning` and the rest). A message is a literal, and a new field joins `Field` only if its
  value can never be a person's.
- **The database.** A use case holds no SQL: its SQL is in `mm-store`, in a module named for its context, and it gets one
  block, `Database::read` or `Database::write`. No block stays open across a network call: commit first.
- **The database is encrypted.** Open a database file only through `mm_store::Store`, which keys it before anything reads
  it. A person's data goes in the database (a table, or a `documents` row), never in a new file beside it.
- **Secrets.** Only `mm-server/src/login_keychain.rs` touches the login Keychain, through `/usr/bin/security` with the secret on
  standard input, behind `mm_kernel::seams::Keychain`. On a server with no Keychain, `sealed_keychain.rs` stands behind the
  same seam, sealing each secret with the install's key (`MAILMIND_INSTALL_KEY_FILE`). A secret never goes on a command line, into a log line or into an
  error message. `mailmind.config.json` never holds one: a credential names a Keychain item, an op reference, a variable
  or the Bridge password. Tests use the `fake_keychain` stand-in, never the real Keychain.
- **Migrations are append-only.** A schema change is a new `Migration` at the end of `mm_store::migrate::MIGRATIONS`. Never edit
  `schema_v51.sql` or a migration that shipped, never renumber or delete one. Rename `tests/golden/schema_v<N>.sql` in the
  commit that adds migration N.
- **Identity.** `pk` is not stable. Durable state keys on the message key, and the API names no pk: a copy is key, folder and uid.
- **Changing mail on a server.** Every change a person asks for goes through `mm_mailbox::commands` (`MailCommands`), and every job
  that talks IMAP runs on its account's gate (`mm_mailbox::gates`). A new list query leaves out `pending_removal` rows. A new
  write path refuses a read-only process first (`READ_ONLY`). Never send a bare `EXPUNGE`.
- **What reaches IMAP.** Folder names go only through `mm_imap::list::mailbox_arg` and other quoted values through
  `mm_imap::names::imap_quote`. Never build `format!("\"{folder}\"")`.
- **Routes.** A handler is a plain `async fn` on a literal path in `mm-server/src/routes/`, so grep the literal path to find one. A
  use case that can't do what was asked returns one of `mm_kernel::errors`: no refusal answers a 200. A route, a field or a
  closed set that changes is changed in `api/openapi.json` too.
- **AI calls.** Everything goes through `mm_assistant`'s `Gateway`, naming a `feature`. A caller tells `NotSent` apart from a
  call that failed. AI actions never fire on their own, and a new AI route spends on a POST.
- **Mail bodies.** They render in a sandboxed iframe with a deny-all policy. The sandbox is the boundary and the sanitizer
  (`mm_content::sanitize`) is defence in depth: preserve that order.
- **The page.** It never keeps its own copy of a closed set or a limit the server owns; run `just gen-api` when the schema
  document or a limit changes, and commit the diff on its own. Never disable `react-hooks/exhaustive-deps` or
  `rules-of-hooks`. Only `features/mailbox/MailFrame.tsx` writes HTML into the DOM.
- **Tests.** Every test sees only fictional data (`example.test`) in a temp directory, and a tripwire fails any that reaches real data, a
  non-loopback host or the `claude`, `op` and `security` programs: `tests/support/guard.py` in pytest's process (which also
  refuses a loopback port a real model server listens on, Ollama's 11434 and the like), and `mm-served`'s `Tripwire` in
  the server's, which is told no port. A test that chooses a model on this Mac gives it a fake's URL first. A known bug
  is an `xfail(strict=True)` test stating the right behaviour.

## Read before you change

| You're touching | Read |
| --- | --- |
| Tests, fixtures, goldens, what `just verify` runs | [docs/testing.md](docs/testing.md) |
| What to test, at which ring, on which machine: features, performance, security, CI's tiers | [docs/test-strategy.md](docs/test-strategy.md) |
| The end-to-end framework: the world, the Mac driver, the page client, the oracle | [docs/test-architecture.md](docs/test-architecture.md) |
| The page, its generated types, ESLint rules | [docs/frontend.md](docs/frontend.md) |
| The crates and how they layer, the seams, what `mm-server` binds | [docs/architecture.md](docs/architecture.md), [core/CLAUDE.md](core/CLAUDE.md) |
| One context's model and adapters | [docs/contexts.md](docs/contexts.md) |
| The mail other programs read: the MCP tools, their tokens, `/mcp` | [docs/mcp.md](docs/mcp.md) |
| Routes, schemas, problem documents | [docs/routing.md](docs/routing.md) |
| The database, migrations, upgrades | [docs/migrations.md](docs/migrations.md) |
| IMAP gates, workers, IDLE, the pool | [docs/concurrency.md](docs/concurrency.md) |
| Moves, flags, Undo, the outbox, drafts, offline | [docs/writes-and-undo.md](docs/writes-and-undo.md) |
| The perimeter, TLS, the mail frame | [docs/security.md](docs/security.md) |
| AI calls and providers, the cost governor, batches | [docs/ai.md](docs/ai.md) |
| The classifier, rules, unsubscribe | [docs/classification.md](docs/classification.md) |
| The shells, the contract they share, budgets.toml | [docs/clients.md](docs/clients.md) |
| The Mac app's packaging, its updates, a release | [docs/releasing.md](docs/releasing.md) |
| The webmail's image, a customer's install beside Stalwart (`deploy/`) | [docs/installing.md](docs/installing.md) |

## Conventions

- **Don't create `*.bak-*` snapshot files.** The repo used to carry 38 of them; they are
  now gitignored. Use a git branch.
- **No inline scripts or event handlers in the page.** Its content security policy lets script files from this
  server run and nothing else, so an `onclick=` or a `<script>` block in `web/index.html` is a violation.
- **Keep the page's files free of raw control bytes.** A single literal NUL byte once
  made `grep` and `ripgrep` treat the file as binary and silently return nothing past it,
  hiding half the frontend from every search tool. Use escape sequences in string
  literals.
- **`ROADMAP.md` lists only work that is still open.** When something ships, summarize it
  into the README's Features section, delete it from the roadmap and close its GitHub issue,
  with no "✅ DONE" entries. A new item gets an issue, linked from its line. Verify status
  against the code, not the doc, and cite functions and symbols rather than line numbers
  (they drift).
