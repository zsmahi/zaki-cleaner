//! Dossier de la quarantaine sur disque : créé privé, refusé s'il ne l'est pas.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::{Inspected, Outcome, QuarantineRefused, QuarantineStore, RootCheck};
use zaki_domain::{Candidate, Failure, IgnoreReason, Seen, Shown, TargetIdentity, is_within};

use crate::destroy::{ElementToDestroy, VerifiedFiles, destroy};
use crate::{identity, sys};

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
pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

/// Lien symbolique ou jonction.
#[cfg(windows)]
pub(crate) fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Dossier des fichiers d'une exécution, ouvert et vérifié niveau par niveau, et tenu
/// pour toute sa durée.
#[derive(Debug)]
pub struct FsQuarantineStore {
    files: VerifiedFiles,
    volume: u64,
}

/// Cible ouverte. Unix : son dossier parent, atteint sans suivre de lien, et son
/// nom. Windows : le handle de la cible (`DELETE`, partage en lecture seule) et son
/// dossier parent réel, pour une éventuelle remise en place.
#[derive(Debug)]
pub struct OpenTarget {
    parent: File,
    name: OsString,
    path: PathBuf,
    #[cfg(windows)]
    handle: sys::MoveHandle,
}

/// Élément déplacé : de quoi le remettre en place.
#[derive(Debug)]
pub struct Moved {
    parent: File,
    name: OsString,
    #[cfg(unix)]
    item: OsString,
    #[cfg(windows)]
    handle: sys::MoveHandle,
}

/// Dossier ouvert où restaurer un élément, et son nom d'origine.
#[derive(Debug)]
pub struct Destination {
    parent: File,
    name: OsString,
}

/// Unix : un dossier existant sous la racine, sur le chemin d'une restauration,
/// doit appartenir à l'utilisateur courant.
#[cfg(unix)]
pub fn check_destination_owner(dir: &Path, owner_uid: u32, euid: u32) -> Result<(), Failure> {
    if owner_uid == euid {
        Ok(())
    } else {
        Err(Failure::Io(format!(
            "dossier d'un autre utilisateur : {}",
            dir.display()
        )))
    }
}

/// Les noms sous la racine du chemin `origin` : ses dossiers, puis son nom.
/// Uniquement des noms ordinaires (ni `..`, ni `.`, ni préfixe).
fn names_under<'a>(
    origin: &'a Path,
    check: &RootCheck,
) -> Result<(Vec<&'a std::ffi::OsStr>, &'a std::ffi::OsStr), Failure> {
    use std::path::Component;
    let refused = || Failure::Io("hors de la racine acceptée".into());
    allowed(origin, check).map_err(|_| refused())?;
    // Windows : l'outil a pu recréer sa racine dans une autre casse (`pip\Cache`).
    // `allowed` vient de comparer les deux composant par composant, sans la casse.
    let depth = if cfg!(windows) || origin.starts_with(&check.root) {
        check.root.components().count()
    } else {
        return Err(refused());
    };
    let mut names = origin
        .components()
        .skip(depth)
        .map(|component| match component {
            Component::Normal(name) => Ok(name),
            _ => Err(refused()),
        })
        .collect::<Result<Vec<_>, Failure>>()?;
    let name = names.pop().ok_or_else(refused)?;
    Ok((names, name))
}

const NOT_A_DIRECTORY: &str = "un lien ou un fichier à la place d'un dossier";

/// Erreur système pendant une restauration ou une purge : toujours un échec explicite.
fn restore_failure(error: io::Error) -> Failure {
    match outcome(error) {
        Outcome::Failed(failure) => failure,
        Outcome::Ignored(IgnoreReason::Vanished) => Failure::Io("introuvable".into()),
        Outcome::Ignored(_) => Failure::Io(NOT_A_DIRECTORY.into()),
    }
}

/// La source en quarantaine doit être un fichier ordinaire.
fn source_failure(error: io::Error) -> Failure {
    match error.kind() {
        io::ErrorKind::InvalidInput => {
            Failure::Io("pas un fichier ordinaire en quarantaine".into())
        }
        io::ErrorKind::NotFound => Failure::Io("absent de la quarantaine".into()),
        _ => restore_failure(error),
    }
}

impl FsQuarantineStore {
    pub(crate) fn new(files: VerifiedFiles) -> io::Result<Self> {
        let volume = dir_id(files.dir())?.volume;
        Ok(Self { files, volume })
    }

    /// Pour les tests, sans verrou : `<quarantaine>/<exécution>/files`.
    #[doc(hidden)]
    pub fn open(files_path: &Path) -> io::Result<Self> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
        let execution = files_path.parent().ok_or_else(invalid)?;
        let quarantine = execution.parent().ok_or_else(invalid)?;
        let name = execution.file_name().and_then(|name| name.to_str());
        let locked = dir_id(&sys::open_directory(quarantine)?)?;
        let name = name.ok_or_else(invalid)?;
        Self::new(VerifiedFiles::open(quarantine, name, locked)?)
    }

    /// Pour les tests : un autre volume que le vrai.
    #[doc(hidden)]
    pub fn with_volume(mut self, volume: u64) -> Self {
        self.volume = volume;
        self
    }
}

impl QuarantineStore for FsQuarantineStore {
    type Target = OpenTarget;
    type Moved = Moved;

    fn volume(&self) -> u64 {
        self.volume
    }

    #[cfg(unix)]
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<OpenTarget, Outcome> {
        use std::path::Component;
        allowed(path, check)?;
        let relative = path.strip_prefix(&check.root).map_err(|_| protected())?;
        let mut names = relative
            .components()
            .map(|component| match component {
                Component::Normal(name) => Ok(name),
                _ => Err(changed()),
            })
            .collect::<Result<Vec<&std::ffi::OsStr>, Outcome>>()?;
        let name = names.pop().ok_or_else(protected)?;
        let mut parent = sys::open_directory(&check.root).map_err(outcome)?;
        for directory in names {
            parent = sys::open_dir_at(&parent, directory).map_err(outcome)?;
        }
        // Le nom final aussi : une cible disparue est ignorée dès l'ouverture.
        sys::stat_at(&parent, name).map_err(outcome)?;
        #[cfg(target_os = "macos")]
        allowed(&sys::fd_path(&parent).map_err(outcome)?.join(name), check)?;
        Ok(OpenTarget {
            parent,
            name: name.into(),
            path: path.into(),
        })
    }

    #[cfg(windows)]
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<OpenTarget, Outcome> {
        allowed(path, check)?;
        let handle = sys::open_for_move(path).map_err(outcome)?;
        let real = sys::final_path(handle.as_file()).map_err(outcome)?;
        allowed(&real, check)?;
        let (Some(parent_path), Some(name)) = (real.parent(), real.file_name()) else {
            return Err(protected());
        };
        let parent = sys::open_directory(parent_path).map_err(outcome)?;
        // Le dossier ouvert est bien celui de la cible, qui n'a pas bougé entre-temps.
        if sys::final_path(&parent).map_err(outcome)? != parent_path
            || sys::final_path(handle.as_file()).map_err(outcome)? != real
        {
            return Err(changed());
        }
        Ok(OpenTarget {
            parent,
            name: name.into(),
            path: path.into(),
            handle,
        })
    }

    fn reread(&self, target: &OpenTarget) -> Result<Candidate, Outcome> {
        #[cfg(unix)]
        let candidate = identity::read_at(&target.parent, &target.name, &target.path);
        #[cfg(windows)]
        let candidate = identity::read_handle(target.handle.as_file(), &target.path);
        candidate.map_err(outcome)
    }

    fn move_in(&self, target: OpenTarget, item: u64) -> Result<Moved, Outcome> {
        if self.reread(&target)?.identity.volume != self.volume {
            return Err(Outcome::Failed(Failure::OtherVolume));
        }
        let item = OsString::from(item.to_string());
        #[cfg(unix)]
        let result = sys::rename_noreplace(&target.parent, &target.name, self.files.dir(), &item);
        #[cfg(windows)]
        let result = sys::rename_handle_noreplace(&target.handle, self.files.dir(), &item);
        // Disparue juste avant : ignorée ; toute autre erreur est un échec explicite.
        result.map_err(|error| match outcome(error) {
            Outcome::Ignored(IgnoreReason::Vanished) => Outcome::Ignored(IgnoreReason::Vanished),
            other => explicit(other),
        })?;
        Ok(Moved {
            parent: target.parent,
            name: target.name,
            #[cfg(unix)]
            item,
            #[cfg(windows)]
            handle: target.handle,
        })
    }

    /// Les dossiers sont vérifiés après la lecture : « rien » n'est cru que si `files`
    /// est encore le dossier ouvert.
    fn seen_in_quarantine(&self, item: u64) -> io::Result<Seen> {
        let path = self.path_in_quarantine(item);
        #[cfg(unix)]
        let candidate = {
            let name = OsString::from(item.to_string());
            identity::read_at(self.files.dir(), &name, &path)
        };
        #[cfg(windows)]
        let candidate =
            sys::open_for_identity(&path).and_then(|file| identity::read_handle(&file, &path));
        self.files.still_in_place()?;
        seen(candidate)
    }

    fn seen_at(&self, path: &Path) -> io::Result<Seen> {
        #[cfg(unix)]
        let candidate = fs::symlink_metadata(path).and_then(|metadata| {
            identity::candidate(path, &identity::RawStat::from_metadata(&metadata))
        });
        #[cfg(windows)]
        let candidate =
            sys::open_for_identity(path).and_then(|file| identity::read_handle(&file, path));
        seen(candidate)
    }

    fn path_in_quarantine(&self, item: u64) -> PathBuf {
        self.files.element_path(item)
    }

    /// Unix : ce qui porte le numéro revient à sa place. Windows : notre handle,
    /// que personne n'a pu remplacer puisqu'il refuse le partage en suppression.
    fn move_back(&self, moved: Moved) -> Result<(), Outcome> {
        #[cfg(unix)]
        let result =
            sys::rename_noreplace(self.files.dir(), &moved.item, &moved.parent, &moved.name);
        #[cfg(windows)]
        let result = sys::rename_handle_noreplace(&moved.handle, &moved.parent, &moved.name);
        // L'élément est en quarantaine : jamais « ignoré ».
        result.map_err(|error| explicit(outcome(error)))
    }

    type Destination = Destination;

    /// Unix : descente depuis la racine par `openat` sans suivre de lien ; un
    /// dossier manquant est créé par `mkdirat` (0700) dans son parent ouvert.
    #[cfg(unix)]
    fn open_destination(
        &self,
        origin: &Path,
        check: &RootCheck,
    ) -> (Vec<PathBuf>, Result<Destination, Failure>) {
        use std::os::unix::fs::MetadataExt;
        let mut created = Vec::new();
        let mut open = || -> Result<Destination, Failure> {
            let (names, name) = names_under(origin, check)?;
            let mut parent = sys::open_directory(&check.root).map_err(restore_failure)?;
            let mut path = check.root.clone();
            let euid = sys::effective_uid();
            for directory in names {
                path.push(directory);
                let dir = match sys::open_dir_at(&parent, directory) {
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        sys::mkdir_at(&parent, directory).map_err(restore_failure)?;
                        created.push(path.clone());
                        sys::open_dir_at(&parent, directory)
                    }
                    opened => opened,
                }
                .map_err(restore_failure)?;
                // Aussi pour un dossier tout juste créé : il a pu être remplacé.
                let owner = dir.metadata().map_err(restore_failure)?.uid();
                check_destination_owner(&path, owner, euid)?;
                parent = dir;
            }
            #[cfg(target_os = "macos")]
            {
                let real = sys::fd_path(&parent).map_err(restore_failure)?.join(name);
                allowed(&real, check)
                    .map_err(|_| Failure::Io("chemin réel hors de la racine".into()))?;
            }
            Ok(Destination {
                parent,
                name: name.into(),
            })
        };
        let result = open();
        (created, result)
    }

    /// Windows : descente depuis la racine, chaque dossier ouvert sans partage en
    /// suppression et gardé ouvert, ce qui empêche de renommer ou remplacer ses
    /// ancêtres (`held_directory_pins_its_ancestors`) ; un dossier manquant est
    /// créé dans un parent ainsi tenu ; une jonction ou un fichier est refusé.
    /// Le chemin réel du parent doit enfin être le chemin attendu.
    #[cfg(windows)]
    fn open_destination(
        &self,
        origin: &Path,
        check: &RootCheck,
    ) -> (Vec<PathBuf>, Result<Destination, Failure>) {
        let mut created = Vec::new();
        let mut open = || -> Result<Destination, Failure> {
            let (names, name) = names_under(origin, check)?;
            let mut path = check.root.clone();
            let mut parent = sys::open_directory(&path).map_err(restore_failure)?;
            // Les dossiers au-dessus du parent, tenus pendant la descente.
            let mut held = Vec::new();
            for directory in names {
                path.push(directory);
                match fs::symlink_metadata(&path) {
                    Ok(metadata) if metadata.is_dir() && !is_link(&metadata) => {}
                    Ok(_) => return Err(Failure::Io(NOT_A_DIRECTORY.into())),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        create_private_dir(&path).map_err(restore_failure)?;
                        created.push(path.clone());
                    }
                    Err(error) => return Err(restore_failure(error)),
                }
                let dir = sys::open_directory(&path).map_err(restore_failure)?;
                held.push(std::mem::replace(&mut parent, dir));
            }
            // Sans la casse, comme pour la racine : tout autre écart est un lien.
            let real = sys::final_path(&parent).map_err(restore_failure)?;
            if is_within(&real, &path) != Some(true) || is_within(&path, &real) != Some(true) {
                return Err(Failure::Io("le chemin réel du dossier a changé".into()));
            }
            Ok(Destination {
                parent,
                name: name.into(),
            })
        };
        let result = open();
        (created, result)
    }

    /// Unix : la source est relue sans suivre de lien, puis renommée sans
    /// écrasement d'un dossier ouvert à l'autre ; les deux sont synchronisés.
    #[cfg(unix)]
    fn move_out(
        &self,
        item: u64,
        destination: Destination,
    ) -> Result<(TargetIdentity, io::Result<()>), Failure> {
        self.files.still_in_place().map_err(source_failure)?;
        let path = self.path_in_quarantine(item);
        let item = OsString::from(item.to_string());
        let files = self.files.dir();
        let source = identity::read_at(files, &item, &path).map_err(source_failure)?;
        sys::rename_noreplace(files, &item, &destination.parent, &destination.name)
            .map_err(restore_failure)?;
        let synced = destination
            .parent
            .sync_all()
            .and_then(|()| files.sync_all());
        Ok((source.identity, synced))
    }

    /// Windows : la source est ouverte sans suivre de lien et tenue, relue par son
    /// handle, puis renommée par ce handle sans écrasement.
    #[cfg(windows)]
    fn move_out(
        &self,
        item: u64,
        destination: Destination,
    ) -> Result<(TargetIdentity, io::Result<()>), Failure> {
        let path = self.path_in_quarantine(item);
        let handle = self.files.open_element(item).map_err(source_failure)?;
        let source = identity::read_handle(handle.as_file(), &path).map_err(source_failure)?;
        sys::rename_handle_noreplace(&handle, &destination.parent, &destination.name)
            .map_err(restore_failure)?;
        Ok((source.identity, Ok(())))
    }

    fn sync_dirs(&self, moved: &Moved) -> io::Result<()> {
        #[cfg(unix)]
        {
            moved.parent.sync_all()?;
            self.files.dir().sync_all()?;
        }
        #[cfg(windows)]
        let _ = moved;
        Ok(())
    }

    /// Les dossiers sont vérifiés après la lecture, comme pour `seen_in_quarantine`.
    fn inspect(&self, item: u64) -> io::Result<Inspected> {
        let path = self.path_in_quarantine(item);
        #[cfg(unix)]
        let read = {
            let name = OsString::from(item.to_string());
            identity::read_at(self.files.dir(), &name, &path).map(|candidate| {
                let stat = sys::stat_at(self.files.dir(), &name);
                (candidate, stat.ok().map(|stat| sys::allocated_size(&stat)))
            })
        };
        #[cfg(windows)]
        let read = sys::open_for_identity(&path).and_then(|file| {
            let candidate = identity::read_handle(&file, &path)?;
            Ok((candidate, sys::allocated_size(&file).ok()))
        });
        self.files.still_in_place()?;
        let (candidate, allocated) = match read {
            Ok(read) => read,
            Err(error) => {
                return Ok(match seen(Err(error))? {
                    Seen::Nothing => Inspected::Nothing,
                    Seen::File(_) | Seen::NotAFile => Inspected::NotAFile,
                });
            }
        };
        let links = candidate
            .link_count
            .ok_or_else(|| io::Error::other("nombre de liens physiques inconnu"))?;
        Ok(Inspected::File {
            identity: candidate.identity,
            links,
            allocated,
        })
    }

    type Element<'a> = ElementToDestroy<'a>;

    fn open_for_purge(&self, shown: &Shown) -> Result<ElementToDestroy<'_>, Outcome> {
        ElementToDestroy::open(&self.files, shown)
    }

    fn allocated(&self, element: &ElementToDestroy) -> Option<u64> {
        element.allocated().ok()
    }

    fn purge_element(&self, element: ElementToDestroy) -> Result<(), Failure> {
        destroy(element).map_err(|error| match error.kind() {
            // Windows, hors NTFS : pas de suppression immédiate, et aucun repli.
            io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported => Failure::Io(
                "suppression immédiate non prise en charge par ce système de fichiers".into(),
            ),
            _ => restore_failure(error),
        })
    }

    /// Windows : les métadonnées des dossiers sont journalisées par NTFS.
    fn sync_files(&self) -> io::Result<()> {
        #[cfg(unix)]
        self.files.dir().sync_all()?;
        Ok(())
    }

    fn still_in_place(&self) -> io::Result<()> {
        self.files.still_in_place()
    }
}

/// Sous la racine (sans l'être) et hors des chemins protégés ; sinon ignorée.
fn allowed(path: &Path, check: &RootCheck) -> Result<(), Outcome> {
    let under_root =
        is_within(path, &check.root) == Some(true) && is_within(&check.root, path) == Some(false);
    if under_root && check.protected.allows_target(path) {
        Ok(())
    } else {
        Err(protected())
    }
}

/// Une raison « ignorée » rendue par un renommage devient un échec explicite :
/// passé l'ouverture, la cible n'a plus de raison d'être ignorée.
fn explicit(outcome: Outcome) -> Outcome {
    match outcome {
        Outcome::Ignored(reason) => {
            Outcome::Failed(Failure::Io(format!("renommage impossible ({reason:?})")))
        }
        failed => failed,
    }
}

fn protected() -> Outcome {
    Outcome::Ignored(IgnoreReason::Protected)
}

fn changed() -> Outcome {
    Outcome::Ignored(IgnoreReason::Changed)
}

/// Une lecture sans suivre de lien : un fichier ordinaire, rien, ou autre chose
/// (dossier, lien, jonction : `read_at` et `read_handle` les refusent en
/// `InvalidInput`). Toute autre erreur : le disque n'a pas pu être lu.
fn seen(candidate: io::Result<Candidate>) -> io::Result<Seen> {
    match candidate {
        Ok(candidate) => Ok(Seen::File(candidate.identity)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Seen::Nothing),
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(Seen::NotAFile),
        Err(error) => Err(error),
    }
}

/// Erreur système en issue : disparue ou changée, la cible est ignorée ; verrou,
/// droits, autre volume, place prise : échec explicite.
pub(crate) fn outcome(error: io::Error) -> Outcome {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
        let locked = [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].map(|code| code as i32);
        if error
            .raw_os_error()
            .is_some_and(|code| locked.contains(&code))
        {
            return Outcome::Failed(Failure::Locked);
        }
    }
    // Unix : un lien là où un dossier était attendu (`O_NOFOLLOW`).
    #[cfg(unix)]
    if error.raw_os_error() == Some(libc::ELOOP) {
        return changed();
    }
    match error.kind() {
        io::ErrorKind::NotFound => Outcome::Ignored(IgnoreReason::Vanished),
        io::ErrorKind::InvalidInput | io::ErrorKind::NotADirectory => changed(),
        io::ErrorKind::PermissionDenied => Outcome::Failed(Failure::PermissionDenied),
        io::ErrorKind::CrossesDevices => Outcome::Failed(Failure::OtherVolume),
        io::ErrorKind::AlreadyExists => Outcome::Failed(Failure::Occupied),
        io::ErrorKind::Unsupported => Outcome::Failed(Failure::Unsupported),
        _ => Outcome::Failed(Failure::Io(error.to_string())),
    }
}

/// Volume d'un chemin existant, lu sans suivre un lien final.
#[cfg(unix)]
pub(crate) fn volume_at(path: &Path) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(fs::symlink_metadata(path)?.dev())
}

/// Volume d'un chemin existant, par la même lecture que l'identité.
#[cfg(windows)]
pub(crate) fn volume_at(path: &Path) -> io::Result<u64> {
    Ok(sys::file_id_info(&sys::open_for_identity(path)?)?.0)
}

/// Volume et identifiant d'un dossier ouvert, ou du journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DirId {
    pub(crate) volume: u64,
    file: u128,
}

#[cfg(unix)]
pub(crate) fn dir_id(dir: &File) -> io::Result<DirId> {
    use std::os::unix::fs::MetadataExt;
    let metadata = dir.metadata()?;
    Ok(DirId {
        volume: metadata.dev(),
        file: metadata.ino().into(),
    })
}

#[cfg(windows)]
pub(crate) fn dir_id(dir: &File) -> io::Result<DirId> {
    let (volume, file) = sys::file_id_info(dir)?;
    Ok(DirId { volume, file })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaki_domain::ProtectedPaths;

    /// Dossier du test sous sa forme canonique, comme une quarantaine validée.
    fn base(dir: &tempfile::TempDir) -> std::path::PathBuf {
        fs::canonicalize(dir.path()).unwrap()
    }

    /// Un journal dont le chemin d'origine sort de la racine ne restaure rien.
    #[test]
    fn origin_outside_the_root_is_refused() {
        let base = if cfg!(windows) { r"C:\t" } else { "/t" };
        let root = Path::new(base).join("cache");
        let kept = root.join("à garder");
        let check = RootCheck {
            protected: ProtectedPaths::new(vec![], vec![kept.clone()]).unwrap(),
            root: root.clone(),
        };
        let inside = root.join("a").join("b.tmp");
        let (folders, name) = names_under(&inside, &check).unwrap();
        assert_eq!((folders, name), (vec!["a".as_ref()], "b.tmp".as_ref()));
        for origin in [
            Path::new(base).join("voisin").join("a").join("b.tmp"),
            root.join("..").join("voisin").join("b.tmp"),
            kept.join("b.tmp"),
            root,
        ] {
            assert!(names_under(&origin, &check).is_err(), "{origin:?}");
        }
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
