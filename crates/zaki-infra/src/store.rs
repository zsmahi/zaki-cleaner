//! Dossier de la quarantaine sur disque : créé privé, refusé s'il ne l'est pas.

use std::fs;
use std::path::Path;

use zaki_application::QuarantineRefused;

/// Prépare la quarantaine validée : son dossier parent puis elle, un niveau à la
/// fois, chacun créé s'il manque (Unix : 0700) puis vérifié avant de descendre :
/// un vrai dossier, pas un lien ; Unix : à l'utilisateur, fermé au groupe et aux
/// autres. Windows : ACL héritée du profil, sans manipulation. Enfin, le chemin
/// réel doit être encore celui qui a été validé (forme canonique).
pub fn prepare_store(quarantine: &Path) -> Result<(), QuarantineRefused> {
    let io = |error: std::io::Error| QuarantineRefused::Io(quarantine.into(), error.to_string());
    let parent = quarantine.parent().ok_or(QuarantineRefused::Unresolved)?;
    // Au-dessus : les données de l'utilisateur, hors de notre responsabilité.
    if let Some(above) = parent.parent() {
        fs::create_dir_all(above).map_err(io)?;
    }
    for dir in [parent, quarantine] {
        match create_private_dir(dir) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(io(error));
            }
            _ => {}
        }
        let metadata = fs::symlink_metadata(dir).map_err(io)?;
        if !metadata.is_dir() || is_link(&metadata) {
            return Err(QuarantineRefused::NotADirectory(dir.into()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let euid = crate::sys::effective_uid();
            check_store_metadata(dir, metadata.uid(), metadata.mode(), euid)?;
        }
    }
    if fs::canonicalize(quarantine).map_err(io)? != quarantine {
        return Err(QuarantineRefused::Moved(quarantine.into()));
    }
    Ok(())
}

/// Unix : propriétaire et droits d'un dossier de la quarantaine.
#[cfg(unix)]
pub fn check_store_metadata(
    dir: &Path,
    owner_uid: u32,
    mode: u32,
    euid: u32,
) -> Result<(), QuarantineRefused> {
    if owner_uid != euid {
        return Err(QuarantineRefused::OwnedByOther(dir.into()));
    }
    if mode & 0o077 != 0 {
        return Err(QuarantineRefused::OpenToOthers(dir.into()));
    }
    Ok(())
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(windows)]
fn create_private_dir(path: &Path) -> std::io::Result<()> {
    fs::create_dir(path)
}

#[cfg(unix)]
fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// Lien symbolique ou jonction.
#[cfg(windows)]
fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dossier du test sous sa forme canonique, comme une quarantaine validée.
    fn base(dir: &tempfile::TempDir) -> std::path::PathBuf {
        fs::canonicalize(dir.path()).unwrap()
    }

    /// Un ancêtre lien (Unix) ou une forme non canonique (Windows, sans `\\?\`) :
    /// le chemin réel diffère du chemin validé.
    #[test]
    fn non_canonical_store_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let ancestor = {
            fs::create_dir(base(&dir).join("real")).unwrap();
            let link = base(&dir).join("link");
            std::os::unix::fs::symlink(base(&dir).join("real"), &link).unwrap();
            link
        };
        #[cfg(windows)]
        let ancestor = {
            let verbatim = base(&dir).into_os_string().into_string().unwrap();
            std::path::PathBuf::from(verbatim.strip_prefix(r"\\?\").unwrap())
        };
        let quarantine = ancestor.join("app").join("quarantine");
        assert_eq!(
            prepare_store(&quarantine),
            Err(QuarantineRefused::Moved(quarantine.clone()))
        );
    }

    #[test]
    fn store_is_created_and_accepted_twice() {
        let dir = tempfile::tempdir().unwrap();
        let quarantine = base(&dir).join("app").join("quarantine");
        prepare_store(&quarantine).unwrap();
        assert!(quarantine.is_dir());
        prepare_store(&quarantine).unwrap();
    }

    #[test]
    fn file_in_place_of_store_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let quarantine = base(&dir).join("app").join("quarantine");
        prepare_store(&base(&dir).join("app").join("other")).unwrap();
        fs::write(&quarantine, b"x").unwrap();
        assert_eq!(
            prepare_store(&quarantine),
            Err(QuarantineRefused::NotADirectory(quarantine.clone()))
        );
        assert_eq!(fs::read(&quarantine).unwrap(), b"x");
    }

    #[cfg(unix)]
    #[test]
    fn store_created_0700() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let quarantine = base(&dir).join("app").join("quarantine");
        prepare_store(&quarantine).unwrap();
        for path in [quarantine.parent().unwrap(), &quarantine] {
            let mode = fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{path:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn store_with_group_access_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let quarantine = base(&dir).join("app").join("quarantine");
        prepare_store(&quarantine).unwrap();
        fs::set_permissions(&quarantine, fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(
            prepare_store(&quarantine),
            Err(QuarantineRefused::OpenToOthers(quarantine.clone()))
        );
        let euid = crate::sys::effective_uid();
        let path = Path::new("/q");
        for mode in [0o40701, 0o40710, 0o40770, 0o40777] {
            assert!(
                check_store_metadata(path, euid, mode, euid).is_err(),
                "{mode:o}"
            );
        }
        assert_eq!(check_store_metadata(path, euid, 0o40700, euid), Ok(()));
    }

    #[cfg(unix)]
    #[test]
    fn store_owned_by_other_is_refused() {
        let path = Path::new("/q");
        assert_eq!(
            check_store_metadata(path, 0, 0o40700, 1000),
            Err(QuarantineRefused::OwnedByOther(path.into()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_store_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = base(&dir).join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        // Parent créé par nous : son contrôle passe, celui du lien est seul en jeu.
        let quarantine = base(&dir).join("app").join("quarantine");
        prepare_store(&base(&dir).join("app").join("other")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &quarantine).unwrap();
        assert_eq!(
            prepare_store(&quarantine),
            Err(QuarantineRefused::NotADirectory(quarantine.clone()))
        );
    }
}
