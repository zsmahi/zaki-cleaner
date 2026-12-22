//! Un nom de fichier ne cache rien, dans aucune liste : `scan`, `clean`, `quarantine`,
//! `restore` et `purge`, avec de vrais fichiers au nom piégé.

use zaki_application::{IssueKind, ScanIssue, ScanReport, builtin_rules, scan};
use zaki_cli::{purge, render, restore};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{HIDDEN, SHOWN, assert_all_visible, bench};

fn text(run: impl FnOnce(&mut Vec<u8>) -> u8) -> (u8, String) {
    let mut output = Vec::new();
    let code = run(&mut output);
    (code, String::from_utf8(output).unwrap())
}

#[test]
fn hidden_name_is_visible_in_every_list() {
    let bench = bench(&[(HIDDEN, b"0123456789"), ("b.tmp", b"0123456789")]);
    let env = &bench.env;
    let (code, output) = bench.answer("non\n");
    assert_eq!(code, 4, "{output:?}");
    assert_all_visible(&output);
    let (code, output) = bench.answer("oui\n");
    assert_eq!(code, 0, "{output:?}");
    let report = output.split("Exécution 1 :").nth(1).unwrap();
    assert_all_visible(report);

    let (_, output) = text(|out| restore::quarantine(env, &FsQuarantine, out));
    assert_all_visible(&output);
    let (_, output) = text(|out| restore::run("1", None, env, &FsQuarantine, out));
    assert_all_visible(&output);

    assert_eq!(bench.answer("oui\n").0, 0);
    let answer = &mut "purger\n".as_bytes();
    let (code, output) = text(|out| purge::run("2", None, env, &FsQuarantine, answer, out));
    assert_eq!(code, 0, "{output:?}");
    let (before, after) = output.split_once("Tapez « purger »").unwrap();
    assert_all_visible(before);
    assert_all_visible(after);
}

/// Les problèmes du scan, communs à `scan` et `clean` : chemin et message du système.
#[test]
fn hidden_characters_are_visible_in_scan_issues() {
    let issue = |path: &str, kind| ScanIssue {
        path: Some(path.into()),
        kind,
    };
    let report = ScanReport {
        findings: vec![],
        issues: vec![
            issue(HIDDEN, IssueKind::PermissionDenied),
            issue("b", IssueKind::Other(format!("{HIDDEN}\r\u{1b}[2K\n"))),
        ],
    };
    let lines = render::issue_lines(&report.issues);
    assert_all_visible(&lines);
    assert_eq!(lines.matches(SHOWN).count(), 2, "{lines:?}");
    assert_eq!(lines.lines().count(), 2, "{lines:?}");
    let output = render::text(&report, &builtin_rules().unwrap());
    assert_all_visible(&output);
}

/// JSON : échappé à sa façon, donc visible à l'écran et relu à l'identique.
#[test]
fn json_is_visible_and_faithful() {
    let bench = bench(&[(HIDDEN, b"0123456789")]);
    let rules = builtin_rules().unwrap();
    let mut report = scan(&rules, &bench.env, &StdFileSystem);
    assert_eq!(report.findings.len(), 1);
    let message = format!("{HIDDEN}\u{7f}\u{9b}2K");
    report.issues.push(ScanIssue {
        path: None,
        kind: IssueKind::Other(message.clone()),
    });
    let output = render::json(&report, &rules).unwrap();
    let hidden = |c: char| (!c.is_ascii() && HIDDEN.contains(c)) || (c.is_control() && c != '\n');
    assert!(!output.contains(hidden), "{output:?}");
    assert!(output.contains(r"a\u202eb\u2066"), "{output}");
    assert!(output.contains(r"g\udb40\udc41.tmp"), "{output}");
    let read: serde_json::Value = serde_json::from_str(&output).unwrap();
    let path = read["findings"][0]["path"].as_str().unwrap();
    assert!(path.ends_with(HIDDEN), "{path:?}");
    assert_eq!(read["issues"][0]["detail"], message);
}
