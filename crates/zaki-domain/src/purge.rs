//! Plan de purge : les fichiers en quarantaine montrés avant la confirmation, puis
//! approuvés. Il n'existe qu'en mémoire, le temps d'une commande (ADR 0001).

use std::path::PathBuf;

use crate::{RuleId, TargetIdentity};

/// Un fichier en quarantaine comparé, à l'affichage, à la dernière identité notée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Unchanged,
    /// Le même fichier, taille ou date changée : purgeable, affiché « MODIFIÉ ».
    Modified,
    /// Autre volume ou autre identifiant : pas le fichier mis en quarantaine.
    OtherFile,
}

pub fn compare_with_journal(noted: &TargetIdentity, seen: &TargetIdentity) -> Comparison {
    if (noted.volume, noted.file) != (seen.volume, seen.file) {
        Comparison::OtherFile
    } else if noted == seen {
        Comparison::Unchanged
    } else {
        Comparison::Modified
    }
}

/// Ce qui a été affiché d'un élément : la seule référence juste avant sa destruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub item: u64,
    pub identity: TargetIdentity,
    pub links: u64,
}

/// Un élément du plan, avec tout ce que l'affichage en dit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgeEntry {
    pub shown: Shown,
    pub rule_id: RuleId,
    /// Affiché seulement : il ne désigne jamais ce qui est détruit.
    pub origin: PathBuf,
    /// Place sur le disque ; `None` si elle n'a pas pu être lue.
    pub allocated: Option<u64>,
    /// Changé depuis le scan ou depuis sa mise en quarantaine.
    pub modified: bool,
}

/// Plan montré, pas encore approuvé ; jamais vide.
///
/// ```compile_fail
/// let plan = zaki_domain::PurgePlan { execution: "1".into(), entries: Vec::new() };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgePlan {
    execution: String,
    entries: Vec<PurgeEntry>,
}

impl PurgePlan {
    /// `None` s'il n'y a rien à purger : aucune question ne se pose.
    pub fn new(execution: String, entries: Vec<PurgeEntry>) -> Option<Self> {
        (!entries.is_empty()).then_some(Self { execution, entries })
    }

    pub fn execution(&self) -> &str {
        &self.execution
    }

    pub fn entries(&self) -> &[PurgeEntry] {
        &self.entries
    }

    /// Seul chemin vers une purge approuvée.
    pub fn approve(self) -> ApprovedPurge {
        ApprovedPurge {
            execution: self.execution,
            entries: self.entries,
        }
    }
}

/// Purge approuvée : exactement ce qui a été montré. Pas de `Clone` : une purge la
/// consomme.
///
/// ```compile_fail
/// let purge = zaki_domain::ApprovedPurge { execution: "1".into(), entries: Vec::new() };
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovedPurge {
    execution: String,
    entries: Vec<PurgeEntry>,
}

impl ApprovedPurge {
    pub fn execution(&self) -> &str {
        &self.execution
    }

    pub fn entries(&self) -> &[PurgeEntry] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn same_file_is_recognized_by_volume_and_number() {
        let noted = TargetIdentity {
            volume: 1,
            file: 7,
            size: 10,
            modified: SystemTime::UNIX_EPOCH,
        };
        let with = |change: fn(&mut TargetIdentity)| {
            let mut seen = noted.clone();
            change(&mut seen);
            compare_with_journal(&noted, &seen)
        };
        assert_eq!(with(|_| {}), Comparison::Unchanged);
        assert_eq!(with(|id| id.size = 11), Comparison::Modified);
        let later = |id: &mut TargetIdentity| id.modified += Duration::from_micros(1);
        assert_eq!(with(later), Comparison::Modified);
        assert_eq!(with(|id| id.volume = 2), Comparison::OtherFile);
        assert_eq!(with(|id| id.file = 8), Comparison::OtherFile);
    }

    #[test]
    fn empty_plan_does_not_exist() {
        assert_eq!(PurgePlan::new("1".into(), Vec::new()), None);
    }
}
