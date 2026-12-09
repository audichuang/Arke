//! The subject of an email saved as an `.eml` file (RFC 5322), for the Details view's Subject
//! column (#495), as File Explorer shows it. Only the header, at the start of the file, is read.
//!
//! The `Subject` field may be folded over several lines and made of RFC 2047 encoded words
//! (`=?UTF-8?B?...?=`, `=?big5?Q?...?=`). Adjacent encoded words in one charset are joined before
//! decoding, since mailers split a character's bytes between them. Raw 8-bit text is read in the
//! charset the message's `Content-Type` names, else as UTF-8.

use base64::Engine as _;
use encoding_rs::Encoding;

/// How much of the file is read: the header comes first and is rarely longer.
pub const HEAD_LEN: u64 = 64 * 1024;

/// The message's subject, on one line and trimmed; `None` without one. `head` is the start of the
/// file ([`HEAD_LEN`] bytes is enough).
#[must_use]
pub fn subject(head: &[u8]) -> Option<String> {
    let fields = header_fields(head);
    let raw = fields
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(b"subject"))?
        .1
        .as_slice();
    let fallback = fields
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(b"content-type"))
        .and_then(|(_, value)| charset_param(value))
        .unwrap_or(encoding_rs::UTF_8);
    let text = decode_words(raw, fallback);
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// The header's fields (name, unfolded value), up to the blank line that ends it.
fn header_fields(head: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut fields: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for line in head.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if matches!(line[0], b' ' | b'\t') {
            if let Some((_, value)) = fields.last_mut() {
                value.extend_from_slice(line);
            }
            continue;
        }
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            continue;
        };
        let value = line[colon + 1..].trim_ascii_start();
        fields.push((line[..colon].trim_ascii().to_vec(), value.to_vec()));
    }
    fields
}

/// The `charset=` of a `Content-Type` value, if it names one `encoding_rs` knows.
fn charset_param(value: &[u8]) -> Option<&'static Encoding> {
    let text = String::from_utf8_lossy(value);
    text.split(';').skip(1).find_map(|param| {
        let (key, val) = param.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("charset")
            .then(|| encoding_for(val.trim().trim_matches('"').as_bytes()))
            .flatten()
    })
}

/// The encoding a charset label names: the WHATWG labels, plus Microsoft's code page names that
/// Outlook and Windows mailers write (`MS950` is Big5, Taiwan's default).
fn encoding_for(label: &[u8]) -> Option<&'static Encoding> {
    Encoding::for_label(label).or_else(|| {
        let label = String::from_utf8_lossy(label).trim().to_ascii_lowercase();
        match label.as_str() {
            "ms950" | "cp950" | "x-windows-950" | "windows-950" => Some(encoding_rs::BIG5),
            "ms936" | "cp936" | "windows-936" => Some(encoding_rs::GBK),
            "cp949" | "ms949" | "windows-949" => Some(encoding_rs::EUC_KR),
            _ => None,
        }
    })
}

/// One piece of a field value: an encoded word's bytes in its charset, or raw text.
enum Piece<'a> {
    Encoded(&'static Encoding, Vec<u8>),
    Raw(&'a [u8]),
}

/// A field value with its encoded words decoded.
fn decode_words(raw: &[u8], fallback: &'static Encoding) -> String {
    let mut pieces: Vec<Piece<'_>> = Vec::new();
    let mut rest = raw;
    while !rest.is_empty() {
        if let Some((encoding, bytes, len)) = encoded_word(rest) {
            // Whitespace between two encoded words isn't part of the text (RFC 2047 6.2).
            if let Some(Piece::Raw(gap)) = pieces.last()
                && gap.iter().all(u8::is_ascii_whitespace)
                && matches!(pieces.iter().rev().nth(1), Some(Piece::Encoded(..)))
            {
                pieces.pop();
            }
            match pieces.last_mut() {
                Some(Piece::Encoded(last, joined)) if *last == encoding => {
                    joined.extend_from_slice(&bytes);
                }
                _ => pieces.push(Piece::Encoded(encoding, bytes)),
            }
            rest = &rest[len..];
            continue;
        }
        // Raw text up to the next possible encoded word.
        let next = rest[1..]
            .windows(2)
            .position(|w| w == b"=?")
            .map_or(rest.len(), |at| at + 1);
        pieces.push(Piece::Raw(&rest[..next]));
        rest = &rest[next..];
    }
    let mut text = String::new();
    for piece in pieces {
        match piece {
            Piece::Encoded(encoding, bytes) => text.push_str(&encoding.decode(&bytes).0),
            Piece::Raw(bytes) => match std::str::from_utf8(bytes) {
                Ok(utf8) => text.push_str(utf8),
                Err(_) => text.push_str(&fallback.decode(bytes).0),
            },
        }
    }
    text
}

/// An encoded word at the start of `text`: its charset, decoded bytes and length in `text`.
fn encoded_word(text: &[u8]) -> Option<(&'static Encoding, Vec<u8>, usize)> {
    let body = text.strip_prefix(b"=?")?;
    let q1 = body.iter().position(|&b| b == b'?')?;
    let charset = &body[..q1];
    // RFC 2231 adds a language: `utf-8*en`.
    let charset = charset.split(|&b| b == b'*').next().unwrap_or(charset);
    let encoding = encoding_for(charset)?;
    let after = &body[q1 + 1..];
    let (&kind, after) = after.split_first()?;
    let after = after.strip_prefix(b"?")?;
    let end = after.windows(2).position(|w| w == b"?=")?;
    let payload = &after[..end];
    let bytes = match kind.to_ascii_uppercase() {
        b'B' => base64::engine::general_purpose::STANDARD
            .decode(payload)
            .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(payload))
            .ok()?,
        b'Q' => q_decode(payload),
        _ => return None,
    };
    Some((encoding, bytes, 2 + q1 + 1 + 2 + end + 2))
}

/// RFC 2047's Q encoding: `_` is a space, `=XX` a byte.
fn q_decode(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len());
    let mut i = 0;
    while i < payload.len() {
        match payload[i] {
            b'_' => out.push(b' '),
            b'=' if let Some(byte) = payload
                .get(i + 1..i + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok()) =>
            {
                out.push(byte);
                i += 2;
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subj(head: &str) -> Option<String> {
        subject(head.as_bytes())
    }

    #[test]
    fn reads_a_plain_subject() {
        assert_eq!(
            subj("From: a@b\r\nSubject: Hello there\r\nTo: c@d\r\n\r\nbody").as_deref(),
            Some("Hello there")
        );
        assert_eq!(subj("subject:  lf only \n\n").as_deref(), Some("lf only"));
    }

    #[test]
    fn decodes_b_and_q_words() {
        assert_eq!(
            subj("Subject: =?UTF-8?B?5pyD6K2w6YCa55+l?=\r\n\r\n").as_deref(),
            Some("會議通知")
        );
        assert_eq!(
            subj("Subject: =?iso-8859-1?q?Caf=E9_order?=\r\n\r\n").as_deref(),
            Some("Café order")
        );
    }

    /// Folded over lines, split inside a character's bytes, with encoded line breaks, as
    /// alerting tools write it.
    #[test]
    fn joins_folded_and_split_words() {
        let head = "Subject: =?UTF-8?q?=0D=0AGrafana_=E6=AD=A3=E5=9C=A8?= =?UTF-8?q?=E5=91=8A?=\r\n =?UTF-8?q?=E8=AD=A6:_1_=E9=A0=85=0D=0A?=\r\nTo: x\r\n\r\n";
        assert_eq!(subj(head).as_deref(), Some("Grafana 正在告警: 1 項"));
    }

    #[test]
    fn knows_microsofts_code_page_names() {
        assert_eq!(
            subj("Subject: =?MS950?B?pXiqywzq?=\r\n\r\n").as_deref(),
            subj("Subject: =?big5?B?pXiqywzq?=\r\n\r\n").as_deref()
        );
        assert_eq!(
            subj("Subject: =?MS950?Q?=A5x=A5=5F?=\r\n\r\n").as_deref(),
            Some("台北")
        );
    }

    #[test]
    fn keeps_text_around_words() {
        assert_eq!(
            subj("Subject: RE: =?big5?B?pXg=?= report\r\n\r\n").as_deref(),
            Some("RE: 台 report")
        );
    }

    #[test]
    fn raw_8_bit_text_uses_the_messages_charset() {
        let mut head = b"Content-Type: text/plain; charset=\"big5\"\r\nSubject: ".to_vec();
        head.extend_from_slice(&[0xa5, 0x78, 0xa5, 0x5f]);
        head.extend_from_slice(b"\r\n\r\n");
        assert_eq!(subject(&head).as_deref(), Some("台北"));
    }

    #[test]
    fn none_without_a_subject_in_the_header() {
        assert_eq!(subj("From: a@b\r\n\r\nSubject: in the body\r\n"), None);
        assert_eq!(subj("Subject:   \r\n\r\n"), None);
        assert_eq!(subj(""), None);
    }

    /// Local check against real messages, which stay out of the repository: fails with only how
    /// many had a subject. `ARKE_EML_DIR=<folder> cargo test -p arke-formats -- --ignored`.
    #[test]
    #[ignore = "needs ARKE_EML_DIR"]
    fn reads_real_messages() {
        let dir = std::env::var("ARKE_EML_DIR").expect("ARKE_EML_DIR");
        let (mut total, mut found) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("eml"))
            {
                continue;
            }
            total += 1;
            let head = std::fs::read(&path).unwrap();
            let head = &head[..head.len().min(64 * 1024)];
            if subject(head).is_some_and(|s| !s.contains('\u{fffd}') && !s.contains("=?")) {
                found += 1;
            }
        }
        assert!(
            total > 0 && found == total,
            "{found} of {total} messages have a clean subject"
        );
    }
}
