//! One message of a client's, read and answered: JSON-RPC 2.0 as the Model Context Protocol uses it over Streamable
//! HTTP, with no stream and no session, so each request is answered whole and nothing is kept between two.
//!
//! Two eras are served at once, as the specification lets one endpoint serve them. A request of 2026-07-28 says its
//! version, and what its client can do, in its own `_meta`, and repeats its version, its method and its tool's name in
//! headers, which must agree. A client of 2025-11-25 or 2025-06-18 opens with `initialize`, and then names the version
//! in a header alone. The one before those made a server take several messages at once, and isn't served.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use mm_kernel::errors::Failure;
use mm_kernel::log::{self, Field};
use serde_json::{Map, Value, json};

use crate::consumers::Consumer;
use crate::ports::CallTrail;
use crate::tools::{self, Tools};

const TAG: &str = "mcp";
/// The stateless version.
pub const MODERN: &str = "2026-07-28";
/// Those that open with a handshake, the newest first.
pub const LEGACY: [&str; 2] = ["2025-11-25", "2025-06-18"];
/// How long a client may keep the list of tools, and what the server says of itself: an hour.
const KEPT_MS: i64 = 3_600_000;

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const META_SERVER: &str = "io.modelcontextprotocol/serverInfo";

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const HEADER_MISMATCH: i64 = -32020;
const UNSUPPORTED_VERSION: i64 = -32022;

/// The headers of a request the protocol reads, None for one it doesn't carry.
#[derive(Clone, Copy, Debug, Default)]
pub struct Headers<'a> {
    /// `MCP-Protocol-Version`.
    pub version: Option<&'a str>,
    /// `Mcp-Method`.
    pub method: Option<&'a str>,
    /// `Mcp-Name`.
    pub name: Option<&'a str>,
}

/// What a request is answered: an HTTP status, and a JSON-RPC message unless it asked for none.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Option<Value>,
}

/// What stands in the way of a request: its HTTP status, its JSON-RPC error, and what else the error says.
struct Wrong {
    status: u16,
    code: i64,
    said: String,
    data: Option<Value>,
}

fn wrong(status: u16, code: i64, said: impl Into<String>) -> Wrong {
    Wrong { status, code, said: said.into(), data: None }
}

fn unsupported(requested: Option<&str>) -> Wrong {
    let supported: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
    // Only what reads as a version is said back.
    let requested =
        requested.filter(|v| v.len() <= 32 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)));
    Wrong {
        status: 400,
        code: UNSUPPORTED_VERSION,
        said: "Unsupported protocol version".to_owned(),
        data: Some(json!({"supported": supported, "requested": requested})),
    }
}

/// Which of the two a request speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Era {
    Modern,
    Legacy,
}

/// A header's value, undone where a client encoded it (`=?base64?…?=`).
fn plain(value: &str) -> Option<String> {
    match value.strip_prefix("=?base64?").and_then(|rest| rest.strip_suffix("?=")) {
        Some(encoded) => String::from_utf8(STANDARD.decode(encoded).ok()?).ok(),
        None => Some(value.to_owned()),
    }
}

fn era(headers: Headers<'_>, method: &str, params: &Map<String, Value>) -> Result<Era, Wrong> {
    let meta = params.get("_meta").and_then(Value::as_object);
    let Some(version) = meta.and_then(|meta| meta.get(META_VERSION)) else {
        return match headers.version {
            // The handshake names its version in its params, and comes before any header does.
            _ if method == "initialize" => Ok(Era::Legacy),
            Some(MODERN) => Err(wrong(400, INVALID_PARAMS, format!("_meta must hold {META_VERSION}"))),
            Some(version) if LEGACY.contains(&version) => Ok(Era::Legacy),
            other => Err(unsupported(other)),
        };
    };
    let version = version.as_str().ok_or_else(|| wrong(400, INVALID_PARAMS, format!("{META_VERSION} must be text")))?;
    if headers.version != Some(version) {
        return Err(wrong(400, HEADER_MISMATCH, "MCP-Protocol-Version must be the version _meta holds"));
    }
    if LEGACY.contains(&version) {
        return Ok(Era::Legacy);
    }
    if version != MODERN {
        return Err(unsupported(Some(version)));
    }
    if !meta.and_then(|meta| meta.get(META_CAPABILITIES)).is_some_and(Value::is_object) {
        return Err(wrong(400, INVALID_PARAMS, format!("_meta must hold {META_CAPABILITIES}")));
    }
    if headers.method.and_then(plain).as_deref() != Some(method) {
        return Err(wrong(400, HEADER_MISMATCH, "Mcp-Method must be the request's method"));
    }
    if method == "tools/call" {
        let name = headers.name.and_then(plain);
        if name.is_none() || name.as_deref() != params.get("name").and_then(Value::as_str) {
            return Err(wrong(400, HEADER_MISMATCH, "Mcp-Name must be the tool's name"));
        }
    }
    Ok(Era::Modern)
}

/// MailMind as an MCP server.
#[derive(Debug)]
pub struct Protocol {
    tools: Tools,
    trail: Arc<dyn CallTrail>,
    version: &'static str,
}

impl Protocol {
    /// `version` is MailMind's own, as it names itself to a client.
    pub fn new(tools: Tools, trail: Arc<dyn CallTrail>, version: &'static str) -> Protocol {
        Protocol { tools, trail, version }
    }

    /// Answer the message `body` holds, from `consumer`.
    pub fn answer(&self, consumer: &Consumer, headers: Headers<'_>, body: &[u8]) -> Reply {
        let error = |id: Value, wrong: Wrong| {
            let mut error = json!({"code": wrong.code, "message": wrong.said});
            if let Some(data) = wrong.data {
                error["data"] = data;
            }
            Reply { status: wrong.status, body: Some(json!({"jsonrpc": "2.0", "id": id, "error": error})) }
        };
        let Ok(message) = serde_json::from_slice::<Value>(body) else {
            return error(Value::Null, wrong(400, PARSE_ERROR, "the body isn't JSON"));
        };
        let not_one = || wrong(400, INVALID_REQUEST, "the body must be one JSON-RPC request or notification");
        let (Some("2.0"), Some(method)) =
            (message.get("jsonrpc").and_then(Value::as_str), message.get("method").and_then(Value::as_str))
        else {
            return error(Value::Null, not_one());
        };
        let id = match message.get("id") {
            // A notification: nothing a client tells changes anything here.
            None => return Reply { status: 202, body: None },
            Some(id) if id.is_string() || id.is_i64() || id.is_u64() => id.clone(),
            Some(_) => return error(Value::Null, not_one()),
        };
        let none = Map::new();
        let params = match message.get("params") {
            None => &none,
            Some(Value::Object(params)) => params,
            Some(_) => return error(id, wrong(400, INVALID_PARAMS, "params must be an object")),
        };
        match era(headers, method, params).and_then(|era| self.result(consumer, era, method, params)) {
            Ok(result) => Reply { status: 200, body: Some(json!({"jsonrpc": "2.0", "id": id, "result": result})) },
            Err(wrong) => error(id, wrong),
        }
    }

    fn itself(&self) -> Value {
        json!({"name": "mailmind", "title": "MailMind", "version": self.version})
    }

    fn result(&self, consumer: &Consumer, era: Era, method: &str, params: &Map<String, Value>) -> Result<Value, Wrong> {
        let mut result = match (era, method) {
            (Era::Legacy, "initialize") => {
                let asked = params.get("protocolVersion").and_then(Value::as_str);
                let version = LEGACY.into_iter().find(|version| asked == Some(version)).unwrap_or(LEGACY[0]);
                json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": self.itself(),
                       "instructions": tools::INSTRUCTIONS})
            }
            (Era::Legacy, "ping") => json!({}),
            (Era::Modern, "server/discover") => {
                let versions: Vec<&str> = std::iter::once(MODERN).chain(LEGACY).collect();
                json!({"supportedVersions": versions, "capabilities": {"tools": {}},
                       "instructions": tools::INSTRUCTIONS, "ttlMs": KEPT_MS, "cacheScope": "private",
                       "_meta": {META_SERVER: self.itself()}})
            }
            (_, "tools/list") => {
                let mut listed = json!({"tools": tools::listed()});
                if era == Era::Modern {
                    listed["ttlMs"] = json!(KEPT_MS);
                    listed["cacheScope"] = json!("private");
                }
                listed
            }
            (_, "tools/call") => self.called(consumer, params)?,
            _ => {
                let status = if era == Era::Modern { 404 } else { 200 };
                return Err(wrong(status, METHOD_NOT_FOUND, "Method not found"));
            }
        };
        if era == Era::Modern {
            result["resultType"] = json!("complete");
        }
        Ok(result)
    }

    /// A tool called. It is recorded before it reads anything, so nothing is read that no record says was; and what it
    /// can't do is its result, in words for whoever asked, since the request itself was sound.
    fn called(&self, consumer: &Consumer, params: &Map<String, Value>) -> Result<Value, Wrong> {
        let tool = params.get("name").and_then(Value::as_str).and_then(tools::named);
        let tool = tool.ok_or_else(|| wrong(200, INVALID_PARAMS, "Unknown tool"))?;
        let none = Map::new();
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => &none,
            Some(Value::Object(arguments)) => arguments,
            Some(_) => return Err(wrong(200, INVALID_PARAMS, "arguments must be an object")),
        };
        let answered = self
            .trail
            .called(&consumer.id, tool.name)
            .map_err(Failure::from)
            .and_then(|()| self.tools.call(consumer, tool, arguments));
        Ok(match answered {
            Ok(answer) => json!({"content": [{"type": "text", "text": answer.to_string()}],
                                 "structuredContent": answer, "isError": false}),
            Err(failure) => {
                let said = match failure {
                    Failure::Problem(problem) => problem.said,
                    Failure::Fault(fault) => {
                        log::error(TAG, "%(what)s failed", &[(Field::What, tool.name)], Some(fault.class));
                        "MailMind couldn't do that: its log says what went wrong".to_owned()
                    }
                };
                json!({"content": [{"type": "text", "text": said}], "isError": true})
            }
        })
    }
}
