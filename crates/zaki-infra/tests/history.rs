//! L'historique sur de vrais fichiers, dans un dossier temporaire : ce qu'il note, et la preuve
//! qu'absent, abîmé ou remplacé, il ne change ni une suppression, ni une remise en place.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_application::{Selector, history, list, prepare_purge, purge, restore};
use zaki_domain::{Freed, FreedSpace, Operation, PastOutcome};
use zaki_infra::{FsQuarantine, JournalFile, StdFileSystem};

mod support;
use support::TestEnvironment;

const NAMES: [&str; 5] = ["a.tmp", "b.tmp", "c.tmp", "d.tmp", "e.tmp"];

struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    env: TestEnvironment,
}

/// Cinq fichiers de 8 192 octets mis de côté ; `b.tmp` a un autre nom, hors de la quarantaine.
fn bench() -> Bench {
    bench_of(&NAMES.map(String::from))
}

fn bench_of(names: &[String]) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let env = TestEnvironment::new(&base);
    fs::create_dir(&env.root).unwrap();
    for name in names {
        fs::write(env.root.join(name), vec![7; 8192]).unwrap();
    }
    let rules = zaki_application::builtin_rules().unwrap();
    let report = zaki_application::scan(&rules, &env, &StdFileSystem);
    let volume = zaki_application::quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = zaki_application::prepare(&report, volume).unwrap().plan;
    let now = SystemTime::now();
    let approved = plan.unwrap().approve();
    let cleaned =
        zaki_application::clean(approved, &rules, &env, &FsQuarantine, now, &mut |_, _| {});
    assert!(!cleaned.unwrap().has_failure());
    let bench = Bench {
        _dir: dir,
        base,
        env,
    };
    fs::hard_link(bench.execution().join("files/1"), bench.base.join("lien")).unwrap();
    bench
}

impl Bench {
    fn execution(&self) -> PathBuf {
        self.env.quarantine().join("1")
    }

    fn history(&self) -> PathBuf {
        self.execution().join("history")
    }

    /// Supprime ces éléments ; tout ce que la purge en dit, sauf l'historique.
    fn purge(&self, items: &[u64]) -> (String, bool) {
        let items: Vec<_> = items.iter().copied().map(Selector::Item).collect();
        let mut prepared = prepare_purge("1", Some(&items), &self.env, &FsQuarantine).unwrap();
        let approved = prepared.plan.take().unwrap().approve();
        let report = purge(prepared, approved, &mut |_, _| {});
        let said = format!(
            "{:?} {:?} {:?} {:?} {}",
            report.items,
            report.excluded,
            report.reconciled,
            report.stopped,
            report.has_failure()
        );
        (self.neutral(&said), report.unrecorded.is_none())
    }

    fn restore(&self, items: &[u64]) -> (String, bool) {
        let items: Vec<_> = items.iter().copied().map(Selector::Item).collect();
        let report = restore("1", Some(&items), &self.env, &FsQuarantine, &mut |_, _| {}).unwrap();
        let said = format!(
            "{:?} {:?} {:?} {}",
            report.items,
            report.reconciled,
            report.stopped,
            report.has_failure()
        );
        (self.neutral(&said), report.unrecorded.is_none())
    }

    /// Sans le dossier temporaire, différent à chaque banc.
    fn neutral(&self, said: &str) -> String {
        let base = format!("{:?}", self.base);
        said.replace(base.trim_matches('"'), "")
    }

    /// Le genre et le numéro de chaque ligne du journal : ses identités et ses dates changent
    /// d'un banc à l'autre.
    fn journal(&self) -> Vec<String> {
        let records = JournalFile::read(&self.execution()).unwrap().records;
        let line = |record: &zaki_domain::Record| {
            let kind = format!("{record:?}");
            let kind = kind.split([' ', '(']).next().unwrap().to_owned();
            format!("{kind} {:?}", record.item())
        };
        records.iter().map(line).collect()
    }

    /// Ce qui est de côté, et ce qui est revenu à sa place.
    fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        for dir in [self.execution().join("files"), self.env.root.clone()] {
            for entry in fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name();
                found.push(name.into_string().unwrap());
            }
        }
        found.sort();
        found
    }
}

const FREED: FreedSpace = FreedSpace {
    bytes: 8192,
    measured: 1,
    linked: 1,
    unknown: 0,
};

#[test]
fn deletions_and_restorations_are_dated_and_measured() {
    let bench = bench();
    let before = SystemTime::now();
    assert!(bench.purge(&[0, 1]).1);
    assert!(bench.restore(&[2]).1);
    assert!(bench.purge(&[3]).1);
    // Rien à remettre : rien n'est noté.
    let noted = fs::read(bench.history()).unwrap();
    bench.restore(&[2]);
    assert_eq!(fs::read(bench.history()).unwrap(), noted);

    let (listing, pasts) = history(&bench.env, &FsQuarantine).unwrap();
    assert_eq!((listing.executions.len(), pasts.len()), (1, 1));
    let past = &pasts[0];
    let seen: Vec<_> = past
        .operations
        .iter()
        .map(|one| (one.operation, one.outcome))
        .collect();
    let done = |files, space| PastOutcome::Done { files, space };
    let one = FreedSpace { linked: 0, ..FREED };
    let expected = [
        (Operation::Deletion, done(2, Some(FREED))),
        (Operation::Restoration, done(1, None)),
        (Operation::Deletion, done(1, Some(one))),
    ];
    assert_eq!(seen, expected);
    for one in &past.operations {
        assert!(one.at.is_some_and(|at| at >= before), "{one:?}");
    }
    assert_eq!((past.undated_deleted, past.undated_restored), (0, 0));
    let freed = Freed {
        bytes: Some(2 * 8192),
        unmeasured: 0,
    };
    assert_eq!(past.freed(), freed);
}

/// Une suite d'opérations, avec `history` mis dans un état donné avant chacune.
fn played(damage: &dyn Fn(&Bench)) -> (Bench, Vec<String>) {
    let bench = bench();
    let mut said = Vec::new();
    damage(&bench);
    said.push(bench.purge(&[0, 1]).0);
    damage(&bench);
    said.push(bench.restore(&[2]).0);
    damage(&bench);
    // Une place prise : refusée, comme toujours.
    fs::write(bench.env.root.join(NAMES[3]), "témoin").unwrap();
    said.push(bench.restore(&[3]).0);
    damage(&bench);
    said.push(bench.purge(&[4]).0);
    damage(&bench);
    let listing = list(&bench.env, &FsQuarantine).unwrap();
    said.push(format!("{} {:?}", listing.has_failure(), bench.files()));
    said.extend(bench.journal());
    assert_eq!(
        fs::read(bench.env.root.join(NAMES[3])).unwrap(),
        "témoin".as_bytes()
    );
    (bench, said)
}

fn replace(path: &Path, content: &[u8]) {
    if path.is_dir() {
        fs::remove_dir(path).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn a_damaged_history_changes_no_decision() {
    // Ce qu'a noté une vraie suite : de quoi contredire le journal des autres bancs.
    let (witness, expected) = played(&|_| {});
    let real = fs::read(witness.history()).unwrap();
    assert!(real.len() > 200);
    let same = |case: &str, damage: &dyn Fn(&Bench)| {
        let (_bench, said) = played(damage);
        // Les numéros de fichier du système ne sont dans aucun de ces textes.
        assert_eq!(said, expected, "{case}");
    };
    same("effacé", &|bench| {
        let _ = fs::remove_file(bench.history());
    });
    same("vide", &|bench| replace(&bench.history(), b""));
    same("contradictoire", &|bench| {
        replace(&bench.history(), &real);
    });
    same("illisible", &|bench| {
        replace(&bench.history(), &[0xff; 4096]);
    });
    same("énorme", &|bench| {
        replace(&bench.history(), &vec![b'x'; 2 << 20]);
    });
    for at in (0..real.len()).step_by(97) {
        let mut damaged = real.clone();
        damaged[at] ^= 1;
        same(&format!("octet {at}"), &|bench| {
            replace(&bench.history(), &damaged);
        });
        same(&format!("coupé à {at}"), &|bench| {
            replace(&bench.history(), &real[..at]);
        });
    }
}

/// Chaque octet abîmé, et chaque coupure, avant une opération qui lui est propre : toutes se
/// passent comme la première, sans dommage.
#[test]
fn damage_at_any_byte_changes_no_operation() {
    let real = {
        let witness = bench();
        witness.purge(&[0]);
        witness.restore(&[2]);
        fs::read(witness.history()).unwrap()
    };
    // Un banc par part : chaque opération relit le journal du sien, qui grandit.
    let all: Vec<_> = (0..real.len()).collect();
    std::thread::scope(|scope| {
        for part in all.chunks(real.len().div_ceil(8)) {
            let real = &real;
            scope.spawn(move || damage_changes_nothing(real, part));
        }
    });
}

fn damage_changes_nothing(real: &[u8], part: &[usize]) {
    let names: Vec<_> = (0..2 * part.len() + 4)
        .map(|n| format!("{n:04}.tmp"))
        .collect();
    let bench = bench_of(&names);
    let operate = |item: u64| {
        let (said, _) = if item % 2 == 0 {
            bench.purge(&[item])
        } else {
            bench.restore(&[item])
        };
        // Seuls le numéro et le nom du fichier changent.
        said.replace(&names[usize::try_from(item).unwrap()], "NOM")
            .replace(&format!("item: {item},"), "item: N,")
            .replace(&format!("{item}\""), "N\"")
    };
    // Pas le fichier 1 : l'exécution porte aussi ce numéro.
    let expected = [operate(2), operate(3)];
    for (&at, item) in part.iter().zip((4..).step_by(2)) {
        let mut damaged = real.to_vec();
        damaged[at] ^= 1;
        for (content, item) in [(&damaged[..], item), (&real[..at], item + 1)] {
            fs::write(bench.history(), content).unwrap();
            let kind = usize::try_from(item % 2).unwrap();
            assert_eq!(operate(item), expected[kind], "octet {at}");
        }
    }
}

/// Ce qui empêche d'écrire : l'opération va au bout, le rapport le dit, et rien d'autre ne bouge.
#[test]
fn an_unusable_history_changes_no_decision() {
    let (_witness, expected) = played(&|_| {});
    let folder = |bench: &Bench| {
        let _ = fs::create_dir(bench.history());
    };
    let (bench, said) = played(&folder);
    assert_eq!(said, expected);
    assert_eq!(fs::read_dir(bench.history()).unwrap().count(), 0);

    // Un lien vers un dossier du dehors : ni suivi, ni rempli.
    let link = |bench: &Bench| {
        let outside = bench.base.join("vers");
        if !outside.exists() {
            fs::create_dir(&outside).unwrap();
            support::link_dir(&outside, &bench.history());
        }
    };
    let (bench, said) = played(&link);
    assert_eq!(said, expected);
    assert_eq!(fs::read_dir(bench.base.join("vers")).unwrap().count(), 0);

    let read_only = |bench: &Bench| {
        if !bench.history().exists() {
            fs::write(bench.history(), "").unwrap();
        }
        let mut permissions = fs::metadata(bench.history()).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(bench.history(), permissions).unwrap();
    };
    let (bench, said) = played(&read_only);
    assert_eq!(said, expected);
    assert_eq!(fs::read(bench.history()).unwrap(), b"");
    // Le dossier temporaire doit pouvoir être retiré.
    #[cfg(windows)]
    {
        let mut permissions = fs::metadata(bench.history()).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(bench.history(), permissions).unwrap();
    }

    // Un autre nom d'un fichier du dehors : jamais écrit.
    let outside = |bench: &Bench| {
        let outside = bench.base.join("dehors");
        if !outside.exists() {
            fs::write(&outside, "témoin").unwrap();
            fs::hard_link(&outside, bench.history()).unwrap();
        }
    };
    let (bench, said) = played(&outside);
    assert_eq!(said, expected);
    assert_eq!(fs::read(bench.history()).unwrap(), "témoin".as_bytes());

    // Dit, sans être un échec.
    let bench = self::bench();
    folder(&bench);
    for (said, recorded) in [bench.purge(&[0]), bench.restore(&[2])] {
        assert!(said.ends_with("false") && !recorded, "{said}");
    }
    let (_, pasts) = history(&bench.env, &FsQuarantine).unwrap();
    assert_eq!(pasts[0].operations, []);
    assert_eq!(pasts[0].freed(), Freed::of(1, None));
}

/// Une opération faite par une version qui ne note rien, entre deux qui notent : sans date, et
/// les autres gardent la leur.
#[test]
fn an_older_version_in_between_is_undated() {
    let bench = bench();
    bench.purge(&[0]);
    let noted = fs::read(bench.history()).unwrap();
    bench.purge(&[1]);
    bench.restore(&[2]);
    // Ce que laisse la v0.4.2 : son journal, et `history` intact.
    fs::write(bench.history(), &noted).unwrap();
    bench.purge(&[3]);
    let (_, pasts) = history(&bench.env, &FsQuarantine).unwrap();
    let past = &pasts[0];
    assert_eq!(past.operations.len(), 2);
    assert!(past.operations.iter().all(|one| one.at.is_some()));
    assert_eq!((past.undated_deleted, past.undated_restored), (1, 1));
    let freed = Freed {
        bytes: Some(2 * 8192),
        unmeasured: 1,
    };
    assert_eq!(past.freed(), freed);
}
