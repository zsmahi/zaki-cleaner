//! Parcours du disque en lecture seule : aucun lien ni point d'analyse n'est traversé.

use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use walkdir::{DirEntry, WalkDir};
use zaki_application::{FileSystem, IssueKind, ScanIssue};
use zaki_domain::{Candidate, TargetIdentity};

pub struct StdFileSystem;

impl FileSystem for StdFileSystem {
    fn walk(&self, root: &Path) -> Vec<Result<Candidate, ScanIssue>> {
        WalkDir::new(root)
            .follow_links(false)
            .follow_root_links(false)
            .into_iter()
            // Un point d'analyse (jonction, lien) n'est ni listé ni traversé.
            .filter_entry(|entry| !is_reparse_point(entry))
            .filter_map(|entry| match entry {
                Ok(entry) if entry.file_type().is_file() => Some(candidate(&entry)),
                Ok(_) => None,
                Err(error) => Some(Err(walk_issue(error))),
            })
            .collect()
    }
}

/// Métadonnées de l'entrée walkdir, qui ne suivent pas les liens : jamais `fs::metadata`.
fn candidate(entry: &DirEntry) -> Result<Candidate, ScanIssue> {
    let path = entry.path();
    let io_issue = |error: io::Error| issue(Some(path), error.kind(), &error);
    let metadata = entry.metadata().map_err(walk_issue)?;
    let (volume, file) = identity(path, &metadata).map_err(io_issue)?;
    Ok(Candidate {
        path: path.to_path_buf(),
        identity: TargetIdentity {
            volume,
            file,
            size: metadata.len(),
            modified: metadata.modified().map_err(io_issue)?,
        },
        changed: changed(&metadata).map_err(io_issue)?,
        link_count: link_count(&metadata),
        owned_by_user: owned_by_user(&metadata),
    })
}

fn walk_issue(error: walkdir::Error) -> ScanIssue {
    let kind = error
        .io_error()
        .map_or(io::ErrorKind::Other, io::Error::kind);
    issue(error.path(), kind, &error)
}

fn issue(path: Option<&Path>, kind: io::ErrorKind, error: &dyn std::fmt::Display) -> ScanIssue {
    ScanIssue {
        path: path.map(Path::to_path_buf),
        kind: match kind {
            io::ErrorKind::PermissionDenied => IssueKind::PermissionDenied,
            io::ErrorKind::NotFound => IssueKind::Vanished,
            _ => IssueKind::Other(error.to_string()),
        },
    }
}

#[cfg(unix)]
fn is_reparse_point(_entry: &DirEntry) -> bool {
    false
}

#[cfg(windows)]
fn is_reparse_point(entry: &DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    // Métadonnées illisibles : un dossier est écarté (prudence), un fichier
    // reste, et `candidate` signalera le problème.
    entry.metadata().map_or(entry.file_type().is_dir(), |m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    })
}

#[cfg(unix)]
fn identity(_path: &Path, metadata: &Metadata) -> io::Result<(u64, u128)> {
    use std::os::unix::fs::MetadataExt;
    Ok((metadata.dev(), u128::from(metadata.ino())))
}

/// Appelé après le filtre des points d'analyse.
/// Limite : `get_file_id` ouvre le fichier en suivant les points d'analyse ; une
/// course reste possible (voir Limites connues du plan, corrigé en v0.2).
#[cfg(windows)]
fn identity(path: &Path, _metadata: &Metadata) -> io::Result<(u64, u128)> {
    use file_id::FileId;
    Ok(match file_id::get_file_id(path)? {
        FileId::HighRes {
            volume_serial_number,
            file_id,
        } => (volume_serial_number, file_id),
        FileId::LowRes {
            volume_serial_number,
            file_index,
        } => (u64::from(volume_serial_number), u128::from(file_index)),
        FileId::Inode {
            device_id,
            inode_number,
        } => (device_id, u128::from(inode_number)),
    })
}

/// Unix : `ctime`, mis à jour à l'extraction d'une archive.
#[cfg(unix)]
fn changed(metadata: &Metadata) -> io::Result<SystemTime> {
    use std::os::unix::fs::MetadataExt;
    use std::time::{Duration, UNIX_EPOCH};
    let seconds = Duration::from_secs(metadata.ctime().unsigned_abs());
    let base = if metadata.ctime() >= 0 {
        UNIX_EPOCH.checked_add(seconds)
    } else {
        UNIX_EPOCH.checked_sub(seconds)
    };
    let nanos = Duration::from_nanos(u64::try_from(metadata.ctime_nsec()).unwrap_or(0));
    base.and_then(|t| t.checked_add(nanos))
        .ok_or_else(|| io::Error::other("ctime hors limites"))
}

/// Windows : date de création.
#[cfg(windows)]
fn changed(metadata: &Metadata) -> io::Result<SystemTime> {
    metadata.created()
}

#[cfg(unix)]
fn link_count(metadata: &Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.nlink())
}

/// Limite : non lu sous Windows en v0.1 (API std instable).
#[cfg(windows)]
fn link_count(_metadata: &Metadata) -> Option<u64> {
    None
}

#[cfg(unix)]
fn owned_by_user(metadata: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    metadata.uid() == crate::sys::effective_uid()
}

/// Windows : le dossier temporaire est propre à l'utilisateur.
#[cfg(windows)]
fn owned_by_user(_metadata: &Metadata) -> bool {
    true
}
