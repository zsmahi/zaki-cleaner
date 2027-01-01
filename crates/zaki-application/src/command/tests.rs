//! L'ordre des appels d'une commande : validation, verrou, réconciliation de chaque
//! exécution, création, puis le plan ; le verrou est rendu à la fin.

use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use zaki_domain::{HistoryNote, Planned, RuleId};

use crate::QuarantineRefused;
use crate::execute::ItemResult;
use crate::execute::tests::{
    DAY, Disk, FILES, FakeEnv, FakeJournal, FakeStore, Log, PurgeFault, abs, header, identity, now,
    plan, results, rule, three,
};
use crate::ports::Execution;

/// Exécution déjà sur le disque : son journal et ce que porte sa quarantaine.
pub(crate) struct Stored {
    pub(crate) records: std::rc::Rc<RefCell<Vec<Record>>>,
    pub(crate) disk: std::rc::Rc<RefCell<Disk>>,
}

/// Quarantaine en mémoire ; chaque appel est noté dans le registre commun.
pub(crate) struct FakeQuarantine {
    log: Log,
    lock: Result<(), QuarantineUnavailable>,
    pub(crate) executions: RefCell<BTreeMap<String, Option<Stored>>>,
    create_fails: bool,
    /// La liste des exécutions ne se lit plus après ce nombre de lectures.
    pub(crate) lists_left: std::cell::Cell<usize>,
    pub(crate) contents_fail: std::cell::Cell<bool>,
    /// Appliqués aux exécutions ouvertes : arrêt simulé et synchronisation en échec.
    pub(crate) halt_after: std::cell::Cell<Option<&'static str>>,
    pub(crate) journal_halt_after: std::cell::Cell<Option<&'static str>>,
    pub(crate) journal_fail_at: std::cell::Cell<Option<usize>>,
    pub(crate) sync_fails: std::cell::Cell<bool>,
    pub(crate) purge_fault: std::cell::Cell<PurgeFault>,
    pub(crate) history: RefCell<Vec<Option<HistoryNote>>>,
    pub(crate) history_fails: std::cell::Cell<bool>,
}

impl FakeQuarantine {
    pub(crate) fn new(log: &Log) -> Self {
        Self {
            log: log.clone(),
            lock: Ok(()),
            executions: RefCell::new(BTreeMap::new()),
            create_fails: false,
            lists_left: std::cell::Cell::new(usize::MAX),
            contents_fail: std::cell::Cell::new(false),
            halt_after: std::cell::Cell::new(None),
            journal_halt_after: std::cell::Cell::new(None),
            journal_fail_at: std::cell::Cell::new(None),
            sync_fails: std::cell::Cell::new(false),
            purge_fault: std::cell::Cell::new(PurgeFault::None),
            history: RefCell::default(),
            history_fails: std::cell::Cell::new(false),
        }
    }

    fn note(&self, step: impl Into<String>) {
        self.log.borrow_mut().push(step.into());
    }
}

/// Le verrou : noté à sa libération.
pub(crate) struct FakeLocked<'a>(&'a FakeQuarantine);

impl Drop for FakeLocked<'_> {
    fn drop(&mut self) {
        self.0.note("unlock");
    }
}

impl<'a> Quarantine for &'a FakeQuarantine {
    type Locked = FakeLocked<'a>;

    fn volume(&self, dir: &Path) -> io::Result<u64> {
        self.note(format!("volume {}", dir.display()));
        Ok(1)
    }
    fn lock(&self, dir: &Path) -> Result<FakeLocked<'a>, QuarantineUnavailable> {
        self.note(format!("lock {}", dir.display()));
        self.lock.clone().map(|()| FakeLocked(self))
    }
    fn kind_of(&self, _path: &Path) -> EntryKind {
        EntryKind::Unreadable
    }
}

impl LockedQuarantine for FakeLocked<'_> {
    type Store = FakeStore;
    type Journal = FakeJournal;

    fn executions(&self) -> io::Result<Vec<String>> {
        self.0.note("executions");
        let left = self.0.lists_left.get();
        if left == 0 {
            return Err(io::Error::other("lecture refusée"));
        }
        self.0.lists_left.set(left - 1);
        Ok(self.0.executions.borrow().keys().cloned().collect())
    }
    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>> {
        if self.0.contents_fail.get() {
            return Err(io::Error::other("lecture refusée"));
        }
        let executions = self.0.executions.borrow();
        let stored = executions[name].as_ref();
        let stored = stored.ok_or_else(|| io::Error::other("illisible"))?;
        let disk = stored.disk.borrow();
        let one = |item: &u64| FoundEntry {
            path: item.to_string().into(),
            item: Some(*item),
            kind: EntryKind::File,
            links: Some(1),
            allocated: Some(10),
        };
        Ok(disk.quarantine.keys().map(one).collect())
    }
    fn open(&self, name: &str) -> Result<Execution<FakeJournal, FakeStore>, Detail> {
        self.0.note(format!("open {name}"));
        let executions = self.0.executions.borrow();
        let stored = executions[name].as_ref().ok_or(Cause::JournalInvalid(3))?;
        let mut journal = FakeJournal::new(&self.0.log);
        journal.disk = stored.records.clone();
        journal.halt_after = self.0.journal_halt_after.get();
        // Les ajouts d'avant celui-ci comptent : `fail_at` vise un rang du journal.
        journal.fail_at = self
            .0
            .journal_fail_at
            .get()
            .map(|at| at.saturating_sub(stored.records.borrow().len()));
        let mut store = FakeStore::new(&self.0.log, &[]);
        store.disk = stored.disk.clone();
        store.halt_after = self.0.halt_after.get();
        store.sync_fails = self.0.sync_fails.get();
        store.purge_fault = self.0.purge_fault.get();
        Ok(Execution {
            name: name.into(),
            journal,
            records: stored.records.borrow().clone(),
            store,
        })
    }
    fn create(&self) -> io::Result<Execution<FakeJournal, FakeStore>> {
        self.0.note("create 2");
        if self.0.create_fails {
            return Err(io::Error::other("disque plein"));
        }
        Ok(Execution {
            name: "2".into(),
            journal: FakeJournal::new(&self.0.log),
            records: Vec::new(),
            store: FakeStore::new(&self.0.log, &FILES),
        })
    }
    fn note_history(&self, _: &str, note: &HistoryNote) -> io::Result<()> {
        if self.0.history_fails.get() {
            return Err(io::Error::other("disque plein"));
        }
        self.0.history.borrow_mut().push(Some(*note));
        Ok(())
    }
    fn past_notes(&self, _: &str) -> Vec<Option<HistoryNote>> {
        self.0.history.borrow().clone()
    }
}

/// Exécution « 1 » interrompue : l'élément 0 est en quarantaine, sans issue.
pub(crate) fn interrupted() -> Stored {
    Stored {
        records: std::rc::Rc::new(RefCell::new(vec![
            Record::Header(header()),
            Record::Planned(Planned {
                item: 0,
                origin: abs("/tmp/old.tmp"),
                identity: identity(50),
                rule_id: RuleId("temp.user".into()),
                rule_version: 1,
            }),
        ])),
        disk: std::rc::Rc::new(RefCell::new(disk_with(&Disk::default(), &[(0, 50)]))),
    }
}

/// Le disque `disk` avec, en quarantaine, les éléments `(numéro, fichier)`.
pub(crate) fn disk_with(disk: &Disk, items: &[(u64, u128)]) -> Disk {
    let mut disk = disk.clone();
    for (item, file) in items {
        disk.quarantine.insert(*item, identity(*file));
    }
    disk
}

fn run_clean(quarantine: &FakeQuarantine) -> Result<CleanReport, QuarantineUnavailable> {
    let env = FakeEnv { now: now() };
    clean(
        plan(three()),
        &[rule(1, 7 * DAY)],
        &env,
        &quarantine,
        now(),
        &mut |_, _| {},
    )
}

pub(crate) fn quarantine_dir() -> String {
    abs("/home/z/.local/share/zaki-cleaner/quarantine")
        .display()
        .to_string()
}

/// Position de la première ligne du registre qui commence par `prefix`.
pub(crate) fn position(log: &[String], prefix: &str) -> usize {
    log.iter()
        .position(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("{prefix} absent de {log:?}"))
}

#[test]
fn clean_locks_reconciles_then_creates_and_executes() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(interrupted()));
    let report = run_clean(&quarantine).unwrap();

    let log = log.borrow();
    let order = [
        format!("lock {}", quarantine_dir()),
        "executions".into(),
        "open 1".into(),
        // Réconciliation de l'exécution 1 : son élément est en quarantaine.
        "append+sync Done".into(),
        "append+sync Finished".into(),
        "create 2".into(),
        "append+sync Header".into(),
        "append+sync Planned".into(),
    ];
    let positions: Vec<usize> = order.iter().map(|step| position(&log, step)).collect();
    assert!(positions.is_sorted(), "{log:#?}");
    assert_eq!(log.last().map(String::as_str), Some("unlock"), "{log:#?}");
    // Le verrou n'est pris qu'une fois, et rien ne le précède.
    assert_eq!(position(&log, "lock"), 0, "{log:#?}");
    assert_eq!(log.iter().filter(|l| l.starts_with("lock")).count(), 1);

    assert_eq!(report.execution.as_deref(), Some("2"));
    assert_eq!(results(&report.report), vec![ItemResult::Done; 3]);
    assert_eq!(report.reconciled.len(), 1);
    assert_eq!(
        report.reconciled[0].outcome.as_ref().unwrap(),
        &vec![ReconciledItem {
            record: Record::Done { item: 0 },
            origin: abs("/tmp/old.tmp"),
            in_quarantine: abs("/q/1/files/0"),
            not_a_file: false,
        }]
    );
    assert!(!report.has_failure());
}

/// Un élément de l'exécution précédente introuvable : signalé avec ses chemins,
/// et le nettoyage en cours sort en code 3 même s'il réussit.
#[test]
fn reconciliation_problem_gives_code_three() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    let stored = interrupted();
    stored.disk.borrow_mut().quarantine.clear();
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(stored));
    let report = run_clean(&quarantine).unwrap();
    assert_eq!(results(&report.report), vec![ItemResult::Done; 3]);
    assert!(!report.report.has_failure());
    assert!(report.has_failure(), "code 3");
    let items = report.reconciled[0].outcome.as_ref().unwrap();
    assert_eq!(items[0].record, Record::Missing { item: 0 });
    assert_eq!(items[0].origin, abs("/tmp/old.tmp"));
}

/// Une purge prévue sans issue, d'après ce que montre `files` : rien n'est détruit,
/// et seul autre chose qu'un fichier est un problème.
#[test]
fn planned_purge_is_reconciled_without_destroying() {
    let purged = Record::PurgeFoundGone { item: 0 };
    let not_executed = Record::PurgeNotExecuted { item: 0 };
    let cases = [
        ("file", not_executed.clone(), false),
        ("substitute", not_executed, true),
        ("nothing", purged, false),
    ];
    for (there, expected, failure) in cases {
        let log = Log::default();
        let quarantine = FakeQuarantine::new(&log);
        let stored = interrupted();
        stored.records.borrow_mut().extend([
            Record::Done { item: 0 },
            Record::Finished,
            Record::SchemaRaised,
            Record::PurgePlanned {
                item: 0,
                identity: identity(50),
            },
        ]);
        if there != "file" {
            stored.disk.borrow_mut().quarantine.clear();
        }
        if there == "substitute" {
            stored.disk.borrow_mut().substitutes.insert(0);
        }
        let disk = stored.disk.clone();
        let before = disk.borrow().clone();
        quarantine
            .executions
            .borrow_mut()
            .insert("1".into(), Some(stored));
        let listing = list(&FakeEnv { now: now() }, &&quarantine).unwrap();
        let items = listing.reconciled[0].outcome.as_ref().unwrap();
        assert_eq!(items.len(), 1, "{there}");
        assert_eq!(items[0].record, expected, "{there}");
        assert_eq!(listing.has_failure(), failure, "{there}");
        assert_eq!(*disk.borrow(), before, "{there}");
    }
}

/// Exécution créée dont l'en-tête n'a jamais été écrit : rien n'a bougé, rien
/// n'est ajouté, et elle n'est pas incohérente.
#[test]
fn empty_execution_is_left_alone() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    let stored = interrupted();
    stored.records.borrow_mut().clear();
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(stored));
    let env = FakeEnv { now: now() };
    let listing = list(&env, &&quarantine).unwrap();
    assert_eq!(listing.reconciled[0].outcome.as_ref().unwrap(), &vec![]);
    assert_eq!(listing.executions[0].elements, Ok(vec![]));
    assert!(!listing.has_failure());
    assert!(!log.borrow().iter().any(|l| l.starts_with("append")));
}

#[test]
fn refused_quarantine_is_never_locked() {
    struct Refusing(FakeEnv);
    impl crate::Processes for Refusing {
        fn names(&self) -> std::io::Result<Vec<String>> {
            self.0.names()
        }
    }

    impl Environment for Refusing {
        fn platform(&self) -> zaki_domain::Platform {
            self.0.platform()
        }
        fn resolve(
            &self,
            var: zaki_domain::RootVar,
        ) -> Result<std::path::PathBuf, crate::ScanIssue> {
            self.0.resolve(var)
        }
        fn allowed_roots(&self, var: zaki_domain::RootVar) -> Vec<std::path::PathBuf> {
            self.0.allowed_roots(var)
        }
        fn reserved(&self, var: zaki_domain::RootVar) -> Vec<std::path::PathBuf> {
            self.allowed_roots(var)
        }
        fn protected_paths(
            &self,
        ) -> Result<zaki_domain::ProtectedPaths, zaki_domain::InvalidProtectedPath> {
            self.0.protected_paths()
        }
        fn now(&self) -> SystemTime {
            self.0.now()
        }
        /// Sous la racine `/tmp` : refusée.
        fn quarantine_dir(&self) -> Result<std::path::PathBuf, QuarantineRefused> {
            Ok(abs("/tmp/q"))
        }
        fn home_dir(&self) -> Result<std::path::PathBuf, QuarantineRefused> {
            self.0.home_dir()
        }
    }
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    let env = Refusing(FakeEnv { now: now() });
    let result = clean(
        plan(three()),
        &[rule(1, 7 * DAY)],
        &env,
        &&quarantine,
        now(),
        &mut |_, _| {},
    );
    assert!(matches!(
        result,
        Err(QuarantineUnavailable::Refused(
            QuarantineRefused::OutsideHome(_)
        ))
    ));
    assert!(matches!(
        quarantine_volume(&env, &&quarantine),
        Err(QuarantineUnavailable::Refused(_))
    ));
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
}

#[test]
fn locked_quarantine_touches_nothing() {
    let log = Log::default();
    let mut quarantine = FakeQuarantine::new(&log);
    quarantine.lock = Err(QuarantineUnavailable::Locked);
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(interrupted()));
    let result = run_clean(&quarantine);
    assert!(matches!(result, Err(QuarantineUnavailable::Locked)));
    assert_eq!(*log.borrow(), vec![format!("lock {}", quarantine_dir())]);
}

#[test]
fn unreadable_execution_is_reported_and_others_go_on() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    quarantine.executions.borrow_mut().insert("0".into(), None);
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(interrupted()));
    let report = run_clean(&quarantine).unwrap();
    assert!(matches!(
        &report.reconciled[0].outcome,
        Err(ReconcileError::Unreadable(reason)) if *reason == Detail::Zaki(Cause::JournalInvalid(3))
    ));
    assert!(report.reconciled[1].outcome.is_ok());
    assert_eq!(results(&report.report), vec![ItemResult::Done; 3]);
}

#[test]
fn execution_not_created_moves_nothing() {
    let log = Log::default();
    let mut quarantine = FakeQuarantine::new(&log);
    quarantine.create_fails = true;
    let report = run_clean(&quarantine).unwrap();
    assert_eq!(report.execution, None);
    assert_eq!(results(&report.report), vec![ItemResult::NotStarted; 3]);
    assert!(report.report.has_failure(), "code 3");
    assert!(!log.borrow().iter().any(|l| l.starts_with("append")));
    assert_eq!(log.borrow().last().map(String::as_str), Some("unlock"));
}

#[test]
fn volume_is_read_without_lock() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    let env = FakeEnv { now: now() };
    assert_eq!(quarantine_volume(&env, &&quarantine).unwrap(), 1);
    assert_eq!(*log.borrow(), vec![format!("volume {}", quarantine_dir())]);
}

#[test]
fn list_locks_reconciles_then_reads() {
    let log = Log::default();
    let quarantine = FakeQuarantine::new(&log);
    quarantine.executions.borrow_mut().insert("0".into(), None);
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(interrupted()));
    let env = FakeEnv { now: now() };
    let listing = list(&env, &&quarantine).unwrap();
    let log = log.borrow();
    assert_eq!(position(&log, "lock"), 0, "{log:#?}");
    assert!(position(&log, "append+sync Done") < log.len() - 1);
    assert_eq!(log.last().map(String::as_str), Some("unlock"));
    assert!(!log.iter().any(|l| l.starts_with("create")), "{log:#?}");
    assert_eq!(listing.executions.len(), 2);
    assert_eq!(
        listing.executions[0].elements,
        Err(Cause::JournalInvalid(3).into())
    );
    assert!(listing.has_failure(), "exécution illisible : code 3");
    let elements = listing.executions[1].elements.as_ref().unwrap();
    assert_eq!(elements.len(), 1);
    assert!(elements[0].state.can_restore(), "{elements:?}");
    assert_eq!(elements[0].in_quarantine, abs("/q/1/files/0"));
    assert_eq!(listing.executions[1].header, Some(header()));
}

fn found(name: &str, kind: EntryKind, links: Option<u64>, allocated: Option<u64>) -> FoundEntry {
    FoundEntry {
        path: abs("/q/1/files").join(name),
        item: name.parse().ok(),
        kind,
        links,
        allocated,
    }
}

/// Seuls les fichiers à un seul lien comptent ; une place illisible donne un minimum.
#[test]
fn occupied_counts_only_single_link_files() {
    let file = EntryKind::File;
    let mut contents = vec![
        found("0", file, Some(1), Some(4096)),
        found("1", file, Some(1), Some(8192)),
        found("2", file, Some(2), Some(1 << 20)),
        found("3", EntryKind::Directory, None, None),
        found("4", EntryKind::FileLink, None, None),
    ];
    let all = occupied(Some(&contents));
    assert_eq!((all.bytes, all.at_least), (12288, false));
    assert_eq!(all.linked, [abs("/q/1/files/2")]);

    for unreadable in [
        found("5", file, Some(1), None),
        found("5", file, None, Some(1)),
        found("5", EntryKind::Unreadable, None, None),
    ] {
        contents.push(unreadable);
        let all = occupied(Some(&contents));
        assert_eq!((all.bytes, all.at_least), (12288, true), "{contents:?}");
        contents.pop();
    }
    // Dossier non vérifié ou illisible : rien n'est connu.
    let nothing = occupied(None);
    assert_eq!((nothing.bytes, nothing.at_least), (0, true));
}

/// Le rappel : 7 jours ou plus, à une date connue, et seulement s'il y a une place à dire.
#[test]
fn reminder_counts_what_has_been_aside_for_seven_days() {
    let mut records = interrupted().records.take();
    records.push(Record::Done { item: 0 });
    let aside = |days: Option<u64>, bytes: u64, at_least: bool| ExecutionSummary {
        name: "1".into(),
        header: None,
        folder: PathBuf::new(),
        days,
        occupied: Occupied {
            bytes,
            at_least,
            linked: Vec::new(),
        },
        unexpected: Vec::new(),
        elements: Ok(vec![ListedElement {
            state: element_states(&records).unwrap()[0].clone(),
            in_quarantine: PathBuf::new(),
        }]),
    };
    let reminder = |executions: Vec<ExecutionSummary>| {
        let reconciled = Vec::new();
        Listing {
            reconciled,
            executions,
        }
        .old_occupied()
    };
    assert_eq!(reminder(vec![]), None, "quarantaine vide");
    assert_eq!(reminder(vec![aside(Some(6), 10, false)]), None);
    assert_eq!(reminder(vec![aside(Some(7), 10, false)]), Some((10, false)));
    // Date future ou incohérente.
    assert_eq!(reminder(vec![aside(None, 10, false)]), None);
    assert_eq!(reminder(vec![aside(Some(400), 0, false)]), None, "vidée");
    // Aucune place connue : rien à annoncer.
    assert_eq!(reminder(vec![aside(Some(400), 0, true)]), None);
    // Une place illisible ne compte que si sa mise de côté est assez vieille.
    let mixed = vec![
        aside(Some(8), 10, false),
        aside(Some(2), 100, true),
        aside(None, 1000, true),
        aside(Some(365), 5, false),
    ];
    assert_eq!(reminder(mixed), Some((15, false)));
    let partial = vec![aside(Some(8), 10, false), aside(Some(9), 0, true)];
    assert_eq!(reminder(partial), Some((10, true)));
}
