//! Un nom de fichier ne cache rien, dans aucune liste : `scan`, `clean`, `quarantine`,
//! `restore` et `purge`, avec de vrais fichiers au nom piégé.

use zaki_application::{IssueKind, ScanIssue, ScanReport, builtin_rules, scan};
use zaki_cli::{purge, render, restore};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{HIDDEN, SHOWN, assert_all_visible, bench, invisible};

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

    let (_, output) = text(|out| {
        restore::quarantine_execution(zaki_application::Lang::Fr, "1", env, &FsQuarantine, out)
    });
    assert_all_visible(&output);
    let (_, output) = text(|out| {
        restore::run(
            zaki_application::Lang::Fr,
            "1",
            None,
            env,
            &FsQuarantine,
            out,
        )
    });
    assert_all_visible(&output);

    assert_eq!(bench.answer("oui\n").0, 0);
    let answer = &mut "purger\n".as_bytes();
    let (code, output) = text(|out| {
        purge::run(
            zaki_application::Lang::Fr,
            "2",
            None,
            env,
            &FsQuarantine,
            answer,
            out,
        )
    });
    assert_eq!(code, 0, "{output:?}");
    let (before, after) = output.split_once("Tapez « purger »").unwrap();
    assert_all_visible(before);
    assert_all_visible(after);
}

/// Les deux bouts de chaque plage, et des voisins ordinaires laissés tels quels.
#[test]
fn every_invisible_range_is_escaped() {
    let hidden = "\u{0}\u{1f}\u{7f}\u{9f}\u{ad}\u{34f}\u{61c}\u{115f}\u{1160}\u{17b4}\u{17b5}\
        \u{180b}\u{180f}\u{200b}\u{200f}\u{2028}\u{202e}\u{2060}\u{206f}\u{3164}\u{fe00}\u{fe0f}\
        \u{feff}\u{ffa0}\u{fff0}\u{fffb}\u{1bca0}\u{1bca3}\u{1d173}\u{1d17a}\u{e0000}\u{e0fff}";
    for c in hidden.chars() {
        let escaped = format!("\\u{{{:x}}}", u32::from(c));
        assert_eq!(render::visible(&c.to_string()), escaped);
    }
    let ordinary = "aé 'œ€漢\u{fffd}😀";
    assert_eq!(render::visible(ordinary), ordinary);
}

fn system(message: String) -> zaki_domain::Detail {
    zaki_domain::Detail::System {
        message,
        code: None,
    }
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
            issue(
                "b",
                IssueKind::Other(system(format!("{HIDDEN}\r\u{1b}[2K\n"))),
            ),
        ],
        skipped: Vec::new(),
    };
    let lines = render::issue_lines(zaki_application::Lang::Fr, &report.issues);
    assert_all_visible(&lines);
    assert_eq!(lines.matches(SHOWN).count(), 2, "{lines:?}");
    assert_eq!(lines.lines().count(), 2, "{lines:?}");
    let output = render::text(
        zaki_application::Lang::Fr,
        &report,
        &builtin_rules().unwrap(),
    );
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
        kind: IssueKind::Other(system(message.clone())),
    });
    let output = render::json(zaki_application::Lang::Fr, &report, &rules).unwrap();
    assert!(!output.contains(invisible), "{output:?}");
    assert!(output.contains(r"a\u202eb\u2066"), "{output}");
    assert!(output.contains(r"g\udb40\udc41.tmp"), "{output}");
    let read: serde_json::Value = serde_json::from_str(&output).unwrap();
    let path = read["findings"][0]["path"].as_str().unwrap();
    assert!(path.ends_with(HIDDEN), "{path:?}");
    assert_eq!(read["issues"][0]["detail"], message);
}
