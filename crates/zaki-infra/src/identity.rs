//! Identité d'une cible : une seule conversion pour le scan et l'exécution, sans
//! quoi une valeur lue autrement ferait ignorer toutes les cibles à l'exécution.
//!
//! Unix : les champs de `stat`, venus de `MetadataExt` au scan et de `fstatat` à
//! l'exécution, passent par `RawStat` puis `candidate`. Windows : la même lecture,
//! `read_handle`, des deux côtés, sur un handle ouvert sans suivre de lien
//! (`FILE_FLAG_OPEN_REPARSE_POINT`) : `sys::open_for_identity` au scan,
//! `sys::open_for_move` à l'exécution.

use std::fs::File;
use std::io;
use std::path::Path;

use zaki_domain::{Candidate, TargetIdentity};

/// Champs de `stat` utiles à l'identité, quelle que soit leur source.
#[cfg(unix)]
pub(crate) struct RawStat {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
    nlink: u64,
    allocated: u64,
    uid: u32,
    regular: bool,
}

#[cfg(unix)]
impl RawStat {
    /// Au scan : métadonnées de l'entrée walkdir, qui ne suivent pas les liens.
    pub(crate) fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            size: metadata.size(),
            mtime: (metadata.mtime(), metadata.mtime_nsec()),
            ctime: (metadata.ctime(), metadata.ctime_nsec()),
            nlink: metadata.nlink(),
            allocated: metadata.blocks().saturating_mul(512),
            uid: metadata.uid(),
            regular: metadata.file_type().is_file(),
        }
    }

    /// À l'exécution : `fstatat(AT_SYMLINK_NOFOLLOW)`. Mêmes conversions que
    /// `MetadataExt` dans la bibliothèque standard.
    #[allow(clippy::unnecessary_cast)] // types de `stat` différents selon l'OS
    fn from_stat(stat: &libc::stat) -> Self {
        Self {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
            size: stat.st_size as u64,
            mtime: (stat.st_mtime as i64, stat.st_mtime_nsec as i64),
            ctime: (stat.st_ctime as i64, stat.st_ctime_nsec as i64),
            nlink: stat.st_nlink as u64,
            allocated: crate::sys::allocated_size(stat),
            uid: stat.st_uid,
            regular: stat.st_mode & libc::S_IFMT == libc::S_IFREG,
        }
    }
}

/// Seule conversion Unix des champs de `stat` en candidat.
#[cfg(unix)]
pub(crate) fn candidate(path: &Path, raw: &RawStat) -> io::Result<Candidate> {
    if !raw.regular {
        return Err(not_regular(path));
    }
    Ok(Candidate {
        path: path.to_path_buf(),
        identity: TargetIdentity {
            volume: raw.dev,
            file: u128::from(raw.ino),
            size: raw.size,
            modified: timestamp(raw.mtime)?,
        },
        // `ctime` : mis à jour à l'extraction d'une archive.
        changed: timestamp(raw.ctime)?,
        link_count: Some(raw.nlink),
        allocated: Some(raw.allocated),
        owned_by_user: raw.uid == crate::sys::effective_uid(),
    })
}

/// Relit la cible `name` du dossier ouvert `dir`, sans suivre de lien ; `path` est
/// le chemin du constat, recopié dans le candidat.
#[cfg(unix)]
pub fn read_at(dir: &File, name: &std::ffi::OsStr, path: &Path) -> io::Result<Candidate> {
    let stat = crate::sys::stat_at(dir, name)?;
    candidate(path, &RawStat::from_stat(&stat))
}

#[cfg(unix)]
fn timestamp((seconds, nanos): (i64, i64)) -> io::Result<std::time::SystemTime> {
    use std::time::{Duration, UNIX_EPOCH};
    let whole = Duration::from_secs(seconds.unsigned_abs());
    let base = if seconds >= 0 {
        UNIX_EPOCH.checked_add(whole)
    } else {
        UNIX_EPOCH.checked_sub(whole)
    };
    let nanos = Duration::from_nanos(u64::try_from(nanos).unwrap_or(0));
    base.and_then(|t| t.checked_add(nanos))
        .ok_or_else(|| io::Error::other("date hors limites"))
}

/// Seule lecture Windows de l'identité : un handle ouvert sur l'entrée elle-même
/// (`FILE_FLAG_OPEN_REPARSE_POINT`), par `sys::open_for_identity` au scan et par
/// `sys::open_for_move` à l'exécution. Un point d'analyse ou un dossier est refusé.
#[cfg(windows)]
pub fn read_handle(file: &File, path: &Path) -> io::Result<Candidate> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(not_regular(path));
    }
    let (volume, file_id) = crate::sys::file_id_info(file)?;
    let (links, allocated) = crate::sys::links_and_allocated(file)?;
    Ok(Candidate {
        path: path.to_path_buf(),
        identity: TargetIdentity {
            volume,
            file: file_id,
            size: metadata.len(),
            modified: metadata.modified()?,
        },
        // Date de création : celle d'un fichier tout juste extrait est récente.
        changed: metadata.created()?,
        link_count: Some(u64::from(links)),
        allocated: Some(allocated),
        // Le dossier temporaire est propre à l'utilisateur.
        owned_by_user: true,
    })
}

fn not_regular(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("pas un fichier ordinaire : {}", path.display()),
    )
}
