//! Parcours du disque en lecture seule : aucun lien ni point d'analyse n'est traversé.

use std::io;
use std::path::Path;

use walkdir::{DirEntry, WalkDir};
use zaki_application::{FileSystem, IssueKind, ScanIssue, Visitor};
use zaki_domain::Candidate;

use crate::identity;

pub struct StdFileSystem;

impl FileSystem for StdFileSystem {
    fn visit(&self, root: &Path, visitor: Visitor) {
        let entries = WalkDir::new(root)
            .follow_links(false)
            .follow_root_links(false)
            .into_iter()
            // Un point d'analyse (jonction, lien) n'est ni listé ni traversé.
            .filter_entry(|entry| !is_reparse_point(entry));
        for entry in entries {
            let entry = match entry {
                Ok(entry) if entry.file_type().is_file() => Some(candidate(&entry)),
                Ok(_) => None,
                Err(error) => Some(Err(walk_issue(error))),
            };
            if visitor(entry).is_break() {
                return;
            }
        }
    }
}

/// Candidat lu par la même conversion que l'exécution (`identity`) : jamais
/// `fs::metadata`, qui suivrait les liens.
fn candidate(entry: &DirEntry) -> Result<Candidate, ScanIssue> {
    let path = entry.path();
    let io_issue = |error: io::Error| issue(Some(path), error.kind(), &error);
    #[cfg(unix)]
    {
        let metadata = entry.metadata().map_err(walk_issue)?;
        identity::candidate(path, &identity::RawStat::from_metadata(&metadata)).map_err(io_issue)
    }
    #[cfg(windows)]
    {
        // Appelé après le filtre des points d'analyse ; le handle s'ouvre de toute
        // façon sur l'entrée elle-même, jamais sur la cible d'un lien.
        let file = crate::sys::open_for_identity(path).map_err(io_issue)?;
        identity::read_handle(&file, path).map_err(io_issue)
    }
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
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    // Métadonnées illisibles : un dossier est écarté (prudence), un fichier
    // reste, et `candidate` signalera le problème.
    entry.metadata().map_or(entry.file_type().is_dir(), |m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    })
}
