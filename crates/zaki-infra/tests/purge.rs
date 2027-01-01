//! Preuves de la purge (plan v0.2.1, tâches 1 à 3) : rien n'est détruit hors de la
//! quarantaine, et dans la quarantaine seulement ce qui a été affiché et n'a pas changé.
//! Tout se passe dans un dossier `tempfile` créé par chaque test.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{LockedQuarantine, Outcome, Quarantine, QuarantineStore, RootCheck};
use zaki_domain::{Candidate, Failure, IgnoreReason, ProtectedPaths, Shown};
use zaki_infra::{
    ElementToDestroy, FsQuarantine, FsQuarantineStore, LockedFsQuarantine, destroy, identity,
};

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

/// `files` ouvert puis remplacé (Windows : changé en jonction sur place) : l'absence
/// d'un élément n'y prouve rien, et rien n'en sort.
fn assert_nothing_concluded(bench: &Bench, store: &FsQuarantineStore) {
    assert!(store.seen_in_quarantine(1).is_err());
    assert!(store.inspect(1).is_err());
    assert!(store.inspect(2).is_err());
    let check = RootCheck {
        root: bench.base.clone(),
        protected: ProtectedPaths::new(vec![], vec![]).unwrap(),
    };
    let (_, destination) = store.open_destination(&bench.base.join("restored"), &check);
    let result = store.move_out(2, destination.unwrap());
    assert!(result.is_err(), "{result:?}");
    assert!(!bench.base.join("restored").exists());
}

#[cfg(unix)]
#[test]
fn files_replaced_after_opening_concludes_nothing() {
    let bench = bench();
    let store = bench.locked.open("1").unwrap().store;
    fs::rename(bench.files(), bench.base.join("moved")).unwrap();
    fs::create_dir(bench.files()).unwrap();
    fs::rename(bench.base.join("moved/1"), bench.base.join("gone")).unwrap();
    assert_nothing_concluded(&bench, &store);
}

/// Une racine atteinte à travers une jonction : le chemin réel du dossier ouvert n'est pas
/// celui du journal, rien n'y est restauré.
#[cfg(windows)]
#[test]
fn restore_through_a_junction_above_the_root_is_refused() {
    let bench = bench();
    let store = bench.locked.open("1").unwrap().store;
    let (real, link) = (bench.base.join("ailleurs"), bench.base.join("lien"));
    fs::create_dir_all(real.join("cache")).unwrap();
    link_dir(&real, &link);
    let open = |above: &Path| {
        let root = above.join("cache");
        let origin = root.join("x.tmp");
        let protected = ProtectedPaths::new(vec![], vec![]).unwrap();
        store
            .open_destination(&origin, &RootCheck { root, protected })
            .1
    };
    assert!(open(&real).is_ok());
    assert!(open(&link).is_err());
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

/// Unix : après le verrou, un ancêtre de la quarantaine devient un lien, ou un dossier
/// ordinaire prend la place de la quarantaine. Son verrou n'est pas le nôtre et ses
/// droits n'ont pas été contrôlés. (Windows : le verrou ouvert empêche les deux.)
#[cfg(unix)]
#[test]
fn quarantine_behind_linked_ancestor_destroys_nothing() {
    let bench = bench();
    let elsewhere = bench.base.join("elsewhere");
    fs::rename(bench.base.join("home"), bench.base.join("moved")).unwrap();
    fs::create_dir(&elsewhere).unwrap();
    fs::rename(bench.witness(), elsewhere.join("quarantine")).unwrap();
    link_dir(&elsewhere, &bench.base.join("home"));
    assert_place_taken_is_refused(&bench);
}

#[cfg(unix)]
#[test]
fn ordinary_directory_in_place_of_quarantine_destroys_nothing() {
    let bench = bench();
    fs::rename(bench.quarantine(), bench.base.join("moved")).unwrap();
    fs::rename(bench.witness(), bench.quarantine()).unwrap();
    assert_place_taken_is_refused(&bench);
}

/// Le témoin est désormais au chemin de la quarantaine.
#[cfg(unix)]
fn assert_place_taken_is_refused(bench: &Bench) {
    let files = bench.files();
    let before = snapshot(&files);
    assert_eq!(before.len(), 3);
    let shown = shown(1, &bench.element(1));
    let result = purge(&bench.locked, &[shown]);
    assert_eq!(snapshot(&files), before, "témoin entamé");
    assert!(result.is_err(), "{result:?}");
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
    let witness = snapshot(&bench.witness());
    #[cfg(unix)]
    {
        let element = shown(1, &bench.element(1));
        // Ouvert avant le remplacement : `destroy` vérifie les dossiers à son tour.
        let opened = ElementToDestroy::open(&files, &shown(2, &bench.element(2))).unwrap();
        fs::rename(bench.files(), &moved).unwrap();
        link_dir(&bench.witness().join("1/files"), &bench.files());
        let originals = snapshot(&moved);
        let result = ElementToDestroy::open(&files, &element).map(destroy);
        let late = destroy(opened);
        assert_eq!(snapshot(&moved), originals, "dossier déplacé entamé");
        assert_eq!(snapshot(&bench.witness()), witness, "témoin entamé");
        assert!(matches!(result, Err(Outcome::Failed(_))), "{result:?}");
        assert!(late.is_err());
        assert!(files.still_in_place().is_err());
    }
    #[cfg(windows)]
    {
        for held in [bench.files(), bench.quarantine().join("1")] {
            assert!(fs::rename(&held, &moved).is_err(), "{}", held.display());
        }
        files.still_in_place().unwrap();
        drop(files);
        fs::rename(bench.files(), &moved).unwrap();
        assert_eq!(snapshot(&bench.witness()), witness, "témoin entamé");
    }
}

const CHANGED: Outcome = Outcome::Ignored(IgnoreReason::Changed);

/// Ouvre l'élément affiché et le détruit s'il est encore celui-là. L'issue, et la
/// preuve que ni le témoin ni les autres éléments ne sont touchés.
fn purge_one(bench: &Bench, shown: &Shown) -> Result<(), Outcome> {
    let untouched = || {
        let others = (1..=3).filter(|item| *item != shown.item);
        let others: Vec<_> = others.map(|i| snapshot(&bench.element(i))).collect();
        (snapshot(&bench.witness()), others)
    };
    let before = untouched();
    let files = bench.locked.verified_files("1").unwrap();
    let result = ElementToDestroy::open(&files, shown).and_then(|element| {
        destroy(element).map_err(|error| Outcome::Failed(Failure::Io(error.into())))
    });
    assert_eq!(untouched(), before);
    result
}

/// Unix : lien vers un fichier du témoin ; Windows : jonction vers son dossier. Ni le
/// lien ni sa cible ne sont touchés, même si l'affichage a suivi le lien.
#[test]
fn element_replaced_by_link_is_ignored() {
    let bench = bench();
    let original = shown(1, &bench.element(1));
    fs::remove_file(bench.element(1)).unwrap();
    #[cfg(unix)]
    let target = bench.witness_file(1);
    #[cfg(windows)]
    let target = bench.witness().join("1/files");
    link_dir(&target, &bench.element(1));
    let followed = shown(1, &bench.witness_file(1));
    let link = fs::read_link(bench.element(1)).unwrap();
    for shown in [original, followed] {
        assert_eq!(purge_one(&bench, &shown), Err(CHANGED));
        assert_eq!(fs::read_link(bench.element(1)).unwrap(), link);
    }
}

#[test]
fn element_replaced_by_directory_is_ignored() {
    let bench = bench();
    let shown = shown(1, &bench.element(1));
    fs::remove_file(bench.element(1)).unwrap();
    fs::create_dir(bench.element(1)).unwrap();
    fs::write(bench.element(1).join("inside"), b"x").unwrap();
    assert_eq!(purge_one(&bench, &shown), Err(CHANGED));
    assert_eq!(fs::read(bench.element(1).join("inside")).unwrap(), b"x");
}

/// Même contenu, même taille, même date : seul l'identifiant diffère.
#[test]
fn element_replaced_by_other_file_is_ignored() {
    let bench = bench();
    let displayed = shown(1, &bench.element(1));
    // Créé pendant que l'original existe : il ne peut pas en reprendre l'identifiant.
    let other = bench.base.join("other");
    fs::copy(bench.element(1), &other).unwrap();
    let file = fs::File::options().write(true).open(&other).unwrap();
    file.set_modified(displayed.identity.modified).unwrap();
    drop(file);
    fs::rename(&other, bench.element(1)).unwrap();
    let now = shown(1, &bench.element(1));
    assert_eq!(now.identity.size, displayed.identity.size);
    assert_eq!(now.identity.modified, displayed.identity.modified);
    let before = snapshot(&bench.element(1));
    assert_eq!(purge_one(&bench, &displayed), Err(CHANGED));
    assert_eq!(snapshot(&bench.element(1)), before);
}

/// Un écart sur un seul champ suffit, dans un sens comme dans l'autre.
#[test]
fn any_difference_from_shown_is_ignored() {
    let bench = bench();
    let exact = shown(1, &bench.element(1));
    let before = snapshot(&bench.element(1));
    let with = |change: fn(&mut Shown)| {
        let mut shown = exact.clone();
        change(&mut shown);
        shown
    };
    let cases = [
        ("volume", with(|s| s.identity.volume ^= 1)),
        ("identifiant", with(|s| s.identity.file ^= 1)),
        ("taille plus grande", with(|s| s.identity.size += 1)),
        ("taille plus petite", with(|s| s.identity.size -= 1)),
        // 100 ns : le pas des dates de NTFS.
        (
            "date plus récente",
            with(|s| s.identity.modified += Duration::from_nanos(100)),
        ),
        (
            "date plus ancienne",
            with(|s| s.identity.modified -= Duration::from_nanos(100)),
        ),
        ("un lien de plus", with(|s| s.links += 1)),
        ("un lien de moins", with(|s| s.links -= 1)),
    ];
    for (field, shown) in cases {
        assert_eq!(purge_one(&bench, &shown), Err(CHANGED), "{field}");
        assert_eq!(snapshot(&bench.element(1)), before, "{field}");
    }
    assert_eq!(purge_one(&bench, &exact), Ok(()));
}

/// Le nom en quarantaine disparaît ; l'autre garde tout le contenu.
#[test]
fn hard_link_keeps_content_elsewhere() {
    let bench = bench();
    let elsewhere = bench.base.join("elsewhere");
    fs::hard_link(bench.element(1), &elsewhere).unwrap();
    let shown = shown(1, &bench.element(1));
    assert_eq!(shown.links, 2);
    let before = snapshot(&elsewhere);
    assert_eq!(purge_one(&bench, &shown), Ok(()));
    assert!(fs::symlink_metadata(bench.element(1)).is_err());
    assert_eq!(snapshot(&elsewhere), before);
    assert_eq!(before[0].1, "élément 1".as_bytes());
}

/// Deux liens affichés, un seul à la relecture : le contenu annoncé « conservé
/// ailleurs » ne l'est plus, la purge détruirait le dernier exemplaire.
#[test]
fn last_other_name_vanished_is_ignored() {
    let bench = bench();
    let elsewhere = bench.base.join("elsewhere");
    fs::hard_link(bench.element(1), &elsewhere).unwrap();
    let shown = shown(1, &bench.element(1));
    fs::remove_file(&elsewhere).unwrap();
    let before = snapshot(&bench.element(1));
    assert_eq!(purge_one(&bench, &shown), Err(CHANGED));
    assert_eq!(snapshot(&bench.element(1)), before);
}

/// Volume injecté : un dossier qui n'est pas sur le volume attendu est refusé.
#[test]
fn files_on_other_volume_is_refused() {
    let mut bench = bench();
    let shown = shown(1, &bench.element(1));
    let volume = shown.identity.volume;
    let before = snapshot(&bench.quarantine().join("1"));
    bench.locked = bench.locked.with_volume(volume ^ 1);
    let result = purge(&bench.locked, std::slice::from_ref(&shown));
    assert!(
        result
            .as_ref()
            .is_err_and(|e| e.contains("FolderOnOtherVolume")),
        "{result:?}"
    );
    assert_eq!(snapshot(&bench.quarantine().join("1")), before);
    bench.locked = bench.locked.with_volume(volume);
    assert_eq!(purge(&bench.locked, &[shown]), Ok(1));
}

/// Un numéro falsifié ne désigne qu'un enfant direct de `files` : absent, rien.
/// Un nom d'exécution qui n'est pas un numéro n'est même pas ouvert.
#[test]
fn forged_number_destroys_nothing() {
    let bench = bench();
    let before = snapshot(&bench.quarantine().join("1"));
    for item in [0, 4, u64::MAX] {
        let forged = shown(item, &bench.witness_file(1));
        let vanished = Outcome::Ignored(IgnoreReason::Vanished);
        assert_eq!(purge_one(&bench, &forged), Err(vanished), "{item}");
    }
    for name in ["", ".", "..", "01", "1/../../../witness/1", "2"] {
        assert!(bench.locked.verified_files(name).is_err(), "{name:?}");
    }
    assert_eq!(snapshot(&bench.quarantine().join("1")), before);
}

/// Place sur le disque, lue comme le fera la purge.
fn allocated(path: &Path) -> u64 {
    #[cfg(unix)]
    {
        let dir = fs::File::open(path.parent().unwrap()).unwrap();
        let stat = zaki_infra::sys::stat_at(&dir, path.file_name().unwrap()).unwrap();
        zaki_infra::sys::allocated_size(&stat)
    }
    #[cfg(windows)]
    {
        let file = zaki_infra::sys::open_for_identity(path).unwrap();
        zaki_infra::sys::allocated_size(&file).unwrap()
    }
}

const MIB: u64 = 1024 * 1024;

#[cfg(windows)]
fn run(program: &str, args: &[&str], path: &Path) {
    let output = std::process::Command::new(program)
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success(), "{program} : {output:?}");
}

/// Un octet au bout de 64 Mio : la taille ne dit rien de la place.
#[test]
fn allocated_size_of_sparse_file() {
    use std::io::{Seek, SeekFrom, Write};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse");
    let mut file = fs::File::create_new(&path).unwrap();
    #[cfg(windows)]
    run("fsutil", &["sparse", "setflag"], &path);
    file.seek(SeekFrom::Start(64 * MIB - 1)).unwrap();
    file.write_all(b"x").unwrap();
    file.sync_all().unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), 64 * MIB);
    let allocated = allocated(&path);
    assert!((1..=MIB).contains(&allocated), "{allocated}");
}

/// NTFS : un fichier compressible, compressé par le test.
#[cfg(windows)]
#[test]
fn allocated_size_of_compressed_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("compressed");
    fs::write(&path, b"zaki cleaner ".repeat(100_000)).unwrap();
    let size = fs::metadata(&path).unwrap().len();
    assert!(allocated(&path) >= size);
    run("compact", &["/C"], &path);
    let allocated = allocated(&path);
    assert!((1..size / 2).contains(&allocated), "{allocated} / {size}");
}

/// Un fichier ordinaire : au moins sa taille, à un bloc près.
#[test]
fn allocated_size_of_plain_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plain");
    // Contenu varié, qu'un système de fichiers ne réduirait pas à un trou.
    let content: Vec<u8> = (0..300_001u32)
        .map(|i| (i.wrapping_mul(i) >> 7) as u8)
        .collect();
    fs::write(&path, &content).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .sync_all()
        .unwrap();
    let allocated = allocated(&path);
    // 64 Kio : au-delà des blocs usuels des trois systèmes.
    assert!(
        (300_001..=300_001 + 65_536).contains(&allocated),
        "{allocated}"
    );
}

/// Ce que seul un handle Windows garantit ou refuse.
#[cfg(windows)]
mod windows {
    use std::fs::{File, OpenOptions};
    use std::io::{self, Read};
    use std::os::windows::fs::OpenOptionsExt;

    use windows_sys::Win32::Foundation::ERROR_SHARING_VIOLATION;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES,
    };

    use super::*;

    const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

    fn reader(path: &Path, share: u32) -> File {
        let mut options = OpenOptions::new();
        options.read(true).share_mode(share).open(path).unwrap()
    }

    /// Une fois l'élément comparé, personne ne peut l'ouvrir en écriture, même en
    /// partageant tout ; la destruction réussit ensuite par le même handle.
    #[test]
    fn writer_cannot_open_between_comparison_and_destruction() {
        let bench = bench();
        let shown = shown(1, &bench.element(1));
        let files = bench.locked.verified_files("1").unwrap();
        let element = ElementToDestroy::open(&files, &shown).unwrap();
        let mut writer = OpenOptions::new();
        writer.write(true).share_mode(SHARE_ALL);
        let refused = writer.open(bench.element(1)).err();
        assert_eq!(
            refused.and_then(|error| error.raw_os_error()),
            Some(ERROR_SHARING_VIOLATION as i32)
        );
        destroy(element).unwrap();
        assert!(fs::symlink_metadata(bench.element(1)).is_err());
    }

    /// Limite connue du plan : l'ouverture pour les seuls attributs n'est pas arrêtée
    /// par le partage. Date et liens peuvent changer après la comparaison ; le contenu, non.
    #[test]
    fn date_and_links_can_still_change_after_comparison() {
        let bench = bench();
        let before = shown(1, &bench.element(1));
        let files = bench.locked.verified_files("1").unwrap();
        let element = ElementToDestroy::open(&files, &before).unwrap();
        let mut attributes = OpenOptions::new();
        attributes.access_mode(FILE_WRITE_ATTRIBUTES);
        let file = attributes.open(bench.element(1)).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        fs::hard_link(bench.element(1), bench.base.join("elsewhere")).unwrap();
        let after = shown(1, &bench.element(1));
        assert_eq!(after.identity.modified, SystemTime::UNIX_EPOCH);
        assert_eq!((before.links, after.links), (1, 2));
        drop(element);
    }

    /// Fait d'un dossier vide une jonction sans le remplacer (`FSCTL_SET_REPARSE_POINT`).
    /// Par PowerShell : aucun `unsafe` dans les tests.
    const JUNCTION_IN_PLACE: &str = r#"
        $ErrorActionPreference = 'Stop'
        Add-Type -TypeDefinition @'
        using System; using System.IO; using System.Text; using System.Runtime.InteropServices;
        using Microsoft.Win32.SafeHandles;
        public static class J {
            [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
            static extern SafeFileHandle CreateFileW(string p, uint a, uint s, IntPtr x, uint d, uint f, IntPtr t);
            [DllImport("kernel32", SetLastError = true)]
            static extern bool DeviceIoControl(SafeFileHandle h, uint c, byte[] i, int n, IntPtr o, int m, out int r, IntPtr v);
            public static void Set(string dir, string target) {
                byte[] sub = Encoding.Unicode.GetBytes(@"\??\" + target);
                var b = new MemoryStream(); var w = new BinaryWriter(b);
                w.Write(0xA0000003u); w.Write((ushort)(12 + sub.Length)); w.Write((ushort)0);
                w.Write((ushort)0); w.Write((ushort)sub.Length);
                w.Write((ushort)(sub.Length + 2)); w.Write((ushort)0);
                w.Write(sub); w.Write(0);
                using (var h = CreateFileW(dir, 0x100, 7, IntPtr.Zero, 3, 0x02200000, IntPtr.Zero)) {
                    int r; byte[] a = b.ToArray();
                    if (h.IsInvalid || !DeviceIoControl(h, 0x900A4, a, a.Length, IntPtr.Zero, 0, out r, IntPtr.Zero))
                        throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
                }
            }
        }
'@
        [J]::Set($env:ZAKI_TEST_DIR, $env:ZAKI_TEST_TARGET)
    "#;

    fn junction_in_place(dir: &Path, target: &Path) {
        let plain = |path: &Path| path.to_str().unwrap().replace(r"\\?\", "");
        let output = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                JUNCTION_IN_PLACE,
            ])
            .env("ZAKI_TEST_DIR", plain(dir))
            .env("ZAKI_TEST_TARGET", plain(target))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// `files`, tenu ouvert, est vidé puis changé en jonction sur place : son handle n'a
    /// pas bougé, mais son chemin mène au témoin, où l'élément affiché a été déplacé.
    #[test]
    fn files_turned_into_junction_in_place_destroys_nothing() {
        let bench = bench();
        let shown = shown(1, &bench.element(1));
        let files = bench.locked.verified_files("1").unwrap();
        for item in 1..=3 {
            fs::remove_file(bench.witness_file(item)).unwrap();
            fs::rename(bench.element(item), bench.witness_file(item)).unwrap();
        }
        junction_in_place(&bench.files(), &bench.witness().join("1/files"));
        assert_eq!(fs::read(bench.element(1)).unwrap(), "élément 1".as_bytes());
        let witness = snapshot(&bench.witness());
        let result = ElementToDestroy::open(&files, &shown).map(destroy);
        assert_eq!(snapshot(&bench.witness()), witness, "témoin entamé");
        assert!(matches!(result, Err(Outcome::Failed(_))), "{result:?}");
        assert!(files.still_in_place().is_err());
    }

    #[test]
    fn files_turned_into_junction_in_place_concludes_nothing() {
        let bench = bench();
        let store = bench.locked.open("1").unwrap().store;
        let moved = bench.base.join("moved");
        fs::create_dir(&moved).unwrap();
        for item in 1..=3 {
            fs::rename(bench.element(item), moved.join(item.to_string())).unwrap();
        }
        fs::rename(moved.join("1"), bench.base.join("gone")).unwrap();
        junction_in_place(&bench.files(), &moved);
        assert_nothing_concluded(&bench, &store);
    }

    /// Effet immédiat sur le nom, même si un lecteur qui partage la suppression a le
    /// fichier ouvert ; il lit encore son contenu.
    #[test]
    fn name_is_gone_at_once() {
        let bench = bench();
        let shown = shown(1, &bench.element(1));
        let mut reader = reader(&bench.element(1), SHARE_ALL);
        assert_eq!(purge_one(&bench, &shown), Ok(()));
        let gone = fs::symlink_metadata(bench.element(1)).map_err(|error| error.kind());
        assert_eq!(gone.err(), Some(io::ErrorKind::NotFound));
        fs::write(bench.element(1), b"nom libre").unwrap();
        let mut content = String::new();
        reader.read_to_string(&mut content).unwrap();
        assert_eq!(content, "élément 1");
    }

    #[test]
    fn held_file_fails() {
        let bench = bench();
        let shown = shown(1, &bench.element(1));
        let before = snapshot(&bench.element(1));
        let held = reader(&bench.element(1), FILE_SHARE_READ);
        let locked = Outcome::Failed(Failure::Locked);
        assert_eq!(purge_one(&bench, &shown), Err(locked));
        drop(held);
        assert_eq!(snapshot(&bench.element(1)), before);
    }

    #[test]
    fn read_only_file_fails_and_keeps_attribute() {
        let bench = bench();
        let element = bench.element(1);
        let mut permissions = fs::metadata(&element).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&element, permissions).unwrap();
        let shown = shown(1, &element);
        let before = snapshot(&element);
        let result = purge_one(&bench, &shown);
        assert!(matches!(result, Err(Outcome::Failed(_))), "{result:?}");
        assert_eq!(snapshot(&element), before);
        assert!(fs::metadata(&element).unwrap().permissions().readonly());
    }
}
