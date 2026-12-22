//! Ports du scan : ce que le cas d'usage attend du système, sans le connaître.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_domain::{Candidate, InvalidProtectedPath, Platform, ProtectedPaths, RootVar};

use crate::quarantine::QuarantineRefused;
use crate::scan::ScanIssue;

/// Parcours en lecture seule d'une racine.
pub trait FileSystem {
    fn walk(&self, root: &Path) -> Vec<Result<Candidate, ScanIssue>>;
}

pub trait Environment {
    fn platform(&self) -> Platform;
    /// Chemin canonique de la racine.
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue>;
    /// Liste blanche des racines, en chemins canoniques.
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf>;
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath>;
    fn now(&self) -> SystemTime;
    /// Dossier de la quarantaine, canonique même s'il n'existe pas encore
    /// (ancêtre existant canonisé, suivi des noms manquants). Rien n'est créé.
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused>;
    /// Dossier personnel, canonique.
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused>;
}
