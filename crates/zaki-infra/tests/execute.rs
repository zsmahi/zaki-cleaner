//! Mise en quarantaine d'un élément, étape par étape, sur un arbre témoin dans un
//! dossier `tempfile` ; la quarantaine est dans le même dossier du test. Le test
//! agit entre deux étapes pour produire chaque issue.

use std::fs;
use std::path::{Path, PathBuf};

use zaki_application::{FileSystem, Outcome, QuarantineStore, RootCheck};
use zaki_domain::{Failure, IgnoreReason, ProtectedPaths, Seen, TargetIdentity};
use zaki_infra::{FsQuarantine, FsQuarantineStore, StdFileSystem};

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
    assert_eq!(store.seen_in_quarantine(0).unwrap(), Seen::File(identity));
    store.sync_dirs(&moved).unwrap();
    assert!(!path.exists());
    let quarantined = bench.files.join("0");
    assert_eq!(fs::read(&quarantined).unwrap(), b"contenu");
    let after = fs::metadata(&quarantined).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(store.seen_in_quarantine(1).unwrap(), Seen::Nothing);
}

/// Ce qui porte un numéro en quarantaine, lu sans suivre de lien : un dossier, un
/// lien (Unix : symbolique ; Windows : jonction) n'est pas un fichier, même si le
/// lien désigne un fichier ; un nom absent, rien. Même lecture à l'origine.
#[test]
fn substitutes_in_quarantine_are_not_files() {
    let bench = bench();
    let store = bench.store();
    let file = bench.target("cible.tmp", b"x");
    fs::create_dir(bench.files.join("0")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&file, bench.files.join("1")).unwrap();
    #[cfg(windows)]
    link_dir(&bench.root, &bench.files.join("1"));
    assert_eq!(store.seen_in_quarantine(0).unwrap(), Seen::NotAFile);
    assert_eq!(store.seen_in_quarantine(1).unwrap(), Seen::NotAFile);
    assert_eq!(store.seen_in_quarantine(3).unwrap(), Seen::Nothing);
    assert_eq!(
        store.seen_at(&bench.files.join("1")).unwrap(),
        Seen::NotAFile
    );
    assert_eq!(store.seen_at(&bench.root).unwrap(), Seen::NotAFile);
    // Lien cassé : toujours un lien, pas « rien ».
    #[cfg(unix)]
    std::os::unix::fs::symlink(bench.base.join("nulle-part"), bench.files.join("2")).unwrap();
    #[cfg(windows)]
    {
        let gone = bench.base.join("disparu");
        fs::create_dir(&gone).unwrap();
        link_dir(&gone, &bench.files.join("2"));
        fs::remove_dir(&gone).unwrap();
    }
    assert_eq!(store.seen_in_quarantine(2).unwrap(), Seen::NotAFile);
    assert!(matches!(store.seen_at(&file).unwrap(), Seen::File(_)));
    assert_eq!(store.path_in_quarantine(7), bench.files.join("7"));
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
    assert_ne!(store.seen_in_quarantine(0).unwrap(), Seen::File(verified));
    store.move_back(moved).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"remplacant");
    assert_eq!(
        fs::read(bench.outside.join("original.tmp")).unwrap(),
        b"original"
    );
    assert_eq!(store.seen_in_quarantine(0).unwrap(), Seen::Nothing);
}

/// Unix : remplacée par un dossier après la vérification. `move_in` relit la cible
/// avant de renommer : le dossier est vu, rien ne bouge, la cible est ignorée.
/// (Si le remplacement passait après cette relecture, la seconde lecture verrait
/// un substitut : remis en place si possible, sinon conservé.)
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
    assert_eq!(store.seen_in_quarantine(0).unwrap(), Seen::File(verified));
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

// --- Cas d'usage complet : scan, plan, puis `clean` et `list` sur une vraie
// quarantaine, dans le dossier du test ---

/// Racine et liste blanche : l'arbre du test ; dossier personnel `home`, et la
/// quarantaine dessous ; le reste : le vrai système, sauf l'heure, avancée pour
/// vieillir les fichiers sans attendre.
struct TestEnvironment {
    root: PathBuf,
    home: PathBuf,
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
        Ok(self.home.join("quarantine"))
    }
    fn home_dir(&self) -> Result<PathBuf, zaki_application::QuarantineRefused> {
        Ok(self.home.clone())
    }
}

const NAMES: [&str; 3] = ["a.tmp", "b.tmp", "c.tmp"];

impl Bench {
    fn env(&self) -> TestEnvironment {
        TestEnvironment {
            root: self.root.clone(),
            home: self.base.join("home"),
            system: zaki_infra::SystemEnvironment::new(),
        }
    }

    fn quarantine(&self) -> PathBuf {
        self.base.join("home/quarantine")
    }
}

/// Trois fichiers sous la racine ; scan et plan approuvé, sans rien créer.
fn approved(bench: &Bench) -> zaki_domain::ApprovedPlan {
    for name in NAMES {
        fs::write(bench.root.join(name), name.as_bytes()).unwrap();
    }
    let env = bench.env();
    let rules = zaki_application::builtin_rules().unwrap();
    let report = zaki_application::scan(&rules, &env, &StdFileSystem);
    let volume = zaki_application::quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = zaki_application::prepare(&report, volume)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(plan.entries().len(), 3, "{report:?}");
    plan.approve()
}

fn clean_with<Q: zaki_application::Quarantine>(
    bench: &Bench,
    plan: zaki_domain::ApprovedPlan,
    quarantine: &Q,
) -> zaki_application::CleanReport {
    let rules = zaki_application::builtin_rules().unwrap();
    let scanned_at = std::time::SystemTime::now();
    zaki_application::clean(plan, &rules, &bench.env(), quarantine, scanned_at).unwrap()
}

#[test]
fn clean_creates_numbered_executions_under_lock() {
    use zaki_application::ItemResult;
    let bench = bench();
    let plan = approved(&bench);
    assert!(
        !bench.quarantine().exists(),
        "le plan ne crée pas la quarantaine"
    );
    let report = clean_with(&bench, plan, &FsQuarantine);
    assert_eq!(report.execution.as_deref(), Some("1"));
    let results: Vec<_> = report.report.items.iter().map(|(_, r)| r.clone()).collect();
    assert_eq!(results, vec![ItemResult::Done; 3]);
    for (item, name) in NAMES.iter().enumerate() {
        let quarantined = bench.quarantine().join(format!("1/files/{item}"));
        assert_eq!(fs::read(quarantined).unwrap(), name.as_bytes());
    }
    // Une deuxième exécution prend le numéro suivant.
    let report = clean_with(&bench, approved(&bench), &FsQuarantine);
    assert_eq!(report.execution.as_deref(), Some("2"));
    assert_eq!(report.reconciled.len(), 1);
    assert_eq!(report.reconciled[0].outcome.as_ref().unwrap(), &vec![]);
    // Un fichier qui porte le numéro suivant ne bloque pas la numérotation.
    fs::write(bench.quarantine().join("3"), b"").unwrap();
    let report = clean_with(&bench, approved(&bench), &FsQuarantine);
    assert_eq!(report.execution.as_deref(), Some("4"));
}

#[test]
fn second_command_is_refused_while_locked() {
    let bench = bench();
    let plan = approved(&bench);
    let env = bench.env();
    let dir = bench.quarantine();
    use zaki_application::Quarantine;
    let _held = FsQuarantine.lock(&dir).unwrap();
    let rules = zaki_application::builtin_rules().unwrap();
    let now = std::time::SystemTime::now();
    let result = zaki_application::clean(plan, &rules, &env, &FsQuarantine, now);
    assert!(matches!(
        result,
        Err(zaki_application::QuarantineUnavailable::Locked)
    ));
    assert!(matches!(
        zaki_application::list(&env, &FsQuarantine),
        Err(zaki_application::QuarantineUnavailable::Locked)
    ));
    // Rien n'a bougé.
    for name in NAMES {
        assert!(bench.root.join(name).exists());
    }
}

#[test]
fn unreadable_execution_is_listed_as_such() {
    let bench = bench();
    clean_with(&bench, approved(&bench), &FsQuarantine);
    let journal = bench.quarantine().join("1/journal");
    let mut bytes = fs::read(&journal).unwrap();
    bytes[3] ^= 1; // somme de contrôle de l'en-tête faussée
    fs::OpenOptions::new()
        .write(true)
        .open(&journal)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .unwrap();
    // Des noms qui ne sont pas des exécutions sont laissés de côté.
    fs::create_dir(bench.quarantine().join("01")).unwrap();
    fs::write(bench.quarantine().join("7"), b"").unwrap();
    let listing = zaki_application::list(&bench.env(), &FsQuarantine).unwrap();
    assert_eq!(listing.executions.len(), 1);
    assert_eq!(
        listing.executions[0].elements,
        Err("journal invalide à la ligne 1".into())
    );
    assert!(matches!(
        &listing.reconciled[0].outcome,
        Err(zaki_application::ReconcileError::Unreadable(_))
    ));
}

/// Windows : le fichier du milieu, tenu ouvert sans partage, échoue « fichier
/// verrouillé » ; les deux autres sont mis en quarantaine ; code 3.
#[cfg(windows)]
#[test]
fn locked_file_does_not_stop_others() {
    use std::os::windows::fs::OpenOptionsExt;
    use zaki_application::ItemResult;
    let bench = bench();
    let plan = approved(&bench);
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(bench.root.join("b.tmp"))
        .unwrap();
    let report = clean_with(&bench, plan, &FsQuarantine).report;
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
    let files = bench.quarantine().join("1/files");
    assert_eq!(fs::read(files.join("0")).unwrap(), b"a.tmp");
    assert_eq!(fs::read(files.join("2")).unwrap(), b"c.tmp");
    drop(held);
    assert_eq!(fs::read(bench.root.join("b.tmp")).unwrap(), b"b.tmp");
}

/// La vraie quarantaine, dont les journaux s'arrêtent après le `Planned` de
/// l'élément 1 : annonce `PLANNED` puis attend sur l'entrée standard, jusqu'à
/// être tué.
struct Pausing;
struct PausingLocked(zaki_infra::LockedFsQuarantine);
struct PausingJournal(zaki_infra::JournalFile);

impl zaki_application::Quarantine for Pausing {
    type Locked = PausingLocked;
    fn volume(&self, dir: &Path) -> std::io::Result<u64> {
        FsQuarantine.volume(dir)
    }
    fn lock(&self, dir: &Path) -> Result<PausingLocked, zaki_application::QuarantineUnavailable> {
        FsQuarantine.lock(dir).map(PausingLocked)
    }
}

type PausingExecution = zaki_application::Execution<PausingJournal, FsQuarantineStore>;

fn pausing(
    execution: zaki_application::Execution<zaki_infra::JournalFile, FsQuarantineStore>,
) -> PausingExecution {
    zaki_application::Execution {
        name: execution.name,
        journal: PausingJournal(execution.journal),
        records: execution.records,
        store: execution.store,
    }
}

impl zaki_application::LockedQuarantine for PausingLocked {
    type Store = FsQuarantineStore;
    type Journal = PausingJournal;
    fn executions(&self) -> std::io::Result<Vec<String>> {
        self.0.executions()
    }
    fn open(&self, name: &str) -> Result<PausingExecution, String> {
        self.0.open(name).map(pausing)
    }
    fn create(&self) -> std::io::Result<PausingExecution> {
        self.0.create().map(pausing)
    }
}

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

/// Sonde : nettoie l'arbre `ZAKI_TEST_BENCH` (préparé par le parent) et s'arrête
/// après le `Planned` de l'élément 1.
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
    clean_with(&bench, approved(&bench), &Pausing);
}

/// Un processus fils nettoie, puis est tué après un `Planned`. La commande
/// suivante réconcilie : chaque fichier est à l'origine ou en quarantaine,
/// jamais perdu, et le journal est complété.
#[test]
fn killed_process_then_reconcile() {
    use std::io::{BufRead, BufReader};
    let bench = bench();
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

    let listing = zaki_application::list(&bench.env(), &FsQuarantine).unwrap();
    let reconciled = listing.reconciled[0].outcome.as_ref().unwrap();
    assert_eq!(reconciled.len(), 1, "{reconciled:?}");
    assert_eq!(
        reconciled[0].record,
        zaki_domain::Record::NotExecuted { item: 1 }
    );
    assert_eq!(reconciled[0].origin, bench.root.join("b.tmp"));
    assert!(!listing.has_failure());
    let files = bench.quarantine().join("1/files");
    for (item, name) in NAMES.iter().enumerate() {
        let at_origin = fs::read(bench.root.join(name)).ok();
        let quarantined = fs::read(files.join(item.to_string())).ok();
        let found: Vec<_> = [at_origin, quarantined].into_iter().flatten().collect();
        assert_eq!(found, vec![name.as_bytes().to_vec()], "{name}");
    }
    let elements = listing.executions[0].elements.as_ref().unwrap();
    assert_eq!(elements.len(), 2);
    assert!(elements[0].state.can_restore());
    assert_eq!(elements[0].in_quarantine, files.join("0"));
}
