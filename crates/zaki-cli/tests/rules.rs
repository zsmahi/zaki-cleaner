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

/// Deux profils de Chrome, dont un rangé ailleurs, avec les noms de personnes de sa liste.
#[cfg(windows)]
fn with_chrome() -> support::Bench {
    use std::fs;
    let mut bench = bench(&TWO);
    let place = bench.base.join(r"Local\Google\Chrome\User Data");
    fs::create_dir_all(place.join(r"Default\Cache")).unwrap();
    fs::write(place.join(r"Default\Cache\index"), b"cache").unwrap();
    let list = r#"{"profile":{"info_cache":{
        "Default":{"name":"Prenom Secret","user_name":"secret@exemple.test"},
        "C:\\nom-secret":{"name":"Prenom Secret"}}}}"#;
    fs::write(place.join("Local State"), list).unwrap();
    bench.env.caches.local = Some(bench.base.join("Local"));
    bench.env.caches.roaming = Some(bench.base.join("Roaming"));
    bench
}

/// Un profil laissé est dit sans cacher l'autre ; aucun nom de la liste n'est montré.
#[cfg(windows)]
#[test]
fn no_personal_name_in_text_nor_json() {
    let bench = with_chrome();
    let mut rules = rules_for(Platform::Windows).unwrap();
    rules.retain(|rule| rule.id.0 == "chrome.cache");
    let report = scan(&rules, &bench.env, &StdFileSystem);
    let text = render::text(&report, &rules);
    assert!(
        text.contains("Règle chrome.cache (v1) : 1 fichier"),
        "{text}"
    );
    assert!(
        text.contains("  chrome.cache : 1 profil rangé ailleurs, laissé tel quel : "),
        "{text}"
    );
    let json = render::json(&report, &rules).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["skipped"][0]["reason"], "profiles_elsewhere");
    assert_eq!(value["skipped"][0]["count"], 1);
    let (_, cleaned) = bench.clean_rules(&["chrome.cache"], "non\n");
    for said in [text, json, cleaned] {
        assert!(!said.to_lowercase().contains("secret"), "{said}");
    }
}

/// Un seul dossier laissé sur plusieurs : l'en-tête ne dit pas que tout Chrome est écarté.
#[cfg(windows)]
#[test]
fn heading_says_when_only_a_part_is_left() {
    let bench = with_chrome();
    let mut rules = rules_for(Platform::Windows).unwrap();
    rules.retain(|rule| rule.id.0 == "chrome.cache");
    // Un fichier à la place du second dossier de cache ; aucun profil ailleurs.
    let place = bench.base.join(r"Local\Google\Chrome\User Data");
    std::fs::write(place.join(r"Default\Code Cache"), b"").unwrap();
    let list = r#"{"profile":{"info_cache":{"Default":{}}}}"#;
    std::fs::write(place.join("Local State"), list).unwrap();
    let said = || {
        let scanned = scan(&rules, &bench.env, &StdFileSystem);
        let (_, cleaned) = bench.clean_rules(&["chrome.cache"], "non\n");
        [render::text(&scanned, &rules), cleaned]
    };
    for text in said() {
        assert!(
            text.contains("Règles écartées, en tout ou en partie :\n"),
            "{text}"
        );
        assert!(text.contains("à la place d'un dossier"), "{text}");
    }
    // Plus rien d'autre à prendre : l'en-tête ordinaire.
    std::fs::remove_file(place.join(r"Default\Cache\index")).unwrap();
    for text in said() {
        assert!(text.contains("Règles écartées :\n"), "{text}");
    }
}

/// `scan`, son JSON et `clean` donnent la raison ; le code de sortie ne change pas.
#[cfg(windows)]
#[test]
fn open_browser_is_said_and_keeps_the_exit_code() {
    let cases = [
        (
            Some(vec!["Chrome.exe".to_owned()]),
            "browser_open",
            "navigateur ouvert, peut-être sans fenêtre visible\n",
        ),
        (
            None,
            "processes_unreadable",
            "impossible de savoir si le navigateur est ouvert\n",
        ),
    ];
    for (processes, id, reason) in cases {
        let mut bench = with_chrome();
        bench.env.processes = processes;
        let mut rules = rules_for(Platform::Windows).unwrap();
        rules.retain(|rule| rule.id.0 == "chrome.cache");
        let report = scan(&rules, &bench.env, &StdFileSystem);
        assert_eq!(report.findings, []);
        assert_eq!(render::exit_code(&report), 0);
        let line = format!("  chrome.cache : {reason}");
        let text = render::text(&report, &rules);
        assert!(
            text.contains(&line) && !text.contains("0 fichier"),
            "{text}"
        );
        let json: serde_json::Value =
            serde_json::from_str(&render::json(&report, &rules).unwrap()).unwrap();
        assert_eq!(json["skipped"][0]["reason"], id);
        assert_eq!(json["skipped"][0]["path"], serde_json::Value::Null);
        let (code, output) = bench.clean_rules(&["chrome.cache"], "");
        assert_eq!(code, 0, "{output}");
        assert!(output.contains(&line), "{output}");
    }
}

fn bench_platform() -> Platform {
    use zaki_application::Environment;
    zaki_infra::SystemEnvironment::new().platform()
}
