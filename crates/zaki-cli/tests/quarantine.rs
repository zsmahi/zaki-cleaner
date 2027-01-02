//! `zaki quarantine` en process : durée, taille occupée, substituts et inattendus.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_cli::render::{display_path, duration};
use zaki_cli::restore::{quarantine, quarantine_execution, run};
use zaki_domain::{Header, JOURNAL_SCHEMA, Planned, Record, RuleId, TargetIdentity};
use zaki_infra::{FsQuarantine, JournalFile};

use zaki_application::Selector;

mod support;
use support::{Bench, TWO, assert_labelled, bench};

/// 100 Kio chacun : place sur le disque égale à la taille, par blocs de 4 Kio au plus.
const BIG: [(&str, &[u8]); 2] = [("a.tmp", &[7; 102_400]), ("b.tmp", &[8; 102_400])];

fn listing(bench: &Bench) -> (u8, String) {
    let mut output = Vec::new();
    let code = quarantine(
        zaki_application::Lang::Fr,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

fn files(bench: &Bench, execution: &str) -> PathBuf {
    bench.env.quarantine().join(execution).join("files")
}

fn line<'a>(output: &'a str, start: &str) -> &'a str {
    let found = output.lines().find(|line| line.starts_with(start));
    found.unwrap_or_else(|| panic!("« {start} » absent de :\n{output}"))
}

#[test]
fn durations_are_written_in_words() {
    for (days, words) in [
        (Some(0), "moins d'un jour"),
        (Some(1), "1 jour"),
        (Some(12), "12 jours"),
        (None, "durée inconnue"),
    ] {
        assert_eq!(duration(zaki_application::Lang::Fr, days), words);
    }
}

#[test]
fn occupied_size_per_execution_and_total() {
    let bench = bench(&BIG);
    assert_eq!(bench.answer("oui\n").0, 0);
    fs::write(bench.env.root.join("c.tmp"), [9; 102_400]).unwrap();
    assert_eq!(bench.answer("oui\n").0, 0);
    let (code, output) = listing(&bench);
    assert_eq!(code, 0, "{output}");
    let first = line(&output, "Exécution 1 :");
    assert!(first.contains("moins d'un jour en quarantaine"), "{output}");
    assert!(first.contains("place sur le disque 200,0 Kio"), "{output}");
    let second = line(&output, "Exécution 2 :");
    assert!(second.contains("place sur le disque 100,0 Kio"), "{output}");
    let total = line(&output, "Total :");
    assert!(total.contains("place sur le disque 300,0 Kio"), "{output}");

    // Un autre lien physique : cité, non compté.
    let linked = files(&bench, "1").join("0");
    fs::hard_link(&linked, bench.base.join("autre-nom")).unwrap();
    let (_, output) = listing(&bench);
    let first = line(&output, "Exécution 1 :");
    assert!(first.contains("place sur le disque 100,0 Kio"), "{output}");
    let cited = line(&output, "  Non compté, autre lien physique :");
    assert!(cited.contains(&display_path(&linked)), "{output}");
    assert!(line(&output, "Total :").contains("200,0 Kio"), "{output}");
}

/// Journal illisible : code 3, mais son dossier est donné et sa place comptée.
#[test]
fn unreadable_execution_is_counted() {
    let bench = bench(&BIG);
    assert_eq!(bench.answer("oui\n").0, 0);
    let folder = bench.env.quarantine().join("1");
    fs::write(folder.join("journal"), "faux\nfaux\n").unwrap();
    let (code, output) = listing(&bench);
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("ILLISIBLE"), "{output}");
    assert!(output.contains(&display_path(&folder)), "{output}");
    assert!(output.contains("durée inconnue"), "{output}");
    assert!(!output.contains("disque inconnue"), "{output}");
    assert!(line(&output, "Total :").contains("200,0 Kio"), "{output}");

    // `files` absent : sa place est inconnue, le total n'est plus qu'un minimum.
    fs::rename(folder.join("files"), bench.base.join("ailleurs")).unwrap();
    let (code, output) = listing(&bench);
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("place sur le disque inconnue"), "{output}");
    assert!(line(&output, "Total :").contains("au moins"), "{output}");
}

#[test]
fn unexpected_file_in_files_is_reported() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);
    assert!(!listing(&bench).1.contains("INATTENDU"));
    let files = files(&bench, "1");
    let mut restored = Vec::new();
    assert_eq!(
        run(
            zaki_application::Lang::Fr,
            "1",
            Some(&[1].map(Selector::Item)),
            &bench.env,
            &FsQuarantine,
            &mut restored
        ),
        0
    );
    // Un nom quelconque, un numéro inconnu, et celui d'un élément restauré.
    for name in ["note.txt", "7", "1", "00"] {
        fs::write(files.join(name), b"x").unwrap();
    }
    let (_, output) = listing(&bench);
    for name in ["note.txt", "7", "1", "00"] {
        let place = display_path(&files.join(name));
        let reported = |l: &&str| l.contains("INATTENDU") && l.ends_with(&place);
        assert_eq!(output.lines().filter(reported).count(), 1, "{output}");
    }
    assert_eq!(output.matches("INATTENDU").count(), 4, "{output}");
}

/// L'exécution 1 a un dossier à la place de l'élément 0, dont l'issue est `outcome`.
fn with_directory(bench: &Bench, outcome: Record) -> PathBuf {
    let place = with_journal(bench, &[outcome, Record::Finished]);
    fs::create_dir(&place).unwrap();
    place
}

/// Journal de l'exécution 1 : l'élément 0 prévu, puis `end`. Rend sa place en
/// quarantaine, vide.
fn with_journal(bench: &Bench, end: &[Record]) -> PathBuf {
    with_planned(bench, &[("temp.user", 1)], end)
}

/// De même, avec des éléments prévus : tant pour chaque règle, dans l'ordre.
fn with_planned(bench: &Bench, rules: &[(&str, usize)], end: &[Record]) -> PathBuf {
    let root = bench.env.quarantine();
    let mut builder = fs::DirBuilder::new();
    // Un dossier ouvert au groupe ferait refuser la quarantaine.
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(&root).unwrap();
    let mut journal = JournalFile::create(&root.join("1")).unwrap();
    let now = SystemTime::now();
    let header = Record::Header(Header {
        execution: "1".into(),
        scanned_at: now,
        approved_at: now,
        schema: JOURNAL_SCHEMA,
    });
    let planned = |(item, rule): (usize, &str)| {
        Record::Planned(Planned {
            item: item as u64,
            origin: bench.env.root.join(format!("x{item}.tmp")),
            identity: TargetIdentity {
                volume: 1,
                file: 1,
                size: 10,
                modified: SystemTime::UNIX_EPOCH,
            },
            rule_id: RuleId(rule.into()),
            rule_version: 1,
        })
    };
    let each = rules
        .iter()
        .flat_map(|(rule, count)| std::iter::repeat_n(*rule, *count));
    journal.append(&header).unwrap();
    for record in each.enumerate().map(planned).chain(end.iter().cloned()) {
        journal.append(&record).unwrap();
    }
    files(bench, "1").join("0")
}

/// Déjà noté au journal : la liste l'affiche, code 0, autant de fois qu'on la demande.
#[test]
fn already_noted_problem_gives_code_zero() {
    let missing = bench(&[]);
    with_journal(&missing, &[Record::Missing { item: 0 }, Record::Finished]);
    let substitute = bench(&[]);
    with_directory(&substitute, Record::KeptSubstitute { item: 0 });
    for (bench, words) in [(missing, "INTROUVABLE"), (substitute, "SUBSTITUT CONSERVÉ")] {
        for _ in 0..2 {
            let (code, output) = listing(&bench);
            assert!(line(&output, "  0  ").contains(words), "{output}");
            assert_eq!(code, 0, "{output}");
        }
    }
}

/// Découvert par la réconciliation : code 3 cette fois-là, puis c'est noté, code 0.
#[test]
fn problem_found_by_reconciliation_gives_code_three_once() {
    let missing = bench(&[]);
    with_journal(&missing, &[]);
    let substitute = bench(&[]);
    fs::create_dir(with_journal(&substitute, &[])).unwrap();
    for (bench, words) in [(missing, "INTROUVABLE"), (substitute, "SUBSTITUT CONSERVÉ")] {
        let (code, output) = listing(&bench);
        assert!(output.contains("Exécution 1 réconciliée"), "{output}");
        assert!(output.contains(words), "{output}");
        assert_eq!(code, 3, "{output}");
        let (code, output) = listing(&bench);
        assert!(output.contains(words), "{output}");
        assert_eq!(code, 0, "{output}");
    }
}

/// Un gros cache noté d'avance, un arrêt brutal, puis le navigateur l'a refait : un nombre, pas
/// des milliers de lignes, à chaque commande. La liste entière reste à la demande.
#[test]
fn files_lost_after_a_crash_are_counted() {
    let bench = bench(&[]);
    with_planned(&bench, &[("temp.user", 60)], &[]);
    let lines = |output: &str| {
        let counted = output.matches("60 fichiers").count();
        (output.matches("INTROUVABLE").count(), counted)
    };
    let (code, output) = listing(&bench);
    assert_eq!((code, lines(&output)), (3, (2, 2)), "{output}");
    let (code, output) = listing(&bench);
    assert_eq!((code, lines(&output)), (0, (1, 1)), "{output}");

    let mut output = Vec::new();
    let code = run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!((code, lines(&output)), (3, (1, 1)), "{output}");

    let (mut output, mut input) = (Vec::new(), &b""[..]);
    let code = zaki_cli::purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut input,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!((code, lines(&output)), (3, (1, 1)), "{output}");
    assert!(output.contains("Rien à purger"), "{output}");

    let mut output = Vec::new();
    quarantine_execution(
        zaki_application::Lang::Fr,
        "1",
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(lines(&output), (60, 0), "{output}");
}

/// Seule la règle qui en a plus de 50 se compte : les introuvables des autres ont peut-être été
/// de côté, et restent nommés.
#[test]
fn lost_files_of_another_rule_stay_named() {
    let bench = bench(&[]);
    let lost: Vec<_> = (0..101).map(|item| Record::Missing { item }).collect();
    with_planned(&bench, &[("temp.user", 50), ("vivaldi.cache", 51)], &lost);
    let check = |output: &str| {
        let named = |item: usize| output.contains(&format!("x{item}.tmp"));
        assert!((0..50).all(named), "{output}");
        assert!(!(50..101).any(named), "{output}");
        assert!(output.contains("vivaldi.cache : 51 fichiers"), "{output}");
    };
    check(&listing(&bench).1);
    let mut output = Vec::new();
    run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    check(&String::from_utf8(output).unwrap());
    let (mut output, mut input) = (Vec::new(), &b""[..]);
    let env = &bench.env;
    zaki_cli::purge::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        env,
        &FsQuarantine,
        &mut input,
        &mut output,
    );
    check(&String::from_utf8(output).unwrap());
}

/// Rencontré : l'exécution ne peut pas être réconciliée. Code 3 tant que cela dure.
#[test]
fn problem_met_by_reconciliation_gives_code_three_each_time() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);
    let journal = bench.env.quarantine().join("1").join("journal");
    fs::write(journal, "faux\nfaux\n").unwrap();
    for _ in 0..2 {
        let (code, output) = listing(&bench);
        assert!(output.contains("non réconciliée"), "{output}");
        assert_eq!(code, 3, "{output}");
    }
}

/// Élément noté en quarantaine, mais disparu du disque depuis : la réconciliation n'a
/// rien à trancher. Affiché, code 0.
#[test]
fn element_gone_since_is_shown_with_code_zero() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);
    fs::rename(files(&bench, "1").join("0"), bench.base.join("ailleurs")).unwrap();
    let (code, output) = listing(&bench);
    assert!(line(&output, "  0  ").contains("INTROUVABLE"), "{output}");
    assert_eq!(code, 0, "{output}");
}

#[test]
fn substitute_is_described_then_removed() {
    let bench = bench(&[]);
    let place = with_directory(&bench, Record::KeptSubstitute { item: 0 });
    let (_, output) = listing(&bench);
    let shown = line(&output, "  0  ");
    assert!(shown.contains("SUBSTITUT CONSERVÉ"), "{output}");
    assert!(shown.contains("vérifiez son contenu"), "{output}");
    assert!(shown.contains(&display_path(&place)), "{output}");
    assert!(
        shown.contains(&display_path(&bench.env.root.join("x0.tmp"))),
        "{output}"
    );
    assert!(!output.contains("INATTENDU"), "{output}");

    fs::rename(&place, bench.base.join("retiré")).unwrap();
    let (code, output) = listing(&bench);
    assert_eq!(code, 0, "{output}");
    assert!(
        line(&output, "  0  ").contains("substitut retiré"),
        "{output}"
    );
    assert!(!output.contains("SUBSTITUT CONSERVÉ"), "{output}");
}

/// Un élément attendu, mais absent du disque ou devenu un dossier : le disque tranche.
#[test]
fn listing_shows_what_the_disk_holds() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);
    let files = files(&bench, "1");
    for item in ["0", "1"] {
        fs::rename(files.join(item), bench.base.join(item)).unwrap();
    }
    fs::create_dir(files.join("1")).unwrap();
    let (code, output) = listing(&bench);
    assert_eq!(code, 0, "{output}");
    assert!(line(&output, "  0  ").contains("INTROUVABLE"), "{output}");
    assert!(
        line(&output, "  1  ").contains("vérifiez son contenu"),
        "{output}"
    );
}

/// Conservé modifié : sa taille en quarantaine, pas celle du scan (10 octets).
#[test]
fn kept_modified_shows_its_size_in_quarantine() {
    let bench = bench(&[]);
    let identity = TargetIdentity {
        volume: 1,
        file: 1,
        size: 14,
        modified: SystemTime::UNIX_EPOCH,
    };
    with_directory(&bench, Record::KeptModified { item: 0, identity });
    let (_, output) = listing(&bench);
    assert!(line(&output, "  0  ").contains("taille 14 o"), "{output}");
}

/// Noté en quarantaine, devenu un dossier : la restauration dit ce que c'est.
#[test]
fn restore_describes_a_substitute() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);
    let place = files(&bench, "1").join("0");
    fs::rename(&place, bench.base.join("ailleurs")).unwrap();
    fs::create_dir(&place).unwrap();
    let mut output = Vec::new();
    let code = run(
        zaki_application::Lang::Fr,
        "1",
        Some(&[0].map(Selector::Item)),
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("vérifiez son contenu"), "{output}");
}

#[test]
fn every_figure_is_labelled() {
    let bench = bench(&TWO);
    let (code, output) = bench.answer("oui\n");
    assert_eq!(code, 0, "{output}");
    assert_labelled(&output);
    assert!(output.contains("Espace libéré : 0 octet"), "{output}");
    let linked = files(&bench, "1").join("0");
    fs::hard_link(&linked, bench.base.join("autre-nom")).unwrap();
    assert_labelled(&listing(&bench).1);
}

#[test]
#[should_panic(expected = "chiffre sans libellé")]
fn label_check_sees_a_bare_figure() {
    assert_labelled("taille 10 o, et 20 o\n");
}

/// La phrase du rappel termine la liste dès 7 jours. Après un an, rien n'est retiré pour autant.
#[test]
fn old_set_aside_is_recalled_and_never_removed() {
    let mut bench = bench(&BIG);
    assert_eq!(bench.answer("oui\n").0, 0);
    bench.env.days += 6;
    let (_, output) = listing(&bench);
    assert!(!output.contains("plus de 7 jours"), "{output}");
    bench.env.days += 1;
    let (code, output) = listing(&bench);
    let sentence = "De côté depuis plus de 7 jours : place sur le disque 200,0 Kio. Cette place ne sera libérée que si vous supprimez ces fichiers, avec « zaki purge <exécution> ».";
    assert_eq!((code, output.lines().last()), (0, Some(sentence)));
    assert_labelled(&output);

    bench.env.days += 365;
    let (code, output) = listing(&bench);
    assert_eq!((code, output.lines().last()), (0, Some(sentence)));
    let mut output = Vec::new();
    quarantine(
        zaki_application::Lang::En,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    let sentence = "Set aside for more than 7 days: space on disk 200.0 KiB. This space will only be freed if you delete these files, with “zaki purge <run>”.";
    assert_eq!(output.lines().last(), Some(sentence), "{output}");
    for (item, (_, content)) in BIG.iter().enumerate() {
        let kept = files(&bench, "1").join(item.to_string());
        assert_eq!(fs::read(kept).unwrap(), *content);
    }

    // Tout est rendu ; il reste un fichier que Zaki ne supprime pas : rien à rappeler.
    fs::write(files(&bench, "1").join("note.txt"), [7; 102_400]).unwrap();
    let mut output = Vec::new();
    let lang = zaki_application::Lang::Fr;
    run(lang, "1", None, &bench.env, &FsQuarantine, &mut output);
    let (_, output) = listing(&bench);
    assert!(output.contains("INATTENDU"), "{output}");
    assert!(!output.contains("plus de 7 jours"), "{output}");
}
