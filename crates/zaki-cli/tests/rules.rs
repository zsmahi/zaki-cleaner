//! `zaki clean [<règle>…]` et les règles écartées, en process, dans un dossier
//! `tempfile` : jamais les caches du système.

#![forbid(unsafe_code)]

use zaki_application::{SkipReason, SkippedRule, rules_for, scan};
use zaki_cli::render;
use zaki_domain::{Platform, RuleId};
use zaki_infra::StdFileSystem;

mod support;
use support::{TWO, bench};

/// Bases de l'essai, avec les caches de npm et de NuGet remplis.
#[cfg(windows)]
fn with_caches() -> support::Bench {
    use std::fs;
    let mut bench = bench(&TWO);
    for file in [
        r"Local\npm-cache\_cacache\ab\npm-entry",
        r"Local\NuGet\v3-cache\nuget-entry",
    ] {
        let path = bench.base.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"cache").unwrap();
    }
    bench.env.caches.local = Some(bench.base.join("Local"));
    bench.env.caches.roaming = Some(bench.base.join("Roaming"));
    bench
}

#[test]
fn clean_named_rule_works_everywhere() {
    let bench = bench(&TWO);
    let (code, output) = bench.clean_rules(&["temp.user", "temp.user"], "oui\n");
    assert_eq!(code, 0, "{output}");
    assert!(!bench.env.root.join("a.tmp").exists());
    // Seule la règle nommée est appliquée, donc seule elle peut être écartée.
    assert!(!output.contains("Règles écartées"), "{output}");
}

#[cfg(windows)]
#[test]
fn clean_named_rules_only() {
    let bench = with_caches();
    let (code, output) = bench.clean_rules(&["npm.cache"], "oui\n");
    assert_eq!(code, 0, "{output}");
    let left = |file: &str| bench.base.join(file).exists();
    assert!(!left(r"Local\npm-cache\_cacache\ab\npm-entry"));
    assert!(left(r"Local\NuGet\v3-cache\nuget-entry"));
    assert!(left(r"root\a.tmp") && left(r"root\sub\b.tmp"));
    assert!(
        !output.contains("nuget") && !output.contains("a.tmp"),
        "{output}"
    );
}

#[cfg(windows)]
#[test]
fn clean_without_name_takes_every_rule() {
    let bench = with_caches();
    let (code, output) = bench.clean_rules(&[], "oui\n");
    assert_eq!(code, 0, "{output}");
    for rule in ["(npm.cache)", "(nuget.http)", "(temp.user)"] {
        assert!(output.contains(rule), "{rule} : {output}");
    }
    assert!(
        !bench
            .base
            .join(r"Local\NuGet\v3-cache\nuget-entry")
            .exists()
    );
}

/// Une seule règle inconnue refuse tout, avant tout parcours et toute question.
#[test]
fn unknown_rule_is_refused() {
    let bench = bench(&TWO);
    let before = bench.snapshot();
    for names in [&["npm.cach"][..], &["temp.user", "x.y"], &["TEMP.USER"]] {
        let (code, output) = bench.clean_rules(names, "oui\n");
        assert_eq!(code, 1, "{output}");
        assert!(output.contains("Règle inconnue"), "{output}");
        assert!(
            output.contains("temp.user"),
            "les règles connues sont dites"
        );
        assert!(!output.contains("Tapez"), "{output}");
        assert_eq!(bench.snapshot(), before);
    }
}

/// Avant la question, et même quand il n'y a rien à nettoyer.
#[cfg(windows)]
#[test]
fn skipped_rule_is_always_shown() {
    let mut bench = with_caches();
    let elsewhere = bench.base.join("ailleurs");
    bench.env.caches.variables = vec![("npm_config_cache".into(), elsewhere.into())];
    let (code, output) = bench.clean_rules(&[], "non\n");
    assert_eq!(code, 4, "{output}");
    let question = output.find("Tapez").unwrap();
    for expected in [
        "Règles écartées :",
        "  npm.cache : déplacé par npm_config_cache vers ",
        r"ailleurs\_cacache",
        "  vscode.vsix : cache absent : ",
        "  pip.http : cache absent : ",
    ] {
        let at = output
            .find(expected)
            .unwrap_or_else(|| panic!("{expected} : {output}"));
        assert!(at < question, "{expected}");
    }
    let (code, output) = bench.clean_rules(&["npm.cache"], "");
    assert_eq!(code, 0, "{output}");
    assert!(output.contains("  npm.cache : déplacé par"), "{output}");
    assert!(output.contains("Rien à mettre en quarantaine."), "{output}");
}

#[test]
fn skipped_rules_in_scan_text_and_json() {
    let bench = bench(&TWO);
    let rules = rules_for(Platform::Windows).unwrap();
    let mut report = scan(
        &rules_for(bench_platform()).unwrap(),
        &bench.env,
        &StdFileSystem,
    );
    let skip = |id: &str, reason| SkippedRule {
        rule_id: RuleId(id.into()),
        path: Some(bench.base.join("x\u{202e}y")),
        reason,
    };
    report.skipped = vec![
        skip("npm.cache", SkipReason::Absent),
        skip(
            "nuget.http",
            SkipReason::Moved {
                variable: "LOCALAPPDATA",
            },
        ),
        skip("vscode.vsix", SkipReason::NotAFolder),
        skip("pip.http", SkipReason::Unreadable("refusé\n".into())),
    ];
    let text = render::text(&report, &rules);
    for expected in [
        "Règles écartées :\n",
        "  npm.cache : cache absent : ",
        "  nuget.http : déplacé par LOCALAPPDATA vers ",
        "  vscode.vsix : lien, jonction ou fichier à la place d'un dossier : ",
        "  pip.http : dossier illisible (refusé\\u{a}) : ",
        "x\\u{202e}y",
    ] {
        assert!(text.contains(expected), "{expected} : {text}");
    }
    assert!(text.contains("Règle temp.user"), "{text}");
    assert!(!text.contains("Règle npm.cache"), "{text}");
    assert_eq!(render::exit_code(&report), 0);

    let json: serde_json::Value =
        serde_json::from_str(&render::json(&report, &rules).unwrap()).unwrap();
    let reasons: Vec<_> = json["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rule| {
            (
                rule["rule_id"].as_str().unwrap(),
                rule["reason"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("npm.cache", "absent"),
            ("nuget.http", "moved"),
            ("vscode.vsix", "not_a_folder"),
            ("pip.http", "unreadable"),
        ]
    );
    assert_eq!(json["skipped"][1]["variable"], "LOCALAPPDATA");
    assert_eq!(json["refused_root"], false);
}

fn bench_platform() -> Platform {
    use zaki_application::Environment;
    zaki_infra::SystemEnvironment::new().platform()
}
