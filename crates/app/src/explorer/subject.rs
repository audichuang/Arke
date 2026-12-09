//! The Details view's Subject column (#495): an email's subject, read from the file itself, as
//! File Explorer shows it: Outlook's `.msg` ([`arke_core::outlook_msg`], which Explorer reads
//! through the property handler Outlook installs) and `.eml` ([`arke_core::eml`], its header
//! only). Off by default.
//!
//! Read on a background thread, only for the rows on screen (and a few below them) and only while
//! the column is shown, as the Dimensions column's picture headers are (`dimensions.rs`); a
//! message read once isn't read again until it changes. Other files, and cloud placeholders (which
//! reading would download), show an empty cell. There is no sort by it: the subjects aren't known
//! for the whole folder.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use arke_core::{Entry, EntryKind};
use gpui::{Context, SharedString};

use super::{AppEvent, Explorer, ViewMode, spawn_thread};
use crate::prefs::Col;

/// Rows below the ones on screen that are read too, so a slow scroll finds them filled in.
const READ_AHEAD_ROWS: usize = 12;
/// Rows read before the list has been measured (no height yet).
const FIRST_SCREEN_ROWS: usize = 60;
/// Messages read between two answers to the window.
const BATCH: usize = 16;

/// One message read: its name, the file as listed, its subject (`None` when it has none).
pub(crate) type Found = (Arc<str>, Option<SystemTime>, u64, Option<SharedString>);

/// A subject as read, with the file as it was listed then.
#[derive(Clone, Debug)]
struct Known {
    subject: Option<SharedString>,
    modified: Option<SystemTime>,
    bytes: u64,
}

/// What the Subject column knows of the current folder's messages.
#[derive(Default)]
pub(super) struct Subjects {
    dir: Option<PathBuf>,
    /// Tells this folder's reads from an earlier folder's.
    token: u64,
    /// Set to stop the reads running now.
    cancel: Arc<AtomicBool>,
    known: HashMap<Arc<str>, Known>,
    /// Asked for, not answered yet.
    pending: HashSet<Arc<str>>,
    /// Messages asked for since the start (tests check that a hidden column asks for none).
    reads: usize,
}

impl Subjects {
    /// Another folder: forget everything and stop reading.
    fn reset(&mut self, dir: PathBuf) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::default();
        self.dir = Some(dir);
        self.token += 1;
        self.known.clear();
        self.pending.clear();
    }

    /// Nothing wants the subjects now (column hidden): stop reading what was asked for.
    fn stop(&mut self) {
        if !self.pending.is_empty() {
            self.cancel.store(true, Ordering::Relaxed);
            self.pending.clear();
        }
    }

    /// The flag the next reads watch: fresh once the last one was used to stop them.
    fn live_cancel(&mut self) -> Arc<AtomicBool> {
        if self.cancel.load(Ordering::Relaxed) {
            self.cancel = Arc::default();
        }
        Arc::clone(&self.cancel)
    }

    fn of(&self, entry: &Entry) -> Option<&Known> {
        self.known
            .get(&entry.name)
            .filter(|k| k.modified == entry.modified && k.bytes == entry.size)
    }

    /// Whether `entry` is a message worth reading: not known, not asked for already.
    fn missing(&self, entry: &Entry) -> bool {
        is_message(entry) && self.of(entry).is_none() && !self.pending.contains(&entry.name)
    }
}

/// A `.msg` or `.eml` file with something in it that is on the disk (a cloud placeholder would be
/// downloaded).
fn is_message(entry: &Entry) -> bool {
    let ext = entry.extension();
    entry.kind == EntryKind::File
        && !entry.is_cloud_placeholder()
        && entry.size > 0
        && (ext.eq_ignore_ascii_case("msg") || ext.eq_ignore_ascii_case("eml"))
}

/// The subject of the message at `path`, by its kind. Background thread.
fn read_subject(fs: &dyn arke_core::Fs, path: &std::path::Path) -> Option<String> {
    let eml = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("eml"));
    if eml {
        let head = fs.read_head(path, arke_core::eml::HEAD_LEN).ok()?;
        arke_core::eml::subject(&head)
    } else {
        arke_core::outlook_msg::subject(fs.open(path).ok()?)
    }
}

impl Explorer {
    /// The column's text for `entry`: a message's subject once read; empty for anything else.
    pub(super) fn subject_text(&self, entry: &Entry) -> SharedString {
        self.subjects
            .of(entry)
            .and_then(|k| k.subject.clone())
            .unwrap_or_default()
    }

    /// The column's text for a screen reader, which reads it with its row as it reads the other
    /// columns: the subject once read, while the column is shown.
    pub(super) fn subject_read(&self, entry: &Entry) -> Option<SharedString> {
        if !Col::Subject.shown() || self.view_mode != ViewMode::Details || self.search.mode {
            return None;
        }
        Some(self.subject_text(entry)).filter(|text| !text.is_empty())
    }

    /// Before each render: while the column is shown (Details), read the subjects of the messages
    /// on screen on a background thread.
    pub(super) fn sync_subjects(&mut self) {
        let shown = Col::Subject.shown() && self.view_mode == ViewMode::Details;
        if self.search.mode || !shown {
            self.subjects.stop();
            return;
        }
        let Some(model) = &self.model else { return };
        let dir = model.path.clone();
        if self.subjects.dir.as_deref() != Some(dir.as_path()) {
            self.subjects.reset(dir.clone());
        }
        // Network shares are read (unlike thumbnails, which read whole files): a message's
        // directory and subject are a few small reads, only for the rows on screen, and archived
        // mail often lives on a share. Remote (SFTP) folders are left alone.
        if arke_core::remote::is_remote(&dir) {
            self.subjects.stop();
            return;
        }
        let Some(view) = self.view() else { return };
        let rows = self.rows_on_screen(&self.scroll);
        let rows = if rows.is_empty() {
            0..FIRST_SCREEN_ROWS
        } else {
            rows.start..rows.end + READ_AHEAD_ROWS
        };
        let items: Vec<usize> = rows.filter_map(|row| self.item_at_row(row)).collect();
        let mut batch: Vec<(Arc<str>, Option<SystemTime>, u64)> = Vec::new();
        for entry in items.into_iter().filter_map(|ix| view.get(ix)) {
            if self.subjects.missing(entry) {
                self.subjects.pending.insert(Arc::clone(&entry.name));
                batch.push((Arc::clone(&entry.name), entry.modified, entry.size));
            }
        }
        if batch.is_empty() {
            return;
        }
        self.subjects.reads += batch.len();
        let cancel = self.subjects.live_cancel();
        let fs = Arc::clone(&self.services.fs);
        let tx = self.events_tx.clone();
        let token = self.subjects.token;
        spawn_thread("message-subjects", move || {
            read_all(&batch, &dir, fs.as_ref(), &cancel, |found| {
                tx.send(AppEvent::Subjects { token, found }).is_ok()
            });
        });
    }

    /// Subjects a reader found.
    pub(super) fn subjects_arrived(
        &mut self,
        token: u64,
        found: Vec<Found>,
        cx: &mut Context<Self>,
    ) {
        if self.subjects.token != token {
            return;
        }
        for (name, modified, bytes, subject) in found {
            self.subjects.pending.remove(&name);
            self.subjects.known.insert(
                name,
                Known {
                    subject,
                    modified,
                    bytes,
                },
            );
        }
        cx.notify();
    }

    /// Tests: messages asked for since the folder was opened.
    #[cfg(test)]
    pub(crate) fn subject_reads_for_test(&self) -> usize {
        self.subjects.reads
    }
}

/// Reads the subjects of `items` (name, modified, size) of `dir` in order, until done or
/// `cancel`; `send` gets each batch and says whether anyone still listens. Background thread.
fn read_all(
    items: &[(Arc<str>, Option<SystemTime>, u64)],
    dir: &std::path::Path,
    fs: &dyn arke_core::Fs,
    cancel: &AtomicBool,
    mut send: impl FnMut(Vec<Found>) -> bool,
) {
    for chunk in items.chunks(BATCH) {
        let mut found: Vec<Found> = Vec::with_capacity(chunk.len());
        for (name, modified, size) in chunk {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let subject = read_subject(fs, &dir.join(&**name)).map(SharedString::from);
            found.push((Arc::clone(name), *modified, *size, subject));
        }
        if !send(found) {
            return;
        }
    }
}
