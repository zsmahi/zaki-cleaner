//! Seule destruction de Zaki Cleaner : la purge d'un fichier en quarantaine (ADR 0004).
//!
//! `destroy` ne reçoit ni chemin ni nom : seulement un élément ouvert par son numéro
//! dans un dossier `files` vérifié, relu et comparé à ce qui a été affiché.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::Outcome;
use zaki_domain::{Failure, IgnoreReason, Shown};

#[cfg(windows)]
use crate::store::is_link;
use crate::store::{DirId, dir_id, outcome};
use crate::{identity, sys};

/// Dossiers ouverts d'une exécution, pour toute commande qui lit ou touche `files` : la
/// quarantaine, l'exécution, puis `files`, chacun ouvert sans suivre de lien, sur le
/// volume de la quarantaine, et dont le
/// chemin réel est celui attendu. Windows : tenus sans partage en suppression, ni eux
/// ni leurs ancêtres ne peuvent être renommés ou remplacés ; un dossier vidé peut
/// encore devenir une jonction sur place, ce que la vérification et le chemin réel de
/// l'élément révèlent.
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
        if dir_id(&self.dir)?.volume != volume {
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

    /// Le chemin réel du handle est le chemin attendu, et le dossier n'est pas devenu
    /// une jonction depuis son ouverture.
    #[cfg(windows)]
    fn is_at_its_path(&self) -> io::Result<bool> {
        Ok(!is_link(&self.dir.metadata()?) && sys::final_path(&self.dir)? == self.path)
    }
}

impl VerifiedFiles {
    /// `quarantine` est validée et verrouillée, `execution` est un numéro : seule
    /// `LockedFsQuarantine::verified_files` appelle cette fonction.
    /// `locked` : l'identité du dossier au moment du verrou.
    pub(crate) fn open(quarantine: &Path, execution: &str, locked: DirId) -> io::Result<Self> {
        let volume = locked.volume;
        let quarantine = OpenDir::root(quarantine, volume)?;
        if dir_id(&quarantine.dir)? != locked {
            return Err(quarantine.refused("n'est plus le dossier verrouillé"));
        }
        let execution = quarantine.child(execution, volume)?;
        let files = execution.child(crate::journal_file::FILES, volume)?;
        Ok(Self {
            quarantine,
            execution,
            files,
            volume,
        })
    }

    /// `files` ouvert.
    pub(crate) fn dir(&self) -> &File {
        &self.files.dir
    }

    pub(crate) fn path(&self) -> &Path {
        &self.files.path
    }

    pub(crate) fn element_path(&self, item: u64) -> PathBuf {
        self.files.path.join(item.to_string())
    }

    /// L'élément, ouvert par son chemin et tenu : refusé, avant toute lecture, si son
    /// chemin réel le montre hors de `files` (dossier devenu une jonction).
    #[cfg(windows)]
    pub(crate) fn open_element(&self, item: u64) -> io::Result<sys::MoveHandle> {
        let path = self.element_path(item);
        let handle = sys::open_for_move(&path)?;
        if sys::final_path(handle.as_file())? != path {
            return Err(self.files.refused("a été déplacé ou remplacé"));
        }
        Ok(handle)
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

/// Élément ouvert dans `files`, relu et identique à ce qui a été affiché. Windows : le
/// handle qui a servi à relire est celui qui détruira ; il ne partage que la lecture.
#[derive(Debug)]
pub struct ElementToDestroy<'a> {
    files: &'a VerifiedFiles,
    #[cfg(unix)]
    name: std::ffi::OsString,
    #[cfg(windows)]
    handle: sys::MoveHandle,
}

/// Un dossier qui n'est plus le bon : un échec, jamais « changé ».
fn moved(error: io::Error) -> Outcome {
    Outcome::Failed(Failure::Io(error.to_string()))
}

impl<'a> ElementToDestroy<'a> {
    /// Un seul écart avec `shown`, ou autre chose qu'un fichier ordinaire : « changé ».
    pub fn open(files: &'a VerifiedFiles, shown: &Shown) -> Result<Self, Outcome> {
        files.still_in_place().map_err(moved)?;
        Self::open_in(files, shown)
    }

    /// Place sur le disque : Windows, lue sur l'élément ouvert ; Unix, sur son nom dans
    /// `files` ouvert.
    pub(crate) fn allocated(&self) -> io::Result<u64> {
        #[cfg(unix)]
        {
            let stat = sys::stat_at(self.files.dir(), &self.name)?;
            Ok(sys::allocated_size(&stat))
        }
        #[cfg(windows)]
        sys::allocated_size(self.handle.as_file())
    }

    /// La suite de `open`, une fois les dossiers vérifiés. Windows : le dossier peut
    /// devenir une jonction entre les deux ; c'est le chemin réel du handle ouvert,
    /// contrôlé avant toute lecture, qui le révèle. Une fois ce contrôle passé, le
    /// handle empêche de déplacer l'élément, et `files`, non vide, ne peut plus devenir
    /// une jonction.
    fn open_in(files: &'a VerifiedFiles, shown: &Shown) -> Result<Self, Outcome> {
        let path = files.element_path(shown.item);
        #[cfg(unix)]
        let (name, read) = {
            let name = std::ffi::OsString::from(shown.item.to_string());
            let read = identity::read_at(&files.files.dir, &name, &path);
            (name, read)
        };
        #[cfg(windows)]
        let handle = files.open_element(shown.item).map_err(outcome)?;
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
/// Les dossiers sont vérifiés une dernière fois : `files` a pu être déplacé depuis
/// l'ouverture de l'élément.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn destroy(element: ElementToDestroy) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = sys::c_name(&element.name)?;
    element.files.still_in_place()?;
    // zaki: destruction autorisée (purge, Unix)
    // SAFETY: le descripteur est celui d'un `File` que `element` emprunte ; `name` est
    // une chaîne C terminée par NUL ; les deux vivent jusqu'à la fin de l'appel.
    let rc = unsafe { libc::unlinkat(element.files.files.dir.as_raw_fd(), name.as_ptr(), 0) };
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
    element.files.still_in_place()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Les contrôles d'ouverture eux-mêmes, sans ceux du verrou qui les précèdent :
    /// une quarantaine derrière un lien n'est pas ouverte.
    #[test]
    fn linked_quarantine_is_not_opened() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let (real, link) = (base.join("real"), base.join("link"));
        std::fs::create_dir_all(real.join("1/files")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&real, &link).unwrap();
        #[cfg(windows)]
        junction(&real, &link);
        let locked = dir_id(&sys::open_directory(&real).unwrap()).unwrap();
        VerifiedFiles::open(&real, "1", locked).unwrap();
        assert!(VerifiedFiles::open(&link, "1", locked).is_err());
    }

    #[cfg(windows)]
    fn junction(target: &Path, link: &Path) {
        let mut mklink = std::process::Command::new("cmd");
        mklink.args(["/C", "mklink", "/J"]).arg(link).arg(target);
        assert!(mklink.output().unwrap().status.success());
    }

    /// Le chemin de `files` passe par une jonction juste après la vérification : la
    /// suite de l'ouverture est appelée seule, sur un chemin qui mène au témoin. Le
    /// fichier du dehors est refusé d'après le chemin réel de son handle, bien que
    /// son identité soit celle affichée.
    #[cfg(windows)]
    #[test]
    fn junction_after_verification_opens_nothing_outside() {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        let (quarantine, outside) = (base.join("quarantine"), base.join("outside"));
        std::fs::create_dir_all(quarantine.join("1/files")).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("1"), b"dehors").unwrap();
        let locked = dir_id(&sys::open_directory(&quarantine).unwrap()).unwrap();
        let mut files = VerifiedFiles::open(&quarantine, "1", locked).unwrap();
        let handle = sys::open_for_identity(&outside.join("1")).unwrap();
        let read = identity::read_handle(&handle, &outside).unwrap();
        drop(handle);
        let shown = Shown {
            item: 1,
            identity: read.identity,
            links: 1,
        };
        files.files.path = base.join("link");
        junction(&outside, &files.files.path);
        let opened = ElementToDestroy::open_in(&files, &shown).map(|_| "ouvert");
        assert!(matches!(opened, Err(Outcome::Failed(_))), "{opened:?}");
        assert_eq!(std::fs::read(outside.join("1")).unwrap(), b"dehors");
    }

    /// L'appel système refuse un dossier de lui-même : l'élément est construit ici sans
    /// la relecture qui l'aurait déjà refusé.
    #[cfg(unix)]
    #[test]
    fn call_refuses_a_directory() {
        let dir = tempfile::tempdir().unwrap();
        let quarantine = std::fs::canonicalize(dir.path()).unwrap();
        let element = quarantine.join("1/files/1");
        std::fs::create_dir_all(&element).unwrap();
        let locked = dir_id(&sys::open_directory(&quarantine).unwrap()).unwrap();
        let files = VerifiedFiles::open(&quarantine, "1", locked).unwrap();
        let result = destroy(ElementToDestroy {
            files: &files,
            name: "1".into(),
        });
        assert!(element.is_dir());
        // Linux : EISDIR ; macOS : EPERM.
        let code = result.unwrap_err().raw_os_error();
        assert!(matches!(code, Some(libc::EISDIR | libc::EPERM)), "{code:?}");
    }
}
