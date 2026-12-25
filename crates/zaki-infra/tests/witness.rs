//! Témoin : `scan` réel sur un arbre `tempfile`, sans aucun effet de bord.

#![forbid(unsafe_code)]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{Environment, QuarantineRefused, ScanIssue, builtin_rules, scan};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};
use zaki_infra::{CacheRoots, StdFileSystem, SystemEnvironment};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Racine et liste blanche : l'arbre du test ; le reste : le vrai système,
/// sauf l'heure, avancée de `ahead` pour vieillir les fichiers sans attendre.
struct WitnessEnvironment {
    root: PathBuf,
    system: SystemEnvironment,
    ahead: Duration,
}

impl zaki_application::Processes for WitnessEnvironment {
    fn names(&self) -> std::io::Result<Vec<String>> {
        Ok(Vec::new())
    }
}

impl Environment for WitnessEnvironment {
    fn platform(&self) -> Platform {
        self.system.platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        match var {
            RootVar::UserTemp => Ok(self.root.clone()),
            // Aucun cache : jamais ceux du système.
            cache => CacheRoots::default().resolve(cache),
        }
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        match var {
            RootVar::UserTemp => vec![self.root.clone()],
            _ => Vec::new(),
        }
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        self.allowed_roots(var)
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        self.system.protected_paths()
    }
    fn now(&self) -> SystemTime {
        self.system.now() + self.ahead
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.system.quarantine_dir()
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        self.system.home_dir()
    }
}

fn witness(ahead: Duration) -> (tempfile::TempDir, WitnessEnvironment) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::write(root.join("a.tmp"), b"aaaa").unwrap();
    fs::write(root.join("sub").join("b.tmp"), b"bb").unwrap();
    let env = WitnessEnvironment {
        root,
        system: SystemEnvironment::new(),
        ahead,
    };
    (dir, env)
}

/// `(chemin, taille, date de modification)` de tout l'arbre, sans suivre de lien.
fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        entries.push((path.clone(), metadata.len(), metadata.modified().unwrap()));
        if metadata.is_dir() {
            entries.extend(snapshot(&path));
        }
    }
    entries.sort();
    entries
}

#[test]
fn scan_has_no_side_effect() {
    let (_dir, env) = witness(8 * DAY);
    let before = snapshot(&env.root);
    let report = scan(&builtin_rules().unwrap(), &env, &StdFileSystem);
    assert_eq!(report.findings.len(), 2, "{report:?}");
    assert_eq!(snapshot(&env.root), before);
}

#[test]
fn lists_only_old_files() {
    // Vu depuis « dans 8 jours » : a.tmp et b.tmp ont 8 jours, recent.tmp un seul.
    let (_dir, env) = witness(8 * DAY);
    let recent = env.root.join("recent.tmp");
    fs::write(&recent, b"r").unwrap();
    File::options()
        .write(true)
        .open(&recent)
        .unwrap()
        .set_modified(SystemTime::now() + 7 * DAY)
        .unwrap();
    let report = scan(&builtin_rules().unwrap(), &env, &StdFileSystem);
    let paths: Vec<_> = report.findings.iter().map(|f| f.path.clone()).collect();
    assert_eq!(
        paths,
        vec![env.root.join("a.tmp"), env.root.join("sub").join("b.tmp")]
    );
    assert!(report.issues.is_empty(), "{:?}", report.issues);
}
