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
use crate::{QuarantineRefused, ScanIssue, Step};

/// Quand le navigateur de l'essai est ouvert.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Browser {
    Closed,
    /// Dès que ce nombre de fichiers est en quarantaine.
    OpenFrom(usize),
    /// Dès qu'il n'y a plus que ce nombre de fichiers en quarantaine.
    OpenUnder(usize),
    /// Dès cette lecture des processus.
    OpenAtLook(usize),
    /// Liste des processus illisible dès ce nombre.
    UnreadableFrom(usize),
}

/// Deux profils sous `/nav`, avec un dossier `Cache` et un dossier `Code Cache` chacun.
pub(crate) struct BrowserEnv {
    pub(crate) disk: Rc<RefCell<Disk>>,
    pub(crate) browser: Cell<Browser>,
    pub(crate) unusable: Option<PathBuf>,
    pub(crate) protected: Option<PathBuf>,
    /// Lectures des processus.
    pub(crate) looks: Cell<usize>,
}

impl BrowserEnv {
    pub(crate) fn new(disk: &Rc<RefCell<Disk>>, browser: Browser) -> Self {
        Self {
            disk: disk.clone(),
            browser: Cell::new(browser),
            unusable: None,
            protected: None,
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
            Browser::OpenUnder(count) => aside <= count,
            Browser::OpenAtLook(look) => self.looks.get() >= look,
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
        // Pas de racine unique, comme dans le vrai environnement.
        if var.is_browser() {
            return Err(ScanIssue {
                path: None,
                kind: crate::IssueKind::Skipped(SkipReason::Absent),
            });
        }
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
        match &self.protected {
            // L'ancêtre d'un chemin protégé n'est pas une racine acceptée.
            Some(path) => ProtectedPaths::new(vec![path.clone()], Vec::new()),
            None => Self::INNER().protected_paths(),
        }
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
    log: Log,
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
        log,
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
            &mut |step, _| self.log.borrow_mut().push(format!("progress {step:?}")),
        )
    }

    /// Le journal, relu, dit exactement ce que montre le disque.
    fn journal_is_true(&self) {
        let states = element_states(&self.journal.records).unwrap();
        let disk = self.store.disk.borrow();
        let mut aside: Vec<u64> = states
            .iter()
            .filter(|state| matches!(state.status, ElementStatus::InQuarantine { .. }))
            .map(|state| state.planned.item)
            .collect();
        aside.sort_unstable();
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
const OPEN: ItemResult = ItemResult::CacheLeft(CacheLeft::Skipped(SkipReason::Browser(
    BrowserSkip::BrowserOpen,
)));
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
        (
            Browser::OpenFrom(0),
            SkipReason::Browser(BrowserSkip::BrowserOpen),
        ),
        (
            Browser::UnreadableFrom(0),
            SkipReason::Browser(BrowserSkip::ProcessesUnreadable),
        ),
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
    // Rien du second dossier au journal : il ne compte pas comme touché.
    let planned = |record: &&Record| matches!(record, Record::Planned(_));
    assert_eq!(bench.journal.records.iter().filter(planned).count(), 4);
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
        // Une avant d'écrire la liste, puis une par intervalle.
        assert_eq!(bench.env.looks.get(), 4);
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

// Liste du dossier écrite avant son premier déplacement (ADR 0010).

/// Chaque dossier est noté en entier, une ligne synchronisée par fichier, avant que son premier
/// fichier ne bouge ; un autre dossier n'est pas noté en avance.
#[test]
fn whole_folder_is_noted_before_its_first_move() {
    // Les deux dossiers mêlés : l'ordre du plan ne garantit rien ici.
    let mut mixed = FILES;
    mixed.swap(1, 3);
    for files in [FILES, mixed] {
        let mut bench = bench(&files, Browser::Closed);
        assert_eq!(results(&bench.run(&files)), vec![DONE; 7]);
        let folder_of = |n: usize| match files[n].0 {
            path if path.contains("/Cache/") => 0,
            path if path.contains("/Code Cache/") => 1,
            _ => 2,
        };
        let (mut noted, mut moved) = ([0; 3], [0; 3]);
        let mut planned = bench
            .journal
            .records
            .iter()
            .filter_map(|record| match record {
                Record::Planned(planned) => Some(usize::try_from(planned.item).unwrap()),
                _ => None,
            });
        for line in bench.log.borrow().iter() {
            if line == "append+sync Planned" {
                noted[folder_of(planned.next().unwrap())] += 1;
            } else if let Some(item) = line.strip_prefix("move_in ") {
                let folder = folder_of(item.parse().unwrap());
                assert_eq!(noted[folder], [3, 3, 1][folder], "{line}");
                moved[folder] += 1;
                if folder == 0 && moved[0] == 1 {
                    assert_eq!(noted[1], 0, "le second dossier attend son tour");
                }
            }
        }
        assert_eq!((noted, moved), ([3, 3, 1], [3, 3, 1]));
        bench.journal_is_true();
    }
}

/// Un gros dossier prend du temps à noter : l'appelant est prévenu à chaque ligne.
#[test]
fn writing_the_list_reports_progress() {
    let mut bench = bench(&FILES[..3], Browser::Closed);
    bench.run(&FILES[..3]);
    let log = bench.log.borrow();
    let steps: Vec<_> = log
        .iter()
        .filter(|line| line.starts_with("progress"))
        .collect();
    let list = [Step::Preparing(0); 3];
    let moves = [1, 2, 3].map(Step::Done);
    let expected = list.iter().chain(&moves);
    let expected: Vec<_> = expected.map(|step| format!("progress {step:?}")).collect();
    assert_eq!(steps, expected.iter().collect::<Vec<_>>());
}

/// Dossier de cache introuvable : rien ne dit quoi noter avec le fichier. Il reste, et les
/// suivants aussi : ils partiraient peut-être sans leur index.
#[test]
fn file_without_its_cache_folder_stays() {
    let files = [
        ("/nav/Default/Autre/index", 9),
        FILES[1],
        FILES[2],
        FILES[6],
    ];
    let mut bench = bench(&files, Browser::Closed);
    let report = bench.run(&files);
    let lost = SkipReason::Unreadable(Cause::NotFound.into());
    let left = ItemResult::CacheLeft(CacheLeft::Skipped(lost));
    assert_eq!(results(&report), [left.clone(), left.clone(), left, DONE]);
    let planned = |r: &&Record| matches!(r, Record::Planned(_));
    assert_eq!(bench.journal.records.iter().filter(planned).count(), 1);
    bench.journal_is_true();
}

/// Écrire la liste prend du temps : les processus sont relus ensuite, avant tout déplacement.
#[test]
fn browser_opened_while_the_list_is_written() {
    let mut bench = bench(&FILES[..3], Browser::OpenAtLook(2));
    assert_eq!(results(&bench.run(&FILES[..3])), vec![OPEN; 3]);
    assert!(bench.store.disk.borrow().quarantine.is_empty());
    let kept = |record: &&Record| matches!(record, Record::NotExecuted { .. });
    assert_eq!(bench.journal.records.iter().filter(kept).count(), 3);
    bench.journal_is_true();
}

/// Le journal ne s'écrit plus pendant la liste, ou pour un fichier laissé : tout s'arrête, et
/// la réconciliation retrouve ce que montre le disque.
#[test]
fn journal_failure_around_the_list_stops_everything() {
    // En-tête, trois prévus, trois issues : pendant la liste, puis à la première ligne laissée.
    for (fail_at, browser, aside) in [(2, Browser::Closed, 0), (4, Browser::OpenAtLook(2), 0)] {
        let mut bench = bench(&FILES, browser);
        bench.journal.fail_at = Some(fail_at);
        let report = bench.run(&FILES);
        assert_eq!(results(&report), vec![ItemResult::NotStarted; 7]);
        assert!(report.stopped.is_some());
        assert_eq!(bench.store.disk.borrow().quarantine.len(), aside);
        bench.journal.fail_at = None;
        let records = bench.journal.records.clone();
        reconcile_all(&bench.store, &records, &mut bench.journal).unwrap();
        bench.journal_is_true();
    }
}

/// Ce que deviennent les fichiers restés à leur place après une interruption.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fate {
    Untouched,
    /// Le dernier, le plus souvent jamais tenté, effacé hors de Zaki : le cas des vrais navigateurs (essai n° 1).
    OneErased,
    /// De même, ou emportés par une mise de côté plus récente dont il ne reste rien.
    AllErased,
    /// Le navigateur a refait son index et remplacé les autres.
    Rebuilt,
}

/// Où l'interruption tombe.
#[derive(Clone, Copy, Debug)]
enum Halt {
    /// Arrêt brutal dès que le journal a ce nombre d'enregistrements.
    Record(usize),
    /// Arrêt brutal après cette étape du premier fichier, déplacé mais sans issue.
    Step(&'static str),
    /// Navigateur ouvert dès que ce nombre de fichiers est de côté.
    Opened(usize),
}

/// Une mise de côté du premier dossier, interrompue, puis reprise par les vraies commandes.
fn interrupted_run(halt: Halt, fate: Fate) -> (FakeQuarantine, Rc<RefCell<Disk>>, usize) {
    let browser = match halt {
        Halt::Opened(count) => Browser::OpenFrom(count),
        _ => Browser::Closed,
    };
    let mut bench = bench(&FILES[..3], browser);
    match halt {
        Halt::Record(count) => bench.journal.halt_at = Some(count),
        Halt::Step(step) => bench.store.halt_after = Some(step),
        // Un fichier bloqué fait relire les processus tout de suite.
        Halt::Opened(count) => bench.store.locked.push(abs(FILES[count].0)),
    }
    let halted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        bench.run(&FILES[..3]);
    }));
    assert_eq!(
        halted.is_err(),
        !matches!(halt, Halt::Opened(_)),
        "{halt:?}"
    );
    let disk = bench.store.disk.clone();
    let left: Vec<PathBuf> = disk.borrow().origin.keys().cloned().collect();
    let other = crate::execute::tests::identity(90);
    let mut now = disk.borrow_mut();
    match fate {
        Fate::Untouched => {}
        Fate::OneErased => drop(left.last().and_then(|path| now.origin.remove(path))),
        Fate::AllErased => now.origin.clear(),
        Fate::Rebuilt => {
            now.origin.clear();
            now.origin.insert(abs(FILES[0].0), other.clone());
            now.origin
                .insert(abs("/nav/Default/Cache/Cache_Data/f_9"), other);
        }
    }
    drop(now);
    let stored = Stored {
        records: bench.journal.disk.clone(),
        disk,
    };
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
    (quarantine, disk, left.len())
}

/// Pendant la liste, juste après, au milieu du déplacement, à la fin : la remise refuse ou
/// rend un cache complet, et ce qui reste de côté se supprime sans toucher au reste.
#[test]
fn interrupted_folder_comes_back_whole_or_not_at_all() {
    // En-tête, trois prévus, trois issues, fin.
    let mut halts: Vec<Halt> = (1..=8).map(Halt::Record).collect();
    halts.extend(["open", "move_in", "sync_dirs"].map(Halt::Step));
    halts.extend([1, 2].map(Halt::Opened));
    let whole: BTreeMap<PathBuf, TargetIdentity> = FILES[..3]
        .iter()
        .map(|(path, file)| (abs(path), crate::execute::tests::identity(*file)))
        .collect();
    let (mut refused, mut complete) = (0, 0);
    for halt in halts {
        for fate in [
            Fate::Untouched,
            Fate::OneErased,
            Fate::AllErased,
            Fate::Rebuilt,
        ] {
            let case = format!("{halt:?} {fate:?}");
            let (quarantine, disk, left_there) = interrupted_run(halt, fate);
            let env = BrowserEnv::new(&disk, Browser::Closed);
            let before = disk.borrow().clone();
            let report = put_back(&quarantine, &env, None).unwrap();
            let after = disk.borrow().clone();
            if after.origin != before.origin {
                // Quelque chose est revenu : alors tout y est, et rien ne reste de côté.
                assert_eq!(after.origin, whole, "{case}");
                assert!(after.quarantine.is_empty(), "{case}");
                complete += 1;
            } else if !before.quarantine.is_empty() {
                assert_eq!(after, before, "{case}");
                assert!(report.has_failure(), "{case}");
                refused += 1;
            }
            // Rien de changé à la place d'origine, ou tout est parti : la remise doit marcher.
            let intact = fate == Fate::Untouched || (left_there == 0 && fate != Fate::Rebuilt);
            if intact {
                assert_eq!(after.origin, whole, "{case}");
            }

            // La suppression, elle, reste possible dans tous les cas.
            let (quarantine, disk, _) = interrupted_run(halt, fate);
            let env = BrowserEnv::new(&disk, Browser::Closed);
            let origin = disk.borrow().origin.clone();
            let mut prepared = crate::prepare_purge("1", None, &env, &&quarantine).unwrap();
            if let Some(plan) = prepared.plan.take() {
                let report = crate::purge(prepared, plan.approve(), &mut |_, _| {});
                assert_eq!(report.stopped, None, "{case}");
            }
            assert!(disk.borrow().quarantine.is_empty(), "{case}");
            assert_eq!(disk.borrow().origin, origin, "{case}");
        }
    }
    assert!(refused > 0 && complete > 0, "{refused} {complete}");
}

// Remise en place.

use crate::command::ExecutionRefused;
use crate::command::tests::{FakeQuarantine, Stored};
use crate::restore::tests::{finished, records};
use crate::{RestoreReport, RestoreResult, Selector, restore};

/// Tous les fichiers de `files`, mis de côté par une exécution « 1 » terminée.
fn aside(files: &[(&str, u128)]) -> Stored {
    let numbered = files.iter().zip(0..);
    let items: Vec<_> = numbered
        .map(|((path, file), n)| (n, *path, *file))
        .collect();
    let stored = finished(&items);
    for record in stored.records.borrow_mut().iter_mut() {
        if let Record::Planned(planned) = record
            && planned.origin.starts_with(abs("/nav"))
        {
            planned.rule_id = chrome().id;
        }
    }
    stored
}

fn put_back(
    quarantine: &FakeQuarantine,
    env: &BrowserEnv,
    items: Option<&[Selector]>,
) -> Result<RestoreReport, ExecutionRefused> {
    restore("1", items, env, &quarantine, &mut |_, _| {})
}

/// `(numéro, issue)` dans l'ordre où les éléments ont été traités.
fn outcomes(report: &RestoreReport) -> Vec<(u64, RestoreResult)> {
    let one = |item: &crate::RestoredItem| (item.item, item.result.clone());
    report.items.iter().map(one).collect()
}

const BACK: RestoreResult = RestoreResult::Restored { modified: false };

fn left(reason: CacheLeft) -> RestoreResult {
    RestoreResult::CacheLeft(reason)
}

#[test]
fn whole_folders_come_back_index_last() {
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES));
    let env = BrowserEnv::new(&disk, Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    let order = [1, 2, 0, 5, 3, 4, 6].map(|item| (item, BACK));
    assert_eq!(outcomes(&report), order);
    assert!(!report.has_failure());
    assert!(disk.borrow().quarantine.is_empty());
    // Recommencer ne change rien.
    let again = put_back(&quarantine, &env, None).unwrap();
    assert!(!again.has_failure());
}

/// Chaque raison de refuser le premier dossier : rien n'en bouge, rien au journal pour lui.
/// L'autre dossier et l'autre règle reviennent.
#[test]
fn refused_folder_stays_whole_and_the_rest_comes_back() {
    type Spoil = fn(&Stored, &mut BrowserEnv);
    let cases: [(CacheLeft, Spoil); 7] = [
        (CacheLeft::Rebuilt, |stored, _| {
            let index = abs(FILES[0].0);
            let new = crate::execute::tests::identity(90);
            stored.disk.borrow_mut().origin.insert(index, new);
        }),
        // Un autre fichier que l'index suffit.
        (CacheLeft::Rebuilt, |stored, _| {
            let other = abs(FILES[2].0);
            let new = crate::execute::tests::identity(90);
            stored.disk.borrow_mut().origin.insert(other, new);
        }),
        (CacheLeft::PartlyPurged, |stored, _| {
            let identity = crate::execute::tests::identity(FILES[1].1);
            let mut records = stored.records.borrow_mut();
            records.push(Record::SchemaRaised);
            records.push(Record::PurgePlanned { item: 1, identity });
            records.push(Record::Purged { item: 1 });
            stored.disk.borrow_mut().quarantine.remove(&1);
        }),
        // Disparu de la quarantaine sans que le journal le sache.
        (CacheLeft::Incomplete, |stored, _| {
            stored.disk.borrow_mut().quarantine.remove(&2);
        }),
        // Remplacé par autre chose qu'un fichier.
        (CacheLeft::Incomplete, |stored, _| {
            stored.disk.borrow_mut().quarantine.remove(&2);
            stored.disk.borrow_mut().substitutes.insert(2);
        }),
        (CacheLeft::Skipped(SkipReason::NotAFolder), |_, env| {
            env.unusable = Some(abs("/nav/Default/Cache"));
        }),
        // L'élément 0 aussi disparaît : l'index manque.
        (CacheLeft::Incomplete, |stored, _| {
            stored.disk.borrow_mut().quarantine.remove(&0);
        }),
    ];
    for (reason, spoil) in cases {
        let stored = aside(&FILES);
        let mut env = BrowserEnv::new(&stored.disk, Browser::Closed);
        spoil(&stored, &mut env);
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
        let before = disk.borrow().quarantine.len();
        let report = put_back(&quarantine, &env, None).unwrap();
        for (item, result) in outcomes(&report) {
            let expected = match item {
                1 if reason == CacheLeft::PartlyPurged => {
                    RestoreResult::NotRestorable(ElementStatus::Purged { found_gone: false })
                }
                0..=2 => left(reason.clone()),
                _ => BACK,
            };
            assert_eq!(result, expected, "{item} {reason:?}");
        }
        assert!(report.has_failure(), "code 3");
        assert_eq!(disk.borrow().quarantine.len(), before - 4, "{reason:?}");
        let touched =
            |record: &Record| matches!(record, Record::RestorePlanned { item: 0..=2, .. });
        assert!(!records(&quarantine).iter().any(touched));
    }
}

/// Navigateur ouvert, ou processus illisibles : ses deux dossiers restent, l'autre règle revient.
#[test]
fn open_browser_gets_nothing_back() {
    for (browser, reason) in [
        (
            Browser::OpenFrom(0),
            SkipReason::Browser(BrowserSkip::BrowserOpen),
        ),
        (
            Browser::UnreadableFrom(0),
            SkipReason::Browser(BrowserSkip::ProcessesUnreadable),
        ),
    ] {
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES));
        let env = BrowserEnv::new(&disk, browser);
        let report = put_back(&quarantine, &env, None).unwrap();
        let stays = left(CacheLeft::Skipped(reason));
        for (item, result) in outcomes(&report) {
            assert_eq!(result, if item == 6 { BACK } else { stays.clone() });
        }
        assert!(report.has_failure());
        assert_eq!(disk.borrow().quarantine.len(), 6);
    }
}

/// Ouvert pendant la remise : vu avant l'index, qui reste de côté. Navigateur refermé sans
/// avoir rien écrit, la même commande termine.
#[test]
fn browser_opened_before_the_index_then_closed() {
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..3]));
    let env = BrowserEnv::new(&disk, Browser::OpenUnder(1));
    let report = put_back(&quarantine, &env, None).unwrap();
    let open = left(CacheLeft::Skipped(SkipReason::Browser(
        BrowserSkip::BrowserOpen,
    )));
    assert_eq!(outcomes(&report), [(1, BACK), (2, BACK), (0, open)]);
    env.browser.set(Browser::Closed);
    // Nommer ce qui reste, c'est nommer tout ce qui est encore de côté.
    let rest = put_back(&quarantine, &env, Some(&[Selector::Item(0)])).unwrap();
    assert_eq!(outcomes(&rest), [(0, BACK)]);
    // De même en relançant sans rien nommer.
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..3]));
    let env = BrowserEnv::new(&disk, Browser::OpenUnder(1));
    put_back(&quarantine, &env, None).unwrap();
    env.browser.set(Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    let already = RestoreResult::AlreadyRestored;
    assert_eq!(
        outcomes(&report),
        [(1, already.clone()), (2, already), (0, BACK)]
    );
    assert!(!report.has_failure());
}

/// Un fichier qui ne revient pas arrête son dossier, sans l'index ; les autres reviennent.
#[test]
fn failure_in_the_middle_keeps_the_index_aside() {
    let mut files = FILES;
    files[1].0 = "/nav/Default/Cache/Cache_Data/z/f_0";
    files.swap(1, 2);
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&files));
    let link = abs("/nav/Default/Cache/Cache_Data/z");
    disk.borrow_mut().link_dirs.insert(link);
    let env = BrowserEnv::new(&disk, Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    let done = outcomes(&report);
    assert_eq!(done[0], (1, BACK));
    assert!(matches!(done[1], (2, RestoreResult::Failed(_))), "{done:?}");
    assert_eq!(done[2], (0, left(CacheLeft::Stopped)));
    assert!(done[3..].iter().all(|(_, result)| *result == BACK));
    assert_eq!(disk.borrow().quarantine.len(), 2);
}

/// Arrêt brutal après chaque étape : la commande suivante réconcilie, puis termine.
#[test]
fn halt_while_putting_back_is_resumed() {
    for step in ["open_destination", "move_out"] {
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES));
        let env = BrowserEnv::new(&disk, Browser::Closed);
        quarantine.halt_after.set(Some(step));
        let halted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            put_back(&quarantine, &env, None).map(|_| ())
        }));
        assert!(halted.is_err());
        quarantine.halt_after.set(None);
        let report = put_back(&quarantine, &env, None).unwrap();
        assert!(!report.has_failure(), "{step}: {:?}", outcomes(&report));
        assert!(disk.borrow().quarantine.is_empty());
        assert_eq!(disk.borrow().origin.len(), FILES.len());
    }
}

/// Une partie d'un dossier : refusé avant toute action. Le dossier entier, la règle ou un
/// fichier d'une autre règle passent.
#[test]
fn part_of_a_folder_is_refused() {
    let item = Selector::Item;
    for (selection, whole) in [
        (vec![item(1)], false),
        (vec![item(0)], false),
        (vec![Selector::Range(1, 5)], false),
        (vec![item(6), item(3), item(4)], false),
        (vec![item(2), item(0), item(1)], true),
        (vec![Selector::Range(0, 2)], true),
        (vec![Selector::Rule("chrome.cache".into())], true),
        (vec![item(6)], true),
    ] {
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES));
        let env = BrowserEnv::new(&disk, Browser::Closed);
        let result = put_back(&quarantine, &env, Some(&selection));
        if whole {
            assert!(!result.unwrap().has_failure(), "{selection:?}");
        } else {
            let refused = ExecutionRefused::PartialCache(chrome().id);
            assert_eq!(result.unwrap_err(), refused, "{selection:?}");
            assert_eq!(disk.borrow().quarantine.len(), FILES.len());
        }
    }
}

/// Le journal n'est pas fiable : une autre règle notée ne contourne pas les conditions.
#[test]
fn noted_rule_does_not_bypass_the_conditions() {
    let stored = aside(&FILES[..3]);
    for record in stored.records.borrow_mut().iter_mut() {
        if let Record::Planned(planned) = record {
            planned.rule_id = RuleId("temp.user".into());
        }
    }
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
    let env = BrowserEnv::new(&disk, Browser::OpenFrom(0));
    let report = put_back(&quarantine, &env, None).unwrap();
    let open = left(CacheLeft::Skipped(SkipReason::Browser(
        BrowserSkip::BrowserOpen,
    )));
    assert!(outcomes(&report).iter().all(|(_, result)| *result == open));
    let refused = put_back(&quarantine, &env, Some(&[Selector::Item(1)]));
    assert!(matches!(refused, Err(ExecutionRefused::PartialCache(_))));
}

/// Remise coupée avant l'index, puis un fichier déjà revenu disparaît ou est remplacé : l'index
/// ne revient pas seul.
#[test]
fn resumed_cache_must_still_hold_what_came_back() {
    for replaced in [false, true] {
        let stored = aside(&FILES[..3]);
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
        let env = BrowserEnv::new(&disk, Browser::OpenUnder(1));
        put_back(&quarantine, &env, None).unwrap();
        env.browser.set(Browser::Closed);
        let origin = abs(FILES[1].0);
        disk.borrow_mut().origin.remove(&origin).unwrap();
        if replaced {
            let other = crate::execute::tests::identity(90);
            disk.borrow_mut().origin.insert(origin, other);
        }
        let report = put_back(&quarantine, &env, None).unwrap();
        let index = outcomes(&report).pop().unwrap();
        assert_eq!(index, (0, left(CacheLeft::Incomplete)));
        assert!(report.has_failure());
    }
}

/// Le journal d'une mise de côté, dont chaque élément reçoit aussi `ending`.
fn ended(files: &[(&str, u128)], ending: fn(u64, TargetIdentity) -> Vec<Record>) -> Stored {
    let stored = aside(files);
    for ((_, file), item) in files.iter().zip(0..) {
        let identity = crate::execute::tests::identity(*file);
        stored.records.borrow_mut().extend(ending(item, identity));
        stored.disk.borrow_mut().quarantine.remove(&item);
    }
    stored
}

/// Aucun fichier n'a quitté sa place : chaque élément a échoué.
fn nothing_moved(files: &[(&str, u128)]) -> Stored {
    let stored = aside(files);
    for record in stored.records.borrow_mut().iter_mut() {
        if let Record::Done { item } = *record {
            let reason = zaki_domain::Failure::Locked;
            *record = Record::Failed { item, reason };
        }
    }
    stored.disk.borrow_mut().quarantine.clear();
    stored
}

/// Une exécution plus récente a vidé le même dossier, quoi que ses fichiers soient devenus, ou
/// ne se lit pas : l'ancienne, qui peut n'en avoir pris qu'une partie, ne revient pas.
#[test]
fn older_cache_never_replaces_a_newer_one() {
    let same = &FILES[..2];
    let restored = |item, identity| {
        vec![
            Record::RestorePlanned { item, identity },
            Record::Restored { item },
        ]
    };
    let missing = |item, identity| {
        vec![
            Record::RestorePlanned { item, identity },
            Record::RestoreMissing { item },
        ]
    };
    let purged = |item, identity| {
        let mut records = vec![
            Record::PurgePlanned { item, identity },
            Record::Purged { item },
        ];
        if item == 0 {
            records.insert(0, Record::SchemaRaised);
        }
        records
    };
    let truncated = aside(same);
    truncated.records.borrow_mut().clear();
    let nothing = aside(&[]);
    let taken = || Some(CacheLeft::Newer);
    let doubt = || Some(CacheLeft::NewerUnreadable);
    let other = || Some(aside(&FILES[3..]));
    let unlisted = aside(&[]);
    unlisted.records.borrow_mut().clear();
    type Case = (&'static str, Vec<Option<Stored>>, Option<CacheLeft>);
    let mut cases: Vec<Case> = vec![
        ("de côté", vec![Some(aside(same))], taken()),
        ("purgée", vec![Some(ended(same, purged))], taken()),
        ("restaurée", vec![Some(ended(same, restored))], taken()),
        ("introuvable", vec![Some(ended(same, missing))], taken()),
        ("illisible", vec![None], doubt()),
        ("journal vidé", vec![Some(truncated)], doubt()),
        ("la troisième", vec![other(), Some(aside(same))], taken()),
        ("la deuxième", vec![Some(aside(same)), other()], taken()),
        (
            "illisible puis prise",
            vec![None, Some(aside(same))],
            taken(),
        ),
        (
            "prise puis illisible",
            vec![Some(aside(same)), None],
            taken(),
        ),
        ("illisible puis autre dossier", vec![None, other()], doubt()),
        ("autre dossier", vec![other()], None),
        ("rien de déplacé", vec![Some(nothing_moved(same))], None),
        ("sans élément", vec![Some(nothing)], None),
        ("journal et dossier vides", vec![Some(unlisted)], None),
    ];
    if cfg!(windows) {
        let other_case = [("/NAV/default/CACHE/Cache_Data/index", 1)];
        cases.push(("autre casse", vec![Some(aside(&other_case))], taken()));
    }
    for (case, newer, refused) in cases {
        let (quarantine, _) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..3]));
        for (stored, name) in newer.into_iter().zip(["2", "3"]) {
            quarantine
                .executions
                .borrow_mut()
                .insert(name.into(), stored);
        }
        let env = BrowserEnv::new(&Rc::default(), Browser::Closed);
        let report = put_back(&quarantine, &env, None).unwrap();
        let expected = refused.map_or(BACK, left);
        let done = outcomes(&report);
        assert_eq!(done.len(), 3, "{case}");
        for (_, result) in done {
            assert_eq!(result, expected, "{case}");
        }
    }
}

/// Le contenu d'une exécution au journal vide ne se lit pas : dans le doute, rien.
#[test]
fn unreadable_contents_next_to_an_empty_journal_are_doubtful() {
    let (quarantine, _) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..3]));
    let empty = aside(&[]);
    quarantine
        .executions
        .borrow_mut()
        .insert("2".into(), Some(empty));
    quarantine.contents_fail.set(true);
    let env = BrowserEnv::new(&Rc::default(), Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    assert_eq!(outcomes(&report)[0], (1, left(CacheLeft::NewerUnreadable)));
}

/// Un premier dossier déjà revenu ne dispense pas de contrôler le second.
#[test]
fn folder_still_aside_is_compared_after_the_first_came_back() {
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..6]));
    let env = BrowserEnv::new(&disk, Browser::OpenUnder(3));
    put_back(&quarantine, &env, None).unwrap();
    assert_eq!(disk.borrow().quarantine.len(), 3);
    env.browser.set(Browser::Closed);
    let newer = Some(aside(&FILES[3..6]));
    quarantine.executions.borrow_mut().insert("2".into(), newer);
    let report = put_back(&quarantine, &env, None).unwrap();
    let refused = left(CacheLeft::Newer);
    let count = |wanted: &RestoreResult| {
        outcomes(&report)
            .iter()
            .filter(|(_, result)| result == wanted)
            .count()
    };
    assert_eq!(
        (count(&refused), count(&RestoreResult::AlreadyRestored)),
        (3, 3)
    );
}

/// Une exécution plus ancienne ne gêne pas ; une liste illisible, si.
#[test]
fn older_executions_do_not_matter_but_an_unreadable_list_does() {
    // Deux dossiers : le doute vaut pour chacun.
    let (quarantine, _) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..6]));
    let older = Some(aside(&FILES[..2]));
    quarantine.executions.borrow_mut().insert("0".into(), older);
    let env = BrowserEnv::new(&Rc::default(), Browser::Closed);
    // Deux lectures avant celle-ci : la réconciliation, puis le choix de l'exécution.
    quarantine.lists_left.set(2);
    let report = put_back(&quarantine, &env, None).unwrap();
    let doubt = left(CacheLeft::NewerUnreadable);
    let done = outcomes(&report);
    assert_eq!(done.len(), 6);
    assert!(done.iter().all(|(_, result)| *result == doubt), "{done:?}");
    quarantine.lists_left.set(usize::MAX);
    assert!(!put_back(&quarantine, &env, None).unwrap().has_failure());
}

/// Un fichier bloqué à la mise de côté est resté à sa place : il doit y être encore, inchangé.
#[test]
fn file_left_in_place_must_still_be_there() {
    let kept = crate::execute::tests::identity(FILES[1].1);
    let other = crate::execute::tests::identity(90);
    for (now_there, whole) in [(Some(kept), true), (Some(other), false), (None, false)] {
        let stored = aside(&FILES[..3]);
        stored.disk.borrow_mut().quarantine.remove(&1);
        for record in stored.records.borrow_mut().iter_mut() {
            if *record == (Record::Done { item: 1 }) {
                let reason = zaki_domain::Failure::Locked;
                *record = Record::Failed { item: 1, reason };
            }
        }
        if let Some(identity) = now_there {
            let origin = abs(FILES[1].0);
            stored.disk.borrow_mut().origin.insert(origin, identity);
        }
        let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
        let env = BrowserEnv::new(&disk, Browser::Closed);
        let report = put_back(&quarantine, &env, None).unwrap();
        let expected = if whole {
            BACK
        } else {
            left(CacheLeft::Incomplete)
        };
        assert_eq!(outcomes(&report), [(2, expected.clone()), (0, expected)]);
    }
}

/// Un fichier modifié en quarantaine puis revenu ne bloque pas la reprise : c'est bien lui.
#[test]
fn resume_accepts_a_file_that_came_back_modified() {
    let stored = aside(&FILES[..3]);
    let modified = crate::execute::tests::identity(90);
    stored.disk.borrow_mut().quarantine.insert(1, modified);
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
    let env = BrowserEnv::new(&disk, Browser::OpenUnder(1));
    let first = put_back(&quarantine, &env, None).unwrap();
    let flagged = RestoreResult::Restored { modified: true };
    assert_eq!(outcomes(&first)[0], (1, flagged));
    env.browser.set(Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    assert_eq!(outcomes(&report).pop(), Some((0, BACK)));
}

/// Gros dossier : le navigateur ouvert en route est vu au plus tard un intervalle après.
#[test]
fn browser_opened_while_a_big_folder_comes_back() {
    let owned = many(3 * RECHECK_EVERY);
    let files: Vec<(&str, u128)> = owned.iter().map(|(p, f)| (p.as_str(), *f)).collect();
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&files));
    let opened = files.len() - RECHECK_EVERY - 50;
    let env = BrowserEnv::new(&disk, Browser::OpenUnder(opened));
    let report = put_back(&quarantine, &env, None).unwrap();
    let back = outcomes(&report).iter().filter(|(_, r)| *r == BACK).count();
    assert_eq!(back, 2 * RECHECK_EVERY);
    assert!(report.has_failure());
}

/// Introuvable ou remplacé d'après le journal lui-même : le dossier n'est plus entier.
#[test]
fn unsettled_item_in_the_journal_keeps_the_folder() {
    let stored = aside(&FILES[..3]);
    let identity = crate::execute::tests::identity(FILES[1].1);
    stored.disk.borrow_mut().quarantine.remove(&1);
    let planned = Record::RestorePlanned { item: 1, identity };
    let missing = Record::RestoreMissing { item: 1 };
    stored.records.borrow_mut().extend([planned, missing]);
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), stored);
    let env = BrowserEnv::new(&disk, Browser::Closed);
    let report = put_back(&quarantine, &env, None).unwrap();
    let gone = RestoreResult::NotRestorable(ElementStatus::Missing);
    let incomplete = left(CacheLeft::Incomplete);
    let expected = [(1, gone), (2, incomplete.clone()), (0, incomplete)];
    assert_eq!(outcomes(&report), expected);
}

/// Origine ou quarantaine illisible, ou règle du navigateur absente : dans le doute, rien.
#[test]
fn doubt_keeps_the_folder() {
    let stored = aside(&FILES[..3]);
    let records = stored.records.borrow().clone();
    let states = element_states(&records).unwrap();
    let env = BrowserEnv::new(&stored.disk, Browser::Closed);
    let mut store = FakeStore::new(&Log::default(), &[]);
    store.disk = stored.disk.clone();
    let leave = |rules: &[Rule], store: &FakeStore| {
        Caches::group(&states, &records, rules, &env).leave(&states[1], rules, &env, store)
    };
    assert_eq!(leave(&[chrome()], &store), None);
    let unknown = CacheLeft::Skipped(SkipReason::Browser(BrowserSkip::ProcessesUnreadable));
    assert_eq!(leave(&[], &store), Some(unknown));
    store.unreadable_origins = true;
    let left = leave(&[chrome()], &store);
    assert!(matches!(
        left,
        Some(CacheLeft::Skipped(SkipReason::Unreadable(_)))
    ));
}

/// Racine protégée : rien n'en part, rien n'y revient.
#[test]
fn protected_cache_folder_is_refused() {
    let hidden = Some(abs("/nav/Default/Cache/Cache_Data/z"));
    let mut bench = bench(&FILES[..3], Browser::Closed);
    bench.env.protected = hidden.clone();
    let protected = ItemResult::Ignored(zaki_domain::IgnoreReason::Protected);
    assert_eq!(results(&bench.run(&FILES[..3]))[0], protected);
    assert!(bench.store.disk.borrow().quarantine.is_empty());
    let (quarantine, disk) = crate::restore::tests::bench(&Log::default(), aside(&FILES[..3]));
    let mut env = BrowserEnv::new(&disk, Browser::Closed);
    env.protected = hidden;
    let report = put_back(&quarantine, &env, None).unwrap();
    assert_eq!(outcomes(&report)[0], (1, RestoreResult::Refused));
    assert_eq!(disk.borrow().quarantine.len(), 3);
}

/// Purger condamne ce qui reste de côté d'un cache qui pouvait encore revenir, que ce reste ait
/// été choisi ou non. Un cache déjà perdu ne l'est pas une seconde fois.
#[test]
fn a_purge_says_when_it_condemns_the_rest_of_a_cache() {
    use crate::execute::tests::{PurgeFault, identity};
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Second {
        Intact,
        Unreadable,
        Replaced,
        Gone,
        NotAFile,
    }
    let first_and_second = [Selector::Item(0), Selector::Item(1)];
    let first = [Selector::Item(0)];
    let second = [Selector::Item(1)];
    let other_rule = [Selector::Item(6)];
    let everything = [Selector::Rule("chrome.cache".into())];
    for (state, items, said) in [
        (Second::Intact, None, false),
        (Second::Intact, Some(&everything[..]), false),
        (Second::Intact, Some(&other_rule[..]), false),
        (Second::Intact, Some(&first[..]), true),
        // Choisi, mais il restera : c'est le cas que la v0.4 taisait.
        (Second::Unreadable, None, true),
        (Second::Unreadable, Some(&everything[..]), true),
        (Second::Replaced, None, true),
        (Second::Replaced, Some(&everything[..]), true),
        // Rien de ce cache n'est au plan.
        (Second::Unreadable, Some(&second[..]), false),
        // Il manquait déjà : ce cache ne pouvait plus revenir.
        (Second::Gone, None, false),
        (Second::Gone, Some(&first_and_second[..]), false),
        (Second::NotAFile, None, false),
        (Second::NotAFile, Some(&first_and_second[..]), false),
    ] {
        let log = Log::default();
        let (quarantine, disk) = crate::restore::tests::bench(&log, aside(&FILES));
        match state {
            Second::Intact => {}
            Second::Unreadable => quarantine.purge_fault.set(PurgeFault::Unreadable(1)),
            Second::Replaced => {
                disk.borrow_mut().quarantine.insert(1, identity(99));
            }
            Second::Gone | Second::NotAFile => {
                disk.borrow_mut().quarantine.remove(&1);
                if state == Second::NotAFile {
                    disk.borrow_mut().substitutes.insert(1);
                }
            }
        }
        let env = BrowserEnv::new(&disk, Browser::Closed);
        let prepared = crate::prepare_purge("1", items, &env, &&quarantine).unwrap();
        assert_eq!(prepared.partial_cache, said, "{state:?} {items:?}");
    }
}
