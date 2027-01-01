//! Mesure à grande échelle, journal compris, sur des fichiers fabriqués dans un dossier
//! `tempfile` : jamais un vrai cache. La mesure est lancée à la demande :
//!
//! `cargo test --release -p zaki-infra --test scale -- --ignored --nocapture`
//!
//! Trois passages par taille, ou `ZAKI_SCALE_PASSES`. Compter plusieurs minutes par passage.
//! `ZAKI_SCALE_FILES=50000` ne mesure que cette taille ; il faut alors environ 300 Mo libres.
//!
//! Elle affiche des temps et ne les juge pas : ils dépendent du disque. Elle vérifie que
//! tout a été fait, et le nombre d'ajouts au journal, chacun synchronisé.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use zaki_application::{
    CacheFolder, EntryKind, Environment, Execution, FoundEntry, ItemResult, Journal,
    LockedQuarantine, PurgeResult, Quarantine, QuarantineRefused, QuarantineUnavailable,
    RestoreResult, ScanIssue, builtin_rules, clean, history, list, prepare, prepare_purge, purge,
    quarantine_volume, restore, scan,
};
use zaki_domain::{
    ApprovedPlan, InvalidProtectedPath, Platform, ProtectedPaths, Record, RootVar, Rule,
};
use zaki_infra::{
    FsQuarantine, FsQuarantineStore, JournalFile, LockedFsQuarantine, StdFileSystem,
    SystemEnvironment,
};

mod support;
use support::TestEnvironment;

/// Où sont les fichiers fabriqués.
#[derive(Clone, Copy)]
enum Layout {
    /// Deux niveaux de 256 dossiers, comme le cache de npm.
    Tree,
    /// Un seul dossier : celui des pages d'un profil de Chrome, avec son index.
    Flat,
}

const SIZES: [(usize, Layout); 3] = [
    (1_100, Layout::Tree),
    (11_000, Layout::Tree),
    (50_000, Layout::Flat),
];
const CONTENT: [u8; 1024] = [b'z'; 1024];

/// Nombre d'appels et temps passé.
#[derive(Clone, Copy)]
struct Reading {
    calls: usize,
    time: Duration,
}

#[derive(Default)]
struct Meter {
    calls: Cell<usize>,
    time: Cell<Duration>,
}

impl Meter {
    fn measure<T>(&self, action: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = action();
        self.time.set(self.time.get() + start.elapsed());
        self.calls.set(self.calls.get() + 1);
        result
    }

    fn take(&self) -> Reading {
        Reading {
            calls: self.calls.take(),
            time: self.time.take(),
        }
    }
}

/// L'environnement d'essai, dont la liste protégée, celle du système, et la résolution
/// des racines sont chronométrées.
struct MeteredEnvironment {
    inner: TestEnvironment,
    protected: Meter,
    roots: Meter,
    processes: Meter,
}

impl zaki_application::Processes for MeteredEnvironment {
    fn names(&self) -> std::io::Result<Vec<String>> {
        // La vraie liste est lue pour son coût seulement : elle n'existe que sous Windows.
        // Celle de l'essai, sans navigateur, sert.
        let _ = self.processes.measure(|| SystemEnvironment::new().names());
        self.inner.names()
    }
}

impl Environment for MeteredEnvironment {
    fn platform(&self) -> Platform {
        self.inner.platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        self.roots.measure(|| self.inner.resolve(var))
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        self.roots.measure(|| {
            if var == RootVar::UserTemp {
                // Injectée, elle ne coûterait rien : la vraie est lue aussi, sans servir.
                SystemEnvironment::new().allowed_roots(var);
            }
            self.inner.allowed_roots(var)
        })
    }
    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        self.roots.measure(|| self.inner.roots(var))
    }
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        self.roots.measure(|| self.inner.accepts(var, root))
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        self.roots.measure(|| self.inner.cache_folder(var, path))
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        self.roots.measure(|| self.inner.reserved(var))
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        self.protected.measure(|| self.inner.protected_paths())
    }
    fn now(&self) -> SystemTime {
        self.inner.now()
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.inner.quarantine_dir()
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.inner.home_dir()
    }
}

/// La vraie quarantaine, dont les ajouts au journal sont chronométrés.
#[derive(Clone, Default)]
struct MeteredQuarantine {
    journal: Rc<Meter>,
    /// Dont les lignes « prévu », puis « non exécuté ».
    planned: Rc<Meter>,
    not_executed: Rc<Meter>,
    /// Contrôles du journal sur le disque, avant et après chaque destruction.
    on_disk: Rc<Meter>,
    /// Lignes de l'historique.
    history: Rc<Meter>,
    /// Les issues d'une mise en quarantaine ne sont pas écrites : tous les éléments
    /// restent « prévus », le pire cas d'une réconciliation.
    lose_outcomes: bool,
}

struct MeteredLocked(LockedFsQuarantine, MeteredQuarantine);
struct MeteredJournal(JournalFile, MeteredQuarantine);

type MeteredExecution = Execution<MeteredJournal, FsQuarantineStore>;

impl Quarantine for MeteredQuarantine {
    type Locked = MeteredLocked;
    fn volume(&self, dir: &Path) -> io::Result<u64> {
        FsQuarantine.volume(dir)
    }
    fn lock(&self, dir: &Path) -> Result<MeteredLocked, QuarantineUnavailable> {
        Ok(MeteredLocked(FsQuarantine.lock(dir)?, self.clone()))
    }
    fn kind_of(&self, path: &Path) -> EntryKind {
        FsQuarantine.kind_of(path)
    }
}

impl MeteredLocked {
    fn wrap(&self, execution: Execution<JournalFile, FsQuarantineStore>) -> MeteredExecution {
        Execution {
            name: execution.name,
            journal: MeteredJournal(execution.journal, self.1.clone()),
            records: execution.records,
            store: execution.store,
        }
    }
}

impl LockedQuarantine for MeteredLocked {
    type Store = FsQuarantineStore;
    type Journal = MeteredJournal;
    fn executions(&self) -> io::Result<Vec<String>> {
        self.0.executions()
    }
    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>> {
        self.0.contents(name)
    }
    fn open(&self, name: &str) -> Result<MeteredExecution, zaki_domain::Detail> {
        self.0.open(name).map(|execution| self.wrap(execution))
    }
    fn create(&self) -> io::Result<MeteredExecution> {
        self.0.create().map(|execution| self.wrap(execution))
    }
    fn note_history(&self, name: &str, note: &zaki_domain::HistoryNote) -> std::io::Result<()> {
        let noted = || self.0.note_history(name, note);
        self.1.history.measure(noted)
    }
    fn past_notes(&self, name: &str) -> Vec<Option<zaki_domain::HistoryNote>> {
        self.0.past_notes(name)
    }
}

impl Journal for MeteredJournal {
    fn append(&mut self, record: &Record) -> io::Result<()> {
        if self.1.lose_outcomes && matches!(record, Record::Done { .. } | Record::Finished) {
            return Ok(());
        }
        let mut append = || self.0.append(record);
        self.1.journal.measure(|| match record {
            Record::Planned(_) => self.1.planned.measure(append),
            Record::NotExecuted { .. } => self.1.not_executed.measure(append),
            _ => append(),
        })
    }
    fn still_on_disk(&self) -> io::Result<()> {
        self.1.on_disk.measure(|| self.0.still_on_disk())
    }
}

/// Une commande mesurée une fois.
struct Sample {
    command: &'static str,
    total: Duration,
    journal: Reading,
    planned: Reading,
    not_executed: Reading,
    on_disk: Reading,
    history: Reading,
    protected: Reading,
    roots: Reading,
    processes: Reading,
}

struct Bench {
    // Supprimé avec tout son contenu à la fin du passage.
    _dir: tempfile::TempDir,
    files: usize,
    env: MeteredEnvironment,
    quarantine: MeteredQuarantine,
    rules: Vec<Rule>,
    samples: Vec<Sample>,
}

impl Bench {
    /// Dans le cache de pip ou de Chrome, `files` fichiers, rangés selon `layout`. Leur âge vient
    /// de l'horloge de l'essai,
    /// avancée de 30 jours.
    fn new(files: usize, layout: Layout) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let mut env = TestEnvironment::new(&base);
        env.caches.local = Some(base.join("Local"));
        env.caches.roaming = Some(base.join("Roaming"));
        let (rule, root) = match layout {
            Layout::Tree => ("pip.http", "Local/pip/Cache/http-v2"),
            Layout::Flat => (
                "chrome.cache",
                "Local/Google/Chrome/User Data/Default/Cache/Cache_Data",
            ),
        };
        let root = base.join(root);
        if let Layout::Flat = layout {
            let list = root.ancestors().nth(3).unwrap();
            fs::create_dir_all(list).unwrap();
            let profiles = r#"{"profile":{"info_cache":{"Default":{}}}}"#;
            fs::write(list.join("Local State"), profiles).unwrap();
        }
        for index in 0..files {
            // Multiplicateur impair : répartit sans hasard, donc toujours pareil.
            let spread = u32::try_from(index).unwrap().wrapping_mul(2_654_435_761);
            let [first, second, ..] = spread.to_be_bytes();
            let folder = match layout {
                Layout::Tree => root
                    .join(format!("{first:02x}"))
                    .join(format!("{second:02x}")),
                Layout::Flat => root.clone(),
            };
            fs::create_dir_all(&folder).unwrap();
            let name = match (layout, index) {
                (Layout::Flat, 0) => "index".to_owned(),
                _ => format!("{index:0>40}"),
            };
            fs::write(folder.join(name), CONTENT).unwrap();
        }
        let mut rules = builtin_rules().unwrap();
        // La vraie règle : la remise en place essaie d'abord la racine de la règle notée.
        rules.retain(|r| r.id.0 == rule);
        assert_eq!(rules.len(), 1);
        rules[0].platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
        Self {
            _dir: dir,
            files,
            env: MeteredEnvironment {
                inner: env,
                protected: Meter::default(),
                roots: Meter::default(),
                processes: Meter::default(),
            },
            quarantine: MeteredQuarantine::default(),
            rules,
            samples: Vec::new(),
        }
    }

    fn record<T>(&mut self, command: &'static str, action: impl FnOnce(&Self) -> T) -> T {
        self.quarantine.journal.take();
        self.quarantine.planned.take();
        self.quarantine.not_executed.take();
        self.quarantine.on_disk.take();
        self.quarantine.history.take();
        self.env.protected.take();
        self.env.roots.take();
        self.env.processes.take();
        let start = Instant::now();
        let result = action(self);
        self.samples.push(Sample {
            command,
            total: start.elapsed(),
            journal: self.quarantine.journal.take(),
            planned: self.quarantine.planned.take(),
            not_executed: self.quarantine.not_executed.take(),
            on_disk: self.quarantine.on_disk.take(),
            history: self.quarantine.history.take(),
            protected: self.env.protected.take(),
            roots: self.env.roots.take(),
            processes: self.env.processes.take(),
        });
        result
    }

    /// Ajouts au journal de la dernière commande.
    fn appended(&self) -> usize {
        self.samples.last().unwrap().journal.calls
    }

    fn approved_plan(&self) -> ApprovedPlan {
        let report = scan(&self.rules, &self.env, &StdFileSystem);
        assert!(report.issues.is_empty(), "{:?}", report.issues);
        let volume = quarantine_volume(&self.env, &self.quarantine).unwrap();
        let plan = prepare(&report, volume).unwrap().plan.unwrap();
        assert_eq!(plan.entries().len(), self.files);
        plan.approve()
    }

    fn clean(&self, plan: ApprovedPlan, quarantine: &MeteredQuarantine) -> String {
        let cleaned = clean(
            plan,
            &self.rules,
            &self.env,
            quarantine,
            self.env.now(),
            &mut |_, _| {},
        )
        .unwrap();
        let done = |(_, result): &(PathBuf, ItemResult)| *result == ItemResult::Done;
        assert_eq!(cleaned.report.stopped, None);
        assert_eq!(cleaned.report.items.len(), self.files);
        assert!(cleaned.report.items.iter().all(done));
        cleaned.execution.unwrap()
    }

    fn journal_bytes(&self, execution: &str) -> u64 {
        let journal = self.env.inner.quarantine().join(execution).join("journal");
        fs::metadata(journal).unwrap().len()
    }

    /// Scan, mise en quarantaine, liste et restauration de tous les fichiers. Rend la
    /// taille du journal de la mise en quarantaine.
    fn clean_then_restore(&mut self) -> u64 {
        let files = self.files;
        let plan = self.record("scan", Self::approved_plan);
        let first = self.record("clean", |bench| bench.clean(plan, &bench.quarantine));
        // En-tête, prévu et issue par fichier, fin.
        assert_eq!(self.appended(), 2 * files + 2);
        let journal_bytes = self.journal_bytes(&first);

        let listing = self.record("quarantine", |bench| {
            list(&bench.env, &bench.quarantine).unwrap()
        });
        assert_eq!(
            listing.executions[0].elements.as_ref().unwrap().len(),
            files
        );

        let restored = self.record("restore", |bench| {
            restore(&first, None, &bench.env, &bench.quarantine, &mut |_, _| {}).unwrap()
        });
        let back = RestoreResult::Restored { modified: false };
        assert_eq!(restored.items.len(), files);
        assert!(restored.items.iter().all(|item| item.result == back));
        assert_eq!(self.appended(), 2 * files);
        assert_eq!(self.samples.last().unwrap().history.calls, 2);
        journal_bytes
    }

    /// Un cache de Chrome dont la mise de côté s'arrête à la moitié, navigateur ouvert : chaque
    /// fichier laissé a deux lignes au journal, au lieu d'aucune sans la liste écrite d'avance. Puis sa remise.
    fn interrupt_then_restore(&mut self) {
        let files = self.files;
        let plan = self.approved_plan();
        // Une lecture avant la liste, une après, puis une tous les 200 fichiers.
        let looks = 1 + files / 2 / 200;
        self.env.inner.looks_left.set(Some(looks));
        let cleaned = self.record("interrompu", |bench| {
            let now = bench.env.now();
            let quarantine = &bench.quarantine;
            clean(
                plan,
                &bench.rules,
                &bench.env,
                quarantine,
                now,
                &mut |_, _| {},
            )
            .unwrap()
        });
        self.env.inner.looks_left.set(None);
        assert_eq!(cleaned.report.stopped, None);
        let left =
            |(_, result): &&(PathBuf, ItemResult)| matches!(result, ItemResult::CacheLeft(_));
        let left = cleaned.report.items.iter().filter(left).count();
        assert_eq!(left, files - (looks - 1) * 200);
        assert_eq!(self.appended(), 2 * files + 2);
        let execution = cleaned.execution.unwrap();
        let restored = self.record("sa remise", |bench| {
            restore(
                &execution,
                None,
                &bench.env,
                &bench.quarantine,
                &mut |_, _| {},
            )
            .unwrap()
        });
        assert_eq!(restored.items.len(), files - left);
        assert!(!restored.has_failure());
    }

    /// Une exécution dont aucune issue n'est écrite, réconciliée puis purgée.
    fn reconcile_then_purge(&mut self) {
        let files = self.files;
        let plan = self.approved_plan();
        let losing = MeteredQuarantine {
            lose_outcomes: true,
            ..self.quarantine.clone()
        };
        let execution = self.clean(plan, &losing);
        let listing = self.record("réconciliation", |bench| {
            list(&bench.env, &bench.quarantine).unwrap()
        });
        assert!(!listing.has_failure());
        assert_eq!(self.appended(), files + 1);

        let report = self.record("purge", |bench| {
            let mut prepared =
                prepare_purge(&execution, None, &bench.env, &bench.quarantine).unwrap();
            let plan = prepared.plan.take().unwrap();
            purge(prepared, plan.approve(), &mut |_, _| {})
        });
        let purged = |result: &PurgeResult| matches!(result, PurgeResult::Purged { .. });
        assert_eq!(report.stopped, None);
        assert_eq!(report.items.len(), files);
        assert!(report.items.iter().all(|item| purged(&item.result)));
        // Schéma 2, puis prévu et issue par fichier.
        assert_eq!(self.appended(), 2 * files + 1);
        assert_eq!(self.samples.last().unwrap().history.calls, 2);

        let (_, pasts) = self.record("historique", |bench| {
            history(&bench.env, &bench.quarantine).unwrap()
        });
        assert_eq!(pasts[0].operations.len(), 1);
        assert_eq!(
            (pasts[0].undated_deleted, pasts[0].freed().unmeasured),
            (0, 0)
        );
    }
}

/// Un passage complet : chaque suite de commandes dans son dossier neuf, pour qu'aucune
/// ne relise l'historique d'une autre.
fn pass(files: usize, layout: Layout) -> (Vec<Sample>, u64) {
    let (mut samples, journal_bytes) = {
        let mut bench = Bench::new(files, layout);
        let journal_bytes = bench.clean_then_restore();
        (bench.samples, journal_bytes)
    };
    let mut bench = Bench::new(files, layout);
    bench.reconcile_then_purge();
    samples.append(&mut bench.samples);
    if let Layout::Flat = layout {
        let mut bench = Bench::new(files, layout);
        bench.interrupt_then_restore();
        samples.append(&mut bench.samples);
    }
    (samples, journal_bytes)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// L'outillage lui-même, à petite échelle, avec les tests ordinaires.
#[test]
fn every_command_handles_every_file() {
    let _guard = support::no_spawn();
    for (layout, commands) in [(Layout::Tree, 7), (Layout::Flat, 9)] {
        let (samples, journal_bytes) = pass(40, layout);
        assert_eq!(samples.len(), commands);
        assert!(journal_bytes > 0);
    }
}

#[test]
#[ignore = "mesure : à lancer seule, en --release"]
fn measure() {
    let passes_asked: usize = match std::env::var("ZAKI_SCALE_PASSES") {
        Ok(passes) => passes.parse().unwrap(),
        Err(_) => 3,
    };
    // Impair : la médiane est un vrai passage.
    assert!(passes_asked % 2 == 1);
    let mut sizes = SIZES.to_vec();
    if let Ok(files) = std::env::var("ZAKI_SCALE_FILES") {
        let files: usize = files.parse().unwrap();
        sizes.retain(|size| size.0 == files);
        assert!(!sizes.is_empty(), "taille inconnue : {files}");
    }
    let _guard = support::no_spawn();
    println!(
        "fichiers | commande       | médiane s (min à max) | journal s (ajouts) | contrôle du journal s (appels) | liste protégée s (appels) | racines s (appels) | processus s (lectures)"
    );
    for (files, layout) in sizes {
        let mut passes = Vec::new();
        let mut journal_bytes = 0;
        for _ in 0..passes_asked {
            let (samples, bytes) = pass(files, layout);
            journal_bytes = bytes;
            passes.push(samples);
        }
        for index in 0..passes[0].len() {
            let column = |value: fn(&Sample) -> Duration| -> Vec<f64> {
                passes
                    .iter()
                    .map(|pass| value(&pass[index]).as_secs_f64())
                    .collect()
            };
            let totals = column(|sample| sample.total);
            let min = totals.iter().copied().fold(f64::INFINITY, f64::min);
            let max = totals.iter().copied().fold(0.0, f64::max);
            let sample = &passes[0][index];
            println!(
                "{files:>8} | {:<14} | {:>8.2} ({min:.2} à {max:.2}) | {:>8.2} ({}) | {:>8.2} ({}) | {:>8.2} ({}) | {:>8.2} ({}) | {:>8.2} ({})",
                sample.command,
                median(totals),
                median(column(|sample| sample.journal.time)),
                sample.journal.calls,
                median(column(|sample| sample.on_disk.time)),
                sample.on_disk.calls,
                median(column(|sample| sample.protected.time)),
                sample.protected.calls,
                median(column(|sample| sample.roots.time)),
                sample.roots.calls,
                median(column(|sample| sample.processes.time)),
                sample.processes.calls,
            );
            if sample.history.calls > 0 {
                let time = median(column(|sample| sample.history.time));
                println!(
                    "{files:>8} |   dont historique {time:.4} ({})",
                    sample.history.calls
                );
            }
            if sample.planned.calls > 0 {
                println!(
                    "{files:>8} |   dont lignes « prévu » {:.2} ({}), « non exécuté » {:.2} ({})",
                    median(column(|sample| sample.planned.time)),
                    sample.planned.calls,
                    median(column(|sample| sample.not_executed.time)),
                    sample.not_executed.calls,
                );
            }
        }
        println!("{files:>8} | journal après clean : {journal_bytes} octets");
    }
}
