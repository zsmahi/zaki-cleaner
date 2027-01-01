//! Enregistrements du journal d'une exécution : ce qui est écrit avant et après
//! chaque déplacement. Le format sur disque appartient à l'infrastructure.

use std::path::PathBuf;
use std::time::SystemTime;

use crate::{Detail, RuleId, TargetIdentity};

/// Version du schéma du journal, écrite dans l'en-tête.
pub const JOURNAL_SCHEMA: u32 = 1;

/// Schéma déclaré par la ligne ajoutée avant la première purge d'une exécution
/// (`Record::SchemaRaised`) ; l'en-tête, lui, ne change jamais (ADR 0005).
pub const PURGE_SCHEMA: u32 = 2;

/// En-tête : une fois, en tête du journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Nom du dossier de l'exécution.
    pub execution: String,
    pub scanned_at: SystemTime,
    pub approved_at: SystemTime,
    pub schema: u32,
}

impl Header {
    /// Jours entiers écoulés depuis l'approbation ; `None` si sa date est incohérente :
    /// future, antérieure au scan ou à 1970.
    pub fn days_in_quarantine(&self, now: SystemTime) -> Option<u64> {
        const DAY: u64 = 24 * 60 * 60;
        self.approved_at.duration_since(self.scanned_at).ok()?;
        self.approved_at
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()?;
        let elapsed = now.duration_since(self.approved_at).ok()?;
        Some(elapsed.as_secs() / DAY)
    }
}

/// Élément prévu : écrit et synchronisé avant son déplacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// Numéro de l'élément, et son nom dans le dossier des fichiers.
    pub item: u64,
    pub origin: PathBuf,
    pub identity: TargetIdentity,
    pub rule_id: RuleId,
    pub rule_version: u32,
}

/// Pourquoi une action a été ignorée : la cible a changé, ce n'est pas un échec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IgnoreReason {
    /// Identité différente, ou plus un fichier ordinaire.
    Changed,
    Vanished,
    /// Désormais protégée, hors de la racine, ou derrière un lien.
    Protected,
    /// La règle ne la retient plus (âge, propriétaire, date).
    NoLongerSelected,
}

/// Pourquoi une action a échoué sur une cible inchangée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    Locked,
    PermissionDenied,
    OtherVolume,
    /// Emplacement de destination occupé.
    Occupied,
    /// Le système de fichiers ne sait pas renommer sans écraser.
    Unsupported,
    Io(Detail),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Header(Header),
    Planned(Planned),
    Done {
        item: u64,
    },
    /// Identité différente après le déplacement : remis à l'origine.
    PutBack {
        item: u64,
    },
    /// En quarantaine avec une autre identité que celle du scan : modifié.
    KeptModified {
        item: u64,
        identity: TargetIdentity,
    },
    Ignored {
        item: u64,
        reason: IgnoreReason,
    },
    Failed {
        item: u64,
        reason: Failure,
    },
    /// Jamais déplacé : constaté par la réconciliation, ou laissé avec le reste d'un cache de
    /// navigateur.
    NotExecuted {
        item: u64,
    },
    /// Réconciliation : ni en quarantaine, ni à l'origine avec son identité.
    Missing {
        item: u64,
    },
    /// Autre chose qu'un fichier (dossier, lien, jonction) a pris la place de la
    /// cible et se trouve en quarantaine sans pouvoir être remis : conservé, non
    /// restaurable par l'outil.
    KeptSubstitute {
        item: u64,
    },
    /// Restauration prévue, avec l'identité lue en quarantaine juste avant : la
    /// réconciliation reconnaît à l'origine le fichier déplacé, même modifié.
    RestorePlanned {
        item: u64,
        identity: TargetIdentity,
    },
    /// Dossier recréé sous la racine pour une restauration.
    DirCreated {
        path: PathBuf,
    },
    Restored {
        item: u64,
    },
    RestoreFailed {
        item: u64,
        reason: Failure,
    },
    /// Réconciliation : restauration prévue, jamais faite ; toujours en quarantaine.
    RestoreNotExecuted {
        item: u64,
    },
    /// Réconciliation : restauration prévue, ni à l'origine ni en quarantaine.
    RestoreMissing {
        item: u64,
    },
    Finished,
    /// Le journal passe à `PURGE_SCHEMA` : une fois, avant la première purge prévue.
    SchemaRaised,
    /// Purge prévue, avec l'identité affichée avant la confirmation.
    PurgePlanned {
        item: u64,
        identity: TargetIdentity,
    },
    /// Détruit, absence constatée.
    Purged {
        item: u64,
    },
    /// Changé depuis l'affichage : pas détruit, toujours en quarantaine.
    PurgeIgnored {
        item: u64,
    },
    PurgeFailed {
        item: u64,
        reason: Failure,
    },
    /// Réconciliation : purge prévue, élément toujours en quarantaine.
    PurgeNotExecuted {
        item: u64,
    },
    /// Réconciliation : purge prévue, plus rien en quarantaine.
    PurgeFoundGone {
        item: u64,
    },
}

impl Record {
    /// Numéro de l'élément d'une issue ; aucun pour l'en-tête, `Planned`, un
    /// dossier recréé, la fin et le changement de schéma.
    pub fn item(&self) -> Option<u64> {
        match self {
            Record::Done { item }
            | Record::PutBack { item }
            | Record::KeptModified { item, .. }
            | Record::Ignored { item, .. }
            | Record::Failed { item, .. }
            | Record::NotExecuted { item }
            | Record::Missing { item }
            | Record::KeptSubstitute { item }
            | Record::RestorePlanned { item, .. }
            | Record::Restored { item }
            | Record::RestoreFailed { item, .. }
            | Record::RestoreNotExecuted { item }
            | Record::RestoreMissing { item }
            | Record::PurgePlanned { item, .. }
            | Record::Purged { item }
            | Record::PurgeIgnored { item }
            | Record::PurgeFailed { item, .. }
            | Record::PurgeNotExecuted { item }
            | Record::PurgeFoundGone { item } => Some(*item),
            Record::Header(_)
            | Record::Planned(_)
            | Record::DirCreated { .. }
            | Record::Finished
            | Record::SchemaRaised => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const HOUR: Duration = Duration::from_secs(3600);
    const DAY: Duration = Duration::from_secs(24 * 3600);

    /// Scanné, puis approuvé une heure après, 1000 jours après 1970.
    fn header() -> (Header, SystemTime) {
        let approved_at = SystemTime::UNIX_EPOCH + DAY * 1000;
        let header = Header {
            execution: "1".into(),
            scanned_at: approved_at - HOUR,
            approved_at,
            schema: JOURNAL_SCHEMA,
        };
        (header, approved_at)
    }

    #[test]
    fn duration_in_whole_days() {
        let (header, approved) = header();
        for (elapsed, days) in [
            (Duration::ZERO, 0),
            (DAY - HOUR, 0),
            (DAY, 1),
            (DAY * 3 - HOUR, 2),
            (DAY * 400, 400),
        ] {
            assert_eq!(header.days_in_quarantine(approved + elapsed), Some(days));
        }
    }

    #[test]
    fn duration_is_unknown_when_date_is_incoherent() {
        let (header, approved) = header();
        let now = approved + DAY;
        let with = |scanned_at, approved_at| Header {
            scanned_at,
            approved_at,
            ..header.clone()
        };
        let before_1970 = SystemTime::UNIX_EPOCH - DAY;
        for (case, header) in [
            ("future", with(approved, now + HOUR)),
            ("antérieure au scan", with(approved + HOUR, approved)),
            ("antérieure à 1970", with(before_1970 - HOUR, before_1970)),
        ] {
            assert_eq!(header.days_in_quarantine(now), None, "{case}");
        }
    }
}
