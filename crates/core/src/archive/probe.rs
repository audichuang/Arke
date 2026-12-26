//! Checks a password for a protected zip or 7z without extracting anything (fork): the archive
//! password rules (`archive_rules`) try their candidates with it before the user sees one.
//!
//! Stricter than the check `extract` makes before writing: a ZipCrypto check value is one byte,
//! so one wrong password in 256 passes it. Here the smallest encrypted entry is decoded up to its
//! CRC (or AES authentication code), so a password shown to the user has opened real data.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use sevenz_rust2::{Archive, Password};

use super::{ArchiveKind, Source, sevenz, zip_method, zip_password};

/// Whether `password` opens the zip or 7z at `archive` (a split set by its first part). Any
/// other kind, or an archive that can't be read, is `false`. Reads only; call it off the UI
/// thread.
pub fn password_opens(archive: &Path, kind: ArchiveKind, password: &str) -> bool {
    crate::fs::debug_assert_not_ui_thread("password_opens", archive);
    if !matches!(kind, ArchiveKind::Zip | ArchiveKind::SevenZip) {
        return false;
    }
    let Ok(file) = File::open(archive) else {
        return false;
    };
    let Ok(source) = Source::open(file, archive, kind) else {
        return false;
    };
    match kind {
        ArchiveKind::Zip => zip_opens(source, password),
        _ => seven_zip_opens(source, password),
    }
}

fn zip_opens(source: Source, password: &str) -> bool {
    let Ok(mut zip) = zip::ZipArchive::new(BufReader::new(source)) else {
        return false;
    };
    // Every encrypted entry's check value, as `extract` checks them, then the smallest one with
    // data decoded: an empty entry has no data to check beyond that value (one byte for ZipCrypto).
    // The password may be in a code page (`zip_password`), again as `extract` finds it.
    let mut locked = Vec::new();
    let mut smallest: Option<(u64, (usize, u16))> = None;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index_data(i) else {
            return false;
        };
        if !entry.encrypted() || super::browse::names_a_folder(entry.name_raw(), None) {
            continue;
        }
        let size = entry.size();
        let id = (i, zip_method(&entry));
        locked.push(id);
        if size > 0 && smallest.is_none_or(|(s, _)| size < s) {
            smallest = Some((size, id));
        }
    }
    let Ok(password) = zip_password::find(&mut zip, &locked, password) else {
        return false;
    };
    // Nothing encrypted, or only empty files: the check values are all there is.
    smallest.is_none_or(|(_, entry)| zip_password::try_whole(&mut zip, entry, &password).is_ok())
}

fn seven_zip_opens(source: Source, password: &str) -> bool {
    let password = Password::from(password);
    let mut file = BufReader::new(source);
    // Encrypted names: a wrong password already fails here.
    let Ok(header) = Archive::read(&mut file, &password) else {
        return false;
    };
    // The block of the first encrypted file with content, as extract checks it.
    let block = header.files.iter().enumerate().find_map(|(i, entry)| {
        (entry.has_stream && header.is_file_encrypted(i))
            .then(|| sevenz::block_of(&header, i))
            .flatten()
    });
    block.is_none_or(|block| sevenz::check_password(&mut file, &header, block, &password).is_ok())
}
