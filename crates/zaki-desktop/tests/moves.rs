//! Liste complète, plan figé, mise de côté, rapport et remise en place, par les commandes
//! de la page (plan v0.3, tâches 5 à 9).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use serde_json::{Value, json};
use zaki_application::{
    CacheFolder, Environment, FileSystem, Processes, Quarantine, QuarantineRefused, ScanIssue,
    TooRecent, Visited, Visitor, list, rules_for, scan,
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
    fn visit(&self, root: &Path, _: TooRecent, visitor: Visitor) {
        for n in 0..if root.ends_with("Temp") { self.0 } else { 0 } {
            let candidate = Candidate {
                path: root.join(format!("{n:05}<b>\u{202e}.tmp")),
                ..self.1.clone()
            };
            if visitor(Visited::Read(Ok(candidate))).is_break() {
                return;
            }
        }
    }
}

/// Un fichier assez vieux pour être proposé.
fn candidate(env: &DemoEnvironment) -> Candidate {
    let old = |c: &Candidate| c.path.ends_with("mise-a-jour.log");
    let mut files = StdFileSystem.walk(&env.temp).into_iter().flatten();
    files.find(old).unwrap()
}

#[test]
fn eleven_thousand_files_are_all_listed_once() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let model = candidate(&env);
    let bench = support::open_with(data, Desk(env, Many(11_000, model)), None);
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
    // L'examen ne vaut plus : ses fichiers ne sont plus là.
    let again = bench.call("freeze", json!({ "rules": ["temp.user"] }));
    assert_eq!(again.unwrap()["state"], "refused");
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
            .contains("Aucun fichier n'a été touché")
    );
    drop(held);
    assert!(env.temp.join("mise-a-jour.log").exists());
}

/// Aller et retour : chaque fichier revient, avec son contenu.
#[test]
fn set_aside_then_put_back() {
    let (bench, _) = bench();
    let old = bench.call("home", json!({})).unwrap()["aside"]["rows"].take();
    let plan = frozen(&bench, &["temp.user"]);
    let listed = every(&bench, json!({ "plan": plan["id"] }));
    let before: Vec<Vec<u8>> = listed.iter().map(|p| std::fs::read(p).unwrap()).collect();
    bench
        .call("set_aside", json!({ "id": plan["id"] }))
        .unwrap();

    let home = bench.call("home", json!({})).unwrap();
    let rows = home["aside"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), old.as_array().unwrap().len() + 1);
    let row = rows
        .iter()
        .find(|row| !old.as_array().unwrap().contains(row))
        .unwrap();
    assert_eq!(row["files"], format!("{}\u{a0}fichiers", listed.len()));
    let kept = every(&bench, json!({ "kept": row["id"] }));
    assert_eq!(
        BTreeSet::from_iter(kept),
        BTreeSet::from_iter(listed.clone())
    );

    let report = bench.call("restore", json!({ "id": row["id"] })).unwrap();
    assert_eq!(
        report["title"],
        format!("{}\u{a0}fichiers remis en place", listed.len())
    );
    assert_eq!(
        (&report["problem"], &report["others"]),
        (&json!(false), &json!(0))
    );
    let after: Vec<Vec<u8>> = listed.iter().map(|p| std::fs::read(p).unwrap()).collect();
    assert_eq!(before, after);
    assert_eq!(bench.call("home", json!({})).unwrap()["aside"]["rows"], old);
}

/// Une place reprise n'est jamais écrasée ; un fichier modifié est rendu, et signalé.
#[test]
fn a_taken_place_is_never_overwritten() {
    let (bench, env) = bench();
    let taken = env.temp.join("Installation").join("ancien-17.tmp");
    let mine = std::fs::read(&taken).unwrap();
    let home = bench.call("home", json!({})).unwrap();
    let report = bench
        .call("restore", json!({ "id": home["aside"]["rows"][0]["id"] }))
        .unwrap();
    assert_eq!(report["title"], "Remise en place incomplète");
    assert_eq!(report["problem"], true);
    let others = bench.call("files", json!({ "from": 0 })).unwrap();
    let notes: Vec<(&str, &str)> = others["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| {
            (
                file["name"].as_str().unwrap(),
                file["note"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(notes.len(), 3, "{notes:?}");
    // Le problème d'abord.
    assert_eq!(notes[0].0, "ancien-17.tmp");
    assert!(notes[0].1.contains("a pris sa place") && notes[0].1.contains("reste de côté"));
    assert!(
        notes[1..]
            .iter()
            .all(|(_, note)| note.contains("Modifié depuis")),
        "{notes:?}"
    );
    assert_eq!(std::fs::read(&taken).unwrap(), mine);
}

/// La page ne désigne qu'une mise de côté qui lui a été montrée.
#[test]
fn unknown_execution_is_refused() {
    let (bench, _) = bench();
    let refused = bench
        .call("restore", json!({ "id": "../ailleurs" }))
        .unwrap();
    assert_eq!(refused["state"], "refused");
    assert!(every(&bench, json!({ "kept": "../ailleurs" })).is_empty());
}

/// Le détail d'un problème est dit, et reste jusqu'à la fermeture.
#[test]
fn a_problem_is_detailed() {
    let (bench, env) = bench();
    let folder = list(&env, &FsQuarantine).unwrap().executions[0]
        .folder
        .clone();
    let journal = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file())
        .unwrap();
    std::fs::write(journal, "illisible\n".repeat(20)).unwrap();
    for _ in 0..2 {
        let home = bench.call("home", json!({})).unwrap();
        let alerts = home["alerts"].as_array().unwrap();
        assert_eq!(alerts.len(), 1, "{home}");
        assert!(
            alerts[0].as_str().unwrap().contains(&shown(&folder)),
            "{home}"
        );
        assert_eq!(home["aside"]["rows"][0]["restorable"], false);
        // Où retrouver les fichiers, puisque rien ici ne peut les rendre.
        let problem = home["aside"]["rows"][0]["problem"].as_str().unwrap();
        assert!(problem.contains(&shown(&folder)), "{problem}");
    }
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
    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        self.env.roots(var)
    }
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        self.env.accepts(var, root)
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        self.env.cache_folder(var, path)
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        self.env.reserved(var)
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
    // La langue non plus ne change pas : le rapport en mêlerait deux.
    let page = bench.call("texts", json!({ "choice": "en" })).unwrap();
    assert_eq!(page["lang"], "fr");
    // Une seconde opération est refusée avant même de regarder ce qu'elle demande.
    let second = bench.call("restore", json!({ "id": "autre" })).unwrap();
    let message = second["message"].as_str().unwrap();
    assert!(message.contains("déjà en cours"), "{second}");
    go.send(()).unwrap();
    assert_eq!(moving.join().unwrap()["problem"], false);
    let moved = bench.call("moved", json!({})).unwrap();
    assert_eq!(
        (&moved["done"], &moved["total"]),
        (&plan["count"], &plan["count"])
    );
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

/// L'ancienne mise de côté des exemples, et ses fichiers en quarantaine.
fn old_aside(bench: &Bench, env: &DemoEnvironment) -> (Value, Vec<PathBuf>) {
    let listing = list(env, &FsQuarantine).unwrap();
    let elements = listing.executions[0].elements.as_ref().unwrap();
    let files = elements.iter().map(|e| e.in_quarantine.clone()).collect();
    let home = bench.call("home", json!({})).unwrap();
    (home["aside"]["rows"][0]["id"].clone(), files)
}

/// Ouvre la boîte de suppression.
fn boxed(bench: &Bench, id: &Value) -> Value {
    let shown = bench.call("prepare_deletion", json!({ "id": id })).unwrap();
    assert_eq!(shown["state"], "deletion", "{shown}");
    shown
}

fn free(env: &DemoEnvironment) -> bool {
    FsQuarantine.lock(&env.quarantine_dir().unwrap()).is_ok()
}

/// Ce qui est détruit est exactement ce qui a été montré, et rien hors de la quarantaine.
#[test]
fn what_was_shown_is_what_is_deleted() {
    let (bench, env) = bench();
    let (id, files) = old_aside(&bench, &env);
    let outside = std::fs::read_dir(&env.temp).unwrap().count();
    let taken = env.temp.join("Installation").join("ancien-17.tmp");
    let mine = std::fs::read(&taken).unwrap();

    let shown = boxed(&bench, &id);
    let listed = every(&bench, json!({ "plan": shown["id"] }));
    assert_eq!((&shown["count"], listed.len()), (&json!(18), 18));
    assert_eq!(
        BTreeSet::from_iter(listed),
        in_quarantine_before(&files, &env)
    );
    // Chaque fichier modifié est nommé, sans rien demander.
    let modified = shown["modified"].as_array().unwrap();
    let names: Vec<_> = modified.iter().map(|f| f["name"].as_str()).collect();
    assert_eq!(names, [Some("ancien-00.tmp"), Some("ancien-01.tmp")]);
    assert_eq!(shown["from"], json!(["Fichiers temporaires"]));
    assert!(
        files.iter().all(|file| file.exists()),
        "détruit avant l'accord"
    );

    let report = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(report["title"], "18\u{a0}fichiers supprimés", "{report}");
    assert_eq!(
        (&report["problem"], &report["others"], &report["size"]),
        (&json!(false), &json!(0), &shown["size"])
    );
    assert!(files.iter().all(|file| !file.exists()));
    assert_eq!(std::fs::read_dir(&env.temp).unwrap().count(), outside);
    assert_eq!(std::fs::read(&taken).unwrap(), mine);
    assert_eq!(bench.call("home", json!({})).unwrap()["aside"], json!(null));
}

/// Les 18 origines des exemples, sans lire la quarantaine, tenue par la boîte.
fn in_quarantine_before(files: &[PathBuf], env: &DemoEnvironment) -> BTreeSet<String> {
    let folder = env.temp.join("Installation");
    let origin = |n| shown(&folder.join(format!("ancien-{n:02}.tmp")));
    (0..files.len()).map(origin).collect()
}

#[test]
fn a_deletion_is_approved_once_and_only_if_it_is_the_one_shown() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    let refused = |id: &Value| {
        let answer = bench.call("delete", json!({ "id": id })).unwrap();
        assert_eq!(answer["state"], "refused", "{answer}");
        assert!(files.iter().all(|file| file.exists()));
    };
    let unknown = json!({ "id": "../ailleurs" });
    let unknown = bench.call("prepare_deletion", unknown).unwrap();
    assert_eq!(unknown["state"], "refused");
    refused(&json!(12345));
    // Remplacée par une seconde boîte.
    let first = boxed(&bench, &aside);
    let second = boxed(&bench, &aside);
    assert!(every(&bench, json!({ "plan": first["id"] })).is_empty());
    refused(&first["id"]);
    // Abandonnée ; l'abandon d'une autre ne l'aurait pas touchée.
    bench.call("abandon", json!({ "id": first["id"] })).unwrap();
    assert_eq!(every(&bench, json!({ "plan": second["id"] })).len(), 18);
    bench
        .call("abandon", json!({ "id": second["id"] }))
        .unwrap();
    refused(&second["id"]);
    // Oubliée par une page rechargée.
    let third = boxed(&bench, &aside);
    bench.call("stop", json!({})).unwrap();
    refused(&third["id"]);
    // Un identifiant de suppression ne met rien de côté, et l'inverse ne détruit rien.
    let plan = frozen(&bench, &["temp.user"]);
    refused(&plan["id"]);
    let fourth = boxed(&bench, &aside);
    let answer = bench.call("set_aside", json!({ "id": fourth["id"] }));
    assert_eq!(answer.unwrap()["state"], "refused");
    // Déjà utilisée.
    let last = boxed(&bench, &aside);
    let done = bench.call("delete", json!({ "id": last["id"] })).unwrap();
    assert_eq!(done["state"], "report");
    let again = bench.call("delete", json!({ "id": last["id"] })).unwrap();
    assert_eq!(again["state"], "refused");
}

/// Personne d'autre ne touche à la quarantaine tant que la boîte est ouverte.
#[test]
fn the_box_holds_the_quarantine_until_it_is_abandoned() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    // Une analyse terminée reste valable après un abandon.
    bench.call("analyse", json!({})).unwrap();
    let shown = boxed(&bench, &aside);
    assert!(!free(&env));
    bench.call("abandon", json!({ "id": shown["id"] })).unwrap();
    assert!(free(&env));
    let plan = bench.call("freeze", json!({ "rules": ["temp.user"] }));
    assert_eq!(plan.unwrap()["state"], "confirm");
    // Fermer la fenêtre abandonne aussi, et plus aucune boîte ne s'ouvre.
    let shown = boxed(&bench, &aside);
    assert!(bench.may_close());
    assert!(free(&env));
    let late = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(late["state"], "refused");
    let late = bench.call("prepare_deletion", json!({ "id": aside }));
    assert_eq!(late.unwrap()["state"], "refused");
    assert!(free(&env));
    assert!(files.iter().all(|file| file.exists()));
}

/// Relu juste avant : un fichier changé pendant que la boîte est ouverte est gardé.
#[test]
fn a_file_changed_while_the_box_is_open_is_kept() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    let shown = boxed(&bench, &aside);
    std::fs::write(&files[5], "changé pendant la question").unwrap();
    let report = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(report["title"], "Suppression incomplète");
    assert_eq!(report["done"], "17\u{a0}fichiers supprimés");
    let others = bench.call("files", json!({ "from": 0 })).unwrap();
    assert_eq!(others["total"], 1);
    let note = others["files"][0]["note"].as_str().unwrap();
    assert!(note.contains("a changé") && note.contains("reste de côté"));
    let text = std::fs::read_to_string(&files[5]).unwrap();
    assert_eq!(text, "changé pendant la question");
    assert_eq!(files.iter().filter(|file| file.exists()).count(), 1);
}

/// Un fichier qui manque n'est pas compté, et la boîte puis le rapport le disent.
#[test]
fn what_cannot_be_deleted_is_announced() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    std::fs::remove_file(&files[5]).unwrap();
    std::fs::hard_link(&files[6], env.temp.join("autre nom.tmp")).unwrap();
    let shown = boxed(&bench, &aside);
    assert_eq!(shown["count"], 17);
    assert!(shown["excluded"].as_str().unwrap().contains("ne sera pas"));
    assert!(shown["linked"].as_str().unwrap().contains("ailleurs"));
    let report = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(report["title"], "Suppression incomplète");
    assert_eq!(report["done"], "17\u{a0}fichiers supprimés");
    assert_eq!(report["size"], shown["size"]);
    assert_eq!(report["others"], 2);
    assert!(env.temp.join("autre nom.tmp").exists());
}

/// Rien ne peut être supprimé : la raison est dite, fichier par fichier.
#[test]
fn nothing_to_delete_says_why() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    // Créé avant l'effacement : Linux peut redonner aussitôt le numéro d'un fichier effacé.
    let other = env.temp.join("un autre.tmp");
    std::fs::write(&other, "un autre fichier").unwrap();
    for file in &files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::rename(&other, &files[3]).unwrap();
    let answer = bench.call("prepare_deletion", json!({ "id": aside }));
    let answer = answer.unwrap();
    assert_eq!(answer["state"], "refused", "{answer}");
    let details = answer["details"].to_string();
    assert!(details.contains("ancien-00.tmp") && details.contains("Introuvable"));
    assert!(details.contains("pas le fichier mis de côté"), "{details}");
    assert!(free(&env));
}

/// Une mise de côté réelle, mais que la page n'a pas encore reçue : ni rendue ni supprimée.
#[test]
fn an_execution_never_shown_is_refused() {
    let (bench, env) = bench();
    let listing = list(&env, &FsQuarantine).unwrap();
    let id = json!({ "id": listing.executions[0].name });
    let before = in_quarantine(&env);
    for command in ["restore", "prepare_deletion"] {
        let answer = bench.call(command, id.clone()).unwrap();
        assert_eq!(answer["state"], "refused", "{command} : {answer}");
        assert!(free(&env));
        assert_eq!(in_quarantine(&env), before);
    }
}

/// Une analyse demandée pendant que la boîte est ouverte l'abandonne.
#[test]
fn an_analysis_abandons_the_box() {
    let (bench, env) = bench();
    let (aside, files) = old_aside(&bench, &env);
    let shown = boxed(&bench, &aside);
    let exam = bench.call("analyse", json!({})).unwrap();
    assert_eq!(exam["state"], "exam", "{exam}");
    let late = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(late["state"], "refused", "{late}");
    assert!(files.iter().all(|file| file.exists()));
}

/// Une lecture arrivée pendant que la boîte est ouverte ne fait rien oublier.
#[test]
fn a_late_reading_forgets_nothing() {
    let (bench, env) = bench();
    let (aside, _) = old_aside(&bench, &env);
    let shown = boxed(&bench, &aside);
    let late = bench.call("home", json!({})).unwrap();
    assert!(late["message"].is_string(), "{late}");
    bench.call("abandon", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(every(&bench, json!({ "kept": aside })).len(), 18);
    boxed(&bench, &aside);
}

/// Un fichier perdu n'est signalé qu'une fois : même quand la commande qui l'a vu est refusée.
#[test]
fn a_problem_seen_by_a_refused_command_is_kept() {
    for command in ["restore", "prepare_deletion"] {
        let (bench, env) = bench();
        let plan = frozen(&bench, &["temp.user"]);
        bench
            .call("set_aside", json!({ "id": plan["id"] }))
            .unwrap();
        let old = bench.call("home", json!({})).unwrap()["aside"]["rows"][1]["id"].take();
        let mut executions = list(&env, &FsQuarantine).unwrap().executions;
        executions.sort_by_key(|execution| old == execution.name);
        let journal = |folder: &Path| {
            let entries = std::fs::read_dir(folder).unwrap();
            let mut paths = entries.map(|entry| entry.unwrap().path());
            paths.find(|path| path.is_file()).unwrap()
        };
        // Un arrêt brutal pendant le dernier déplacement, et son fichier perdu.
        let cut = journal(&executions[0].folder);
        let text = std::fs::read_to_string(&cut).unwrap();
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        std::fs::write(&cut, lines[..lines.len() - 2].concat()).unwrap();
        let last = executions[0].elements.as_ref().unwrap().last().unwrap();
        std::fs::remove_file(&last.in_quarantine).unwrap();
        // L'autre mise de côté, illisible : la commande est refusée.
        std::fs::write(journal(&executions[1].folder), "illisible\n".repeat(20)).unwrap();
        let answer = bench.call(command, json!({ "id": old })).unwrap();
        assert_eq!(answer["state"], "refused", "{answer}");
        let home = bench.call("home", json!({})).unwrap();
        let lost = shown(&last.state.planned.origin);
        assert!(home["alerts"].to_string().contains("introuvable"), "{home}");
        let alerts = home["alerts"].as_array().unwrap();
        assert!(
            alerts.iter().any(|a| a.as_str().unwrap().contains(&lost)),
            "{command} : {home}"
        );
    }
}

/// Un parcours sans fin, tant que personne ne l'arrête.
struct Endless(SyncSender<()>, Candidate);

impl FileSystem for Endless {
    fn visit(&self, root: &Path, _: TooRecent, visitor: Visitor) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while root.ends_with("Temp") && std::time::Instant::now() < end {
            if visitor(Visited::Read(Ok(self.1.clone()))).is_break() {
                return;
            }
            let _ = self.0.try_send(());
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// Ouvrir la boîte arrête l'analyse en cours, qui aurait besoin de la quarantaine.
#[test]
fn opening_the_box_stops_a_running_analysis() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let (started, running) = sync_channel(1);
    let engine = Desk(env.clone(), Endless(started, candidate(&env)));
    let bench = support::open_with(data, engine, None);
    let (aside, _) = old_aside(&bench, &env);
    let window = bench.window.clone();
    let analysis =
        std::thread::spawn(move || support::call(&window, "analyse", json!({})).unwrap());
    running.recv().unwrap();
    boxed(&bench, &aside);
    assert_eq!(analysis.join().unwrap()["state"], "stopped");
}

/// Une panique au milieu d'une opération est dite à la page, et ne bloque pas la suite.
#[test]
fn a_panic_is_answered() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (reached, _at_first) = sync_channel(1);
    let (go, wait) = sync_channel(1);
    drop(go); // l'attente panique
    let broken = Paused {
        env: env.clone(),
        armed: armed.clone(),
        reached,
        go: Mutex::new(wait),
    };
    let bench = support::open_with(data, Desk(broken, StdFileSystem), None);
    let plan = frozen(&bench, &["temp.user"]);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let window = bench.window.clone();
    let (answer, answered) = sync_channel(1);
    std::thread::spawn(move || {
        let args = json!({ "id": plan["id"] });
        answer.send(support::call(&window, "set_aside", args))
    });
    let answer = answered.recv_timeout(std::time::Duration::from_secs(20));
    assert!(matches!(answer, Ok(Err(_))), "{answer:?}");
    assert!(free(&env));
    let told = bench.call("problem", json!({})).unwrap();
    let told = told.as_str().unwrap();
    assert!(told.contains("mise de côté, pas terminée"), "{told}");
    assert!(told.ends_with("Pannes internes de Zaki : 1"), "{told}");
    frozen(&bench, &["temp.user"]);
}

/// L'historique ne s'écrit pas : le rapport le dit, et reste celui d'une réussite.
#[test]
fn an_unrecorded_operation_is_said_without_a_problem() {
    let (bench, env) = bench();
    let (id, _) = old_aside(&bench, &env);
    let quarantine = env.quarantine_dir().unwrap();
    std::fs::create_dir(quarantine.join("1/history")).unwrap();
    let shown = boxed(&bench, &id);
    let report = bench.call("delete", json!({ "id": shown["id"] })).unwrap();
    assert_eq!(
        (&report["problem"], &report["stopped"]),
        (&json!(false), &Value::Null)
    );
    let said = report["unrecorded"].as_str().unwrap();
    assert!(said.contains("notée dans l'historique"), "{said}");
}
