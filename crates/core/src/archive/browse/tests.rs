//! The archive viewer's reading (fork). Like the archive tests, nothing here encrypts: the
//! protected archives are fixtures (password "secret"), and `aes-names.7z` (names encrypted
//! too, holding `docs/a.txt` with the fixtures' body and `b.txt` saying "second") was written once
//! by sevenz-rust2 0.25 outside the tests, and `aes-data.7z` the same with only the data
//! encrypted (7-Zip's default for 7z).

use std::io::Write as _;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::*;

const BODY: &[u8] = b"Arke reads this back unchanged. ";

fn body() -> Vec<u8> {
    BODY.repeat(500)
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/archive/tests/fixtures")
        .join(name)
}

fn plain(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn temp() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("arke-browse-test-")
        .tempdir()
        .unwrap()
}

/// A zip with a folder entry, files under folders it has no entry for, and two files of the
/// same name in different folders.
fn sample_zip(dir: &Path) -> PathBuf {
    let path = dir.join("sample.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    zip.add_directory("docs/", options).unwrap();
    for (name, data) in [
        ("docs/a.txt", &b"first a"[..]),
        ("docs/deep/c.txt", b"c"),
        ("a.txt", b"top a"),
        ("file10.txt", b"10"),
        ("file9.txt", b"9"),
        ("Zeta/z.txt", b"z"),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    path
}

/// [`super::extract_one`] never cancelled.
fn extract_one(
    archive: &Path,
    kind: ArchiveKind,
    index: usize,
    password: Option<&str>,
    dest: &Path,
    decode: &(dyn Fn(&[u8]) -> String + Sync),
) -> Result<PathBuf, ArchiveError> {
    let cancel = AtomicBool::new(false);
    super::extract_one(archive, kind, index, password, dest, &cancel, decode)
        .map(|path| path.expect("not cancelled"))
}

fn names(children: &[Child]) -> Vec<(&str, bool)> {
    children
        .iter()
        .map(|c| (c.name.as_str(), c.is_dir))
        .collect()
}

#[test]
fn a_folder_lists_its_folders_then_its_files_in_natural_order() {
    let dir = temp();
    let zip = sample_zip(dir.path());
    let contents = contents(&zip, ArchiveKind::Zip, None, &plain).unwrap();
    assert!(!contents.encrypted);
    let top = children(&contents.items, "");
    assert_eq!(
        names(&top),
        [
            ("docs", true),
            ("Zeta", true),
            ("a.txt", false),
            ("file9.txt", false),
            ("file10.txt", false),
        ]
    );
    // A folder with an entry of its own carries its index; one only named in paths has none.
    assert!(top[0].index.is_some());
    assert!(top[1].index.is_none());
    assert_eq!(top[2].size, 5);
    assert_eq!(
        names(&children(&contents.items, "docs")),
        [("deep", true), ("a.txt", false)]
    );
    assert_eq!(
        names(&children(&contents.items, "docs/deep")),
        [("c.txt", false)]
    );
    assert!(children(&contents.items, "nowhere").is_empty());
}

#[test]
fn one_file_is_extracted_on_its_own_and_left_read_only() {
    let dir = temp();
    let zip = sample_zip(dir.path());
    let contents = contents(&zip, ArchiveKind::Zip, None, &plain).unwrap();
    let docs = children(&contents.items, "docs");
    let a = docs.iter().find(|c| c.name == "a.txt").unwrap();
    let dest = dir.path().join("one");
    let path = extract_one(
        &zip,
        ArchiveKind::Zip,
        a.index.unwrap(),
        None,
        &dest,
        &plain,
    )
    .unwrap();
    assert_eq!(path, dest.join("a.txt"));
    assert_eq!(fs::read(&path).unwrap(), b"first a");
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
    // Only that file.
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
    // A folder isn't a file to open.
    let folder = children(&contents.items, "")[0].index.unwrap();
    assert!(
        extract_one(
            &zip,
            ArchiveKind::Zip,
            folder,
            None,
            &dir.path().join("f"),
            &plain
        )
        .is_err()
    );
}

#[test]
fn a_protected_zip_lists_without_its_password_and_opens_with_it() {
    let zip = fixture("aes.zip");
    let contents = contents(&zip, ArchiveKind::Zip, None, &plain).unwrap();
    assert!(contents.encrypted);
    let a = contents.items.iter().find(|i| i.path == "a.txt").unwrap();
    let dir = temp();
    let without = extract_one(
        &zip,
        ArchiveKind::Zip,
        a.index,
        None,
        &dir.path().join("1"),
        &plain,
    );
    assert!(
        matches!(without, Err(ArchiveError::Encrypted)),
        "{without:?}"
    );
    let wrong = extract_one(
        &zip,
        ArchiveKind::Zip,
        a.index,
        Some("nope"),
        &dir.path().join("2"),
        &plain,
    );
    assert!(
        matches!(wrong, Err(ArchiveError::WrongPassword)),
        "{wrong:?}"
    );
    let dest = dir.path().join("3");
    let path = extract_one(
        &zip,
        ArchiveKind::Zip,
        a.index,
        Some("secret"),
        &dest,
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read(path).unwrap(), body());
    // Nothing half written is left by the failures.
    assert!(!dir.path().join("2").join("a.txt").exists());
}

/// Only the data encrypted (7-Zip's default): listed without the password, opened with it.
#[test]
fn a_protected_7z_lists_without_its_password_and_opens_with_it() {
    let seven = fixture("aes-data.7z");
    let contents = contents(&seven, ArchiveKind::SevenZip, None, &plain).unwrap();
    assert!(contents.encrypted);
    let a = contents
        .items
        .iter()
        .find(|i| i.path == "docs/a.txt")
        .unwrap();
    let dir = temp();
    let without = extract_one(
        &seven,
        ArchiveKind::SevenZip,
        a.index,
        None,
        dir.path(),
        &plain,
    );
    assert!(
        matches!(without, Err(ArchiveError::Encrypted)),
        "{without:?}"
    );
    let wrong = extract_one(
        &seven,
        ArchiveKind::SevenZip,
        a.index,
        Some("nope"),
        &dir.path().join("w"),
        &plain,
    );
    assert!(
        matches!(wrong, Err(ArchiveError::WrongPassword)),
        "{wrong:?}"
    );
    assert!(!dir.path().join("w").join("a.txt").exists());
    let path = extract_one(
        &seven,
        ArchiveKind::SevenZip,
        a.index,
        Some("secret"),
        &dir.path().join("ok"),
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read(path).unwrap(), body());
}

/// 7-Zip's own protected archive (`aes.7z`, names encrypted) opens with its password.
#[test]
fn seven_zips_own_protected_archive_opens() {
    let seven = fixture("aes.7z");
    let none = contents(&seven, ArchiveKind::SevenZip, None, &plain);
    assert!(matches!(none, Err(ArchiveError::Encrypted)), "{none:?}");
    let contents = contents(&seven, ArchiveKind::SevenZip, Some("secret"), &plain).unwrap();
    let a = contents.items.iter().find(|i| i.path == "a.txt").unwrap();
    let dir = temp();
    let path = extract_one(
        &seven,
        ArchiveKind::SevenZip,
        a.index,
        Some("secret"),
        dir.path(),
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read(path).unwrap(), body());
}

#[test]
fn a_7z_with_encrypted_names_is_listed_only_with_its_password() {
    let seven = fixture("aes-names.7z");
    let none = contents(&seven, ArchiveKind::SevenZip, None, &plain);
    assert!(matches!(none, Err(ArchiveError::Encrypted)), "{none:?}");
    let wrong = contents(&seven, ArchiveKind::SevenZip, Some("nope"), &plain);
    assert!(
        matches!(wrong, Err(ArchiveError::WrongPassword)),
        "{wrong:?}"
    );
    let contents = contents(&seven, ArchiveKind::SevenZip, Some("secret"), &plain).unwrap();
    assert!(contents.encrypted);
    assert_eq!(
        names(&children(&contents.items, "")),
        [("docs", true), ("b.txt", false)]
    );
    let dir = temp();
    for (path, want) in [("docs/a.txt", body()), ("b.txt", b"second".to_vec())] {
        let item = contents.items.iter().find(|i| i.path == path).unwrap();
        let dest = dir.path().join(item.index.to_string());
        let out = extract_one(
            &seven,
            ArchiveKind::SevenZip,
            item.index,
            Some("secret"),
            &dest,
            &plain,
        )
        .unwrap();
        assert_eq!(fs::read(out).unwrap(), want, "{path}");
    }
}

/// A file deep in a solid block, and one in a block of its own after it, each come out whole.
#[test]
fn any_file_of_a_7z_comes_out_whole() {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    let dir = temp();
    let seven = dir.path().join("s.7z");
    let mut writer = ArchiveWriter::create(&seven).unwrap();
    let solid: Vec<(String, Vec<u8>)> = (0..5)
        .map(|n| {
            (
                format!("solid/{n}.txt"),
                format!("solid {n} ").repeat(200).into_bytes(),
            )
        })
        .collect();
    let entries = solid
        .iter()
        .map(|(name, _)| ArchiveEntry::new_file(name))
        .collect::<Vec<_>>();
    writer
        .push_archive_entries(
            entries,
            solid
                .iter()
                .map(|(_, d)| sevenz_rust2::SourceReader::from(&d[..]))
                .collect(),
        )
        .unwrap();
    writer
        .push_archive_entry(ArchiveEntry::new_file("alone.txt"), Some(&b"alone"[..]))
        .unwrap();
    writer
        .push_archive_entry::<&[u8]>(ArchiveEntry::new_file("empty.txt"), None)
        .unwrap();
    writer.finish().unwrap();
    let contents = contents(&seven, ArchiveKind::SevenZip, None, &plain).unwrap();
    assert!(!contents.encrypted);
    let mut wanted: Vec<(String, Vec<u8>)> = solid;
    wanted.push(("alone.txt".into(), b"alone".to_vec()));
    wanted.push(("empty.txt".into(), Vec::new()));
    for (path, data) in wanted.iter().rev() {
        let item = contents.items.iter().find(|i| &i.path == path).unwrap();
        let dest = dir.path().join(format!("out-{}", item.index));
        let out = extract_one(
            &seven,
            ArchiveKind::SevenZip,
            item.index,
            None,
            &dest,
            &plain,
        )
        .unwrap();
        assert_eq!(&fs::read(out).unwrap(), data, "{path}");
    }
}

#[test]
fn a_scratch_folder_goes_when_dropped_read_only_files_and_all() {
    let root = temp();
    let mut scratch = Scratch::new(root.path()).unwrap();
    let (one, two) = (scratch.next_slot(), scratch.next_slot());
    assert_ne!(one, two);
    fs::create_dir_all(&one).unwrap();
    let file = one.join("x.txt");
    fs::write(&file, "x").unwrap();
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();
    let dir = scratch.path().to_path_buf();
    assert!(dir.starts_with(root.path()));
    drop(scratch);
    assert!(!dir.exists());
}

#[test]
fn a_sweep_removes_folders_no_viewer_holds() {
    let root = temp();
    let left = root.path().join("123-left-0");
    fs::create_dir_all(left.join("1")).unwrap();
    fs::write(left.join("1").join("y.txt"), "y").unwrap();
    // Left without its holding file too (a viewer that closed with a file still open).
    let bare = root.path().join("bare");
    fs::create_dir_all(&bare).unwrap();
    sweep(root.path(), Duration::ZERO);
    assert!(!left.exists() && !bare.exists());
}

/// A folder made a moment ago may be a viewer's that doesn't hold it yet.
#[test]
fn a_sweep_leaves_a_folder_just_made() {
    let root = temp();
    let new = root.path().join("456-new-0");
    fs::create_dir_all(&new).unwrap();
    sweep(root.path(), Duration::from_secs(60));
    assert!(new.exists());
}

/// A file still open in its app (locked, as Word does) when the viewer closes keeps its folder;
/// once the app lets go, a later sweep takes it.
#[cfg(windows)]
#[test]
fn a_file_open_when_its_viewer_closes_goes_at_a_later_sweep() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let root = temp();
    let mut scratch = Scratch::new(root.path()).unwrap();
    let slot = scratch.next_slot();
    fs::create_dir_all(&slot).unwrap();
    let file = slot.join("report.docx");
    fs::write(&file, "doc").unwrap();
    let open = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();
    let dir = scratch.path().to_path_buf();
    drop(scratch);
    assert!(file.exists(), "still open in its app");
    sweep(root.path(), Duration::ZERO);
    assert!(file.exists(), "still open in its app");
    drop(open);
    sweep(root.path(), Duration::ZERO);
    assert!(!dir.exists());
}

/// While a viewer is open, a sweep (from another Arke) leaves its folder alone.
#[cfg(windows)]
#[test]
fn a_sweep_leaves_an_open_viewers_folder() {
    let root = temp();
    let mut scratch = Scratch::new(root.path()).unwrap();
    let slot = scratch.next_slot();
    fs::create_dir_all(&slot).unwrap();
    fs::write(slot.join("z.txt"), "z").unwrap();
    sweep(root.path(), Duration::ZERO);
    assert!(slot.join("z.txt").exists());
    drop(scratch);
}

/// A viewer closed while its file is extracted stops it: nothing is written, nothing opened.
#[test]
fn a_cancelled_file_is_not_written() {
    let dir = temp();
    let zip = sample_zip(dir.path());
    let seven = fixture("aes-data.7z");
    let cancel = AtomicBool::new(true);
    for (archive, kind, password) in [
        (&zip, ArchiveKind::Zip, None),
        (&seven, ArchiveKind::SevenZip, Some("secret")),
    ] {
        let listed = contents(archive, kind, password, &plain).unwrap();
        let file = listed.items.iter().find(|i| !i.is_dir).unwrap();
        let dest = dir.path().join(format!("{kind:?}"));
        let out = super::extract_one(archive, kind, file.index, password, &dest, &cancel, &plain);
        assert!(matches!(out, Ok(None)), "{kind:?}: {out:?}");
        let left = fs::read_dir(&dest).map_or(0, Iterator::count);
        assert_eq!(left, 0, "{kind:?}");
    }
}

/// A file taken out of a downloaded archive carries its Mark of the Web, as File Explorer's.
#[cfg(windows)]
#[test]
fn a_file_from_a_downloaded_archive_keeps_its_mark_of_the_web() {
    let dir = temp();
    let zip = sample_zip(dir.path());
    let zone = "[ZoneTransfer]\r\nZoneId=3\r\n";
    let stream = |p: &Path| {
        let mut s = p.as_os_str().to_owned();
        s.push(":Zone.Identifier");
        PathBuf::from(s)
    };
    fs::write(stream(&zip), zone).unwrap();
    let listed = contents(&zip, ArchiveKind::Zip, None, &plain).unwrap();
    let file = listed.items.iter().find(|i| !i.is_dir).unwrap();
    let path = extract_one(
        &zip,
        ArchiveKind::Zip,
        file.index,
        None,
        &dir.path().join("o"),
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(stream(&path)).unwrap(), zone);
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
}

/// A zip written byte by byte: stored entries, names as given (no UTF-8 flag), as old Windows
/// tools wrote them in the system's code page.
fn raw_zip(path: &Path, entries: &[(&[u8], &[u8])]) {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in entries {
        let offset = u32::try_from(out.len()).unwrap();
        let crc = crc32fast::hash(data);
        let (len, name_len) = (
            u32::try_from(data.len()).unwrap(),
            u16::try_from(name.len()).unwrap(),
        );
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        for v in [20_u16, 0, 0, 0, 0x21] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, len, len] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(data);
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        for v in [20_u16, 20, 0, 0, 0, 0x21] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, len, len] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [name_len, 0, 0, 0, 0] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        central.extend_from_slice(&0_u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let (cd_at, cd_len) = (
        u32::try_from(out.len()).unwrap(),
        u32::try_from(central.len()).unwrap(),
    );
    let count = u16::try_from(entries.len()).unwrap();
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    for v in [0_u16, 0, count, count] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_at.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    fs::write(path, out).unwrap();
}

/// Big5 for the few characters the test names use: each ends in 0x5C, the byte of a backslash.
fn big5(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut rest = bytes;
    while let Some((&b, tail)) = rest.split_first() {
        let pair = match (b, tail.first()) {
            (0xB3, Some(0x5C)) => Some('許'),
            (0xA5, Some(0x5C)) => Some('功'),
            (0xBB, Some(0x5C)) => Some('蓋'),
            _ => None,
        };
        if let Some(c) = pair {
            out.push(c);
            rest = &tail[1..];
        } else {
            out.push(char::from(b));
            rest = tail;
        }
    }
    out
}

/// Big5 names whose second byte is a backslash's are one name, not a folder and what is in it.
#[test]
fn a_big5_name_holding_a_backslash_byte_stays_one_file() {
    let dir = temp();
    let path = dir.path().join("big5.zip");
    raw_zip(
        &path,
        &[
            (b"\xB3\x5C", b"one"),
            (b"\xB3\x5C\xA5\x5C\xBB\x5C.txt", b"three"),
        ],
    );
    let contents = contents(&path, ArchiveKind::Zip, None, &big5).unwrap();
    let paths: Vec<(&str, bool)> = contents
        .items
        .iter()
        .map(|i| (i.path.as_str(), i.is_dir))
        .collect();
    assert_eq!(paths, [("許", false), ("許功蓋.txt", false)]);
    assert_eq!(
        names(&children(&contents.items, "")),
        [("許", false), ("許功蓋.txt", false)]
    );
    for (index, name, data) in [(0, "許", &b"one"[..]), (1, "許功蓋.txt", b"three")] {
        let dest = dir.path().join(format!("slot{index}"));
        let out = extract_one(&path, ArchiveKind::Zip, index, None, &dest, &big5).unwrap();
        assert_eq!(out.file_name().unwrap(), name);
        assert_eq!(fs::read(&out).unwrap(), data);
    }
    // Extract all reads them the same way: 許 is a file there too, not an empty folder.
    let all = dir.path().join("all");
    let cancel = AtomicBool::new(false);
    let opts = ExtractOptions {
        cancel: &cancel,
        progress: &|_| {},
        decode_legacy: &big5,
        local_time: &|_| None,
        password: None,
        workers: 1,
        taken: None,
    };
    crate::archive::extract(&path, &all, ArchiveKind::Zip, &opts).unwrap();
    assert_eq!(fs::read(all.join("許")).unwrap(), b"one");
    assert_eq!(fs::read(all.join("許功蓋.txt")).unwrap(), b"three");
}

/// A protected zip whose only file has such a name still has its password checked: a wrong one
/// is turned down (the zip crate's own check would skip the entry as a folder).
#[test]
fn the_password_of_a_big5_named_protected_file_is_checked() {
    let dir = temp();
    let path = dir.path().join("big5-aes.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .with_aes_encryption(zip::AesMode::Aes256, "secret");
    // Two ASCII bytes, swapped below for Big5 許 (B3 5C) where the name is stored.
    zip.start_file("QQ", options).unwrap();
    zip.write_all(b"one").unwrap();
    zip.finish().unwrap();
    let bytes = fs::read(&path).unwrap();
    let mut patched = Vec::with_capacity(bytes.len());
    let mut rest = &bytes[..];
    while let Some(at) = rest.windows(2).position(|w| w == b"QQ") {
        patched.extend_from_slice(&rest[..at]);
        patched.extend_from_slice(b"\xB3\x5C");
        rest = &rest[at + 2..];
    }
    patched.extend_from_slice(rest);
    fs::write(&path, patched).unwrap();
    let listed = contents(&path, ArchiveKind::Zip, None, &big5).unwrap();
    assert!(listed.encrypted);
    assert!(!crate::archive::password_opens(
        &path,
        ArchiveKind::Zip,
        "wrong"
    ));
    assert!(crate::archive::password_opens(
        &path,
        ArchiveKind::Zip,
        "secret"
    ));
}

/// A password packed in the system's code page (UTF-8 off Windows) is accepted by the check and
/// opens the file, as extracting all does.
#[test]
fn a_password_in_the_code_page_opens_the_file() {
    let dir = temp();
    let path = dir.path().join("code-page.zip");
    let packed = zip_password::forms("caf\u{e9}").pop().unwrap();
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .with_aes_encryption_bytes(zip::AesMode::Aes256, &packed);
    zip.start_file("a.txt", options).unwrap();
    zip.write_all(b"one").unwrap();
    zip.finish().unwrap();
    for (password, opens) in [("caf\u{e9}", true), ("cafe", false)] {
        assert_eq!(
            crate::archive::password_opens(&path, ArchiveKind::Zip, password),
            opens
        );
    }
    let dest = dir.path().join("slot");
    let password = Some("caf\u{e9}");
    let out = extract_one(&path, ArchiveKind::Zip, 0, password, &dest, &plain).unwrap();
    assert_eq!(fs::read(&out).unwrap(), b"one");
}

/// Names that point out of the folder or that Windows keeps for devices still come out inside
/// the slot they were given.
#[test]
fn a_hostile_name_is_written_inside_its_slot() {
    let dir = temp();
    let path = dir.path().join("hostile.zip");
    let names: [&[u8]; 6] = [
        b"../escape.txt",
        b"sub/../../escape2.txt",
        b"/abs.txt",
        b"CON.txt",
        b"a:b.txt",
        b"trailing.txt.",
    ];
    let entries: Vec<(&[u8], &[u8])> = names.iter().map(|n| (*n, &b"x"[..])).collect();
    raw_zip(&path, &entries);
    contents(&path, ArchiveKind::Zip, None, &plain).unwrap();
    for index in 0..names.len() {
        let dest = dir.path().join("slots").join(index.to_string());
        let out = extract_one(&path, ArchiveKind::Zip, index, None, &dest, &plain).unwrap();
        assert_eq!(out.parent(), Some(dest.as_path()), "{out:?}");
        assert!(out.is_file(), "{out:?}");
    }
    let mut left: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, ["hostile.zip", "slots"]);
}

/// Tens of thousands of entries (past the 65,535 a plain zip can count) list and open quickly.
#[test]
fn an_archive_of_seventy_thousand_files_lists_quickly() {
    let dir = temp();
    let path = dir.path().join("many.zip");
    let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..70_000 {
        zip.start_file(format!("d{:03}/f{i:05}.txt", i % 200), options)
            .unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.start_file("one/last.txt", options).unwrap();
    zip.write_all(b"the last").unwrap();
    zip.finish().unwrap();
    let started = std::time::Instant::now();
    let listed = contents(&path, ArchiveKind::Zip, None, &plain).unwrap();
    let listing = started.elapsed();
    let started = std::time::Instant::now();
    let top = children(&listed.items, "");
    let folder = children(&listed.items, "d007");
    let browsing = started.elapsed();
    assert_eq!(listed.items.len(), 70_001);
    assert_eq!(top.len(), 201);
    assert_eq!(folder.len(), 350);
    // Loose: a slow CI machine must not fail it, a quadratic walk would.
    assert!(listing < Duration::from_secs(20), "{listing:?}");
    assert!(browsing < Duration::from_secs(5), "{browsing:?}");
    let last = listed
        .items
        .iter()
        .find(|i| i.path == "one/last.txt")
        .unwrap();
    let out = extract_one(
        &path,
        ArchiveKind::Zip,
        last.index,
        None,
        &dir.path().join("1"),
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read(&out).unwrap(), b"the last");
}

/// Doubled or leading slashes in a name don't make folders that look empty.
#[test]
fn doubled_slashes_still_show_what_a_folder_holds() {
    let dir = temp();
    let path = dir.path().join("slashes.zip");
    raw_zip(
        &path,
        &[(b"docs//invoice.txt", b"inv"), (b"/top.txt", b"top")],
    );
    let listed = contents(&path, ArchiveKind::Zip, None, &plain).unwrap();
    assert_eq!(
        names(&children(&listed.items, "")),
        [("docs", true), ("top.txt", false)]
    );
    assert_eq!(
        names(&children(&listed.items, "docs")),
        [("invoice.txt", false)]
    );
    let out = extract_one(
        &path,
        ArchiveKind::Zip,
        0,
        None,
        &dir.path().join("1"),
        &plain,
    )
    .unwrap();
    assert_eq!(fs::read(&out).unwrap(), b"inv");
    // Opened, it keeps the name it is listed under, extension and all.
    let out = extract_one(
        &path,
        ArchiveKind::Zip,
        1,
        None,
        &dir.path().join("2"),
        &plain,
    )
    .unwrap();
    assert_eq!(out.file_name().unwrap(), "top.txt");
}

/// A file an app holds stays when its viewer closes; the viewer's other files go anyway.
#[cfg(windows)]
#[test]
fn one_held_file_does_not_keep_the_others() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let root = temp();
    let mut scratch = Scratch::new(root.path()).unwrap();
    let mut files = Vec::new();
    for name in ["a.docx", "b.txt", "c.txt"] {
        let slot = scratch.next_slot();
        fs::create_dir_all(&slot).unwrap();
        let file = slot.join(name);
        fs::write(&file, name).unwrap();
        let mut permissions = fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&file, permissions).unwrap();
        files.push(file);
    }
    let open = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&files[0])
        .unwrap();
    drop(scratch);
    assert!(files[0].exists(), "still open in its app");
    assert!(!files[1].exists() && !files[2].exists(), "the others go");
    assert!(!files[1].parent().unwrap().exists(), "and their folders");
    drop(open);
}
