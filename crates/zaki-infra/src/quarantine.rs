//! La quarantaine sur disque : un dossier privé, son verrou, et un dossier par
//! exécution, nommé par un numéro (`1`, `2`…), avec son journal et ses fichiers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::{Execution, LockedQuarantine, Quarantine, QuarantineUnavailable};

use crate::destroy::VerifiedFiles;
use crate::journal_file::{JournalFile, LockError, QuarantineLock, Unreadable};
use crate::store::{DirId, FsQuarantineStore, dir_id, prepare_store, volume_at};
use crate::sys;

/// La quarantaine sur disque, dans le dossier que le cas d'usage a validé.
#[derive(Debug, Default)]
pub struct FsQuarantine;

/// Quarantaine préparée et verrouillée jusqu'à l'abandon de cette valeur.
#[derive(Debug)]
pub struct LockedFsQuarantine {
    dir: PathBuf,
    id: DirId,
    _lock: QuarantineLock,
}

impl Quarantine for FsQuarantine {
    type Locked = LockedFsQuarantine;

    fn volume(&self, dir: &Path) -> io::Result<u64> {
        let existing = dir
            .ancestors()
            .find(|ancestor| fs::symlink_metadata(ancestor).is_ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "aucun ancêtre existant"))?;
        volume_at(existing)
    }

    fn lock(&self, dir: &Path) -> Result<LockedFsQuarantine, QuarantineUnavailable> {
        prepare_store(dir).map_err(QuarantineUnavailable::Refused)?;
        let lock = QuarantineLock::acquire(dir).map_err(|error| match error {
            LockError::Locked => QuarantineUnavailable::Locked,
            LockError::Io(error) => QuarantineUnavailable::Io(error.to_string()),
        })?;
        let id = sys::open_directory(dir)
            .and_then(|dir| dir_id(&dir))
            .map_err(|error| QuarantineUnavailable::Io(error.to_string()))?;
        Ok(LockedFsQuarantine {
            dir: dir.into(),
            id,
            _lock: lock,
        })
    }
}

impl LockedFsQuarantine {
    /// Ouvre et vérifie les dossiers de l'exécution `name`, un niveau à la fois.
    #[doc(hidden)]
    pub fn verified_files(&self, name: &str) -> io::Result<VerifiedFiles> {
        execution_number(name)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "exécution inconnue"))?;
        VerifiedFiles::open(&self.dir, name, self.id)
    }

    /// Pour les tests : un autre volume que le vrai.
    #[doc(hidden)]
    pub fn with_volume(mut self, volume: u64) -> Self {
        self.id.volume = volume;
        self
    }
}

impl LockedQuarantine for LockedFsQuarantine {
    type Store = FsQuarantineStore;
    type Journal = JournalFile;

    /// Les dossiers (pas les liens) dont le nom est un numéro sans zéro en tête.
    fn executions(&self) -> io::Result<Vec<String>> {
        let mut numbers = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let number = entry.file_name().to_str().and_then(execution_number);
            if let Some(number) = number
                && entry.file_type()?.is_dir()
            {
                numbers.push(number);
            }
        }
        numbers.sort_unstable();
        Ok(numbers.into_iter().map(|n| n.to_string()).collect())
    }

    fn open(&self, name: &str) -> Result<Execution<JournalFile, FsQuarantineStore>, String> {
        execution_number(name).ok_or_else(|| format!("exécution inconnue : {name}"))?;
        let refused = |error: io::Error| format!("dossier des fichiers illisible : {error}");
        // Dossiers d'abord, vérifiés de nouveau une fois le journal ouvert par son
        // chemin : le journal est bien celui de ces fichiers.
        let files = self.verified_files(name).map_err(refused)?;
        let (journal, content) =
            JournalFile::open(&self.dir.join(name)).map_err(|error| unreadable(&error))?;
        files.still_in_place().map_err(refused)?;
        let store = FsQuarantineStore::new(files).map_err(refused)?;
        Ok(Execution {
            name: name.into(),
            journal,
            records: content.records,
            store,
        })
    }

    /// Le numéro suit le plus grand nom-numéro présent, quel que soit son type :
    /// un fichier ou un lien qui porterait le suivant ne bloque pas la quarantaine.
    fn create(&self) -> io::Result<Execution<JournalFile, FsQuarantineStore>> {
        let mut last = 0;
        for entry in fs::read_dir(&self.dir)? {
            if let Some(number) = entry?.file_name().to_str().and_then(execution_number) {
                last = last.max(number);
            }
        }
        let name = last
            .checked_add(1)
            .ok_or_else(|| io::Error::other("plus aucun numéro d'exécution libre"))?
            .to_string();
        let journal = JournalFile::create(&self.dir.join(&name))?;
        let store = FsQuarantineStore::new(self.verified_files(&name)?)?;
        Ok(Execution {
            name,
            journal,
            records: Vec::new(),
            store,
        })
    }
}

/// Un numéro d'exécution : chiffres seulement, sans zéro en tête, non nul.
fn execution_number(name: &str) -> Option<u64> {
    let canonical =
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) && !name.starts_with('0');
    canonical.then(|| name.parse().ok()).flatten()
}

fn unreadable(error: &Unreadable) -> String {
    match error {
        Unreadable::Io(error) => format!("journal illisible : {error}"),
        Unreadable::Line(line) => format!("journal invalide à la ligne {line}"),
        Unreadable::Unknown(line) => {
            format!("journal d'une version plus récente (ligne {line} inconnue)")
        }
        Unreadable::NotRegular => "journal : pas un fichier ordinaire".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn execution_numbers_are_canonical() {
        assert_eq!(execution_number("1"), Some(1));
        assert_eq!(execution_number("42"), Some(42));
        for name in [
            "",
            "0",
            "01",
            "+1",
            "1a",
            " 1",
            "١",
            "99999999999999999999999",
        ] {
            assert_eq!(execution_number(name), None, "{name:?}");
        }
    }
}
