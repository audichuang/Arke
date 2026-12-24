//! The archive viewer (fork): a zip or 7z opened in Arke shows in a window of its own, one folder
//! at a time, without extracting it. A file opened from it is extracted on its own into a scratch
//! folder under %TEMP% and handed to its app, read-only, since nothing written to it goes back
//! into the archive. The scratch folder goes when the window closes (its own Drop, so the title
//! bar's X counts too); one left behind (Arke ended first, or a file was still open) goes at the
//! next start.
//!
//! A password is asked once per window: the archive password rules (`archive_rules`) try theirs
//! first, and one the user types is checked before it is taken. It lives only in this window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::archive::ArchiveKind;
use arke_core::archive::browse::{self, Child, Contents, Scratch};
use arke_core::archive::{ArchiveError, archive_kind};
use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, KeyBinding, Subscription,
    UniformListScrollHandle, WeakEntity, Window, WindowBounds, WindowOptions, actions, size,
};
use rust_i18n::t;

use crate::explorer::{Explorer, Services, spawn_thread};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

mod view;

actions!(
    archive_viewer,
    [
        ViewerClose,
        /// Enter: opens the folder or file under the cursor.
        ViewerOpen,
        /// Backspace: the folder above.
        ViewerUp,
        ViewerPrev,
        ViewerNext,
        ViewerFirst,
        ViewerLast,
        /// Tab: the window's next control.
        ViewerNextControl,
        /// Shift+Tab: the window's previous control.
        ViewerPrevControl
    ]
);

const CONTEXT: &str = "ArchiveViewer";

/// How long a scratch folder is left alone by sweeps after it last changed (`browse::sweep`).
const SETTLED: std::time::Duration = std::time::Duration::from_secs(60);

/// What opening an archive in the list does (the setting `archive_open`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ArchiveOpen {
    /// A zip or 7z opens in the archive viewer; other archives go to their app.
    #[default]
    Browse,
    /// Extracted into a folder next to it, as "Extract to <name>" does.
    Extract,
    /// Handed to the app Windows has for it (7-Zip, File Explorer).
    Windows,
}

/// Keys, and the sweep of scratch folders an earlier Arke left behind.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", ViewerClose, Some(CONTEXT)),
        KeyBinding::new("ctrl-w", ViewerClose, Some(CONTEXT)),
        KeyBinding::new("enter", ViewerOpen, Some(CONTEXT)),
        KeyBinding::new("backspace", ViewerUp, Some(CONTEXT)),
        KeyBinding::new("alt-up", ViewerUp, Some(CONTEXT)),
        KeyBinding::new("up", ViewerPrev, Some(CONTEXT)),
        KeyBinding::new("down", ViewerNext, Some(CONTEXT)),
        KeyBinding::new("home", ViewerFirst, Some(CONTEXT)),
        KeyBinding::new("end", ViewerLast, Some(CONTEXT)),
        KeyBinding::new("tab", ViewerNextControl, Some(CONTEXT)),
        KeyBinding::new("shift-tab", ViewerPrevControl, Some(CONTEXT)),
    ]);
    if let Some(root) = scratch_root() {
        spawn_thread("archive-view-sweep", move || browse::sweep(&root, SETTLED));
    }
}

/// The viewers' folder under %TEMP%. Files opened from it are kept out of the Shell's recent
/// documents (`platform/windows.rs`, `in_arke_temp`): they go when the viewer closes.
pub(crate) const SCRATCH_DIR: &str = "Arke archive view";

/// The archive's size and time of change, to tell that it was replaced while shown.
type Stamp = Option<(u64, std::time::SystemTime)>;

fn stamp(archive: &Path) -> Stamp {
    let meta = std::fs::metadata(archive).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

/// What became of a file being opened.
enum Opened {
    Done,
    /// The window closed first: nothing was opened and nothing is left.
    Dropped,
    /// The archive changed on disk since it was listed.
    Changed,
    Failed {
        wrong_password: bool,
        message: String,
    },
}

/// Where the viewers' scratch folders go.
#[cfg(not(test))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "the test build's has none until a test sets one"
)]
fn scratch_root() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(SCRATCH_DIR))
}

/// Tests never touch the real %TEMP% folder: one that opens viewers points this at its own.
#[cfg(test)]
pub(crate) static TEST_ROOT: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);

#[cfg(test)]
fn scratch_root() -> Option<PathBuf> {
    TEST_ROOT.lock().clone()
}

impl Explorer {
    /// Opens `path` the way the setting says when it is an archive (true), or leaves it to be
    /// handed to Windows (false).
    pub(crate) fn open_archive_in_arke(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let Some(kind) = path
            .file_name()
            .and_then(|n| archive_kind(&n.to_string_lossy()))
        else {
            return false;
        };
        // Upstream's "Open archives as folders" is off unless the user asked for it: it goes first.
        if crate::prefs::archives_as_folders() {
            return false;
        }
        let how = crate::settings::SettingsStore::global(cx)
            .read(cx)
            .settings
            .archive_open;
        match how {
            ArchiveOpen::Windows => false,
            ArchiveOpen::Browse => {
                // Read locally only: a server's archive goes to its app as before.
                if !matches!(kind, ArchiveKind::Zip | ArchiveKind::SevenZip)
                    || arke_core::remote::is_remote(path)
                {
                    return false;
                }
                let (services, archive) = (self.services.clone(), path.to_path_buf());
                let explorer = cx.weak_entity();
                // Opened once the click or key press that asked for it is done with this window.
                cx.defer(move |cx| {
                    open(services, archive, kind, explorer, cx);
                });
                true
            }
            ArchiveOpen::Extract => {
                // Extracting puts the new folder in the folder shown, so only an archive there.
                let here = !self.search.mode
                    && self
                        .model
                        .as_ref()
                        .is_some_and(|m| path.parent() == Some(m.path.as_path()));
                if here {
                    self.extract_archive(path.to_path_buf(), false, None, cx);
                }
                here
            }
        }
    }

    /// Whether "Extract all" from a viewer of `archive` can extract it here: it is in the folder
    /// this tab shows.
    fn can_extract_here(&self, archive: &Path) -> bool {
        !self.search.mode
            && self
                .model
                .as_ref()
                .is_some_and(|m| archive.parent() == Some(m.path.as_path()))
    }
}

/// Opens a viewer window for `archive`.
pub(crate) fn open(
    services: Services,
    archive: PathBuf,
    kind: ArchiveKind,
    explorer: WeakEntity<Explorer>,
    cx: &mut App,
) -> Option<gpui::WindowHandle<ArchiveViewer>> {
    let title = window_title(&archive);
    let display = cx.active_window().and_then(|handle| {
        handle
            .update(cx, |_, window, cx| window.display(cx).map(|d| d.id()))
            .ok()
            .flatten()
    });
    let fresh = size(
        gpui::px(f32::from(theme::scaled_px(640.))),
        gpui::px(f32::from(theme::scaled_px(520.))),
    );
    let bounds = gpui::Bounds::centered(display, fresh, cx);
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: display,
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            focus: true,
            window_min_size: Some(size(
                gpui::px(f32::from(theme::scaled_px(420.))),
                gpui::px(f32::from(theme::scaled_px(320.))),
            )),
            window_background: if theme::mica() {
                gpui::WindowBackgroundAppearance::MicaBackdrop
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            },
            ..Default::default()
        },
        move |window, cx| {
            if let Some(hwnd) = crate::shell::window_ref(window) {
                crate::platform::sys::label_app_window(hwnd);
            }
            cx.new(|cx| ArchiveViewer::new(services, archive, kind, explorer, window, cx))
        },
    );
    match opened {
        Ok(handle) => Some(handle),
        Err(err) => {
            log::error!("cannot open the archive viewer: {err:#}");
            None
        }
    }
}

fn window_title(archive: &Path) -> String {
    archive.file_name().map_or_else(
        || archive.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Where the listing is.
enum Load {
    Loading,
    /// The names are encrypted: nothing to show before the password.
    Locked,
    Ready(Arc<Contents>),
    Failed(String),
}

/// The password bar, shown while one is needed and not known.
struct Ask {
    input: Entity<TextInput>,
    /// The last one didn't open the archive.
    wrong: bool,
    /// Being checked.
    checking: bool,
    /// What the rules did.
    rules: crate::archive_rules::RulesNote,
    _events: Subscription,
}

/// The line under the list: a file being opened, or what went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Status {
    Opening(String),
    Error(String),
}

pub(crate) struct ArchiveViewer {
    archive: PathBuf,
    kind: ArchiveKind,
    services: Services,
    explorer: WeakEntity<Explorer>,
    focus: FocusHandle,
    load: Load,
    _subscriptions: Vec<gpui::Subscription>,
    /// A password that opens it (checked), once known.
    password: Option<String>,
    ask: Option<Ask>,
    /// The folder shown (`""` for the top).
    folder: String,
    rows: Vec<Child>,
    cursor: Option<usize>,
    scroll: UniformListScrollHandle,
    scrollbar: crate::scrollbar::ScrollbarDrag,
    status: Option<Status>,
    /// The rule whose password opened it, said above the list.
    rules_found: Option<String>,
    /// Where opened files go; made with the first listing, removed when this is dropped.
    scratch: Option<Scratch>,
    /// The archive as it was listed.
    listed: Stamp,
    /// Set when the window goes: a file still being extracted stops, and isn't opened.
    closed: Arc<std::sync::atomic::AtomicBool>,
    /// Asked for where there was no window at hand; done at the next frame.
    focus_password: bool,
    focus_list: bool,
    close_requested: bool,
}

impl ArchiveViewer {
    fn new(
        services: Services,
        archive: PathBuf,
        kind: ArchiveKind,
        explorer: WeakEntity<Explorer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Light or dark, the accent and the material, as the main window has them.
        crate::workspace::apply_theme(window, cx);
        // In the Tab cycle with the buttons, or Tab would leave the list for good.
        let focus = cx.focus_handle().tab_stop(true);
        window.focus(&focus, cx);
        let mut subscriptions = vec![
            cx.observe_window_appearance(window, |_, window, cx| {
                crate::workspace::apply_theme(window, cx);
                window.refresh();
            }),
            // A control that goes away with the keyboard on it (the password bar once unlocked)
            // leaves nothing focused, and then Tab has nowhere to start.
            cx.on_focus_lost(window, |this, window, cx| {
                crate::workspace::focus_lost(window);
                window.focus(&this.focus, cx);
            }),
        ];
        // The size units.
        subscriptions.extend(crate::redraw::follow(crate::redraw::Stores::SETTINGS, cx));
        let mut this = Self {
            _subscriptions: subscriptions,
            archive,
            kind,
            services,
            explorer,
            focus,
            load: Load::Loading,
            password: None,
            ask: None,
            folder: String::new(),
            rows: Vec::new(),
            cursor: None,
            scroll: UniformListScrollHandle::new(),
            scrollbar: crate::scrollbar::ScrollbarDrag::default(),
            status: None,
            rules_found: None,
            scratch: None,
            listed: None,
            closed: Arc::default(),
            focus_password: false,
            focus_list: false,
            close_requested: false,
        };
        this.start_loading(cx);
        this
    }

    /// Reads the listing (and makes the scratch folder) in the background; a protected archive
    /// has the rules try their passwords too.
    fn start_loading(&mut self, cx: &mut Context<Self>) {
        let (archive, kind) = (self.archive.clone(), self.kind);
        let shell = Arc::clone(&self.services.shell);
        let (tx, rx) = flume::bounded(1);
        let make_scratch = self.scratch.is_none();
        spawn_thread("archive-view-load", move || {
            let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
            // Arke may run for weeks: what earlier viewers left (a file still open when one
            // closed) goes now rather than at the next start.
            let scratch = scratch_root().filter(|_| make_scratch).and_then(|root| {
                browse::sweep(&root, SETTLED);
                Scratch::new(&root).ok()
            });
            let listed = stamp(&archive);
            let mut listing = browse::contents(&archive, kind, None, &decode);
            let needs = matches!(listing, Err(ArchiveError::Encrypted))
                || listing.as_ref().is_ok_and(|c| c.encrypted);
            let hit = if needs {
                crate::archive_rules::look_up(&archive, kind)
            } else {
                arke_core::archive_rules::RuleHit::default()
            };
            if let (Err(ArchiveError::Encrypted), Some(found)) = (&listing, &hit.found) {
                listing = browse::contents(&archive, kind, Some(&found.password), &decode);
            }
            let _ = tx.send((listing, hit, scratch, listed));
        });
        cx.spawn(async move |this, cx| {
            let Ok((listing, hit, scratch, listed)) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if scratch.is_some() {
                    this.scratch = scratch;
                }
                this.listed = listed;
                this.loaded(listing, hit, cx);
            });
        })
        .detach();
    }

    fn loaded(
        &mut self,
        listing: Result<Contents, ArchiveError>,
        hit: arke_core::archive_rules::RuleHit,
        cx: &mut Context<Self>,
    ) {
        let found = hit.found.as_ref().map(|c| c.password.clone());
        match listing {
            Ok(contents) => {
                // The rules checked theirs against this archive already.
                self.password = found;
                self.show(Arc::new(contents));
            }
            Err(ArchiveError::Encrypted) => self.load = Load::Locked,
            Err(e) => self.load = Load::Failed(e.to_string()),
        }
        let protected = matches!(self.load, Load::Locked)
            || matches!(&self.load, Load::Ready(c) if c.encrypted);
        if protected && self.password.is_none() {
            self.ask_password(hit, cx);
        } else if self.password.is_some() {
            self.rules_found = hit.found.map(|f| f.rule);
        }
        cx.notify();
    }

    fn show(&mut self, contents: Arc<Contents>) {
        self.load = Load::Ready(contents);
        self.enter(String::new());
    }

    /// Shows `folder` of the archive, the cursor on its first row.
    fn enter(&mut self, folder: String) {
        let Load::Ready(contents) = &self.load else {
            return;
        };
        self.rows = browse::children(&contents.items, &folder);
        self.folder = folder;
        self.cursor = (!self.rows.is_empty()).then_some(0);
        self.scroll.scroll_to_item(0, gpui::ScrollStrategy::Top);
    }

    fn ask_password(&mut self, hit: arke_core::archive_rules::RuleHit, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            let mut input = TextInput::new("", cx).key_stop();
            input.set_masked(true, cx);
            input
        });
        let events = cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Confirm => this.submit_password(cx),
            InputEvent::Cancel => {
                this.close_requested = true;
                cx.notify();
            }
            InputEvent::Changed => {
                if let Some(ask) = &mut this.ask
                    && std::mem::take(&mut ask.wrong)
                {
                    cx.notify();
                }
            }
        });
        self.ask = Some(Ask {
            input,
            wrong: false,
            checking: false,
            rules: crate::archive_rules::RulesNote { hit, opened: false },
            _events: events,
        });
        self.focus_password = true;
    }

    /// Checks the password typed in the background and takes it if it opens the archive.
    fn submit_password(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = &mut self.ask else {
            return;
        };
        let typed = ask.input.read(cx).text().to_owned();
        if typed.is_empty() || ask.checking {
            return;
        }
        ask.checking = true;
        ask.wrong = false;
        let (archive, kind) = (self.archive.clone(), self.kind);
        let locked = matches!(self.load, Load::Locked);
        let shell = Arc::clone(&self.services.shell);
        let (tx, rx) = flume::bounded(1);
        let password = typed.clone();
        spawn_thread("archive-view-password", move || {
            let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
            let result = if locked {
                browse::contents(&archive, kind, Some(&password), &decode).map(Some)
            } else if arke_core::archive::password_opens(&archive, kind, &password) {
                Ok(None)
            } else {
                Err(ArchiveError::WrongPassword)
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(contents) => {
                        this.password = Some(typed);
                        this.ask = None;
                        this.focus_list = true;
                        if let Some(contents) = contents {
                            this.show(Arc::new(contents));
                        }
                    }
                    Err(ArchiveError::WrongPassword) => {
                        if let Some(ask) = &mut this.ask {
                            ask.checking = false;
                            ask.wrong = true;
                            ask.input.update(cx, |input, cx| input.set_text("", cx));
                        }
                    }
                    Err(e) => {
                        if let Some(ask) = &mut this.ask {
                            ask.checking = false;
                        }
                        this.status = Some(Status::Error(e.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens row `ix`: a folder is entered, a file extracted on its own and handed to its app.
    fn open_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(child) = self.rows.get(ix).cloned() else {
            return;
        };
        if child.is_dir {
            let folder = if self.folder.is_empty() {
                child.name
            } else {
                format!("{}/{}", self.folder, child.name)
            };
            self.enter(folder);
            self.status = None;
            cx.notify();
            return;
        }
        let Some(index) = child.index else {
            return;
        };
        if self.ask.is_some() {
            // The password first; the field says so.
            self.status = Some(Status::Error(
                t!("archive_viewer.password_first").into_owned(),
            ));
            self.focus_password = true;
            cx.notify();
            return;
        }
        let Some(scratch) = &mut self.scratch else {
            self.status = Some(Status::Error(t!("archive_viewer.no_scratch").into_owned()));
            cx.notify();
            return;
        };
        let dest = scratch.next_slot();
        let (archive, kind, password) = (self.archive.clone(), self.kind, self.password.clone());
        let shell = Arc::clone(&self.services.shell);
        let (closed, listed) = (Arc::clone(&self.closed), self.listed);
        self.status = Some(Status::Opening(child.name));
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        spawn_thread("archive-view-open", move || {
            let decode = |bytes: &[u8]| shell.decode_ansi(bytes);
            // Opened by its place in the listing: a replaced archive could have another file there.
            let result = if stamp(&archive) == listed {
                match browse::extract_one(
                    &archive,
                    kind,
                    index,
                    password.as_deref(),
                    &dest,
                    &closed,
                    &decode,
                ) {
                    Ok(Some(path)) if !closed.load(std::sync::atomic::Ordering::Relaxed) => {
                        match shell.open(&path, None) {
                            Ok(()) => Opened::Done,
                            Err(e) => Opened::Failed {
                                wrong_password: false,
                                message: e.to_string(),
                            },
                        }
                    }
                    // The window closed while it was written: its scratch folder may be made
                    // again by the write, after the window removed it.
                    Ok(_) => {
                        if let Some(dir) = dest.parent() {
                            browse::remove_tree(dir);
                        }
                        Opened::Dropped
                    }
                    Err(e) => Opened::Failed {
                        wrong_password: matches!(e, ArchiveError::WrongPassword),
                        message: e.to_string(),
                    },
                }
            } else {
                Opened::Changed
            };
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv_async().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Opened::Done | Opened::Dropped => this.status = None,
                    Opened::Changed => this.reload(cx),
                    Opened::Failed {
                        wrong_password,
                        message,
                    } => {
                        this.status = Some(Status::Error(message));
                        // A password that passed the quick check but not the data: asked again.
                        if wrong_password {
                            this.password = None;
                            this.ask_password(arke_core::archive_rules::RuleHit::default(), cx);
                            if let Some(ask) = &mut this.ask {
                                ask.wrong = true;
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads the archive again after it changed on disk, and says so; what it knew of the old one
    /// (the password, the folder shown) goes.
    fn reload(&mut self, cx: &mut Context<Self>) {
        self.load = Load::Loading;
        self.rows.clear();
        self.cursor = None;
        self.folder.clear();
        self.password = None;
        self.ask = None;
        self.rules_found = None;
        self.status = Some(Status::Error(t!("archive_viewer.changed").into_owned()));
        self.start_loading(cx);
        cx.notify();
    }

    fn up(&mut self, cx: &mut Context<Self>) {
        if self.folder.is_empty() {
            return;
        }
        let left = self
            .folder
            .rsplit_once('/')
            .map(|(up, name)| (up.to_owned(), name.to_owned()));
        let (parent, name) = left.unwrap_or_else(|| (String::new(), self.folder.clone()));
        self.enter(parent);
        // Back on the folder just left, as File Explorer does.
        if let Some(at) = self.rows.iter().position(|r| r.is_dir && r.name == name) {
            self.cursor = Some(at);
            self.scroll
                .scroll_to_item(at, gpui::ScrollStrategy::Nearest);
        }
        self.status = None;
        cx.notify();
    }

    fn step(&mut self, to: Step, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let at = self.cursor.unwrap_or(0);
        let next = match to {
            Step::Prev => at.saturating_sub(1),
            Step::Next => (at + 1).min(last),
            Step::First => 0,
            Step::Last => last,
        };
        self.cursor = Some(next);
        self.scroll
            .scroll_to_item(next, gpui::ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Extracts the whole archive as "Extract to <name>" does, with the password known, and
    /// closes the viewer; the tab it came from must still show the archive's folder.
    fn extract_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (archive, password) = (self.archive.clone(), self.password.clone());
        let done = self
            .explorer
            .update(cx, |explorer, cx| {
                if !explorer.can_extract_here(&archive) {
                    return false;
                }
                explorer.extract_archive(archive, false, password, cx);
                true
            })
            .unwrap_or(false);
        if done {
            window.remove_window();
        } else {
            let folder = self
                .archive
                .parent()
                .map_or_else(String::new, |p| p.display().to_string());
            self.status = Some(Status::Error(
                t!("archive_viewer.extract_elsewhere", folder = folder).into_owned(),
            ));
            cx.notify();
        }
    }
}

impl Drop for ArchiveViewer {
    fn drop(&mut self) {
        // Before `scratch` goes with the fields.
        self.closed
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Clone, Copy)]
enum Step {
    Prev,
    Next,
    First,
    Last,
}

/// What the title says, and what the list is read as.
fn location(archive: &Path, folder: &str) -> String {
    let name = window_title(archive);
    if folder.is_empty() {
        name
    } else {
        format!("{name} › {}", folder.replace('/', " › "))
    }
}
