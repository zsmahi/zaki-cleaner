//! Au-delà de 50 fichiers : résumé par règle, liste complète à la demande, et rien qui
//! approuve ailleurs qu'à la question. En process, dans un dossier `tempfile`.

#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, Cursor, Write};
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_application::{
    Environment, Lang, Prepared, SkipReason, SkippedRule, prepare, quarantine_volume, rules_for,
    scan,
};
use zaki_cli::clean::confirm_and_clean;
use zaki_cli::purge::plan_text;
use zaki_cli::render::display_path;
use zaki_cli::{purge, restore};
use zaki_domain::{PurgeEntry, PurgePlan, Record, Rule, RuleId, Shown, TargetIdentity};
use zaki_infra::{FsQuarantine, JournalFile, StdFileSystem};

use zaki_application::Selector;

mod support;
use support::{Bench, HIDDEN, assert_all_visible, assert_labelled, bench};

/// Deux règles sur la même racine d'essai, un fichier sur deux chacune.
const RULES: [&str; 2] = ["temp.pair", "temp.user"];
const CLEAN: &str = "Tapez « oui » pour mettre ces fichiers en quarantaine";
const PURGE: &str = "Tapez « purger » pour détruire ces fichiers";
const OR_LIST: &str = ", « liste » ou « liste <règle> » pour voir chaque fichier : ";

fn with_files(count: usize) -> Bench {
    let names: Vec<String> = (0..count)
        .map(|n| format!("d{}/{n:04}.tmp", n % 7))
        .collect();
    let files: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), &b"0123456789"[..]))
        .collect();
    bench(&files)
}

fn prepared(bench: &Bench) -> (Prepared, Vec<Rule>) {
    let env = &bench.env;
    let mut rules = rules_for(env.platform()).unwrap();
    rules.retain(|rule| rule.id.0 == "temp.user");
    let mut report = scan(&rules, env, &StdFileSystem);
    for finding in report.findings.iter_mut().step_by(2) {
        finding.rule_id = RuleId(RULES[0].into());
    }
    let mut pair = rules[0].clone();
    pair.id = RuleId(RULES[0].into());
    rules.push(pair);
    let volume = quarantine_volume(env, &FsQuarantine).unwrap();
    (prepare(&report, volume).unwrap(), rules)
}

fn clean_to(bench: &Bench, input: &mut dyn io::BufRead, output: &mut dyn Write) -> u8 {
    let (prepared, rules) = prepared(bench);
    let env = &bench.env;
    confirm_and_clean(
        zaki_application::Lang::Fr,
        prepared,
        &rules,
        env,
        &FsQuarantine,
        env.now(),
        input,
        output,
    )
}

fn clean(bench: &Bench, answers: &str) -> (u8, String) {
    let mut output = Vec::new();
    let code = clean_to(bench, &mut answers.as_bytes(), &mut output);
    (code, String::from_utf8(output).unwrap())
}

fn purged(bench: &Bench, answers: &str) -> (u8, String) {
    let (mut output, mut input) = (Vec::new(), answers.as_bytes());
    let code = purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut input,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

fn records(bench: &Bench) -> Vec<Record> {
    JournalFile::read(&bench.env.quarantine().join("1"))
        .unwrap()
        .records
}

/// Fichiers présents dans la quarantaine de l'exécution 1.
fn in_quarantine(bench: &Bench) -> usize {
    let files = bench.env.quarantine().join("1").join("files");
    fs::read_dir(files).map_or(0, Iterator::count)
}

/// Les lignes des pages : le chemin seul, sans numéro ni détail.
fn listed(output: &str) -> Vec<&str> {
    let paths = output.lines().filter(|line| line.contains(".tmp  taille "));
    paths
        .map(|line| {
            let path = line.split("  taille ").next().unwrap();
            path.rsplit("  ").next().unwrap()
        })
        .collect()
}

#[test]
fn fifty_files_are_listed() {
    let bench = with_files(50);
    let (code, output) = clean(&bench, "liste\n");
    assert_eq!(code, 4, "« liste » n'est pas proposé : {output}");
    assert_eq!(listed(&output).len(), 50, "{output}");
    assert!(output.contains(&format!("{CLEAN} : ")), "{output}");
    let (code, output) = clean(&bench, "oui\n");
    assert_eq!(code, 0);
    assert_eq!(output.matches(" : mis en quarantaine\n").count(), 50);
    let (code, output) = purged(&bench, "liste\n");
    assert_eq!((code, listed(&output).len()), (4, 50), "{output}");
    assert!(output.contains(&format!("{PURGE} : ")), "{output}");
}

#[test]
fn fifty_one_files_are_summarized() {
    let bench = with_files(51);
    let (code, output) = clean(&bench, "non\n");
    assert_eq!(code, 4, "{output}");
    assert!(listed(&output).is_empty(), "{output}");
    assert!(
        output.contains("  temp.pair  26 fichiers, taille 260 o, "),
        "{output}"
    );
    assert!(
        output.contains("  temp.user  25 fichiers, taille 250 o, "),
        "{output}"
    );
    assert!(
        output.contains("Total : 51 fichiers, taille 510 o, "),
        "{output}"
    );
    assert!(output.contains(&display_path(&bench.env.root)), "{output}");
    assert!(
        output.contains("La place ne sera rendue qu'à la purge."),
        "{output}"
    );
    assert!(output.contains(&format!("{CLEAN}{OR_LIST}")), "{output}");
    assert_labelled(&output);

    let (code, output) = clean(&bench, "oui\n");
    assert_eq!(code, 0, "{output}");
    let report = output.split("Exécution 1 :").nth(1).unwrap();
    assert!(
        report.contains("  temp.pair : 26 fichiers, mis en quarantaine\n"),
        "{report}"
    );
    assert!(
        report.contains("  temp.user : 25 fichiers, mis en quarantaine\n"),
        "{report}"
    );
    assert!(!report.contains(".tmp : "), "{report}");

    let (code, output) = purged(&bench, "non\n");
    assert_eq!(code, 4, "{output}");
    assert!(listed(&output).is_empty(), "{output}");
    assert!(
        output.contains("  temp.pair  26 fichiers, taille 260 o, "),
        "{output}"
    );
    assert!(output.contains(&format!("{PURGE}{OR_LIST}")), "{output}");
    assert_labelled(&output);
}

/// Nombre et taille de chaque règle : ceux de `liste <règle>`, et la somme fait le total.
#[test]
fn summary_equals_sum_of_list() {
    let bench = with_files(120);
    // Tailles toutes différentes.
    for (n, path) in bench
        .snapshot()
        .iter()
        .filter(|(p, ..)| p.is_file())
        .enumerate()
    {
        fs::write(&path.0, vec![1; n + 1]).unwrap();
    }
    // Place sur le disque de chaque règle, lue par le scan.
    let plan = prepared(&bench).0.plan.unwrap();
    let place = |rule: &str| -> String {
        let entries = plan.entries().iter().filter(|e| e.rule_id.0 == rule);
        zaki_cli::render::format_size(Lang::Fr, entries.map(|e| e.allocated.unwrap()).sum())
    };
    let mut all = Vec::new();
    let mut bytes = 0;
    for rule in RULES {
        let (code, output) = clean(&bench, &format!("liste {rule}\n\nnon\n"));
        assert_eq!(code, 4, "{output}");
        let lines: Vec<&str> = output.lines().filter(|l| l.contains(".tmp  ")).collect();
        assert!(
            lines.iter().all(|l| l.ends_with(&format!("({rule})"))),
            "{output}"
        );
        let size: u64 = lines
            .iter()
            .map(|l| {
                l.split("taille ")
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
            })
            .map(|size| size.parse::<u64>().unwrap())
            .sum();
        let summary = output
            .lines()
            .find(|l| l.starts_with(&format!("  {rule}  ")))
            .unwrap();
        let size_text = zaki_cli::render::format_size(Lang::Fr, size);
        let expected = format!("  {rule}  {} fichiers, taille {size_text}, ", lines.len());
        assert!(summary.starts_with(&expected), "{summary} / {expected}");
        assert_ne!(place(rule), size_text);
        let expected = format!("place sur le disque {}", place(rule));
        assert!(summary.ends_with(&expected), "{summary} / {expected}");
        bytes += size;
        all.extend(listed(&output).into_iter().map(str::to_owned));
    }
    all.sort();
    all.dedup();
    assert_eq!((all.len(), bytes), (120, (1..=120).sum()));
    let (_, output) = clean(&bench, "non\n");
    let total = zaki_cli::render::format_size(Lang::Fr, bytes);
    assert!(
        output.contains(&format!("Total : 120 fichiers, taille {total}, ")),
        "{output}"
    );
}

/// Les chemins de `liste` sont les « prévu » du journal, dans l'ordre.
#[test]
fn list_is_the_executed_plan() {
    let bench = with_files(230);
    let (code, output) = clean(&bench, "liste\n\n\n\noui\n");
    assert_eq!(code, 0, "{output}");
    let planned: Vec<String> = records(&bench)
        .iter()
        .filter_map(|record| match record {
            Record::Planned(planned) => Some(display_path(&planned.origin)),
            _ => None,
        })
        .collect();
    assert_eq!(planned.len(), 230);
    assert_eq!(listed(&output), planned);

    let (code, output) = purged(&bench, "liste\n\n\n\npurger\n");
    assert_eq!(code, 0, "{output}");
    let order: Vec<u64> = records(&bench)
        .iter()
        .filter_map(|record| match record {
            Record::PurgePlanned { item, .. } => Some(*item),
            _ => None,
        })
        .collect();
    let shown: Vec<u64> = output
        .lines()
        .filter(|line| line.contains(".tmp  taille "))
        .map(|line| {
            line.trim_start()
                .split("  ")
                .next()
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    assert_eq!((order.len(), &shown), (230, &order));
    assert_eq!(listed(&output), planned);
    assert_eq!(in_quarantine(&bench), 0);
}

/// « oui » ou « purger » dans une page, même la dernière, ramène à la question.
#[test]
fn approval_word_inside_pages_never_approves() {
    let bench = with_files(120);
    let before = bench.snapshot();
    for answers in [
        "liste\noui\n",
        "liste\nOUI\n",
        "liste\n\noui\n",
        "liste temp.user\noui\n",
    ] {
        let (code, output) = clean(&bench, answers);
        assert_eq!(code, 4, "{answers:?} : {output}");
        assert_eq!(output.matches(CLEAN).count(), 2, "{answers:?} : {output}");
        assert_eq!(bench.snapshot(), before, "{answers:?}");
    }
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let journal = records(&bench);
    for answers in [
        "liste\npurger\n",
        "liste\n\npurger\n",
        "liste temp.pair\npurger\n",
    ] {
        let (code, output) = purged(&bench, answers);
        assert_eq!(code, 4, "{answers:?} : {output}");
        assert_eq!(output.matches(PURGE).count(), 2, "{answers:?} : {output}");
        assert_eq!(
            (in_quarantine(&bench), records(&bench)),
            (120, journal.clone())
        );
    }
}

/// Une réponse trop longue dans une page abandonne tout : la raison est dite aussi.
#[test]
fn overlong_answer_in_a_page_is_explained() {
    let bench = with_files(120);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let (code, output) = purged(&bench, &format!("liste\n{}\n", "x".repeat(200)));
    assert_eq!((code, in_quarantine(&bench)), (4, 120), "{output}");
    assert!(output.contains("Réponse non reconnue"), "{output}");
}

#[test]
fn end_of_input_in_pages_abandons() {
    let bench = with_files(120);
    let before = bench.snapshot();
    for answers in ["liste\n", "liste", "liste\n\n", "liste\noui"] {
        let (code, output) = clean(&bench, answers);
        assert_eq!(code, 4, "{answers:?} : {output}");
        assert!(
            output.ends_with("Abandon : rien n'a été touché.\n"),
            "{output}"
        );
        // Fin de l'entrée : abandon tout de suite. « oui » sur une page : la question revient.
        let asked = if answers.ends_with("oui") { 2 } else { 1 };
        assert_eq!(
            output.matches(CLEAN).count(),
            asked,
            "{answers:?} : {output}"
        );
        assert_eq!(bench.snapshot(), before, "{answers:?}");
    }
}

/// `liste <règle>` à la purge : les fichiers de cette règle, tous, et aucun autre.
#[test]
fn purge_list_of_a_rule_is_that_rule() {
    let bench = with_files(120);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let of_rule: Vec<String> = records(&bench)
        .iter()
        .filter_map(|record| match record {
            Record::Planned(planned) if planned.rule_id.0 == RULES[0] => {
                Some(display_path(&planned.origin))
            }
            _ => None,
        })
        .collect();
    let (code, output) = purged(&bench, "liste temp.pair\n\nnon\n");
    assert_eq!((code, of_rule.len()), (4, 60), "{output}");
    assert_eq!(listed(&output), of_rule);
}

/// Le reste d'une réponse trop longue ne doit jamais être lu comme la réponse suivante,
/// quelle que soit sa longueur.
#[test]
fn overlong_answer_never_leaves_an_approval_behind() {
    let bench = with_files(60);
    let before = bench.snapshot();
    for start in ["", "liste\n"] {
        for padding in 0..40 {
            if start.is_empty() && padding == 0 {
                continue; // « oui » seul : approuvé, vu ailleurs.
            }
            let answers = format!("{start}{}oui\n", "x".repeat(padding));
            let (code, output) = clean(&bench, &answers);
            assert_eq!(code, 4, "{answers:?} : {output}");
            assert_eq!(bench.snapshot(), before, "{answers:?}");
        }
    }
}

/// La sortie se ferme après `left` écritures : rien n'est lu ensuite, rien ne bouge.
struct Closing {
    left: usize,
}

impl Write for Closing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.left -= 1;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn display_failure_executes_nothing() {
    let bench = with_files(120);
    let before = bench.snapshot();
    // Question, page 1, page 2, fin de liste, question : fermée avant chacune.
    for left in 0..5 {
        let mut input = Cursor::new(b"liste\n\n\noui\n");
        let code = clean_to(&bench, &mut input, &mut Closing { left });
        assert_eq!(code, 1, "{left}");
        assert_eq!(input.position(), [0, 6, 7, 8, 8][left], "{left}");
        assert_eq!(bench.snapshot(), before, "{left}");
    }
}

/// Question vue et approuvée, puis sortie fermée : ni l'avancement ni le compte rendu
/// n'arrêtent l'exécution.
#[test]
fn progress_failure_does_not_stop() {
    let mut calls = 0;
    let mut closed = Closing { left: 0 };
    let mut step = zaki_cli::summary::progress(
        zaki_application::Lang::Fr,
        &mut closed,
        std::time::Duration::ZERO,
    );
    for done in 1..=3 {
        step(zaki_application::Step::Done(done), 3);
        calls += 1;
    }
    assert_eq!(calls, 3);

    let bench = with_files(60);
    let mut input = Cursor::new(b"oui\n");
    let code = clean_to(&bench, &mut input, &mut Closing { left: 1 });
    assert_eq!((code, in_quarantine(&bench)), (0, 60));
}

#[test]
fn question_is_asked_again_after_list() {
    let bench = with_files(60);
    let (code, output) = clean(&bench, "liste\n\nliste temp.user\nx\nnon\n");
    assert_eq!(code, 4, "{output}");
    let title = "À mettre en quarantaine :";
    assert_eq!(output.matches(title).count(), 3, "résumé entier : {output}");
    assert_eq!(output.matches(CLEAN).count(), 3, "{output}");
    // Règle inconnue, ou autre écriture : comme toute autre réponse, un abandon.
    for answer in [
        "liste x.y\n",
        "liste  temp.user\n",
        "listes\n",
        "Liste\n",
        "liste \n",
    ] {
        let (code, output) = clean(&bench, answer);
        assert_eq!((code, output.matches(CLEAN).count()), (4, 1), "{answer:?}");
    }
}

/// Une règle écartée est redite avec la question, pas seulement avant la liste.
#[test]
fn skipped_rules_are_repeated_with_the_question() {
    let bench = with_files(60);
    let (mut prepared, rules) = prepared(&bench);
    prepared.skipped = vec![SkippedRule {
        rule_id: RuleId("pip.http".into()),
        path: None,
        reason: SkipReason::NotAFolder,
    }];
    let (env, mut output) = (&bench.env, Vec::new());
    let mut input = &b"liste\n\nnon\n"[..];
    let now = env.now();
    let code = confirm_and_clean(
        zaki_application::Lang::Fr,
        prepared,
        &rules,
        env,
        &FsQuarantine,
        now,
        &mut input,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!((code, output.matches(CLEAN).count()), (4, 2), "{output}");
    assert_eq!(output.matches("pip.http").count(), 2, "{output}");
}

/// « liste temp.user », sa fin de ligne et un caractère de trop : jamais plus.
#[test]
fn answer_bound_still_holds() {
    let bench = with_files(60);
    let bound = "liste temp.user".len() as u64 + 3;
    let long = "x".repeat(1 << 20);
    let mut input = Cursor::new(long.as_bytes());
    assert_eq!(clean_to(&bench, &mut input, &mut Vec::new()), 4);
    assert_eq!(input.position(), bound);
    let long = format!("liste\n{long}");
    let mut input = Cursor::new(long.as_bytes());
    assert_eq!(clean_to(&bench, &mut input, &mut Vec::new()), 4);
    assert_eq!(input.position(), 6 + bound);
}

/// 200 places reprises : 200 échecs, 200 lignes entières ; les réussites sont comptées.
#[test]
fn every_failure_is_listed() {
    let bench = with_files(260);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let origins: Vec<PathBuf> = records(&bench)
        .into_iter()
        .filter_map(|record| match record {
            Record::Planned(planned) => Some(planned.origin),
            _ => None,
        })
        .collect();
    for origin in &origins[..200] {
        fs::write(origin, b"repris").unwrap();
    }
    let mut output = Vec::new();
    let code = restore::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(code, 3);
    for (item, origin) in origins.iter().enumerate() {
        let line = format!(
            "  {item}  {} : ÉCHEC, emplacement occupé",
            display_path(origin)
        );
        assert_eq!(output.contains(&line), item < 200, "{line}");
    }
    assert_eq!(output.matches("ÉCHEC").count(), 200);
    assert_eq!(
        output.matches(" : 30 fichiers, restauré\n").count(),
        2,
        "{output}"
    );
}

/// 60 introuvables avant « purger », puis 60 échecs après : autant de lignes entières.
#[test]
fn every_purge_problem_is_listed() {
    let bench = with_files(180);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let files = bench.env.quarantine().join("1").join("files");
    let gone = |item: usize| fs::remove_file(files.join(item.to_string())).unwrap();
    (0..60).for_each(gone);
    let origins: Vec<String> = records(&bench)
        .iter()
        .filter_map(|record| match record {
            Record::Planned(planned) => Some(display_path(&planned.origin)),
            _ => None,
        })
        .collect();
    let (_, output) = purged(&bench, "non\n");
    for (item, origin) in origins.iter().enumerate() {
        let line = format!("  {item}  {origin} : INTROUVABLE en quarantaine");
        assert_eq!(output.contains(&line), item < 60, "{line}");
    }

    /// Répond « purger » après avoir retiré 60 fichiers montrés.
    struct Late<F: FnMut()>(F, &'static [u8]);
    impl<F: FnMut()> io::Read for Late<F> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            (self.0)();
            self.1.read(buffer)
        }
    }
    let mut removed = false;
    let late = Late(
        || {
            if !std::mem::replace(&mut removed, true) {
                (60..120).for_each(gone);
            }
        },
        b"purger\n",
    );
    let (mut output, mut input) = (Vec::new(), io::BufReader::new(late));
    let code = purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut input,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(code, 3, "{output}");
    let report = output.split(PURGE).nth(1).unwrap();
    for (item, origin) in origins.iter().enumerate() {
        let line = format!("  {item}  {origin} : ");
        assert_eq!(report.contains(&line), (60..120).contains(&item), "{line}");
    }
    assert_eq!(in_quarantine(&bench), 0);
}

/// Un cache dont le dossier a disparu : le refus nomme le dossier attendu, une fois.
#[test]
fn missing_root_is_named() {
    let mut bench = with_files(0);
    bench.env.caches.local = Some(bench.base.join("Local"));
    let folder = bench.base.join("Local").join("npm-cache").join("_cacache");
    fs::create_dir_all(&folder).unwrap();
    for n in 0..60 {
        fs::write(folder.join(format!("{n}.tmp")), "x").unwrap();
    }
    let mut rule = rules_for(bench.env.platform()).unwrap().remove(0);
    rule.root = zaki_domain::RootVar::NpmCache;
    let report = scan(std::slice::from_ref(&rule), &bench.env, &StdFileSystem);
    let volume = quarantine_volume(&bench.env, &FsQuarantine).unwrap();
    let prepared = prepare(&report, volume).unwrap();
    let (env, mut output) = (&bench.env, Vec::new());
    let now = env.now();
    let mut input = &b"oui\n"[..];
    let rules = [rule];
    let code = confirm_and_clean(
        zaki_application::Lang::Fr,
        prepared,
        &rules,
        env,
        &FsQuarantine,
        now,
        &mut input,
        &mut output,
    );
    assert_eq!(code, 0);
    fs::remove_dir_all(bench.base.join("Local").join("npm-cache")).unwrap();
    let mut output = Vec::new();
    let code = restore::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(code, 3);
    let line = format!("Dossier attendu : {} (absent). ", display_path(&folder));
    assert_eq!(output.matches(&line).count(), 1, "{output}");
    assert_eq!(
        output.matches("REFUSÉ, dossier attendu").count(),
        60,
        "{output}"
    );
    assert_eq!(in_quarantine(&bench), 60);
}

fn entry(item: u64, modified: bool, links: u64, allocated: Option<u64>) -> PurgeEntry {
    let rule = ["npm.cache", "nuget.http", "pip.http"][usize::try_from(item % 3).unwrap()];
    PurgeEntry {
        shown: Shown {
            item,
            identity: TargetIdentity {
                volume: 1,
                file: item.into(),
                size: 10,
                modified: SystemTime::UNIX_EPOCH,
            },
            links,
        },
        rule_id: RuleId(rule.into()),
        // Long : un chemin tronqué ne passerait pas.
        origin: format!("/cache/{}/{item}.fin", "long".repeat(60)).into(),
        allocated,
        modified,
    }
}

fn shown_plan(entries: Vec<PurgeEntry>) -> String {
    plan_text(
        zaki_application::Lang::Fr,
        &PurgePlan::new("1".into(), entries).unwrap(),
        "",
    )
}

/// 11 000 éléments dont 200 « MODIFIÉ » dans trois règles : ces 200 chemins entiers sont
/// là avant la question, sans « liste », et aucun autre.
#[test]
fn every_modified_file_is_listed_before_purger() {
    let modified = |item: u64| item % 55 == 7;
    let entries: Vec<_> = (0..11_000)
        .map(|n| entry(n, modified(n), 1, Some(8)))
        .collect();
    let paths: Vec<String> = entries.iter().map(|e| display_path(&e.origin)).collect();
    let text = shown_plan(entries);
    let lines: Vec<&str> = text.lines().filter(|line| line.contains(".fin")).collect();
    assert_eq!(lines.len(), 200);
    for (item, path) in (0u64..).zip(&paths).filter(|(item, _)| modified(*item)) {
        let start = format!("  {item}  {path}  taille ");
        let line = lines.iter().find(|line| line.starts_with(&start)).unwrap();
        assert!(line.ends_with("MODIFIÉ"), "{line}");
    }
    assert!(
        text.contains("Dont 200 fichiers MODIFIÉ depuis le scan."),
        "{text}"
    );
    assert!(text.ends_with(&format!("{PURGE}{OR_LIST}")), "{text}");
}

/// Liens physiques, introuvable et substitut : dits avant « purger », sans « liste ».
#[test]
fn special_cases_are_visible_without_list() {
    let bench = with_files(60);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let files = bench.env.quarantine().join("1").join("files");
    fs::hard_link(files.join("5"), bench.base.join("autre-nom")).unwrap();
    for item in ["6", "7"] {
        fs::rename(files.join(item), bench.base.join(item)).unwrap();
    }
    fs::create_dir(files.join("7")).unwrap();
    let (_, output) = purged(&bench, "non\n");
    assert!(output.contains("58 fichiers, taille 580 o"), "{output}");
    assert!(
        output.contains("Dont 1 fichier avec un autre lien physique"),
        "{output}"
    );
    let line = |item: &str| output.lines().find(|l| l.starts_with(item)).unwrap();
    assert!(line("  6  ").contains("INTROUVABLE"), "{output}");
    assert!(line("  7  ").contains("SUBSTITUT CONSERVÉ"), "{output}");
    assert_eq!(
        output.lines().filter(|l| l.contains(".tmp ")).count(),
        2,
        "{output}"
    );

    // De même pour `clean` : un fichier lié ne rendra rien.
    let bench = with_files(60);
    let linked = bench.env.root.join("d0/0000.tmp");
    fs::hard_link(linked, bench.base.join("autre-nom")).unwrap();
    let (_, output) = clean(&bench, "non\n");
    assert!(
        output.contains("Dont 1 fichier avec un autre lien physique"),
        "{output}"
    );
}

#[test]
fn unknown_allocated_is_at_least() {
    let known: Vec<_> = (0..60).map(|n| entry(n, false, 1, Some(4096))).collect();
    let mut one_unknown = known.clone();
    one_unknown[0].allocated = None;
    let total = |text: &str| {
        text.lines()
            .find(|l| l.contains("à libérer"))
            .unwrap()
            .to_owned()
    };
    let line = total(&shown_plan(known));
    assert!(line.contains("place sur le disque 240,0 Kio à"), "{line}");
    let text = shown_plan(one_unknown);
    assert!(total(&text).contains("au moins 236,0 Kio à"), "{text}");
    let rule = |id: &str| {
        text.lines()
            .find(|l| l.starts_with(&format!("  {id}")))
            .unwrap()
    };
    assert!(rule("npm.cache").contains("au moins"), "{text}");
    assert!(!rule("pip.http").contains("au moins"), "{text}");
    // Un fichier lié ne rend rien : ni compté, ni inconnu.
    let linked: Vec<_> = (0..60).map(|n| entry(n, false, 2, None)).collect();
    assert!(total(&shown_plan(linked)).contains("disque 0 o"));
}

#[test]
fn quarantine_summary_and_detail() {
    let bench = with_files(4);
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let mut output = Vec::new();
    let env = &bench.env;
    assert_eq!(
        restore::run(
            zaki_application::Lang::Fr,
            "1",
            Some(&[1].map(Selector::Item)),
            env,
            &FsQuarantine,
            &mut output
        ),
        0
    );
    let files = env.quarantine().join("1").join("files");
    fs::rename(files.join("3"), bench.base.join("ailleurs")).unwrap();

    let mut output = Vec::new();
    assert_eq!(
        restore::quarantine(zaki_application::Lang::Fr, env, &FsQuarantine, &mut output),
        0
    );
    let summary = String::from_utf8(output).unwrap();
    assert!(
        summary.contains("  temp.pair : 2 fichiers, taille 20 o, en quarantaine\n"),
        "{summary}"
    );
    assert!(
        summary.contains("  temp.user : 1 fichier, taille 10 o, restauré\n"),
        "{summary}"
    );
    // Un problème n'est jamais seulement compté.
    assert!(
        summary.contains("  3  ") && summary.contains("INTROUVABLE"),
        "{summary}"
    );
    assert_eq!(summary.matches(".tmp  ").count(), 1, "{summary}");
    assert!(summary.contains("Total : "), "{summary}");

    let mut output = Vec::new();
    let code = restore::quarantine_execution(
        zaki_application::Lang::Fr,
        "1",
        env,
        &FsQuarantine,
        &mut output,
    );
    let detail = String::from_utf8(output).unwrap();
    assert_eq!((code, detail.matches(".tmp  ").count()), (0, 4), "{detail}");
    for item in 0..4 {
        assert!(detail.contains(&format!("\n  {item}  ")), "{detail}");
    }
    let mut output = Vec::new();
    let code = restore::quarantine_execution(
        zaki_application::Lang::Fr,
        "2",
        env,
        &FsQuarantine,
        &mut output,
    );
    assert_eq!(
        (code, output),
        (1, b"Ex\xc3\xa9cution inconnue : 2\n".to_vec())
    );
}

#[test]
fn hidden_characters_in_list() {
    let names: Vec<String> = (0..51).map(|n| format!("{n:02}{HIDDEN}")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let bench = bench(&files);
    let (_, output) = clean(&bench, "liste\n\nnon\n");
    assert_all_visible(&output);
    assert_eq!(listed(&output).len(), 51, "{output}");
    assert_eq!(clean(&bench, "oui\n").0, 0);
    let (_, output) = purged(&bench, "liste\n\nnon\n");
    assert_all_visible(&output);
    assert_eq!(listed(&output).len(), 51, "{output}");
}
