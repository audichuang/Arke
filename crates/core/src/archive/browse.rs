//! Browsing a zip or 7z without extracting it, and opening one file of it (fork): the archive
//! viewer lists what is inside, one folder at a time, and a file the user opens is extracted on
//! its own into a scratch folder that goes when the viewer closes.
//!
//! Items are named by their index in the archive, not their path: two entries can have the same
//! name, or names that only differ in bytes a legacy code page decodes the same.

use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use sevenz_rust2::{Archive, ArchiveReader, EntryDecision, Password};

use super::{
    ArchiveError, ArchiveKind, Dest, ExtractOptions, Source, Written, ZipEntryInfo, ZipOutcome,
    display_name, extract_zip_entry, safe_relative_path, sevenz, write_new_file, zip_password,
};
use super::mark::NO_MARK;

/// One entry of an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Its index in the archive, for [`extract_one`].
    pub index: usize,
    /// Path in the archive (`/`-separated, no trailing `/` for folders).
    pub path: String,
    /// Uncompressed size in bytes (0 for folders).
    pub size: u64,
    /// A folder entry.
    pub is_dir: bool,
}

/// Everything in an archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// The entries, in archive order.
    pub items: Vec<Item>,
    /// Some file needs a password to be read.
    pub encrypted: bool,
}

/// What a folder of an archive holds: a folder (with no index when the archive has no entry of
/// its own for it, only paths through it) or a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    /// Its name in the folder.
    pub name: String,
    /// A folder.
    pub is_dir: bool,
    /// Uncompressed size (0 for folders).
    pub size: u64,
    /// Its entry's index; `None` for a folder with no entry of its own.
    pub index: Option<usize>,
}

/// Every entry of the zip or 7z at `archive` (a split set by its first part), links and 7z
/// deletion markers left out. A 7z whose names are encrypted fails with
/// [`ArchiveError::Encrypted`] without a password and [`ArchiveError::WrongPassword`] with a wrong
/// one; elsewhere the password isn't checked here (see [`super::password_opens`]).
pub fn contents(
    archive: &Path,
    kind: ArchiveKind,
    password: Option<&str>,
    decode_legacy: &(dyn Fn(&[u8]) -> String + Sync),
) -> Result<Contents, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("browse::contents", archive);
    let source = open(archive, kind)?;
    match kind {
        ArchiveKind::Zip => zip_contents(source, decode_legacy),
        _ => seven_zip_contents(source, password, decode_legacy),
    }
}

fn open(archive: &Path, kind: ArchiveKind) -> Result<Source, ArchiveError> {
    if !matches!(kind, ArchiveKind::Zip | ArchiveKind::SevenZip) {
        return Err(ArchiveError::NeedsFile {
            format: kind.label(),
        });
    }
    let file = File::open(archive).map_err(|source| ArchiveError::Open {
        path: archive.to_path_buf(),
        source,
    })?;
    Source::open(file, archive, kind)
}

fn zip_contents(
    source: Source,
    decode_legacy: &dyn Fn(&[u8]) -> String,
) -> Result<Contents, ArchiveError> {
    let mut zip = zip::ZipArchive::new(BufReader::new(source))
        .map_err(|source| ArchiveError::NotZip { source })?;
    let mut contents = Contents::default();
    for index in 0..zip.len() {
        let entry = zip
            .by_index_raw(index)
            .map_err(|source| ArchiveError::CorruptZip { source })?;
        if entry.is_symlink() {
            continue;
        }
        let is_dir = names_a_folder(entry.name_raw(), Some(decode_legacy));
        contents.encrypted |= entry.encrypted() && !is_dir;
        contents.items.push(Item {
            index,
            path: tidy(&display_name(entry.name_raw(), decode_legacy)),
            size: if is_dir { 0 } else { entry.size() },
            is_dir,
        });
    }
    Ok(contents)
}

fn seven_zip_contents(
    source: Source,
    password: Option<&str>,
    decode_legacy: &dyn Fn(&[u8]) -> String,
) -> Result<Contents, ArchiveError> {
    let given = password.is_some();
    let password = password.map_or_else(Password::empty, Password::from);
    let mut file = BufReader::new(source);
    let archive =
        Archive::read(&mut file, &password).map_err(|e| sevenz::map_error(e, false, given))?;
    let mut contents = Contents {
        encrypted: (0..archive.files.len()).any(|i| archive.is_file_encrypted(i)),
        ..Contents::default()
    };
    for (index, entry) in archive.files.iter().enumerate() {
        if entry.is_anti_item || sevenz::is_link(entry) {
            continue;
        }
        contents.items.push(Item {
            index,
            path: tidy(&display_name(entry.name.as_bytes(), decode_legacy)),
            size: if entry.is_directory { 0 } else { entry.size },
            is_dir: entry.is_directory,
        });
    }
    Ok(contents)
}

/// What the folder `folder` (`""` for the top, else a path without a trailing `/`) holds:
/// folders first, then files, each in natural order. Folders that only appear in the paths of
/// what is in them are there too.
pub fn children(items: &[Item], folder: &str) -> Vec<Child> {
    let mut out: Vec<Child> = Vec::new();
    let mut folders = std::collections::HashMap::<String, usize>::new();
    for item in items {
        let rest = if folder.is_empty() {
            item.path.as_str()
        } else {
            match item
                .path
                .strip_prefix(folder)
                .and_then(|r| r.strip_prefix('/'))
            {
                Some(rest) => rest,
                None => continue,
            }
        };
        if rest.is_empty() {
            continue;
        }
        let (name, deeper) = match rest.split_once('/') {
            Some((name, _)) => (name, true),
            None => (rest, false),
        };
        if name.is_empty() {
            continue;
        }
        if deeper || item.is_dir {
            // A folder's own entry gives it its index; a path through it only names it.
            let index = (!deeper).then_some(item.index);
            if let Some(&at) = folders.get(name) {
                if out[at].index.is_none() {
                    out[at].index = index;
                }
            } else {
                folders.insert(name.to_owned(), out.len());
                out.push(Child {
                    name: name.to_owned(),
                    is_dir: true,
                    size: 0,
                    index,
                });
            }
        } else {
            out.push(Child {
                name: name.to_owned(),
                is_dir: false,
                size: item.size,
                index: Some(item.index),
            });
        }
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| crate::sort::natural_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Extracts the file at `index` of `archive` into `dest` (a folder of its own, made if
/// needed) under its own name, and returns its path. Read in full and checked (CRC, or AES's
/// authentication code) before this returns: a wrong password that slips past a check value
/// fails here as [`ArchiveError::WrongPassword`], and nothing half written is left. The file is
/// made read-only, since nothing written to it goes back into the archive, and carries the
/// archive's Mark of the Web, so a file from a downloaded archive opens as one from the internet
/// (Office's Protected View, SmartScreen). `None`: `cancel` was set, and nothing is left.
pub fn extract_one(
    archive: &Path,
    kind: ArchiveKind,
    index: usize,
    password: Option<&str>,
    dest: &Path,
    cancel: &AtomicBool,
    decode_legacy: &(dyn Fn(&[u8]) -> String + Sync),
) -> Result<Option<PathBuf>, ArchiveError> {
    crate::fs::debug_assert_not_ui_thread("browse::extract_one", archive);
    let opts = ExtractOptions {
        cancel,
        progress: &|_| {},
        decode_legacy,
        // Dates are kept as the archive states them, as `archive_fs` does.
        local_time: &|_| None,
        password,
        workers: 1,
        taken: None,
    };
    let source = open(archive, kind)?;
    let path = match kind {
        ArchiveKind::Zip => zip_one(source, index, dest, &opts)?,
        _ => seven_zip_one(source, index, dest, &opts)?,
    };
    let Some(path) = path else {
        return Ok(None);
    };
    // Before it is made read-only: the stream can't be written to a read-only file.
    copy_zone(archive, &path);
    if let Ok(meta) = fs::metadata(&path) {
        let mut permissions = meta.permissions();
        permissions.set_readonly(true);
        let _ = fs::set_permissions(&path, permissions);
    }
    Ok(Some(path))
}

/// Copies `from`'s Mark of the Web (its `Zone.Identifier` stream) to `to`, as File Explorer
/// does for files taken out of a downloaded zip. Nothing to copy (a local archive) is fine.
#[cfg(windows)]
fn copy_zone(from: &Path, to: &Path) {
    let stream = |p: &Path| {
        let mut s = p.as_os_str().to_owned();
        s.push(":Zone.Identifier");
        PathBuf::from(s)
    };
    if let Ok(zone) = fs::read(stream(from))
        && let Err(e) = fs::write(stream(to), zone)
    {
        log::warn!("mark of the web not copied to {}: {e}", to.display());
    }
}

#[cfg(not(windows))]
const fn copy_zone(_: &Path, _: &Path) {}

/// The name a file is written under: its own, as extracting would write it, or a stand-in for
/// a name that isn't safe on disk.
fn leaf(raw: &[u8], decode_legacy: &dyn Fn(&[u8]) -> String) -> PathBuf {
    let name_of = |raw: &[u8]| {
        safe_relative_path(raw, decode_legacy).and_then(|rel| rel.file_name().map(PathBuf::from))
    };
    // A path refused as a whole (`/top.txt`, `../a.txt`) still has a name as listed, checked
    // the same way on its own.
    name_of(raw)
        .or_else(|| {
            let listed = tidy(&display_name(raw, decode_legacy));
            name_of(listed.rsplit('/').next()?.as_bytes())
        })
        .unwrap_or_else(|| PathBuf::from("file"))
}

/// A path as browsed: no empty parts (`docs//a.txt`, `/a.txt`), which would make folders with
/// nothing in them. Files are opened by index, so what is extracted doesn't change.
fn tidy(path: &str) -> String {
    if !path.contains("//") && !path.starts_with('/') {
        return path.to_owned();
    }
    path.split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Turns a name that isn't UTF-8 into text, in the system's code page.
pub(crate) type Decode<'a> = dyn Fn(&[u8]) -> String + 'a;

/// Whether a zip entry's name ends in a folder's slash, read in the code page it is in: the zip
/// crate's own check (`is_dir`) takes a trailing 0x5C for a backslash, and in Big5 or Shift-JIS
/// that byte ends characters such as 許 or 表. Listing, opening one file and extracting all
/// (`archive.rs`) use this; without a decoder (checking a password, `probe.rs`) a name that
/// isn't UTF-8 is a folder only with a trailing `/`.
pub(crate) fn names_a_folder(raw: &[u8], decode_legacy: Option<&Decode<'_>>) -> bool {
    match std::str::from_utf8(raw) {
        Ok(name) => name.ends_with(['/', '\\']),
        Err(_) => {
            raw.ends_with(b"/")
                || decode_legacy.is_some_and(|decode| decode(raw).ends_with(['/', '\\']))
        }
    }
}

/// The error for an index that isn't a file of the archive.
fn no_such_entry(dest: &Path) -> ArchiveError {
    ArchiveError::Read {
        path: dest.to_path_buf(),
        source: io::Error::new(io::ErrorKind::NotFound, "no such file in the archive"),
    }
}

/// Into `dest`, without the mark of the web: [`extract_one`] copies the archive's own.
fn folder(dest: &Path) -> Dest<'_> {
    Dest::Folder(dest, &NO_MARK)
}

fn zip_one(
    source: Source,
    index: usize,
    dest: &Path,
    opts: &ExtractOptions<'_>,
) -> Result<Option<PathBuf>, ArchiveError> {
    let mut zip = zip::ZipArchive::new(BufReader::new(source))
        .map_err(|source| ArchiveError::NotZip { source })?;
    let mut info = {
        let entry = zip
            .by_index_data(index)
            .map_err(|source| ArchiveError::CorruptZip { source })?;
        if names_a_folder(entry.name_raw(), Some(opts.decode_legacy)) {
            return Err(no_such_entry(dest));
        }
        #[expect(
            deprecated,
            reason = "the number names the methods the crate has no constant for"
        )]
        let method = entry.compression().to_u16();
        ZipEntryInfo {
            index,
            encrypted: entry.encrypted(),
            password: None,
            method,
            rel: Some(leaf(entry.name_raw(), opts.decode_legacy)),
            dir: false,
            makes: false,
        }
    };
    if info.encrypted {
        let password = opts.password.ok_or(ArchiveError::Encrypted)?;
        let password = zip_password::find(&mut zip, &[(index, info.method)], password)?;
        info.password = Some(password.into());
    }
    let path = dest.join(info.rel.clone().unwrap_or_default());
    match extract_zip_entry(&mut zip, &info, folder(dest), opts, &mut |_| {})? {
        ZipOutcome::File(Written::Done) => Ok(Some(path)),
        ZipOutcome::File(Written::Exists) => Err(ArchiveError::Exists { path }),
        ZipOutcome::File(Written::Cancelled) => Ok(None),
        _ => Err(no_such_entry(dest)),
    }
}

fn seven_zip_one(
    source: Source,
    index: usize,
    dest: &Path,
    opts: &ExtractOptions<'_>,
) -> Result<Option<PathBuf>, ArchiveError> {
    let given = opts.password.is_some();
    let password = opts.password.map_or_else(Password::empty, Password::from);
    let mut file = BufReader::new(source);
    let header =
        Archive::read(&mut file, &password).map_err(|e| sevenz::map_error(e, false, given))?;
    let Some(wanted) = header.files.get(index) else {
        return Err(no_such_entry(dest));
    };
    if wanted.is_directory || wanted.is_anti_item || sevenz::is_link(wanted) {
        return Err(no_such_entry(dest));
    }
    let encrypted = header.is_file_encrypted(index);
    if encrypted && !given {
        return Err(ArchiveError::Encrypted);
    }
    let path = dest.join(leaf(wanted.name.as_bytes(), opts.decode_legacy));
    let size = wanted.size;
    let block = header
        .stream_map
        .file_block_index
        .get(index)
        .copied()
        .flatten();
    let blocks = header.stream_map.file_block_index.clone();
    let mut reader = ArchiveReader::from_archive(header, &mut file, password);
    // The entries come block by block, not in index order; the callback gets the archive's own
    // entries, so where one sits in `files` tells which it is. Only compared, never read through.
    let files = reader.archive().files.as_ptr() as usize;
    let stride = std::mem::size_of::<sevenz_rust2::ArchiveEntry>();
    let mut outcome: Option<Result<Written, ArchiveError>> = None;
    let result = reader.for_each_entries_with_decision(|entry, data| {
        // The files before it in a solid block can take a while to decode.
        if opts.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(EntryDecision::Stop);
        }
        let at = (std::ptr::from_ref(entry) as usize).wrapping_sub(files) / stride;
        if at != index {
            // Blocks other than the file's are skipped undecoded; earlier files in its own block
            // are decoded on the way to it (a solid block can't be entered in the middle).
            let other = blocks.get(at).copied().flatten() != block;
            return Ok(if other {
                EntryDecision::SkipBlock
            } else {
                EntryDecision::Continue
            });
        }
        outcome = Some(write_new_file(&path, data, (Some(size), None, &NO_MARK), &mut |_| {}, opts));
        Ok(EntryDecision::Stop)
    });
    match outcome {
        Some(Ok(Written::Done)) => Ok(Some(path)),
        Some(Ok(Written::Exists)) => Err(ArchiveError::Exists { path }),
        Some(Ok(Written::Cancelled)) => Ok(None),
        None if opts.cancel.load(std::sync::atomic::Ordering::Relaxed) => Ok(None),
        // Data that doesn't decode in an encrypted archive is most likely a wrong password.
        Some(Err(ArchiveError::Read { .. })) if encrypted => Err(ArchiveError::WrongPassword),
        Some(Err(e)) => Err(e),
        None => match result {
            Err(e) => Err(match sevenz::map_error(e, true, given) {
                ArchiveError::CorruptSevenZip { .. } if encrypted => ArchiveError::WrongPassword,
                e => e,
            }),
            Ok(()) => Err(no_such_entry(dest)),
        },
    }
}

/// The name of the file a viewer's scratch folder is held by while it is open.
const HELD: &str = ".held";

/// A folder of one archive viewer's files, under a root shared by all of them: removed when
/// dropped, as far as it can be (a file still open in another program stays, and goes at a later
/// [`sweep`]). On Windows the folder is held by a file opened without sharing, so a sweep from
/// another Arke never takes the folder of a viewer that is still open.
pub struct Scratch {
    dir: PathBuf,
    held: Option<File>,
    next: u32,
}

impl Scratch {
    /// A new folder under `root` (made if needed).
    pub fn new(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let mut n = 0u32;
        let dir = loop {
            let dir = root.join(format!("{}-{stamp:x}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 100 => n += 1,
                Err(e) => return Err(e),
            }
        };
        let held = hold(&dir.join(HELD))?;
        Ok(Self {
            dir,
            held: Some(held),
            next: 0,
        })
    }

    /// Where the next file goes: a folder of its own (made when the file is written), so files of
    /// the same name from different folders of the archive, or one opened twice, never meet.
    pub fn next_slot(&mut self) -> PathBuf {
        self.next += 1;
        self.dir.join(self.next.to_string())
    }

    /// Where the folder is.
    pub fn path(&self) -> &Path {
        &self.dir
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        drop(self.held.take());
        remove_tree(&self.dir);
    }
}

#[cfg(windows)]
fn hold(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(0)
        .open(path)
}

#[cfg(not(windows))]
fn hold(path: &Path) -> io::Result<File> {
    File::create(path)
}

/// Removes the folders under `root` no viewer holds: left by an Arke that ended without closing
/// its viewers, or holding a file that was still open when its viewer closed. A file still open
/// elsewhere keeps its folder until a later sweep. Folders changed less than `settled` ago are
/// left alone: a viewer opening now has made its folder but may not hold it yet. Call it off the
/// UI thread.
pub fn sweep(root: &Path, settled: std::time::Duration) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let fresh = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| at.elapsed().is_ok_and(|age| age < settled));
        if fresh {
            continue;
        }
        // Held by an open viewer: removing the file fails while it is open.
        let held = dir.join(HELD);
        if held.exists() && fs::remove_file(&held).is_err() {
            continue;
        }
        remove_tree(&dir);
    }
}

/// Removes `dir` and what is in it as far as it can, read-only files included (the files opened
/// from a viewer are read-only). A file an app still holds stays, with the folders it is in;
/// everything else goes.
pub fn remove_tree(dir: &Path) {
    if fs::remove_dir_all(dir).is_ok() || !dir.exists() {
        return;
    }
    // One held file can stop remove_dir_all before the rest: file by file, then the folders
    // left empty, deepest first.
    let mut folders = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(entries) = fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                let mut permissions = meta.permissions();
                if permissions.readonly() {
                    #[expect(
                        clippy::permissions_set_readonly_false,
                        reason = "only to delete it, which Windows refuses for a read-only file"
                    )]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(&path, permissions);
                }
            }
            let _ = fs::remove_file(&path);
        }
        folders.push(at);
    }
    for folder in folders.iter().rev() {
        let _ = fs::remove_dir(folder);
    }
}

#[cfg(test)]
mod tests;
