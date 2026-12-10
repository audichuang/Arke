//! Archive password rules (fork): when an extraction stops for a password, the rules in
//! `%APPDATA%\Arke\archive_passwords.txt` work candidates out of the archive's name and try them
//! (`arke_core::archive_rules`). One that opens it fills the password dialog, shown, for the
//! user to confirm; otherwise the dialog asks as before, saying how many were tried.
//!
//! Only a first ask: after a wrong password the user is typing, and the rules already had
//! their turn. The file is read each time, so an edit counts at the next extraction.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::archive::{ArchiveKind, archive_kind};
use arke_core::archive_rules::{RuleHit, find, parse};
use gpui::{AnyElement, App, ClickEvent, Context, Window, div, prelude::*};
use rust_i18n::t;

use crate::a11y::A11yExt as _;
use crate::archive_password::PasswordAsk;
use crate::explorer::{Explorer, ExplorerEvent, spawn_thread};
use crate::shell::Shell;
use crate::theme;

/// Written when the user first edits the rules: how they're written, with examples.
const TEMPLATE: &str = include_str!("../assets/archive_passwords.txt");

/// The rules file, next to the settings.
#[cfg(not(test))]
fn rules_file() -> Option<PathBuf> {
    crate::paths::roaming_file("archive_passwords.txt")
}

/// Tests never read the user's rules: a test that wants some points here at its own file.
#[cfg(test)]
pub(crate) static TEST_RULES: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);

#[cfg(test)]
fn rules_file() -> Option<PathBuf> {
    TEST_RULES.lock().clone()
}

/// Reads the rules and tries their passwords for `archive` (background thread).
fn look_up(archive: &Path, kind: ArchiveKind) -> RuleHit {
    let Some(path) = rules_file() else {
        return RuleHit::default();
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return RuleHit::default(),
        Err(e) => {
            log::warn!(
                "archive password rules: could not read {}: {e}",
                path.display()
            );
            return RuleHit::default();
        }
    };
    let (rules, problems) = parse(&text);
    for problem in problems {
        log::warn!("archive password rules ({}): {problem}", path.display());
    }
    find(archive, kind, &rules)
}

impl Explorer {
    /// Whether opening `path` (a double click, Enter) extracts it instead of handing it to
    /// Windows: the setting is on, Arke can extract it, and it is in the folder shown (extracting
    /// puts the new folder there, so a search hit from elsewhere opens as before).
    pub(crate) fn extracts_on_open(&self, path: &Path, cx: &mut App) -> bool {
        crate::settings::SettingsStore::global(cx)
            .read(cx)
            .settings
            .extract_on_open
            && !self.search.mode
            && path
                .file_name()
                .is_some_and(|n| archive_kind(&n.to_string_lossy()).is_some())
            && self
                .model
                .as_ref()
                .is_some_and(|m| path.parent() == Some(m.path.as_path()))
    }

    /// Asks for an archive's password: on a first ask of a zip or 7z, after the rules have had
    /// their try (in the background), with what they found.
    pub(crate) fn ask_archive_password(ask: PasswordAsk, cx: &mut Context<Self>) {
        let kind = ask
            .archive
            .file_name()
            .and_then(|n| archive_kind(&n.to_string_lossy()));
        let (false, Some(kind @ (ArchiveKind::Zip | ArchiveKind::SevenZip))) = (ask.wrong, kind)
        else {
            cx.emit(ExplorerEvent::ArchivePassword(ask));
            return;
        };
        let (tx, rx) = flume::bounded(1);
        let archive = ask.archive.clone();
        spawn_thread("archive-rules", move || {
            let _ = tx.send(look_up(&archive, kind));
        });
        cx.spawn(async move |this, cx| {
            let hit = rx.recv_async().await.unwrap_or_default();
            let _ = this.update(cx, |_, cx| {
                cx.emit(ExplorerEvent::ArchivePassword(PasswordAsk { hit, ..ask }));
                cx.notify();
            });
        })
        .detach();
    }
}

/// Opens the rules file with the app Windows has for text files, writing the example first when
/// there is none. Called from the password dialog and from Settings › File operations.
pub(crate) fn edit(shell: Arc<dyn Shell>) {
    let Some(path) = rules_file() else {
        return;
    };
    spawn_thread("archive-rules-edit", move || {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // `create_new`: never over rules the user already has.
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut f| f.write_all(TEMPLATE.as_bytes()));
        if let Err(e) = created
            && e.kind() != std::io::ErrorKind::AlreadyExists
        {
            log::warn!(
                "archive password rules: could not create {}: {e}",
                path.display()
            );
            return;
        }
        if let Err(e) = shell.open(&path, None) {
            log::warn!(
                "archive password rules: could not open {}: {e}",
                path.display()
            );
        }
    });
}

/// The rules' part of the password dialog: what they found, and whether the rules file was
/// opened from it.
#[derive(Default)]
pub(crate) struct RulesNote {
    pub(crate) hit: RuleHit,
    pub(crate) opened: bool,
}

impl RulesNote {
    /// Its line (what the rules found, that none opened the archive, or that the file was
    /// opened) and, under it, the button to edit the rules.
    pub(crate) fn render(
        &self,
        on_edit: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        use crate::components::{Button, ButtonVariant};
        let hit = &self.hit;
        let line = match (&hit.found, hit.tried) {
            _ if self.opened => Some(t!("archive_rules.opened").into_owned()),
            (Some(found), _) => Some(t!("archive_rules.found", rule = found.rule).into_owned()),
            (None, 0) => None,
            (None, tried) => Some(t!("archive_rules.none_opened", count = tried).into_owned()),
        };
        // Read out as it appears, like the dialog's other lines about the password. On a line of
        // its own above the button: a long rule name wraps instead of pushing the button aside.
        let note = line.map(|line| {
            div()
                .id("archive-rules-note")
                .w_full()
                .text_color(theme::text_muted())
                .a11y_live(gpui::Role::Status, line.clone())
                .child(line)
        });
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(theme::s_4())
            .children(note)
            .child(
                Button::new(
                    "archive-password-rules",
                    t!("archive_rules.edit").into_owned(),
                )
                .variant(ButtonVariant::Subtle)
                .key_stop()
                .on_click(on_edit),
            )
            .into_any_element()
    }
}
