//! Mise de côté d'un cache de navigateur, en mémoire : index d'abord, navigateur ouvert au
//! pire moment, journal vrai après chaque arrêt.

use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use zaki_domain::{
    ElementStatus, InvalidProtectedPath, Platform, ProtectedPaths, Record, element_states,
};

use crate::execute::tests::{
    DAY, Disk, FakeEnv, FakeJournal, FakeStore, Log, abs, finding, header, now, plan, rule,
};
use crate::execute::{ExecutionReport, ItemResult, execute, reconcile_all};
use crate::{QuarantineRefused, ScanIssue};

/// Quand le navigateur de l'essai est ouvert.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Browser {
    Closed,
    /// Dès que ce nombre de fichiers est en quarantaine.
    OpenFrom(usize),
    /// Liste des processus illisible dès ce nombre.
    UnreadableFrom(usize),
}

/// Deux profils sous `/nav`, avec un dossier `Cache` et un dossier `Code Cache` chacun.
pub(crate) struct BrowserEnv {
    pub(crate) disk: Rc<RefCell<Disk>>,
    pub(crate) browser: Cell<Browser>,
    pub(crate) unusable: Option<PathBuf>,
    /// Lectures des processus.
    pub(crate) looks: Cell<usize>,
}

impl BrowserEnv {
    pub(crate) fn new(disk: &Rc<RefCell<Disk>>, browser: Browser) -> Self {
        Self {
            disk: disk.clone(),
            browser: Cell::new(browser),
            unusable: None,
            looks: Cell::new(0),
        }
    }
    const INNER: fn() -> FakeEnv = || FakeEnv { now: now() };
}

impl crate::Processes for BrowserEnv {
    fn names(&self) -> std::io::Result<Vec<String>> {
        self.looks.set(self.looks.get() + 1);
        let aside = self.disk.borrow().quarantine.len();
        let open = match self.browser.get() {
            Browser::Closed => false,
            Browser::OpenFrom(count) => aside >= count,
            Browser::UnreadableFrom(count) if aside >= count => {
                return Err(std::io::Error::other("refusé"));
            }
            Browser::UnreadableFrom(_) => false,
        };
        let name = if open { "Chrome.exe" } else { "autre.exe" };
        Ok(vec![name.into()])
    }
}

impl Environment for BrowserEnv {
    fn platform(&self) -> Platform {
        Platform::Linux
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        assert!(!var.is_browser(), "un navigateur n'a pas de racine unique");
        Self::INNER().resolve(var)
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        if var.is_browser() {
            return Vec::new();
        }
        Self::INNER().allowed_roots(var)
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        let under = |folder: &&Path| {
            let cache = folder
                .file_name()
                .is_some_and(|n| n == "Cache" || n == "Code Cache");
            cache && folder.parent().and_then(Path::parent) == Some(&abs("/nav"))
        };
        let path = path.ancestors().skip(1).find(under)?.to_path_buf();
        assert_eq!(var, RootVar::Chrome);
        let unusable = (self.unusable.as_ref() == Some(&path)).then_some(SkipReason::NotAFolder);
        Some(CacheFolder { path, unusable })
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        Self::INNER().reserved(var)
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        Self::INNER().protected_paths()
    }
    fn now(&self) -> SystemTime {
        now()
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Self::INNER().quarantine_dir()
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Self::INNER().home_dir()
    }
}

/// Dans l'ordre du plan : deux dossiers de Chrome, puis une autre règle.
pub(crate) const FILES: [(&str, u128); 7] = [
    ("/nav/Default/Cache/Cache_Data/index", 1),
    ("/nav/Default/Cache/Cache_Data/data_0", 2),
    ("/nav/Default/Cache/Cache_Data/f_1", 3),
    ("/nav/Default/Code Cache/js/index", 4),
    ("/nav/Default/Code Cache/js/index-dir/the-real-index", 5),
    ("/nav/Default/Code Cache/js/a_0", 6),
    ("/tmp/a.tmp", 7),
];

pub(crate) fn chrome() -> Rule {
    Rule {
        id: RuleId("chrome.cache".into()),
        root: RootVar::Chrome,
        used_by: vec!["chrome.exe".into()],
        ..rule(1, Duration::ZERO)
    }
}

pub(crate) fn findings(files: &[(&str, u128)]) -> Vec<Finding> {
    let one = |(path, file): &(&str, u128)| {
        let mut finding = finding(path, *file);
        if path.starts_with("/nav") {
            finding.rule_id = chrome().id;
        }
        finding
    };
    files.iter().map(one).collect()
}

struct Bench {
    store: FakeStore,
    journal: FakeJournal,
    env: BrowserEnv,
}

fn bench(files: &[(&str, u128)], browser: Browser) -> Bench {
    let log = Log::default();
    let store = FakeStore::new(&log, files);
    let env = BrowserEnv::new(&store.disk, browser);
    Bench {
        journal: FakeJournal::new(&log),
        env,
        store,
    }
}

impl Bench {
    fn run(&mut self, files: &[(&str, u128)]) -> ExecutionReport {
        let rules = [chrome(), rule(1, 7 * DAY)];
        let plan = plan(findings(files));
        let (store, journal) = (&self.store, &mut self.journal);
        execute(
            plan,
            &rules,
            &self.env,
            store,
            journal,
            header(),
            &mut |_, _| {},
        )
    }

    /// Le journal, relu, dit exactement ce que montre le disque.
    fn journal_is_true(&self) {
        let states = element_states(&self.journal.records).unwrap();
        let disk = self.store.disk.borrow();
        let aside: Vec<u64> = states
            .iter()
            .filter(|state| matches!(state.status, ElementStatus::InQuarantine { .. }))
            .map(|state| state.planned.item)
            .collect();
        assert_eq!(aside, disk.quarantine.keys().copied().collect::<Vec<_>>());
        for state in &states {
            let at_origin = disk.origin.contains_key(&state.planned.origin);
            assert_eq!(at_origin, state.status == ElementStatus::NotMoved);
        }
        assert_eq!(self.journal.records.last(), Some(&Record::Finished));
    }
}

fn results(report: &ExecutionReport) -> Vec<ItemResult> {
    report.items.iter().map(|(_, r)| r.clone()).collect()
}

const DONE: ItemResult = ItemResult::Done;
const OPEN: ItemResult = ItemResult::CacheLeft(CacheLeft::Skipped(SkipReason::BrowserOpen));
const BLOCKED: ItemResult = ItemResult::CacheLeft(CacheLeft::IndexBlocked);

#[test]
fn closed_browser_is_taken_whole() {
    let mut bench = bench(&FILES, Browser::Closed);
    let report = bench.run(&FILES);
    assert_eq!(results(&report), vec![DONE; 7]);
    assert!(!report.has_failure());
    bench.journal_is_true();
}

/// L'index bloqué garde son dossier entier ; l'autre dossier et l'autre règle continuent.
#[test]
fn blocked_index_keeps_its_folder_only() {
    let locked = ItemResult::Failed(zaki_domain::Failure::Locked);
    for (index, expected) in [
        (
            0,
            [locked.clone(), BLOCKED, BLOCKED, DONE, DONE, DONE, DONE],
        ),
        // Le second index du dossier : le premier est déjà parti, rien d'autre ne suit.
        (4, [DONE, DONE, DONE, DONE, locked, BLOCKED, DONE]),
    ] {
        let mut bench = bench(&FILES, Browser::Closed);
        bench.store.locked.push(abs(FILES[index].0));
        let report = bench.run(&FILES);
        assert_eq!(results(&report), expected);
        assert!(report.has_failure());
        bench.journal_is_true();
    }
}

/// Un index disparu depuis l'analyse n'est pas parti non plus.
#[test]
fn vanished_index_keeps_its_folder() {
    let mut bench = bench(&FILES[1..], Browser::Closed);
    let report = bench.run(&FILES);
    let vanished = ItemResult::Ignored(zaki_domain::IgnoreReason::Vanished);
    assert_eq!(results(&report)[..4], [vanished, BLOCKED, BLOCKED, DONE]);
    assert!(report.has_failure());
}

/// Un fichier ordinaire bloqué, navigateur fermé : un échec comme un autre.
#[test]
fn blocked_file_with_a_closed_browser_is_an_ordinary_failure() {
    let mut bench = bench(&FILES, Browser::Closed);
    bench.store.locked.push(abs(FILES[1].0));
    let report = bench.run(&FILES);
    let locked = ItemResult::Failed(zaki_domain::Failure::Locked);
    assert_eq!(
        results(&report),
        [DONE, locked, DONE, DONE, DONE, DONE, DONE]
    );
    bench.journal_is_true();
}

/// Ouvert avant : rien n'est pris ni même prévu chez lui, l'autre règle continue.
#[test]
fn browser_open_before_its_first_file() {
    for (browser, left) in [
        (Browser::OpenFrom(0), SkipReason::BrowserOpen),
        (Browser::UnreadableFrom(0), SkipReason::ProcessesUnreadable),
    ] {
        let mut bench = bench(&FILES, browser);
        let report = bench.run(&FILES);
        let left = ItemResult::CacheLeft(CacheLeft::Skipped(left));
        let mut expected = vec![left; 6];
        expected.push(DONE);
        assert_eq!(results(&report), expected);
        assert!(report.has_failure());
        let planned = |record: &&Record| matches!(record, Record::Planned(_));
        assert_eq!(bench.journal.records.iter().filter(planned).count(), 1);
        bench.journal_is_true();
    }
}

/// Un fichier bloqué fait relire les processus tout de suite : vu ouvert, tout s'arrête chez
/// lui. Refermé ensuite, il n'est pas repris.
#[test]
fn blocked_file_reveals_an_open_browser() {
    let mut bench = bench(&FILES, Browser::OpenFrom(1));
    bench.store.locked.push(abs(FILES[1].0));
    let report = bench.run(&FILES);
    let locked = ItemResult::Failed(zaki_domain::Failure::Locked);
    assert_eq!(
        results(&report),
        [DONE, locked, OPEN, OPEN, OPEN, OPEN, DONE]
    );
    bench.journal_is_true();
}

/// Ouvert entre deux dossiers : le second n'est pas commencé.
#[test]
fn browser_opened_between_two_folders() {
    let mut bench = bench(&FILES, Browser::OpenFrom(3));
    let report = bench.run(&FILES);
    assert_eq!(results(&report), [DONE, DONE, DONE, OPEN, OPEN, OPEN, DONE]);
    bench.journal_is_true();
}

/// Ouvert juste après le dernier fichier : tout était déjà parti, rien n'est à dire.
#[test]
fn browser_opened_after_its_last_file() {
    let mut bench = bench(&FILES, Browser::OpenFrom(6));
    let report = bench.run(&FILES);
    assert_eq!(results(&report), vec![DONE; 7]);
    assert!(!report.has_failure());
}

/// Un index et `count` fichiers d'un même dossier, noms possédés.
fn many(count: usize) -> Vec<(String, u128)> {
    let name = |n: usize| match n {
        0 => "/nav/Default/Cache/Cache_Data/index".to_owned(),
        n => format!("/nav/Default/Cache/Cache_Data/f_{n:04}"),
    };
    (0..=count).map(|n| (name(n), n as u128 + 1)).collect()
}

/// Dans un gros dossier, sans aucun fichier bloqué : vu au plus tard un intervalle après, et
/// les processus ne sont pas relus à chaque fichier.
#[test]
fn browser_opened_in_the_middle_is_seen_within_one_interval() {
    let owned = many(3 * RECHECK_EVERY);
    let files: Vec<(&str, u128)> = owned.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    let middle = RECHECK_EVERY + 50;
    for browser in [Browser::OpenFrom(middle), Browser::UnreadableFrom(middle)] {
        let mut bench = bench(&files, browser);
        let report = bench.run(&files);
        let done = results(&report).iter().filter(|r| **r == DONE).count();
        assert_eq!(done, 2 * RECHECK_EVERY);
        assert_eq!(bench.env.looks.get(), 3);
        assert!(report.has_failure());
        bench.journal_is_true();
    }
}

/// Dossier devenu un lien depuis l'analyse : laissé, les autres continuent.
#[test]
fn unusable_folder_is_left() {
    let mut bench = bench(&FILES, Browser::Closed);
    bench.env.unusable = Some(abs("/nav/Default/Cache"));
    let left = ItemResult::CacheLeft(CacheLeft::Skipped(SkipReason::NotAFolder));
    let report = bench.run(&FILES);
    let expected = [left.clone(), left.clone(), left, DONE, DONE, DONE, DONE];
    assert_eq!(results(&report), expected);
}

/// Arrêt brutal au milieu, ou navigateur ouvert puis arrêt : la réconciliation retrouve ce
/// que montre le disque, sans rien inventer pour les fichiers laissés.
#[test]
fn halt_in_the_middle_is_reconciled() {
    for step in ["Planned", "Done"] {
        let mut bench = bench(&FILES, Browser::OpenFrom(3));
        bench.journal.halt_after = Some(step);
        let halted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bench.run(&FILES)));
        assert!(halted.is_err());
        bench.journal.halt_after = None;
        let records = bench.journal.records.clone();
        reconcile_all(&bench.store, &records, &mut bench.journal).unwrap();
        bench.journal_is_true();
    }
}
