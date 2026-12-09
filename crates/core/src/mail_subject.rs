//! Fork (#495): an email file's subject (`.msg`, `.eml`), for the Details view's Subject column
//! and the search box's `subject:` term. A `subject:` search is a content search
//! ([`ContentReader`]) that opens only messages and looks only at their subject.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use parking_lot::Mutex;

use crate::content::{ContentReader, Outcome, worth_reading};
use crate::entry::{Entry, EntryKind};
use crate::fs::Fs;
use crate::index_query::Query;

/// A `.msg` or `.eml` file with something in it that is on the disk (a cloud placeholder would be
/// downloaded). Any size: only the header or the subject stream is read, so a message with large
/// attachments is still searched.
pub fn is_message(entry: &Entry) -> bool {
    let ext = entry.extension();
    entry.kind == EntryKind::File
        && !entry.is_cloud_placeholder()
        && entry.size > 0
        && (ext.eq_ignore_ascii_case("msg") || ext.eq_ignore_ascii_case("eml"))
}

/// A `.msg` this small is read in one request: the parser seeks around the file, and on a file
/// server each seek past the buffer is another round trip.
const WHOLE_MSG: u64 = 256 * 1024;

/// Subjects kept by [`subject_of`]. Past this many, they're all dropped and read again.
const KNOWN_MAX: usize = 200_000;

/// A subject read, with the file as listed then.
struct Known {
    modified: SystemTime,
    size: u64,
    subject: Option<Arc<str>>,
}

/// Subjects read so far, by path: typing a `subject:` search reads every message again for each
/// letter otherwise.
static KNOWN: LazyLock<Mutex<HashMap<PathBuf, Known>>> = LazyLock::new(Mutex::default);

/// The subject of the message at `path`, by its extension. Background thread.
pub fn read_subject(fs: &dyn Fs, path: &Path) -> Option<String> {
    let eml = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("eml"));
    if eml {
        let head = fs.read_head(path, crate::eml::HEAD_LEN).ok()?;
        crate::eml::subject(&head)
    } else {
        let head = fs.read_head(path, WHOLE_MSG).ok()?;
        if (head.len() as u64) < WHOLE_MSG {
            crate::outlook_msg::subject(std::io::Cursor::new(head))
        } else {
            crate::outlook_msg::subject(fs.open(path).ok()?)
        }
    }
}

/// The subject of the message at `path`, listed with `modified` and `size`: read once, then
/// remembered until the file changes. Background thread.
pub fn subject_of(
    fs: &dyn Fs,
    path: &Path,
    modified: Option<SystemTime>,
    size: u64,
) -> Option<Arc<str>> {
    // Without a time a changed file can't be told from the one read: read it each time.
    let Some(modified) = modified else {
        return read_guarded(fs, path).map(Arc::from);
    };
    if let Some(known) = KNOWN.lock().get(path)
        && known.modified == modified
        && known.size == size
    {
        return known.subject.clone();
    }
    let subject: Option<Arc<str>> = read_guarded(fs, path).map(Arc::from);
    let mut known = KNOWN.lock();
    if known.len() >= KNOWN_MAX {
        known.clear();
    }
    known.insert(
        path.to_path_buf(),
        Known {
            modified,
            size,
            subject: subject.clone(),
        },
    );
    subject
}

/// [`read_subject`], where a panic in the parser (an untrusted file) costs that file only.
fn read_guarded(fs: &dyn Fs, path: &Path) -> Option<String> {
    std::panic::catch_unwind(AssertUnwindSafe(|| read_subject(fs, path)))
        .ok()
        .flatten()
}

/// Whether `input` searches subjects (a `subject:` term).
pub fn has_subject_term(input: &str) -> bool {
    Query::parse(input, crate::index_query::Clock::default()).content_subject
}

/// Turns subject search on or off, as [`crate::index_query::set_content_search`] does contents:
/// on, the name text (or a `content:` term's text) moves into one `subject:"…"` term; off, the
/// text becomes name text again.
pub fn set_subject_search(input: &str, on: bool) -> String {
    let text = crate::index_query::set_content_search(input, on);
    // On, the content term is the last one.
    match text.rfind("content:\"") {
        Some(at) if on => format!("{}subject:{}", &text[..at], &text[at + "content:".len()..]),
        _ => text,
    }
}

impl<T> ContentReader<T> {
    /// The reader for `query`'s `content:` or `subject:` text; `None` without any.
    pub fn for_query(query: &Query) -> Option<Self> {
        let mut reader = Self::new(query.content_needle()?)?;
        reader.matcher.subject_only = query.content_subject;
        Some(reader)
    }

    /// Whether a listed file is worth opening for this search: messages only for `subject:`,
    /// else [`worth_reading`].
    pub fn wants(&self, entry: &Entry) -> bool {
        if self.matcher.subject_only {
            is_message(entry)
        } else {
            worth_reading(entry)
        }
    }

    /// [`Self::read`] for a file listed with this time and size: a subject search takes the
    /// subject [`subject_of`] remembers while the file is unchanged, and sets nothing aside,
    /// however big the message.
    pub fn read_listed(
        &self,
        fs: &dyn Fs,
        path: PathBuf,
        (modified, size): (Option<SystemTime>, u64),
        item: T,
        cancel: &AtomicBool,
    ) -> Outcome<T> {
        if !self.matcher.subject_only {
            return self.read(fs, path, size, item, cancel);
        }
        subject_of(fs, &path, modified, size)
            .and_then(|subject| self.matcher.match_line(&subject))
            .map_or(Outcome::Done, |line| Outcome::Match(item, line))
    }
}

#[expect(clippy::unwrap_used, reason = "tests")]
#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::fake::FakeFs;
    use crate::index_query::Clock;

    fn query(text: &str) -> Query {
        Query::parse(text, Clock::default())
    }

    fn file(name: &str, size: u64) -> Entry {
        Entry::new(name, EntryKind::File, size, None, 0)
    }

    #[test]
    fn subject_is_a_content_term_of_its_own() {
        let q = query(r#"ext:msg subject:"due date" memo"#);
        assert_eq!(q.content_needle(), Some("due date"));
        assert!(q.content_subject);
        assert_eq!(q.text, "memo");
        assert!(!query("content:x").content_subject);
        assert!(
            !query("subject:x").same_filters(&query("content:x")),
            "switching content: to subject: searches again"
        );
        // The contents chip and "This PC" (names only) treat it as a content term.
        assert!(crate::index_query::has_content_term("subject:x"));
        assert_eq!(
            crate::index_query::without_content("a subject:x").trim(),
            "a"
        );
    }

    #[test]
    fn the_subject_switch_moves_the_text_between_terms() {
        assert_eq!(
            set_subject_search("ext:msg invoice", true),
            r#"ext:msg subject:"invoice""#
        );
        assert_eq!(set_subject_search("", true), r#"subject:"""#);
        assert_eq!(
            set_subject_search(r#"content:"due""#, true),
            r#"subject:"due""#
        );
        assert_eq!(
            set_subject_search(r#"ext:msg subject:"due""#, false),
            "ext:msg due"
        );
        assert!(has_subject_term(r#"subject:"""#));
        assert!(!has_subject_term(r#"content:"due""#));
        assert!(!has_subject_term("subject"));
        // The contents switch turns a subject search into a content search.
        assert_eq!(
            crate::index_query::set_content_search(r#"subject:"due""#, true),
            r#"content:"due""#
        );
    }

    #[test]
    fn only_messages_are_opened_whatever_their_size() {
        let subject = ContentReader::<()>::for_query(&query("subject:x")).unwrap();
        let content = ContentReader::<()>::for_query(&query("content:x")).unwrap();
        let big = u64::MAX;
        assert!(subject.wants(&file("a.msg", big)));
        assert!(subject.wants(&file("a.EML", 1)));
        assert!(!subject.wants(&file("a.txt", 1)));
        assert!(!subject.wants(&file("a.msg", 0)));
        assert!(!subject.wants(&Entry::new("a.msg", EntryKind::File, 10, None, 0x40_0000)));
        assert!(content.wants(&file("a.txt", 1)));
        assert!(!content.wants(&file("a.msg", big)));
    }

    #[test]
    fn subjects_match_and_bodies_do_not() {
        let fs = FakeFs::new();
        let at = |name: &str| PathBuf::from(format!(r"C:\m\{name}"));
        fs.set_content(
            at("q.msg"),
            arke_formats::outlook_msg::fixtures::message("Q4 報價單"),
        );
        // "會議通知" as an RFC 2047 encoded word.
        fs.set_content(
            at("n.eml"),
            "From: a@b\r\nSubject: =?UTF-8?B?5pyD6K2w6YCa55+l?=\r\n\r\n報價"
                .as_bytes()
                .to_vec(),
        );
        let cancel = AtomicBool::new(false);
        let find = |text: &str, name: &str| {
            let reader = ContentReader::for_query(&query(text)).unwrap();
            // Bigger than what a content search sets aside.
            match reader.read_listed(&*fs, at(name), (None, u64::MAX), (), &cancel) {
                Outcome::Match((), line) => Some(line),
                Outcome::Done => None,
                Outcome::Later => panic!("set aside"),
            }
        };
        assert_eq!(find("subject:報價", "q.msg").as_deref(), Some("Q4 報價單"));
        assert_eq!(find("subject:q4", "q.msg").as_deref(), Some("Q4 報價單"));
        assert_eq!(find("subject:會議", "n.eml").as_deref(), Some("會議通知"));
        assert_eq!(
            find("subject:報價", "n.eml"),
            None,
            "the body isn't the subject"
        );
        assert_eq!(find("subject:nothing", "q.msg"), None);
    }

    #[test]
    fn a_subject_is_read_again_only_once_the_file_changes() {
        let fs = FakeFs::new();
        let path = PathBuf::from(r"C:\cache\a.msg");
        let message = |subject| arke_formats::outlook_msg::fixtures::message(subject);
        fs.set_content(&path, message("first"));
        let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        let later = then + Duration::from_secs(1);
        assert_eq!(
            subject_of(&*fs, &path, Some(then), 10).as_deref(),
            Some("first")
        );
        fs.set_content(&path, message("second"));
        assert_eq!(
            subject_of(&*fs, &path, Some(then), 10).as_deref(),
            Some("first"),
            "listed the same: not read again"
        );
        assert_eq!(
            subject_of(&*fs, &path, Some(later), 10).as_deref(),
            Some("second")
        );
        fs.set_content(&path, message("third"));
        assert_eq!(
            subject_of(&*fs, &path, Some(later), 11).as_deref(),
            Some("third")
        );
        assert_eq!(subject_of(&*fs, &path, None, 11).as_deref(), Some("third"));
    }

    #[test]
    fn a_large_msg_is_read_through_the_file() {
        let fs = FakeFs::new();
        let path = PathBuf::from(r"C:\big\a.msg");
        let mut bytes = arke_formats::outlook_msg::fixtures::message("Scans");
        let small = bytes.len();
        // Past the in-one-request size: the parser opens the file instead.
        bytes.resize(usize::try_from(WHOLE_MSG).unwrap() + small, 0);
        fs.set_content(&path, bytes);
        assert_eq!(read_subject(&*fs, &path).as_deref(), Some("Scans"));
    }
}
