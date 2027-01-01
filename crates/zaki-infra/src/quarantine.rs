//! La quarantaine sur disque : un dossier privé, son verrou, et un dossier par
//! exécution, nommé par un numéro (`1`, `2`…), avec son journal et ses fichiers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::{
    EntryKind, Execution, FoundEntry, LockedQuarantine, Quarantine, QuarantineUnavailable,
};

use zaki_domain::{Cause, Detail, HistoryNote};

use crate::destroy::VerifiedFiles;
use crate::history_file;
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
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, Cause::NoAncestor))?;
        volume_at(existing)
    }

    fn lock(&self, dir: &Path) -> Result<LockedFsQuarantine, QuarantineUnavailable> {
        prepare_store(dir).map_err(QuarantineUnavailable::Refused)?;
        let lock = QuarantineLock::acquire(dir).map_err(|error| match error {
            LockError::Locked => QuarantineUnavailable::Locked,
            LockError::Io(error) => QuarantineUnavailable::Io(error.into()),
        })?;
        let id = sys::open_directory(dir)
            .and_then(|dir| dir_id(&dir))
            .map_err(|error| QuarantineUnavailable::Io(error.into()))?;
        Ok(LockedFsQuarantine {
            dir: dir.into(),
            id,
            _lock: lock,
        })
    }

    fn kind_of(&self, path: &Path) -> EntryKind {
        match fs::symlink_metadata(path) {
            Ok(metadata) => kind(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => EntryKind::Nothing,
            Err(_) => EntryKind::Unreadable,
        }
    }
}

impl LockedFsQuarantine {
    /// Ouvre et vérifie les dossiers de l'exécution `name`, un niveau à la fois.
    #[doc(hidden)]
    pub fn verified_files(&self, name: &str) -> io::Result<VerifiedFiles> {
        execution_number(name).ok_or_else(|| Cause::UnknownExecution(name.into()))?;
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

    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>> {
        let files = self.verified_files(name)?;
        let mut found = Vec::new();
        for entry in fs::read_dir(files.path())? {
            let entry = entry?;
            let path = entry.path();
            let kind = FsQuarantine.kind_of(&path);
            let (links, allocated) = match kind {
                EntryKind::Nothing => continue, // parti pendant la lecture
                EntryKind::File => links_and_allocated(&files, &path),
                _ => (None, None),
            };
            let item = entry.file_name().to_str().and_then(|name| {
                let item: u64 = name.parse().ok()?;
                (item.to_string() == name).then_some(item)
            });
            found.push(FoundEntry {
                path,
                item,
                kind,
                links,
                allocated,
            });
        }
        // Ce qui a été lu par son chemin vient bien du dossier vérifié.
        files.still_in_place()?;
        found.sort_by(|a, b| (a.item, &a.path).cmp(&(b.item, &b.path)));
        Ok(found)
    }

    fn open(&self, name: &str) -> Result<Execution<JournalFile, FsQuarantineStore>, Detail> {
        execution_number(name).ok_or_else(|| Cause::UnknownExecution(name.into()))?;
        let refused =
            |error: io::Error| Detail::from(Cause::FilesUnreadable(Box::new(error.into())));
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

    fn note_history(&self, name: &str, note: &HistoryNote) -> io::Result<()> {
        let files = self.verified_files(name)?;
        history_file::append(&self.dir.join(name), note, || files.still_in_place())
    }

    fn past_notes(&self, name: &str) -> Vec<Option<HistoryNote>> {
        let Ok(files) = self.verified_files(name) else {
            return Vec::new();
        };
        let notes = history_file::read(&self.dir.join(name));
        // Ce qui a été lu par son chemin vient bien du dossier vérifié.
        files.still_in_place().map(|()| notes).unwrap_or_default()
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
        let name = last.checked_add(1).ok_or(Cause::NoFreeNumber)?.to_string();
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

#[cfg(unix)]
fn kind(metadata: &fs::Metadata) -> EntryKind {
    let kind = metadata.file_type();
    if kind.is_symlink() {
        EntryKind::FileLink
    } else if kind.is_dir() {
        EntryKind::Directory
    } else if kind.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// Un point d'analyse qui n'est ni un lien ni une jonction est « autre ».
#[cfg(windows)]
fn kind(metadata: &fs::Metadata) -> EntryKind {
    use std::os::windows::fs::FileTypeExt;
    let kind = metadata.file_type();
    if kind.is_symlink_dir() {
        EntryKind::DirectoryLink
    } else if kind.is_symlink_file() {
        EntryKind::FileLink
    } else if crate::store::is_link(metadata) {
        EntryKind::Other
    } else if kind.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    }
}

/// Liens physiques et place sur le disque d'un fichier de `files` ; `None` : illisible.
#[cfg(unix)]
fn links_and_allocated(files: &VerifiedFiles, path: &Path) -> (Option<u64>, Option<u64>) {
    let stat = path
        .file_name()
        .and_then(|name| sys::stat_at(files.dir(), name).ok());
    #[allow(clippy::unnecessary_cast)] // type de `st_nlink` différent selon l'OS
    let links = stat.as_ref().map(|stat| stat.st_nlink as u64);
    (links, stat.as_ref().map(sys::allocated_size))
}

#[cfg(windows)]
fn links_and_allocated(_: &VerifiedFiles, path: &Path) -> (Option<u64>, Option<u64>) {
    let Ok(file) = sys::open_for_identity(path) else {
        return (None, None);
    };
    let links = sys::link_count(&file).ok().map(u64::from);
    (links, sys::allocated_size(&file).ok())
}

/// Un numéro d'exécution : chiffres seulement, sans zéro en tête, non nul.
fn execution_number(name: &str) -> Option<u64> {
    let canonical =
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()) && !name.starts_with('0');
    canonical.then(|| name.parse().ok()).flatten()
}

fn unreadable(error: &Unreadable) -> Cause {
    match error {
        Unreadable::Io(error) => Cause::JournalUnreadable(Box::new(error.into())),
        Unreadable::Line(line) => Cause::JournalInvalid(*line),
        Unreadable::Unknown(line) => Cause::JournalNewer(*line),
        Unreadable::NotRegular => Cause::JournalNotAFile,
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
