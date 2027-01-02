//! Le rapport de problème : ce que la fenêtre a vu, sans nom ni chemin (ADR 0012).

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use zaki_application::{Environment, Quarantine, list};
use zaki_desktop::Desk;
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, world};

fn report(bench: &Bench) -> String {
    let text = bench.call("problem", json!({})).unwrap();
    text.as_str().unwrap().to_owned()
}

fn speak(bench: &Bench, choice: &str) {
    bench.call("texts", json!({ "choice": choice })).unwrap();
}

/// La fenêtre d'une personne : son nom est dans chaque dossier et chaque fichier temporaire.
fn window_of(person: &str) -> Bench {
    let data = tempfile::Builder::new().prefix(person).tempdir().unwrap();
    let mut env = world::create(data.path(), 1024).unwrap();
    world::add_browsers(&mut env, 1024).unwrap();
    for entry in fs::read_dir(&env.temp).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let name = path.file_name().unwrap().to_str().unwrap();
            fs::rename(&path, path.with_file_name(format!("{person} {name}"))).unwrap();
        }
    }
    // Un journal illisible : son contenu, lui aussi, est à la personne.
    let folder = &list(&env, &FsQuarantine).unwrap().executions[0].folder;
    let mut files = fs::read_dir(folder).unwrap().map(|e| e.unwrap().path());
    let journal = files.find(|path| path.is_file()).unwrap();
    fs::write(journal, format!("{person}\n").repeat(20)).unwrap();
    support::open_with(data, Desk(env, StdFileSystem), None)
}

/// Tout ce que la fenêtre peut avoir à dire : analyse, mise de côté avec un fichier disparu,
/// remise en place refusée puis réussie, suppression. Le rapport après chaque étape, dans les deux langues.
fn story(bench: &Bench, person: &str) -> Vec<String> {
    let mut told = Vec::new();
    let mut tell = || {
        for choice in ["en", "fr"] {
            speak(bench, choice);
            told.push(report(bench));
        }
    };
    tell();
    bench.call("home", json!({})).unwrap();
    tell();
    let exam = bench.call("analyse", json!({})).unwrap();
    assert_eq!(exam["state"], "exam", "{exam}");
    tell();
    let plan = bench.call("freeze", json!({ "rules": ["temp.user"] }));
    let id = plan.unwrap()["id"].clone();
    let page = bench.call("files", json!({ "plan": id, "from": 0 }));
    let page = page.unwrap();
    let files = page["files"].as_array().unwrap().iter();
    let mut names = files.filter(|file| file["name"].as_str().unwrap().starts_with(person));
    let gone: &Value = names.next().unwrap();
    let folder = Path::new(gone["folder"].as_str().unwrap());
    fs::remove_file(folder.join(gone["name"].as_str().unwrap())).unwrap();
    let done = bench.call("set_aside", json!({ "id": id })).unwrap();
    assert_eq!(done["problem"], true, "{done}");
    tell();
    let refused = bench.call("restore", json!({ "id": person })).unwrap();
    assert_eq!(refused["state"], "refused");
    tell();
    // La plus récente revient, puis repart et disparaît pour de bon, dans ce dossier temporaire.
    let latest = || {
        let home = bench.call("home", json!({})).unwrap();
        home["aside"]["rows"][0]["id"].clone()
    };
    let back = bench.call("restore", json!({ "id": latest() })).unwrap();
    assert_eq!(back["problem"], false, "{back}");
    tell();
    bench.call("analyse", json!({})).unwrap();
    let plan = bench.call("freeze", json!({ "rules": ["temp.user"] }));
    let id = plan.unwrap()["id"].clone();
    bench.call("set_aside", json!({ "id": id })).unwrap();
    let plan = bench.call("prepare_deletion", json!({ "id": latest() }));
    let id = plan.unwrap()["id"].clone();
    let deleted = bench.call("delete", json!({ "id": id })).unwrap();
    assert_eq!(deleted["problem"], false, "{deleted}");
    tell();
    told
}

/// Preuve 2, de bout en bout.
#[test]
fn two_people_have_the_same_report() {
    let [one, other] = ["Zoé-Vraiment", "bob"].map(|person| story(&window_of(person), person));
    assert_eq!(one, other);
    for text in &one {
        assert!(!text.contains(['\\', '/']), "{text}");
    }
    let moved = &one[7];
    for said in [
        "Dernière analyse : terminée\n  temp.user : ",
        "Dernière opération : mise de côté, incomplète\n  réussis : ",
        "  pas faits, le fichier a disparu : 1\n",
        "  journaux illisibles : 1\n",
        "  problème vu, journal illisible : 1",
    ] {
        assert!(moved.contains(said), "{said}\n{moved}");
    }
    assert!(
        one[9].contains("Dernière opération : remise en place, refusée, mise de côté inconnue")
    );
    assert!(one[11].contains("Dernière opération : remise en place, terminée\n  réussis : "));
    assert!(one[13].contains("Dernière opération : suppression, terminée\n  réussis : "));
    assert!(one[8].contains("Last operation: putting back, refused, unknown set-aside"));
}

/// Il dit ce que la fenêtre sait, même quand il n'y a plus rien à lire ; ce qu'une lecture
/// refusée ensuite rend périmé est dit, et une lecture de l'historique ne l'efface pas.
#[test]
fn a_report_reads_nothing_and_says_when_it_is_stale() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let bench = support::open_with(data, Desk(env.clone(), StdFileSystem), None);
    bench.call("home", json!({})).unwrap();
    let before = report(&bench);
    assert!(!before.contains("refusée"), "{before}");
    let quarantine = env.home.join("ZakiCleaner");
    fs::rename(&quarantine, env.home.join("parti")).unwrap();
    assert_eq!(report(&bench), before);
    fs::rename(env.home.join("parti"), &quarantine).unwrap();

    let held = FsQuarantine.lock(&env.quarantine_dir().unwrap()).unwrap();
    bench.call("home", json!({})).unwrap();
    drop(held);
    let stale = "\n  lecture plus récente refusée : utilisé par une autre fenêtre";
    assert!(report(&bench).contains(stale), "{}", report(&bench));
    bench.call("history", json!({})).unwrap();
    assert!(report(&bench).contains(stale));
    bench.call("home", json!({})).unwrap();
    assert_eq!(report(&bench), before);
}

/// Ouvert avant toute analyse, il ne prétend rien.
#[test]
fn an_early_report_claims_nothing() {
    let bench = support::open(None);
    let text = report(&bench);
    assert!(
        text.ends_with(
            "Dernière analyse : aucune\n\nDernière opération : aucune\n\nMis de côté : inconnu"
        ),
        "{text}"
    );
    assert_eq!(
        bench.call("total", json!({ "rules": [] })).unwrap()["count"],
        0
    );
}

/// Rien n'a jamais été mis de côté : c'est connu, et c'est zéro.
#[test]
fn nothing_set_aside_is_zero() {
    let data = tempfile::tempdir().unwrap();
    let mut env = world::create(data.path(), 1024).unwrap();
    env.home = data.path().join("neuf");
    fs::create_dir(&env.home).unwrap();
    let bench = support::open_with(data, Desk(env, StdFileSystem), None);
    bench.call("home", json!({})).unwrap();
    let text = report(&bench);
    assert!(
        text.contains("Mis de côté : 0 mise de côté, 0 o\n  journaux illisibles : 0"),
        "{text}"
    );
}
