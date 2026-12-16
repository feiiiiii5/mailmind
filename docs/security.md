# Security model

Every request passes `mm-server`'s `perimeter` before any route: `serve::answer` calls it, once, before a body is
read. It judges the path as sent, never as decoded: `/%61pi/folders` is no part of the API, and no route takes it for
`/api/folders`.
Each check reads only the request's headers and the values passed in. Callers ask the module by these names
(`perimeter::refuse_host`); inside it `host`, `origin`, `fetch_metadata`, `csrf` and `limits` hold the checks, `headers`
and `csp` what an answer carries, and `mod.rs` the `Refusal` and the run's token (`new_token`).

- `refuse_host` — the Host must be this server's (127.0.0.1 or localhost on its port, or its public name when it has
  one: see [Networked use](#networked-use)), and an Origin, when sent, its own. Blocks DNS rebinding. Every request,
  `/` included.
- `refuse_cross_site` — under `/api/` only `Sec-Fetch-Site: same-origin` passes, so another
  site's no-cors `<img>`, a typed URL and a client that says nothing are all refused. `/` also
  opens from a typed URL or another site's top-level link.
- `refuse_body` — a Content-Length over the route's cap (`serve::body_cap`: 38 MB, compose's
  `MAX_SEND_POST`, for send and draft, 1 MB otherwise), or one that isn't a length, judged before the body is read.
- `refuse_mutation` — every POST: the two checks above, then the `X-CSRF-Token` header
  compared in constant time (`token_matches`), then an Origin, which must be this server's.

A GET or HEAD takes the first two (`refuse_get`). Every other method goes through the POST checks (`refuse_post`), and
a refusal comes before a body is read. `core/crates/mm-server/tests/perimeter.rs` pins each check on its own,
`tests/api/test_http_perimeter_matrix.py` holds the server to them over every route in the route table, and
`tests/api/test_http_malformed_input.py` holds every POST route to the 400 a request that won't read gets, never a 500.

Every answer, a refusal included, carries `perimeter::answer_headers`: nosniff,
`Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, COOP and CORP `same-origin`, a
Permissions-Policy, and under `/api/` `Cache-Control: no-store`. `add_answer_headers` adds each one
an answer didn't set itself. The page also carries
`Content-Security-Policy` from `perimeter::page_policy`: script files from this server and nothing else, connections to this server
only, framed by no one, and nothing in it for mail: no `https:` images and no `data:` fonts. The browser tests fail on any violation.
In the webmail the front changes two things on the page alone: its one form, Sign out, may go to this server and on to the
provider's sign-out (`perimeter::webmail_page_policy`, `form-action 'self'` and the issuer's origin, where the Mac's page has
`'none'`), and its `Referrer-Policy` is `same-origin` (`front::PAGE_REFERRER_POLICY`), since a form's POST from a page under
`no-referrer` sends `Origin: null`, which the POST checks refuse. A link out of it still names no page of it.

A failed GET or POST answers a fixed message and logs its method, its path and the error's class (`answer::failure`).
Every TLS connection, IMAP and SMTP alike, STARTTLS or implicit, takes `mm_net::tls::config`: verified on the roots the
system trusts everywhere but loopback, where Proton Bridge's certificate is self-signed. There the pin stands in,
after the handshake and before LOGIN or AUTH: the first certificate an account meets at a loopback
`host:port` is pinned (`Directory::tls_pin`, the account's `tls_pins`, `sha256:` of its DER bytes), and
any other after it is a `TLSPinMismatch` (unreachable, so a move queues) with nothing
sent. Health calls it `TLS_PIN`; `/api/accounts/trust-cert` forgets the account's pins and syncs it.
An unsaved draft pins nothing, and neither does a webmail person's mailbox, which provisioning wrote (`Pin::Install`):
it is at the install's own mail server, which the install names (`MAILMIND_MAIL_HOST`) and reaches on loopback as it
reaches Stalwart's back channel, in the clear; and Stalwart makes itself a new certificate at each start while it has
none of Let's Encrypt's, so a pin would cut every person off at its next restart. Every login checks the pin: IMAP's in `ImapLogin::session_for`, the outbox's in
`SmtpTransport::send`, and a tried login's outgoing server in `ServerProbe::smtp_login`.

A credential goes only to its own account's servers. `/api/accounts/test` (`Connections::test`) logs a saved account in
at its saved endpoints, the incoming (IMAP) one and then the outgoing (SMTP) one, each loopback
server's certificate pinned as any connection's is. It tries a draft (an account not yet saved) only
with a password typed into it, at the servers typed with it: the incoming host, and the outgoing
server typed, else its type's, else the incoming host (`draft::throwaway_account`). A draft naming a stored
secret (`op`, `env`, the Bridge password) is refused, since the request names the host. A draft's typed password is
the `Draft`'s `Secret`: held in memory for that one try, and kept nowhere.

A secret MailMind is given, a password typed into Settings on the page or in the Mac app, goes to the login Keychain
(the `Keychain` seam in `mm_kernel::seams`, `mm-server`'s `login_keychain`) before the file is written, and
`mailmind.config.json` names the item and a version, never the secret: `{"keychain": "account:<address>", "version": n}`,
`<provider>-api-key` for an AI provider's key (`anthropic-api-key` for Claude's). A new version has the item read again
(`keychain_reads`), and an account that changed has IDLE log in afresh. Removing an account, or moving it to another
style, removes its item. A config that holds a secret itself, `{"plain": …}`, a bare string, or a password under a
key of the entry's own (`credential::PASSWORD_KEYS`), names no credential (`CredentialRef::parse`): it is never read as
a password or a key and never sent. The server starts all the same and the other accounts log in; the account whose
only password is written there says so (`PlaintextSecret`, which Health calls `NO_PASSWORD`; a test of its login says
where the password goes instead, `login_words::PASSWORD_IN_FILE`), the log says once at the start how many accounts'
passwords the file holds, and nothing shows what was written: `Account` leaves it out, and `/api/accounts` shows the
style `plain`, not set. A password typed in Settings is kept in the Keychain and takes the written one out of the
file. No credential may name the database's key.

Settings keep each AI provider's key and the Proton Bridge's password the same way: `POST /api/ai/key`
(`{provider, key}`) keeps the key in `<provider>-api-key` and names it in the config's
`<provider>_api_key` one version on (`Directory::set_api_key`), and `POST /api/ai/key/clear` (`{provider}`) takes the
item and what the config named out. `POST /api/accounts/bridge-password`
(`{password}`) keeps the Bridge's in `proton-bridge-password`, which the config doesn't name, and `.../clear` takes it
out. Each is a POST behind the perimeter like every other, and each answer, the GETs' too, says only which providers
have a key (`{"ok": true, "kept": [...]}`) or whether the Bridge's is set (`{"ok": true, "set": …}`): never the secret,
its length or any part of it. A key goes to the provider it was kept for and nowhere else, never into a log line or an
error: what any provider's service says in an error, Claude's included, has the key taken out of the whole of it before
it is cut to 200 characters (`wire::said`, in `mm-claude` and `mm-openai`). A key is sent only if every character in it
is printable ASCII without a space (`!` to `~`, `ai_provider::sendable`): any other, wherever it came from, a kept one
too, is taken as refused and never sent, its error
`<provider> API 401: the key was refused` ("Claude API 401: the key was refused" for Claude's) and no more. One with
whitespace or a control character inside it is refused where it is kept as well. On the Chat Completions wire a key the
service refuses (a 401 or 403, or a 400 saying it isn't valid, taken as a 401) gets those words too, with its status
and none of what the service said; Claude's 401 keeps what the API said, the key taken out. A URL a person gives for
an AI service is theirs, so it isn't logged either. A secret the Keychain can't hold is refused in its words. Keeping
one writes nothing to a mail server, so a read-only process keeps it too. The Bridge's password is found in the first
of `MAILMIND_PROTON_BRIDGE_PASS`, 1Password's `op://Private/<MAILMIND_PROTON_OP_ITEM>/password` and that Keychain item
(`mm_accounts::bridge`); it is kept for the process until Settings keeps another or takes it out,
when each account on the Bridge hears it changed.

A 1Password credential, `{"op": "op://Vault/Item/Field"}` or a list of references tried in turn, is read with
`op read <reference>`: the reference alone goes on the command line, since it names an item and holds no secret, and
the secret comes back on standard output. A read is kept for the process until the credential changes or its account
goes, and only once it works. What op says on standard error decides only whether to try again (a timeout or an
unanswered prompt, three tries at most), and goes into no log and no error. The server (`mm-server`'s
`one_password`) sends only a reference that starts `op://`, so op can't take one for an option; looks for op only in
the absolute folders PATH names; asks `Outside` before each start, so the tests' tripwire refuses it;
gives it no standard input; and withholds the database's key and the Claude API key from its environment.

Folder names reach IMAP only through `mm_imap::mailbox_arg`. It wraps a name in the form LIST
gave it and refuses one that isn't a valid quoted-string body (CR, LF, NUL, a bare quote, a
trailing backslash) as `BadMailbox`, before anything reaches the wire. Never build `format!("\"{folder}\"")`.
Any other quoted value (a Message-ID, an expiry token) goes through `mm_imap::imap_quote`, which
refuses CR, LF and NUL as `BadValue`: a sender can fold the Message-ID
header so the ID stored holds a line break.

The CSRF token is one for each run (`perimeter::new_token`, drawn as `App::assemble` builds the app), and in the
webmail one for each session. The serve layer puts the token a request is checked against in its extensions
(`perimeter::Token`), and a route reads it there (`perimeter::token`): a request that skipped the serve layer has
none and is refused, with no fallback to the App's own. `web/index.html` ships a `__CSRF_TOKEN__` placeholder in a
`<meta>` tag that `Page::page` substitutes at serve time; `request` in `lib/api/client.ts`
attaches it to every request, GETs included.

Mail bodies render in a sandboxed iframe with a deny-all CSP. `mm_content::sanitize` is
defense in depth — **the iframe sandbox is the actual boundary**, so a sanitizer miss
alone cannot execute script. Preserve that ordering when touching either. The sanitizer
reads a body with html5ever's tokenizer, as a browser with scripting off reads it, and
writes everything itself, every tag from the allowlist and every value escaped, so what it returns is safe however the
input was written. The CSS it writes reads in a browser as it was checked: no comment mark, line break or backslash,
and every string and bracket closed by its own match. One check over all it writes holds that (`written`, in
`sanitize/css.rs`), and writes nothing where it fails. The browser tests take the sanitizer away (`unsanitized on`)
to show the sandbox and the frame's own policy hold alone. That makes it a seam
(`Seams.sanitizer`), which only the test launcher (`mm-served`) fills with anything else: `mailmind-server`'s seams
(`real::seams`) have the sanitizer itself, and nothing in it reads a setting that could turn it off.

The reader's frame loads `GET /api/message/body.html?key=<key>&folder=<folder>&uid=<uid>&images=0|1`
(`Bodies::copy_document`), the same sanitized HTML as `/api/message/body` or the plain text escaped, under
`mail_frame_policy` (in `routes/message.rs`): a policy of its own, with a `sandbox` that holds even if the frame's attribute goes (a `<meta>` can't
do that), and with an attachment's preview (`PREVIEW_POLICY`, an image typed from its bytes or a PDF's first pages drawn as PNGs, in a sandbox that allows nothing) the only answers this origin may frame. A PDF is drawn on the server, never by a viewer in the page: `mailmind-server` starts itself again as `pdf-pages` with an empty environment, hands it the PDF on standard input, and the child (`mm_server::pdf_pages`, on hayro) draws at most three pages, holding at most 512 MiB (its allocator, `Capped`, fails an allocation past that and the child ends) and stopped after 20 seconds, two at a time in the whole process, four more waiting five seconds at most for a turn. hayro itself forbids unsafe code, but the libraries it reads a PDF's streams and pictures with have some (zune-jpeg's SIMD, zlib-rs, hayro-syntax), and nothing but the child's limits, its empty environment and `/` as its folder confines it: it runs as the server's user, so a memory-safety bug in them could read what that user can. Confining it further is on the roadmap. A PDF that won't draw, for whatever reason, is the preview's note that it can't be shown. The folder and the uid name the copy, since one key spans a message's copies and
a sender who reuses a Message-ID puts two beside each other. The frame finds the copy as the reader's body route does
(`Bodies::copy_pk`): no uid names the only copy there, and a uid that won't read as a number names none. The row found must still
hold that key and uid as its body is read (`Bodies::as_document`), so a renumber never shows another message, or another copy, under
the bar the page drew. A failure answers as a
document too, or the frame would show a browser's error page. The document holds no style: `MailFrame` gives it its look
(`mailDoc.lookOf`; a mail the opened message says is `designed` gets a white sheet of its own) as soon as it is parsed, folds a
plain mail's quote and takes its link clicks through `contentDocument`, so a reading setting fetches nothing. It reads the
document's width the same way, and a mail laid out wider than the frame's box gets a frame that wide, drawn smaller by a
transform on the frame (`fitWidth`): nothing is written into the document for it. Load images is a new frame on `images=1`, since moving a loaded frame would add a history entry.
A sender a person said to always show images from (`POST /api/sender/images`, kept as the `image_senders` document) loosens
none of this: the opened message says `images_allowed`, its body and its frame hold images back as before, and the reader asks
with `images=1` itself. Only an exact address is kept, never a domain, and a message with no sender address is never allowed.
The composer's quote (`QuoteFrame`) is a srcdoc with an empty `sandbox`, which inherits the page's policy.

## Programs that read mail: MCP

`/mcp` ([MCP](mcp.md)) is the one path that isn't the page's. `Server::run` answers it before the perimeter's POST checks, which
it couldn't pass: a program has no CSRF token and no Origin. `mcp_door` asks this of a request in their place, before
its body is read:

- **It is off** unless `MAILMIND_MCP` is on or the server is run for programs alone (`mailmind-server mcp serve`), and
  then only in an App of a person's own machine: never in the webmail, nor in the Mac app's process, which opens no port.
- **The Host is this machine's**, and a request a browser marks as another site's, by its Origin or `Sec-Fetch-Site`, is
  refused (`perimeter::refuse_get`), as is one by the public name: a program on another computer can't ask.
- **A bearer token** of 32 random bytes, one for each program. The database keeps its SHA-256 alone. A page in a browser
  knows none, and could send none without a preflight, which is refused with no CORS header.
- **The type is `application/json`**, its body at most 1 MB, come within 10 seconds.

A token opens the accounts it was given and no others. An account it doesn't read is answered as one that isn't there,
and a cursor made up to name a message of it as one that is lost. The numbers are given to every account's mail in turn,
so a gap in them does tell a program that MailMind has other mail, never whose. An account removed leaves every program,
and one added again under its address is read by none until it is given again. A new account is read by no program.
`mailmind-server mcp` is the only way to make a token, so no page and no program can. It writes one in the clear, to a
new file only its owner can read (0600), since the program needs it; whoever can read that file can read that mail, as
whoever runs as you could.

`mailmind-server mcp serve` has no page, so it answers none of the page's routes (`routes::for_programs`), not even to
one who has its CSRF token, and its whole process only reads: what files, sends or marks is refused in it, and every
folder it opens is opened with `EXAMINE` (`Mode::Programs`).

A tool reads and never writes: folders are opened read-only (`EXAMINE`, `BODY.PEEK[]`), and a draft is never taken in hand. What a
sender wrote is under `untrusted` in an answer, but nothing can keep the program's own model from following it. What a program does
with the mail is its own affair, sending it to an AI provider included: AI mode doesn't govern it. Each call is recorded
before it is answered, by the program and the tool, for 30 days, and one that can't be recorded isn't answered. The log
says that a request was refused or failed, never whose or what was asked.

## Networked use

On a person's computer the server answers on 127.0.0.1 alone. A webmail install ([installing](installing.md)) is
reached from the internet, on one Linux server where Caddy, Stalwart and MailMind all run on the host's network
([deploy/compose.yaml](../deploy/compose.yaml)), so what each binds is what the internet sees, and Docker publishes
nothing:

- **Caddy holds TLS.** It binds 80 and 443 and holds the certificate for each HTTPS name, from Let's Encrypt. The
  webmail's name (`WEBMAIL_NAME`) goes to MailMind at 127.0.0.1:8721; the mail server's (`mail.`) and the domain's
  `autoconfig.`, `autodiscover.` and `mta-sts.` go to Stalwart. Any other name is refused: with `strict_sni_host`, a
  name Caddy holds no certificate for fails the TLS handshake, and a Host other than the name the connection was opened
  for answers 421, and so does any other name over plain HTTP. Port 80 otherwise only sends a name on to https, but
  for Stalwart's own ACME challenge on the mail server's name, which gets the certificate IMAP and SMTP present.
- **MailMind answers one public name.** `MAILMIND_PUBLIC_NAME` is that name (`perimeter::Own::with_public`, parsed by
  `PublicName::parse`): a request by it must carry it in its Host, and its Origin, when sent, must be `https://` and
  the name (`Own::is_origin_of`), so a page by the loopback names never speaks for the public one or the other way
  round. MailMind still binds only 127.0.0.1, and never reads `X-Forwarded-*`, which Caddy sets: it trusts the Host it
  is given because only Caddy, on this machine, reaches it, and Caddy passes on no Host it doesn't hold. For the same
  reason it trusts `X-MailMind-Client`, the address a request came from, which the webmail's site sets on every
  request (`header_up`), replacing any a browser sent; it limits the sign-in by it ([Rate limits](#rate-limits)).
- **Fail closed without a session.** `serve::answer` signs no one in, so by the public name it answers 401
  (`sign in first`, in `serve::answered`) whatever is asked. With `MAILMIND_SIGN_IN_ISSUER` set the server is in people
  mode, and the front (`front`) answers every request instead: someone signs in through Stalwart, and their request is
  answered by their own App, with their session's guard (`serve::answer_with`). See
  [People in one program](#people-in-one-program).
- **HSTS, and no cache keeps the page.** An answer by the public name carries `Strict-Transport-Security:
  max-age=31536000`, and the page `Cache-Control: no-store` besides, since it holds a person's token
  (`perimeter::public_name_headers`). A loopback answer, never served over https, carries no HSTS.
- **The event stream is unbuffered.** `/api/events` answers `X-Accel-Buffering: no`, and Caddy passes the webmail on
  with `flush_interval -1` and no `encode`, so each event reaches the browser as it is written.
- **PROXY v2 only on 127.0.0.1:8081.** Caddy reaches Stalwart's web names only there, opening each connection with a
  PROXY v2 header, which that listener takes from 127.0.0.1 alone (its trusted network). Stalwart so sees the address a
  request came from, which its own login limits and bans go by. MailMind's sign-in, which Stalwart never sees on the
  webmail's name, is limited by the address Caddy names in `X-MailMind-Client` (`front`), so one address that drains
  its own buckets, or closes the way back to itself with failed returns, turns no one else away
  ([Rate limits](#rate-limits)).
  A PROXY header sent from outside reaches nothing: 443 is Caddy's, and 8081 is on loopback.
- **The back channel stays on loopback.** Stalwart's plain HTTP listener, 127.0.0.1:8080, is MailMind's way in (sign-in
  and the API key) and the admin's SSH tunnel; nothing in the Caddyfile upstreams it, and CI checks that none does.
  Stalwart's own HTTPS listener is 127.0.0.1:8443, off Caddy's 443, and POP3 and Sieve are deleted. Only SMTP (25),
  submission (465) and IMAP (993) listen on every address, over Stalwart's certificate.
- **The API key and the recovery admin.** The API key MailMind lists people with is read-only and honoured from
  127.0.0.1/32 alone, so from outside it opens nothing, through Caddy or not; it is sealed into MailMind's data as it
  is made, never written down. Stalwart's recovery admin (`STALWART_RECOVERY_ADMIN`) exists only while `install.sh`
  provisions a new install: in a service of its own (`stalwart-provision`), bridged, with only its 8080 published on
  the server's loopback. The script then removes that service and the file holding the admin's password, and checks
  that no container's environment still names it; the Stalwart that runs never has it.
- **No client registers itself.** Caddy answers 403 to `/auth/register` at every spelling (matched case-insensitively
  on the cleaned, unescaped path), and Stalwart's `allowedEndpoints` answers 403 to any path that starts so, in any
  case, besides (Stalwart has no switch for dynamic client registration), so MailMind's is the only OAuth client.
- **No access log.** No site in the Caddyfile has a `log` directive, so `/auth/callback?code=…` is never written down,
  and Caddy's own log, of its errors, drops a request's `code` and `state` before it writes one.
- **Stalwart's admin page** is public, at `https://mail.<domain>/admin`, so the customer's admin reaches it without us:
  it is behind Stalwart's own login, whose two-factor sign-in the admin turns on before anything else.

Each container runs read-only, with every capability dropped but `NET_BIND_SERVICE` for the two that bind low ports
(Caddy, and Stalwart, which runs as its own user and binds 25, 465 and 993 through its binary's file capability), and
with `no-new-privileges` on all but Stalwart, where it would void that capability. MailMind runs as a user of its own,
with no capability at all. `tests/install/test_perimeter_install.py` holds an install to all of this, on Linux in CI.

## People in one program

A webmail install serves all of a customer's people from one `mailmind-server`, in people mode
(`MAILMIND_SIGN_IN_ISSUER` set). Each person has a folder, a database and an App of their own, and nothing of one
person's reaches another's: a request reaches only the App its session names, and that App reaches only its own
folder.

- **Who a person is.** The ID token's subject names them: `PersonId` is HMAC-SHA256 of the issuer and the subject under
  the install's sealed `people-salt`, 32 hex digits. It names their folder, `people/<id>`, readable by the install's
  user alone, and says nothing of who they are without the salt; it never prints and is never logged.
- **Their own keys.** What a person's App would keep in the Keychain, their database's key and their refresh token
  among them, is sealed in their folder's `sealed`, under a key derived from the install's for them alone
  (HKDF-SHA256, their id in its info: `SealedKeychain::open_for`), so an item copied into another person's folder opens
  nothing there. The one thing their App reads of the install's is its AI key (`LayeredKeychain`), which it can't
  change or take out. `MAILMIND_DB_KEY` is refused in people mode, since each database has a key of its own.
- **Bound at the first sign-in.** That sign-in seals the subject and address it names in the person's folder
  (`People::bind`, the item `identity`). A later sign-in by the same subject with another address is refused
  (`identity_changed`, 403) and opens nothing, so a subject the provider hands out again, after a restore say, never
  opens someone else's mail. Reconcile marks such a folder `identity_conflict` and leaves it closed; it never deletes
  for it.
- **What their App sees.** It is assembled as `Mode::Person` (`app::Assembly`): it sees only the variables
  `Environment::for_person` keeps, reads no 1Password, no variable a credential names and no Bridge password, holds
  only the mailbox provisioned for them (`Directory::provisioned_only`: adding another account is refused), and its
  AI goes only to the install's endpoints. Its temporary files are in its own folder's `tmp`, never the shared `/tmp`.
- **What their App reaches** (`PersonOutside`). It opens files only in its own folder, the page's build and the
  system's zone files, and starts no program. A host's name is resolved, and one with any address on this machine, on
  a private network or one only a cloud's machines reach is refused: loopback, RFC 1918, CGNAT's 100.64/10,
  link-local (the metadata addresses 169.254.169.254 and fd00:ec2::254 among them), unique local, unspecified,
  broadcast and multicast, the blocks IANA keeps from the internet (192.0.0/24, the benchmarks' 198.18/15, the
  reserved 240/4, IPv6's discard prefix), and an IPv6 address carrying a refused IPv4 one (mapped, translated, NAT64
  or 6to4) or going through a NAT64 of the install's own network (64:ff9b:1::/48). Public hosts are reached, so one-click unsubscribe and an AI provider still work. The
  install's mail host (`MAILMIND_MAIL_HOST`) is the one exception, reached whatever it resolves to, since a person's
  IMAP and SMTP go there and nowhere else. The back channel to Stalwart is not: sign-in, userinfo and the directory
  reach it on the process's own seams, never from a person's App. Whatever passes is then asked of the process's
  `Outside`, which has the last word.
- **The back channel and the browser's endpoints.** Discovery is fetched on the back channel
  (`MAILMIND_SIGN_IN_VIA`) and its issuer must be the one configured. The browser is only ever sent to the issuer's
  public name (the authorization and end-session endpoints, as discovery names them); the token endpoint, userinfo and
  the signing keys are moved onto the back channel (`mm_stalwart::oidc`). ID tokens are taken as ES256 only, from a key
  the JWKS names; the code's exchange uses PKCE (S256).

### Sessions

A session (`sessions`) is what the browser's cookie names once someone has signed in. Its id is 32 random bytes, and
only the id's SHA-256 is kept, so the table names no cookie a browser could present.

- **The cookie** is `__Host-mm_session; Path=/; Secure; HttpOnly; SameSite=Lax`, and lasts the browser's session: the
  server ends it sooner. Sign out clears it with `Max-Age=0`.
- **It ends** after 12 hours unused (`IDLE`), 14 days after it began whatever its use (`LIFETIME`), at Sign out, when
  the person's 11th begins (`PER_PERSON` is 10, and the oldest of theirs ends), or when the provider no longer lets them
  in: every minute (`front::LIVENESS_EVERY`) each person with a live session is asked of userinfo with their own access
  token, and one it refuses, no longer knows or whose grant it ended has every session and event stream ended and their
  App closed. Nobody is signed out on a doubt (the provider unreachable). Reconcile ends the sessions of a person
  disabled, removed or in conflict too.
- **Each sign-in rotates the id:** a new session, and the one the browser came with ended, so an id someone planted
  before it never becomes a signed-in one. Each session has a CSRF token of its own.
- **Memory only.** Sessions are never written anywhere, so no session secret is at rest, and a restart or an update
  signs everyone out; the page turns that 401 into a sign-in, as it does any other.
- **An event stream** is held by the session that opened it, and ends with it.

The sign-in's own state, nonce, PKCE verifier and the page to come back to (a path on this server, never under
`/auth/`) go in a short-lived `__Host-` cookie named for its state (`front::login`), so sign-ins begun in several tabs
each come back; a return uses its cookie once, whatever comes of it.

### CSRF on the front's own routes

Every change the front answers itself runs `perimeter::refuse_mutation` with the session's CSRF token and this
server's Origin, before anything else: `POST /auth/logout` and the install's admin POSTs under `/api/admin/`
(`routes::admin`), each POST only (a GET answers 405). The sign-out's token may come in the `x-csrf-token` header or in
a form's `csrf` field, since the page signs out with a form's POST so that the browser follows the answer on to the
provider's sign-out. A token from another person's session is refused,
there and on every route of their App.

### Rate limits

MailMind never reads `X-Forwarded-For`: its limits on the sign-in go by the address Caddy names in `X-MailMind-Client`
(`front::CLIENT`), set on every request to the webmail so a browser's own never reaches MailMind. An IPv6 address counts
by its /64, an IPv4 one mapped into IPv6 as itself, and a request naming none (one from this machine) by one key all
such share. `GET /auth/login` and `GET /auth/callback` each take a token from that address's bucket (30 at once, one
more every two seconds) and answer 429 past it, so forged returns spend only their own address's. Failed returns that
got as far as the provider take from a third bucket of that address's (10, one every six seconds), and once it is empty
the way back is closed to that address for a minute (`front::BLOCKED_FOR`); a return with no sign-in's cookie, a state
that isn't its cookie's or the provider's `error` never counts. A return that passes those checks also takes from one
bucket for every address together before the provider is asked (`front::EXCHANGES_BURST`, 300 at once, one more every
200 ms), far more than one address may spend, which shields the provider's token endpoint from many addresses at once.
Stalwart limits its own sign-in by the real address, which PROXY v2 passes it ([Networked use](#networked-use)).
An admin's session may make 30 admin POSTs at once, one more every two seconds (`admin::POSTS_BURST`), each session
from a bucket of its own, and gets 429 with `Retry-After` past it.

### The admin routes

The admin routes answer only a session whose person Stalwart's directory lists with its built-in Admin role and not
disabled; no single `sys*` permission or custom role counts, and anyone else gets 403. What the directory said is kept
a minute, and every listing replaces it, reconcile's too, so a role taken away is seen by the first listing that finds
it. The install's AI key an admin sets is sealed among the install's items and never echoed. Each change is one line of
the log naming its class (`limit_set`, `ai_key_set`, `ai_key_cleared`, `retention_set`): never an address, a person's
amount or a key.

### What the log says

The log says how a sign-in ended by its class alone (`bad_state`, `identity_changed` and the like), and how many people
reconcile or the liveness check signed out: never who.

## At rest

The database is encrypted on disk. Its driver is SQLCipher's build of SQLite (rusqlite's `bundled-sqlcipher`), which
`mm-store` opens and keys before anything reads it, and it encrypts every page of `mailmind.db` and of its
write-ahead log with AES-256, each page with an HMAC, so a page changed on disk fails to read rather than reading
wrong. Backups, the upgrade check's copy and a database export are encrypted with the same key.

The key (`mm_store::DbKey`) is 32 random bytes, one for the computer, kept in the login Keychain as a generic password
(service `mailmind`, account `database-key`). The first start that makes a database makes it, kept only where the
Keychain holds none (`Keychain::put_new`, `security add-generic-password` with no `-U`) and then read back, so of two
servers starting at once the second uses the first's and never replaces it. A connection takes it raw
(`PRAGMA key = "x'…'"`), so no passphrase is stretched: the key is random, and opening one costs nothing. Every
connection is keyed through `DbKey::apply`, which keys none until SQLCipher is active in the process: SQLite counts
itself started before SQLCipher's activation is done, and a key given meanwhile was refused (#70). An activation that
failed never runs again in the process, so once one is seen to fail every keying after is refused at once. Every
Keychain access goes through `login_keychain` and `/usr/bin/security`: a secret goes in on standard input, in hex,
never on a command line another program can read, and each write is read back, since `security -i` doesn't say when one
failed. A key is made only where the Keychain holds none and there is no database yet (`database_version::key`): a
database that is there with no key stays unread, since a key made for it would open nothing. MailMind writes no secret
to a log or terminal, nor to a file in the clear, but for the token `mailmind-server mcp add` makes
([MCP](#programs-that-read-mail-mcp)).
`MAILMIND_DB_KEY` (64 hex digits) stands in for the Keychain: for the tests, a demo's home
and a computer with no Keychain.

A webmail install runs on a Linux server, which has no login Keychain. There, `MAILMIND_INSTALL_KEY_FILE` names a file
holding the install's key (64 hex digits), which the service manager hands the program: a systemd credential, or a
container's secret. What MailMind would keep in the Keychain (the database key, an account's password, the AI key) is
then kept in the data directory's `sealed` folder instead (`sealed_keychain`), one file for each item, readable by the
service's user alone. Each is ChaCha20-Poly1305 under the install's key, with the item's name as associated data, so a
file copied under another item's name, cut short or changed opens nothing. Each is written whole beside its place and then
moved there, and `put_new` puts one in place with a hard link, so of two starts making the database key, the first's is
kept. A key file that other users can read, or anyone but its owner can write, stops the start. Our team installs each
customer, and the customer's admin holds the only copy of the install's key beside the server's: we keep none, so only
the customer can open its sealed items, and the backups the database key encrypts.

A database the key doesn't open is never opened as it is: SQLCipher can't tell a wrong key from a file that isn't
encrypted, so a plaintext database and a key that doesn't fit are both `KeyDoesNotFit` (`Store::keyed`), and nothing is
read. A Keychain that won't answer stops the start, and so does one with no key for a database that is there, each in
words that say so (`database_version`), which the Mac app's window shows as they are.

Nothing of a person's is in a plaintext file beside the database: the rule book, the saved views and the snippets are
`documents` in it, as are the programs that may read mail, and the audit trails `audit_events`. A person's data goes in the database, never in a
new file beside it.

The browser keeps nothing of a person's either. It writes every URL a tab goes to into its history, in plaintext, and may
sync that to the account it is signed in to, so the page's URLs name no address, folder, search, question, topic or opened
message. A route that holds any of those is a place, `/p/<id>`: its id is random and made in the page (`app/route.ts`), and
the route it stands for is kept in `places` (`mm_store::places`), sent once it is about to be used, gone to
or a link to it pointed at, never for a link only drawn (`POST /api/places`, which takes a batch of ids of the page's
making and routes of at most 4 KB, and keeps the 10,000 used last), and put back into the
page opened at `/p/<id>`, escaped, in its `mailmind-place` meta. An id that names none opens at home. Only `/`, `/all`, the
views over every account, `/documents` and the brief's own two lists are written as themselves, nothing goes into
`history.state`, which the browser's session file keeps too, and the readable forms still open when typed. The page's
storage holds a width, the rail's state, an Inbox tab, a tidy run's day and the last preferences it was given; the new-mail
pill keeps when each Inbox was looked at by the account's place in the list (`mm_looked`), and a browser's older copy kept
by address goes as it is first read. What a browser wrote into its history before is out of reach: clearing its history for
the app's address takes that away.

What it protects: the mail wherever the file goes without the Keychain, in a copy of the disk or the data directory, a
sync folder, a support bundle or a backup, from another user of the computer and from a disk taken out of it. What it
doesn't: code running as you, which can ask the Keychain as MailMind does, or a login keychain whose password is
known. The free blocks a plaintext file left on disk before it was encrypted or removed are out of its reach; FileVault
covers those, and is worth turning on. A copy of the data directory holds no password and no API key. What stays in
plaintext, readable by you only: `mailmind.config.json` (accounts, preferences, and where each secret is) and the log,
which holds no address or subject. The Bridge's password is in no file: the server, and so the Mac app, keeps it in
the Keychain. A GentleMail account's ids (the service's message ids, the numbers MailMind knows them by, and a digest
of each Message-ID) are in the database with the rest; the plain file for each that an older MailMind kept under
`~/Library/Application Support/MailMind/GentleMail` is carried into the database as the app starts, then deleted.

### A webmail install's backups

Each night `deploy/backup.sh` backs a webmail install up with restic to a Cloudflare R2 bucket of its own
([installing](installing.md#backups)): Stalwart's two volumes and MailMind's data, with a checked snapshot of each
person's database (`db snapshot --all-people`) in place of the live one. restic encrypts everything it writes, the
file names and the repository's index included, with AES-256 in counter mode and a Poly1305-AES MAC on each piece,
under a master key that only the repository's password unlocks (stretched with scrypt). That is what guards the mail
in the bucket: Stalwart's volumes hold it as Stalwart stores it. Most of what MailMind's data adds is encrypted
already, each person's snapshot under their own database key and the sealed items under the install's; but each
`mailmind.config.json`, the install's and each person's, is in the clear in the volume (a person's names their address
and their mail host; none holds a secret), so in the bucket restic's encryption is all that guards it.

The repository's password is no setting and is written nowhere for long: it is HMAC-SHA256 of `mailmind-backup-v1`
under the install key, as 64 hex digits (`backup-common.sh`), made by the script with openssl's SHA-256 alone, so the
key goes on no command line. It is written to a file of its own, 0600 in a 0700 folder under `/run`, handed to
restic's container read-only and removed when the run ends. The derivation runs one way, so the password gives away
nothing of the install key; and as the customer's admin holds the only copy of the key beside the server's, only they
can open the backups. The bucket is ours, and the token in the server's `backup.env` (0600) has Object Read & Write
on that bucket alone, so it opens nothing in it and reaches no other install's. What healthchecks.io hears of a run is
a fixed code and nothing else.

There is no retention lock yet: whoever holds the token, or root on the server, can delete every backup, since
restic's weekly prune needs that token to delete too. An R2 bucket lock, or a second copy our team holds, is
[#102](https://github.com/lanterno/mailmind/issues/102).
