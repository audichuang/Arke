//! Passwords worked out from an archive's file name (fork). Protected archives that come from one
//! place often have a password derived from their name (a document number, a date); the user
//! writes that down once as a rule, and extracting tries it instead of asking.
//!
//! The rules are plain text, one section per rule, values taken as they are (no quoting or
//! escaping, so a regex is written as it reads):
//!
//! ```text
//! # a comment
//! [Document number]
//! match = ^(\d{3})-(\d+)
//! password = ${1}${2}
//! ```
//!
//! `match` is a regex searched in the file name (extension included); `password` is expanded
//! with its groups as `regex::Captures::expand` does (`${1}`, `${name}`, `$$` for a `$`). Every
//! rule that matches gives a candidate, in file order; the first that opens the archive wins.

use std::fmt;
use std::path::Path;

use regex::Regex;

use crate::archive::{ArchiveKind, password_opens};

/// One rule: a name for the user, the regex over the file name, and the password template.
#[derive(Debug)]
pub struct Rule {
    name: String,
    pattern: Regex,
    password: String,
}

impl Rule {
    /// The section's name, or the regex when the section has none.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// A password a rule gives for a file name. Its `Debug` leaves the password out, so it never
/// reaches a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The rule's name.
    pub rule: String,
    /// The password it worked out.
    pub password: String,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("rule", &self.rule)
            .finish_non_exhaustive()
    }
}

/// What the rules did for one archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuleHit {
    /// The first candidate that opened it.
    pub found: Option<Candidate>,
    /// How many candidates were tried (the one found included).
    pub tried: usize,
}

/// A rule being read: its section's line, name and the fields so far.
struct Draft {
    line: usize,
    name: String,
    pattern: Option<String>,
    password: Option<String>,
}

impl Draft {
    fn finish(self, rules: &mut Vec<Rule>, problems: &mut Vec<String>) {
        let at = self.line;
        let (Some(pattern), Some(password)) = (self.pattern, self.password) else {
            problems.push(format!("line {at}: a rule needs both match and password"));
            return;
        };
        match Regex::new(&pattern) {
            Ok(regex) => rules.push(Rule {
                name: if self.name.is_empty() {
                    pattern
                } else {
                    self.name
                },
                pattern: regex,
                password,
            }),
            Err(e) => problems.push(format!("line {at}: {e}")),
        }
    }
}

/// Reads the rules in `text`. A rule that can't be used (no regex or password, a regex that
/// doesn't compile, a line outside a section) is left out and described in the second list,
/// for the log; the others still count.
pub fn parse(text: &str) -> (Vec<Rule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut problems = Vec::new();
    let mut draft: Option<Draft> = None;
    // Notepad may save with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (no, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = no + 1;
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            if let Some(done) = draft.take() {
                done.finish(&mut rules, &mut problems);
            }
            draft = Some(Draft {
                line: at,
                name: name.trim().to_owned(),
                pattern: None,
                password: None,
            });
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            problems.push(format!("line {at}: expected key = value"));
            continue;
        };
        let Some(current) = draft.as_mut() else {
            problems.push(format!("line {at}: outside a [rule] section"));
            continue;
        };
        let value = value.trim().to_owned();
        match key.trim().to_ascii_lowercase().as_str() {
            "match" => current.pattern = Some(value),
            "password" => current.password = Some(value),
            other => problems.push(format!("line {at}: unknown key {other}")),
        }
    }
    if let Some(done) = draft {
        done.finish(&mut rules, &mut problems);
    }
    (rules, problems)
}

/// The passwords `rules` give for `file_name`, in rule order, each once; empty ones are left out.
pub fn candidates(rules: &[Rule], file_name: &str) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for rule in rules {
        let Some(caps) = rule.pattern.captures(file_name) else {
            continue;
        };
        let mut password = String::new();
        caps.expand(&rule.password, &mut password);
        if password.is_empty() || out.iter().any(|c| c.password == password) {
            continue;
        }
        out.push(Candidate {
            rule: rule.name.clone(),
            password,
        });
    }
    out
}

/// Tries the passwords `rules` give for `archive`'s name until one opens it. Reads the archive
/// (see [`password_opens`]); call it off the UI thread.
pub fn find(archive: &Path, kind: ArchiveKind, rules: &[Rule]) -> RuleHit {
    let name = archive
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let mut hit = RuleHit::default();
    for candidate in candidates(rules, &name) {
        hit.tried += 1;
        if password_opens(archive, kind, &candidate.password) {
            hit.found = Some(candidate);
            break;
        }
    }
    hit
}

#[cfg(test)]
mod tests;
