//! Preuves de la purge (plan v0.2.1, tâches 1 à 3) : rien n'est détruit hors de la
//! quarantaine, et dans la quarantaine seulement ce qui a été affiché et n'a pas changé.
//! Tout se passe dans un dossier `tempfile` créé par chaque test.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[cfg(unix)]
use zaki_application::Outcome;
use zaki_application::{LockedQuarantine, Quarantine};
use zaki_domain::Candidate;
use zaki_infra::{ElementToDestroy, FsQuarantine, LockedFsQuarantine, Shown, destroy, identity};

mod support;
use support::link_dir;

/// Une quarantaine verrouillée avec l'exécution 1 (éléments 1 à 3), et un témoin
/// hors d'elle, de même forme : `witness/1/files/{1,2,3}`.
struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    locked: LockedFsQuarantine,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let locked = FsQuarantine.lock(&base.join("home/quarantine")).unwrap();
    drop(locked.create().unwrap());
    let bench = Bench {
        _dir: dir,
        base,
        locked,
    };
    fs::create_dir_all(bench.witness().join("1/files")).unwrap();
    for item in 1..=3 {
        fs::write(bench.element(item), format!("élément {item}")).unwrap();
        fs::write(bench.witness_file(item), format!("témoin {item}")).unwrap();
    }
    bench
}

impl Bench {
    fn quarantine(&self) -> PathBuf {
        self.base.join("home/quarantine")
    }
    fn files(&self) -> PathBuf {
        self.quarantine().join("1/files")
    }
    fn element(&self, item: u64) -> PathBuf {
        self.files().join(item.to_string())
    }
    fn witness(&self) -> PathBuf {
        self.base.join("witness")
    }
    fn witness_file(&self, item: u64) -> PathBuf {
        self.witness().join("1/files").join(item.to_string())
    }
}

/// Lecture d'un fichier comme la fait la production.
fn read(path: &Path) -> Candidate {
    #[cfg(unix)]
    {
        let dir = fs::File::open(path.parent().unwrap()).unwrap();
        identity::read_at(&dir, path.file_name().unwrap(), path).unwrap()
    }
    #[cfg(windows)]
    {
        let file = zaki_infra::sys::open_for_identity(path).unwrap();
        identity::read_handle(&file, path).unwrap()
    }
}

/// Ce qu'un affichage montrerait de l'élément `item` s'il lisait `path`.
fn shown(item: u64, path: &Path) -> Shown {
    let read = read(path);
    Shown {
        item,
        identity: read.identity,
        links: read.link_count.unwrap(),
    }
}

/// Un fichier : son chemin, son contenu, ses dates de modification et de création.
type FileState = (PathBuf, Vec<u8>, SystemTime, Option<SystemTime>);

/// État d'un dossier, sous-dossiers compris, liens non suivis.
fn snapshot(dir: &Path) -> Vec<FileState> {
    let mut found = Vec::new();
    for entry in walkdir::WalkDir::new(dir).sort_by_file_name() {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let metadata = entry.metadata().unwrap();
            found.push((
                entry.path().into(),
                fs::read(entry.path()).unwrap(),
                metadata.modified().unwrap(),
                metadata.created().ok(),
            ));
        }
    }
    found
}

/// Purge complète des éléments affichés, comme le fera la commande : le nombre
/// d'éléments détruits, ou le premier refus.
fn purge(locked: &LockedFsQuarantine, shown: &[Shown]) -> Result<usize, String> {
    let files = locked.verified_files("1").map_err(|e| e.to_string())?;
    for shown in shown {
        let element = ElementToDestroy::open(&files, shown).map_err(|e| format!("{e:?}"))?;
        destroy(element).map_err(|e| e.to_string())?;
    }
    Ok(shown.len())
}

/// La purge de ce que montrent les chemins du témoin est refusée et le laisse intact.
/// L'affichage est supposé trompé, lui aussi : seule la vérification des dossiers
/// sépare alors le témoin de la destruction.
fn assert_witness_survives(bench: &Bench) {
    let before = snapshot(&bench.witness());
    assert_eq!(before.len(), 3);
    let shown: Vec<Shown> = (1..=3).map(|i| shown(i, &bench.witness_file(i))).collect();
    let result = purge(&bench.locked, &shown);
    assert_eq!(snapshot(&bench.witness()), before, "témoin entamé");
    assert!(result.is_err(), "{result:?}");
}

/// Sans cette réussite, les refus des autres tests ne prouveraient rien.
#[test]
fn shown_element_is_destroyed_alone() {
    let bench = bench();
    let witness = snapshot(&bench.witness());
    let others = [snapshot(&bench.element(1)), snapshot(&bench.element(3))];
    let shown = shown(2, &bench.element(2));
    assert_eq!(purge(&bench.locked, &[shown]), Ok(1));
    assert!(fs::symlink_metadata(bench.element(2)).is_err());
    assert_eq!(
        [snapshot(&bench.element(1)), snapshot(&bench.element(3))],
        others
    );
    assert_eq!(snapshot(&bench.witness()), witness);
}

/// Lien symbolique (Unix) ou jonction (Windows) à la place de `files`.
#[test]
fn files_replaced_by_link_destroys_nothing() {
    let bench = bench();
    let moved = bench.base.join("moved");
    fs::rename(bench.files(), &moved).unwrap();
    link_dir(&bench.witness().join("1/files"), &bench.files());
    let originals = snapshot(&moved);
    assert_witness_survives(&bench);
    assert_eq!(snapshot(&moved), originals);
}

#[test]
fn execution_dir_replaced_by_link_destroys_nothing() {
    let bench = bench();
    let moved = bench.base.join("moved");
    fs::rename(bench.quarantine().join("1"), &moved).unwrap();
    link_dir(&bench.witness().join("1"), &bench.quarantine().join("1"));
    let originals = snapshot(&moved);
    assert_witness_survives(&bench);
    assert_eq!(snapshot(&moved), originals);
}

/// Unix : la quarantaine verrouillée est remplacée. Windows : le système le refuse,
/// parce que le fichier du verrou y est ouvert ; remplacée avant, elle n'est jamais
/// verrouillée.
#[test]
fn quarantine_replaced_by_link_destroys_nothing() {
    let bench = bench();
    let moved = bench.base.join("moved");
    #[cfg(unix)]
    {
        fs::rename(bench.quarantine(), &moved).unwrap();
        link_dir(&bench.witness(), &bench.quarantine());
        let originals = snapshot(&moved);
        assert_witness_survives(&bench);
        assert_eq!(snapshot(&moved), originals);
    }
    #[cfg(windows)]
    {
        fs::rename(bench.quarantine(), &moved).unwrap_err();
        let witness = snapshot(&bench.witness());
        let quarantine = bench.quarantine();
        drop(bench.locked);
        fs::rename(&quarantine, &moved).unwrap();
        link_dir(&bench.base.join("witness"), &quarantine);
        assert!(FsQuarantine.lock(&quarantine).is_err());
        assert_eq!(snapshot(&bench.base.join("witness")), witness);
    }
}

/// `files` est remplacé une fois vérifié et ouvert. Unix : le remplacement est vu, et
/// rien n'est détruit, ni dans le témoin ni dans le dossier déplacé. Windows : le
/// système refuse le remplacement.
#[test]
fn files_replaced_after_opening() {
    let bench = bench();
    let files = bench.locked.verified_files("1").unwrap();
    files.still_in_place().unwrap();
    let moved = bench.base.join("moved");
    #[cfg(unix)]
    {
        let element = shown(1, &bench.element(1));
        let witness = snapshot(&bench.witness());
        fs::rename(bench.files(), &moved).unwrap();
        link_dir(&bench.witness().join("1/files"), &bench.files());
        let originals = snapshot(&moved);
        let result = ElementToDestroy::open(&files, &element).map(destroy);
        assert_eq!(snapshot(&moved), originals, "dossier déplacé entamé");
        assert_eq!(snapshot(&bench.witness()), witness, "témoin entamé");
        assert!(matches!(result, Err(Outcome::Failed(_))), "{result:?}");
        files.still_in_place().unwrap_err();
    }
    #[cfg(windows)]
    {
        for held in [bench.files(), bench.quarantine().join("1")] {
            fs::rename(&held, &moved).unwrap_err();
        }
        files.still_in_place().unwrap();
        drop(files);
        fs::rename(bench.files(), &moved).unwrap();
    }
}
