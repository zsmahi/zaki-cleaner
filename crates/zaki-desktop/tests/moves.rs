//! Liste complète, plan figé, mise de côté, rapport et remise en place, par les commandes
//! de la page (plan v0.3, tâches 5 à 9).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use serde_json::{Value, json};
use zaki_application::{
    Environment, FileSystem, Processes, Quarantine, QuarantineRefused, ScanIssue, Visitor, list,
    rules_for, scan,
};
use zaki_desktop::Desk;
use zaki_domain::{
    Candidate, ElementStatus, InvalidProtectedPath, Platform, ProtectedPaths, RootVar,
};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, world};
use world::DemoEnvironment;

fn bench() -> (Bench, DemoEnvironment) {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let bench = support::open_with(data, Desk(env.clone(), StdFileSystem), None);
    (bench, env)
}

/// Toutes les pages d'une liste, chaque fichier par son chemin affiché.
fn every(bench: &Bench, mut list: Value) -> Vec<String> {
    let mut all = Vec::new();
    loop {
        list["from"] = all.len().into();
        let page = bench.call("files", list.clone()).unwrap();
        let files = page["files"].as_array().unwrap();
        assert!(files.len() <= 200, "page trop longue");
        for file in files {
            let (folder, name) = (file["folder"].as_str(), file["name"].as_str());
            all.push(
                Path::new(folder.unwrap())
                    .join(name.unwrap())
                    .display()
                    .to_string(),
            );
        }
        assert_eq!(
            page["left"],
            page["total"].as_u64().unwrap() - all.len() as u64
        );
        if page["left"] == 0 || files.is_empty() {
            return all;
        }
    }
}

fn shown(path: &Path) -> String {
    zaki_application::text::display_path(path)
}

/// Analyse, puis fige ces règles.
fn frozen(bench: &Bench, rules: &[&str]) -> Value {
    bench.call("analyse", json!({})).unwrap();
    let plan = bench.call("freeze", json!({ "rules": rules })).unwrap();
    assert_eq!(plan["state"], "confirm", "{plan}");
    plan
}

/// Les fichiers en quarantaine : leur origine.
fn in_quarantine(env: &DemoEnvironment) -> BTreeSet<String> {
    let listing = list(env, &FsQuarantine).unwrap();
    let elements = listing
        .executions
        .iter()
        .flat_map(|e| e.elements.as_ref().unwrap());
    elements
        .filter(|e| matches!(e.state.status, ElementStatus::InQuarantine { .. }))
        .map(|e| shown(&e.state.planned.origin))
        .collect()
}

/// Un parcours inventé : `n` fichiers au nom piégé dans le dossier temporaire.
struct Many(usize, Candidate);

impl FileSystem for Many {
    fn visit(&self, root: &Path, visitor: Visitor) {
        for n in 0..if root.ends_with("Temp") { self.0 } else { 0 } {
            let candidate = Candidate {
                path: root.join(format!("{n:05}<b>\u{202e}.tmp")),
                ..self.1.clone()
            };
            if visitor(Some(Ok(candidate))).is_break() {
                return;
            }
        }
    }
}

#[test]
fn eleven_thousand_files_are_all_listed_once() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let mut model = None;
    StdFileSystem.visit(&env.temp, &mut |entry| {
        // Un fichier assez vieux pour être proposé.
        let old = |c: &Candidate| c.path.ends_with("mise-a-jour.log");
        model = model.take().or(entry.and_then(Result::ok).filter(old));
        std::ops::ControlFlow::Continue(())
    });
    let bench = support::open_with(data, Desk(env, Many(11_000, model.unwrap())), None);
    bench.call("analyse", json!({})).unwrap();
    let all = every(&bench, json!({ "rules": ["temp.user"] }));
    assert_eq!(all.len(), 11_000);
    assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), 11_000);
    // Le nom arrive tel quel ; la page l'écrit comme du texte.
    assert!(all[7].ends_with(r"00007<b>\u{202e}.tmp"), "{}", all[7]);
    assert!(every(&bench, json!({ "rules": [] })).is_empty());
}

/// Ce qui est déplacé est exactement ce qui a été montré.
#[test]
fn what_was_shown_is_what_is_moved() {
    let (bench, env) = bench();
    let before = in_quarantine(&env);
    let plan = frozen(&bench, &["temp.user"]);
    let listed = every(&bench, json!({ "plan": plan["id"] }));
    assert_eq!(plan["count"], listed.len());
    let report = bench
        .call("set_aside", json!({ "id": plan["id"] }))
        .unwrap();
    assert_eq!(
        (&report["state"], &report["problem"]),
        (&json!("report"), &json!(false))
    );
    assert_eq!(
        report["title"],
        format!("{}\u{a0}fichiers mis de côté", listed.len())
    );
    assert_eq!(report["others"], 0);
    let after = in_quarantine(&env);
    let moved: BTreeSet<String> = after.difference(&before).cloned().collect();
    assert_eq!(moved, listed.iter().cloned().collect());
    assert!(listed.iter().all(|path| !Path::new(path).exists()));
}

#[test]
fn a_plan_is_approved_once_and_only_if_it_is_the_one_shown() {
    let (bench, env) = bench();
    let before = in_quarantine(&env);
    let refused = |id: &Value| {
        let answer = bench.call("set_aside", json!({ "id": id })).unwrap();
        assert_eq!(answer["state"], "refused", "{answer}");
        assert_eq!(in_quarantine(&env), before);
        assert_eq!(every(&bench, json!({ "plan": id })).len(), 0);
    };
    refused(&json!(12345));
    // Remplacé par un second plan.
    let first = frozen(&bench, &["temp.user"]);
    let second = bench
        .call("freeze", json!({ "rules": ["temp.user"] }))
        .unwrap();
    assert_ne!(first["id"], second["id"]);
    refused(&first["id"]);
    // Abandonné ; l'abandon d'un autre ne l'aurait pas touché.
    bench.call("abandon", json!({ "id": first["id"] })).unwrap();
    assert_ne!(every(&bench, json!({ "plan": second["id"] })).len(), 0);
    bench
        .call("abandon", json!({ "id": second["id"] }))
        .unwrap();
    refused(&second["id"]);
    // Oublié par une nouvelle analyse, ou par une page rechargée.
    let third = frozen(&bench, &["temp.user"]);
    bench.call("analyse", json!({})).unwrap();
    refused(&third["id"]);
    let fourth = frozen(&bench, &["temp.user"]);
    bench.call("stop", json!({})).unwrap();
    refused(&fourth["id"]);
    // Déjà utilisé.
    let last = frozen(&bench, &["temp.user"]);
    bench
        .call("set_aside", json!({ "id": last["id"] }))
        .unwrap();
    let again = bench
        .call("set_aside", json!({ "id": last["id"] }))
        .unwrap();
    assert_eq!(again["state"], "refused");
}

#[test]
fn nothing_checked_freezes_nothing() {
    let (bench, _) = bench();
    bench.call("analyse", json!({})).unwrap();
    for rules in [json!([]), json!(["inconnue", "pip.http"])] {
        let answer = bench.call("freeze", json!({ "rules": rules })).unwrap();
        assert_eq!(answer["state"], "refused", "{answer}");
    }
}

/// Un fichier changé après l'analyse reste à sa place, et le rapport le dit.
#[test]
fn a_file_left_behind_is_reported() {
    let (bench, env) = bench();
    let plan = frozen(&bench, &["temp.user"]);
    let changed = env.temp.join("mise-a-jour.log");
    std::fs::write(&changed, "nouveau").unwrap();
    let report = bench
        .call("set_aside", json!({ "id": plan["id"] }))
        .unwrap();
    assert_eq!(report["title"], "Mise de côté incomplète");
    assert_eq!(report["others"], 1);
    let others = bench.call("files", json!({ "from": 0 })).unwrap();
    assert_eq!(others["files"][0]["name"], "mise-a-jour.log");
    let note = others["files"][0]["note"].as_str().unwrap();
    assert!(
        note.contains("a changé") && note.contains("à sa place"),
        "{note}"
    );
    assert_eq!(std::fs::read_to_string(changed).unwrap(), "nouveau");
}

/// La quarantaine prise entre-temps : rien ne bouge, et ce n'est pas dit réussi.
#[test]
fn busy_quarantine_moves_nothing() {
    let (bench, env) = bench();
    let plan = frozen(&bench, &["temp.user"]);
    let held = FsQuarantine.lock(&env.quarantine_dir().unwrap()).unwrap();
    let answer = bench
        .call("set_aside", json!({ "id": plan["id"] }))
        .unwrap();
    assert_eq!(answer["state"], "refused");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("Aucun fichier n'a été déplacé")
    );
    drop(held);
    assert!(env.temp.join("mise-a-jour.log").exists());
}

/// Un environnement qui attend au premier fichier déplacé.
struct Paused {
    env: DemoEnvironment,
    armed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    reached: SyncSender<()>,
    go: Mutex<Receiver<()>>,
}

impl Processes for Paused {
    fn names(&self) -> std::io::Result<Vec<String>> {
        self.env.names()
    }
}

impl Environment for Paused {
    fn platform(&self) -> Platform {
        self.env.platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        self.env.resolve(var)
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        self.env.allowed_roots(var)
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.reached.send(()).unwrap();
            self.go.lock().unwrap().recv().unwrap();
        }
        self.env.protected_paths()
    }
    fn now(&self) -> std::time::SystemTime {
        self.env.now()
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.env.quarantine_dir()
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.env.home_dir()
    }
}

/// La fenêtre ne se ferme pas au milieu d'une opération : elle le dit et attend.
#[test]
fn the_window_stays_open_during_an_operation() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (reached, at_first) = sync_channel(1);
    let (go, wait) = sync_channel(1);
    let paused = Paused {
        env,
        armed: armed.clone(),
        reached,
        go: Mutex::new(wait),
    };
    let bench = support::open_with(data, Desk(paused, StdFileSystem), None);
    let plan = frozen(&bench, &["temp.user"]);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let window = bench.window.clone();
    let id = plan["id"].clone();
    let moving = std::thread::spawn(move || {
        support::call(&window, "set_aside", json!({ "id": id })).unwrap()
    });
    at_first.recv().unwrap();
    assert_eq!(bench.call("moved", json!({})).unwrap()["closing"], false);
    assert!(!bench.may_close());
    let moved = bench.call("moved", json!({})).unwrap();
    assert_eq!(
        (&moved["closing"], &moved["done"]),
        (&json!(true), &json!(0))
    );
    go.send(()).unwrap();
    assert_eq!(moving.join().unwrap()["problem"], false);
    assert!(bench.may_close());
    // Fermée : plus rien ne commence.
    let late = bench
        .call("set_aside", json!({ "id": plan["id"] }))
        .unwrap();
    assert!(
        late["message"].as_str().unwrap().contains("se ferme"),
        "{late}"
    );
}

/// Le plan montré garde ses avertissements, relus au moment de confirmer.
#[test]
fn confirmation_repeats_the_warnings() {
    let (bench, env) = bench();
    let rules: Vec<String> = rules_for(env.platform())
        .unwrap()
        .iter()
        .map(|r| r.id.0.clone())
        .collect();
    let rules: Vec<&str> = rules.iter().map(String::as_str).collect();
    let plan = frozen(&bench, &rules);
    let total = bench.call("total", json!({ "rules": rules })).unwrap();
    assert_eq!(
        (&plan["count"], &plan["size"]),
        (&total["count"], &total["size"])
    );
    let found = scan(&rules_for(env.platform()).unwrap(), &env, &StdFileSystem)
        .findings
        .len();
    assert_eq!(plan["count"], found);
    let alerts = plan["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["alert"].is_string());
    assert_eq!(alerts.count(), usize::from(cfg!(windows)), "{plan}");
}
