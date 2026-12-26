//! Conformance suite: every example of *The Ofan Reference* is a test.
//!
//! Each file in `tests/conformance/partN/` starts with its expected outcome:
//! `# compiles`, `# error: <message>` (optionally followed by `#   help: <fix>`),
//! or `# panics`. Files whose name contains `_fragment` hold elided code (`...`)
//! and are only checked for a well-formed header.
//!
//! `cargo test` checks that the suite is well formed and prints how many cases the
//! front end already passes. Set `OFAN_CONFORMANCE_STRICT=1` to fail on any case
//! that does not pass.
//!
//! Two rules hold for the parts that exist today, and `cargo test` fails when either
//! breaks:
//!
//! - every valid case (`# compiles` or `# panics`) parses;
//! - a case that the parser rejects is rejected with the error the reference gives.

use std::fs;
use std::path::{Path, PathBuf};

use ofan::{CheckOutcome, check, parse};

#[derive(Debug, PartialEq, Eq)]
enum Expected {
    Compiles,
    Error {
        message: String,
        help: Option<String>,
    },
    Panics,
}

fn parse_header(text: &str) -> Option<Expected> {
    let mut lines = text.lines();
    let first = lines.next()?.trim_end();
    if first == "# compiles" {
        return Some(Expected::Compiles);
    }
    if first == "# panics" || first.starts_with("# panics:") {
        return Some(Expected::Panics);
    }
    let message = first.strip_prefix("# error:")?.trim().to_string();
    let help = lines
        .next()
        .and_then(|l| l.trim_start_matches('#').trim_start().strip_prefix("help:"))
        .map(|h| h.trim().to_string());
    Some(Expected::Error { message, help })
}

/// The code of a case: a message counts its lines from the first one below the marker
/// comments (Part 6 of the reference).
fn code_of(text: &str) -> &str {
    let mut rest = text;
    while rest.starts_with('#') {
        rest = rest.split_once('\n').map_or("", |(_, r)| r);
    }
    rest
}

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let mut out = Vec::new();
    for part in fs::read_dir(&root).expect("tests/conformance exists") {
        let part = part.unwrap().path();
        if !part.is_dir() {
            continue;
        }
        for f in fs::read_dir(&part).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_some_and(|e| e == "ofan") {
                out.push(f);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn conformance_suite() {
    let files = cases();
    assert!(!files.is_empty(), "the conformance suite is empty");

    let mut malformed = Vec::new();
    let (mut passed, mut failed, mut unsupported, mut fragments) = (0, 0, 0, 0);

    for f in &files {
        let text = fs::read_to_string(f).unwrap();
        let Some(expected) = parse_header(&text) else {
            malformed.push(f.display().to_string());
            continue;
        };
        let name = f.file_name().unwrap().to_string_lossy();
        if name.contains("_fragment") {
            fragments += 1;
            continue;
        }
        match (check(code_of(&text)), &expected) {
            (CheckOutcome::Unsupported(_) | CheckOutcome::Incomplete(..), _) => unsupported += 1,
            (CheckOutcome::Accepted, Expected::Compiles | Expected::Panics) => passed += 1,
            (CheckOutcome::Rejected(d), Expected::Error { message, .. })
                if d.iter().any(|d| &d.message == message) =>
            {
                passed += 1
            }
            (outcome, _) => {
                failed += 1;
                println!("failed: {}: {outcome:?}", case_name(f));
            }
        }
    }

    assert!(malformed.is_empty(), "malformed headers: {malformed:#?}");
    let total = files.len() - fragments;
    println!(
        "conformance: {passed}/{total} passed, {failed} failed, {unsupported} unsupported, {fragments} fragments"
    );
    if std::env::var_os("OFAN_CONFORMANCE_STRICT").is_some() {
        assert_eq!(passed, total, "not every conformance case passes");
    }
}

#[test]
fn header_forms() {
    assert_eq!(
        parse_header("# compiles\nfn main() {}"),
        Some(Expected::Compiles)
    );
    assert_eq!(parse_header("# panics\n"), Some(Expected::Panics));
    assert_eq!(
        parse_header("# error: bad thing\n#   help: do this\n"),
        Some(Expected::Error {
            message: "bad thing".into(),
            help: Some("do this".into())
        })
    );
    assert_eq!(parse_header("fn main() {}"), None);
}

fn non_fragment_cases() -> Vec<(PathBuf, String, Expected)> {
    cases()
        .into_iter()
        .filter(|f| {
            !f.file_name()
                .unwrap()
                .to_string_lossy()
                .contains("_fragment")
        })
        .map(|f| {
            let text = fs::read_to_string(&f).unwrap();
            let expected = parse_header(&text).expect("a well-formed header");
            (f, text, expected)
        })
        .collect()
}

fn case_name(f: &Path) -> String {
    let part = f.parent().unwrap().file_name().unwrap().to_string_lossy();
    format!("{part}/{}", f.file_name().unwrap().to_string_lossy())
}

#[test]
fn valid_cases_parse() {
    let mut failures = Vec::new();
    let mut valid = 0;
    for (f, text, expected) in non_fragment_cases() {
        if matches!(expected, Expected::Error { .. }) {
            continue;
        }
        valid += 1;
        if let Err(d) = parse(&text) {
            failures.push(format!("{}: {}", case_name(&f), d.message));
        }
    }
    println!(
        "parse: {}/{valid} valid cases parse",
        valid - failures.len()
    );
    assert!(
        failures.is_empty(),
        "valid cases that do not parse: {failures:#?}"
    );
}

#[test]
fn parse_errors_match_the_reference() {
    let mut wrong = Vec::new();
    for (f, text, expected) in non_fragment_cases() {
        let Err(d) = parse(&text) else { continue };
        let name = case_name(&f);
        match &expected {
            Expected::Error { message, .. } if *message == d.message => {}
            Expected::Error { message, .. } => {
                wrong.push(format!("{name}: expected `{message}`, got `{}`", d.message))
            }
            _ => {}
        }
    }
    assert!(
        wrong.is_empty(),
        "cases rejected with another error: {wrong:#?}"
    );
}
