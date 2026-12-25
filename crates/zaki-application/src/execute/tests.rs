//! Adaptateurs en mémoire : un disque fait d'identités, un journal en mémoire, et
//! un registre commun des appels, dans l'ordre.

use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use zaki_domain::{
    Candidate, CleaningPlan, InvalidProtectedPath, Platform, ProposedAction, ProtectedPaths,
    RiskLevel, RootVar, RuleId, Shown, TargetIdentity,
};

use crate::QuarantineRefused;
use crate::ports::Inspected;
use crate::scan::ScanIssue;

pub(crate) const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub(crate) fn abs(path: &str) -> PathBuf {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\")).into()
    } else {
        path.into()
    }
}

pub(crate) fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000)
}

pub(crate) fn rule(version: u32, min_age: Duration) -> Rule {
    Rule {
        id: RuleId("temp.user".into()),
        version,
        platforms: vec![Platform::Linux],
        root: RootVar::UserTemp,
        min_age,
        risk: RiskLevel::Low,
        action: ProposedAction::Quarantine,
        explanation: "Fichiers temporaires.".into(),
        used_by: Vec::new(),
    }
}

pub(crate) fn identity(file: u128) -> TargetIdentity {
    TargetIdentity {
        volume: 1,
        file,
        size: 100 + file as u64,
        modified: now() - 30 * DAY,
    }
}

pub(crate) fn header() -> Header {
    Header {
        execution: "1".into(),
        scanned_at: now(),
        approved_at: now(),
        schema: zaki_domain::JOURNAL_SCHEMA,
    }
}

pub(crate) struct FakeEnv {
    pub(crate) now: SystemTime,
}

impl crate::Processes for FakeEnv {
    fn names(&self) -> std::io::Result<Vec<String>> {
        Ok(Vec::new())
    }
}

impl Environment for FakeEnv {
    fn platform(&self) -> Platform {
        Platform::Linux
    }
    fn resolve(&self, _var: RootVar) -> Result<PathBuf, ScanIssue> {
        Ok(abs("/tmp"))
    }
    fn allowed_roots(&self, _var: RootVar) -> Vec<PathBuf> {
        vec![abs("/tmp")]
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        self.allowed_roots(var)
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        ProtectedPaths::new(vec![abs("/")], vec![abs("/home/z/Documents")])
    }
    fn now(&self) -> SystemTime {
        self.now
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(abs("/home/z/.local/share/zaki-cleaner/quarantine"))
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(abs("/home/z"))
    }
}

pub(crate) type Log = Rc<RefCell<Vec<String>>>;

/// Ce que l'adaptateur fait à la cible entre la vérification et le déplacement.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Twist {
    None,
    /// La cible disparaît.
    Vanish,
    /// Un autre fichier prend sa place.
    Replace,
    /// Un autre fichier prend sa place, puis un troisième reprend l'origine.
    ReplaceAndRetake,
    /// Le numéro est déjà pris en quarantaine.
    Occupy,
    /// Un dossier prend sa place et part en quarantaine, puis un fichier reprend l'origine.
    SubstituteAndRetake,
}

/// Disque en mémoire : chemins d'origine et numéros en quarantaine.
#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub(crate) struct Disk {
    pub(crate) origin: BTreeMap<PathBuf, TargetIdentity>,
    pub(crate) quarantine: BTreeMap<u64, TargetIdentity>,
    /// Numéros portés par autre chose qu'un fichier (dossier, lien).
    pub(crate) substitutes: std::collections::BTreeSet<u64>,
    /// Dossiers absents sous la racine, à recréer pour une restauration.
    pub(crate) missing_dirs: std::collections::BTreeSet<PathBuf>,
    /// Liens à la place d'un dossier sous la racine.
    pub(crate) link_dirs: std::collections::BTreeSet<PathBuf>,
    /// Liens physiques d'un élément en quarantaine, s'il en a d'autres que lui.
    pub(crate) links: BTreeMap<u64, u64>,
}

/// Ce qui tourne mal pendant une purge, à l'élément donné.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PurgeFault {
    None,
    /// Le système refuse de le détruire.
    Refused(u64),
    /// Le système dit l'avoir détruit, il est encore là.
    StillVisible(u64),
    /// Le système dit avoir échoué, mais il n'est plus là.
    RefusedButGone(u64),
    /// Le disque ne se lit pas à l'affichage.
    Unreadable(u64),
    /// Les dossiers sont déplacés avant son ouverture.
    MovedBefore(u64),
    /// Les dossiers sont déplacés après sa destruction.
    MovedAfter(u64),
}

/// Place sur le disque simulée d'un élément.
pub(crate) fn allocated(identity: &TargetIdentity) -> u64 {
    identity.size * 10
}

pub(crate) struct FakeStore {
    pub(crate) disk: Rc<RefCell<Disk>>,
    log: Log,
    volume: u64,
    twist: Cell<Twist>,
    /// Étape après laquelle le processus « s'arrête » (panique).
    pub(crate) halt_after: Option<&'static str>,
    pub(crate) sync_fails: bool,
    /// Chemins que le chemin réel révèle protégés (jonction, forme Unicode…).
    really_protected: Vec<PathBuf>,
    /// Origines qu'un programme tient ouvertes : elles ne peuvent pas être déplacées.
    pub(crate) locked: Vec<PathBuf>,
    /// Les origines ne se lisent pas.
    pub(crate) unreadable_origins: bool,
    /// La quarantaine ne se lit pas (antivirus, droits).
    unreadable: Cell<bool>,
    pub(crate) purge_fault: PurgeFault,
    moved: Cell<bool>,
}

impl FakeStore {
    pub(crate) fn new(log: &Log, files: &[(&str, u128)]) -> Self {
        let origin = files
            .iter()
            .map(|(path, file)| (abs(path), identity(*file)))
            .collect();
        Self {
            disk: Rc::new(RefCell::new(Disk {
                origin,
                ..Disk::default()
            })),
            log: log.clone(),
            volume: 1,
            twist: Cell::new(Twist::None),
            halt_after: None,
            sync_fails: false,
            really_protected: Vec::new(),
            locked: Vec::new(),
            unreadable_origins: false,
            unreadable: Cell::new(false),
            purge_fault: PurgeFault::None,
            moved: Cell::new(false),
        }
    }

    fn step(&self, name: &'static str, detail: impl std::fmt::Display) {
        self.log.borrow_mut().push(format!("{name} {detail}"));
        if self.halt_after == Some(name) {
            panic!("arrêt simulé après {name}");
        }
    }
}

impl QuarantineStore for FakeStore {
    type Target = PathBuf;
    type Moved = (u64, PathBuf);

    fn volume(&self) -> u64 {
        self.volume
    }
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<PathBuf, Outcome> {
        if !check.protected.allows_target(path) || self.really_protected.iter().any(|p| p == path) {
            return Err(Outcome::Ignored(IgnoreReason::Protected));
        }
        if !self.disk.borrow().origin.contains_key(path) {
            return Err(Outcome::Ignored(IgnoreReason::Vanished));
        }
        if self.locked.iter().any(|locked| locked == path) {
            return Err(Outcome::Failed(Failure::Locked));
        }
        self.step("open", path.display());
        Ok(path.to_path_buf())
    }
    fn reread(&self, target: &PathBuf) -> Result<Candidate, Outcome> {
        let identity = self.disk.borrow().origin[target].clone();
        self.step("reread", target.display());
        Ok(Candidate {
            path: target.clone(),
            changed: identity.modified,
            identity,
            link_count: Some(1),
            allocated: Some(10),
            owned_by_user: true,
        })
    }
    fn move_in(&self, target: PathBuf, item: u64) -> Result<(u64, PathBuf), Outcome> {
        let mut disk = self.disk.borrow_mut();
        match self.twist.get() {
            Twist::None | Twist::Occupy | Twist::SubstituteAndRetake => {}
            Twist::Vanish => {
                disk.origin.remove(&target);
            }
            Twist::Replace | Twist::ReplaceAndRetake => {
                disk.origin.insert(target.clone(), identity(900));
            }
        }
        if self.twist.get() == Twist::SubstituteAndRetake {
            disk.origin.remove(&target);
            disk.substitutes.insert(item);
            disk.origin.insert(target.clone(), identity(901));
            drop(disk);
            self.step("move_in", item);
            return Ok((item, target));
        }
        if self.twist.get() == Twist::Occupy {
            disk.quarantine.insert(item, identity(800));
            return Err(Outcome::Failed(Failure::Occupied));
        }
        let Some(moving) = disk.origin.remove(&target) else {
            return Err(Outcome::Ignored(IgnoreReason::Vanished));
        };
        if moving.volume != self.volume {
            disk.origin.insert(target, moving);
            return Err(Outcome::Failed(Failure::OtherVolume));
        }
        disk.quarantine.insert(item, moving);
        if self.twist.get() == Twist::ReplaceAndRetake {
            disk.origin.insert(target.clone(), identity(901));
        }
        drop(disk);
        self.step("move_in", item);
        Ok((item, target))
    }
    fn sync_dirs(&self, moved: &(u64, PathBuf)) -> io::Result<()> {
        self.step("sync_dirs", moved.0);
        if self.sync_fails {
            return Err(io::Error::other("synchronisation impossible"));
        }
        Ok(())
    }
    fn seen_in_quarantine(&self, item: u64) -> io::Result<Seen> {
        if self.unreadable.get() {
            return Err(io::Error::other("lecture refusée"));
        }
        self.still_in_place()?;
        let disk = self.disk.borrow();
        let seen = match disk.quarantine.get(&item) {
            Some(identity) => Seen::File(identity.clone()),
            None if disk.substitutes.contains(&item) => Seen::NotAFile,
            None => Seen::Nothing,
        };
        drop(disk);
        self.step("identity", item);
        Ok(seen)
    }
    fn seen_at(&self, path: &Path) -> io::Result<Seen> {
        if self.unreadable_origins {
            return Err(io::Error::other("lecture refusée"));
        }
        Ok(self
            .disk
            .borrow()
            .origin
            .get(path)
            .map_or(Seen::Nothing, |identity| Seen::File(identity.clone())))
    }
    fn path_in_quarantine(&self, item: u64) -> PathBuf {
        abs(&format!("/q/1/files/{item}"))
    }
    type Destination = PathBuf;

    fn open_destination(
        &self,
        origin: &Path,
        check: &RootCheck,
    ) -> (Vec<PathBuf>, Result<PathBuf, Failure>) {
        let mut disk = self.disk.borrow_mut();
        let parent = origin.parent().unwrap();
        let mut under_root: Vec<&Path> = parent
            .ancestors()
            .filter(|dir| dir.starts_with(&check.root) && *dir != check.root)
            .collect();
        under_root.reverse();
        let mut created = Vec::new();
        for dir in under_root {
            if disk.link_dirs.contains(dir) {
                return (
                    created,
                    Err(Failure::Io("lien à la place d'un dossier".into())),
                );
            }
            if disk.missing_dirs.remove(dir) {
                created.push(dir.to_path_buf());
            }
        }
        drop(disk);
        self.step("open_destination", origin.display());
        (created, Ok(origin.to_path_buf()))
    }
    fn move_out(
        &self,
        item: u64,
        destination: PathBuf,
    ) -> Result<(TargetIdentity, io::Result<()>), Failure> {
        let mut disk = self.disk.borrow_mut();
        if disk.substitutes.contains(&item) {
            return Err(Failure::Io("pas un fichier ordinaire".into()));
        }
        let identity = disk.quarantine[&item].clone();
        if disk.origin.contains_key(&destination) {
            return Err(Failure::Occupied);
        }
        disk.quarantine.remove(&item);
        disk.origin.insert(destination, identity.clone());
        drop(disk);
        self.step("move_out", item);
        let synced = if self.sync_fails {
            Err(io::Error::other("synchronisation impossible"))
        } else {
            Ok(())
        };
        Ok((identity, synced))
    }
    fn move_back(&self, (item, origin): (u64, PathBuf)) -> Result<(), Outcome> {
        let mut disk = self.disk.borrow_mut();
        if disk.origin.contains_key(&origin) {
            return Err(Outcome::Failed(Failure::Occupied));
        }
        let moving = disk.quarantine.remove(&item).unwrap();
        disk.origin.insert(origin, moving);
        drop(disk);
        self.step("move_back", item);
        Ok(())
    }

    fn inspect(&self, item: u64) -> io::Result<Inspected> {
        self.log.borrow_mut().push(format!("inspect {item}"));
        if self.purge_fault == PurgeFault::Unreadable(item) {
            return Err(io::Error::other("lecture refusée"));
        }
        let disk = self.disk.borrow();
        Ok(match disk.quarantine.get(&item) {
            Some(identity) => Inspected::File {
                identity: identity.clone(),
                links: disk.links.get(&item).copied().unwrap_or(1),
                allocated: Some(allocated(identity)),
            },
            None if disk.substitutes.contains(&item) => Inspected::NotAFile,
            None => Inspected::Nothing,
        })
    }
    type Element<'a> = Shown;

    fn open_for_purge(&self, shown: &Shown) -> Result<Shown, Outcome> {
        if self.purge_fault == PurgeFault::MovedBefore(shown.item) {
            self.moved.set(true);
        }
        self.still_in_place()
            .map_err(|error| Outcome::Failed(Failure::Io(error.to_string())))?;
        let disk = self.disk.borrow();
        let links = disk.links.get(&shown.item).copied().unwrap_or(1);
        let same = disk.quarantine.get(&shown.item) == Some(&shown.identity);
        let vanished =
            !disk.quarantine.contains_key(&shown.item) && !disk.substitutes.contains(&shown.item);
        drop(disk);
        if vanished {
            return Err(Outcome::Ignored(IgnoreReason::Vanished));
        }
        if !same || links != shown.links {
            return Err(Outcome::Ignored(IgnoreReason::Changed));
        }
        self.step("open_for_purge", shown.item);
        Ok(shown.clone())
    }
    fn allocated(&self, element: &Shown) -> Option<u64> {
        Some(allocated(&element.identity))
    }
    fn purge_element(&self, element: Shown) -> Result<(), Failure> {
        let item = element.item;
        if self.purge_fault == PurgeFault::Refused(item) {
            return Err(Failure::PermissionDenied);
        }
        if self.purge_fault != PurgeFault::StillVisible(item) {
            self.disk.borrow_mut().quarantine.remove(&item);
        }
        if self.purge_fault == PurgeFault::MovedAfter(item) {
            self.moved.set(true);
        }
        self.step("purge_element", item);
        if self.purge_fault == PurgeFault::RefusedButGone(item) {
            return Err(Failure::PermissionDenied);
        }
        Ok(())
    }
    fn sync_files(&self) -> io::Result<()> {
        self.step("sync_files", "");
        if self.sync_fails {
            return Err(io::Error::other("synchronisation impossible"));
        }
        Ok(())
    }
    fn still_in_place(&self) -> io::Result<()> {
        if self.moved.get() {
            return Err(io::Error::other("dossier déplacé"));
        }
        Ok(())
    }
}

/// Journal en mémoire ; l'ajout numéro `fail_at` (à partir de 0) et les suivants échouent.
pub(crate) struct FakeJournal {
    pub(crate) records: Vec<Record>,
    /// Le fichier « sur disque » : chaque ajout réussi y est recopié.
    pub(crate) disk: Rc<RefCell<Vec<Record>>>,
    log: Log,
    pub(crate) fail_at: Option<usize>,
    /// Le processus « s'arrête » (panique) après l'ajout de cet enregistrement.
    pub(crate) halt_after: Option<&'static str>,
    /// De même, dès que le journal a ce nombre d'enregistrements.
    pub(crate) halt_at: Option<usize>,
    /// Le journal n'est plus sur le disque.
    pub(crate) lost: bool,
}

impl FakeJournal {
    pub(crate) fn new(log: &Log) -> Self {
        Self {
            records: Vec::new(),
            disk: Rc::default(),
            log: log.clone(),
            fail_at: None,
            halt_after: None,
            halt_at: None,
            lost: false,
        }
    }
}

impl Journal for FakeJournal {
    fn still_on_disk(&self) -> io::Result<()> {
        self.log.borrow_mut().push("journal checked".into());
        if self.lost {
            return Err(io::Error::other("journal perdu"));
        }
        Ok(())
    }

    fn append(&mut self, record: &Record) -> io::Result<()> {
        let attempt = self.records.len();
        if self.fail_at.is_some_and(|fail_at| attempt >= fail_at) {
            self.log.borrow_mut().push("append failed".into());
            return Err(io::Error::other("disque plein"));
        }
        self.records.push(record.clone());
        self.disk.borrow_mut().push(record.clone());
        let name = format!("{record:?}");
        let name = name.split([' ', '(']).next().unwrap_or_default().to_owned();
        self.log.borrow_mut().push(format!("append+sync {name}"));
        if self.halt_after == Some(name.as_str()) || self.halt_at == Some(self.records.len()) {
            panic!("arrêt simulé après {name}");
        }
        Ok(())
    }
}

pub(crate) fn finding(path: &str, file: u128) -> Finding {
    Finding {
        rule_id: RuleId("temp.user".into()),
        rule_version: 1,
        path: abs(path),
        identity: identity(file),
        link_count: Some(1),
        allocated: Some(10),
        risk: RiskLevel::Low,
        action: ProposedAction::Quarantine,
        explanation: "Fichiers temporaires.".into(),
    }
}

pub(crate) fn plan(findings: Vec<Finding>) -> ApprovedPlan {
    CleaningPlan::new(findings).unwrap().approve()
}

pub(crate) const FILES: [(&str, u128); 3] =
    [("/tmp/a.tmp", 1), ("/tmp/b.tmp", 2), ("/tmp/c.tmp", 3)];

pub(crate) fn three() -> Vec<Finding> {
    FILES
        .iter()
        .map(|(path, file)| finding(path, *file))
        .collect()
}

fn run(store: &FakeStore, journal: &mut FakeJournal, findings: Vec<Finding>) -> ExecutionReport {
    let env = FakeEnv { now: now() };
    execute(
        plan(findings),
        &[rule(1, 7 * DAY)],
        &env,
        store,
        journal,
        header(),
        &mut |_, _| {},
    )
}

pub(crate) fn results(report: &ExecutionReport) -> Vec<ItemResult> {
    report
        .items
        .iter()
        .map(|(_, result)| result.clone())
        .collect()
}

#[test]
fn moves_every_item_and_finishes() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES);
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, three());
    assert_eq!(results(&report), vec![ItemResult::Done; 3]);
    assert!(!report.has_failure());
    assert_eq!(store.disk.borrow().quarantine.len(), 3);
    assert_eq!(journal.records.last(), Some(&Record::Finished));
    assert!(element_states(&journal.records).is_ok());
}

#[test]
fn planned_is_synced_before_move() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES[..1]);
    let mut journal = FakeJournal::new(&log);
    run(&store, &mut journal, three()[..1].to_vec());
    let a = abs("/tmp/a.tmp").display().to_string();
    assert_eq!(
        *log.borrow(),
        vec![
            "append+sync Header".to_owned(),
            "append+sync Planned".to_owned(),
            format!("open {a}"),
            format!("reread {a}"),
            "move_in 0".to_owned(),
            "sync_dirs 0".to_owned(),
            "identity 0".to_owned(),
            "append+sync Done".to_owned(),
            "append+sync Finished".to_owned(),
        ]
    );
}

#[test]
fn journal_failure_stops_everything() {
    // Ajouts : en-tête (0), puis pour chaque élément `Planned` et issue, puis `Finished`.
    for fail_at in 0..=7 {
        let log = Log::default();
        let store = FakeStore::new(&log, &FILES);
        let mut journal = FakeJournal::new(&log);
        journal.fail_at = Some(fail_at);
        let report = run(&store, &mut journal, three());
        assert!(report.has_failure(), "{fail_at}");
        assert!(report.stopped.is_some(), "{fail_at}");
        let log = log.borrow();
        let failed = log.iter().position(|line| line == "append failed").unwrap();
        assert!(
            !log[failed..].iter().any(|line| line.starts_with("move")),
            "déplacement après l'échec du journal ({fail_at}) : {log:?}"
        );
        // Tout élément sans `Planned` écrit n'a pas bougé.
        let moved = store.disk.borrow().quarantine.len();
        let planned = journal
            .records
            .iter()
            .filter(|record| matches!(record, Record::Planned(_)))
            .count();
        assert!(moved <= planned, "{fail_at}");
        assert_eq!(report.items.len(), 3, "{fail_at}");
    }
}

/// Dossiers non synchronisés : le déplacement n'est peut-être pas durable. Pas
/// de `Done` : l'élément reste prévu, tout s'arrête, la réconciliation tranche.
#[test]
fn sync_failure_leaves_item_planned_and_stops() {
    let log = Log::default();
    let mut store = FakeStore::new(&log, &FILES);
    store.sync_fails = true;
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, three());
    assert_eq!(
        results(&report),
        vec![
            ItemResult::Undecided,
            ItemResult::NotStarted,
            ItemResult::NotStarted
        ]
    );
    assert!(report.has_failure());
    assert_eq!(report.quarantined_bytes, 0);
    assert_eq!(store.disk.borrow().quarantine.len(), 1);
    assert!(matches!(journal.records.last(), Some(Record::Planned(_))));
    let added = reconcile_all(&store, &journal.records, &mut FakeJournal::new(&log)).unwrap();
    assert_eq!(added, vec![Record::Done { item: 0 }, Record::Finished]);
}

#[test]
fn halt_at_each_step_then_reconcile() {
    // (étape d'arrêt, enregistrement attendu de la réconciliation pour l'élément 0)
    let cases: [(&str, Record); 7] = [
        ("planned", Record::NotExecuted { item: 0 }),
        ("open", Record::NotExecuted { item: 0 }),
        ("reread", Record::NotExecuted { item: 0 }),
        ("move_in", Record::Done { item: 0 }),
        ("sync_dirs", Record::Done { item: 0 }),
        ("identity", Record::Done { item: 0 }),
        ("outcome", Record::Finished),
    ];
    for (step, expected) in cases {
        let log = Log::default();
        let mut store = FakeStore::new(&log, &FILES[..1]);
        let mut journal = FakeJournal::new(&log);
        match step {
            "planned" => journal.halt_after = Some("Planned"),
            // L'issue est écrite, puis l'arrêt survient avant `Finished`.
            "outcome" => journal.fail_at = Some(3),
            _ => store.halt_after = Some(step),
        }
        let halted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(&store, &mut journal, three()[..1].to_vec())
        }));
        assert_eq!(halted.is_err(), step != "outcome", "{step}");
        // Nouveau processus : plus d'arrêt simulé.
        store.halt_after = None;
        let before = store.disk.borrow().clone();
        let mut after_halt = FakeJournal::new(&log);
        let added = reconcile_all(&store, &journal.records, &mut after_halt).unwrap();
        assert_eq!(added[0], expected, "{step}");
        assert_eq!(*added.last().unwrap(), Record::Finished, "{step}");
        assert_eq!(
            *store.disk.borrow(),
            before,
            "aucun fichier ne bouge ({step})"
        );
        let mut all = journal.records.clone();
        all.extend(added);
        assert!(element_states(&all).is_ok(), "{step}");
    }
}

#[test]
fn reconcile_reports_missing_kept_and_substitute() {
    let log = Log::default();
    let store = FakeStore::new(&log, &[]);
    store.disk.borrow_mut().quarantine.insert(1, identity(7));
    store.disk.borrow_mut().substitutes.insert(2);
    let planned = |item, path: &str, file| {
        Record::Planned(Planned {
            item,
            origin: abs(path),
            identity: identity(file),
            rule_id: RuleId("temp.user".into()),
            rule_version: 1,
        })
    };
    let records = vec![
        Record::Header(header()),
        planned(0, "/tmp/a.tmp", 1),
        planned(1, "/tmp/b.tmp", 2),
        planned(2, "/tmp/c.tmp", 3),
    ];
    let mut journal = FakeJournal::new(&log);
    let added = reconcile_all(&store, &records, &mut journal).unwrap();
    assert_eq!(
        added,
        vec![
            Record::Missing { item: 0 },
            Record::KeptModified {
                item: 1,
                identity: identity(7)
            },
            Record::KeptSubstitute { item: 2 },
            Record::Finished,
        ]
    );
    assert_eq!(journal.records, added);
}

#[test]
fn inconsistent_journal_is_not_reconciled() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES);
    let mut journal = FakeJournal::new(&log);
    let result = reconcile_all(&store, &[Record::Finished], &mut journal);
    assert!(matches!(result, Err(ReconcileError::Inconsistent(_))));
    assert!(journal.records.is_empty());
}

#[test]
fn four_outcomes_between_verify_and_move() {
    let cases = [
        (Twist::Vanish, ItemResult::Ignored(IgnoreReason::Vanished)),
        (Twist::Replace, ItemResult::PutBack),
        (Twist::ReplaceAndRetake, ItemResult::KeptModified),
        (Twist::Occupy, ItemResult::Failed(Failure::Occupied)),
        (
            Twist::SubstituteAndRetake,
            ItemResult::KeptSubstitute {
                in_quarantine: abs("/q/1/files/0"),
            },
        ),
    ];
    for (twist, expected) in cases {
        let log = Log::default();
        let store = FakeStore::new(&log, &FILES[..1]);
        store.twist.set(twist);
        let mut journal = FakeJournal::new(&log);
        let report = run(&store, &mut journal, three()[..1].to_vec());
        assert_eq!(results(&report), vec![expected.clone()], "{twist:?}");
        assert!(element_states(&journal.records).is_ok(), "{twist:?}");
        // Où est chaque fichier : rien n'est écrasé ni perdu par l'exécution.
        let disk = store.disk.borrow();
        let at_origin = disk.origin.get(&abs("/tmp/a.tmp")).cloned();
        let in_quarantine = disk.quarantine.get(&0).cloned();
        let expected_disk = match twist {
            Twist::Vanish => (None, None),
            Twist::Replace => (Some(identity(900)), None),
            Twist::ReplaceAndRetake => (Some(identity(901)), Some(identity(900))),
            Twist::Occupy => (Some(identity(1)), Some(identity(800))),
            // Le substitut est en quarantaine ; ce n'est pas un fichier.
            Twist::SubstituteAndRetake => (Some(identity(901)), None),
            Twist::None => unreachable!(),
        };
        assert_eq!((at_origin, in_quarantine), expected_disk, "{twist:?}");
        assert_eq!(
            disk.substitutes.contains(&0),
            twist == Twist::SubstituteAndRetake,
            "{twist:?}"
        );
        if twist == Twist::SubstituteAndRetake {
            assert_eq!(journal.records[2], Record::KeptSubstitute { item: 0 });
            assert!(report.has_failure(), "à traiter à la main : code 3");
        }
    }
}

#[test]
fn reevaluation_uses_current_time_and_rule() {
    let cases = [
        // Horloge revenue avant la modification : date future, un problème signalé.
        (
            now() - 60 * DAY,
            rule(1, 7 * DAY),
            ItemResult::Failed(Failure::Io("date de modification dans le futur".into())),
        ),
        // Règle en version 2 : la version approuvée n'existe plus.
        (
            now(),
            rule(2, 7 * DAY),
            ItemResult::Ignored(IgnoreReason::NoLongerSelected),
        ),
        // Même version, âge minimal relevé au-delà de l'âge actuel.
        (
            now(),
            rule(1, 60 * DAY),
            ItemResult::Ignored(IgnoreReason::NoLongerSelected),
        ),
    ];
    for (time, rule, expected) in cases {
        let log = Log::default();
        let store = FakeStore::new(&log, &FILES[..1]);
        let mut journal = FakeJournal::new(&log);
        let env = FakeEnv { now: time };
        let report = execute(
            plan(three()[..1].to_vec()),
            &[rule],
            &env,
            &store,
            &mut journal,
            header(),
            &mut |_, _| {},
        );
        assert_eq!(results(&report), vec![expected]);
        assert!(store.disk.borrow().quarantine.is_empty());
    }
}

#[test]
fn changed_identity_and_now_protected_are_ignored() {
    let log = Log::default();
    let mut store = FakeStore::new(&log, &[("/tmp/a.tmp", 1), ("/tmp/b.tmp", 2)]);
    store.really_protected.push(abs("/tmp/b.tmp"));
    store
        .disk
        .borrow_mut()
        .origin
        .insert(abs("/tmp/a.tmp"), identity(5));
    let mut journal = FakeJournal::new(&log);
    let findings = vec![finding("/tmp/a.tmp", 1), finding("/tmp/b.tmp", 2)];
    let report = run(&store, &mut journal, findings);
    assert_eq!(
        results(&report),
        vec![
            ItemResult::Ignored(IgnoreReason::Changed),
            ItemResult::Ignored(IgnoreReason::Protected),
        ]
    );
    assert!(!report.has_failure());
}

#[test]
fn quarantined_size_is_not_freed_space() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES);
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, three());
    assert_eq!(report.quarantined_bytes, 101 + 102 + 103);
    assert_eq!(report.freed_bytes, 0);
}

#[test]
fn failed_item_does_not_stop_others() {
    let log = Log::default();
    let mut store = FakeStore::new(&log, &FILES);
    store.volume = 1;
    store
        .disk
        .borrow_mut()
        .origin
        .get_mut(&abs("/tmp/b.tmp"))
        .unwrap()
        .volume = 2;
    let mut findings = three();
    findings[1].identity.volume = 2;
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, findings);
    assert_eq!(
        results(&report),
        vec![
            ItemResult::Done,
            ItemResult::Failed(Failure::OtherVolume),
            ItemResult::Done,
        ]
    );
    assert!(report.has_failure());
}

#[test]
fn unreadable_quarantine_leaves_item_planned_and_stops() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES);
    store.unreadable.set(true);
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, three());
    assert_eq!(
        results(&report),
        vec![
            ItemResult::Undecided,
            ItemResult::NotStarted,
            ItemResult::NotStarted
        ]
    );
    assert!(report.has_failure());
    // Prévu, sans issue : seule une réconciliation sur un disque lisible tranchera.
    assert!(matches!(journal.records.last(), Some(Record::Planned(_))));
    let added = reconcile_all(&store, &journal.records, &mut FakeJournal::new(&log));
    assert!(matches!(added, Err(ReconcileError::Read(_))));
    store.unreadable.set(false);
    let added = reconcile_all(&store, &journal.records, &mut FakeJournal::new(&log)).unwrap();
    assert_eq!(added, vec![Record::Done { item: 0 }, Record::Finished]);
}

#[test]
fn kept_modified_counts_as_quarantined() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES[..1]);
    store.twist.set(Twist::ReplaceAndRetake);
    let mut journal = FakeJournal::new(&log);
    let report = run(&store, &mut journal, three()[..1].to_vec());
    assert_eq!(results(&report), vec![ItemResult::KeptModified]);
    assert_eq!(report.quarantined_bytes, identity(900).size);
    assert_eq!(report.freed_bytes, 0);
}

/// Pour chaque fichier, une écriture synchronisée avant le renommage et une après.
#[test]
fn two_syncs_per_file_in_order() {
    let log = Log::default();
    let store = FakeStore::new(&log, &FILES);
    let mut journal = FakeJournal::new(&log);
    run(&store, &mut journal, three());
    let mut steps = log.borrow().clone();
    steps.retain(|line| line.starts_with("append+sync") || line.starts_with("move_in"));
    let file = |item: u64| {
        [
            "append+sync Planned".to_owned(),
            format!("move_in {item}"),
            "append+sync Done".to_owned(),
        ]
    };
    assert_eq!(steps[0], "append+sync Header");
    assert_eq!(steps[1..10], [file(0), file(1), file(2)].concat());
    assert_eq!(steps[10..], ["append+sync Finished"]);
}

/// Dossier de cache devenu un lien depuis le contrôle d'ensemble : pas de racine pour ce fichier.
#[test]
fn unusable_cache_folder_is_no_root() {
    use crate::browser::tests::{self, Browser, BrowserEnv, chrome};
    let mut env = BrowserEnv::new(&Rc::default(), Browser::Closed);
    let (target, folder) = (abs(tests::FILES[0].0), abs("/nav/Default/Cache"));
    assert_eq!(
        accepted_root(&chrome(), &target, &env),
        Some(folder.clone())
    );
    env.unusable = Some(folder);
    assert_eq!(accepted_root(&chrome(), &target, &env), None);
}
