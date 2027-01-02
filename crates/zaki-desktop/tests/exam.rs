//! L'analyse et l'écran Examen, par les commandes de la page.

use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::thread::JoinHandle;

use serde_json::{Value, json};
use zaki_application::{
    Environment, FileSystem, IssueKind, Lang, Quarantine, ScanIssue, TooRecent, Visited, Visitor,
    list, prepare, quarantine_volume, rules_for, scan, text,
};
use zaki_desktop::Desk;
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, world};

fn rows(exam: &Value) -> Vec<&Value> {
    exam["rows"].as_array().unwrap().iter().collect()
}

#[cfg(windows)]
fn row<'a>(exam: &'a Value, rule: &str) -> &'a Value {
    let found = rows(exam).into_iter().find(|row| row["rule"] == rule);
    found.unwrap_or_else(|| panic!("{rule} absente : {exam}"))
}

/// Un monde d'exemple et son moteur, avec le plan que `zaki clean` montrerait.
fn planned() -> (Bench, Vec<zaki_domain::Finding>) {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let rules = rules_for(env.platform()).unwrap();
    let report = scan(&rules, &env, &StdFileSystem);
    let volume = quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = prepare(&report, volume).unwrap().plan.unwrap();
    let entries = plan.entries().to_vec();
    (
        support::open_with(data, Desk(env, StdFileSystem), None),
        entries,
    )
}

/// Nombres et tailles : ceux du plan du moteur, pour chaque choix de cases.
#[test]
fn totals_are_those_of_the_engine_whatever_is_checked() {
    let (bench, entries) = planned();
    let exam = bench.call("analyse", json!({})).unwrap();
    assert_eq!(exam["state"], "exam");
    let all: Vec<&str> = rows(&exam)
        .iter()
        .filter(|row| row["available"] == true)
        .map(|row| row["rule"].as_str().unwrap())
        .collect();
    assert_eq!(all.len(), if cfg!(windows) { 4 } else { 1 });
    for mask in 0..1usize << all.len() {
        let checked: Vec<&str> = (0..all.len())
            .filter(|bit| mask & (1 << bit) != 0)
            .map(|bit| all[bit])
            .collect();
        let chosen = entries.iter().filter(|e| checked.contains(&&*e.rule_id.0));
        let (count, space) = chosen.fold((0, 0), |(count, space), entry| {
            (count + 1, space + entry.allocated.unwrap())
        });
        let total = bench.call("total", json!({ "rules": checked })).unwrap();
        assert_eq!(total["count"], count, "{checked:?}");
        assert_eq!(
            total["size"],
            text::screen_size(Lang::Fr, space),
            "{checked:?}"
        );
        // La barre : la part de chaque règle cochée, et d'elle seule.
        let parts = total["parts"].as_object().unwrap();
        assert_eq!(parts.len(), checked.len(), "{total}");
        for rule in &checked {
            let own = entries.iter().filter(|e| e.rule_id.0 == *rule);
            let own: u64 = own.map(|e| e.allocated.unwrap()).sum();
            let part = parts[*rule].as_f64().unwrap();
            assert!((part - own as f64 / space as f64).abs() < 1e-9, "{total}");
        }
    }
}

#[test]
fn unknown_rule_adds_nothing() {
    let (bench, _) = planned();
    bench.call("analyse", json!({})).unwrap();
    let args = json!({ "rules": ["inconnue", "pip.http"] });
    assert_eq!(bench.call("total", args).unwrap()["count"], 0);
}

#[test]
fn old_set_aside_is_shown_with_its_date() {
    let (bench, _) = planned();
    let exam = bench.call("analyse", json!({})).unwrap();
    let aside = &exam["aside"];
    assert!(aside["rows"][0]["date"].as_u64().is_some(), "{aside}");
    assert_eq!(exam["attention"], false);
    assert_ne!(aside["size"], text::screen_size(Lang::Fr, 0));
}

#[cfg(windows)]
#[test]
fn absent_tool_is_not_shown_and_moved_cache_is_explained() {
    let (bench, _) = planned();
    let exam = bench.call("analyse", json!({})).unwrap();
    assert!(rows(&exam).iter().all(|row| row["rule"] != "nuget.http"));
    let pip = row(&exam, "pip.http");
    assert_eq!(pip["available"], false);
    assert!(pip["alert"].as_str().unwrap().contains("PIP_CACHE_DIR"));
    // VS Code est dit ouvert, mais reste proposé.
    let code = row(&exam, "vscode.vsix");
    assert_eq!(code["available"], true);
    assert!(code["alert"].as_str().unwrap().starts_with("VS Code"));
    assert_eq!(row(&exam, "npm.cache")["alert"], Value::Null);
    // Seuls les modèles sont décochés d'avance.
    for row in rows(&exam).iter().filter(|row| row["available"] == true) {
        assert_eq!(row["optional"], row["rule"] == "whisper.models", "{row}");
    }
}

/// Un parcours interdit : l'accueil ne regarde aucun dossier.
struct Untouched;

impl FileSystem for Untouched {
    fn visit(&self, root: &Path, _: TooRecent, _: Visitor) {
        panic!("dossier parcouru avant « Analyser » : {}", root.display());
    }
}

/// L'accueil montre ce qui est déjà de côté, comme l'examen, sans rien analyser.
#[test]
fn home_shows_the_set_aside_without_scanning() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let bench = support::open_with(data, Desk(env, Untouched), None);
    let home = bench.call("home", json!({})).unwrap();
    assert!(
        home["aside"]["rows"][0]["date"].as_u64().is_some(),
        "{home}"
    );
    assert_eq!(
        (&home["attention"], &home["message"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(count(&bench, &json!({ "rules": ["temp.user"] })), 0);

    let (bench, _) = planned();
    let home = bench.call("home", json!({})).unwrap();
    let exam = bench.call("analyse", json!({})).unwrap();
    assert_eq!(home["aside"], exam["aside"]);
}

/// L'anneau : le disque du dossier personnel, tel que le système le donne.
#[test]
fn home_shows_the_real_disk() {
    let bench = support::open(None);
    let disk = bench.call("home", json!({})).unwrap()["disk"].take();
    let real = zaki_infra::disk_space(&std::env::temp_dir()).unwrap();
    assert_eq!(disk["total"], text::screen_size(Lang::Fr, real.total));
    let used = 1.0 - real.free as f64 / real.total as f64;
    // D'autres programmes écrivent entre les deux lectures.
    assert!(
        (disk["used"].as_f64().unwrap() - used).abs() < 0.05,
        "{disk}"
    );
    assert!(disk["free"].as_str().unwrap().ends_with('o'), "{disk}");
    let name = disk["name"].as_str().unwrap();
    assert!(
        name.starts_with("Disque") && name.ends_with(':') == cfg!(windows),
        "{name}"
    );
}

/// Première ouverture : rien de côté, et rien n'est créé avant le premier clic.
#[test]
fn first_opening_creates_nothing() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let dir = env.quarantine_dir().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let bench = support::open_with(data, Desk(env, Untouched), None);
    let home = bench.call("home", json!({})).unwrap();
    let nothing = json!({
        "aside": null, "attention": false, "alerts": [], "message": null, "disk": home["disk"],
    });
    assert_eq!(home, nothing);
    assert!(!dir.exists());
}

/// S'arrête à la dixième entrée du dossier temporaire, et n'en repart qu'autorisé.
struct Gate {
    reached: SyncSender<()>,
    go: Mutex<Receiver<()>>,
}

impl FileSystem for Gate {
    fn visit(&self, root: &Path, too_recent: TooRecent, visitor: Visitor) {
        let mut seen = 0;
        StdFileSystem.visit(root, too_recent, &mut |entry| {
            seen += 1;
            if seen == 10 && root.ends_with("Temp") {
                self.reached.send(()).unwrap();
                self.go.lock().unwrap().recv().unwrap();
            }
            visitor(entry)
        });
    }
}

/// Un banc dont chaque analyse attend au milieu du dossier temporaire.
fn gated() -> (Bench, Receiver<()>, SyncSender<()>) {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let (reached, at_ten) = sync_channel(4);
    let (go, wait) = sync_channel(4);
    let gate = Gate {
        reached,
        go: Mutex::new(wait),
    };
    let bench = support::open_with(data, Desk(env, gate), None);
    (bench, at_ten, go)
}

/// Demande une analyse comme la page, sans attendre sa fin.
fn ask(bench: &Bench) -> JoinHandle<Value> {
    let window = bench.window.clone();
    std::thread::spawn(move || support::call(&window, "analyse", json!({})).unwrap())
}

#[test]
fn progress_names_the_rule_and_counts_files() {
    let (bench, at_ten, go) = gated();
    let analysis = ask(&bench);
    at_ten.recv().unwrap();
    let progress = bench.call("progress", json!({})).unwrap();
    assert_eq!(progress["rule"], "Fichiers temporaires");
    // La racine et un sous-dossier comptent parmi les entrées, pas parmi les fichiers.
    let seen = progress["seen"].as_str().unwrap();
    assert!(
        [
            "7\u{a0}fichiers vus",
            "8\u{a0}fichiers vus",
            "9\u{a0}fichiers vus"
        ]
        .contains(&seen),
        "{seen}"
    );
    go.send(()).unwrap();
    assert_eq!(analysis.join().unwrap()["state"], "exam");
}

/// Arrêtée au milieu d'un dossier : ni ligne, ni total, donc rien à approuver.
#[test]
fn stopped_analysis_leaves_no_plan() {
    let (bench, at_ten, go) = gated();
    let analysis = ask(&bench);
    at_ten.recv().unwrap();
    bench.call("stop", json!({})).unwrap();
    go.send(()).unwrap();
    assert_eq!(analysis.join().unwrap(), json!({ "state": "stopped" }));
    let everything = json!({ "rules": ["temp.user", "npm.cache", "vscode.vsix"] });
    assert_eq!(count(&bench, &everything), 0);

    // De retour à l'accueil, « Analyser » repart de zéro.
    go.send(()).unwrap();
    assert_eq!(ask(&bench).join().unwrap()["state"], "exam");
    assert_ne!(count(&bench, &everything), 0);
}

/// Deux analyses demandées de suite : l'ancienne s'arrête, seule la nouvelle compte.
#[test]
fn new_analysis_replaces_the_former() {
    let (bench, at_ten, go) = gated();
    let former = ask(&bench);
    at_ten.recv().unwrap();
    let latter = ask(&bench);
    // La nouvelle remet l'avancement à zéro dès qu'elle est demandée.
    while bench.call("progress", json!({})).unwrap()["rule"] != "" {
        std::thread::yield_now();
    }
    go.send(()).unwrap();
    assert_eq!(former.join().unwrap()["state"], "stopped");
    go.send(()).unwrap();
    assert_eq!(latter.join().unwrap()["state"], "exam");
    assert_ne!(count(&bench, &json!({ "rules": ["temp.user"] })), 0);
}

fn count(bench: &Bench, rules: &Value) -> u64 {
    let total = bench.call("total", rules.clone()).unwrap();
    total["count"].as_u64().unwrap()
}

/// Un parcours qui ne trouve que des problèmes.
struct Broken(usize);

impl FileSystem for Broken {
    fn visit(&self, root: &Path, _: TooRecent, visitor: Visitor) {
        for n in 0..self.0 {
            let issue = ScanIssue {
                path: Some(root.join(format!("<b>{n}\u{202e}"))),
                kind: IssueKind::PermissionDenied,
            };
            if visitor(Visited::Read(Err(issue))).is_break() {
                return;
            }
        }
    }
}

/// Rien à proposer, mais tout problème est compté ; les noms arrivent en texte lisible.
#[test]
fn issues_are_counted_and_their_names_made_visible() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let bench = support::open_with(data, Desk(env, Broken(60)), None);
    let exam = bench.call("analyse", json!({})).unwrap();
    assert!(rows(&exam).iter().all(|row| row["available"] == false));
    let roots = if cfg!(windows) { 4 } else { 1 };
    let issues = &exam["issues"];
    assert!(
        issues["summary"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{} éléments", 60 * roots))
    );
    assert_eq!(issues["details"].as_array().unwrap().len(), 50);
    assert_eq!(issues["more"], 60 * roots - 50);
    let first = issues["details"][0].as_str().unwrap();
    assert!(
        first.contains("<b>") && first.contains(r"\u{202e}"),
        "{first}"
    );
    assert!(first.ends_with("accès refusé"), "{first}");
}

/// La quarantaine prise par une commande zaki : un refus en clair, pas un écran vide.
#[test]
fn busy_quarantine_is_a_refusal() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let dir = env.quarantine_dir().unwrap();
    let bench = support::open_with(data, Desk(env, StdFileSystem), None);
    let held = FsQuarantine.lock(&dir).unwrap();
    let refused = bench.call("analyse", json!({})).unwrap();
    assert_eq!(refused["state"], "refused");
    assert!(
        refused["message"]
            .as_str()
            .unwrap()
            .contains("commande zaki"),
        "{refused}"
    );
    let home = bench.call("home", json!({})).unwrap();
    assert_eq!(home["aside"], Value::Null);
    assert!(
        home["message"].as_str().unwrap().contains("commande zaki"),
        "{home}"
    );
    // Et que faire.
    assert!(home["message"].as_str().unwrap().contains("réessayez"));
    drop(held);
    assert_eq!(bench.call("analyse", json!({})).unwrap()["state"], "exam");
}

/// Un journal illisible : le problème est dit, et l'est encore à l'analyse suivante.
#[test]
fn problem_with_the_set_aside_is_reported() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let folder = list(&env, &FsQuarantine).unwrap().executions[0]
        .folder
        .clone();
    let journal = std::fs::read_dir(&folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.is_file())
        .unwrap();
    std::fs::write(&journal, "illisible\n".repeat(20)).unwrap();
    let bench = support::open_with(data, Desk(env, StdFileSystem), None);
    assert_eq!(bench.call("home", json!({})).unwrap()["attention"], true);
    for _ in 0..2 {
        let exam = bench.call("analyse", json!({})).unwrap();
        assert_eq!(
            (&exam["state"], &exam["attention"]),
            (&json!("exam"), &json!(true))
        );
        assert_ne!(exam["aside"], Value::Null);
    }
}

/// Un navigateur ouvert ne se coche pas ; fermé, un profil laissé est dit à côté de la taille.
#[cfg(windows)]
#[test]
fn open_browser_is_unavailable_and_left_profile_is_said() {
    let exam = |open: bool, cache: bool| {
        let data = tempfile::tempdir().unwrap();
        let mut env = world::create(data.path(), 1024).unwrap();
        let place = env
            .caches
            .local
            .as_ref()
            .unwrap()
            .join(r"Google\Chrome\User Data");
        std::fs::create_dir_all(place.join(r"Default\Cache")).unwrap();
        std::fs::write(place.join(r"Default\Cache\index"), b"x").unwrap();
        std::fs::create_dir_all(place.join(r"Oublié\Cache")).unwrap();
        if !cache {
            std::fs::remove_dir_all(place.join("Default")).unwrap();
        }
        let list = r#"{"profile":{"info_cache":{"Default":{},"../x":{}}}}"#;
        std::fs::write(place.join("Local State"), list).unwrap();
        if open {
            env.processes.push("chrome.exe".into());
        }
        let bench = support::open_with(data, Desk(env, StdFileSystem), None);
        row(&bench.call("analyse", json!({})).unwrap(), "chrome.cache").clone()
    };
    let open = exam(true, true);
    assert_eq!(
        (&open["available"], &open["size"]),
        (&json!(false), &Value::Null)
    );
    let alert = open["alert"].as_str().unwrap();
    assert!(
        alert.starts_with("Chrome est ouvert, peut-être sans fenêtre visible."),
        "{alert}"
    );
    let closed = exam(false, true);
    assert_eq!(closed["available"], true);
    let both = "1 profil rangé ailleurs, laissé tel quel. 1 dossier absent de la liste des \
                profils, avec un cache, un lien ou un élément illisible, laissé tel quel.";
    assert_eq!(closed["alert"], both);
    // Rien à proposer : les deux raisons sont dites quand même.
    let nothing = exam(false, false);
    assert_eq!(nothing["available"], false);
    assert_eq!(nothing["alert"], both);
}

/// Le rappel : une phrase sur l'accueil dès 7 jours, et rien de plus. Un an après, tout est là.
#[test]
fn old_set_aside_is_recalled_and_never_removed() {
    // La mise de côté d'exemple date de 41 jours.
    for (later, recalled) in [(-41 + 6, false), (-41 + 7, true), (365, true)] {
        let data = tempfile::tempdir().unwrap();
        let mut env = world::create(data.path(), 1024).unwrap();
        env.clock += later;
        let kept = env.home.join("ZakiCleaner/quarantine/1/files");
        let count = || std::fs::read_dir(&kept).unwrap().count();
        let before = count();
        assert_eq!(before, 18);
        let bench = support::open_with(data, Desk(env, Untouched), None);
        let aside = bench.call("home", json!({})).unwrap()["aside"].take();
        let said = aside["reminder"].as_str().unwrap_or_default();
        assert_eq!(!said.is_empty(), recalled, "{later} : {aside}");
        if recalled {
            let size = aside["size"].as_str().unwrap();
            let sentence = format!(
                "{size} sont de côté depuis plus de 7 jours. Cette place ne sera libérée que si vous supprimez ces fichiers, dans « Mis de côté »."
            );
            assert_eq!(said, sentence);
        }
        assert_eq!(count(), before, "{later}");
    }
}
