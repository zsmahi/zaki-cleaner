//! Mise en quarantaine d'un élément, étape par étape, sur un arbre témoin dans un
//! dossier `tempfile` ; la quarantaine est dans le même dossier du test. Le test
//! agit entre deux étapes pour produire chaque issue.

use std::fs;
use std::path::{Path, PathBuf};

use zaki_application::{FileSystem, Outcome, QuarantineStore, RootCheck};
use zaki_domain::{Failure, IgnoreReason, ProtectedPaths, TargetIdentity};
use zaki_infra::{FsQuarantineStore, StdFileSystem};

struct Bench {
    /// Absent dans le processus fils, qui travaille dans le dossier du parent.
    _dir: Option<tempfile::TempDir>,
    base: PathBuf,
    root: PathBuf,
    files: PathBuf,
    outside: PathBuf,
}

/// Racine `root`, quarantaine `q/1/files`, dossier `outside` hors de la racine.
fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let (root, files, outside) = (
        base.join("root"),
        base.join("q/1/files"),
        base.join("outside"),
    );
    for path in [&root, &files, &outside] {
        fs::create_dir_all(path).unwrap();
    }
    Bench {
        _dir: Some(dir),
        base,
        root,
        files,
        outside,
    }
}

impl Bench {
    fn store(&self) -> FsQuarantineStore {
        FsQuarantineStore::open(&self.files).unwrap()
    }

    fn check(&self, protected: &[PathBuf]) -> RootCheck {
        RootCheck {
            root: self.root.clone(),
            protected: ProtectedPaths::new(vec![], protected.to_vec()).unwrap(),
        }
    }

    /// Fichier créé sous la racine (dossiers compris).
    fn target(&self, relative: &str, content: &[u8]) -> PathBuf {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }
}

/// Identité vue par le scan.
fn scanned(root: &Path, path: &Path) -> TargetIdentity {
    StdFileSystem
        .walk(root)
        .into_iter()
        .map(Result::unwrap)
        .find(|candidate| candidate.path == path)
        .unwrap()
        .identity
}

fn ignored(reason: IgnoreReason) -> Outcome {
    Outcome::Ignored(reason)
}

#[test]
fn moves_verified_target_into_quarantine() {
    let bench = bench();
    let path = bench.target("sub/a.tmp", b"contenu");
    let before = fs::metadata(&path).unwrap();
    let identity = scanned(&bench.root, &path);
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    assert_eq!(store.reread(&target).unwrap().identity, identity);
    let moved = store.move_in(target, 0).unwrap();
    assert_eq!(store.identity_in_quarantine(0).unwrap(), Some(identity));
    store.sync_dirs(&moved).unwrap();
    assert!(!path.exists());
    let quarantined = bench.files.join("0");
    assert_eq!(fs::read(&quarantined).unwrap(), b"contenu");
    let after = fs::metadata(&quarantined).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(store.identity_in_quarantine(1).unwrap(), None);
}

#[test]
fn changed_target_is_ignored() {
    let bench = bench();
    let path = bench.target("a.tmp", b"avant");
    let identity = scanned(&bench.root, &path);
    fs::write(&path, b"apres, plus long").unwrap();
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    // Relu : l'identité a changé, le domaine ignorera la cible.
    assert_ne!(store.reread(&target).unwrap().identity, identity);
}

#[test]
fn vanished_target_is_ignored() {
    let bench = bench();
    let path = bench.target("sub/a.tmp", b"x");
    fs::rename(&path, bench.outside.join("a.tmp")).unwrap();
    let result = bench.store().open_target(&path, &bench.check(&[]));
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Vanished));
}

#[test]
fn target_now_protected_is_ignored() {
    let bench = bench();
    let path = bench.target("sub/a.tmp", b"x");
    let check = bench.check(&[bench.root.join("sub")]);
    let result = bench.store().open_target(&path, &check);
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Protected));
    assert!(path.exists());
}

#[test]
fn directory_replaced_by_link_after_scan_is_ignored() {
    let bench = bench();
    let path = bench.target("sub/a.tmp", b"dans la racine");
    let outside = bench.outside.join("a.tmp");
    fs::write(&outside, b"hors de la racine").unwrap();
    fs::rename(bench.root.join("sub"), bench.base.join("moved")).unwrap();
    link_dir(&bench.outside, &bench.root.join("sub"));
    let store = bench.store();
    let result = store.open_target(&path, &bench.check(&[]));
    assert!(matches!(result, Err(Outcome::Ignored(_))), "{result:?}");
    assert_eq!(fs::read(&outside).unwrap(), b"hors de la racine");
    assert_eq!(fs::read_dir(&bench.files).unwrap().count(), 0);
}

/// Windows : un sous-dossier remplacé par une jonction plus haut que le parent ;
/// le chemin réel de la cible sort de la racine.
#[cfg(windows)]
#[test]
fn windows_subfolder_moved_and_replaced_by_junction_is_ignored() {
    let bench = bench();
    let path = bench.target("a/b/x.tmp", b"dans la racine");
    fs::create_dir_all(bench.outside.join("b")).unwrap();
    fs::write(bench.outside.join("b/x.tmp"), b"hors de la racine").unwrap();
    fs::rename(bench.root.join("a"), bench.base.join("moved")).unwrap();
    link_dir(&bench.outside, &bench.root.join("a"));
    let result = bench.store().open_target(&path, &bench.check(&[]));
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Protected));
    assert_eq!(
        fs::read(bench.outside.join("b/x.tmp")).unwrap(),
        b"hors de la racine"
    );
}

/// Windows : `Documents.` désigne `Documents` ; le contrôle porte sur le chemin réel.
#[cfg(windows)]
#[test]
fn trailing_dot_path_is_checked_on_real_path() {
    let bench = bench();
    // Sans `\\?\` : Windows retire alors les points finaux.
    let verbatim = bench.root.clone().into_os_string().into_string().unwrap();
    let root = PathBuf::from(verbatim.strip_prefix(r"\\?\").unwrap());
    let documents = root.join("Documents");
    fs::create_dir(&documents).unwrap();
    fs::write(documents.join("x.tmp"), b"x").unwrap();
    let check = RootCheck {
        root: root.clone(),
        protected: ProtectedPaths::new(vec![], vec![documents.clone()]).unwrap(),
    };
    let path = root.join("Documents.").join("x.tmp");
    assert!(
        check.protected.allows_target(&path),
        "le texte seul ne suffit pas"
    );
    let result = bench.store().open_target(&path, &check);
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Protected));
}

/// macOS : une autre forme Unicode du nom désigne le même dossier ; le contrôle
/// porte sur le chemin réel.
#[cfg(target_os = "macos")]
#[test]
fn unicode_forms_at_execution() {
    let bench = bench();
    let composed = bench.root.join("Doc\u{e9}");
    fs::create_dir(&composed).unwrap();
    fs::write(composed.join("x.tmp"), b"x").unwrap();
    let check = bench.check(std::slice::from_ref(&composed));
    let path = bench.root.join("Doce\u{301}").join("x.tmp");
    assert!(
        check.protected.allows_target(&path),
        "le texte seul ne suffit pas"
    );
    let result = bench.store().open_target(&path, &check);
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Protected));
}

/// Unix : la cible est remplacée entre la vérification et le déplacement ; la
/// seconde lecture le voit, et le remplaçant est remis en place.
#[cfg(unix)]
#[test]
fn replaced_after_verification_is_put_back() {
    let bench = bench();
    let path = bench.target("a.tmp", b"original");
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    let verified = store.reread(&target).unwrap().identity;
    fs::rename(&path, bench.outside.join("original.tmp")).unwrap();
    fs::write(&path, b"remplacant").unwrap();
    let moved = store.move_in(target, 0).unwrap();
    assert_ne!(store.identity_in_quarantine(0).unwrap(), Some(verified));
    store.move_back(moved).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"remplacant");
    assert_eq!(
        fs::read(bench.outside.join("original.tmp")).unwrap(),
        b"original"
    );
    assert_eq!(store.identity_in_quarantine(0).unwrap(), None);
}

/// Unix : remplacée par un dossier après la vérification. `move_in` relit la cible
/// avant de renommer : le dossier est vu, rien ne bouge, la cible est ignorée.
/// (Si le remplacement passait après cette relecture, la seconde lecture en
/// erreur vaudrait une identité différente, et le cas d'usage remettrait en place.)
#[cfg(unix)]
#[test]
fn replaced_by_directory_before_move_is_ignored() {
    let bench = bench();
    let path = bench.target("a.tmp", b"original");
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    fs::rename(&path, bench.outside.join("original.tmp")).unwrap();
    fs::create_dir(&path).unwrap();
    let result = store.move_in(target, 0);
    assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Changed));
    assert!(path.is_dir());
    assert_eq!(fs::read_dir(&bench.files).unwrap().count(), 0);
    assert_eq!(
        fs::read(bench.outside.join("original.tmp")).unwrap(),
        b"original"
    );
}

/// Unix : même chose, mais la place d'origine est reprise avant la remise en
/// place : l'élément reste en quarantaine, rien n'est écrasé.
#[cfg(unix)]
#[test]
fn replaced_and_origin_taken_is_kept() {
    let bench = bench();
    let path = bench.target("a.tmp", b"original");
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    fs::rename(&path, bench.outside.join("original.tmp")).unwrap();
    fs::write(&path, b"remplacant").unwrap();
    let moved = store.move_in(target, 0).unwrap();
    fs::write(&path, b"troisieme").unwrap();
    let result = store.move_back(moved);
    assert_eq!(result.unwrap_err(), Outcome::Failed(Failure::Occupied));
    assert_eq!(fs::read(bench.files.join("0")).unwrap(), b"remplacant");
    assert_eq!(fs::read(&path).unwrap(), b"troisieme");
}

/// Windows : tant que le handle vit, la cible ne peut pas être remplacée.
#[cfg(windows)]
#[test]
fn replacement_impossible_while_handle_held() {
    let bench = bench();
    let path = bench.target("a.tmp", b"original");
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    let verified = store.reread(&target).unwrap().identity;
    assert!(fs::rename(&path, bench.outside.join("original.tmp")).is_err());
    assert!(fs::write(&path, b"remplacant").is_err());
    store.move_in(target, 0).unwrap();
    assert_eq!(store.identity_in_quarantine(0).unwrap(), Some(verified));
    assert_eq!(fs::read(bench.files.join("0")).unwrap(), b"original");
}

#[test]
fn failed_move_after_verification_is_recorded() {
    let bench = bench();
    let path = bench.target("a.tmp", b"cible");
    let store = bench.store();
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    fs::write(bench.files.join("0"), b"occupant").unwrap();
    let result = store.move_in(target, 0);
    assert_eq!(result.unwrap_err(), Outcome::Failed(Failure::Occupied));
    assert_eq!(fs::read(&path).unwrap(), b"cible");
    assert_eq!(fs::read(bench.files.join("0")).unwrap(), b"occupant");
}

/// Windows : un fichier tenu ouvert sans partage échoue « fichier verrouillé ».
#[cfg(windows)]
#[test]
fn locked_file_fails() {
    use std::os::windows::fs::OpenOptionsExt;
    let bench = bench();
    let path = bench.target("a.tmp", b"verrouille");
    let _held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap();
    let result = bench.store().open_target(&path, &bench.check(&[]));
    assert_eq!(result.unwrap_err(), Outcome::Failed(Failure::Locked));
}

#[test]
fn other_volume_fails() {
    let bench = bench();
    let path = bench.target("a.tmp", b"x");
    let store = bench.store();
    let store = {
        let volume = store.volume();
        store.with_volume(volume.wrapping_add(1))
    };
    let target = store.open_target(&path, &bench.check(&[])).unwrap();
    let result = store.move_in(target, 0);
    assert_eq!(result.unwrap_err(), Outcome::Failed(Failure::OtherVolume));
    assert_eq!(fs::read(&path).unwrap(), b"x");
    assert_eq!(fs::read_dir(&bench.files).unwrap().count(), 0);
}

#[test]
fn target_outside_root_is_ignored() {
    let bench = bench();
    let path = bench.outside.join("a.tmp");
    fs::write(&path, b"x").unwrap();
    for target in [path.as_path(), bench.root.as_path()] {
        let result = bench.store().open_target(target, &bench.check(&[]));
        assert_eq!(result.unwrap_err(), ignored(IgnoreReason::Protected));
    }
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// Jonction : le lien de dossier que Windows crée sans droits d'administrateur.
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink /J : {output:?}");
}

// --- Cas d'usage complet (tâche 10) : scan, plan, exécution, réconciliation ---

/// Racine et liste blanche : l'arbre du test ; le reste : le vrai système, sauf
/// l'heure, avancée pour vieillir les fichiers sans attendre.
struct TestEnvironment {
    root: PathBuf,
    system: zaki_infra::SystemEnvironment,
}

impl zaki_application::Environment for TestEnvironment {
    fn platform(&self) -> zaki_domain::Platform {
        self.system.platform()
    }
    fn resolve(&self, _var: zaki_domain::RootVar) -> Result<PathBuf, zaki_application::ScanIssue> {
        Ok(self.root.clone())
    }
    fn allowed_roots(&self, _var: zaki_domain::RootVar) -> Vec<PathBuf> {
        vec![self.root.clone()]
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, zaki_domain::InvalidProtectedPath> {
        self.system.protected_paths()
    }
    fn now(&self) -> std::time::SystemTime {
        self.system.now() + std::time::Duration::from_secs(30 * 24 * 60 * 60)
    }
    fn quarantine_dir(&self) -> Result<PathBuf, zaki_application::QuarantineRefused> {
        self.system.quarantine_dir()
    }
    fn home_dir(&self) -> Result<PathBuf, zaki_application::QuarantineRefused> {
        self.system.home_dir()
    }
}

const NAMES: [&str; 3] = ["a.tmp", "b.tmp", "c.tmp"];

/// Trois fichiers sous la racine ; scan, plan approuvé, journal créé dans `q/1`.
fn approved(bench: &Bench) -> (TestEnvironment, zaki_domain::ApprovedPlan) {
    for name in NAMES {
        fs::write(bench.root.join(name), name.as_bytes()).unwrap();
    }
    let env = TestEnvironment {
        root: bench.root.clone(),
        system: zaki_infra::SystemEnvironment::new(),
    };
    let rules = zaki_application::builtin_rules().unwrap();
    let report = zaki_application::scan(&rules, &env, &StdFileSystem);
    let prepared = zaki_application::prepare(&report, bench.store().volume()).unwrap();
    let plan = prepared.plan.unwrap();
    assert_eq!(plan.entries().len(), 3, "{report:?}");
    (env, plan.approve())
}

fn header() -> zaki_domain::Header {
    zaki_domain::Header {
        execution: "1".into(),
        scanned_at: std::time::SystemTime::now(),
        approved_at: std::time::SystemTime::now(),
        schema: zaki_domain::JOURNAL_SCHEMA,
    }
}

/// Windows : le fichier du milieu, tenu ouvert sans partage, échoue « fichier
/// verrouillé » ; les deux autres sont mis en quarantaine ; code 3.
#[cfg(windows)]
#[test]
fn locked_file_does_not_stop_others() {
    use std::os::windows::fs::OpenOptionsExt;
    use zaki_application::ItemResult;
    let bench = bench();
    let (env, plan) = approved(&bench);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(bench.root.join("b.tmp"))
        .unwrap();
    // `q/1` existe déjà (dossier des fichiers du banc) : le journal va dans `q/2`.
    let mut journal = zaki_infra::JournalFile::create(&bench.base.join("q/2")).unwrap();
    let rules = zaki_application::builtin_rules().unwrap();
    let report =
        zaki_application::execute(plan, &rules, &env, &bench.store(), &mut journal, header());
    let results: Vec<ItemResult> = report.items.iter().map(|(_, r)| r.clone()).collect();
    assert_eq!(
        results,
        vec![
            ItemResult::Done,
            ItemResult::Failed(Failure::Locked),
            ItemResult::Done
        ]
    );
    assert!(report.has_failure(), "code 3");
    assert_eq!(fs::read(bench.files.join("0")).unwrap(), b"a.tmp");
    assert_eq!(fs::read(bench.files.join("2")).unwrap(), b"c.tmp");
    drop(held);
    assert_eq!(fs::read(bench.root.join("b.tmp")).unwrap(), b"b.tmp");
}

/// Journal qui s'arrête après le `Planned` de l'élément 1 : annonce `PLANNED`
/// puis attend sur l'entrée standard, jusqu'à être tué.
struct PausingJournal(zaki_infra::JournalFile);

impl zaki_application::Journal for PausingJournal {
    fn append(&mut self, record: &zaki_domain::Record) -> std::io::Result<()> {
        self.0.append(record)?;
        if matches!(record, zaki_domain::Record::Planned(p) if p.item == 1) {
            println!("PLANNED");
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
        }
        Ok(())
    }
}

/// Sonde : exécute un plan sur l'arbre `ZAKI_TEST_BENCH` (préparé par le parent)
/// et s'arrête après le `Planned` de l'élément 1.
#[test]
#[ignore = "sonde lancée par killed_process_then_reconcile"]
fn execute_until_killed() {
    let Some(base) = std::env::var_os("ZAKI_TEST_BENCH") else {
        return;
    };
    let base = PathBuf::from(base);
    let bench = Bench {
        _dir: None,
        root: base.join("root"),
        files: base.join("q/1/files"),
        outside: base.join("outside"),
        base,
    };
    let journal = zaki_infra::JournalFile::create(&bench.base.join("q/1")).unwrap();
    let (env, plan) = approved(&bench);
    let rules = zaki_application::builtin_rules().unwrap();
    let mut journal = PausingJournal(journal);
    zaki_application::execute(plan, &rules, &env, &bench.store(), &mut journal, header());
}

/// Un processus fils exécute, puis est tué après un `Planned`. La réconciliation
/// retrouve chaque fichier, à l'origine ou en quarantaine, jamais perdu.
#[test]
fn killed_process_then_reconcile() {
    use std::io::{BufRead, BufReader};
    let bench = bench();
    // Le fils crée lui-même l'exécution `q/1` : on retire le dossier vide du banc.
    fs::remove_dir(&bench.files).unwrap();
    fs::remove_dir(bench.base.join("q/1")).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "execute_until_killed",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("ZAKI_TEST_BENCH", &bench.base)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("PLANNED") {
        line.clear();
        assert_ne!(
            output.read_line(&mut line).unwrap(),
            0,
            "le fils s'est arrêté"
        );
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let execution = bench.base.join("q/1");
    let (mut journal, content) = zaki_infra::JournalFile::open(&execution).unwrap();
    let added =
        zaki_application::reconcile_all(&bench.store(), &content.records, &mut journal).unwrap();
    assert_eq!(
        added,
        vec![
            zaki_domain::Record::NotExecuted { item: 1 },
            zaki_domain::Record::Finished
        ]
    );
    for (item, name) in NAMES.iter().enumerate() {
        let at_origin = fs::read(bench.root.join(name)).ok();
        let quarantined = fs::read(bench.files.join(item.to_string())).ok();
        let found: Vec<_> = [at_origin, quarantined].into_iter().flatten().collect();
        assert_eq!(found, vec![name.as_bytes().to_vec()], "{name}");
    }
    let records = zaki_infra::JournalFile::read(&execution).unwrap().records;
    assert_eq!(zaki_domain::element_states(&records).unwrap().len(), 2);
}
