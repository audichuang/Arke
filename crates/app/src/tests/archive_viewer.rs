//! The archive viewer (fork): a double click on a zip browses it in a window of its own, a file
//! opened from it is extracted on its own into a scratch folder that goes when the window closes,
//! a protected one takes the rules' password or asks once, and the setting can still hand archives
//! to Windows.

use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, WindowHandle};

use super::screen::{self, Screen};
use super::*;
use crate::archive_viewer::{ArchiveOpen, ArchiveViewer, TEST_ROOT};

/// The fixtures' a.txt.
fn body() -> Vec<u8> {
    b"Arke reads this back unchanged. ".repeat(500)
}

/// A folder of the test's own as the viewers' scratch root while held, and none after.
struct Root(tempfile::TempDir);

impl Root {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        *TEST_ROOT.lock() = Some(dir.path().to_path_buf());
        Self(dir)
    }

    /// The scratch folders in it.
    fn folders(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.0.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        *TEST_ROOT.lock() = None;
    }
}

/// Points the archive password rules at `text` (or a missing file) while held.
/// Holds the folder of the rules file until the test ends.
struct Rules(#[expect(dead_code, reason = "kept for its Drop")] tempfile::TempDir);

impl Rules {
    fn new(text: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("archive_passwords.txt");
        if let Some(text) = text {
            std::fs::write(&path, text).unwrap();
        }
        *crate::archive_rules::TEST_RULES.lock() = Some(path);
        Self(dir)
    }
}

impl Drop for Rules {
    fn drop(&mut self) {
        *crate::archive_rules::TEST_RULES.lock() = None;
    }
}

/// A folder holding `plain.zip` (docs/a.txt "alpha", b.txt "beta") or a copy of an AES fixture
/// (password "secret").
fn sandbox(name: &str) -> (PathBuf, tempfile::TempDir) {
    use std::io::Write as _;
    let guard = tempfile::Builder::new()
        .prefix("arke-archive-viewer-")
        .tempdir()
        .unwrap();
    let sandbox = guard.path().to_path_buf();
    if name == "plain.zip" {
        let mut zip = zip::ZipWriter::new(std::fs::File::create(sandbox.join(name)).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("docs/a.txt", opts).unwrap();
        zip.write_all(b"alpha").unwrap();
        zip.start_file("b.txt", opts).unwrap();
        zip.write_all(b"beta").unwrap();
        zip.finish().unwrap();
    } else {
        // A 7z with its names encrypted too, or a zip with its data only.
        let fixture = if Path::new(name).extension().is_some_and(|e| e == "7z") {
            "aes-names.7z"
        } else {
            "aes.zip"
        };
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(r"..\core\src\archive\tests\fixtures")
            .join(fixture);
        std::fs::copy(fixture, sandbox.join(name)).unwrap();
    }
    (sandbox, guard)
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    sandbox: &Path,
    name: &str,
    shell: &Arc<FakeShell>,
) -> (Entity<Explorer>, &'a mut VisualTestContext) {
    let fs = FakeFs::new();
    fs.insert_dir(sandbox, vec![file(name, 300)]);
    let dir = sandbox.to_string_lossy().into_owned();
    let (ws, cx) = setup_workspace_with(cx, fs, Arc::clone(shell), &dir);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(&dir));
    (view, cx)
}

fn double_click(cx: &mut VisualTestContext, name: &str) {
    // A test-only leak: the selector must be 'static.
    let selector: &'static str = Box::leak(format!("name:{name}").into_boxed_str());
    let at = cx
        .debug_bounds(selector)
        .expect("the row is drawn")
        .center();
    for click_count in [1, 2] {
        cx.simulate_event(MouseDownEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: at,
            modifiers: Modifiers::none(),
            button: MouseButton::Left,
            click_count,
        });
        cx.run_until_parked();
    }
}

fn viewers(cx: &VisualTestContext) -> Vec<WindowHandle<ArchiveViewer>> {
    cx.windows()
        .into_iter()
        .filter_map(|w| w.downcast::<ArchiveViewer>())
        .collect()
}

fn wait(
    cx: &mut VisualTestContext,
    what: &str,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The viewer window a double click opened, with a screen reader on it.
fn the_viewer(cx: &mut VisualTestContext) -> VisualTestContext {
    wait(cx, "the viewer window", |cx| viewers(cx).len() == 1);
    let mut vcx = VisualTestContext::from_window(viewers(cx)[0].into(), &cx.cx);
    screen::connect(&mut vcx);
    vcx
}

/// The rows the viewer shows, top to bottom, by name (a row reads "name, size").
fn rows(vcx: &mut VisualTestContext) -> Vec<String> {
    Screen::read(vcx)
        .in_order()
        .into_iter()
        .filter(|n| n.role() == "ListBoxOption")
        .map(|n| n.label().split(", ").next().unwrap_or_default().to_owned())
        .collect()
}

fn shows(vcx: &mut VisualTestContext, text: &str) -> bool {
    Screen::read(vcx).find(text).is_some()
}

fn asks_password(vcx: &mut VisualTestContext) -> bool {
    shows(vcx, &t!("archive_viewer.password_ok"))
}

/// A screen reader reads the window as a dialog named after the archive from the start.
#[gpui::test]
fn a_screen_reader_is_in_the_viewer_from_the_start(cx: &mut TestAppContext) {
    let _root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    let screen = Screen::read(&mut vcx);
    let on = screen.focus_holder().expect("something has the focus");
    assert_eq!(on.role(), "Dialog");
    assert_eq!(on.label(), "plain.zip");
}

/// By default a double click browses the zip instead of handing it to Windows. Folders come first,
/// Enter opens a file (extracted alone, read-only, outside the archive's folder) or a folder,
/// Backspace goes back up onto it, and Esc closes the window and takes the scratch folder with it.
#[gpui::test]
fn a_double_click_browses_a_zip_and_opens_its_files(cx: &mut TestAppContext) {
    let root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    assert_eq!(rows(&mut vcx), ["docs", "b.txt"]);
    assert!(shell.opened.lock().is_empty(), "not handed to Windows");
    assert_eq!(root.folders().len(), 1, "one scratch folder");

    vcx.simulate_keystrokes("down enter");
    wait(&mut vcx, "b.txt opened", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock()[0].clone();
    assert_eq!(opened.file_name().unwrap(), "b.txt");
    assert!(opened.starts_with(root.0.path()), "{}", opened.display());
    assert_eq!(std::fs::read(&opened).unwrap(), b"beta");
    assert!(std::fs::metadata(&opened).unwrap().permissions().readonly());
    let names: Vec<_> = std::fs::read_dir(&sandbox)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["plain.zip"], "nothing extracted next to it");

    vcx.simulate_keystrokes("up enter");
    assert_eq!(rows(&mut vcx), ["a.txt"]);
    assert!(shows(&mut vcx, "plain.zip › docs"), "where it is");
    vcx.simulate_keystrokes("backspace");
    assert_eq!(rows(&mut vcx), ["docs", "b.txt"]);
    let screen = Screen::read(&mut vcx);
    let docs = screen
        .with_role("ListBoxOption")
        .find(|n| n.label() == "docs")
        .expect("docs is shown");
    assert_eq!(docs.selected(), Some(true), "back on docs");

    vcx.simulate_keystrokes("escape");
    wait(cx, "the window to close", |cx| viewers(cx).is_empty());
    wait(cx, "the scratch folder to go", |_| {
        root.folders().is_empty()
    });
}

/// Opens b.txt, then closes the viewer with the button labelled `button`: the window goes and
/// so does the scratch folder holding the file.
fn closing_takes_the_scratch_folder(cx: &mut TestAppContext, button: &str) {
    let root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    vcx.simulate_keystrokes("down enter");
    wait(&mut vcx, "b.txt opened", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock()[0].clone();
    assert!(opened.exists());
    screen::click(&mut vcx, button);
    wait(cx, "the window to close", |cx| viewers(cx).is_empty());
    wait(cx, "the scratch folder to go", |_| {
        root.folders().is_empty()
    });
    assert!(!opened.exists());
}

/// The Close button at the bottom cleans up as Esc does.
#[gpui::test]
fn the_close_button_takes_the_scratch_folder(cx: &mut TestAppContext) {
    closing_takes_the_scratch_folder(cx, &t!("archive_viewer.close"));
}

/// So does the X in the title bar (the way a screen reader presses it; the mouse goes through
/// Windows, which the end-to-end script on the runner clicks for real).
#[gpui::test]
fn the_title_bar_x_takes_the_scratch_folder(cx: &mut TestAppContext) {
    closing_takes_the_scratch_folder(cx, &t!("window.close"));
}

/// A protected zip whose rule finds its password lists and opens without asking, and says which
/// rule it was.
#[gpui::test]
fn the_rules_password_opens_a_protected_zip_without_asking(cx: &mut TestAppContext) {
    let _root = Root::new();
    let _rules = Rules::new(Some(
        "[from name]\nmatch = ^rule-(\\w+)\\.zip$\npassword = ${1}\n",
    ));
    let (sandbox, _guard) = sandbox("rule-secret.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "rule-secret.zip", &shell);
    double_click(cx, "rule-secret.zip");
    let mut vcx = the_viewer(cx);
    let found = t!("archive_rules.found", rule = "from name").into_owned();
    wait(&mut vcx, "the rule's password taken", |vcx| {
        shows(vcx, &found)
    });
    assert!(!asks_password(&mut vcx));
    assert_eq!(rows(&mut vcx), ["a.txt"]);
    vcx.simulate_keystrokes("enter");
    wait(&mut vcx, "a.txt opened", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock()[0].clone();
    assert_eq!(std::fs::read(opened).unwrap(), body());
}

/// With no rule for it, the password is asked in the window; a wrong one is said and not taken, the
/// right one opens the files.
#[gpui::test]
fn a_typed_password_is_checked_before_it_is_taken(cx: &mut TestAppContext) {
    let _root = Root::new();
    let _rules = Rules::new(None);
    let (sandbox, _guard) = sandbox("secret.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "secret.zip", &shell);
    double_click(cx, "secret.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the password asked", asks_password);
    let wrong = t!("archive_password.wrong").into_owned();
    vcx.simulate_input("nope");
    vcx.simulate_keystrokes("enter");
    wait(&mut vcx, "said wrong", |vcx| shows(vcx, &wrong));
    // Backspace in the field deletes a character; it doesn't go up a folder.
    vcx.simulate_input("secretx");
    vcx.simulate_keystrokes("backspace enter");
    wait(&mut vcx, "taken", |vcx| !asks_password(vcx));
    vcx.simulate_keystrokes("enter");
    wait(&mut vcx, "a.txt opened", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock()[0].clone();
    assert_eq!(std::fs::read(opened).unwrap(), body());
    let opening = t!("archive_viewer.opening", name = "a.txt").into_owned();
    wait(&mut vcx, "the status line cleared", |vcx| {
        !shows(vcx, &opening)
    });
}

/// "Extract all" extracts the archive next to it, as "Extract to <name>" does, and closes the window.
#[gpui::test]
fn extract_all_extracts_next_to_it(cx: &mut TestAppContext) {
    let _root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    screen::click(&mut vcx, &t!("archive_viewer.extract_all"));
    wait(cx, "the window to close", |cx| viewers(cx).is_empty());
    let a = sandbox.join("plain").join("docs").join("a.txt");
    // Written on another thread: read it once it is all there.
    wait(cx, "extracted", |_| {
        std::fs::read(&a).is_ok_and(|d| d == b"alpha")
    });
}

/// The setting still hands archives to the app Windows has for them.
#[gpui::test]
fn the_setting_can_hand_archives_to_windows(cx: &mut TestAppContext) {
    let _root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(|st| st.archive_open = ArchiveOpen::Windows, cx);
        });
    });
    cx.run_until_parked();
    double_click(cx, "plain.zip");
    wait(cx, "handed to Windows", |_| !shell.opened.lock().is_empty());
    assert_eq!(*shell.opened.lock(), [sandbox.join("plain.zip")]);
    assert!(viewers(cx).is_empty(), "no viewer");
}

/// A 7z whose names are encrypted shows nothing until the password, says a wrong one like a zip
/// does, and lists and opens with the right one.
#[gpui::test]
fn a_7z_with_hidden_names_lists_once_the_password_is_given(cx: &mut TestAppContext) {
    let _root = Root::new();
    let _rules = Rules::new(None);
    let (sandbox, _guard) = sandbox("names.7z");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "names.7z", &shell);
    double_click(cx, "names.7z");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the password asked", asks_password);
    assert!(shows(&mut vcx, &t!("archive_viewer.locked")));
    assert!(rows(&mut vcx).is_empty());
    vcx.simulate_input("nope");
    vcx.simulate_keystrokes("enter");
    let wrong = t!("archive_password.wrong").into_owned();
    wait(&mut vcx, "said wrong", |vcx| shows(vcx, &wrong));
    vcx.simulate_input("secret");
    vcx.simulate_keystrokes("enter");
    wait(&mut vcx, "listed", |vcx| !rows(vcx).is_empty());
    assert_eq!(rows(&mut vcx), ["docs", "b.txt"]);
    vcx.simulate_keystrokes("down enter");
    wait(&mut vcx, "b.txt opened", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock()[0].clone();
    assert_eq!(std::fs::read(opened).unwrap(), b"second");
}

/// An archive replaced on disk while it is shown (a sync tool, a new download) is read again
/// instead of opening whatever file now sits where the clicked one was.
#[gpui::test]
fn a_replaced_archive_is_read_again_before_a_file_opens(cx: &mut TestAppContext) {
    use std::io::Write as _;
    let _root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    {
        let mut zip =
            zip::ZipWriter::new(std::fs::File::create(sandbox.join("plain.zip")).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("other.txt", opts).unwrap();
        zip.write_all(b"a different archive now").unwrap();
        zip.start_file("z.txt", opts).unwrap();
        zip.write_all(b"z").unwrap();
        zip.finish().unwrap();
    }
    // b.txt, as listed before.
    vcx.simulate_keystrokes("down enter");
    let changed = t!("archive_viewer.changed").into_owned();
    wait(&mut vcx, "said changed", |vcx| shows(vcx, &changed));
    wait(&mut vcx, "read again", |vcx| {
        rows(vcx) == ["other.txt", "z.txt"]
    });
    assert!(shell.opened.lock().is_empty(), "nothing opened");
}

/// 0.12.3-fork.1's switch, still in settings files, changes nothing and leaves the rest read.
#[test]
fn the_old_extract_switch_leaves_the_other_settings_alone() {
    let old: crate::settings::Settings =
        serde_json::from_str(r#"{"extract_on_open": true, "show_subject": true}"#).unwrap();
    assert!(old.show_subject);
    assert_eq!(old.archive_open, ArchiveOpen::Browse);
    let set: crate::settings::Settings =
        serde_json::from_str(r#"{"archive_open": "extract"}"#).unwrap();
    assert_eq!(set.archive_open, ArchiveOpen::Extract);
}

/// Tab walks every control of the window, the buttons at the bottom too, without a mouse.
#[gpui::test]
fn tab_reaches_every_button_of_the_viewer(cx: &mut TestAppContext) {
    let _root = Root::new();
    let _rules = Rules::new(None);
    let (sandbox, _guard) = sandbox("secret.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "secret.zip", &shell);
    double_click(cx, "secret.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the password bar", asks_password);
    // The password field has the keyboard from the start.
    let field = Screen::read(&mut vcx)
        .focus_holder()
        .map(|n| n.id())
        .expect("something has the keyboard");
    let mut reached = Vec::new();
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        if let Some(node) = Screen::read(&mut vcx).focused() {
            reached.push(node.label().to_owned());
        }
    }
    for want in [
        t!("archive_viewer.password_ok"),
        t!("archive_rules.edit"),
        t!("archive_viewer.close"),
    ] {
        assert!(
            reached.iter().any(|r| *r == *want),
            "{want} not in {reached:?}"
        );
    }
    // Back to the field (Tab went on past it), then unlocked: the bar goes and Tab still
    // reaches Extract all.
    let on_field = |vcx: &mut VisualTestContext| {
        Screen::read(vcx)
            .focus_holder()
            .is_some_and(|n| n.id() == field)
    };
    let mut holders = Vec::new();
    for _ in 0..12 {
        if on_field(&mut vcx) {
            break;
        }
        vcx.simulate_keystrokes("tab");
        if let Some(n) = Screen::read(&mut vcx).focus_holder() {
            holders.push(format!("{} {:?}", n.role(), n.label()));
        }
    }
    assert!(
        on_field(&mut vcx),
        "Tab never came back to the password field: {holders:?}"
    );
    vcx.simulate_input("secret");
    vcx.simulate_keystrokes("enter");
    // The password is checked on another thread; Extract all is off until it is taken.
    wait(&mut vcx, "the password taken", |vcx| !asks_password(vcx));
    let extract = t!("archive_viewer.extract_all").into_owned();
    let mut found = false;
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        if Screen::read(&mut vcx)
            .focused()
            .is_some_and(|n| n.label() == extract)
        {
            found = true;
            break;
        }
    }
    assert!(found, "Tab never reached Extract all");
}

/// A file named .zip that isn't one says so, and leaves nothing behind once closed.
#[gpui::test]
fn a_file_that_only_looks_like_a_zip_says_so(cx: &mut TestAppContext) {
    let root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    std::fs::write(sandbox.join("plain.zip"), b"just some text, not a zip").unwrap();
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    let loading = t!("archive_viewer.loading").into_owned();
    wait(&mut vcx, "the error", |vcx| !shows(vcx, &loading));
    assert!(rows(&mut vcx).is_empty());
    assert!(!asks_password(&mut vcx));
    vcx.simulate_keystrokes("enter down end backspace");
    vcx.simulate_keystrokes("escape");
    wait(cx, "the viewer to close", |cx| viewers(cx).is_empty());
    wait(cx, "its scratch folder to go", |_| {
        root.folders().is_empty()
    });
    assert!(shell.opened.lock().is_empty());
}

/// Enter on a button presses it: Tab to Close and Enter closes the window, nothing is opened.
#[gpui::test]
fn enter_on_close_closes_instead_of_opening_the_file(cx: &mut TestAppContext) {
    let root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    // b.txt under the cursor, so a wrongly taken Enter would open it.
    vcx.simulate_keystrokes("down");
    let close = t!("archive_viewer.close").into_owned();
    let mut on_close = false;
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        if Screen::read(&mut vcx)
            .focused()
            .is_some_and(|n| n.label() == close)
        {
            on_close = true;
            break;
        }
    }
    assert!(on_close, "Tab never reached Close");
    vcx.simulate_keystrokes("enter");
    super::dialog_keys::release(&mut vcx, "enter");
    wait(cx, "the viewer to close", |cx| viewers(cx).is_empty());
    wait(cx, "its scratch folder to go", |_| {
        root.folders().is_empty()
    });
    assert!(shell.opened.lock().is_empty(), "nothing opened");
}

/// Tab comes back round to the list, and Enter there opens the file under the cursor again.
#[gpui::test]
fn tab_comes_back_to_the_list(cx: &mut TestAppContext) {
    let _root = Root::new();
    let (sandbox, _guard) = sandbox("plain.zip");
    let shell = Arc::new(FakeShell::default());
    let (_view, cx) = open(cx, &sandbox, "plain.zip", &shell);
    double_click(cx, "plain.zip");
    let mut vcx = the_viewer(cx);
    wait(&mut vcx, "the listing", |vcx| !rows(vcx).is_empty());
    vcx.simulate_keystrokes("down tab");
    let mut back = false;
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        // The window itself holds the keyboard for the list (a screen reader reads its row).
        if Screen::read(&mut vcx)
            .focus_holder()
            .is_some_and(|n| n.role() == "Dialog" && n.label() == "plain.zip")
        {
            back = true;
            break;
        }
    }
    assert!(back, "Tab never came back to the list");
    vcx.simulate_keystrokes("enter");
    super::dialog_keys::release(&mut vcx, "enter");
    wait(&mut vcx, "b.txt to open", |_| {
        !shell.opened.lock().is_empty()
    });
    let opened = shell.opened.lock();
    assert_eq!(opened[0].file_name().unwrap(), "b.txt");
}
