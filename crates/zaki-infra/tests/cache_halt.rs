//! Mise de côté d'un cache de navigateur, coupée net dans un vrai processus : pendant l'écriture
//! de la liste du dossier, juste après, au milieu du déplacement (ADR 0010). Le faux profil de
//! Chrome, la quarantaine et les bases sont dans un dossier `tempfile` : aucun vrai profil n'est lu.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::{
    CacheLeft, EntryKind, Environment, Execution, FoundEntry, Journal, LockedQuarantine,
    Quarantine, QuarantineUnavailable, RestoreResult, builtin_rules, clean, prepare, prepare_purge,
    purge, quarantine_volume, restore, scan,
};
use zaki_domain::{Platform, Record, Rule};
use zaki_infra::{FsQuarantine, FsQuarantineStore, JournalFile, LockedFsQuarantine, StdFileSystem};

mod support;
use support::TestEnvironment;

/// Dans l'ordre du plan : le cache des pages, puis celui du code.
const PAGES: [&str; 9] = [
    "Cache/Cache_Data/index",
    "Cache/Cache_Data/data_0",
    "Cache/Cache_Data/data_1",
    "Cache/Cache_Data/data_2",
    "Cache/Cache_Data/data_3",
    "Cache/Cache_Data/f_000001",
    "Cache/Cache_Data/f_000002",
    "Cache/Cache_Data/f_000003",
    "Cache/Cache_Data/f_000004",
];
const CODE: [&str; 3] = [
    "Code Cache/js/index",
    "Code Cache/js/index-dir/the-real-index",
    "Code Cache/js/a_0",
];

fn env(base: &Path) -> TestEnvironment {
    let mut env = TestEnvironment::new(base);
    env.caches.local = Some(base.join("Local"));
    env.caches.roaming = Some(base.join("Roaming"));
    env
}

fn rules() -> Vec<Rule> {
    let mut rules = builtin_rules().unwrap();
    rules.retain(|rule| rule.id.0 == "chrome.cache");
    rules[0].platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
    rules
}

fn profile(base: &Path) -> PathBuf {
    base.join("Local/Google/Chrome/User Data/Default")
}

/// Le contenu de chaque fichier est son nom.
fn bench() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    for name in PAGES.iter().chain(&CODE).chain(&["Cookies"]) {
        let path = profile(&base).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, name).unwrap();
    }
    let list = r#"{"profile":{"info_cache":{"Default":{}}}}"#;
    fs::write(profile(&base).with_file_name("Local State"), list).unwrap();
    (dir, base)
}

/// Chaque fichier sous `dir`, avec son contenu.
fn files(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(dir).into_iter().flatten() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let content = fs::read_to_string(&path).unwrap();
            found.insert(path, content);
        }
    }
    found
}

/// La vraie quarantaine, dont le journal arrête le processus net.
struct Cut(Stop);
struct CutLocked(LockedFsQuarantine, Stop);
struct CutJournal(JournalFile, Stop, usize);

/// Code de sortie d'un arrêt net : rien n'est rangé ni écrit avant, comme si le processus était tué.
const CUT: i32 = 86;

/// Rang d'un enregistrement, l'en-tête étant le premier.
#[derive(Clone, Copy, Debug)]
enum Stop {
    After(usize),
    Before(usize),
}

impl CutLocked {
    fn wrap(
        &self,
        execution: Execution<JournalFile, FsQuarantineStore>,
    ) -> Execution<CutJournal, FsQuarantineStore> {
        Execution {
            name: execution.name,
            journal: CutJournal(execution.journal, self.1, 0),
            records: execution.records,
            store: execution.store,
        }
    }
}

impl Quarantine for Cut {
    type Locked = CutLocked;
    fn volume(&self, dir: &Path) -> io::Result<u64> {
        FsQuarantine.volume(dir)
    }
    fn lock(&self, dir: &Path) -> Result<CutLocked, QuarantineUnavailable> {
        Ok(CutLocked(FsQuarantine.lock(dir)?, self.0))
    }
    fn kind_of(&self, path: &Path) -> EntryKind {
        FsQuarantine.kind_of(path)
    }
}

impl LockedQuarantine for CutLocked {
    type Store = FsQuarantineStore;
    type Journal = CutJournal;
    fn executions(&self) -> io::Result<Vec<String>> {
        self.0.executions()
    }
    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>> {
        self.0.contents(name)
    }
    fn open(
        &self,
        name: &str,
    ) -> Result<Execution<CutJournal, FsQuarantineStore>, zaki_domain::Detail> {
        self.0.open(name).map(|execution| self.wrap(execution))
    }
    fn create(&self) -> io::Result<Execution<CutJournal, FsQuarantineStore>> {
        self.0.create().map(|execution| self.wrap(execution))
    }
    fn note_history(&self, name: &str, note: &zaki_domain::HistoryNote) -> std::io::Result<()> {
        self.0.note_history(name, note)
    }
    fn past_notes(&self, name: &str) -> Vec<Option<zaki_domain::HistoryNote>> {
        self.0.past_notes(name)
    }
}

impl Journal for CutJournal {
    fn append(&mut self, record: &Record) -> io::Result<()> {
        self.2 += 1;
        if matches!(self.1, Stop::Before(rank) if rank == self.2) {
            std::process::exit(CUT);
        }
        self.0.append(record)?;
        if matches!(self.1, Stop::After(rank) if rank == self.2) {
            std::process::exit(CUT);
        }
        Ok(())
    }
    fn still_on_disk(&self) -> io::Result<()> {
        self.0.still_on_disk()
    }
}

/// Sonde : met de côté le cache de l'essai `ZAKI_TEST_BENCH`, et s'arrête net à `ZAKI_TEST_STOP`.
#[test]
#[ignore = "sonde lancée par cut_run_never_gives_back_a_broken_cache"]
fn set_aside_until_cut() {
    let (Some(base), Ok(stop)) = (
        std::env::var_os("ZAKI_TEST_BENCH"),
        std::env::var("ZAKI_TEST_STOP"),
    ) else {
        return;
    };
    let (side, rank) = stop.split_once(' ').unwrap();
    let rank = rank.parse().unwrap();
    let stop = match side {
        "after" => Stop::After(rank),
        _ => Stop::Before(rank),
    };
    let (env, rules) = (env(Path::new(&base)), rules());
    let report = scan(&rules, &env, &StdFileSystem);
    let volume = quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = prepare(&report, volume).unwrap().plan.unwrap();
    assert_eq!(plan.entries().len(), PAGES.len() + CODE.len());
    let _ = clean(
        plan.approve(),
        &rules,
        &env,
        &Cut(stop),
        env.now(),
        &mut |_, _| {},
    );
    panic!("le processus devait s'arrêter avant");
}

fn cut_at(base: &Path, stop: Stop) {
    let stop = match stop {
        Stop::After(rank) => format!("after {rank}"),
        Stop::Before(rank) => format!("before {rank}"),
    };
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["set_aside_until_cut", "--exact", "--ignored", "--nocapture"])
        .env("ZAKI_TEST_BENCH", base)
        .env("ZAKI_TEST_STOP", &stop)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(CUT), "{stop} : {output:?}");
}

#[test]
fn cut_run_never_gives_back_a_broken_cache() {
    let pages = PAGES.len();
    // (arrêt, fichiers des pages de côté, fichiers du code de côté)
    let cuts = [
        // Pendant l'écriture de la liste des pages.
        (Stop::After(1 + pages / 2), 0, 0),
        // Juste après.
        (Stop::After(1 + pages), 0, 0),
        // Un fichier déplacé, sans issue écrite : l'index, puis un bloc.
        (Stop::Before(1 + pages + 1), 1, 0),
        (Stop::Before(1 + pages + 5), 5, 0),
        // Au milieu : index et blocs partis, fichiers séparés restés.
        (Stop::After(1 + pages + 5), 5, 0),
        // Pages finies, pendant la liste du second dossier, puis au milieu.
        (Stop::After(1 + 2 * pages + 2), pages, 0),
        (Stop::After(1 + 2 * pages + CODE.len() + 1), pages, 1),
    ];
    for (stop, pages_aside, code_aside) in cuts {
        for erased in [false, true] {
            let case = format!("{stop:?}, effacés {erased}");
            let (_dir, base) = bench();
            let (profile, env) = (profile(&base), env(&base));
            let whole = files(&profile);
            {
                let _spawning = support::no_spawn();
                cut_at(&base, stop);
            }
            let _guard = support::no_spawn();
            let aside = files(&env.quarantine().join("1/files"));
            assert_eq!(aside.len(), pages_aside + code_aside, "{case}");
            if erased {
                for name in PAGES[pages_aside..].iter().chain(&CODE[code_aside..]) {
                    fs::remove_file(profile.join(name)).unwrap();
                }
            }
            let before = files(&profile);

            let restored = restore("1", None, &env, &FsQuarantine, &mut |_, _| {}).unwrap();
            let after = files(&profile);
            if !erased {
                assert_eq!(after, whole, "{case}");
                assert!(!restored.has_failure(), "{case}");
                continue;
            }
            // Les pages reviennent toutes ou pas du tout ; de même pour le code.
            let all_pages = pages_aside == pages;
            let expected = whole.iter().filter(|(path, _)| {
                before.contains_key(*path) || (all_pages && path.starts_with(profile.join("Cache")))
            });
            let expected: BTreeMap<_, _> = expected
                .map(|(path, text)| (path.clone(), text.clone()))
                .collect();
            assert_eq!(after, expected, "{case}");
            assert!(restored.has_failure(), "{case}");
            let refused = RestoreResult::CacheLeft(CacheLeft::Incomplete);
            let refused = restored.items.iter().filter(|item| item.result == refused);
            let stays = if all_pages { code_aside } else { pages_aside };
            assert_eq!(refused.count(), stays, "{case}");

            // Ce qui reste de côté se supprime ; rien d'autre ne bouge.
            let mut prepared = prepare_purge("1", None, &env, &FsQuarantine).unwrap();
            assert_eq!(prepared.plan.is_some(), stays > 0, "{case}");
            if let Some(plan) = prepared.plan.take() {
                let done = purge(prepared, plan.approve(), &mut |_, _| {});
                assert_eq!((done.items.len(), done.stopped), (stays, None), "{case}");
            }
            assert!(
                files(&env.quarantine().join("1/files")).is_empty(),
                "{case}"
            );
            assert_eq!(files(&profile), after, "{case}");
        }
    }
}
