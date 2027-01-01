//! L'écran de l'historique, par la commande de la page.

use std::fs;

use serde_json::{Value, json};
use zaki_application::{Environment, Selector, prepare_purge, purge};
use zaki_desktop::Desk;
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, world};
use world::DemoEnvironment;

/// La mise de côté d'exemple : 18 fichiers, il y a 41 jours.
fn bench() -> (Bench, DemoEnvironment) {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 8192).unwrap();
    let bench = support::open_with(data, Desk(env.clone(), StdFileSystem), None);
    (bench, env)
}

fn history(bench: &Bench) -> Value {
    bench.call("history", json!({})).unwrap()
}

fn delete(env: &DemoEnvironment, items: std::ops::Range<u64>) {
    let items: Vec<_> = items.map(Selector::Item).collect();
    let mut prepared = prepare_purge("1", Some(&items), env, &FsQuarantine).unwrap();
    let approved = prepared.plan.take().unwrap().approve();
    assert!(!purge(prepared, approved, &mut |_, _| {}).has_failure());
}

fn texts(lines: &Value) -> Vec<&str> {
    let lines = lines.as_array().unwrap().iter();
    lines.map(|line| line["text"].as_str().unwrap()).collect()
}

#[test]
fn nothing_deleted_says_nothing_of_the_space() {
    let (bench, _) = bench();
    let shown = history(&bench);
    assert_eq!(
        (&shown["message"], &shown["freed"]),
        (&Value::Null, &Value::Null)
    );
    let run = &shown["runs"][0];
    assert_eq!(run["files"], "18\u{a0}fichiers mis de côté");
    assert_eq!(
        (&run["dated"], &run["now"]),
        (&json!([]), &json!(["18 encore de côté."]))
    );
}

/// Une suppression notée, une autre sans historique, puis une remise : chacune à sa ligne, et
/// jamais « au moins ».
#[test]
fn each_operation_has_its_line_even_when_nothing_is_left() {
    let (bench, env) = bench();
    let file = env.quarantine_dir().unwrap().join("1/history");
    delete(&env, 3..5);
    let noted = fs::read(&file).unwrap();
    delete(&env, 5..6);
    fs::write(&file, noted).unwrap(); // comme après la v0.4.2
    let home = bench.call("home", json!({})).unwrap();
    let id = &home["aside"]["rows"][0]["id"];
    bench.call("restore", json!({ "id": id })).unwrap();

    let shown = history(&bench);
    let run = &shown["runs"][0];
    let lines = texts(&run["dated"]);
    assert_eq!(lines.len(), 3, "{shown}");
    assert!(
        lines[0].starts_with("2 supprimés. Espace libéré noté : environ "),
        "{shown}"
    );
    assert!(!lines[0].contains("mesuré"), "{shown}");
    assert_eq!(lines[1], "14 remis en place.");
    assert_eq!(lines[2], "1 supprimé. Espace libéré : inconnu.");
    let dates = run["dated"].as_array().unwrap().iter();
    let dates: Vec<_> = dates.map(|line| line["date"].is_u64()).collect();
    assert_eq!(dates, [true, true, false]);
    // `ancien-17.tmp` : sa place est prise, il reste de côté.
    assert_eq!(run["now"], json!(["1 encore de côté."]));
    let freed = shown["freed"].as_str().unwrap();
    assert!(
        freed.starts_with("Espace libéré noté : environ "),
        "{freed}"
    );
    assert!(freed.ends_with(". 1\u{a0}fichier non mesuré."), "{freed}");

    delete(&env, 17..18);
    let home = bench.call("home", json!({})).unwrap();
    assert_eq!(home["aside"], Value::Null);
    let shown = history(&bench);
    assert_eq!(shown["runs"][0]["now"], json!([]));
    assert_eq!(texts(&shown["runs"][0]["dated"]).len(), 4);
    assert!(!shown.to_string().contains("au moins"), "{shown}");

    bench.call("texts", json!({ "choice": "en" })).unwrap();
    let shown = history(&bench);
    let lines = texts(&shown["runs"][0]["dated"]);
    assert!(
        lines[0].starts_with("2 deleted. Freed space recorded: about "),
        "{shown}"
    );
    assert_eq!(lines[3], "1 deleted. Freed space: unknown.");
    assert!(!shown.to_string().contains("at least"), "{shown}");
    for french in ["supprim", "fichier", "remis", "côté"] {
        assert!(!shown.to_string().contains(french), "{shown}");
    }
}

/// Un début noté, sans fin : la date, et rien d'inventé.
#[test]
fn an_interrupted_deletion_says_what_is_unknown() {
    let (bench, env) = bench();
    delete(&env, 3..5);
    let file = env.quarantine_dir().unwrap().join("1/history");
    let noted = fs::read_to_string(&file).unwrap();
    let started = noted.lines().next().unwrap();
    fs::write(&file, format!("{started}\n")).unwrap();
    let shown = history(&bench);
    let lines = texts(&shown["runs"][0]["dated"]);
    assert_eq!(
        lines,
        [
            "suppression commencée, puis interrompue. Nombre de fichiers et espace libéré : inconnus.",
            "2 supprimés. Espace libéré : inconnu."
        ]
    );
    assert_eq!(shown["freed"], "Espace libéré : inconnu.");
}

#[test]
fn an_unreadable_journal_gives_its_folder() {
    let (bench, env) = bench();
    let folder = env.quarantine_dir().unwrap().join("1");
    let journal = folder.join("journal");
    let mut bytes = fs::read(&journal).unwrap();
    bytes[3] ^= 1;
    fs::write(&journal, &bytes).unwrap();
    let shown = history(&bench);
    let run = &shown["runs"][0];
    assert_eq!(run["files"], Value::Null, "{shown}");
    let said = run["now"][0].as_str().unwrap();
    assert!(said.starts_with("Liste illisible"), "{said}");
    assert_eq!(shown["attention"], true);
    let freed = shown["freed"].as_str().unwrap();
    assert!(freed.ends_with("illisible n'est pas comptée."), "{freed}");
    assert_eq!(fs::read(&journal).unwrap(), bytes);
}

/// Lire ne crée pas la quarantaine, et une quarantaine tenue est un refus.
#[test]
fn reading_creates_nothing_and_says_when_it_cannot() {
    let (bench, env) = bench();
    let dir = env.quarantine_dir().unwrap();
    {
        use zaki_application::Quarantine;
        let _held = FsQuarantine.lock(&dir).unwrap();
        let shown = history(&bench);
        assert!(shown["message"].is_string(), "{shown}");
    }
    let away = dir.with_file_name("ailleurs");
    fs::rename(&dir, &away).unwrap();
    let shown = history(&bench);
    assert_eq!(
        (&shown["runs"], &shown["message"]),
        (&json!([]), &Value::Null)
    );
    assert!(!dir.exists());
}
