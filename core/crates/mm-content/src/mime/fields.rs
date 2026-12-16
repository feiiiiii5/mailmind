//! What a sync stores of a message from its header fields, and the text a list shows of its body.
//!
//! Of a header given twice the first is read, its value as it came, folds and all, until something decodes it.

use mail_parser::HeaderForm;
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

use super::date;

/// Of the To and Cc text kept for search: a long list, not a forged one's whole length.
const RECIPIENTS_CHARS: usize = 20_000;
/// What `list_unsub` keeps of the headers it read.
const UNSUB_RAW_MAX: usize = 4000;
/// Of a body's text, what a sync keeps.
const BODY_CHARS: usize = 3000;

/// What a sync stores of one message's header fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    pub from_name: String,
    /// Lower-case.
    pub from_addr: String,
    pub subject: String,
    /// The Date as ISO 8601 with its zone (`2026-11-02T12:00:00+01:00`), a zone left out read as UTC; None when it
    /// doesn't read.
    pub date_iso: Option<String>,
    /// Its Unix time, or 0.
    pub ts: i64,
    /// The Date gave no zone: -0000, which RFC 5322 says knows none, or none at all. `date_iso` and `ts` read its
    /// wall-clock time as UTC; a reader that wants the moment places that time in a zone of its own.
    pub date_unzoned: bool,
    pub message_id: String,
    pub in_reply_to: String,
    /// References on one line.
    pub refs: String,
    /// Whether it says List-Unsubscribe or List-ID: the classifier's sign of a list.
    pub has_list_unsub: bool,
    /// What `list_unsub_stored` reads the way out back from.
    pub unsub_raw: String,
    /// `one-click`, `mailto`, `http-page` or `none`.
    pub unsub_method: &'static str,
    /// To and Cc, bare and lower-case, each once, in order.
    pub recipient_addrs: Vec<String>,
    /// To and Cc as the text search reads.
    pub recipients: String,
    /// What a sync read of the fields a message's identity is made of before it read a header byte that isn't UTF-8
    /// as windows-1252 (#21), where that differs from what it reads now. Mail stored then is known by it.
    pub read_before: Option<ReadBefore>,
}

/// The Message-ID, the From address and the Subject as a sync read them with each header byte that isn't UTF-8 as
/// U+FFFD, as every sync did before #21.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadBefore {
    pub message_id: String,
    /// Lower-case.
    pub from_addr: String,
    pub subject: String,
}

/// Bytes 0x80 to 0x9F as windows-1252 reads them, in WHATWG's table: the five it leaves unassigned read as the C1
/// control of their number, so no two bytes read as one character.
const WINDOWS_1252_C1: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2c6}', '\u{2030}',
    '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}',
    '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}',
    '\u{17e}', '\u{178}',
];

/// A byte as windows-1252 reads it.
fn windows_1252(byte: u8) -> char {
    match byte {
        0x80..=0x9f => WINDOWS_1252_C1[usize::from(byte - 0x80)],
        _ => char::from(byte),
    }
}

/// A header block's bytes as text: UTF-8 where they are UTF-8, as RFC 6532 writes them, and each byte that isn't as
/// windows-1252 reads it, as a browser reads Latin-1: what a mailer that sent 8-bit headers unlabelled meant. No two
/// such bytes read as one character, so two senders that differ only there stay two. U+FFFD for each would make
/// `caf\xe9@` and `caf\xea@` one address, and a rule naming one would name both.
pub(super) fn header_text(raw: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = std::str::from_utf8(raw) {
        return Cow::Borrowed(text);
    }
    let mut text = String::with_capacity(raw.len() * 2);
    for chunk in raw.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().copied().map(windows_1252));
    }
    Cow::Owned(text)
}

/// The header block's fields: each field's name lower-case, and its value after the colon with leading blanks gone
/// and its folds kept.
fn raw_fields(raw: &[u8]) -> Vec<(String, String)> {
    fields_of(&header_text(raw))
}

/// The header block's fields, from its text.
fn fields_of(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.trim_end_matches(['\r', '\n']).is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = out.last_mut() {
                value.push_str(line);
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim_end().to_ascii_lowercase(), value.trim_start_matches([' ', '\t']).to_owned()));
        }
    }
    for (_, value) in &mut out {
        let kept = value.trim_end_matches(['\r', '\n']).len();
        value.truncate(kept);
    }
    out
}

fn first<'f>(fields: &'f [(String, String)], name: &str) -> Option<&'f str> {
    fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

fn all<'f>(fields: &'f [(String, String)], name: &'f str) -> impl Iterator<Item = &'f str> {
    fields.iter().filter(move |(n, _)| n == name).map(|(_, v)| v.as_str())
}

static FOLD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\r?\n[ \t]+").expect("a pattern written in this crate compiles"));

/// A value as one line: each fold a single space.
fn unfold(value: &str) -> String {
    FOLD.replace_all(value, " ").into_owned()
}

/// Text without the white space at its ends: Unicode's, and the four information separators `\x1c` to `\x1f` too.
fn strip(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// A header's text with its encoded words decoded, line breaks as spaces.
fn dec(value: Option<&str>) -> String {
    let Some(value) = value.filter(|v| !v.is_empty()) else { return String::new() };
    let line = unfold(value);
    let text = if line.contains("=?") {
        let parsed = HeaderForm::Text.parse(line.as_bytes());
        parsed.value().as_text().map_or_else(|| line.clone(), str::to_owned)
    } else {
        line
    };
    strip(&text.replace(['\r', '\n'], " ")).to_owned()
}

/// The mailboxes a header's value names, as (name, address), groups' members among them.
fn addresses(value: &str) -> Vec<(String, String)> {
    let line = unfold(value);
    let parsed = HeaderForm::Addresses.parse(line.as_bytes());
    let value = parsed.value();
    let Some(list) = value.as_address() else { return Vec::new() };
    list.mailboxes()
        .map(|m| (m.name().unwrap_or_default().to_owned(), m.address().unwrap_or_default().to_owned()))
        .collect()
}

static URI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<([^>]+)>").expect("a pattern written in this crate compiles"));

/// The way out of a list the headers offer: its method, and the text it is read back from.
fn list_unsub(lu: &str, post: &str) -> (&'static str, String) {
    let lu = strip(lu);
    let lup: String = post.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    let uris: Vec<String> =
        URI.captures_iter(lu).map(|c| c[1].chars().filter(|ch| !ch.is_whitespace()).collect()).collect();
    let https = uris.iter().any(|u| u.to_lowercase().starts_with("https://"));
    let mailto = uris.iter().any(|u| u.to_lowercase().starts_with("mailto:"));
    let method = if https && lup == "list-unsubscribe=one-click" {
        "one-click"
    } else if mailto {
        "mailto"
    } else if https {
        "http-page"
    } else {
        "none"
    };
    let mut raw = lu.to_owned();
    if !lup.is_empty() {
        raw.push_str(" | POST:");
        raw.push_str(&lup);
    }
    (method, raw.chars().take(UNSUB_RAW_MAX).collect())
}

/// The fields of an identity as a sync read them before #21, from a header block that isn't UTF-8: each byte that
/// isn't as U+FFFD. None where they read the same now.
fn read_before(raw: &[u8], now: &ReadBefore) -> Option<ReadBefore> {
    if std::str::from_utf8(raw).is_ok() {
        return None;
    }
    let fields = fields_of(&String::from_utf8_lossy(raw));
    let get = |name: &str| first(&fields, name);
    let (_, addr) = get("from").map(|from| addresses(from).into_iter().next().unwrap_or_default()).unwrap_or_default();
    let before = ReadBefore {
        message_id: strip(get("message-id").unwrap_or_default()).to_owned(),
        from_addr: addr.to_lowercase(),
        subject: dec(get("subject")),
    };
    (before != *now).then_some(before)
}

/// The fields a sync stores, from a header fetch's bytes.
pub fn fields(raw: &[u8]) -> Fields {
    let fields = raw_fields(raw);
    let get = |name: &str| first(&fields, name);
    let (name, addr) =
        get("from").map(|from| addresses(from).into_iter().next().unwrap_or_default()).unwrap_or_default();
    let now = ReadBefore {
        message_id: strip(get("message-id").unwrap_or_default()).to_owned(),
        from_addr: addr.to_lowercase(),
        subject: dec(get("subject")),
    };
    let read_before = read_before(raw, &now);
    let (date_iso, ts, date_unzoned) = date::dated(get("date").unwrap_or_default())
        .map_or((None, 0, false), |(iso, ts, zoned)| (Some(iso), ts, !zoned));
    let (unsub_method, unsub_raw) = list_unsub(&dec(get("list-unsubscribe")), &dec(get("list-unsubscribe-post")));
    let mut recipient_addrs: Vec<String> = ["to", "cc"]
        .into_iter()
        .flat_map(|field| all(&fields, field).flat_map(addresses).collect::<Vec<_>>())
        .map(|(_, a)| a.trim_matches(['.', '\'']).to_lowercase())
        .filter(|a| a.contains('@'))
        .collect();
    recipient_addrs.sort();
    recipient_addrs.dedup();
    let recipients = format!("{} {}", dec(get("to")), dec(get("cc")));
    Fields {
        from_name: strip(&name.replace(['\r', '\n'], " ")).to_owned(),
        from_addr: now.from_addr,
        subject: now.subject,
        date_iso,
        ts,
        date_unzoned,
        message_id: now.message_id,
        in_reply_to: strip(get("in-reply-to").unwrap_or_default()).to_owned(),
        refs: strip(&get("references").unwrap_or_default().replace('\n', " ")).to_owned(),
        has_list_unsub: get("list-unsubscribe").is_some_and(|v| !v.is_empty())
            || get("list-id").is_some_and(|v| !v.is_empty()),
        unsub_raw,
        unsub_method,
        recipient_addrs,
        recipients: strip(&recipients).chars().take(RECIPIENTS_CHARS).collect(),
        read_before,
    }
}

/// The elements whose contents the reader doesn't show: a `<noembed>`'s and `<noframes>`'s are for a browser that
/// shows no embed or frame. A `<noscript>`'s it does, as the mail frame runs no script.
static NONCONTENT: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    ["script", "style", "head", "title", "noembed", "noframes"]
        .iter()
        .map(|tag| {
            Regex::new(&format!(r"(?is)<{tag}\b[^>]*>.*?</{tag}\s*>"))
                .expect("a pattern written in this crate compiles")
        })
        .collect()
});
/// What an opening cut off part way leaves unfinished at its end, once every finished block and comment is gone: a
/// script, style, title, noembed or noframes block, a comment, or a tag. None of it is text. A head left open is not:
/// its end tag may be left out, so what follows it can be the body; nor a noscript, whose text the reader shows.
static UNFINISHED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)(<(script|style|title|noembed|noframes)\b|<!--|<[a-z/!][^>]*\z).*\z")
        .expect("a pattern written in this crate compiles")
});
pub(super) static COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<!--.*?-->").expect("a pattern written in this crate compiles"));
pub(super) static TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<[^>]+>").expect("a pattern written in this crate compiles"));
static ENTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"&(#[0-9]+|#[xX][0-9a-fA-F]+|[A-Za-z]+);").expect("a pattern written in this crate compiles")
});
static BLANKS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("[ \t\u{a0}]+").expect("a pattern written in this crate compiles"));
static PARAGRAPHS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n\s*\n+").expect("a pattern written in this crate compiles"));

/// The common named entities and every numbered one; any other stays as written.
pub(super) fn unescape(text: &str) -> String {
    ENTITY
        .replace_all(text, |c: &regex::Captures<'_>| {
            let name = &c[1];
            let found = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(decimal) = name.strip_prefix('#') {
                decimal.parse().ok().and_then(char::from_u32)
            } else {
                match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    "zwnj" => Some('\u{200c}'),
                    "zwj" => Some('\u{200d}'),
                    "shy" => Some('\u{ad}'),
                    "hellip" => Some('\u{2026}'),
                    "mdash" => Some('\u{2014}'),
                    "ndash" => Some('\u{2013}'),
                    "rsquo" => Some('\u{2019}'),
                    "lsquo" => Some('\u{2018}'),
                    "rdquo" => Some('\u{201d}'),
                    "ldquo" => Some('\u{201c}'),
                    "copy" => Some('\u{a9}'),
                    "reg" => Some('\u{ae}'),
                    _ => None,
                }
            };
            found.map_or_else(|| c[0].to_owned(), String::from)
        })
        .into_owned()
}

/// Invisible preheader padding: zero-width spaces and joiners, the word joiner, the BOM, the combining grapheme
/// joiner, the soft hyphen and the bidi marks.
pub(super) fn visible(c: char) -> bool {
    !matches!(
        c,
        '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}' | '\u{feff}' | '\u{34f}' | '\u{ad}' | '\u{200e}' | '\u{200f}'
    )
}

/// The text a list shows of a message and the AI reads: its first plain text, or its HTML's text, with invisible
/// padding gone, blanks and blank lines collapsed, at most `BODY_CHARS`.
pub fn text_body(raw: &[u8]) -> String {
    let parsed = super::parse(raw);
    let body = match (parsed.text, parsed.html) {
        (Some(text), _) => text.into_owned(),
        (None, Some(html)) => {
            let mut h = html.into_owned();
            for block in NONCONTENT.iter() {
                h = block.replace_all(&h, " ").into_owned();
            }
            let h = COMMENT.replace_all(&h, " ");
            let h = UNFINISHED.replace(&h, " ");
            unescape(&TAG.replace_all(&h, " "))
        }
        (None, None) => String::new(),
    };
    tidied(&body).chars().take(BODY_CHARS).collect()
}

/// `text` as someone reads it: its lines ended alike, invisible padding gone, blanks and blank lines collapsed.
pub fn tidied(text: &str) -> String {
    let text: String = text.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| visible(*c)).collect();
    let text = BLANKS.replace_all(&text, " ");
    PARAGRAPHS.replace_all(strip(&text), "\n\n").into_owned()
}

/// Whether a message carries a calendar invite: a text/calendar or application/ics part, or an .ics file.
pub fn has_invite(raw: &[u8]) -> bool {
    super::parse(raw).attachments.iter().any(|a| {
        a.content_type == "text/calendar"
            || a.content_type == "application/ics"
            || a.filename.to_lowercase().ends_with(".ics")
    })
}
