//! Fork: `subject:` searches the subfolders' email subjects (`mail_subject`).

use super::*;

#[test]
#[cfg_attr(not(windows), ignore = "written with Windows paths")]
fn subject_search_opens_messages_only_and_shows_the_subject() {
    let fs = FakeFs::new();
    let mut big = file("big.msg");
    // A content search would set a file this big aside.
    big.size = 21 * 1024 * 1024;
    fs.insert_dir(
        r"C:\m",
        vec![dir("sub"), file("note.txt"), file("plain.eml"), big],
    );
    fs.insert_dir(r"C:\m\sub", vec![file("deep.msg")]);
    fs.set_content(r"C:\m\note.txt", b"invoice".to_vec());
    fs.set_content(
        r"C:\m\plain.eml",
        b"Subject: Lunch\r\n\r\ninvoice attached".to_vec(),
    );
    fs.set_content(
        r"C:\m\big.msg",
        arke_formats::outlook_msg::fixtures::message("Invoice with scans"),
    );
    fs.set_content(
        r"C:\m\sub\deep.msg",
        arke_formats::outlook_msg::fixtures::message("Re: INVOICE 42"),
    );
    let (sink, rx) = collect();
    let svc = SearchService::new(fs, sink);
    let g = svc.start(
        PathBuf::from(r"C:\m"),
        false,
        "subject:invoice",
        Clock::default(),
    );
    let r = settle(&rx, g);
    assert!(r.contents);
    let mut found: Vec<(String, String)> = r
        .hits
        .iter()
        .map(|h| (h.rel.to_string(), h.snippet.as_deref().unwrap().to_string()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("big.msg".to_string(), "Invoice with scans".to_string()),
            (r"sub\deep.msg".to_string(), "Re: INVOICE 42".to_string()),
        ],
        "a body or a text file with the word isn't a match; a large message is"
    );
    assert_eq!(r.read, 3, "only the messages are opened");
    // The same text in contents is another search.
    let g = svc.set_query("content:invoice", Clock::default());
    assert_eq!(sorted(&settle(&rx, g)), ["note.txt", "plain.eml"]);
}
