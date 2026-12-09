//! Fork (#495): an email file's subject (`.msg`, `.eml`), for the Details view's Subject column
//! and the search box's `subject:` term. A `subject:` search is a content search
//! ([`ContentMatcher`]) that opens only messages and looks only at their subject.

use std::panic::AssertUnwindSafe;
use std::path::Path;

use crate::content::{ContentMatcher, worth_reading};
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

/// The subject of the message at `path`, by its extension. Background thread.
pub fn read_subject(fs: &dyn Fs, path: &Path) -> Option<String> {
    let eml = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("eml"));
    if eml {
        let head = fs.read_head(path, crate::eml::HEAD_LEN).ok()?;
        crate::eml::subject(&head)
    } else {
        crate::outlook_msg::subject(fs.open(path).ok()?)
    }
}

impl ContentMatcher {
    /// The matcher for `query`'s `content:` or `subject:` text; `None` without any.
    pub fn for_query(query: &Query) -> Option<Self> {
        let mut matcher = Self::new(query.content_needle()?)?;
        matcher.subject_only = query.content_subject;
        Some(matcher)
    }

    /// Whether a listed file is worth opening for this search: messages only for `subject:`,
    /// else [`worth_reading`].
    pub fn wants(&self, entry: &Entry) -> bool {
        if self.subject_only {
            is_message(entry)
        } else {
            worth_reading(entry)
        }
    }

    /// The subject of the message at `path` if it contains the text.
    pub(crate) fn find_in_subject(&self, fs: &dyn Fs, path: &Path) -> Option<String> {
        // A parser of untrusted files: a panic in one costs that file, not the search.
        let subject = std::panic::catch_unwind(AssertUnwindSafe(|| read_subject(fs, path)))
            .ok()
            .flatten()?;
        self.match_line(&subject)
    }
}

#[expect(clippy::unwrap_used, reason = "tests")]
#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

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
    fn only_messages_are_opened_whatever_their_size() {
        let subject = ContentMatcher::for_query(&query("subject:x")).unwrap();
        let content = ContentMatcher::for_query(&query("content:x")).unwrap();
        let big = crate::content::MAX_CONTENT_FILE + 1;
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
            ContentMatcher::for_query(&query(text))
                .unwrap()
                .find_in(&*fs, &at(name), &cancel)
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
}
