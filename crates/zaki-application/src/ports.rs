//! Ports du scan : ce que le cas d'usage attend du système, sans le connaître.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_domain::{
    Candidate, Failure, IgnoreReason, InvalidProtectedPath, Platform, ProtectedPaths, Record,
    RootVar, TargetIdentity,
};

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

/// Issue d'un élément qui ne finit pas en quarantaine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// La cible a changé, a disparu ou est désormais protégée : pas un échec.
    Ignored(IgnoreReason),
    Failed(Failure),
}

/// Ce que la cible doit respecter à l'exécution : être sous la racine recontrôlée
/// et hors des chemins protégés, sur son chemin réel.
pub struct RootCheck {
    pub root: PathBuf,
    pub protected: ProtectedPaths,
}

/// Quarantaine d'une exécution, découpée en étapes pour qu'un test agisse entre
/// deux d'entre elles. Rien n'est jamais remplacé.
pub trait QuarantineStore {
    /// Cible ouverte sans suivre de lien et contrôlée sur son chemin réel.
    type Target;
    /// Élément déplacé dans la quarantaine.
    type Moved;

    /// Volume de la quarantaine.
    fn volume(&self) -> u64;
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<Self::Target, Outcome>;
    /// Relit la cible ouverte, par la même fonction que le scan.
    fn reread(&self, target: &Self::Target) -> Result<Candidate, Outcome>;
    /// Déplace la cible sous le numéro `item`, sans écrasement.
    fn move_in(&self, target: Self::Target, item: u64) -> Result<Self::Moved, Outcome>;
    /// Identité de ce qui porte le numéro `item` ; `None` s'il n'y a rien ou si ce
    /// n'est pas un fichier ordinaire. Une erreur : le disque n'a pas pu être lu.
    fn identity_in_quarantine(&self, item: u64) -> io::Result<Option<TargetIdentity>>;
    /// Identité de ce qui se trouve au chemin d'origine, sans suivre de lien ;
    /// `None` s'il n'y a rien ou si ce n'est pas un fichier ordinaire. Sert à la
    /// réconciliation. Une erreur : le disque n'a pas pu être lu.
    fn identity_at(&self, path: &Path) -> io::Result<Option<TargetIdentity>>;
    /// Remet l'élément à sa place, sans écrasement.
    fn move_back(&self, moved: Self::Moved) -> Result<(), Outcome>;
    /// Unix : rend durables les deux entrées de dossier touchées.
    fn sync_dirs(&self, moved: &Self::Moved) -> io::Result<()>;
}

/// Journal d'une exécution, en ajout seul : chaque ajout est synchronisé avant de
/// rendre la main. Une erreur arrête tout.
pub trait Journal {
    fn append(&mut self, record: &Record) -> io::Result<()>;
}
