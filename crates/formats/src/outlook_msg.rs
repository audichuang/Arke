//! The subject of an Outlook message saved as a `.msg` file, for the Details view's Subject
//! column (#495). File Explorer shows it through the property handler Outlook installs; reading it
//! here works without Outlook.
//!
//! A `.msg` is a Compound File Binary ([MS-OXMSG]): the subject is the `PidTagSubject` property
//! (0x0037), a stream of the root storage. Attached messages carry their own subject in their own
//! storage, so only the root's is read. Only the directory and that one stream are read, whatever
//! the file's size. Anything that isn't such a file, or a damaged one, gives `None`.

use std::io::{Read, Seek};

/// `PidTagSubject` as UTF-16LE (type `PT_UNICODE`), what Outlook writes.
const SUBJECT_UNICODE: &str = "/__substg1.0_0037001F";
/// `PidTagSubject` as 8-bit text (`PT_STRING8`), from older or non-Unicode writers.
const SUBJECT_STRING8: &str = "/__substg1.0_0037001E";
/// Longer subject streams are cut to this many bytes: a column shows one line.
const SUBJECT_MAX: u64 = 4 * 1024;

/// The message's subject, trimmed; `None` if `reader` isn't an Outlook message or has no subject.
pub fn subject<R: Read + Seek>(reader: R) -> Option<String> {
    let mut file = cfb::CompoundFile::open(reader).ok()?;
    let text = if let Some(bytes) = read_stream(&mut file, SUBJECT_UNICODE) {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        // No code page is looked up for these: UTF-8 when it is valid, else Latin-1.
        let bytes = read_stream(&mut file, SUBJECT_STRING8)?;
        match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) => err.as_bytes().iter().map(|&b| char::from(b)).collect(),
        }
    };
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    // Folded onto one line: a header row can't show line breaks.
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    (!line.is_empty()).then_some(line)
}

fn read_stream<R: Read + Seek>(file: &mut cfb::CompoundFile<R>, path: &str) -> Option<Vec<u8>> {
    let stream = file.open_stream(path).ok()?;
    let mut bytes = Vec::new();
    stream.take(SUBJECT_MAX).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Builds small `.msg` files for tests (no real messages in the repository).
#[cfg(any(test, feature = "test-support"))]
#[expect(
    clippy::expect_used,
    reason = "test fixtures: a broken fixture should stop the test"
)]
pub mod fixtures {
    use std::io::{Cursor, Write};

    /// A Compound File holding `streams` (path, bytes), storages made as needed.
    #[must_use]
    pub fn compound(streams: &[(&str, &[u8])]) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("create");
        for (path, bytes) in streams {
            if let Some((parent, _)) = path.rsplit_once('/')
                && !parent.is_empty()
            {
                file.create_storage_all(parent).expect("storage");
            }
            file.create_stream(path)
                .expect("stream")
                .write_all(bytes)
                .expect("write");
        }
        file.into_inner().into_inner()
    }

    /// A message whose subject is `subject`, stored as Outlook stores it (UTF-16LE).
    #[must_use]
    pub fn message(subject: &str) -> Vec<u8> {
        let bytes: Vec<u8> = subject.encode_utf16().flat_map(u16::to_le_bytes).collect();
        compound(&[(super::SUBJECT_UNICODE, &bytes)])
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn message(streams: &[(&str, &[u8])]) -> Cursor<Vec<u8>> {
        Cursor::new(fixtures::compound(streams))
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn reads_the_unicode_subject() {
        let file = Cursor::new(fixtures::message("RE: 季度報告 Q3"));
        assert_eq!(subject(file).as_deref(), Some("RE: 季度報告 Q3"));
    }

    #[test]
    fn falls_back_to_the_8_bit_subject() {
        let file = message(&[(SUBJECT_STRING8, b"Caf\xe9 order\0")]);
        assert_eq!(subject(file).as_deref(), Some("Café order"));
    }

    #[test]
    fn ignores_an_attached_messages_subject() {
        let inner = utf16("inner");
        let path = format!("/__attach_version1.0_#00000000/__substg1.0_3701000D{SUBJECT_UNICODE}");
        let file = message(&[(path.as_str(), &inner)]);
        assert_eq!(subject(file), None);
    }

    #[test]
    fn puts_the_subject_on_one_line() {
        let bytes = utf16("  first\r\nsecond\0\0");
        let file = message(&[(SUBJECT_UNICODE, &bytes)]);
        assert_eq!(subject(file).as_deref(), Some("first  second"));
    }

    #[test]
    fn none_for_other_files() {
        assert_eq!(subject(Cursor::new(b"not a compound file".to_vec())), None);
        let empty = utf16("   ");
        assert_eq!(subject(message(&[(SUBJECT_UNICODE, &empty)])), None);
        assert_eq!(subject(message(&[("/other", b"x")])), None);
    }

    /// Local check against real messages, which stay out of the repository: fails with only how
    /// many had a subject. `ARKE_MSG_DIR=<folder> cargo test -p arke-formats -- --ignored`.
    #[test]
    #[ignore = "needs ARKE_MSG_DIR"]
    fn reads_real_messages() {
        let dir = std::env::var("ARKE_MSG_DIR").expect("ARKE_MSG_DIR");
        let (mut total, mut found) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("msg"))
            {
                continue;
            }
            total += 1;
            if subject(std::fs::File::open(&path).unwrap()).is_some() {
                found += 1;
            }
        }
        assert!(
            total > 0 && found == total,
            "{found} of {total} messages have a subject"
        );
    }
}
