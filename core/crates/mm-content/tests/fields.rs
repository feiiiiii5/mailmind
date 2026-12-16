//! A message's header fields as a sync stores them, and the text a list shows of its body.

use mm_content::mime::{fields, has_invite, text_body, text_ends_in, tidied};

const HEADERS: &[u8] = b"From: =?utf-8?q?Ad=C3=A1?= Lovelace <Ada@Example.TEST>\r\n\
To: Bea <bea@example.test>, \"Cy, Esq.\" <CY@example.test>\r\n\
Cc: team: dee@example.test, 'eve@example.test'.;\r\n\
Subject: =?utf-8?q?Caf=C3=A9?=\r\n\
\x20 plans\r\n\
Date: Mon, 2 Nov 2026 09:30:00 +0100\r\n\
Message-ID:  <m-1@example.test> \r\n\
In-Reply-To: <m-0@example.test>\r\n\
References: <a@example.test>\r\n <m-0@example.test>\r\n\
List-Unsubscribe: <mailto:leave@example.test?subject=bye>,\r\n <https://example.test/u?x=1>\r\n\
List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n\
Subject: the second one is never read\r\n\
\r\n";

#[test]
fn the_fields_a_sync_stores_are_read_from_the_header_block() {
    let f = fields(HEADERS);
    assert_eq!(f.from_name, "Ad\u{e1} Lovelace");
    assert_eq!(f.from_addr, "ada@example.test");
    assert_eq!(f.subject, "Caf\u{e9} plans");
    assert_eq!(f.date_iso.as_deref(), Some("2026-11-02T09:30:00+01:00"));
    assert_eq!(f.ts, 1_793_608_200);
    assert_eq!(f.message_id, "<m-1@example.test>");
    assert_eq!(f.in_reply_to, "<m-0@example.test>");
    assert_eq!(f.refs, "<a@example.test>\r  <m-0@example.test>");
    assert!(f.has_list_unsub);
    assert_eq!(f.unsub_method, "one-click");
    assert_eq!(
        f.unsub_raw,
        "<mailto:leave@example.test?subject=bye>, <https://example.test/u?x=1> | POST:list-unsubscribe=one-click"
    );
    assert_eq!(f.recipient_addrs, ["bea@example.test", "cy@example.test", "dee@example.test", "eve@example.test"]);
    assert_eq!(
        f.recipients,
        "Bea <bea@example.test>, \"Cy, Esq.\" <CY@example.test> team: dee@example.test, 'eve@example.test'.;"
    );
}

#[test]
fn an_8_bit_header_byte_that_isnt_utf8_reads_as_windows_1252() {
    // A mailer that sends Latin-1 headers unlabelled: each byte read as a browser reads Latin-1, the C1 range as
    // windows-1252's euro sign and quotes, beside what is UTF-8 in the same block.
    let f = fields(
        b"From: Caf\xe9 \x80 =?utf-8?q?Ad=C3=A1?= <Caf\xc9@example.test>\r\nTo: L\xe9a <l\xe9a@example.test>\r\n\
Subject: Ma\xf1ana, d\xc3\xa9j\xc3\xa0 vu\r\n\r\n",
    );
    assert_eq!(f.from_name, "Caf\u{e9} \u{20ac} Ad\u{e1}");
    assert_eq!(f.from_addr, "caf\u{e9}@example.test");
    assert_eq!(f.subject, "Ma\u{f1}ana, d\u{e9}j\u{e0} vu");
    assert_eq!(f.recipient_addrs, ["l\u{e9}a@example.test"]);
}

#[test]
fn what_a_sync_read_before_8_bit_bytes_read_as_windows_1252_is_kept_beside() {
    // The identity's fields as every sync read them before #21, each such byte U+FFFD, so mail stored then is known.
    let f = fields(b"From: <caf\xe9@example.test>\r\nSubject: Ma\xf1ana\r\nMessage-ID: <a\xe9@example.test>\r\n\r\n");
    let before = f.read_before.unwrap();
    assert_eq!(before.from_addr, "caf\u{fffd}@example.test");
    assert_eq!(before.subject, "Ma\u{fffd}ana");
    assert_eq!(before.message_id, "<a\u{fffd}@example.test>");
    // An 8-bit byte only in a field an identity isn't made of, or a block that is UTF-8, reads as it did.
    assert_eq!(fields(b"From: <cafe@example.test>\r\nTo: L\xe9a <lea@example.test>\r\n\r\n").read_before, None);
    assert_eq!(fields("From: <caf\u{e9}@example.test>\r\n\r\n".as_bytes()).read_before, None);
}

#[test]
fn senders_that_differ_only_in_a_byte_that_isnt_utf8_stay_two() {
    // U+FFFD for each such byte would make them one address, and a rule naming one would name both. Only a capital
    // and its small letter read as one, as every address is lower-cased: the 34 capitals among the 128 bytes are
    // windows-1252's \u{160}, \u{152}, \u{17d} and \u{178}, and Latin-1's \u{c0} to \u{de} but \u{d7}.
    let from = |byte: u8| fields(&[b"From: <caf".as_slice(), &[byte], b"@example.test>\r\n\r\n"].concat()).from_addr;
    let read: Vec<String> = (0x80..=0xff).map(from).collect();
    assert!(read.iter().all(|addr| addr.starts_with("caf") && !addr.contains('\u{fffd}')), "{read:?}");
    let mut distinct = read.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 128 - 34, "{read:?}");
    assert_eq!(from(0xe9), "caf\u{e9}@example.test");
    assert_eq!(from(0xea), "caf\u{ea}@example.test");
    assert_eq!(from(0x81), "caf\u{81}@example.test");
}

#[test]
fn what_is_missing_or_wont_read_is_empty() {
    let f = fields(b"Subject: hello\r\nDate: not a date\r\nList-ID: <news.example.test>\r\n\r\n");
    assert_eq!((f.from_name.as_str(), f.from_addr.as_str(), f.subject.as_str()), ("", "", "hello"));
    assert_eq!((f.date_iso, f.ts), (None, 0));
    assert!(f.has_list_unsub);
    assert_eq!((f.unsub_method, f.unsub_raw.as_str()), ("none", ""));
    // -0000 knows no zone, and neither does a date with none: read as UTC, and said to be so, for a reader that
    // wants the moment (expiry) to place it in a zone of its own. +0000 is UTC, known.
    let unzoned = fields(b"Date: Mon, 2 Nov 2026 09:30:00 -0000\r\n\r\n");
    assert_eq!((unzoned.date_iso.as_deref(), unzoned.date_unzoned), (Some("2026-11-02T09:30:00+00:00"), true));
    assert!(fields(b"Date: Mon, 2 Nov 2026 09:30:00\r\n\r\n").date_unzoned);
    assert!(!fields(b"Date: Mon, 2 Nov 2026 09:30:00 +0000\r\n\r\n").date_unzoned);
    assert!(!fields(b"Date: Mon, 2 Nov 2026 09:30:00 GMT\r\n\r\n").date_unzoned);
    assert!(!fields(b"Date: not a date\r\n\r\n").date_unzoned);
}

#[test]
fn a_bare_https_link_is_a_page_and_a_mailto_wins_over_it() {
    let page = fields(b"List-Unsubscribe: <https://example.test/u>\r\n\r\n");
    assert_eq!(page.unsub_method, "http-page");
    let mail = fields(b"List-Unsubscribe: <https://example.test/u>, <mailto:u@example.test>\r\n\r\n");
    assert_eq!(mail.unsub_method, "mailto");
}

#[test]
fn a_bodys_text_is_its_plain_part_or_its_htmls_text_collapsed() {
    let plain = b"Content-Type: text/plain\r\n\r\nHello   there\xe2\x80\x8b\r\n\r\n\r\n\r\nBye\r\n";
    assert_eq!(text_body(plain), "Hello there\n\nBye");
    let html = b"Content-Type: text/html\r\n\r\n<html><head><title>T</title><style>p{}</style></head>\
<body><!-- hidden --><p>Fish &amp; chips&nbsp;today</p></body></html>\r\n";
    assert_eq!(text_body(html), "Fish & chips today");
}

#[test]
fn a_bodys_text_keeps_what_a_noscript_holds_as_the_reader_shows_it() {
    let html = b"Content-Type: text/html\r\n\r\n<p>Your order</p><noscript><p>has shipped</p></noscript>\
<script>track()</script>\r\n";
    assert_eq!(text_body(html), "Your order has shipped");
}

#[test]
fn a_bodys_text_leaves_out_what_a_noembed_or_noframes_holds_as_the_reader_hides_it() {
    let html = b"Content-Type: text/html\r\n\r\n<p>Your order</p><noembed>No plugin</noembed>\
<noframes>No frames</noframes><p>has shipped</p>\r\n";
    assert_eq!(text_body(html), "Your order has shipped");
}

#[test]
fn an_invite_is_a_calendar_part_or_an_ics_file() {
    let invite = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n\
--b\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n--b--\r\n";
    assert!(has_invite(invite));
    assert!(!has_invite(b"Content-Type: text/plain\r\n\r\nhi\r\n"));
}

#[test]
fn the_opening_of_a_message_cut_off_part_way_keeps_the_text_it_reached() {
    // A sync reads a message's first 64 KiB: the text comes first, and an attachment after it is cut off.
    let mut cut = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n\
See the plans attached.\r\n--b\r\nContent-Type: application/pdf; name=plans.pdf\r\n\
Content-Transfer-Encoding: base64\r\n\r\n"
        .to_vec();
    cut.extend(b"JVBERi0xLjQK".repeat(200));
    assert_eq!(text_body(&cut), "See the plans attached.");
    // A text longer than the opening is kept as far as it got, even part way through a word, and through base64.
    let long = format!("Content-Type: text/plain\r\n\r\nDear Ada, {}", "the minutes go on ".repeat(400));
    assert!(text_body(&long.as_bytes()[..2000]).starts_with("Dear Ada, the minutes go on"));
    let encoded = b"Content-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\
Content-Transfer-Encoding: base64\r\n\r\nRGVhciBBZGEsIHRoZSBtaW51dGVzIGdvIG9u\r\nIHRoZSBtaW51dGVzIGdvIG9u";
    assert!(text_body(&encoded[..encoded.len() - 3]).starts_with("Dear Ada, the minutes go on"));
}

#[test]
fn an_html_opening_cut_off_inside_a_style_a_comment_or_a_tag_keeps_none_of_it_as_text() {
    let head = "Content-Type: text/html\r\n\r\n<html><head><title>T</title>";
    // Cut off in its style: no text reached, and none of the style read as text.
    let styled = format!("{head}<style>td {{ color: #333; font-family: Arial; }}\r\n.cta {{ padding: 4px; }}");
    assert_eq!(text_body(styled.as_bytes()), "");
    // In a comment, and in a script.
    let commented = format!("{head}</head><body><p>Fish today</p><!-- tracking: open pixel follows");
    assert_eq!(text_body(commented.as_bytes()), "Fish today");
    let scripted = format!("{head}</head><body><p>Fish today</p><script>var seen = 1;");
    assert_eq!(text_body(scripted.as_bytes()), "Fish today");
    // In a tag, its name and attributes are no text either.
    let tagged = format!("{head}</head><body><p>Fish today</p><td style=\"color: red; font-family");
    assert_eq!(text_body(tagged.as_bytes()), "Fish today");
    // In a noembed or noframes, which the reader hides, none of it; in a noscript, which it shows, what it reached.
    let noembed = format!("{head}</head><body><p>Fish today</p><noembed>No plugin, so read");
    assert_eq!(text_body(noembed.as_bytes()), "Fish today");
    let noframes = format!("{head}</head><body><p>Fish today</p><noframes>No frames, so read");
    assert_eq!(text_body(noframes.as_bytes()), "Fish today");
    let noscript = format!("{head}</head><body><p>Fish today</p><noscript><p>and chips");
    assert_eq!(text_body(noscript.as_bytes()), "Fish today and chips");
    // A head whose end tag is left out still leaves the body's text, and a lone < in the text stays.
    let open_head = "Content-Type: text/html\r\n\r\n<html><head><meta charset=utf-8><body><p>Fish &lt; chips, 3 < 4";
    assert_eq!(text_body(open_head.as_bytes()), "Fish < chips, 3 < 4");
}

#[test]
fn an_opening_cut_off_holds_all_its_text_only_where_a_part_follows_the_texts() {
    // The text, then a file the cut fell in: all of the text is there.
    let attached = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n\
See the plans attached.\r\n--b\r\nContent-Type: application/pdf; name=plans.pdf\r\n\
Content-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK";
    assert!(text_ends_in(attached));
    // A plain text, then the HTML it stands beside, cut off: the plain text, which is what is read, is all there.
    let alternative = b"Content-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n\
Fish today.\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>Fish";
    assert!(text_ends_in(alternative));
    // Cut off in the text's own part: in a message of one part, in the last part, or in HTML whose plain text comes
    // after it, more may follow.
    assert!(!text_ends_in(b"Content-Type: text/html\r\n\r\n<html><body><table><tr><td>Story 0: the town"));
    assert!(!text_ends_in(b"Content-Type: text/plain\r\n\r\nDear Ada, the minutes go on"));
    let last = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: image/png; name=logo.png\r\n\
\r\niVBORw0K\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>Fish today, and";
    assert!(!text_ends_in(last));
    // A file named text/plain is no text: the HTML before it is all there.
    let named = b"Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n\
<p>Fish today.</p>\r\n--b\r\nContent-Type: text/plain; name=notes.txt\r\n\
Content-Disposition: attachment\r\n\r\nNotes go";
    assert!(text_ends_in(named));
}

#[test]
fn a_tidied_text_is_whole_with_its_padding_and_blanks_gone() {
    assert_eq!(tidied("  One\u{200b}\u{ad}  two\r\n\r\n\r\n\r\nthree\r"), "One two\n\nthree");
    assert_eq!(tidied(&"word ".repeat(2000)).len(), 9999);
}
