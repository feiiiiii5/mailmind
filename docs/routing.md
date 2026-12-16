# Routing

Every route is axum's: `mm-server/src/routes/<area>.rs` gives `routes()`, which `routes::router` merges into the app once,
and axum refuses a path routed twice as the server starts. What a request and an answer hold is said in the schema
document, `api/openapi.json`. What a failure answers is in `mm_server::answer` and `mm_server::problem`, who counts as
someone here in `Assistant::touched`, and how far a body may run in `serve::body_cap`. What no route matches is
`answer::no_route`, the router's fallback, after the perimeter like the rest: `not found` as a 404 for a GET or a POST,
and `not implemented` as a 501 for any other method, reading no body. An absolute-form request line is no route either,
since the path goes as sent. `/mcp` isn't a route and isn't in the schema document: `Server::run` answers it itself where
`MAILMIND_MCP` is on ([MCP](mcp.md)), and where it is off no route matches it. `mailmind-server mcp serve` answers it beside
`/healthz` alone (`routes::for_programs`): there no other path is a route.

A route, as `routes/attention.rs` writes one:

```rust
pub(super) fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/tasks/remove", post(remove_task))
}

async fn remove_task(State(app): State<Arc<App>>, request: Request) -> Response<Body> {
    let (id, method, uri) = match body(request, |b| b.required_number("id")).await {
        Ok(read) => read,
        Err(answer) => return *answer,
    };
    super::run(&app, &method, &uri, move |app| app.attention.tasks.remove(id)).await
}
```

- A handler is a plain `async fn` naming its **literal path**, a parameter only where the path has one (`/m/{*place}`,
  `/p/{place}` and `/assets/{*file}` in `routes/page.rs`). It decodes the request, calls one use case and encodes what
  that answers: it holds no SQL and no rules of its own (`body` above is that module's helper over `body::fields`). A use case may wait on a mail server or the disk, so the
  handler calls it through `routes::run`, on a thread of tokio's blocking pool, never on one answering requests. `run`
  answers the use case's value as JSON, 200, and its `Failure` by the mapping below; a use case that panicked is the
  fixed 500.
- `serve::answer` does what every request needs, so a handler holds none of it: the perimeter before any route and
  before a body is read, `Assistant::touched`, the count of requests being answered that a stop waits for (`Work`),
  and the perimeter's headers on every answer. Only GET and POST have routes. A method a path doesn't take goes to
  `answer::no_route`.
- A GET reads its query string with `query::Query::parse`: each name's first value, with a blank as none. A POST reads
  its body with `body::read`, `body::fields` or, handed the body apart, `body::object`: JSON whatever its
  Content-Type, a UTF-8 byte order mark before it allowed, `{}` for one with no declared length or nothing in it, and
  anything that isn't a JSON object the `bad request` problem. A body that runs past its cap
  without having declared its length is a 413. An answer is written in `json::dumps`' bytes: `, ` and `: ` between
  items, everything outside printable ASCII escaped, keys in the order written.
- An answer that isn't JSON is built with `answer::bytes`, naming its `Content-Type`. One that streams is a
  `Body::from_stream`: the event stream's `TabStream` (`routes/events.rs`), whose listener goes when the tab hangs up
  and the stream is dropped, and an export's download (`routes/export.rs`), whose file goes when its `Download` does,
  however the answer ends. A handler does what can fail before it starts one.
- A request's fields are read by hand, every route's in the words of one reader, `body::Fields`: `text`, `number`,
  `flag`, `one_of`, `values` (a list as it came), `list` (a list of objects, each read as fields of its own) and
  `required_number` and `required_text` for what a request must give; or, for a field handed on to the use case as JSON,
  one of `body::kind`'s kinds (`text`, `number`, `flag`, `choice`, `dollars`, `object`, `any`) under `optional` or
  `required`. Text is text or nothing, never a number; a number is what `mm_kernel::parsed::as_int` reads (a query
  string's, `text_as_int`), nothing past 2^53 either way; a flag is true or false and nothing else. A field
  stays optional unless going without already answers `bad request`, so a use case keeps its own words for what is
  left out. A field nobody reads is ignored. What a read refuses answers the `bad request` problem (`/problems/refused`)
  with 400, GET included.
- A field that names one of a closed set (a snooze preset, a tone, a rewrite, a verb, a decision, a mode) is read with
  `one_of`, or `body::kind::choice`, against the set: the context's own where its use case checks against one
  (`mm_attention::snoozing::PRESETS`), else a list beside the route (`TONES` in `routes/assistant.rs`). A value outside
  it is the `bad request`, and one left out is still the use case's to word. The schema document names the same set
  (`SnoozePreset`), so the page has it as a type; the two are kept in step by hand.
- `api/openapi.json` is the schema document: each route's request model and, for each status, its answer's, a failure
  as `Failure`, the problem document, under `application/problem+json`. It is documentation, kept by hand: the server
  neither reads it nor filters an answer by it, and a route or a schema that changes is changed there in the same
  change. `just gen-api` writes the page's types from it (`web/src/lib/api/schema.gen.ts`) and the Mac app's
  (`shells/apple/Sources/Client/API.gen.swift`), and the page's limits (`web/src/lib/api/limits.gen.ts`) from
  `mm-server/src/page_limits.rs`; `just verify` fails when either is stale (`check-web`, `check-apple-api`). So a
  model that says less than its route answers is one the page can't read. A file, a document or a stream has no model
  there.

A use case that can't do what was asked answers a `Failure` (`mm_kernel::errors`): a `Problem`, carrying what a person
is told, or a `Fault`, of which no person is told anything. `answer::failure` answers a `Problem` as a problem document
(RFC 9457), `application/problem+json`, by `problem::kind`: `NotFound` 404,
`Conflict` and `Busy` 409, `Locked` 423, `Refused` 400, `Unreachable` 502 (a retry can help), `Unreadable` 422. Its `type` is
`/problems/<kind>` (`not-found`, `conflict`, `busy`, ...), its `title` the kind's, its `status` the answer's, and its `detail` what the
person is told (`Problem::said`), left out where the page words it. What else it says (`Problem::more`: `busy`, `conflict`, `empty`, `retry` and the
like) goes beside those four and never stands in for one. The kernel knows nothing of HTTP: the server says which
status each kind answers with. A `Fault` answers the fixed 500, `about:blank` and `request failed`, with the method, the
path and the fault's class logged and nothing else. A POST a read-only process refused (`errors::READ_ONLY`) is
`/problems/read-only`, 409. A call to the AI that was never sent (`mm_assistant::refusals::NotSent`) keeps its own in
`routes/assistant.rs`: AI off is `/problems/ai-off`, 409, and a call over the day's limit `/problems/over-limit`, 402.

No refusal answers a 200: `ok` is only ever `true`, on what a route did. A result stays a 200, though it may say not all went: a
login that didn't work (`connect: false`), a group Undo that reversed some (`failed`), a move the worker has (`queued`, `waiting`),
marked rows some of which stayed (`rows_failed`) and a prefetch that gave way (`prefetched: false`). What means none of the kinds is
`about:blank`, titled by its status, through `problem::blank(status, detail)`: 410 for a plan expired, 413, 503 for too many
listeners, 504 for a summary still going, and each route's own worded 500. The perimeter's refusals answer the same
(`serve::answer`), and so does a path of the API no route takes (`answer::no_route`: 404, or 501 for a method the app has none
of). What isn't the API answers in text: the page's 404 when nothing is built, an asset's 404 and `no_route`'s 404
and 501 elsewhere. A mail body's frame (`body.html`) answers a failure as a document. The page reads a failure as an
`ApiError` (`web/src/lib/api/client.ts`): its `detail`, `type`, flags and the `problem` itself, and `refusalOf` says whether it is
the server's no, a 4xx.

In a webmail install (people mode) the front (`mm-server/src/front.rs`) answers every request first, and some paths
are its own, which no App's router takes. Three are the sign-in's, which no `routes/` module holds:

- `GET /auth/login[?next=/path]` begins a sign-in and sends the browser to the provider (302).
- `GET /auth/callback` is the provider's way back: it signs the person in, opens their App and sends the browser on
  (303) to `next` or `/`. A return it refuses answers a problem document whose `login` names where to sign in again.
- `POST /auth/logout` ends the session and sends the browser on to the provider's sign-out (303). It runs
  `perimeter::refuse_mutation` with the session's CSRF token first.

The others are the install's admin routes under `/api/admin/` (`routes/admin.rs`), answered only for a session whose
person the directory lists as an admin (403 for anyone else) and matched on their literal paths in `Admin::answer`
rather than with `.route(`:

- `GET /api/admin/people`: each person the directory lists, and the install's settings.
- `POST /api/admin/people/limit`, `POST /api/admin/ai-key`, `POST /api/admin/ai-key/clear` and
  `POST /api/admin/retention`: what a person may spend on AI in a day, the install's AI key, and how long a removed
  person's mail is kept. Each runs `perimeter::refuse_mutation` with the session's CSRF token first.

Any other method on these answers 405 with its `Allow`. Everything else goes to the App of the person the session
names, through `serve::answer_with` with that session's guard, so it reaches the same router, perimeter and handlers
as on a computer. With no live session, an `/api/` path or any method but GET and HEAD answers 401 with the `sign-in`
problem (`/problems/sign-in`, its `login` naming `/auth/login`), and a page's GET is sent to `/auth/login?next=` the
path it asked for. The front's routes are in the schema document like the rest, marked `x-front`: their answers are
held to it as every route's are (`schema_document.fault_in`), and the served suites' walks over the route table leave
them out (`tests/support/route_tables.py`). What they read of a request is asked of them as an App route's is
(`mm_server::asked`), so the names they read are held to the document where they are tested.

Consequence: to find a route, grep the literal path.
