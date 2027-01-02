//! Canaris : chaque test travaille dans son propre dossier `tempfile`, rien d'autre.

#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{FileSystem, ScanIssue, Visited};
use zaki_domain::Candidate;
use zaki_infra::StdFileSystem;

mod support;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// `tmp/keep.tmp`, `Documents/secret.txt`, et un lien `tmp/trap` vers `Documents`.
fn tree() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path().join("tmp");
    let documents = dir.path().join("Documents");
    fs::create_dir(&tmp).unwrap();
    fs::create_dir(&documents).unwrap();
    fs::write(tmp.join("keep.tmp"), b"keep").unwrap();
    fs::write(documents.join("secret.txt"), b"secret").unwrap();
    link_dir(&documents, &tmp.join("trap"));
    (dir, tmp)
}

#[cfg(unix)]
fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// Jonction : le lien de dossier que Windows crée sans droits d'administrateur.
#[cfg(windows)]
fn link_dir(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink /J : {output:?}");
}

fn candidates(root: &Path) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = StdFileSystem
        .walk(root)
        .into_iter()
        .map(Result::unwrap)
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// Un dossier de 200 fichiers quitté au dixième : plus rien n'est donné ensuite. Les
/// dossiers aussi sont donnés, sans fichier : un arbre de dossiers vides s'arrête donc.
#[test]
fn walk_stops_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join("vide")).unwrap();
    for n in 0..200 {
        std::fs::write(root.join(format!("{n}.tmp")), "x").unwrap();
    }
    let (mut files, mut others) = (0, 0);
    StdFileSystem.visit(&root, &|_, _| false, &mut |entry| {
        match entry {
            Visited::Read(file) => files += usize::from(file.is_ok()),
            _ => others += 1,
        }
        if files == 10 {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    assert_eq!(files, 10);
    // La racine au moins ; l'ordre du disque décide du reste.
    assert!(others >= 1);
    assert_eq!(StdFileSystem.walk(&root).len(), 200);
}

#[test]
fn never_crosses_links() {
    let (_dir, tmp) = tree();
    let paths: Vec<Result<PathBuf, ScanIssue>> = StdFileSystem
        .walk(&tmp)
        .into_iter()
        .map(|entry| entry.map(|c| c.path))
        .collect();
    assert_eq!(paths, vec![Ok(tmp.join("keep.tmp"))]);
}

/// Douze dossiers imbriqués deux par deux, cinq vieux fichiers chacun, et des liens vers un
/// dossier extérieur, vers la racine et vers un voisin : les mêmes constats à chaque analyse,
/// chaque fichier une fois, triés, quel que soit le fil qui a lu chaque dossier.
#[test]
fn many_folders_give_each_file_once_in_order() {
    use zaki_application::{builtin_rules, scan};
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    // L'heure de l'essai est avancée de 30 jours : tout est assez vieux.
    let env = support::TestEnvironment::new(&base);
    let outside = base.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret.txt"), b"secret").unwrap();
    let mut expected = Vec::new();
    for outer in ["a", "b", "c", "d", "e", "f"] {
        let inner = env.root.join(outer).join("in");
        fs::create_dir_all(&inner).unwrap();
        for n in 0..5 {
            for folder in [env.root.join(outer), inner.clone()] {
                expected.push(folder.join(format!("{n}.tmp")));
            }
        }
        link_dir(&outside, &inner.join("trap"));
        link_dir(&env.root, &inner.join("loop"));
        link_dir(&env.root.join("a"), &inner.join("twin"));
    }
    for path in &expected {
        fs::write(path, b"x").unwrap();
    }
    expected.sort();
    let rules = builtin_rules().unwrap();
    for _ in 0..20 {
        let report = scan(&rules, &env, &StdFileSystem);
        let found: Vec<_> = report.findings.into_iter().map(|f| f.path).collect();
        assert_eq!(found, expected);
        assert_eq!(report.issues, []);
    }
}

/// La racine elle-même remplacée par un lien : rien n'est donné de ce qui est derrière.
#[test]
fn a_root_that_is_a_link_is_not_crossed() {
    let (_dir, tmp) = tree();
    let mut entries = 0;
    for recent in [false, true] {
        StdFileSystem.visit(&tmp.join("trap"), &|_, _| recent, &mut |entry| {
            entries += usize::from(entry != Visited::Other);
            std::ops::ControlFlow::Continue(())
        });
    }
    assert_eq!(entries, 0);
}

#[test]
fn a_missing_root_is_reported() {
    let (_dir, tmp) = tree();
    let gone = tmp.join("gone");
    let issue = ScanIssue {
        path: Some(gone.clone()),
        kind: zaki_application::IssueKind::Vanished,
    };
    assert_eq!(StdFileSystem.walk(&gone), [Err(issue)]);
}

/// Windows : quatre dossiers sont lus en même temps. Chaque fichier attend les trois autres ;
/// un parcours à un seul fil n'en verrait jamais qu'un.
#[cfg(windows)]
#[test]
fn four_folders_are_read_side_by_side() {
    use std::sync::{Condvar, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    for folder in ["a", "b", "c", "d"] {
        fs::create_dir(root.join(folder)).unwrap();
        fs::write(root.join(folder).join("x.tmp"), b"x").unwrap();
    }
    let (arrived, all_here) = (Mutex::new(0), Condvar::new());
    let together = |_: &Path, _| {
        let mut count = arrived.lock().unwrap();
        *count += 1;
        all_here.notify_all();
        let wait = Duration::from_secs(5);
        let (_count, late) = all_here
            .wait_timeout_while(count, wait, |n| *n < 4)
            .unwrap();
        !late.timed_out()
    };
    let mut recent = 0;
    StdFileSystem.visit(&root, &together, &mut |entry| {
        recent += usize::from(entry == Visited::Recent);
        std::ops::ControlFlow::Continue(())
    });
    assert_eq!(recent, 4);
}

/// Windows : arrêté à la dixième entrée, le parcours ne demande plus rien et les autres fils
/// quittent le disque aussitôt, à quelques fichiers d'avance près.
#[cfg(windows)]
#[test]
fn every_thread_leaves_the_disk_when_stopped() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    for folder in 0..8 {
        fs::create_dir(root.join(folder.to_string())).unwrap();
        for n in 0..150 {
            fs::write(root.join(folder.to_string()).join(n.to_string()), b"").unwrap();
        }
    }
    let (looked, mut given) = (AtomicUsize::new(0), 0);
    let look = |_: &Path, _| {
        looked.fetch_add(1, Ordering::Relaxed);
        true
    };
    StdFileSystem.visit(&root, &look, &mut |_| {
        given += 1;
        if given < 10 {
            std::ops::ControlFlow::Continue(())
        } else {
            std::ops::ControlFlow::Break(())
        }
    });
    let looked = looked.into_inner();
    assert_eq!(given, 10);
    assert!(looked < 100, "{looked} fichiers regardés sur 1 200");
}

/// Windows : un dossier dont la liste est refusée est signalé, et le reste est lu.
#[cfg(windows)]
#[test]
fn reports_a_folder_that_refuses_to_be_listed() {
    let (_dir, tmp) = tree();
    let locked = tmp.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("hidden.tmp"), b"x").unwrap();
    // « Tout le monde », désigné par son identifiant : le nom dépend de la langue.
    let icacls = |args: [&str; 2]| {
        let run = std::process::Command::new("icacls")
            .arg(&locked)
            .args(args)
            .output();
        assert!(run.unwrap().status.success());
    };
    icacls(["/deny", "*S-1-1-0:(RD)"]);
    let entries = StdFileSystem.walk(&tmp);
    icacls(["/remove:d", "*S-1-1-0"]);
    let denied = ScanIssue {
        path: Some(locked),
        kind: zaki_application::IssueKind::PermissionDenied,
    };
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert!(entries.contains(&Err(denied)), "{entries:?}");
    let kept = |c: &Candidate| c.path == tmp.join("keep.tmp");
    assert!(entries.iter().flatten().any(kept), "{entries:?}");
}

#[cfg(unix)]
#[test]
fn reports_unreadable_directory() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, tmp) = tree();
    let locked = tmp.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("hidden.tmp"), b"x").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    // root ignore les droits : le test n'a alors rien à vérifier.
    let readable_anyway = fs::read_dir(&locked).is_ok();
    let entries = StdFileSystem.walk(&tmp);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if readable_anyway {
        eprintln!("ignoré : les droits ne s'appliquent pas (root)");
        return;
    }
    assert!(entries.iter().any(|e| matches!(
        e,
        Err(ScanIssue {
            kind: zaki_application::IssueKind::PermissionDenied,
            ..
        })
    )));
    assert!(
        entries
            .iter()
            .any(|e| matches!(e, Ok(c) if c.path == tmp.join("keep.tmp")))
    );
}

#[test]
fn hard_links_share_identity() {
    let (_dir, tmp) = tree();
    fs::hard_link(tmp.join("keep.tmp"), tmp.join("twin.tmp")).unwrap();
    fs::write(tmp.join("other.tmp"), b"other").unwrap();
    // Triés par chemin : keep, other, twin.
    let ids: Vec<_> = candidates(&tmp)
        .iter()
        .map(|c| (c.identity.volume, c.identity.file))
        .collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(ids[0], ids[2]);
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn reads_link_count() {
    let (_dir, tmp) = tree();
    fs::hard_link(tmp.join("keep.tmp"), tmp.join("twin.tmp")).unwrap();
    let found = candidates(&tmp);
    assert_eq!(found.len(), 2);
    for candidate in found {
        assert_eq!(
            candidate.link_count,
            Some(2),
            "{}",
            candidate.path.display()
        );
    }
}

/// Ce que l'exécution relira d'une cible : par le dossier parent ouvert sous Unix, par
/// le handle de déplacement sous Windows.
fn read_for_execution(path: &Path) -> std::io::Result<Candidate> {
    #[cfg(unix)]
    {
        let parent = zaki_infra::sys::open_directory(path.parent().unwrap())?;
        zaki_infra::identity::read_at(&parent, path.file_name().unwrap(), path)
    }
    #[cfg(windows)]
    {
        let file = zaki_infra::sys::open_for_move(path)?;
        zaki_infra::identity::read_handle(file.as_file(), path)
    }
}

/// Le scan et l'exécution lisent la même identité, nombre de liens et dates compris :
/// sinon toutes les cibles seraient ignorées à l'exécution.
#[test]
fn scan_and_execution_read_same_identity() {
    let (_dir, tmp) = tree();
    fs::hard_link(tmp.join("keep.tmp"), tmp.join("twin.tmp")).unwrap();
    fs::write(tmp.join("other.tmp"), b"other").unwrap();
    let scanned = candidates(&tmp);
    assert_eq!(scanned.len(), 3);
    for candidate in scanned {
        assert_eq!(read_for_execution(&candidate.path).unwrap(), candidate);
    }
}

/// À l'exécution, un lien n'est jamais lu comme sa cible : il est refusé.
#[test]
fn execution_refuses_a_link_in_place_of_the_target() {
    let (_dir, tmp) = tree();
    let link = tmp.join("link.tmp");
    #[cfg(unix)]
    std::os::unix::fs::symlink(tmp.join("keep.tmp"), &link).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(tmp.join("keep.tmp"), &link) {
        // ERROR_PRIVILEGE_NOT_HELD : poste sans mode développeur. La CI a le droit.
        assert!(
            error.raw_os_error() == Some(1314) && std::env::var_os("CI").is_none(),
            "{error}"
        );
        eprintln!("ignoré : création de lien symbolique non permise sur ce poste");
        return;
    }
    // Refus « pas un fichier ordinaire », pas un échec d'ouverture quelconque.
    let error = read_for_execution(&link).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{error}");
    assert!(candidates(&tmp).iter().all(|c| c.path != link));
}

/// Windows : un fichier tenu ouvert sans partage reste lisible par le scan, qui ne
/// demande que ses attributs. Constat de la tâche 3 du plan v0.2.
#[cfg(windows)]
#[test]
fn identity_of_exclusively_open_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_dir, tmp) = tree();
    let _holder = File::options()
        .read(true)
        .share_mode(0)
        .open(tmp.join("keep.tmp"))
        .unwrap();
    let entries = StdFileSystem.walk(&tmp);
    assert!(
        entries
            .iter()
            .any(|e| matches!(e, Ok(c) if c.path == tmp.join("keep.tmp"))),
        "{entries:?}"
    );
}

#[test]
fn extracted_file_looks_recent() {
    let (_dir, tmp) = tree();
    let keep = tmp.join("keep.tmp");
    let month_ago = SystemTime::now() - 30 * DAY;
    File::options()
        .write(true)
        .open(&keep)
        .unwrap()
        .set_modified(month_ago)
        .unwrap();
    let found = candidates(&tmp);
    // Tolérance : la précision des dates dépend du système de fichiers.
    let gap = found[0]
        .identity
        .modified
        .max(month_ago)
        .duration_since(found[0].identity.modified.min(month_ago));
    assert!(gap.unwrap() < Duration::from_secs(2));
    assert!(found[0].changed > SystemTime::now() - DAY);
}

#[cfg(windows)]
fn set_dates(path: &Path, modified: SystemTime, created: SystemTime) {
    use std::os::windows::fs::FileTimesExt;
    let times = fs::FileTimes::new()
        .set_modified(modified)
        .set_created(created);
    let file = File::options().write(true).open(path).unwrap();
    file.set_times(times).unwrap();
}

/// Windows : les dates du dossier suffisent à écarter un fichier trop récent ; la plus récente
/// des deux compte.
#[cfg(windows)]
#[test]
fn folder_dates_skip_a_recent_file() {
    let (_dir, tmp) = tree();
    let now = SystemTime::now();
    let month_ago = now - 30 * DAY;
    for (name, modified, created) in [
        ("keep.tmp", month_ago, month_ago),
        ("extracted.tmp", month_ago, now - DAY),
        ("rewritten.tmp", now - DAY, month_ago),
    ] {
        fs::write(tmp.join(name), b"x").unwrap();
        set_dates(&tmp.join(name), modified, created);
    }
    let (mut read, mut recent) = (Vec::new(), 0);
    let too_recent = |_: &Path, date| date > now - 7 * DAY;
    StdFileSystem.visit(&tmp, &too_recent, &mut |entry| {
        match entry {
            Visited::Read(file) => read.push(file.unwrap().path),
            Visited::Recent => recent += 1,
            Visited::Other => {}
        }
        std::ops::ControlFlow::Continue(())
    });
    assert_eq!((read, recent), (vec![tmp.join("keep.tmp")], 2));
}

/// Le même parcours, qui ouvre tout.
#[cfg(windows)]
struct OpensAll;

#[cfg(windows)]
impl FileSystem for OpensAll {
    fn visit(
        &self,
        root: &Path,
        _: zaki_application::TooRecent,
        visitor: zaki_application::Visitor,
    ) {
        StdFileSystem.visit(root, &|_, _| false, visitor);
    }
}

/// Windows : écarter les fichiers récents d'après leur dossier ne change ni les constats, ni le
/// nombre de fichiers vus, ni le signalement d'une date future.
#[cfg(windows)]
#[test]
fn skipping_recent_files_keeps_findings_and_future_dates() {
    use zaki_application::{Environment, builtin_rules, scan_while};
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let env = support::TestEnvironment::new(&base);
    fs::create_dir_all(env.root.join("sub")).unwrap();
    // L'instant de l'analyse, à quelques secondes près : aucune date n'est au bord.
    let now = env.now();
    let ages = [40, 8, 6, 1];
    for (n, modified) in ages.into_iter().enumerate() {
        for (m, created) in ages.into_iter().enumerate() {
            let path = env.root.join("sub").join(format!("{n}{m}.tmp"));
            fs::write(&path, b"x").unwrap();
            set_dates(&path, now - modified * DAY, now - created * DAY);
        }
    }
    let future = env.root.join("future.tmp");
    fs::write(&future, b"x").unwrap();
    set_dates(&future, now + DAY, now - 40 * DAY);
    let rules = builtin_rules().unwrap();
    let run = |fs: &dyn FileSystem| {
        let mut seen = 0;
        let report = scan_while(&rules, &env, fs, &mut |_, n| {
            seen = n;
            std::ops::ControlFlow::Continue(())
        });
        (report.unwrap(), seen)
    };
    let (report, seen) = run(&StdFileSystem);
    assert_eq!(
        (report.findings.len(), report.issues.len(), seen),
        (4, 1, 17)
    );
    assert_eq!((report, seen), run(&OpensAll));
}

/// Lecture des chemins seulement : aucun parcours.
#[test]
fn protects_user_folders() {
    use zaki_application::Environment;
    let protected = zaki_infra::SystemEnvironment::new()
        .protected_paths()
        .unwrap();
    let folders = [
        dirs::home_dir(),
        dirs::document_dir(),
        dirs::desktop_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
    ];
    // Le dossier personnel existe partout ; Documents aussi hors Linux, où un
    // poste sans `user-dirs.dirs` n'a pas de dossiers XDG.
    assert!(folders[0].is_some());
    if cfg!(not(target_os = "linux")) {
        assert!(folders[1].is_some());
    }
    for folder in folders.into_iter().flatten() {
        assert!(!protected.allows_root(&folder), "{}", folder.display());
    }
}

#[test]
fn allowed_roots_are_canonical() {
    use zaki_application::Environment;
    let roots = zaki_infra::SystemEnvironment::new().allowed_roots(zaki_domain::RootVar::UserTemp);
    assert!(!roots.is_empty());
    for root in roots {
        assert_eq!(
            root.as_os_str(),
            fs::canonicalize(&root).unwrap().as_os_str()
        );
    }
}

/// Lecture seule. Échoue si `TMP`, `TEMP` ou `TMPDIR` sont redirigés : la CLI
/// refuserait alors ce dossier.
#[test]
fn default_temp_is_allowed() {
    use zaki_application::Environment;
    let env = zaki_infra::SystemEnvironment::new();
    let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
    let resolved = env.resolve(zaki_domain::RootVar::UserTemp).unwrap();
    assert_eq!(resolved.as_os_str(), temp.as_os_str());
    let roots = env.allowed_roots(zaki_domain::RootVar::UserTemp);
    assert!(
        roots
            .iter()
            .any(|root| root.as_os_str() == temp.as_os_str()),
        "{} absent de {roots:?}",
        temp.display()
    );
}

/// macOS : dossier créé en NFD (`e` + accent), protégé en NFC (`é`).
#[cfg(target_os = "macos")]
#[test]
fn unicode_forms_of_protected_folder() {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let nfd = base.join("e\u{301}");
    fs::create_dir(&nfd).unwrap();
    fs::write(nfd.join("f.tmp"), b"x").unwrap();
    let nfc = fs::canonicalize(base.join("\u{e9}")).unwrap();
    let protected = zaki_domain::ProtectedPaths::new(vec![], vec![nfc.clone()]).unwrap();
    let listed = candidates(&base);
    assert_eq!(listed.len(), 1);
    assert!(
        !protected.allows_target(&listed[0].path),
        "protégé {:?}, listé {:?}",
        nfc,
        listed[0].path
    );
}

/// Sonde lancée par `allowlist_ignores_temp_variables` dans un processus fils.
#[test]
#[ignore = "lancé par allowlist_ignores_temp_variables"]
fn print_allowed_roots() {
    use zaki_application::Environment;
    let env = zaki_infra::SystemEnvironment::new();
    let resolved = env.resolve(zaki_domain::RootVar::UserTemp).unwrap();
    println!("RESOLVED={}", resolved.display());
    for root in env.allowed_roots(zaki_domain::RootVar::UserTemp) {
        println!("ROOT={}", root.display());
    }
}

fn probe_lines(stdout: &[u8], prefix: &str) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| line.strip_prefix(prefix).map(str::to_owned))
        .collect()
}

/// La liste blanche ne suit pas `TEMP`, `TMP` ni `TMPDIR` ; la racine résolue, si.
#[test]
fn allowlist_ignores_temp_variables() {
    use zaki_application::Environment;
    let dir = tempfile::tempdir().unwrap();
    let redirected = fs::canonicalize(dir.path()).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["print_allowed_roots", "--exact", "--ignored", "--nocapture"])
        .env("TEMP", &redirected)
        .env("TMP", &redirected)
        .env("TMPDIR", &redirected)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        probe_lines(&output.stdout, "RESOLVED="),
        vec![redirected.display().to_string()]
    );
    let expected: Vec<String> = zaki_infra::SystemEnvironment::new()
        .allowed_roots(zaki_domain::RootVar::UserTemp)
        .iter()
        .map(|root| root.display().to_string())
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(probe_lines(&output.stdout, "ROOT="), expected);
}

/// Noms des dossiers personnels protégés par défaut sous Linux.
#[cfg(target_os = "linux")]
const HOME_FOLDERS: [&str; 8] = [
    "Documents",
    "Desktop",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "Public",
    "Templates",
];

/// Sonde lancée par `protects_default_home_folders_without_user_dirs`, dans un
/// processus fils dont `HOME` est un dossier du test. Lecture des chemins seulement.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "sonde lancée par protects_default_home_folders_without_user_dirs"]
fn print_home_protection() {
    use zaki_application::Environment;
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    let protected = zaki_infra::SystemEnvironment::new()
        .protected_paths()
        .unwrap();
    for name in HOME_FOLDERS {
        let folder = home.join(name);
        if !protected.allows_root(&folder) && !protected.allows_target(&folder.join("a.txt")) {
            println!("REFUSED={name}");
        }
    }
    // Le dossier personnel reste exact : la quarantaine vit dessous.
    let data = home.join(".local").join("share").join("x");
    println!("DATA_ALLOWED={}", protected.allows_target(&data));
}

/// Linux sans `user-dirs.dirs` : les dossiers personnels par défaut restent protégés.
#[cfg(target_os = "linux")]
#[test]
fn protects_default_home_folders_without_user_dirs() {
    let home = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "print_home_protection",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", config.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        probe_lines(&output.stdout, "REFUSED="),
        HOME_FOLDERS.to_vec()
    );
    assert_eq!(probe_lines(&output.stdout, "DATA_ALLOWED="), vec!["true"]);
}

/// La quarantaine réelle est un sous-arbre protégé. Lecture seule : rien n'est créé.
#[test]
fn quarantine_is_protected_subtree() {
    use zaki_application::Environment;
    let env = zaki_infra::SystemEnvironment::new();
    let quarantine = env.quarantine_dir().unwrap();
    let protected = env.protected_paths().unwrap();
    assert!(!protected.allows_root(&quarantine));
    assert!(!protected.allows_target(&quarantine.join("1").join("files").join("0")));
}

/// Sous Windows, refuse de lire les vrais caches hors du runner jetable, même avec
/// `--include-ignored`.
fn assert_disposable() {
    let is = |name: &str, expected: &str| std::env::var(name).is_ok_and(|value| value == expected);
    let runner = is("GITHUB_ACTIONS", "true") && is("RUNNER_ENVIRONMENT", "github-hosted");
    assert!(
        cfg!(not(windows)) || runner,
        "refusé : lirait les vrais caches de cette machine"
    );
}

/// Les racines réelles des caches, sur le runner seulement. Rien n'y est listé.
#[cfg(windows)]
#[test]
#[ignore = "lit les vrais caches : runner de la CI seulement"]
fn real_cache_roots_are_the_fixed_folders() {
    use zaki_application::Environment;
    use zaki_domain::RootVar;
    assert_disposable();
    let env = zaki_infra::SystemEnvironment::new();
    for (var, end) in [
        (RootVar::NpmCache, r"\appdata\local\npm-cache\_cacache"),
        (RootVar::NugetHttp, r"\appdata\local\nuget\v3-cache"),
        (
            RootVar::VscodeVsix,
            r"\appdata\roaming\code\cachedextensionvsixs",
        ),
        (RootVar::PipHttp, r"\appdata\local\pip\cache\http-v2"),
        (RootVar::HuggingFace, r"\.cache\huggingface\hub"),
        (RootVar::Whisper, r"\.cache\whisper"),
    ] {
        let roots = env.allowed_roots(var);
        println!("{var:?} : {roots:?}, {:?}", env.resolve(var));
        let [root] = &roots[..] else {
            panic!("{var:?} : {roots:?}");
        };
        let root = root.to_str().unwrap().to_lowercase();
        assert!(root.ends_with(end), "{root}");
    }
}

/// L'emplacement réel de la quarantaine passe le contrôle sur cette machine.
#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn real_quarantine_location_is_valid() {
    assert_disposable();
    let env = zaki_infra::SystemEnvironment::new();
    let quarantine = zaki_application::validate_quarantine_dir(&env).unwrap();
    println!("quarantaine : {}", quarantine.display());
}

/// Sonde : contrôle la quarantaine avec l'environnement du processus, sans rien créer.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "sonde lancée par xdg_data_home_in_tmp_is_refused"]
fn print_quarantine_check() {
    use zaki_application::Environment;
    let env = zaki_infra::SystemEnvironment::new();
    let result = zaki_application::validate_quarantine_dir(&env);
    println!("REFUSED={}", result.is_err());
    println!("PATH={}", env.quarantine_dir().unwrap().display());
}

/// Linux : `XDG_DATA_HOME` sous `/tmp` place la quarantaine hors de sa zone : refusée.
#[cfg(target_os = "linux")]
#[test]
fn xdg_data_home_in_tmp_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "print_quarantine_check",
            "--exact",
            "--ignored",
            "--nocapture",
        ])
        .env("XDG_DATA_HOME", data.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(probe_lines(&output.stdout, "REFUSED="), vec!["true"]);
    let path = probe_lines(&output.stdout, "PATH=");
    assert_eq!(path.len(), 1);
    assert!(path[0].starts_with(&*fs::canonicalize(data.path()).unwrap().to_string_lossy()));
    assert_eq!(
        fs::read_dir(data.path()).unwrap().count(),
        0,
        "rien n'est créé"
    );
}
