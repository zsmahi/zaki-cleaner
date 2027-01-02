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
fn clean_without_name_takes_every_low_risk_rule() {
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

/// Les modèles ne sont pris que nommés ; sans nom, leur présence est dite.
#[cfg(windows)]
#[test]
fn models_are_taken_only_when_named() {
    let mut bench = with_caches();
    let (_, output) = bench.clean_rules(&[], "non\n");
    assert!(!output.contains("whisper.models"), "{output}");
    bench.env.caches.profile = Some(bench.base.join("Profile"));
    let model = bench.base.join(r"Profile\.cache\whisper\small.pt");
    std::fs::create_dir_all(model.parent().unwrap()).unwrap();
    std::fs::write(&model, b"modele").unwrap();
    let (code, output) = bench.clean_rules(&[], "oui\n");
    assert_eq!(code, 0, "{output}");
    let left = "Laissées, à nommer pour les prendre : whisper.models.\n";
    assert!(output.starts_with(left), "{output}");
    assert!(model.exists());
    // Déplacés : dits aussi, jamais passés sous silence.
    let elsewhere = bench.base.join("ailleurs");
    bench.env.caches.variables = vec![("XDG_CACHE_HOME".into(), elsewhere.into())];
    let (_, output) = bench.clean_rules(&[], "non\n");
    assert!(
        output.contains("huggingface.models, whisper.models.\n"),
        "{output}"
    );
    bench.env.caches.variables.clear();
    let (code, output) = bench.clean_rules(&["whisper.models"], "oui\n");
    assert_eq!(code, 0, "{output}");
    assert!(!model.exists() && !output.contains("Laissées"), "{output}");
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
        skip(
            "pip.http",
            SkipReason::Unreadable(zaki_domain::Detail::Noted("refusé\n".into())),
        ),
    ];
    let text = render::text(zaki_application::Lang::Fr, &report, &rules);
    for expected in [
        "Règles écartées :\n",
        "  npm.cache : cache absent : ",
        "  nuget.http : déplacé par LOCALAPPDATA vers ",
        "  vscode.vsix : lien, jonction ou fichier à la place d'un dossier : ",
        "  pip.http : dossier illisible (noté au journal : refusé\\u{a}) : ",
        "x\\u{202e}y",
    ] {
        assert!(text.contains(expected), "{expected} : {text}");
    }
    assert!(text.contains("Règle temp.user"), "{text}");
    assert!(!text.contains("Règle npm.cache"), "{text}");
    assert_eq!(render::exit_code(&report), 0);

    let json: serde_json::Value =
        serde_json::from_str(&render::json(zaki_application::Lang::Fr, &report, &rules).unwrap())
            .unwrap();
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
    let text = render::text(zaki_application::Lang::Fr, &report, &rules);
    assert!(
        text.contains("Règle chrome.cache (v1) : 1 fichier"),
        "{text}"
    );
    assert!(
        text.contains("  chrome.cache : 1 profil rangé ailleurs, laissé tel quel : "),
        "{text}"
    );
    let json = render::json(zaki_application::Lang::Fr, &report, &rules).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["skipped"][0]["reason"], "profiles_elsewhere");
    assert_eq!(value["skipped"][0]["count"], 1);
    let (_, cleaned) = bench.clean_rules(&["chrome.cache"], "non\n");
    for said in [text, json, cleaned] {
        assert!(!said.to_lowercase().contains("secret"), "{said}");
    }
}

/// Mis de côté pour de vrai : ni la sortie ni le journal, qui écrit les chemins en
/// hexadécimal, n'ont un nom de profil ou de compte.
#[cfg(windows)]
#[test]
fn no_personal_name_in_the_journal() {
    let bench = with_chrome();
    let (code, output) = bench.clean_rules(&["chrome.cache"], "oui\n");
    assert_eq!(code, 0, "{output}");
    assert!(
        output.contains("avant de rouvrir le navigateur"),
        "{output}"
    );
    let journal = bench.env.quarantine().join("1").join("journal");
    let journal = std::fs::read_to_string(journal).unwrap().to_lowercase();
    let hex = |text: &str| -> String {
        let units = text.encode_utf16();
        units.map(|unit| format!("{unit:04x}")).collect()
    };
    // Le chemin, lui, y est bien : la recherche sait trouver un nom.
    assert!(journal.contains(&hex("Default")), "{journal}");
    for name in ["Secret", "secret", "Prenom", "exemple.test"] {
        assert!(!journal.contains(&hex(name)), "{name}");
        assert!(!journal.contains(&name.to_lowercase()), "{name}");
        assert!(!output.contains(name), "{output}");
    }
}

/// Une partie : code 1, avec la règle à désigner. Navigateur ouvert : code 3, avec la raison,
/// et l'autre règle revient.
#[cfg(windows)]
#[test]
fn browser_cache_is_put_back_whole_or_not_at_all() {
    use zaki_application::Selector;
    let mut bench = with_chrome();
    let code_cache = bench
        .base
        .join(r"Local\Google\Chrome\User Data\Default\Cache\a_0");
    std::fs::write(code_cache, b"page").unwrap();
    assert_eq!(bench.clean(&mut &b"oui\n"[..]).0, 0);
    let put_back = |bench: &support::Bench, items: Option<&[Selector]>| {
        let mut output = Vec::new();
        let quarantine = &zaki_infra::FsQuarantine;
        let code = zaki_cli::restore::run(
            zaki_application::Lang::Fr,
            "1",
            items,
            &bench.env,
            quarantine,
            &mut output,
        );
        (code, String::from_utf8(output).unwrap())
    };
    let (code, output) = put_back(&bench, Some(&[Selector::Item(0)]));
    assert_eq!(code, 1, "{output}");
    assert!(
        output.contains("Désignez toute la règle : chrome.cache"),
        "{output}"
    );
    bench.env.processes = Some(vec!["chrome.exe".into()]);
    let (code, output) = put_back(&bench, None);
    assert_eq!(code, 3, "{output}");
    assert!(
        output.contains("LAISSÉ en quarantaine, navigateur ouvert"),
        "{output}"
    );
    assert!(output.contains("a.tmp : restauré"), "{output}");
    bench.env.processes = Some(Vec::new());
    let (code, output) = put_back(&bench, None);
    assert_eq!(code, 0, "{output}");
}

/// Navigateur ouvert entre l'analyse et le premier fichier : dit, laissé, code 3.
#[cfg(windows)]
#[test]
fn browser_opened_after_the_question_is_said() {
    use std::io::{BufReader, Read};
    /// Ouvre le navigateur quand la réponse est lue.
    struct Opening<'a>(&'a std::cell::Cell<bool>, &'a [u8]);
    impl Read for Opening<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.0.set(true);
            self.1.read(buffer)
        }
    }
    let mut bench = with_chrome();
    let open = std::rc::Rc::new(std::cell::Cell::new(false));
    bench.env.opened = Some(("chrome.exe".into(), open.clone()));
    let mut input = BufReader::new(Opening(&open, b"oui\n"));
    let (code, output) = bench.clean(&mut input);
    assert_eq!(code, 3, "{output}");
    let said = "LAISSÉ à sa place, navigateur ouvert, peut-être sans fenêtre visible";
    assert!(output.contains(said), "{output}");
    assert!(output.contains("a.tmp : mis en quarantaine"), "{output}");
    let index = r"Local\Google\Chrome\User Data\Default\Cache\index";
    assert!(bench.base.join(index).exists());
}

/// Purger une partie d'un cache condamne le reste : dit avant la question. Rien pour le cache
/// entier, pour une partie d'une autre règle, ni si aucun fichier de ce cache n'est au plan ou
/// si le reste était déjà condamné.
#[cfg(windows)]
#[test]
fn purging_part_of_a_browser_cache_is_said_before_the_question() {
    use zaki_application::Selector;
    let bench = with_chrome();
    let cache = r"Local\Google\Chrome\User Data\Default\Cache\a_0";
    std::fs::write(bench.base.join(cache), b"page").unwrap();
    std::fs::write(bench.base.join(cache).with_file_name("a_1"), b"page").unwrap();
    std::fs::write(bench.env.root.join("b.tmp"), b"x").unwrap();
    assert_eq!(bench.clean(&mut &b"oui\n"[..]).0, 0);
    let answered = |items: Option<&[Selector]>, answer: &str| {
        let mut output = Vec::new();
        let quarantine = &zaki_infra::FsQuarantine;
        let mut answer = answer.as_bytes();
        let code = zaki_cli::purge::run(
            zaki_application::Lang::Fr,
            "1",
            items,
            &bench.env,
            quarantine,
            &mut answer,
            &mut output,
        );
        (code, String::from_utf8(output).unwrap())
    };
    let asked = |items: Option<&[Selector]>| {
        let (code, output) = answered(items, "non\n");
        assert_eq!(code, 4, "{output}");
        output
    };
    let whole = asked(None);
    let item = |name: &str| {
        let line = whole.lines().find(|line| line.contains(name)).unwrap();
        let number = line.split_whitespace().next().unwrap();
        Selector::Item(number.parse().unwrap())
    };
    let said = "le reste ne pourra plus être remis en place";
    let part = asked(Some(&[item("a_0")]));
    assert!(part.contains(said), "{part}");
    assert!(part.find(said) < part.find("Tapez"), "{part}");
    for output in [
        whole.clone(),
        asked(Some(&[Selector::Rule("chrome.cache".into())])),
        asked(Some(&[item("a.tmp")])),
    ] {
        assert!(!output.contains(said), "{output}");
    }
    // Le seul fichier de ce cache choisi a disparu : le plan n'a que celui de l'autre règle.
    let Selector::Item(number) = item("a_0") else {
        unreachable!()
    };
    let aside = bench.env.quarantine().join("1").join("files");
    std::fs::remove_file(aside.join(number.to_string())).unwrap();
    let other = asked(Some(&[item("a_0"), item("a.tmp")]));
    assert!(!other.contains(said), "{other}");
    // Une partie déjà purgée : le reste ne pouvait déjà plus revenir.
    let (code, output) = answered(Some(&[item("a_1")]), "purger\n");
    assert!(code == 0 && output.contains(said), "{output}");
    let again = asked(Some(&[item("index")]));
    assert!(!again.contains(said), "{again}");
}

/// Un cache choisi en entier, dont un fichier a été remplacé : il restera, seul et inutile.
#[cfg(windows)]
#[test]
fn a_replaced_file_left_behind_is_said_before_the_question() {
    let bench = with_chrome();
    let cache = r"Local\Google\Chrome\User Data\Default\Cache\a_0";
    std::fs::write(bench.base.join(cache), b"page").unwrap();
    assert_eq!(bench.clean_rules(&["chrome.cache"], "oui\n").0, 0);
    let aside = bench.env.quarantine().join("1").join("files");
    let is_page = |path: &std::path::PathBuf| std::fs::read(path).unwrap() == b"page";
    let mut files = std::fs::read_dir(&aside)
        .unwrap()
        .map(|e| e.unwrap().path());
    let page = files.find(is_page).unwrap();
    let other = bench.base.join("autre");
    std::fs::write(&other, b"autre").unwrap();
    std::fs::remove_file(&page).unwrap();
    std::fs::rename(&other, &page).unwrap();
    let mut output = Vec::new();
    let quarantine = &zaki_infra::FsQuarantine;
    let code = zaki_cli::purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        quarantine,
        &mut &b"non\n"[..],
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(code, 4, "{output}");
    let said = output.find("le reste ne pourra plus être remis en place");
    assert!(said.is_some() && said < output.find("Tapez"), "{output}");
}

/// Ouvert entre l'analyse et la question : son cache sera laissé, la question le dit. Elle dit
/// aussi, ouvert ou non, que la remise en place ne marche en général qu'avant de le rouvrir.
#[cfg(windows)]
#[test]
fn browser_opened_before_the_question_is_said() {
    use zaki_application::{Environment, prepare, quarantine_volume};
    use zaki_cli::clean::confirm_and_clean;
    use zaki_infra::FsQuarantine;
    let open = Some(vec!["chrome.exe".to_owned()]);
    let left = "son cache sera laissé";
    // Un fichier au plan, puis plus de 50 : le résumé.
    for count in [0, 60] {
        for (processes, said) in [
            (Some(Vec::new()), None),
            (open.clone(), Some("Navigateur ouvert")),
            (
                None,
                Some("Impossible de savoir si le navigateur est ouvert"),
            ),
        ] {
            let mut bench = with_chrome();
            let cache = bench
                .base
                .join(r"Local\Google\Chrome\User Data\Default\Cache");
            for n in 0..count {
                std::fs::write(cache.join(format!("f_{n}")), b"page").unwrap();
            }
            let mut rules = rules_for(Platform::Windows).unwrap();
            rules.retain(|rule| rule.id.0 == "chrome.cache");
            let volume = quarantine_volume(&bench.env, &FsQuarantine).unwrap();
            let report = scan(&rules, &bench.env, &StdFileSystem);
            let prepared = prepare(&report, volume).unwrap();
            bench.env.processes = processes;
            let (env, mut output) = (&bench.env, Vec::new());
            let (now, mut answer) = (env.now(), &b"non\n"[..]);
            let code = confirm_and_clean(
                zaki_application::Lang::Fr,
                prepared,
                &rules,
                env,
                &FsQuarantine,
                now,
                &mut answer,
                &mut output,
            );
            let output = String::from_utf8(output).unwrap();
            assert_eq!(code, 4, "{output}");
            assert!(
                output.contains("avant de rouvrir le navigateur"),
                "{output}"
            );
            assert_eq!(output.contains(left), said.is_some(), "{output}");
            assert!(said.is_none_or(|said| output.contains(said)), "{output}");
            assert!(!output.contains("tenu en écriture"), "{output}");
        }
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
        [
            render::text(zaki_application::Lang::Fr, &scanned, &rules),
            cleaned,
        ]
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
        let text = render::text(zaki_application::Lang::Fr, &report, &rules);
        assert!(
            text.contains(&line) && !text.contains("0 fichier"),
            "{text}"
        );
        let json: serde_json::Value = serde_json::from_str(
            &render::json(zaki_application::Lang::Fr, &report, &rules).unwrap(),
        )
        .unwrap();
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
