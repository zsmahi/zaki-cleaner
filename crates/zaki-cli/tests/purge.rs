//! `zaki purge` en process, sur une quarantaine `tempfile` remplie par `zaki clean`.
//! L'environnement est injecté : la vraie quarantaine n'est jamais ouverte.

use std::fs;
use std::io::{self, BufRead, Cursor, Read};
use std::path::PathBuf;

use zaki_cli::purge::run;
use zaki_cli::render::display_path;
use zaki_domain::Record;
use zaki_infra::{FsQuarantine, JournalFile};

use zaki_application::Selector;

mod support;
use support::{Bench, TWO, assert_labelled, bench};

const THREE: [(&str, &[u8]); 3] = [
    ("a.tmp", &[7; 102_400]),
    ("b.tmp", &[8; 102_400]),
    ("c.tmp", &[9; 102_400]),
];

/// Un banc dont tous les fichiers sont en quarantaine, exécution 1.
fn cleaned(files: &[(&str, &[u8])]) -> Bench {
    let bench = bench(files);
    assert_eq!(bench.answer("oui\n").0, 0);
    bench
}

fn purge_with(bench: &Bench, items: Option<&[Selector]>, input: &mut dyn BufRead) -> (u8, String) {
    let mut output = Vec::new();
    let code = run(
        zaki_application::Lang::Fr,
        "1",
        items,
        &bench.env,
        &FsQuarantine,
        input,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

fn purge(bench: &Bench, items: Option<&[Selector]>, answer: &str) -> (u8, String) {
    purge_with(bench, items, &mut answer.as_bytes())
}

/// Une question posée serait une lecture : elle fait échouer le test.
struct NeverRead;

impl Read for NeverRead {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        panic!("réponse lue sans question");
    }
}

impl BufRead for NeverRead {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        panic!("réponse lue sans question");
    }
    fn consume(&mut self, _: usize) {}
}

fn element(bench: &Bench, item: u64) -> PathBuf {
    let files = bench.env.quarantine().join("1").join("files");
    files.join(item.to_string())
}

fn journal_bytes(bench: &Bench) -> Vec<u8> {
    fs::read(bench.env.quarantine().join("1").join("journal")).unwrap()
}

/// Éléments présents dans `files`, avec leur contenu.
fn elements(bench: &Bench) -> Vec<(u64, Vec<u8>)> {
    let present = (0..10).filter_map(|n| Some((n, fs::read(element(bench, n)).ok()?)));
    present.collect()
}

fn position(output: &str, text: &str) -> usize {
    let found = output.find(text);
    found.unwrap_or_else(|| panic!("« {text} » absent de :\n{output}"))
}

const QUESTION: &str = "Tapez « purger »";

#[test]
fn only_exact_purger_approves() {
    for answer in ["purger", "purger\n", "purger\r\n", "purger\nautre\n"] {
        let bench = cleaned(&TWO);
        let (code, output) = purge(&bench, None, answer);
        assert_eq!(code, 0, "{answer:?} : {output}");
        assert!(elements(&bench).is_empty(), "{answer:?}");
    }
    let bench = cleaned(&TWO);
    let (journal, files) = (journal_bytes(&bench), elements(&bench));
    for answer in [
        "oui\n",
        "Purger\n",
        "PURGER\n",
        " purger\n",
        "purger \n",
        "purgerx\n",
        "purger\r\r\n",
        "purge\n",
        "\n",
        "",
        "\npurger\n",
    ] {
        let (code, output) = purge(&bench, None, answer);
        assert_eq!(code, 4, "{answer:?} : {output}");
        assert!(output.ends_with("Abandon : rien n'a été touché.\n"));
        assert_eq!(journal_bytes(&bench), journal, "{answer:?}");
        assert_eq!(elements(&bench), files, "{answer:?}");
    }
}

/// Une réponse proche de « purger » est refusée en disant pourquoi ; un simple refus, non.
/// Ce qui a été tapé n'est pas recopié.
#[test]
fn refused_answer_says_which_word_is_expected() {
    let bench = cleaned(&TWO);
    let why = "Réponse non reconnue : seul « purger », en minuscules et sans espace, approuve.\n";
    let end = "\nAbandon : rien n'a été touché.\n";
    let long = format!("purger{}\n", " ".repeat(50));
    for (answer, explained) in [
        ("Purger\n", true),
        ("PURGER\r\n", true),
        ("purger \n", true),
        ("oui\n", true),
        (&*long, true),
        // La lecture bornée coupe un caractère accentué en deux.
        ("Purger, évidemment\n", true),
        ("«purger»\n", true),
        ("non\n", false),
        ("Non\n", false),
        ("\n", false),
        ("", false),
    ] {
        let (code, output) = purge(&bench, None, answer);
        assert_eq!(code, 4, "{answer:?} : {output}");
        let said = format!("\n{why}{}", &end[1..]);
        assert!(
            output.ends_with(if explained { &said } else { end }),
            "{output}"
        );
        assert_eq!(output.contains(why), explained, "{answer:?} : {output}");
        assert!(!output.contains("PURGER"), "{output}");
    }
}

/// La borne suit le mot attendu : son `\r\n` et un caractère de trop.
#[test]
fn answer_bound_follows_the_word() {
    let bench = cleaned(&TWO);
    let long = format!("purger{}", " ".repeat(1 << 20));
    let mut input = Cursor::new(long.as_bytes());
    let (code, output) = purge_with(&bench, None, &mut input);
    assert_eq!(code, 4, "{output}");
    assert_eq!(input.position(), 9);

    let fresh = support::bench(&TWO);
    let long = format!("oui{}", " ".repeat(1 << 20));
    let mut input = Cursor::new(long.as_bytes());
    assert_eq!(fresh.clean(&mut input).0, 4);
    assert_eq!(input.position(), 6);
}

#[test]
fn shown_plan_is_purged_plan() {
    let bench = cleaned(&THREE);
    let (code, output) = purge(&bench, Some(&[2, 0].map(Selector::Item)), "purger\n");
    assert_eq!(code, 0, "{output}");
    let shown: Vec<u64> = output
        .lines()
        .skip_while(|line| !line.starts_with("À purger"))
        .skip(1)
        .take_while(|line| line.starts_with("  "))
        .map(|line| line.trim_start().split("  ").next().unwrap())
        .map(|item| item.parse().unwrap())
        .collect();
    let records = JournalFile::read(&bench.env.quarantine().join("1"))
        .unwrap()
        .records;
    let planned: Vec<u64> = records
        .iter()
        .filter_map(|record| match record {
            Record::PurgePlanned { item, .. } => Some(*item),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [2, 0], "{output}");
    assert_eq!(planned, shown);
    assert_eq!(elements(&bench), [(1, vec![8; 102_400])]);

    // Le reste : ce que l'affichage dit de chacun, et l'espace libéré.
    let line = output.lines().find(|l| l.starts_with("  2  ")).unwrap();
    let origin = display_path(&bench.env.root.join("c.tmp"));
    assert!(line.contains(&origin), "{output}");
    assert!(line.contains("taille 100,0 Kio"), "{output}");
    assert!(line.contains("place sur le disque 100,0 Kio"), "{output}");
    assert!(position(&output, "Suppression définitive") < position(&output, QUESTION));
    assert!(
        output.contains("Espace libéré : environ 200,0 Kio de place sur le disque"),
        "{output}"
    );
    assert_labelled(&output);
}

/// Sortie fermée : l'utilisateur n'a rien vu, rien n'est lu ni purgé.
#[test]
fn display_failure_purges_nothing() {
    struct Closed;
    impl io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let bench = cleaned(&TWO);
    let (journal, files) = (journal_bytes(&bench), elements(&bench));
    let env = &bench.env;
    let mut input = Cursor::new(b"purger\n");
    let code = run(
        zaki_application::Lang::Fr,
        "1",
        None,
        env,
        &FsQuarantine,
        &mut input,
        &mut Closed,
    );
    assert_eq!(code, 1);
    assert_eq!(input.position(), 0, "rien n'est lu");
    assert_eq!(journal_bytes(&bench), journal);
    assert_eq!(elements(&bench), files);
}

#[test]
fn modified_hard_link_and_substitute_are_announced_before_question() {
    let bench = cleaned(&[
        ("a.tmp", b"0123456789"),
        ("b.tmp", b"0123456789"),
        ("c.tmp", b"0123456789"),
        ("d.tmp", b"0123456789"),
    ]);
    let mut append = fs::File::options();
    let mut file = append.append(true).open(element(&bench, 0)).unwrap();
    io::Write::write_all(&mut file, b"plus").unwrap();
    drop(file);
    fs::hard_link(element(&bench, 1), bench.base.join("autre-nom")).unwrap();
    fs::rename(element(&bench, 2), bench.base.join("ailleurs")).unwrap();
    fs::create_dir(element(&bench, 2)).unwrap();

    let (code, output) = purge(&bench, None, "purger\n");
    assert_eq!(code, 3, "substitut présent : {output}");
    let before = &output[..position(&output, QUESTION)];
    let line = |item: &str| before.lines().find(|l| l.starts_with(item)).unwrap();
    assert!(line("  0  ").contains("MODIFIÉ"), "{output}");
    assert!(line("  1  ").contains("autre lien physique"), "{output}");
    assert!(line("  2  ").contains("SUBSTITUT CONSERVÉ"), "{output}");
    assert!(before.contains("1 fichier MODIFIÉ"), "{output}");
    assert!(position(before, "À purger") < position(before, "Ne sera pas purgé"));

    // Le substitut et l'autre nom restent ; ce dernier ne libère rien.
    assert!(element(&bench, 2).is_dir());
    let other = fs::read(bench.base.join("autre-nom")).unwrap();
    assert_eq!(other, b"0123456789");
    let after = &output[position(&output, QUESTION)..];
    let line = after.lines().find(|l| l.starts_with("  1  ")).unwrap();
    assert!(line.contains("aucun espace libéré"), "{output}");
    assert_labelled(&output);
}

/// Une entrée qui change le disque au moment où la réponse est lue.
struct During<F: FnMut()>(F, &'static [u8]);

impl<F: FnMut()> Read for During<F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.1.read(buffer)
    }
}

impl<F: FnMut()> BufRead for During<F> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        (self.0)();
        Ok(self.1)
    }
    fn consume(&mut self, read: usize) {
        self.1.consume(read);
    }
}

#[test]
fn substitute_set_during_question_is_described() {
    let bench = cleaned(&TWO);
    let place = element(&bench, 0);
    let swap = || {
        if place.is_file() {
            fs::rename(&place, bench.base.join("ailleurs")).unwrap();
            fs::create_dir(&place).unwrap();
        }
    };
    let (code, output) = purge_with(&bench, None, &mut During(swap, b"purger\n"));
    assert_eq!(code, 3, "{output}");
    let after = &output[position(&output, QUESTION)..];
    assert!(after.contains("vérifiez son contenu"), "{output}");
    assert!(place.is_dir());
}

/// Un nom ne peut ni effacer sa ligne, ni en forger une, ni inverser le texte : tout ce
/// qui est affiché avant « purger » se voit.
#[test]
fn hidden_characters_are_shown() {
    let shown = display_path(std::path::Path::new(
        "/a\r\n\u{1b}[2K\u{9b}\u{202e}\u{2028}é/b",
    ));
    assert_eq!(shown, r"/a\u{d}\u{a}\u{1b}[2K\u{9b}\u{202e}\u{2028}é/b");
    #[cfg(unix)]
    {
        let bench = cleaned(&[("a\r\u{1b}[2K.tmp", b"0123456789")]);
        let (_, output) = purge(&bench, None, "non\n");
        assert!(!output.contains(['\r', '\u{1b}']), "{output:?}");
        assert!(output.contains(r"a\u{d}\u{1b}[2K.tmp"), "{output:?}");
    }
}

#[test]
fn nothing_to_purge_asks_nothing() {
    let bench = cleaned(&TWO);
    assert_eq!(purge(&bench, None, "purger\n").0, 0);
    for items in [None, Some(&[0u64, 1].map(Selector::Item)[..])] {
        let (code, output) = purge_with(&bench, items, &mut NeverRead);
        assert_eq!(code, 0, "{output}");
        assert!(output.contains("Rien à purger."), "{output}");
        assert!(!output.contains(QUESTION), "{output}");
    }
}

#[test]
fn purge_exit_codes() {
    let bench = cleaned(&THREE);
    let journal = journal_bytes(&bench);
    // Refus, code 1, sans question.
    let mut output = Vec::new();
    let env = &bench.env;
    let code = run(
        zaki_application::Lang::Fr,
        "7",
        None,
        env,
        &FsQuarantine,
        &mut NeverRead,
        &mut output,
    );
    assert_eq!(code, 1);
    assert_eq!(
        String::from_utf8(output).unwrap(),
        "Exécution inconnue : 7\n"
    );
    let (code, output) = purge_with(&bench, Some(&[0, 9].map(Selector::Item)), &mut NeverRead);
    assert_eq!((code, output.as_str()), (1, "Éléments inconnus : 9\n"));
    assert_eq!(journal_bytes(&bench), journal);

    // Restauré, nommé : code 3 ; non nommé : pas cité, code 0.
    let mut restored = Vec::new();
    let restore = zaki_cli::restore::run;
    assert_eq!(
        restore(
            zaki_application::Lang::Fr,
            "1",
            Some(&[0].map(Selector::Item)),
            env,
            &FsQuarantine,
            &mut restored
        ),
        0
    );
    let (code, output) = purge_with(&bench, Some(&[0].map(Selector::Item)), &mut NeverRead);
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("restauré"), "{output}");
    let (code, output) = purge(&bench, None, "purger\n");
    assert_eq!(code, 0, "{output}");
    assert!(!output.contains("a.tmp"), "{output}");
    assert!(
        bench.env.root.join("a.tmp").exists(),
        "le restauré est intact"
    );

    // Déjà purgé et nommé : 0. Journal illisible : 1, avec où regarder.
    assert_eq!(
        purge_with(&bench, Some(&[1].map(Selector::Item)), &mut NeverRead).0,
        0
    );
    let journal = bench.env.quarantine().join("1").join("journal");
    fs::write(journal, "faux\nfaux\n").unwrap();
    let (code, output) = purge_with(&bench, None, &mut NeverRead);
    assert_eq!(code, 1, "{output}");
    assert!(output.contains("zaki quarantine"), "{output}");
}

/// Introuvable ou en échec : code 3, dit avant et après.
#[test]
fn missing_element_gives_code_three() {
    let bench = cleaned(&TWO);
    fs::rename(element(&bench, 0), bench.base.join("ailleurs")).unwrap();
    let (code, output) = purge(&bench, None, "purger\n");
    assert_eq!(code, 3, "{output}");
    assert!(position(&output, "INTROUVABLE") < position(&output, QUESTION));
    assert!(elements(&bench).is_empty());
}

#[test]
fn purged_element_is_not_restorable() {
    let bench = cleaned(&TWO);
    assert_eq!(
        purge(&bench, Some(&[0].map(Selector::Item)), "purger\n").0,
        0
    );
    let mut output = Vec::new();
    let code = zaki_cli::restore::run(
        zaki_application::Lang::Fr,
        "1",
        None,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert!(
        output.contains("purgé, ne peut plus être restauré"),
        "{output}"
    );
    assert_eq!(code, 0, "non nommé : {output}");
    assert!(!bench.env.root.join("a.tmp").exists());
    assert!(bench.env.root.join("sub/b.tmp").exists());
    let mut output = Vec::new();
    let code = zaki_cli::restore::run(
        zaki_application::Lang::Fr,
        "1",
        Some(&[0].map(Selector::Item)),
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    assert_eq!(code, 3);

    let mut output = Vec::new();
    zaki_cli::restore::quarantine_execution(
        zaki_application::Lang::Fr,
        "1",
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    let output = String::from_utf8(output).unwrap();
    assert!(output.contains(": purgé"), "{output}");
}

/// L'historique ne s'écrit pas : c'est dit, et le code reste celui de la purge ou de la remise.
#[test]
fn an_unrecorded_operation_is_said_with_the_same_code() {
    let bench = cleaned(&THREE);
    let history = bench.env.quarantine().join("1").join("history");
    fs::create_dir(&history).unwrap();
    let sentence = "Cette opération n'a pas pu être notée dans l'historique : ";
    let (code, output) = purge(&bench, Some(&[Selector::Item(0)]), "purger\n");
    assert_eq!((code, output.matches(sentence).count()), (0, 1), "{output}");
    let mut output = Vec::new();
    let lang = zaki_application::Lang::Fr;
    let code = zaki_cli::restore::run(lang, "1", None, &bench.env, &FsQuarantine, &mut output);
    let output = String::from_utf8(output).unwrap();
    assert_eq!((code, output.matches(sentence).count()), (0, 1), "{output}");

    let bench = cleaned(&THREE);
    let (code, output) = purge(&bench, None, "purger\n");
    assert_eq!((code, output.matches(sentence).count()), (0, 0), "{output}");
}
