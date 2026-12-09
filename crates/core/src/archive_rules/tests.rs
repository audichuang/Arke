use std::path::PathBuf;

use super::*;
use crate::archive::archive_kind;

fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/archive/tests/fixtures")
        .join(name)
}

fn rules(text: &str) -> Vec<Rule> {
    let (rules, problems) = parse(text);
    assert!(problems.is_empty(), "{problems:?}");
    rules
}

fn passwords(rules: &[Rule], name: &str) -> Vec<String> {
    candidates(rules, name)
        .into_iter()
        .map(|c| c.password)
        .collect()
}

#[test]
fn rules_are_read_as_written() {
    let text = "\u{feff}# comment\n; also a comment\n\n[公文編號]\nmatch = ^(\\d{3})字第(\\d+)號\npassword = ${1}${2}\n\n[ no name ]\nMATCH=x=y\npassword= a b \n";
    let rules = rules(text);
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].name(), "公文編號");
    assert_eq!(rules[0].pattern.as_str(), r"^(\d{3})字第(\d+)號");
    assert_eq!(rules[0].password, "${1}${2}");
    // Values keep everything after the first '=', trimmed.
    assert_eq!(rules[1].name(), "no name");
    assert_eq!(rules[1].pattern.as_str(), "x=y");
    assert_eq!(rules[1].password, "a b");
}

#[test]
fn a_bad_rule_is_left_out_and_the_others_still_count() {
    let text = "match = loose\n[broken]\nmatch = (\npassword = x\n[half]\nmatch = a\n[ok]\nmatch = .\npassword = p\nwhat = ever\n";
    let (rules, problems) = parse(text);
    assert_eq!(rules.iter().map(Rule::name).collect::<Vec<_>>(), ["ok"]);
    assert_eq!(problems.len(), 4, "{problems:?}");
    assert!(problems[0].starts_with("line 1:"), "{problems:?}");
}

#[test]
fn an_unnamed_rule_is_called_by_its_regex() {
    let rules = rules("[]\nmatch = ^a\npassword = b\n");
    assert_eq!(rules[0].name(), "^a");
}

#[test]
fn passwords_come_from_the_groups_in_rule_order_each_once() {
    let rules = rules(concat!(
        "[number]\nmatch = ^(\\d{3})字第(?<no>\\d+)號\npassword = A${1}-${no}$$\n",
        "[same again]\nmatch = 字第\npassword = A113-0042$$\n",
        "[empty]\nmatch = ^(x?)\npassword = ${1}\n",
        "[fixed]\nmatch = (?i)\\.ZIP$\npassword = fallback\n",
        "[other]\nmatch = ^nothing\npassword = never\n",
    ));
    assert_eq!(
        passwords(&rules, "113字第0042號 通知.zip"),
        ["A113-0042$", "fallback"]
    );
    let found = candidates(&rules, "113字第0042號.zip");
    assert_eq!(found[0].rule, "number");
    // The password stays out of what is logged.
    assert!(!format!("{:?}", found[0]).contains("0042"));
    assert!(passwords(&rules, "plain.7z").is_empty());
}

/// The fixtures' password is "secret": a wrong candidate is passed over, the right one found,
/// for ZipCrypto and AES zips and a 7z with encrypted names. Nothing is extracted.
#[test]
fn the_first_password_that_opens_the_archive_wins() {
    let dir = tempfile::tempdir().unwrap();
    let rules = rules(concat!(
        "[wrong]\nmatch = ^(\\w+)-(\\w+)\npassword = ${1}\n",
        "[right]\nmatch = ^(\\w+)-(\\w+)\npassword = ${2}\n",
    ));
    for fixture_name in ["zipcrypto.zip", "aes.zip", "aes.7z"] {
        let ext = fixture_name.rsplit('.').next().unwrap();
        let path = dir.path().join(format!("guess-secret.{ext}"));
        std::fs::copy(fixture(fixture_name), &path).unwrap();
        let kind = archive_kind(&path.file_name().unwrap().to_string_lossy()).unwrap();
        let hit = find(&path, kind, &rules);
        assert_eq!(hit.tried, 2, "{fixture_name}");
        let found = hit
            .found
            .unwrap_or_else(|| panic!("{fixture_name}: not found"));
        assert_eq!(found.rule, "right");
        assert_eq!(found.password, "secret");
        assert!(!password_opens(&path, kind, "guess"), "{fixture_name}");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "nothing written"
        );
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn no_candidate_opens_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.zip");
    std::fs::copy(fixture("aes.zip"), &path).unwrap();
    let rules = rules("[a]\nmatch = .\npassword = nope\n[b]\nmatch = x\npassword = still\n");
    assert_eq!(
        find(&path, ArchiveKind::Zip, &rules),
        RuleHit {
            found: None,
            tried: 2
        }
    );
    // A kind that takes no password here.
    assert!(!password_opens(&path, ArchiveKind::Rar, "secret"));
}
