//! Seule destruction de Zaki Cleaner : la purge d'un fichier en quarantaine (ADR 0004).
//!
//! `destroy` ne reçoit ni chemin ni nom : seulement un élément ouvert par son numéro
//! dans un dossier `files` vérifié, relu et comparé à ce qui a été affiché.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::Outcome;
use zaki_domain::{Failure, IgnoreReason, TargetIdentity};

use crate::store::{outcome, volume_of};
use crate::{identity, sys};

/// Dossiers ouverts d'une exécution : la quarantaine, l'exécution, puis `files`,
/// chacun ouvert sans suivre de lien, sur le volume de la quarantaine, et dont le
/// chemin réel est celui attendu. Windows : tenus sans partage en suppression, ni eux
/// ni leurs ancêtres ne peuvent être renommés ou remplacés.
#[derive(Debug)]
pub struct VerifiedFiles {
    quarantine: OpenDir,
    execution: OpenDir,
    files: OpenDir,
    volume: u64,
}

#[derive(Debug)]
struct OpenDir {
    path: PathBuf,
    dir: File,
}

impl OpenDir {
    fn root(path: &Path, volume: u64) -> io::Result<Self> {
        let dir = sys::open_directory(path)?;
        Self::verified(path.into(), dir, volume)
    }

    fn child(&self, name: &str, volume: u64) -> io::Result<Self> {
        let path = self.path.join(name);
        #[cfg(unix)]
        let dir = sys::open_dir_at(&self.dir, name.as_ref())?;
        #[cfg(windows)]
        let dir = sys::open_directory(&path)?;
        Self::verified(path, dir, volume)
    }

    fn verified(path: PathBuf, dir: File, volume: u64) -> io::Result<Self> {
        let opened = Self { path, dir };
        opened.verify(volume)?;
        Ok(opened)
    }

    fn verify(&self, volume: u64) -> io::Result<()> {
        if volume_of(&self.dir)? != volume {
            return Err(self.refused("est sur un autre volume"));
        }
        if !self.is_at_its_path()? {
            return Err(self.refused("a été déplacé ou remplacé"));
        }
        Ok(())
    }

    fn refused(&self, reason: &str) -> io::Error {
        io::Error::other(format!("{} {reason}", self.path.display()))
    }

    /// Le chemin, sans aucun lien, désigne le dossier ouvert.
    #[cfg(unix)]
    fn is_at_its_path(&self) -> io::Result<bool> {
        use std::os::unix::fs::MetadataExt;
        let named = std::fs::symlink_metadata(&self.path)?;
        let opened = self.dir.metadata()?;
        #[cfg(target_os = "macos")]
        if sys::fd_path(&self.dir)? != self.path {
            return Ok(false);
        }
        Ok((named.dev(), named.ino()) == (opened.dev(), opened.ino())
            && std::fs::canonicalize(&self.path)? == self.path)
    }

    /// Le chemin réel du handle est le chemin attendu.
    #[cfg(windows)]
    fn is_at_its_path(&self) -> io::Result<bool> {
        Ok(sys::final_path(&self.dir)? == self.path)
    }
}

impl VerifiedFiles {
    /// `quarantine` est validée et verrouillée, `execution` est un numéro : seule
    /// `LockedFsQuarantine::verified_files` appelle cette fonction.
    pub(crate) fn open(quarantine: &Path, execution: &str, volume: u64) -> io::Result<Self> {
        let quarantine = OpenDir::root(quarantine, volume)?;
        let execution = quarantine.child(execution, volume)?;
        let files = execution.child(crate::journal_file::FILES, volume)?;
        Ok(Self {
            quarantine,
            execution,
            files,
            volume,
        })
    }

    /// Refait la vérification de l'ouverture : sous Unix, un dossier ouvert peut être
    /// déplacé ou son chemin remplacé.
    pub fn still_in_place(&self) -> io::Result<()> {
        for dir in [&self.quarantine, &self.execution, &self.files] {
            dir.verify(self.volume)?;
        }
        Ok(())
    }
}

/// Ce qui a été affiché d'un élément avant la confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub item: u64,
    pub identity: TargetIdentity,
    pub links: u64,
}

/// Élément ouvert dans `files`, relu et identique à ce qui a été affiché. Windows : le
/// handle qui a servi à relire est celui qui détruira ; il ne partage que la lecture.
#[derive(Debug)]
pub struct ElementToDestroy<'a> {
    #[cfg_attr(windows, expect(dead_code, reason = "tient les dossiers ouverts"))]
    files: &'a VerifiedFiles,
    #[cfg(unix)]
    name: std::ffi::OsString,
    #[cfg(windows)]
    handle: sys::MoveHandle,
}

impl<'a> ElementToDestroy<'a> {
    /// Un seul écart avec `shown`, ou autre chose qu'un fichier ordinaire : « changé ».
    pub fn open(files: &'a VerifiedFiles, shown: &Shown) -> Result<Self, Outcome> {
        files
            .still_in_place()
            .map_err(|error| Outcome::Failed(Failure::Io(error.to_string())))?;
        let name = shown.item.to_string();
        let path = files.files.path.join(&name);
        #[cfg(unix)]
        let (name, read) = {
            let name = std::ffi::OsString::from(name);
            let read = identity::read_at(&files.files.dir, &name, &path);
            (name, read)
        };
        #[cfg(windows)]
        let handle = sys::open_for_move(&path).map_err(outcome)?;
        #[cfg(windows)]
        let read = identity::read_handle(handle.as_file(), &path);
        let read = read.map_err(outcome)?;
        if read.identity != shown.identity || read.link_count != Some(shown.links) {
            return Err(Outcome::Ignored(IgnoreReason::Changed));
        }
        Ok(Self {
            files,
            #[cfg(unix)]
            name,
            #[cfg(windows)]
            handle,
        })
    }
}

/// Détruit l'élément : son nom dans `files` ouvert, jamais un dossier (drapeau `0`).
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn destroy(element: ElementToDestroy) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = sys::c_name(&element.name)?;
    let files = element.files.files.dir.as_raw_fd();
    // zaki: destruction autorisée (purge, Unix)
    // SAFETY: `files` est le descripteur d'un `File` que `element` emprunte ; `name` est
    // une chaîne C terminée par NUL ; les deux vivent jusqu'à la fin de l'appel.
    let rc = unsafe { libc::unlinkat(files, name.as_ptr(), 0) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Détruit l'élément par le handle qui a servi à le relire. Le nom disparaît à la
/// fermeture de ce handle, donc avant le retour, même si un lecteur a le fichier
/// ouvert. Sans repli : un fichier en lecture seule ou un système de fichiers qui ne
/// sait pas le faire donne une erreur.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn destroy(element: ElementToDestroy) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem;
    // zaki: destruction autorisée (purge, Windows)
    // SAFETY: le handle appartient à `element`, vivant jusqu'au retour ; la structure, de
    // la taille donnée, vit jusqu'à la fin de l'appel, qui ne fait que la lire.
    let ok = unsafe {
        FileSystem::SetFileInformationByHandle(
            element.handle.as_file().as_raw_handle(),
            FileSystem::FileDispositionInfoEx,
            std::ptr::from_ref(&FileSystem::FILE_DISPOSITION_INFO_EX {
                Flags: FileSystem::FILE_DISPOSITION_FLAG_DELETE
                    | FileSystem::FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
            })
            .cast(),
            size_of::<FileSystem::FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
