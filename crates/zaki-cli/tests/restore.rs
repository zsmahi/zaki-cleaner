//! `zaki quarantine` et `zaki restore` en process, après un `zaki clean`.

use std::fs;
use zaki_cli::restore::{quarantine, quarantine_execution, run};

use zaki_infra::FsQuarantine;

use zaki_application::Selector;

mod support;
use support::{Bench, TWO, bench};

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

/// `zaki quarantine 1` : chaque élément.
fn detail(bench: &Bench) -> (u8, String) {
    let mut output = Vec::new();
    let code = quarantine_execution(
        zaki_application::Lang::Fr,
        "1",
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

fn restored(bench: &Bench, execution: &str, items: Option<&[Selector]>) -> (u8, String) {
    let mut output = Vec::new();
    let code = run(
        zaki_application::Lang::Fr,
        execution,
        items,
        &bench.env,
        &FsQuarantine,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

#[test]
fn quarantine_lists_executions_and_states() {
    let bench = bench(&TWO);
    assert_eq!(listing(&bench), (0, "La quarantaine est vide.\n".into()));
    assert_eq!(bench.answer("oui\n").0, 0);
    let (code, output) = detail(&bench);
    assert_eq!(code, 0, "{output}");
    assert!(output.starts_with("Exécution 1 : "), "{output}");
    assert_eq!(output.matches(": en quarantaine (").count(), 2, "{output}");
    let files = zaki_cli::render::display_path(&bench.env.quarantine().join("1").join("files"));
    assert!(output.contains(&files), "{output}");
    assert!(output.contains("a.tmp"), "{output}");

    assert_eq!(restored(&bench, "1", Some(&[0].map(Selector::Item))).0, 0);
    let (_, output) = detail(&bench);
    assert_eq!(output.matches(": restauré").count(), 1, "{output}");
    assert_eq!(output.matches(": en quarantaine (").count(), 1, "{output}");
}

#[test]
fn restore_exit_codes() {
    let bench = bench(&TWO);
    assert_eq!(bench.answer("oui\n").0, 0);

    // Refus : exécution ou élément inconnus, code 1, rien ne bouge.
    let (code, output) = restored(&bench, "2", None);
    assert_eq!((code, output.as_str()), (1, "Exécution inconnue : 2\n"));
    let (code, output) = restored(&bench, "1", Some(&[0, 9].map(Selector::Item)));
    assert_eq!((code, output.as_str()), (1, "Éléments inconnus : 9\n"));
    assert!(!bench.env.root.join("a.tmp").exists());

    // Emplacement occupé : échec, code 3 ; l'occupant est intact.
    fs::write(bench.env.root.join("a.tmp"), b"nouveau").unwrap();
    let (code, output) = restored(&bench, "1", None);
    assert_eq!(code, 3, "{output}");
    assert!(output.contains("ÉCHEC, emplacement occupé"), "{output}");
    assert_eq!(fs::read(bench.env.root.join("a.tmp")).unwrap(), b"nouveau");
    assert_eq!(
        fs::read(bench.env.root.join("sub/b.tmp")).unwrap(),
        b"01234567890123456789"
    );

    // Place libérée : restauré, code 0 ; une seconde fois, rien à faire, code 0.
    fs::rename(bench.env.root.join("a.tmp"), bench.base.join("occupant")).unwrap();
    let (code, output) = restored(&bench, "1", None);
    assert_eq!(code, 0, "{output}");
    assert_eq!(
        fs::read(bench.env.root.join("a.tmp")).unwrap(),
        b"0123456789"
    );
    let (code, output) = restored(&bench, "1", None);
    assert_eq!(code, 0, "{output}");
    assert_eq!(output.matches(": déjà restauré").count(), 2, "{output}");
}
