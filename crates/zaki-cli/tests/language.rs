//! Les mots qui approuvent, dans chaque langue : seul celui de la langue affichée approuve.

use std::path::Path;

use zaki_application::Lang;
use zaki_cli::{clean, purge};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, TWO, bench};

fn cleaned(lang: Lang, bench: &Bench, answer: &str) -> (u8, String) {
    let (env, mut input, mut output) = (&bench.env, answer.as_bytes(), Vec::new());
    let (fs, quarantine) = (&StdFileSystem, &FsQuarantine);
    let code = clean::run(lang, &[], env, fs, quarantine, &mut input, &mut output);
    (code, String::from_utf8(output).unwrap())
}

fn purged(lang: Lang, bench: &Bench, answer: &str) -> (u8, String) {
    let (env, mut input, mut output) = (&bench.env, answer.as_bytes(), Vec::new());
    let quarantine = &FsQuarantine;
    let code = purge::run(lang, "1", None, env, quarantine, &mut input, &mut output);
    (code, String::from_utf8(output).unwrap())
}

/// Chaque fichier et son contenu, journal compris.
fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(snapshot(&path));
        } else {
            // Le verrou de la quarantaine ne se lit pas toujours : son nom suffit.
            let content = std::fs::read(&path).unwrap_or_default();
            found.push((path, content));
        }
    }
    found.sort();
    found
}

#[test]
fn words_of_the_other_language_never_quarantine() {
    let bench = bench(&TWO);
    let before = snapshot(&bench.env.root);
    for (lang, answers) in [
        (Lang::Fr, ["yes", "YES", "delete", "purger", "list"]),
        (Lang::En, ["oui", "OUI", "delete", "purger", "liste"]),
    ] {
        for answer in answers {
            let (code, output) = cleaned(lang, &bench, &format!("{answer}\n"));
            assert_eq!(code, 4, "{lang:?} {answer} : {output}");
            let said = lang.pick(["Réponse non reconnue", "Answer not recognised"]);
            assert!(output.contains(said), "{answer} : {output}");
            assert_eq!(snapshot(&bench.env.root), before, "{lang:?} {answer}");
        }
    }
    assert!(!bench.env.quarantine().join("1").exists());
}

#[test]
fn words_of_the_other_language_never_purge() {
    let bench = bench(&TWO);
    assert_eq!(cleaned(Lang::En, &bench, "YES\n").0, 0);
    let before = snapshot(&bench.env.quarantine());
    for (lang, answers) in [
        (Lang::Fr, ["delete", "oui", "yes", "Purger", "purger "]),
        (Lang::En, ["purger", "yes", "oui", "Delete", "delete "]),
    ] {
        for answer in answers {
            let (code, output) = purged(lang, &bench, &format!("{answer}\n"));
            assert_eq!(code, 4, "{lang:?} {answer} : {output}");
            let said = lang.pick(["Réponse non reconnue", "Answer not recognised"]);
            assert!(output.contains(said), "{answer} : {output}");
            assert_eq!(snapshot(&bench.env.quarantine()), before, "{answer}");
        }
    }
    let (code, output) = purged(Lang::En, &bench, "delete\n");
    assert_eq!(code, 0, "{output}");
    assert!(snapshot(&bench.env.quarantine()).len() < before.len());
}

/// « no » et « non » refusent sans reproche ; la question annonce le mot qu'elle attend.
#[test]
fn each_language_announces_and_refuses_with_its_own_words() {
    let bench = bench(&TWO);
    for (lang, no, yes, other) in [
        (Lang::Fr, "non", "« oui »", "yes"),
        (Lang::En, "no", "“yes”", "oui"),
    ] {
        let (code, output) = cleaned(lang, &bench, &format!("{no}\n"));
        assert_eq!(code, 4);
        assert!(output.contains(yes) && !output.contains(other), "{output}");
        assert!(!output.contains("reconnue") && !output.contains("recognised"));
    }
}

/// Au-delà de 50 fichiers, « list » montre chaque fichier et n'approuve rien.
#[test]
fn list_is_shown_in_english() {
    let names: Vec<String> = (0..60).map(|n| format!("{n}.tmp")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let bench = bench(&files);
    let (code, output) = cleaned(Lang::En, &bench, "list temp.user\n\nno\n");
    assert_eq!(code, 4);
    assert!(output.contains("“list” or “list <rule>”"), "{output}");
    assert!(output.contains("59.tmp"), "{output}");
    assert!(output.contains("Page 1 of 1. End of the list."), "{output}");
}
