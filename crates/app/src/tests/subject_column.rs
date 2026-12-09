//! GPUI tests for the Details view's Subject column (`explorer/subject.rs`, #495). A file of its
//! own, apart from `tests_columns.rs`, so this fork's change rebases onto upstream cleanly.

use super::*;
use crate::prefs::Col;
use crate::settings::SettingsStore;

/// Fork: the panel's subjects switch writes `subject:""` with the caret inside, takes turns with
/// the contents switch, and finds messages by subject in this folder.
#[gpui::test]
fn subjects_switch_writes_a_subject_term(cx: &mut TestAppContext) {
    let dir = r"C:\subjsw";
    let fs = FakeFs::new();
    let mail = arke_core::outlook_msg::fixtures::message("Invoice 42");
    let other = arke_core::outlook_msg::fixtures::message("Lunch");
    fs.insert_dir(
        dir,
        vec![
            file("a.msg", mail.len() as u64),
            file("b.msg", other.len() as u64),
            file("invoice.txt", 3),
        ],
    );
    fs.set_content(format!(r"{dir}\a.msg"), mail);
    fs.set_content(format!(r"{dir}\b.msg"), other);
    fs.set_content(format!(r"{dir}\invoice.txt"), b"abc".to_vec());
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), dir);
    wait_until(cx, &view, "load", loaded(dir));
    cx.dispatch_action(FocusFilter);
    let query = |cx: &mut VisualTestContext| view.update(cx, |v, _| v.query.clone());
    let subjects = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.update(cx, |v, cx| v.toggle_subjects(window, cx)));
    };
    subjects(cx);
    assert_eq!(query(cx), r#"subject:"""#);
    cx.simulate_input("invoice");
    assert_eq!(
        query(cx),
        r#"subject:"invoice""#,
        "typed between the quotes"
    );
    wait_until_ticking(cx, &view, "subject matches in this folder", |v| {
        view_names(v) == ["a.msg"] && !v.content_searching()
    });
    assert!(
        !view.update(cx, |v, _| v.contents_on()),
        "one switch on at a time"
    );
    cx.update(|window, cx| view.update(cx, |v, cx| v.toggle_contents(window, cx)));
    assert_eq!(
        query(cx),
        r#"content:"invoice""#,
        "the contents switch takes the text"
    );
    subjects(cx);
    assert_eq!(query(cx), r#"subject:"invoice""#);
    subjects(cx);
    assert_eq!(query(cx), "invoice", "off: the text is name text again");
}

fn change_settings(cx: &mut VisualTestContext, f: impl FnOnce(&mut crate::settings::Settings)) {
    cx.update(|_, cx| {
        SettingsStore::global(cx).update(cx, |s, cx| s.update(f, cx));
        // The workspace applies list prefs on settings changes; these tests have no workspace.
        crate::prefs::apply(&SettingsStore::global(cx).read(cx).settings.clone(), cx);
    });
    cx.run_until_parked();
}

/// #495: the Subject column is off by default, and a folder shown without it reads no message.
/// Turned on, an Outlook message's (and an .eml's) row shows its subject once read in the background (the screen
/// reader reads it with the row); other files show nothing and aren't read. Its header doesn't
/// sort (only the messages on screen are read).
#[gpui::test]
fn subject_column_shows_message_subjects_once_read(cx: &mut TestAppContext) {
    let dir = r"C:\subj495";
    let fs = FakeFs::new();
    let mail = arke_core::outlook_msg::fixtures::message("RE: Q3 report");
    // "會議通知" as an RFC 2047 encoded word, as mailers write it.
    let eml = b"From: a@b\r\nSubject: =?UTF-8?B?5pyD6K2w6YCa55+l?=\r\n\r\nbody".to_vec();
    fs.insert_dir(
        dir,
        vec![
            file("note.txt", 5),
            file("mail.msg", mail.len() as u64),
            file("notice.eml", eml.len() as u64),
        ],
    );
    fs.set_content(format!(r"{dir}\mail.msg"), mail);
    fs.set_content(format!(r"{dir}\notice.eml"), eml);
    let (view, cx) = setup(cx, fs, Arc::new(FakeShell::default()), dir);
    wait_until(cx, &view, "load", loaded(dir));
    for _ in 0..3 {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }
    assert_eq!(
        view.update(cx, |v, _| v.subject_reads_for_test()),
        0,
        "no message is read while the column is off"
    );
    let columns = view.update(cx, |v, _| v.header_columns_for_test());
    assert!(columns.iter().all(|(c, ..)| *c != Col::Subject));

    change_settings(cx, |st| st.show_subject = true);
    let columns = view.update(cx, |v, _| v.header_columns_for_test());
    assert!(columns.iter().any(|(c, ..)| *c == Col::Subject));
    assert_eq!(Col::Subject.sort_column(), None);
    let row_read = |cx: &mut VisualTestContext, name: &str| -> Option<String> {
        screen::connect(cx);
        let start = format!("{name}, ");
        screen::Screen::read(cx)
            .with_role("ListBoxOption")
            .map(|n| n.label().to_owned())
            .find(|label| label == name || label.starts_with(&start))
    };
    wait_screen(cx, "subject read", |cx| {
        // The cells are read in the columns' order (#1687), so the subject sits among them.
        row_read(cx, "mail.msg").is_some_and(|row| row.contains(", RE: Q3 report"))
            && row_read(cx, "notice.eml").is_some_and(|row| row.contains(", 會議通知"))
    });
    let note = row_read(cx, "note.txt").expect("note.txt's row is listed");
    assert!(!note.contains("Q3"), "a text file has no subject: {note}");
    assert_eq!(
        view.update(cx, |v, _| v.subject_reads_for_test()),
        2,
        "only the two messages were read"
    );

    change_settings(cx, |st| st.show_subject = false);
    let columns = view.update(cx, |v, _| v.header_columns_for_test());
    assert!(columns.iter().all(|(c, ..)| *c != Col::Subject));
}
