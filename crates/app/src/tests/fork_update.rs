//! This fork's updates (`update.rs`, `update_sig.rs`): its releases are tagged
//! `v<upstream version>-fork.<n>` on audichuang/Arke and count as stable. A file of its own so the
//! fork's change rebases onto upstream cleanly.

use crate::build_info::Channel;
use crate::update::{Version, downloaded_version, pick};

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn fork_versions_are_stable_and_ordered() {
    assert_eq!(v("0.12.1-fork.1").channel(), Channel::Stable);
    assert!(v("0.12.1-fork.2") > v("0.12.1-fork.1"));
    assert!(v("0.12.1-fork.10") > v("0.12.1-fork.9"));
    assert!(v("0.13.0-fork.1") > v("0.12.1-fork.9"));
}

/// A stable copy at fork.1 finds fork.2's exe (and its .sha256) in this fork's releases list.
#[test]
fn a_stable_copy_finds_the_next_fork_release() {
    let release = |tag: &str| {
        let version = tag.trim_start_matches('v');
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"html_url":"https://example/{tag}","body":"","assets":[
            {{"name":"arke-{version}.exe","size":5,"browser_download_url":"https://example/{tag}/arke-{version}.exe"}},
            {{"name":"arke-{version}.exe.sha256","size":1,"browser_download_url":"https://example/{tag}/arke-{version}.exe.sha256"}},
            {{"name":"arke-{version}-setup.exe","size":5,"browser_download_url":"https://example/{tag}/arke-{version}-setup.exe"}}]}}"#
        )
    };
    let json = format!(
        "[{},{}]",
        release("v0.12.1-fork.2"),
        release("v0.12.1-fork.1")
    );
    let found = pick(&json, Channel::Stable, &v("0.12.1-fork.1")).expect("fork.2 is newer");
    assert_eq!(found.version, "0.12.1-fork.2");
    assert!(pick(&json, Channel::Stable, &v("0.12.1-fork.2")).is_none());
}

/// A background download is matched back to its version by name (`update.rs`).
#[test]
fn downloaded_fork_files_name_their_version() {
    assert_eq!(
        downloaded_version("arke-0.12.1-fork.2.exe", ".exe"),
        Some(v("0.12.1-fork.2"))
    );
    assert_eq!(
        downloaded_version("arke-0.12.1-fork.2-setup.exe", "-setup.exe"),
        Some(v("0.12.1-fork.2"))
    );
    assert_eq!(downloaded_version("arke-0.12.1-fork.2-setup.exe", ".exe"), None);
}
