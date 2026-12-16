# Mail for other programs: MCP

Other programs read the mail MailMind reads through a [Model Context Protocol](https://modelcontextprotocol.io) server:
every account in it, whatever mail server each is on. It is part of the client, not of our mail server, so it can reach
all of them, and its tools are one crate, `mm-mcp`, so they are the same in every client that offers them. `mailmind-server`
does today; [#119](https://github.com/lanterno/mailmind/issues/119) lists the rest.

It only reads. No tool sends, files, marks or deletes anything, and reading a message doesn't mark it read.

## Connecting a program

1. Run the server in the background (`mailmind-server mcp serve`, [below](#in-the-background)), or run the one that
   serves the page with `MAILMIND_MCP=1`. Without it that one's path is one no route answers.
2. Give the program a token, for the accounts it may read:

   ```bash
   mailmind-server mcp add watcher --account me@example.test --trash --to ~/.config/watcher/mailmind.token
   mailmind-server mcp list             # each program, its accounts, and when it last asked
   mailmind-server mcp revoke watcher   # its token opens nothing from then on
   ```

   The token is written to a new file only you can read, and is shown nowhere else. `mcp` finds the database and its key
   as the server does (`MAILMIND_HOME`, the Keychain or `MAILMIND_DB_KEY`), and the running server needs no restart.
   `--trash` has MailMind sync the Trash of those accounts too (below).
3. Point the program at `http://127.0.0.1:8721/mcp` (Streamable HTTP) with the header `Authorization: Bearer <token>`.

### In the background

`mailmind-server mcp serve [PORT]` is MailMind with nobody at it: it keeps the mail synced, hears of new mail as it
arrives, and answers `/mcp` on this machine alone, on port 8721 unless another is named. There is no page, and no route
of the page's: only `/healthz` beside `/mcp`, for whatever watches that it is up. It runs until it is told to stop, and
it needs no `MAILMIND_MCP`.

It asks a mail server for no change, whatever `MAILMIND_PROFILE` says: it sends nothing, files nothing, marks nothing
read, and runs no expiry rule, filter or AI. So give it a data directory of its own (`MAILMIND_HOME`) where you also use
an app: over one they shared, new mail it stored first would never meet your filters.

With no page to add an account on, write each in that directory's `mailmind.config.json` by hand, with where its password
is: `{"op": "op://Vault/Item/Field"}` for 1Password, `{"env": "VAR_NAME"}`, or on a Mac `{"keychain": …}`. The README's
[Configuring accounts](../README.md#configuring-accounts) has examples. The database's key is the one the server always
uses: the Keychain's on a Mac, and elsewhere `MAILMIND_DB_KEY`.

```bash
mkdir -p ~/.local/share/mailmind-programs
export MAILMIND_HOME=~/.local/share/mailmind-programs
$EDITOR $MAILMIND_HOME/mailmind.config.json
mailmind-server mcp serve            # the first start makes the database; then `mcp add`, with the same variables
```

## The tools

| Tool | What it gives |
| --- | --- |
| `list_accounts` | The accounts this token reads, and when each one's Inbox and Trash were last read from its server |
| `search_mail` | Stored mail by the search box's own grammar, a page at a time |
| `read_message` | One message: its text, who it went to and the files it carries, its body fetched if MailMind has none yet |
| `read_conversation` | A conversation's messages across folders, oldest first |
| `new_mail` | What came since a cursor, in every folder, oldest first |

A message's number is its key (`message_identity.key`): the same in every answer, and after the message is moved. What a
sender wrote, the subject and their own name included, is under `untrusted` and nowhere else in an answer. A program that hands it to
a model should say that it is data. A message's text can hold words its HTML hid from a reader: MailMind doesn't work out a
style sheet to leave them out.

### Following new mail

Call `new_mail` with no cursor once, keep the `cursor` it answers, and give it the next time. MailMind keeps nothing of
where a program is.

- **Deal with the messages, then keep the cursor.** A program that stops between the two is told them again, and a
  message may be told twice for other reasons too, so remember the numbers already dealt with.
- **Call again at once while `more` is true.**
- **Give `since` on every call,** unless a message with a wrong date matters more to you than old mail told again.
  Mail MailMind only now reads (an account added, a folder opened for the first time) is new to it however old it is, and
  `since` leaves the old out. It goes by the `Date` a message gives itself, the only date MailMind keeps, so new mail that
  says it is older than that day is left out too, for good. A message with no date is told.
- **A cursor can be lost,** and the answer then says `cursor_lost`. It starts again from `since`, telling what it told
  before too, and without `since` what came in between isn't told. That happens when the database was replaced, when the
  account of the last message it passed was removed or switched off, and when that message was deleted for good and
  forgotten, 30 days on, with none after it.
- **Look at each account's times.** `inbox_synced_at` and `trash_synced_at` say how fresh an answer can be: no mail and
  a time hours old is a server not reached, not a quiet day.

Mail somebody deletes on their phone before MailMind's next round was never in the Inbox MailMind read. A program that
must hear of it needs `--trash`: those accounts' Trash is then synced each round, whatever `MAILMIND_WARM_FOLDERS` says,
and their mail comes with `folder_role` `trash`. Mail deleted for good in between, or filed elsewhere by a rule on its
server, is told only once its folder is read: within 30 days it is told under its own number, and later as a new message. At most
2,000 messages passed while they were in no folder are remembered so, the newest.

## The protocol

`mm_mcp::protocol` answers the version `2026-07-28`, which has no session or handshake, and `2025-11-25` and `2025-06-18`, which
start with `initialize`. Each POST carries one JSON-RPC message and gets one JSON answer: there are no streams, sessions,
batches, prompts or resources. What a tool can't do is a result with `isError`, in words a model can act on; a request
that isn't well made is a JSON-RPC error.

## How it is built

`mm-mcp` holds the tools, the cursor (`arrivals`), the consumers and the protocol, over ports, and knows no HTTP and no
SQL. It isn't a bounded context: it has no rules about mail, and asks the contexts through `mm-server`. `mm_store::mcp`
answers its ports from the database: consumers are the `mcp_consumers` document, and each call a row of `audit_events`'s
`mcp` trail, kept 30 days, naming the program and the tool and never what was asked. The part each folder plays is learned
from its server by the first round that warms it (`Folders::learn`), since no page need ever be open. `mm_server::mcp_wiring` binds it,
`mcp_door` is the HTTP, and `mcp_command` the `mcp` command. How a request is let in is in
[the security model](security.md#programs-that-read-mail-mcp).

`new_mail` reads `message_identity` in the order its keys were given, which is the order MailMind met each message, so without
`since` a late or wrong `Date` hides nothing. A cursor holds the last key passed, a witness of that key (so another
database's cursor is known for one), and the keys of messages whose rows weren't there yet. Unlike the page's lists it tells of mail a
move is still taking away (`pending_removal`): a program asks what came, not what is left.
