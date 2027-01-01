//! Arrêts réels pendant une purge : la vraie quarantaine et le vrai journal, dans un
//! dossier `tempfile` créé par chaque test, arrêtés après chaque étape, puis
//! réconciliés par la commande suivante.

use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use zaki_application::{
    EntryKind, Execution, FoundEntry, Inspected, Journal, LockedQuarantine, Outcome, PurgeReport,
    PurgeResult, PurgedItem, Quarantine, QuarantineStore, QuarantineUnavailable, RootCheck,
    prepare_purge, purge,
};
use zaki_domain::{Candidate, Failure, Record, Seen, Shown, TargetIdentity};
use zaki_infra::{
    ElementToDestroy, FsQuarantine, FsQuarantineStore, JournalFile, LockedFsQuarantine,
    StdFileSystem,
};

use zaki_application::Selector;

mod support;
use support::TestEnvironment;

/// Étapes de la purge de l'élément du milieu, dans l'ordre.
const STEPS: [&str; 7] = [
    "schema",
    "planned",
    "opened",
    "destroyed",
    "synced",
    "seen",
    "purged",
];

/// L'élément pendant la purge duquel tout s'arrête ; le précédent est déjà purgé
/// (sauf à l'étape « schema », avant toute purge).
const HALTED: u64 = 1;

/// Ce qui se passe une fois l'étape atteinte.
#[derive(Clone, Copy)]
enum Halt {
    /// La commande s'arrête net, sans rien écrire de plus.
    Panic,
    /// Le processus l'annonce et se bloque, jusqu'à être tué.
    Block,
    /// Rien ne s'arrête : un autre programme change le journal (son chemin).
    Journal(fn(&Path)),
}

/// La vraie quarantaine, arrêtée juste après `step`.
#[derive(Clone, Copy)]
struct Halting {
    step: &'static str,
    halt: Halt,
}

impl Halting {
    fn reached(self, step: &str) {
        if step != self.step {
            return;
        }
        match self.halt {
            // Sans message : l'arrêt est voulu.
            Halt::Panic => std::panic::resume_unwind(Box::new(())),
            Halt::Block => {
                println!("REACHED");
                let _ = io::stdin().read_line(&mut String::new());
            }
            // Fait par `HaltingStore::damage_journal`, qui connaît le dossier.
            Halt::Journal(_) => {}
        }
    }
}

struct HaltingLocked(LockedFsQuarantine, Halting);
struct HaltingJournal(JournalFile, Halting);
struct HaltingStore(FsQuarantineStore, Halting);

impl Quarantine for Halting {
    type Locked = HaltingLocked;
    fn volume(&self, dir: &Path) -> io::Result<u64> {
        FsQuarantine.volume(dir)
    }
    fn lock(&self, dir: &Path) -> Result<HaltingLocked, QuarantineUnavailable> {
        Ok(HaltingLocked(FsQuarantine.lock(dir)?, *self))
    }
    fn kind_of(&self, path: &Path) -> EntryKind {
        FsQuarantine.kind_of(path)
    }
}

type HaltingExecution = Execution<HaltingJournal, HaltingStore>;

impl HaltingLocked {
    fn wrap(&self, execution: Execution<JournalFile, FsQuarantineStore>) -> HaltingExecution {
        Execution {
            name: execution.name,
            journal: HaltingJournal(execution.journal, self.1),
            records: execution.records,
            store: HaltingStore(execution.store, self.1),
        }
    }
}

impl LockedQuarantine for HaltingLocked {
    type Store = HaltingStore;
    type Journal = HaltingJournal;
    fn executions(&self) -> io::Result<Vec<String>> {
        self.0.executions()
    }
    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>> {
        self.0.contents(name)
    }
    fn open(&self, name: &str) -> Result<HaltingExecution, zaki_domain::Detail> {
        self.0.open(name).map(|execution| self.wrap(execution))
    }
    fn create(&self) -> io::Result<HaltingExecution> {
        self.0.create().map(|execution| self.wrap(execution))
    }
    fn note_history(&self, name: &str, note: &zaki_domain::HistoryNote) -> std::io::Result<()> {
        self.0.note_history(name, note)
    }
    fn past_notes(&self, name: &str) -> Vec<Option<zaki_domain::HistoryNote>> {
        self.0.past_notes(name)
    }
}

impl Journal for HaltingJournal {
    fn still_on_disk(&self) -> io::Result<()> {
        self.0.still_on_disk()
    }
    fn append(&mut self, record: &Record) -> io::Result<()> {
        self.0.append(record)?;
        match record {
            Record::SchemaRaised => self.1.reached("schema"),
            Record::PurgePlanned { item: HALTED, .. } => self.1.reached("planned"),
            Record::Purged { item: HALTED } => self.1.reached("purged"),
            _ => {}
        }
        Ok(())
    }
}

impl HaltingStore {
    fn damage_journal(&self, step: &str) {
        if let Halt::Journal(damage) = self.1.halt
            && step == self.1.step
        {
            let element = self.0.path_in_quarantine(HALTED);
            damage(&element.ancestors().nth(2).unwrap().join("journal"));
        }
    }

    /// L'élément `HALTED` n'est plus là : l'étape le concerne.
    fn reached_once_gone(&self, step: &str) {
        let gone = |item| matches!(self.0.seen_in_quarantine(item), Ok(Seen::Nothing));
        if gone(HALTED) {
            self.1.reached(step);
        }
    }
}

/// Tout est délégué ; seules les étapes de la purge s'annoncent.
impl QuarantineStore for HaltingStore {
    type Target = <FsQuarantineStore as QuarantineStore>::Target;
    type Moved = <FsQuarantineStore as QuarantineStore>::Moved;
    type Destination = <FsQuarantineStore as QuarantineStore>::Destination;
    type Element<'a> = ElementToDestroy<'a>;

    fn volume(&self) -> u64 {
        self.0.volume()
    }
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<Self::Target, Outcome> {
        self.0.open_target(path, check)
    }
    fn reread(&self, target: &Self::Target) -> Result<Candidate, Outcome> {
        self.0.reread(target)
    }
    fn move_in(&self, target: Self::Target, item: u64) -> Result<Self::Moved, Outcome> {
        self.0.move_in(target, item)
    }
    fn seen_in_quarantine(&self, item: u64) -> io::Result<Seen> {
        let seen = self.0.seen_in_quarantine(item)?;
        self.reached_once_gone("seen");
        Ok(seen)
    }
    fn seen_at(&self, path: &Path) -> io::Result<Seen> {
        self.0.seen_at(path)
    }
    fn path_in_quarantine(&self, item: u64) -> PathBuf {
        self.0.path_in_quarantine(item)
    }
    fn move_back(&self, moved: Self::Moved) -> Result<(), Outcome> {
        self.0.move_back(moved)
    }
    fn sync_dirs(&self, moved: &Self::Moved) -> io::Result<()> {
        self.0.sync_dirs(moved)
    }
    fn open_destination(
        &self,
        origin: &Path,
        check: &RootCheck,
    ) -> (Vec<PathBuf>, Result<Self::Destination, Failure>) {
        self.0.open_destination(origin, check)
    }
    fn move_out(
        &self,
        item: u64,
        destination: Self::Destination,
    ) -> Result<(TargetIdentity, io::Result<()>), Failure> {
        self.0.move_out(item, destination)
    }
    fn inspect(&self, item: u64) -> io::Result<Inspected> {
        self.0.inspect(item)
    }
    fn open_for_purge(&self, shown: &Shown) -> Result<ElementToDestroy<'_>, Outcome> {
        let element = self.0.open_for_purge(shown)?;
        if shown.item == HALTED {
            self.1.reached("opened");
            self.damage_journal("opened");
        }
        Ok(element)
    }
    fn allocated(&self, element: &ElementToDestroy<'_>) -> Option<u64> {
        self.0.allocated(element)
    }
    fn purge_element(&self, element: ElementToDestroy<'_>) -> Result<(), Failure> {
        self.0.purge_element(element)?;
        if matches!(self.0.seen_in_quarantine(HALTED), Ok(Seen::Nothing)) {
            self.damage_journal("destroyed");
        }
        self.reached_once_gone("destroyed");
        Ok(())
    }
    fn sync_files(&self) -> io::Result<()> {
        self.0.sync_files()?;
        self.reached_once_gone("synced");
        Ok(())
    }
    fn still_in_place(&self) -> io::Result<()> {
        self.0.still_in_place()
    }
}

/// Trois fichiers mis en quarantaine par `clean`, et un témoin hors d'elle.
struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

const NAMES: [&str; 3] = ["a.tmp", "b.tmp", "c.tmp"];

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let env = TestEnvironment::new(&base);
    fs::create_dir(&env.root).unwrap();
    for name in NAMES {
        fs::write(env.root.join(name), name).unwrap();
    }
    let rules = zaki_application::builtin_rules().unwrap();
    let report = zaki_application::scan(&rules, &env, &StdFileSystem);
    let volume = zaki_application::quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = zaki_application::prepare(&report, volume).unwrap().plan;
    let _no_spawn = support::no_spawn();
    let now = std::time::SystemTime::now();
    let cleaned = zaki_application::clean(
        plan.unwrap().approve(),
        &rules,
        &env,
        &FsQuarantine,
        now,
        &mut |_, _| {},
    );
    assert!(!cleaned.unwrap().has_failure());
    // Un autre fichier au chemin d'origine : jamais touché par une purge.
    fs::write(env.root.join(NAMES[1]), "témoin").unwrap();
    Bench { _dir: dir, base }
}

fn run<Q: Quarantine>(base: &Path, quarantine: &Q) -> PurgeReport {
    let env = TestEnvironment::new(base);
    let mut prepared = prepare_purge("1", None, &env, quarantine).unwrap();
    let approved = prepared.plan.take().unwrap().approve();
    purge(prepared, approved, &mut |_, _| {})
}

fn run_only_halted(base: &Path, halting: &Halting) -> PurgeReport {
    let env = TestEnvironment::new(base);
    let only = [Selector::Item(HALTED)];
    let mut prepared = prepare_purge("1", Some(&only), &env, halting).unwrap();
    let approved = prepared.plan.take().unwrap().approve();
    purge(prepared, approved, &mut |_, _| {})
}

impl Bench {
    /// Contenu de chaque élément en quarantaine, `None` s'il n'y est plus.
    fn elements(&self) -> [Option<String>; 3] {
        let files = self.base.join("home/quarantine/1/files");
        [0, 1, 2].map(|item| fs::read_to_string(files.join(item.to_string())).ok())
    }

    /// Après un arrêt à `step` : ce qui doit rester, et ce que la commande suivante
    /// ajoute au journal, sans qu'un fichier ne bouge ; puis une nouvelle purge finit.
    fn assert_reconciled_after(&self, step: &str) {
        let at = STEPS.iter().position(|s| *s == step).unwrap();
        let kept = |item: usize, there: bool| there.then(|| NAMES[item].to_owned());
        let expected = [kept(0, at == 0), kept(1, at < 3), kept(2, true)];
        assert_eq!(self.elements(), expected, "{step}");

        let _no_spawn = support::no_spawn();
        let env = TestEnvironment::new(&self.base);
        let listing = zaki_application::list(&env, &FsQuarantine).unwrap();
        let added: Vec<Record> = listing.reconciled[0]
            .outcome
            .as_ref()
            .unwrap()
            .iter()
            .map(|item| item.record.clone())
            .collect();
        let issue = match at {
            0 | 6 => vec![],
            1 | 2 => vec![Record::PurgeNotExecuted { item: HALTED }],
            _ => vec![Record::PurgeFoundGone { item: HALTED }],
        };
        assert_eq!(added, issue, "{step}");
        assert!(!listing.has_failure(), "{step} : code 0");
        assert_eq!(self.elements(), expected, "{step} : aucun fichier ne bouge");
        assert_eq!(
            fs::read_to_string(env.root.join(NAMES[1])).unwrap(),
            "témoin"
        );

        // Jamais reprise d'elle-même : il faut préparer et approuver de nouveau.
        let report = run(&self.base, &FsQuarantine);
        let left = expected.iter().flatten().count();
        assert_eq!(report.items.len(), left, "{step}");
        assert!(!report.has_failure(), "{step} : {report:?}");
        assert_eq!(self.elements(), [None, None, None], "{step}");
    }
}

#[test]
fn halt_at_each_purge_step_then_reconcile() {
    for step in STEPS {
        let bench = bench();
        let halting = Halting {
            step,
            halt: Halt::Panic,
        };
        let no_spawn = support::no_spawn();
        let halted = std::panic::catch_unwind(|| run(&bench.base, &halting));
        drop(no_spawn);
        assert!(halted.is_err(), "{step} jamais atteinte");
        bench.assert_reconciled_after(step);
    }
}

/// Le journal du disque n'est plus celui qui est ouvert, ou a été raccourci, pendant
/// la question : la trace serait perdue, donc rien n'est détruit, code 3.
#[test]
fn journal_changed_during_question_destroys_nothing() {
    type Change = fn(&Path);
    let changes: [(&str, Change); 5] = [
        ("rallongé", |journal| {
            let mut options = fs::File::options();
            let mut file = options.append(true).open(journal).unwrap();
            io::Write::write_all(&mut file, b"autre").unwrap();
        }),
        ("effacé", |journal| fs::remove_file(journal).unwrap()),
        ("déplacé", |journal| {
            fs::rename(journal, journal.with_extension("old")).unwrap();
        }),
        ("remplacé par sa copie", |journal| {
            let old = journal.with_extension("old");
            fs::rename(journal, &old).unwrap();
            fs::copy(&old, journal).unwrap();
        }),
        ("vidé", |journal| fs::write(journal, "").unwrap()),
    ];
    for (name, change) in changes {
        let bench = bench();
        let _no_spawn = support::no_spawn();
        let env = TestEnvironment::new(&bench.base);
        let mut prepared = prepare_purge("1", None, &env, &FsQuarantine).unwrap();
        let approved = prepared.plan.take().unwrap().approve();
        change(&bench.base.join("home/quarantine/1/journal"));
        let report = purge(prepared, approved, &mut |_, _| {});
        assert_eq!(
            bench.elements(),
            NAMES.map(|n| Some(n.to_owned())),
            "{name}"
        );
        assert!(report.stopped.is_some() && report.has_failure(), "{name}");
        let result = |item: &PurgedItem| item.result.clone();
        let results: Vec<_> = report.items.iter().map(result).collect();
        assert_eq!(results, vec![PurgeResult::NotStarted; 3], "{name}");
    }
}

fn erase(journal: &Path) {
    fs::remove_file(journal).unwrap();
}

/// Le journal change une fois le deuxième élément ouvert, puis, dans un autre essai,
/// une fois qu'il est détruit : tout s'arrête là, code 3, sans autre destruction.
fn journal_damage_stops_the_purge(damage: fn(&Path)) {
    for (step, left) in [("opened", 1), ("destroyed", 2)] {
        let bench = bench();
        let _no_spawn = support::no_spawn();
        let halt = Halt::Journal(damage);
        let report = run(&bench.base, &Halting { step, halt });
        let kept = |item: usize| (item >= left).then(|| NAMES[item].to_owned());
        assert_eq!(bench.elements(), [0, 1, 2].map(kept), "{step}");
        assert!(report.stopped.is_some() && report.has_failure(), "{step}");
        assert_eq!(report.items[2].result, PurgeResult::NotStarted, "{step}");
    }
    // Après la dernière destruction, plus aucun élément ne referait le contrôle.
    let bench = bench();
    let _no_spawn = support::no_spawn();
    let halting = Halting {
        step: "destroyed",
        halt: Halt::Journal(damage),
    };
    let report = run_only_halted(&bench.base, &halting);
    assert_eq!(bench.elements()[HALTED as usize], None);
    assert!(report.stopped.is_some() && report.has_failure(), "dernier");
}

#[test]
fn erased_journal_stops_the_purge() {
    journal_damage_stops_the_purge(erase);
}

#[test]
fn moved_journal_stops_the_purge() {
    journal_damage_stops_the_purge(|journal| {
        fs::rename(journal, journal.with_extension("old")).unwrap();
    });
}

/// Par sa propre copie : même contenu, même longueur, autre fichier.
#[test]
fn replaced_journal_stops_the_purge() {
    journal_damage_stops_the_purge(|journal| {
        let old = journal.with_extension("old");
        fs::rename(journal, &old).unwrap();
        fs::copy(&old, journal).unwrap();
    });
}

fn resize(journal: &Path, by: i64) {
    let file = fs::File::options().write(true).open(journal).unwrap();
    let length = file.metadata().unwrap().len();
    file.set_len(length.checked_add_signed(by).unwrap())
        .unwrap();
}

#[test]
fn shortened_journal_stops_the_purge() {
    journal_damage_stops_the_purge(|journal| resize(journal, -1));
}

#[test]
fn lengthened_journal_stops_the_purge() {
    journal_damage_stops_the_purge(|journal| resize(journal, 1));
}

/// Un second nom pour le journal : il n'est plus seul à son contenu.
#[test]
fn linked_journal_stops_the_purge() {
    journal_damage_stops_the_purge(|journal| {
        fs::hard_link(journal, journal.with_extension("old")).unwrap();
    });
}

/// Déplacé, et retrouvé par un lien à son nom : même fichier, même longueur, mais le nom
/// peut être mené ailleurs à tout moment.
#[test]
fn journal_behind_link_stops_the_purge() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as symlink;
    let dir = tempfile::tempdir().unwrap();
    if let Err(error) = symlink(dir.path().join("cible"), dir.path().join("lien")) {
        // ERROR_PRIVILEGE_NOT_HELD : poste sans mode développeur. La CI a le droit.
        assert!(
            error.raw_os_error() == Some(1314) && std::env::var_os("CI").is_none(),
            "{error}"
        );
        eprintln!("ignoré : création de lien symbolique non permise sur ce poste");
        return;
    }
    journal_damage_stops_the_purge(|journal| {
        let old = journal.with_extension("old");
        fs::rename(journal, &old).unwrap();
        symlink(&old, journal).unwrap();
    });
}

/// « Suppression en attente » : effacé à la manière classique alors que Zaki le tient
/// encore ouvert. Son nom reste, mais Windows refuse toute ouverture.
#[cfg(windows)]
#[test]
fn delete_pending_journal_stops_the_purge() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::ERROR_ACCESS_DENIED;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_READ_ATTRIBUTES,
    };
    journal_damage_stops_the_purge(|journal| {
        let mut options = fs::File::options();
        options
            .access_mode(DELETE | FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
        drop(options.open(journal).unwrap());
        // L'état est bien celui-là : ni effacé, ni encore ouvrable.
        let error = fs::File::open(journal).unwrap_err();
        assert_eq!(
            error.raw_os_error(),
            i32::try_from(ERROR_ACCESS_DENIED).ok()
        );
        let mut names = fs::read_dir(journal.parent().unwrap()).unwrap();
        assert!(names.any(|entry| entry.unwrap().path() == journal));
    });
}

/// Vérifié avant chaque destruction, pas seulement la première : effacé une fois le
/// deuxième élément ouvert, seul le premier est détruit.
#[test]
fn journal_lost_between_two_destructions_stops_everything() {
    let bench = bench();
    let _no_spawn = support::no_spawn();
    let halting = Halting {
        step: "opened",
        halt: Halt::Journal(erase),
    };
    let report = run(&bench.base, &halting);
    let kept = |item: usize| Some(NAMES[item].to_owned());
    assert_eq!(bench.elements(), [None, kept(1), kept(2)]);
    assert!(report.stopped.is_some() && report.has_failure());
}

/// Une purge interrompue n'est reprise par aucune commande : ni par la suivante, ni par
/// une restauration, qui rend ce qui reste.
#[test]
fn purge_is_never_resumed() {
    let bench = bench();
    let halting = Halting {
        step: "planned",
        halt: Halt::Panic,
    };
    let _no_spawn = support::no_spawn();
    assert!(std::panic::catch_unwind(|| run(&bench.base, &halting)).is_err());
    let left = bench.elements();
    assert_eq!(left.iter().flatten().count(), 2);
    let env = TestEnvironment::new(&bench.base);
    for _ in 0..2 {
        zaki_application::list(&env, &FsQuarantine).unwrap();
        assert_eq!(bench.elements(), left);
    }
    fs::rename(env.root.join(NAMES[1]), bench.base.join("aside")).unwrap();
    let restored = zaki_application::restore(
        "1",
        Some(&[1, 2].map(Selector::Item)),
        &env,
        &FsQuarantine,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(!restored.has_failure(), "{restored:?}");
    for name in &NAMES[1..] {
        assert_eq!(fs::read_to_string(env.root.join(name)).unwrap(), *name);
    }
}

/// Sonde : purge la quarantaine de `ZAKI_TEST_BENCH`, préparée par le parent dans son
/// dossier temporaire, et se bloque après l'étape `ZAKI_TEST_STEP`.
#[test]
#[ignore = "sonde lancée par killed_process_during_purge_then_reconcile"]
fn purge_until_killed() {
    let (Some(base), Ok(step)) = (
        std::env::var_os("ZAKI_TEST_BENCH"),
        std::env::var("ZAKI_TEST_STEP"),
    ) else {
        return;
    };
    let step = STEPS.into_iter().find(|s| *s == step).unwrap();
    let halt = Halt::Block;
    run(Path::new(&base), &Halting { step, halt });
}

/// Lance une sonde de ce fichier dans un autre processus, et la tue une fois bloquée.
fn kill_once_reached(probe: &str, bench: &Bench, step: &str) {
    let spawning = support::no_spawn();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([probe, "--exact", "--ignored", "--nocapture"])
        .env("ZAKI_TEST_BENCH", &bench.base)
        .env("ZAKI_TEST_STEP", step)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(spawning);
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("REACHED") {
        line.clear();
        let read = output.read_line(&mut line).unwrap();
        assert_ne!(read, 0, "le fils s'est arrêté avant {step}");
    }
    child.kill().unwrap();
    child.wait().unwrap();
}

/// Le processus qui purge est tué juste avant, puis juste après la destruction : seul
/// l'élément prévu peut manquer, les autres sont intacts.
#[test]
fn killed_process_during_purge_then_reconcile() {
    for step in ["opened", "destroyed"] {
        let bench = bench();
        kill_once_reached("purge_until_killed", &bench, step);
        bench.assert_reconciled_after(step);

        // L'historique garde la date du début, et n'invente ni nombre ni place. La purge
        // suivante, elle, est notée en entier.
        let env = TestEnvironment::new(&bench.base);
        let (_, pasts) = zaki_application::history(&env, &FsQuarantine).unwrap();
        let [killed, next] = pasts[0].operations[..] else {
            panic!("{step} : {pasts:?}");
        };
        let interrupted = zaki_domain::PastOutcome::Unfinished { interrupted: true };
        assert_eq!(killed.outcome, interrupted, "{step}");
        assert!(killed.at.is_some() && next.at >= killed.at, "{step}");
        let gone = if step == "destroyed" { 2 } else { 1 };
        assert_eq!(pasts[0].undated_deleted, gone, "{step}");
        let zaki_domain::PastOutcome::Done { files, space } = next.outcome else {
            panic!("{step} : {next:?}");
        };
        assert_eq!((files, space.is_some()), (3 - gone, true), "{step}");
        assert_eq!(pasts[0].freed().unmeasured, gone, "{step}");
    }
}

/// Sonde : remet en place le premier puis le dernier fichier, et se bloque entre les deux.
#[test]
#[ignore = "sonde lancée par killed_process_during_restore_keeps_its_date"]
fn restore_until_killed() {
    let Some(base) = std::env::var_os("ZAKI_TEST_BENCH") else {
        return;
    };
    let env = TestEnvironment::new(Path::new(&base));
    let items = [Selector::Item(0), Selector::Item(2)];
    let last = env.root.join(NAMES[2]);
    let first = env.root.join(NAMES[0]);
    let mut block = |_, _| {
        if first.exists() && !last.exists() {
            println!("REACHED");
            loop {
                std::thread::park();
            }
        }
    };
    zaki_application::restore("1", Some(&items), &env, &FsQuarantine, &mut block).unwrap();
}

/// Le processus qui remet en place est tué : la date du début reste, rien n'est inventé,
/// et la remise suivante reprend et est notée en entier.
#[test]
fn killed_process_during_restore_keeps_its_date() {
    let bench = bench();
    kill_once_reached("restore_until_killed", &bench, "");
    let env = TestEnvironment::new(&bench.base);
    let last = [Selector::Item(2)];
    let report =
        zaki_application::restore("1", Some(&last), &env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert!(!report.has_failure(), "{report:?}");
    for name in [NAMES[0], NAMES[2]] {
        assert_eq!(fs::read_to_string(env.root.join(name)).unwrap(), name);
    }

    let (_, pasts) = zaki_application::history(&env, &FsQuarantine).unwrap();
    let [killed, next] = pasts[0].operations[..] else {
        panic!("{pasts:?}");
    };
    let interrupted = zaki_domain::PastOutcome::Unfinished { interrupted: true };
    assert_eq!(killed.operation, zaki_domain::Operation::Restoration);
    assert_eq!(killed.outcome, interrupted);
    assert!(killed.at.is_some() && next.at >= killed.at);
    let done = zaki_domain::PastOutcome::Done {
        files: 1,
        space: None,
    };
    assert_eq!(next.outcome, done);
    assert_eq!(pasts[0].undated_restored, 1);
}
