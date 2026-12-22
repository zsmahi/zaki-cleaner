//! `zaki quarantine` en process : durée, taille occupée, substituts et inattendus.

use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_cli::render::{display_path, duration};
use zaki_cli::restore::{quarantine, run};
use zaki_domain::{Header, JOURNAL_SCHEMA, Planned, Record, RuleId, TargetIdentity};
use zaki_infra::{FsQuarantine, JournalFile};

mod support;
use support::{Bench, TWO, bench};

/// 100 Kio chacun : place sur le disque égale à la taille, par blocs de 4 Kio au plus.
const BIG: [(&str, &[u8]); 2] = [("a.tmp", &[7; 102_400]), ("b.tmp", &[8; 102_400])];

fn listing(bench: &Bench) -> (u8, String) {
    let mut output = Vec::new();
    let code = quarantine(&bench.env, &FsQuarantine, &mut output);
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
        assert_eq!(duration(days), words);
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
    assert!(line(&output, "Total :").contains("200,0 Kio"), "{output}");

    // `files` absent : sa place est inconnue, le total n'est plus qu'un minimum.
    fs::rename(folder.join("files"), bench.base.join("ailleurs")).unwrap();
    let (code, output) = listing(&bench);
    assert_eq!(code, 3, "{output}");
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
        run("1", Some(&[1]), &bench.env, &FsQuarantine, &mut restored),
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

/// L'exécution 1 a un substitut conservé, un dossier, à l'élément 0.
fn with_substitute(bench: &Bench) -> PathBuf {
    let root = bench.env.quarantine();
    fs::create_dir_all(&root).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut journal = JournalFile::create(&root.join("1")).unwrap();
    let now = SystemTime::now();
    for record in [
        Record::Header(Header {
            execution: "1".into(),
            scanned_at: now,
            approved_at: now,
            schema: JOURNAL_SCHEMA,
        }),
        Record::Planned(Planned {
            item: 0,
            origin: bench.env.root.join("x.tmp"),
            identity: TargetIdentity {
                volume: 1,
                file: 1,
                size: 10,
                modified: SystemTime::UNIX_EPOCH,
            },
            rule_id: RuleId("temp.user".into()),
            rule_version: 1,
        }),
        Record::KeptSubstitute { item: 0 },
        Record::Finished,
    ] {
        journal.append(&record).unwrap();
    }
    let place = files(bench, "1").join("0");
    fs::create_dir(&place).unwrap();
    place
}

#[test]
fn substitute_is_described_then_removed() {
    let bench = bench(&[]);
    let place = with_substitute(&bench);
    let (_, output) = listing(&bench);
    let shown = line(&output, "  0  ");
    assert!(shown.contains("SUBSTITUT CONSERVÉ"), "{output}");
    assert!(shown.contains("vérifiez son contenu"), "{output}");
    assert!(shown.contains(&display_path(&place)), "{output}");
    assert!(
        shown.contains(&display_path(&bench.env.root.join("x.tmp"))),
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
    let (_, output) = listing(&bench);
    assert!(line(&output, "  0  ").contains("INTROUVABLE"), "{output}");
    assert!(
        line(&output, "  1  ").contains("vérifiez son contenu"),
        "{output}"
    );
}

/// Chaque chiffre d'octets a son libellé, avant ou après lui, sur sa ligne.
fn assert_labelled(output: &str) {
    let units = [" o", " octet", " Kio", " Mio", " Gio", " Tio"];
    let mut figures = 0;
    for line in output.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let mut from = 0;
        let positions: Vec<usize> = (0..words.len().saturating_sub(1))
            .filter(|&at| {
                let next = words[at + 1].trim_end_matches(|c: char| !c.is_alphanumeric());
                words[at].starts_with(|c: char| c.is_ascii_digit())
                    && units.contains(&format!(" {next}").as_str())
            })
            .collect();
        for (n, &at) in positions.iter().enumerate() {
            let end = positions.get(n + 1).copied().unwrap_or(words.len());
            let around = words[from..end].join(" ");
            assert!(
                around.contains("taille") || around.contains("place sur le disque"),
                "chiffre sans libellé : {line}"
            );
            from = at + 1;
            figures += 1;
        }
    }
    assert!(figures > 0, "aucun chiffre :\n{output}");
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
