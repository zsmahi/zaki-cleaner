//! Verrou de la quarantaine entre deux processus. Tout se passe dans un dossier
//! `tempfile` créé par chaque test.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use zaki_infra::{LockError, QuarantineLock};

mod support;
use support::no_spawn;

/// Sonde : tient le verrou de `ZAKI_TEST_STORE`, l'annonce, puis attend sur son
/// entrée standard. Lancée par les tests de ce fichier.
#[test]
#[ignore = "sonde lancée par les tests du verrou"]
fn hold_lock_until_stdin_closes() {
    let Some(store) = std::env::var_os("ZAKI_TEST_STORE") else {
        return;
    };
    let _lock = QuarantineLock::acquire(Path::new(&store)).unwrap();
    println!("HELD");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
}

/// Lance la sonde et attend qu'elle tienne le verrou. Sa sortie reste ouverte :
/// la fermer ferait échouer ses dernières écritures.
fn spawn_holder(store: &Path) -> (Child, BufReader<std::process::ChildStdout>) {
    let _spawning = no_spawn();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "hold_lock_until_stdin_closes",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("ZAKI_TEST_STORE", store)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("HELD") {
        line.clear();
        assert_ne!(
            reader.read_line(&mut line).unwrap(),
            0,
            "la sonde s'est arrêtée"
        );
    }
    (child, reader)
}

#[test]
fn second_command_is_refused_while_locked() {
    let store = tempfile::tempdir().unwrap();
    let (mut holder, mut output) = spawn_holder(store.path());
    let second = QuarantineLock::acquire(store.path());
    assert!(matches!(second, Err(LockError::Locked)), "{second:?}");
    drop(holder.stdin.take());
    std::io::Read::read_to_end(&mut output, &mut Vec::new()).unwrap();
    assert!(holder.wait().unwrap().success());
    QuarantineLock::acquire(store.path()).unwrap();
}

#[test]
fn lock_released_when_process_dies() {
    let store = tempfile::tempdir().unwrap();
    let (mut holder, _output) = spawn_holder(store.path());
    holder.kill().unwrap();
    holder.wait().unwrap();
    QuarantineLock::acquire(store.path()).unwrap();
}

#[test]
fn lock_is_exclusive_within_one_process() {
    let _no_spawn = no_spawn();
    let store = tempfile::tempdir().unwrap();
    let held = QuarantineLock::acquire(store.path()).unwrap();
    assert!(matches!(
        QuarantineLock::acquire(store.path()),
        Err(LockError::Locked)
    ));
    drop(held);
    QuarantineLock::acquire(store.path()).unwrap();
}
