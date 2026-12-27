//! Grandes exécutions : sélection partielle, places reprises et processus tué en route.
//! 2 000 fichiers fabriqués dans un dossier `tempfile` ; aucun vrai cache n'est lu.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use zaki_application::{
    Environment, PurgeReport, PurgeResult, RestoreReport, RestoreResult, Selector, Step,
    builtin_rules, clean, list, prepare, prepare_purge, purge, quarantine_volume, restore, scan,
};
use zaki_domain::{ElementStatus, Platform, RootVar, Rule, RuleId, element_states};
use zaki_infra::{FsQuarantine, JournalFile, StdFileSystem};

mod support;
use support::TestEnvironment;

const COUNT: usize = 2_000;
const CACHE: &str = "test.cache";
/// Éléments traités quand le processus est tué, au plus tôt.
const KILLED_AFTER: usize = 700;

/// `temp.user` et la même règle sur un cache d'essai.
fn rules() -> [Rule; 2] {
    let user = builtin_rules().unwrap().remove(0);
    let mut cache = user.clone();
    cache.id = RuleId(CACHE.into());
    cache.root = RootVar::NpmCache;
    cache.platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
    [user, cache]
}

struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

fn env(base: &Path) -> TestEnvironment {
    let mut env = TestEnvironment::new(base);
    env.caches.local = Some(base.join("Local"));
    env
}

/// `count` fichiers, la moitié dans chaque racine ; le contenu de chacun est son numéro.
fn bench(count: usize) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    for n in 0..count {
        let root = ["root", "Local/npm-cache/_cacache"][n % 2];
        let folder = base.join(root).join(format!("d{}", n % 16));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{n}.tmp")), n.to_string()).unwrap();
    }
    Bench { _dir: dir, base }
}

fn clean_all(base: &Path, progress: &mut dyn FnMut(Step, usize)) {
    let (env, rules) = (env(base), rules());
    let report = scan(&rules, &env, &StdFileSystem);
    let volume = quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = prepare(&report, volume).unwrap().plan.unwrap().approve();
    let cleaned = clean(plan, &rules, &env, &FsQuarantine, env.now(), progress).unwrap();
    assert!(!cleaned.has_failure());
}

fn restore_some(
    base: &Path,
    selectors: Option<&[Selector]>,
    progress: &mut dyn FnMut(Step, usize),
) -> RestoreReport {
    restore("1", selectors, &env(base), &FsQuarantine, progress).unwrap()
}

fn purge_some(
    base: &Path,
    selectors: Option<&[Selector]>,
    progress: &mut dyn FnMut(Step, usize),
) -> PurgeReport {
    let mut prepared = prepare_purge("1", selectors, &env(base), &FsQuarantine).unwrap();
    let approved = prepared.plan.take().unwrap().approve();
    purge(prepared, approved, progress)
}

/// Contenu et chemin de chaque fichier sous `dir`.
fn files(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return found;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.insert(fs::read_to_string(&path).unwrap(), path);
        }
    }
    found
}

#[derive(Debug, Default, PartialEq, Eq)]
struct States {
    in_quarantine: BTreeSet<u64>,
    at_origin: BTreeSet<u64>,
    purged: BTreeSet<u64>,
}

impl Bench {
    fn origins(&self) -> BTreeMap<String, PathBuf> {
        let mut origins = files(&self.base.join("root"));
        origins.extend(files(&self.base.join("Local")));
        origins
    }

    /// États du journal, chacun vérifié sur le disque, contenu compris. Aucun contenu
    /// n'est perdu hors des éléments purgés.
    fn states(&self, count: usize) -> States {
        let execution = env(&self.base).quarantine().join("1");
        let records = JournalFile::read(&execution).unwrap().records;
        let (origins, kept) = (self.origins(), files(&execution.join("files")));
        let mut states = States::default();
        for element in element_states(&records).unwrap() {
            let (item, origin) = (element.planned.item, element.planned.origin);
            let content = origin.file_stem().unwrap().to_str().unwrap();
            let place = execution.join("files").join(item.to_string());
            let there = (origins.get(content), kept.get(content));
            let set = match element.status {
                ElementStatus::InQuarantine { .. } => {
                    assert_eq!(there, (None, Some(&place)), "{item}");
                    &mut states.in_quarantine
                }
                ElementStatus::Restored | ElementStatus::NotMoved => {
                    assert_eq!(there, (Some(&origin), None), "{item}");
                    &mut states.at_origin
                }
                ElementStatus::Purged { .. } => {
                    assert_eq!(there, (None, None), "{item}");
                    &mut states.purged
                }
                other => panic!("{item} : {other:?}"),
            };
            set.insert(item);
        }
        assert_eq!(origins.len() + kept.len() + states.purged.len(), count);
        states
    }

    /// Numéros des éléments de la règle du cache.
    fn of_cache(&self) -> BTreeSet<u64> {
        let execution = env(&self.base).quarantine().join("1");
        let states = element_states(&JournalFile::read(&execution).unwrap().records).unwrap();
        let cache = states.iter().filter(|s| s.planned.rule_id.0 == CACHE);
        cache.map(|state| state.planned.item).collect()
    }
}

/// Une plage revient, une règle est purgée, puis le reste revient.
#[test]
fn restore_part_purge_part_then_rest() {
    let bench = bench(COUNT);
    let _no_spawn = support::no_spawn();
    let total = COUNT as u64;
    let mut steps = Vec::new();
    clean_all(&bench.base, &mut |done, of| steps.push((done, of)));
    let expected = |count: usize| {
        (1..=count)
            .map(|done| (Step::Done(done), count))
            .collect::<Vec<_>>()
    };
    assert_eq!(steps, expected(COUNT), "avancement");
    let all: BTreeSet<u64> = (0..total).collect();
    let state = bench.states(COUNT);
    assert_eq!(state.in_quarantine, all);

    // À cheval sur les deux règles.
    let range: BTreeSet<u64> = (800..=1_199).collect();
    steps.clear();
    let selector = [Selector::Range(800, 1_199)];
    let restored = restore_some(&bench.base, Some(&selector), &mut |done, of| {
        steps.push((done, of));
    });
    assert!(!restored.has_failure());
    assert_eq!(steps, expected(range.len()), "avancement");
    let state = bench.states(COUNT);
    assert_eq!(state.at_origin, range);
    assert_eq!(state.in_quarantine, &all - &range);

    let cache = bench.of_cache();
    assert_eq!(cache.len(), COUNT / 2);
    assert!(!cache.is_disjoint(&range) && !range.is_subset(&cache));
    let purged_items = &cache - &range;
    steps.clear();
    let selector = [Selector::Rule(CACHE.into())];
    let purged = purge_some(&bench.base, Some(&selector), &mut |done, of| {
        steps.push((done, of));
    });
    assert!(!purged.has_failure());
    let done = |r: &PurgeResult| matches!(r, PurgeResult::Purged { .. });
    assert!(purged.items.iter().all(|item| done(&item.result)));
    assert_eq!(steps, expected(purged_items.len()), "avancement");
    let state = bench.states(COUNT);
    assert_eq!(state.purged, purged_items);
    assert_eq!(state.at_origin, range);

    let restored = restore_some(&bench.base, None, &mut |_, _| {});
    assert!(!restored.has_failure());
    let state = bench.states(COUNT);
    assert_eq!(state.purged, purged_items);
    assert_eq!(state.at_origin, &all - &purged_items);
}

/// Des places reprises, au début, au milieu et à la fin : le reste revient, et ce qui
/// les occupe est intact.
#[test]
fn occupied_places_do_not_stop_others() {
    let bench = bench(100);
    let _no_spawn = support::no_spawn();
    let origins = bench.origins();
    clean_all(&bench.base, &mut |_, _| {});
    let taken = ["0", "49", "50", "99"];
    for content in taken {
        fs::write(&origins[content], format!("repris {content}")).unwrap();
    }
    let restored = restore_some(&bench.base, None, &mut |_, _| {});
    assert!(restored.has_failure());
    let back = |r: &RestoreResult| matches!(r, RestoreResult::Restored { .. });
    let count = restored.items.iter().filter(|i| back(&i.result)).count();
    assert_eq!(count, 96);
    let now = bench.origins();
    for content in taken {
        assert_eq!(now[&format!("repris {content}")], origins[content]);
    }
    let kept = files(&env(&bench.base).quarantine().join("1/files"));
    assert_eq!(kept.into_keys().collect::<Vec<_>>(), taken);
}

/// Sonde : lance `ZAKI_TEST_COMMAND` sur l'essai `ZAKI_TEST_BENCH`, préparé par le
/// parent dans son dossier temporaire, et annonce le `KILLED_AFTER`e élément.
#[test]
#[ignore = "sonde lancée par killed_process_in_large_execution_then_reconcile"]
fn run_until_killed() {
    let (Some(base), Ok(command)) = (
        std::env::var_os("ZAKI_TEST_BENCH"),
        std::env::var("ZAKI_TEST_COMMAND"),
    ) else {
        return;
    };
    let base = Path::new(&base);
    let announce = &mut |step, _| {
        if step == Step::Done(KILLED_AFTER) {
            println!("REACHED");
        }
    };
    match command.as_str() {
        "clean" => clean_all(base, announce),
        "restore" => drop(restore_some(base, None, announce)),
        "purge" => drop(purge_some(base, None, announce)),
        other => panic!("{other}"),
    }
}

/// Le processus est tué en plein travail, là où il se trouve : la commande suivante
/// retrouve l'état exact, et seul un élément dont la purge était prévue peut manquer.
#[test]
fn killed_process_in_large_execution_then_reconcile() {
    std::thread::scope(|scope| {
        for command in ["clean", "restore", "purge"] {
            scope.spawn(move || killed_during(command));
        }
    });
}

fn killed_during(command: &str) {
    let bench = bench(COUNT);
    if command != "clean" {
        let _no_spawn = support::no_spawn();
        clean_all(&bench.base, &mut |_, _| {});
    }
    let spawning = support::no_spawn();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["run_until_killed", "--exact", "--ignored", "--nocapture"])
        .env("ZAKI_TEST_BENCH", &bench.base)
        .env("ZAKI_TEST_COMMAND", command)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(spawning);
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.contains("REACHED") {
        line.clear();
        let read = output.read_line(&mut line).unwrap();
        assert_ne!(read, 0, "{command} : le fils s'est arrêté avant");
    }
    child.kill().unwrap();
    child.wait().unwrap();

    let _no_spawn = support::no_spawn();
    let listing = list(&env(&bench.base), &FsQuarantine).unwrap();
    assert!(!listing.has_failure(), "{command}");
    let state = bench.states(COUNT);
    let done = match command {
        "clean" => state.in_quarantine.len(),
        "restore" => state.at_origin.len(),
        _ => state.purged.len(),
    };
    assert!((KILLED_AFTER..COUNT).contains(&done), "{command} : {done}");
    // Ce qui reste en quarantaine revient ; rien d'autre ne manque.
    let restored = restore_some(&bench.base, None, &mut |_, _| {});
    assert!(!restored.has_failure(), "{command}");
    let end = bench.states(COUNT);
    assert!(end.in_quarantine.is_empty(), "{command}");
    assert_eq!(end.purged, state.purged, "{command}");
}
