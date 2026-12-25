//! Environnement d'essai commun : la racine, le dossier personnel et la quarantaine
//! sont dans le dossier temporaire du test ; le reste vient du vrai système, sauf
//! l'heure, avancée de 30 jours pour vieillir les fichiers sans attendre.

#![allow(dead_code)] // chaque fichier de test n'en utilise qu'une partie

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{CacheFolder, Environment, QuarantineRefused, ScanIssue};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};

pub struct TestEnvironment {
    pub root: PathBuf,
    pub home: PathBuf,
    /// Où mène maintenant le dossier temporaire, s'il n'est plus `root`.
    pub temp: Option<PathBuf>,
    /// La racine est-elle encore dans la liste blanche ?
    pub accepted: bool,
    /// Chemins protégés de l'essai (sous-arbres) ; `None` : ceux du système.
    pub protected: Option<Vec<PathBuf>>,
    /// Caches de l'essai ; vide par défaut : absents. Jamais ceux du système.
    pub caches: zaki_infra::CacheRoots,
    /// Processus de l'essai ; `None` : liste illisible. Jamais ceux du système.
    pub processes: Option<Vec<String>>,
    /// Lectures des processus avant que Chrome soit ouvert ; `None` : jamais.
    pub looks_left: Cell<Option<usize>>,
    system: zaki_infra::SystemEnvironment,
}

impl TestEnvironment {
    /// Racine `base/root`, dossier personnel `base/home`, quarantaine dessous.
    pub fn new(base: &Path) -> Self {
        Self {
            root: base.join("root"),
            home: base.join("home"),
            temp: None,
            accepted: true,
            protected: None,
            caches: zaki_infra::CacheRoots::default(),
            processes: Some(Vec::new()),
            looks_left: Cell::new(None),
            system: zaki_infra::SystemEnvironment::new(),
        }
    }

    pub fn quarantine(&self) -> PathBuf {
        self.home.join("quarantine")
    }
}

impl zaki_application::Processes for TestEnvironment {
    fn names(&self) -> std::io::Result<Vec<String>> {
        match self.looks_left.get() {
            Some(0) => return Ok(vec!["chrome.exe".into()]),
            Some(left) => self.looks_left.set(Some(left - 1)),
            None => {}
        }
        let unreadable = || std::io::Error::other("refusé");
        self.processes.clone().ok_or_else(unreadable)
    }
}

impl Environment for TestEnvironment {
    fn platform(&self) -> Platform {
        self.system.platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        match var {
            RootVar::UserTemp if self.temp.is_some() => Ok(self.temp.clone().unwrap()),
            RootVar::UserTemp => Ok(self.root.clone()),
            cache => self.caches.resolve(cache),
        }
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        if var != RootVar::UserTemp {
            self.caches.allowed(var).into_iter().collect()
        } else if self.accepted {
            vec![self.root.clone()]
        } else {
            Vec::new()
        }
    }
    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        if var.is_browser() {
            return self.caches.browser_roots(var);
        }
        vec![self.resolve(var)]
    }
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        if var.is_browser() {
            return self.caches.accepts(var, root);
        }
        self.allowed_roots(var)
            .iter()
            .any(|allowed| allowed.as_os_str() == root.as_os_str())
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        self.caches.cache_folder(var, path)
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        if var.is_browser() {
            return self.caches.reserved(var);
        }
        self.allowed_roots(var)
    }
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        match &self.protected {
            Some(subtrees) => ProtectedPaths::new(Vec::new(), subtrees.clone()),
            None => self.system.protected_paths(),
        }
    }
    fn now(&self) -> SystemTime {
        self.system.now() + Duration::from_secs(30 * 24 * 60 * 60)
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.quarantine())
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.home.clone())
    }
}

/// Un processus lancé par un test hérite, entre `fork` et `exec`, des descripteurs
/// ouverts des autres tests du même binaire ; sous Unix, le verrou de la
/// quarantaine (`flock`) suit le descripteur et survit un instant à sa fermeture
/// ici (constaté sur la CI macOS, run 22). Un test qui lance un processus, et un
/// test qui prend le verrou pour le reprendre ensuite, tiennent ce garde. Windows
/// n'hérite que des descripteurs désignés : rien à garder.
static SPAWNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn no_spawn() -> Option<std::sync::MutexGuard<'static, ()>> {
    cfg!(unix).then(|| {
        SPAWNS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    })
}

/// Lien de dossier : symbolique sous Unix, jonction sous Windows (sans droits
/// d'administrateur).
#[cfg(unix)]
pub fn link_dir(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
pub fn link_dir(target: &Path, link: &Path) {
    let output = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(output.status.success(), "mklink /J : {output:?}");
}
