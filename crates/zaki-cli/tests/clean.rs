//! `zaki clean` en process, sur un arbre et une quarantaine `tempfile`.

use std::fs;
use std::path::PathBuf;
use zaki_application::{Environment, Prepared, builtin_rules};
use zaki_cli::clean::confirm_and_clean;

use zaki_domain::{
    CleaningPlan, Finding, ProposedAction, Record, RiskLevel, RuleId, TargetIdentity,
};
use zaki_infra::{FsQuarantine, JournalFile};

mod support;
use support::{Bench, TWO, bench};

fn planned_origins(bench: &Bench, execution: &str) -> Vec<PathBuf> {
    JournalFile::read(&bench.env.quarantine().join(execution))
        .unwrap()
        .records
        .into_iter()
        .filter_map(|record| match record {
            Record::Planned(planned) => Some(planned.origin),
            _ => None,
        })
        .collect()
}

/// Les lignes du plan affiché, entre son titre et les totaux.
fn displayed(output: &str) -> Vec<&str> {
    output
        .lines()
        .skip_while(|line| *line != "À mettre en quarantaine :")
        .skip(1)
        .take_while(|line| line.starts_with("  "))
        .collect()
}

#[test]
fn shows_every_file_before_confirmation() {
    let bench = bench(&TWO);
    let (code, output) = bench.answer("non\n");
    assert_eq!(code, 4, "{output}");
    let lines = displayed(&output);
    assert_eq!(lines.len(), 2, "{output}");
    for (path, size) in [("a.tmp", "10 o"), ("b.tmp", "20 o")] {
        let line = lines.iter().find(|line| line.contains(path)).unwrap();
        assert!(line.contains(size) && line.contains("temp."), "{line}");
    }
    assert!(output.contains("2 fichiers, taille 30 o."), "{output}");
    let question = output.find("Tapez « oui »").unwrap();
    assert!(output.find("a.tmp").unwrap() < question);
}

/// Les problèmes du scan sont détaillés avant la question, regroupés comme par
/// `zaki scan` : rien n'est écarté en silence.
#[test]
fn scan_issues_are_detailed_before_question() {
    let bench = bench(&TWO);
    // L'horloge du banc a 30 jours d'avance : à 60 jours, la date est dans le futur.
    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(60 * 86_400);
    let mut shown = Vec::new();
    for name in ["futur-1.tmp", "futur-2.tmp"] {
        let path = bench.env.root.join(name);
        fs::write(&path, b"x").unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(future).unwrap();
        shown.push(zaki_cli::render::display_path(&path));
    }
    let (code, output) = bench.answer("non\n");
    assert_eq!(code, 4, "{output}");
    let detail = format!(
        "Problèmes au scan :\n- date dans le futur (2) : {}\n",
        shown.join(", ")
    );
    let at = output.find(&detail);
    assert!(at.is_some(), "détail absent :\n{output}");
    assert!(at < output.find("Tapez « oui »"), "{output}");
    assert_eq!(displayed(&output).len(), 2, "{output}");
}

#[test]
fn displayed_plan_is_executed_plan() {
    let bench = bench(&TWO);
    let (code, output) = bench.answer("oui\n");
    assert_eq!(code, 0, "{output}");
    let shown: Vec<String> = displayed(&output)
        .iter()
        .map(|line| line.trim_start().split("  ").next().unwrap().to_owned())
        .collect();
    let executed: Vec<String> = planned_origins(&bench, "1")
        .iter()
        .map(|path| zaki_cli::render::display_path(path))
        .collect();
    assert_eq!(shown, executed);
}

/// Une longue entrée sans fin de ligne n'est pas lue en entier : refusée, et
/// six octets au plus sont consommés (« oui\r\n » et un de plus).
#[test]
fn long_answer_is_refused() {
    let bench = bench(&TWO);
    let long = format!("oui{}", " ".repeat(1 << 20));
    let mut input = std::io::Cursor::new(long.as_bytes());
    let (code, output) = bench.clean(&mut input);
    assert_eq!(code, 4, "{output}");
    assert!(input.position() <= 6, "lus : {} octets", input.position());
    assert!(!bench.env.quarantine().exists());
}

#[test]
fn only_oui_in_any_case_approves() {
    for answer in ["oui\n", "oui\r\n", "oui", "Oui\n", "OUI\r\n", "oUi"] {
        let bench = bench(&TWO);
        let (code, output) = bench.answer(answer);
        assert_eq!(code, 0, "{answer:?} : {output}");
        assert!(!bench.env.root.join("a.tmp").exists(), "{answer:?}");
    }
    for answer in [
        "ui\n",
        "o\n",
        "O\n",
        "ouii\n",
        "Ouii\n",
        "oui.\n",
        "purger\n",
        "non\n",
        "yes\n",
        " oui\n",
        "oui \n",
        "\n",
        "",
        "oui\noui\n",
    ] {
        let bench = bench(&TWO);
        let before = bench.snapshot();
        let (code, output) = bench.answer(answer);
        if answer == "oui\noui\n" {
            // La première ligne seule compte : c'est « oui ».
            assert_eq!(code, 0, "{answer:?}");
            continue;
        }
        assert_eq!(code, 4, "{answer:?} : {output}");
        assert!(
            output.ends_with("Abandon : rien n'a été touché.\n"),
            "{output}"
        );
        // Un simple refus n'a rien à expliquer.
        let plain = ["\n", "", "non\n"].contains(&answer);
        let why = "Réponse non reconnue : seul « oui », sans espace, approuve.\n";
        assert_eq!(output.contains(why), !plain, "{answer:?} : {output}");
        assert!(
            !bench.env.quarantine().exists(),
            "{answer:?} : quarantaine créée"
        );
        assert_eq!(bench.snapshot(), before, "{answer:?}");
    }
}

fn finding(path: PathBuf, volume: u64, action: ProposedAction) -> Finding {
    Finding {
        rule_id: RuleId("temp.user".into()),
        rule_version: 1,
        path,
        identity: TargetIdentity {
            volume,
            file: 1,
            size: 10,
            modified: std::time::SystemTime::UNIX_EPOCH,
        },
        link_count: Some(1),
        allocated: Some(10),
        risk: RiskLevel::Low,
        action,
        explanation: Default::default(),
    }
}

fn decide(bench: &Bench, prepared: Prepared, answer: &str) -> (u8, String) {
    let rules = builtin_rules().unwrap();
    let mut output = Vec::new();
    let code = confirm_and_clean(
        zaki_application::Lang::Fr,
        prepared,
        &rules,
        &bench.env,
        &FsQuarantine,
        bench.env.now(),
        &mut answer.as_bytes(),
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

#[test]
fn delete_plan_is_refused_with_reason() {
    let bench = bench(&[]);
    let path = bench.env.root.join("x.tmp");
    let plan = CleaningPlan::new(vec![finding(path.clone(), 1, ProposedAction::Delete)]);
    let prepared = Prepared {
        skipped: Vec::new(),
        plan,
        other_volume: Vec::new(),
    };
    let (code, output) = decide(&bench, prepared, "oui\n");
    assert_eq!(code, 1, "{output}");
    assert!(
        output.contains("suppression proposée, non exécutable en v0.2"),
        "{output}"
    );
    assert!(
        output.contains(&zaki_cli::render::display_path(&path)),
        "{output}"
    );
    assert!(!output.contains("Tapez"), "aucune question : {output}");
    assert!(!bench.env.quarantine().exists());
}

#[test]
fn other_volume_section() {
    let bench = bench(&TWO);
    let here = bench.env.root.join("a.tmp");
    let elsewhere = bench.base.join("ailleurs.tmp");
    let prepared = Prepared {
        skipped: Vec::new(),
        plan: CleaningPlan::new(vec![finding(here, 1, ProposedAction::Quarantine)]),
        other_volume: vec![finding(elsewhere.clone(), 2, ProposedAction::Quarantine)],
    };
    let (code, output) = decide(&bench, prepared, "non\n");
    assert_eq!(code, 4, "{output}");
    let section = output
        .split("Sur un autre volume que la quarantaine, non pris en charge en v0.2 :\n")
        .nth(1)
        .unwrap();
    let elsewhere = zaki_cli::render::display_path(&elsewhere);
    assert!(section.starts_with(&format!("  {elsewhere}\n")), "{output}");
    assert_eq!(displayed(&output).len(), 1);
    assert!(!displayed(&output)[0].contains("ailleurs"));
    assert!(output.contains("1 fichier, taille 10 o."), "{output}");
}

/// Les deux listes que les règles intégrées ne produisent pas.
#[test]
fn hidden_name_is_visible_in_other_volume_and_refusal() {
    let bench = bench(&TWO);
    let hidden = bench.base.join(support::HIDDEN);
    let prepared = Prepared {
        skipped: Vec::new(),
        plan: CleaningPlan::new(vec![finding(hidden.clone(), 1, ProposedAction::Delete)]),
        other_volume: vec![finding(hidden, 2, ProposedAction::Quarantine)],
    };
    let (code, output) = decide(&bench, prepared, "non\n");
    assert_eq!(code, 1, "{output:?}");
    support::assert_all_visible(&output);
    assert_eq!(output.matches(support::SHOWN).count(), 2, "{output:?}");
}

#[test]
fn empty_plan_exits_zero_without_question() {
    let bench = bench(&[]);
    let (code, output) = bench.answer("oui\n");
    assert_eq!(code, 0, "{output}");
    assert!(
        output.ends_with("Rien à mettre en quarantaine.\n"),
        "{output}"
    );
    assert!(!output.contains("Tapez"), "{output}");
    assert!(!bench.env.quarantine().exists());
}

/// Un fichier verrouillé (Windows) ou un dossier sans droit d'écriture (Unix) :
/// échec explicite, les autres sont traités, code 3.
#[test]
fn failure_exits_three() {
    let bench = bench(&TWO);
    let b = bench.env.root.join("sub/b.tmp");
    #[cfg(windows)]
    let _locked = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&b)
            .unwrap()
    };
    #[cfg(unix)]
    let sub = {
        use std::os::unix::fs::PermissionsExt;
        let sub = bench.env.root.join("sub");
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o500)).unwrap();
        sub
    };
    let (code, output) = bench.answer("oui\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("ÉCHEC"), "{output}");
    assert!(b.exists());
    assert!(
        !bench.env.root.join("a.tmp").exists(),
        "les autres sont traités"
    );
}

/// Les fichiers disparaissent entre la confirmation et l'exécution : ignorés,
/// pas un échec, code 0.
#[test]
fn ignored_only_exits_zero() {
    struct Vanishing<'a>(&'a Bench, &'static [u8]);
    impl std::io::Read for Vanishing<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::io::Read::read(&mut self.1, buf)
        }
    }
    impl std::io::BufRead for Vanishing<'_> {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            let away = self.0.base.join("ailleurs");
            if !away.exists() {
                fs::create_dir(&away).unwrap();
                fs::rename(self.0.env.root.join("a.tmp"), away.join("a.tmp")).unwrap();
                fs::rename(self.0.env.root.join("sub/b.tmp"), away.join("b.tmp")).unwrap();
            }
            Ok(self.1)
        }
        fn consume(&mut self, amount: usize) {
            self.1 = &self.1[amount..];
        }
    }
    let bench = bench(&TWO);
    let (code, output) = bench.clean(&mut Vanishing(&bench, b"oui\n"));
    assert_eq!(code, 0, "{output}");
    assert_eq!(
        output.matches("ignoré, le fichier a disparu").count(),
        2,
        "{output}"
    );
    assert!(
        !output.contains("zaki restore"),
        "rien à restaurer : {output}"
    );
}

#[test]
fn report_says_nothing_freed() {
    let bench = bench(&TWO);
    let (code, output) = bench.answer("oui\n");
    assert_eq!(code, 0, "{output}");
    assert_eq!(
        output.matches(": mis en quarantaine").count(),
        2,
        "{output}"
    );
    assert!(
        output.contains("Mis en quarantaine : taille 30 o. Espace libéré : 0 octet de place"),
        "{output}"
    );
    assert!(output.contains("zaki restore 1"), "{output}");
    let folder = zaki_cli::render::display_path(&bench.env.quarantine().join("1"));
    assert!(
        output.contains(&format!("Dossier de l'exécution : {folder}\n")),
        "{output}"
    );
}
