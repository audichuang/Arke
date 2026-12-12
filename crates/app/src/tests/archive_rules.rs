//! Archive password rules (fork): a rule whose password opens the archive fills the password
//! dialog with it, shown, and Enter extracts; rules that don't open it leave the dialog empty and
//! say so; "Password rules…" writes the example file when there is none.

use super::screen::{self, Screen};
use super::*;
use crate::archive_password::{ArchivePasswordDialog, ArchivePasswordEvent};

/// Points the rules at a file of the test's own while held, and back to none after.
struct Rules(tempfile::TempDir);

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

    fn path(&self) -> PathBuf {
        self.0.path().join("archive_passwords.txt")
    }
}

impl Drop for Rules {
    fn drop(&mut self) {
        *crate::archive_rules::TEST_RULES.lock() = None;
    }
}

/// A folder under %TEMP% with `rule-secret.zip`: AES-256, password "secret", holding `a.txt`
/// (the core fixture; tests never encrypt anything).
fn sandbox() -> (PathBuf, tempfile::TempDir) {
    let guard = tempfile::Builder::new()
        .prefix("arke-archive-rules-")
        .tempdir()
        .unwrap();
    let sandbox = guard.path().to_path_buf();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\core\src\archive\tests\fixtures\aes.zip");
    std::fs::copy(fixture, sandbox.join("rule-secret.zip")).unwrap();
    (sandbox, guard)
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    sandbox: &Path,
) -> (
    Entity<Workspace>,
    Entity<Explorer>,
    &'a mut VisualTestContext,
) {
    let fs = FakeFs::new();
    fs.insert_dir(sandbox, vec![file("rule-secret.zip", 300)]);
    let dir = sandbox.to_string_lossy().into_owned();
    let (ws, cx) = setup_workspace(cx, fs, &dir);
    let view = ws.update(cx, |ws, _| ws.active_view().clone());
    wait_until(cx, &view, "load", loaded(&dir));
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    screen::connect(cx);
    (ws, view, cx)
}

fn dialog(
    ws: &Entity<Workspace>,
    cx: &mut VisualTestContext,
) -> Option<Entity<ArchivePasswordDialog>> {
    ws.update(cx, |ws, _| ws.archive_password_for_test())
}

/// Right-click, "Extract to folder", and wait for the password dialog.
fn extract_and_wait(ws: &Entity<Workspace>, view: &Entity<Explorer>, cx: &mut VisualTestContext) {
    right_click(view, cx, Some(0));
    run_command(view, cx, MenuCommand::ExtractToFolder);
    let deadline = Instant::now() + Duration::from_secs(20);
    while dialog(ws, cx).is_none() {
        assert!(Instant::now() < deadline, "the password dialog opens");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn a_rule_that_opens_the_archive_fills_the_dialog(cx: &mut TestAppContext) {
    let _rules = Rules::new(Some(concat!(
        "[wrong first]\nmatch = ^rule-(\\w+)\npassword = x${1}\n",
        "[from name]\nmatch = ^rule-(\\w+)\\.zip$\npassword = ${1}\n",
    )));
    let (sandbox, _guard) = sandbox();
    let (ws, view, cx) = open(cx, &sandbox);

    extract_and_wait(&ws, &view, cx);
    let found = t!("archive_rules.found", rule = "from name").into_owned();
    assert!(
        Screen::read(cx).find(&found).is_some(),
        "says which rule found it"
    );
    assert!(
        !sandbox.join("rule-secret").exists(),
        "nothing before it is confirmed"
    );

    // Enter confirms the password as filled in.
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "extracted", |v| {
        v.archives.jobs.is_empty() && v.selection.contains("rule-secret")
    });
    assert!(dialog(&ws, cx).is_none());
    let text = std::fs::read_to_string(sandbox.join("rule-secret").join("a.txt")).unwrap();
    assert!(text.starts_with("Arke reads this back unchanged."));
}

#[gpui::test]
fn rules_that_dont_open_it_leave_the_dialog_to_the_user(cx: &mut TestAppContext) {
    let _rules = Rules::new(Some("[guess]\nmatch = ^rule-\npassword = guess\n"));
    let (sandbox, _guard) = sandbox();
    let (ws, view, cx) = open(cx, &sandbox);

    extract_and_wait(&ws, &view, cx);
    let none = t!("archive_rules.none_opened", count = 1).into_owned();
    assert!(
        Screen::read(cx).find(&none).is_some(),
        "says the rules were tried"
    );
    cx.simulate_input("secret");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "extracted", |v| {
        v.archives.jobs.is_empty() && v.selection.contains("rule-secret")
    });
    assert!(sandbox.join("rule-secret").join("a.txt").exists());
}

#[gpui::test]
fn password_rules_writes_the_example_once(cx: &mut TestAppContext) {
    let rules = Rules::new(None);
    let (sandbox, _guard) = sandbox();
    let (ws, view, cx) = open(cx, &sandbox);

    extract_and_wait(&ws, &view, cx);
    let d = dialog(&ws, cx).unwrap();
    d.update(cx, |_, cx| cx.emit(ArchivePasswordEvent::EditRules));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !rules.path().exists() {
        assert!(Instant::now() < deadline, "the example is written");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // The dialog stays for the password.
    assert!(dialog(&ws, cx).is_some());
    std::thread::sleep(Duration::from_millis(100));
    let example = std::fs::read_to_string(rules.path()).unwrap();
    assert!(example.contains("[公文編號]"), "{example}");
    // Kept as the user leaves it.
    std::fs::write(rules.path(), "# mine\n").unwrap();
    d.update(cx, |_, cx| cx.emit(ArchivePasswordEvent::EditRules));
    std::thread::sleep(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(rules.path()).unwrap(), "# mine\n");
}

/// Settings › File operations opens the same rules, so they can be written before a protected
/// archive turns up: the example is written and the file opened.
#[gpui::test]
fn settings_opens_the_rules(cx: &mut TestAppContext) {
    let rules = Rules::new(None);
    let fs = FakeFs::new();
    fs.insert_dir(r"C:\o", vec![file("a.txt", 1)]);
    let shell = Arc::new(FakeShell::default());
    let (_ws, cx) = setup_workspace_with(cx, fs, Arc::clone(&shell), r"C:\o");
    cx.simulate_resize(gpui::size(gpui::px(1200.), gpui::px(900.)));
    cx.dispatch_action(crate::workspace::OpenSettings);
    cx.run_until_parked();
    settings_category(cx, &t!("settings.page_file_ops"));
    cx.run_until_parked();
    let button = cx
        .debug_bounds("settings-archive-rules")
        .expect("the rules card is drawn");
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    let deadline = Instant::now() + Duration::from_secs(20);
    while shell.opened.lock().is_empty() {
        assert!(Instant::now() < deadline, "the rules file is opened");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*shell.opened.lock(), [rules.path()]);
    let example = std::fs::read_to_string(rules.path()).unwrap();
    assert!(example.contains("[公文編號]"), "{example}");
}

/// With "Extract archives when opened" on, a double click on a zip extracts it, rules and all,
/// instead of handing it to the app Windows has for it.
#[gpui::test]
fn a_double_click_extracts_when_set(cx: &mut TestAppContext) {
    let _rules = Rules::new(Some(
        "[from name]\nmatch = ^rule-(\\w+)\\.zip$\npassword = ${1}\n",
    ));
    let (sandbox, _guard) = sandbox();
    let (ws, view, cx) = open(cx, &sandbox);
    cx.update(|_, cx| {
        crate::settings::SettingsStore::global(cx).update(cx, |s, cx| {
            s.update(
                |st| st.archive_open = crate::archive_viewer::ArchiveOpen::Extract,
                cx,
            );
        });
    });
    cx.run_until_parked();

    let (bounds, row) = view.update(cx, |v, _| (v.list_bounds_for_test(), v.row_height()));
    let at = gpui::point(bounds.left() + gpui::px(60.), bounds.top() + row * 0.5);
    for click_count in [1, 2] {
        cx.simulate_event(gpui::MouseDownEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            button: gpui::MouseButton::Left,
            position: at,
            modifiers: gpui::Modifiers::none(),
            click_count,
        });
        cx.run_until_parked();
    }
    let deadline = Instant::now() + Duration::from_secs(20);
    while dialog(&ws, cx).is_none() {
        assert!(Instant::now() < deadline, "the password dialog opens");
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    let found = t!("archive_rules.found", rule = "from name").into_owned();
    assert!(Screen::read(cx).find(&found).is_some(), "the rule found it");
    cx.simulate_keystrokes("enter");
    wait_until(cx, &view, "extracted", |v| {
        v.archives.jobs.is_empty() && v.selection.contains("rule-secret")
    });
    assert!(sandbox.join("rule-secret").join("a.txt").exists());
}
