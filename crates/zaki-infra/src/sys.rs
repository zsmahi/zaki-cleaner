//! Appels `unsafe` de Zaki Cleaner, hors de celui de la purge (`destroy`) : des appels système isolés, une fonction
//! par usage, un commentaire `SAFETY` par bloc.
//!
//! Couche basse des adaptateurs : ouverture de dossiers et de cibles sans suivre de
//! lien, et renommage qui ne remplace jamais rien (plan v0.2, tâche 2).

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use zaki_domain::Cause;

/// Refuse un nom qui n'est pas un seul composant : vide, `.`, `..`, séparateur, NUL
/// (et, sous Windows, `\` ou `:`, qui désignerait un flux de données).
fn one_component(name: &OsStr) -> io::Result<()> {
    let bytes = name.as_encoded_bytes();
    let separator =
        |b: &u8| *b == b'/' || *b == 0 || (cfg!(windows) && (*b == b'\\' || *b == b':'));
    if bytes.is_empty() || name == "." || name == ".." || bytes.iter().any(separator) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            Cause::InvalidName(name.display().to_string()),
        ));
    }
    Ok(())
}

/// Place d'un disque, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskSpace {
    /// Ce que l'utilisateur peut encore écrire.
    pub free: u64,
    pub total: u64,
}

/// Place du disque où se trouve le dossier `dir`. Rien n'y est écrit.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn disk_space(dir: &Path) -> io::Result<DiskSpace> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    if dir.as_os_str().encode_wide().any(|unit| unit == 0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Un partage réseau exige la barre finale.
    let dir: Vec<u16> = dir.join("").as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0, 0);
    // SAFETY: `dir` est une chaîne UTF-16 terminée par NUL ; `free` et `total` sont deux
    // `u64` inscriptibles, vivants pendant l'appel ; le dernier pointeur peut être nul.
    let ok =
        unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut free, &mut total, std::ptr::null_mut()) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(DiskSpace { free, total })
}

/// Place du disque où se trouve le dossier `dir`. Rien n'y est écrit.
#[cfg(unix)]
#[allow(unsafe_code)]
#[allow(clippy::unnecessary_cast)] // la largeur des champs dépend du système
pub fn disk_space(dir: &Path) -> io::Result<DiskSpace> {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::ffi::CString::new(dir.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `dir` est une chaîne C terminée par NUL ; `stat` est un emplacement
    // inscriptible de la taille d'un `libc::statvfs`.
    if unsafe { libc::statvfs(dir.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: mis à zéro, une valeur valide pour cette structure C de nombres ;
    // `statvfs` a rendu 0 et l'a rempli.
    let stat = unsafe { stat.assume_init() };
    let block = stat.f_frsize as u64;
    Ok(DiskSpace {
        free: (stat.f_bavail as u64).saturating_mul(block),
        total: (stat.f_blocks as u64).saturating_mul(block),
    })
}

/// Affiche un message d'erreur du système et attend sa fermeture : le seul moyen de parler
/// à l'utilisateur quand la fenêtre de l'interface ne s'ouvre pas.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn show_error(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };
    // Un NUL au milieu couperait le texte.
    let wide = |text: &str| -> Vec<u16> {
        let units = text.encode_utf16().filter(|unit| *unit != 0);
        units.chain([0]).collect()
    };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: `text` et `title` sont deux chaînes UTF-16 terminées par NUL, vivantes
    // pendant l'appel ; une fenêtre parente nulle est permise.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        )
    };
}

/// Hors de Windows, sur la sortie d'erreur.
#[cfg(unix)]
pub fn show_error(title: &str, text: &str) {
    eprintln!("{title} : {text}");
}

/// Numéro de version de Windows, « 26100 ». `None` : inconnu, ou autre système.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn system_build() -> Option<u32> {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `version` est une structure entière et modifiable, dont la taille est annoncée ;
    // RtlGetVersion n'écrit que dedans et n'en garde pas l'adresse.
    let status = unsafe { RtlGetVersion(&mut version) };
    (status == 0).then_some(version.dwBuildNumber)
}

#[cfg(not(windows))]
pub fn system_build() -> Option<u32> {
    None
}

/// Identifiant de la langue d'affichage de Windows pour l'utilisateur.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn ui_language() -> u16 {
    // SAFETY: GetUserDefaultUILanguage ne prend aucun argument et ne touche aucune mémoire
    // de l'appelant.
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() }
}

/// UID effectif du processus.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid ne prend aucun argument, ne touche aucune mémoire de
    // l'appelant et réussit toujours (POSIX : « shall always be successful »).
    unsafe { libc::geteuid() }
}

/// Ouvre un dossier sans suivre de lien : un lien symbolique est refusé (`ELOOP`),
/// tout autre type de fichier aussi (`ENOTDIR`).
#[cfg(unix)]
pub fn open_directory(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
}

/// Ouvre le sous-dossier `name` du dossier ouvert `dir`, sans suivre de lien : un
/// lien donne `ELOOP` (ou `ENOTDIR`), tout autre type de fichier `ENOTDIR`.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn open_dir_at(dir: &File, name: &OsStr) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let name = c_name(name)?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `dir` est emprunté à un `File` vivant ; `name` est une chaîne C terminée
    // par NUL qui vit jusqu'à la fin de l'appel ; sans `O_CREAT`, pas de mode à passer.
    let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` vient d'être ouvert par openat et n'appartient à personne d'autre.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
}

/// Crée le sous-dossier `name` du dossier ouvert `dir`, en 0700 (moins l'umask) ;
/// `name` existant, même un lien, donne `EEXIST` : rien n'est remplacé.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn mkdir_at(dir: &File, name: &OsStr) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let name = c_name(name)?;
    // SAFETY: `dir` est emprunté à un `File` vivant ; `name` est une chaîne C terminée
    // par NUL qui vit jusqu'à la fin de l'appel.
    let rc = unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Chemin réel du fichier ou dossier ouvert (`F_GETPATH`), firmlinks compris comme
/// `realpath` : `/Users`, pas `/System/Volumes/Data/Users`.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn fd_path(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;
    let size = usize::try_from(libc::PATH_MAX).map_err(io::Error::other)?;
    let mut buffer = vec![0u8; size];
    // SAFETY: le descripteur est emprunté à un `File` vivant ; F_GETPATH écrit au
    // plus MAXPATHLEN (= PATH_MAX) octets, NUL compris, dans `buffer`, qui les a.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) };
    if rc == -1 {
        return Err(io::Error::last_os_error());
    }
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    buffer.truncate(end);
    Ok(std::ffi::OsString::from_vec(buffer).into())
}

#[cfg(unix)]
pub(crate) fn c_name(name: &OsStr) -> io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt;
    one_component(name)?;
    std::ffi::CString::new(name.as_bytes())
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(unix)]
fn rename_result(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 {
        return Ok(());
    }
    let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
    Err(rename_error(errno))
}

/// Erreur d'un renommage sans écrasement, d'après `errno` : destination prise
/// (`EEXIST`) donne `AlreadyExists`, autre volume (`EXDEV`) `CrossesDevices`. Un
/// système de fichiers qui ne sait pas le faire (`EINVAL`, `ENOSYS`, `ENOTSUP`)
/// donne `Unsupported` : nos noms sont validés et nos cibles sont des fichiers, un
/// `EINVAL` n'a donc pas d'autre cause attendue. Jamais un succès.
#[cfg(unix)]
pub fn rename_error(errno: i32) -> io::Error {
    match errno {
        libc::EINVAL | libc::ENOSYS | libc::ENOTSUP => {
            io::Error::new(io::ErrorKind::Unsupported, Cause::NoSafeRename)
        }
        _ => io::Error::from_raw_os_error(errno),
    }
}

/// Renomme `from` (dans le dossier ouvert `from_dir`) en `to` (dans `to_dir`), sans
/// jamais remplacer : une destination prise donne `AlreadyExists`. Les deux noms
/// sont relatifs aux descripteurs, pas aux chemins.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub fn rename_noreplace(
    from_dir: &File,
    from: &OsStr,
    to_dir: &File,
    to: &OsStr,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (from, to) = (c_name(from)?, c_name(to)?);
    // SAFETY: les deux descripteurs sont empruntés à des `File` vivants ; `from` et
    // `to` sont des chaînes C terminées par NUL qui vivent jusqu'à la fin de l'appel.
    let rc = unsafe {
        libc::renameat2(
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    rename_result(rc)
}

/// Comme sous Linux, avec `renameatx_np` et `RENAME_EXCL`.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn rename_noreplace(
    from_dir: &File,
    from: &OsStr,
    to_dir: &File,
    to: &OsStr,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    let (from, to) = (c_name(from)?, c_name(to)?);
    // SAFETY: les deux descripteurs sont empruntés à des `File` vivants ; `from` et
    // `to` sont des chaînes C terminées par NUL qui vivent jusqu'à la fin de l'appel.
    let rc = unsafe {
        libc::renameatx_np(
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    rename_result(rc)
}

/// `stat` de l'entrée `name` du dossier ouvert `dir`, sans suivre de lien
/// (`AT_SYMLINK_NOFOLLOW`) : un lien est décrit lui-même, jamais sa cible.
#[cfg(unix)]
#[allow(unsafe_code)]
pub fn stat_at(dir: &File, name: &OsStr) -> io::Result<libc::stat> {
    use std::os::fd::AsRawFd;
    let name = c_name(name)?;
    // Mis à zéro d'abord, comme la bibliothèque standard : le bourrage aussi.
    let mut stat = std::mem::MaybeUninit::<libc::stat>::zeroed();
    // SAFETY: le descripteur est emprunté à un `File` vivant ; `name` est une chaîne
    // C terminée par NUL ; `stat` est un emplacement inscriptible de la taille d'un
    // `libc::stat`, déjà initialisé à zéro.
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `stat` a été mis à zéro, une valeur valide pour cette structure C de
    // nombres ; `fstatat` a rendu 0 et l'a rempli.
    Ok(unsafe { stat.assume_init() })
}

/// Dossier temporaire de l'utilisateur sous macOS (`_CS_DARWIN_USER_TEMP_DIR`).
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn darwin_user_temp_dir() -> std::io::Result<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::io::{Error, ErrorKind};

    use std::os::unix::ffi::OsStringExt;

    let name = libc::_CS_DARWIN_USER_TEMP_DIR;
    // confstr renvoie 0 aussi quand la valeur n'existe pas, sans toucher
    // errno : `last_os_error` pourrait alors rapporter une erreur périmée.
    let absent = || Error::new(ErrorKind::NotFound, Cause::NoTempFolder);
    // SAFETY: tampon nul et longueur 0 : confstr n'écrit rien et renvoie
    // seulement la taille nécessaire, octet NUL compris (0 en cas d'erreur).
    let needed = unsafe { libc::confstr(name, std::ptr::null_mut(), 0) };
    if needed == 0 {
        return Err(absent());
    }
    let mut buffer = vec![0u8; needed];
    // SAFETY: `buffer` est un tampon inscriptible de `buffer.len()` octets, et
    // confstr n'écrit jamais plus de `len` octets, NUL final compris.
    let written = unsafe { libc::confstr(name, buffer.as_mut_ptr().cast(), buffer.len()) };
    if written == 0 {
        return Err(absent());
    }
    // La valeur a grandi entre les deux appels : le tampon est tronqué, on refuse.
    if written > buffer.len() {
        return Err(Cause::NoTempFolder.into());
    }
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    buffer.truncate(end);
    if buffer.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, Cause::NoTempFolder));
    }
    Ok(OsString::from_vec(buffer).into())
}

/// Handle d'une cible ouverte pour être déplacée ou purgée (Windows). Le type garantit son
/// mode : ouvert par `open_for_move`, donc synchrone (sans `FILE_FLAG_OVERLAPPED`).
#[cfg(windows)]
#[derive(Debug)]
pub struct MoveHandle(File);

#[cfg(windows)]
impl MoveHandle {
    pub fn as_file(&self) -> &File {
        &self.0
    }
}

/// Ouvre une cible pour la déplacer ou la purger : le lien ou point d'analyse lui-même, jamais sa
/// cible ; accès `DELETE` ; partage en lecture seule, donc personne ne peut écrire,
/// renommer ni supprimer le fichier tant que le handle vit.
#[cfg(windows)]
pub fn open_for_move(path: &Path) -> io::Result<MoveHandle> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, SYNCHRONIZE,
    };
    OpenOptions::new()
        .access_mode(DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .map(MoveHandle)
}

/// Ouvre un dossier sans suivre de point d'analyse, pour y créer ou y déplacer des
/// fichiers. Sans partage en suppression : tant que le handle vit, le dossier ne
/// peut être ni renommé ni remplacé. Une jonction ou un fichier est refusé.
#[cfg(windows)]
pub fn open_directory(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
    };
    let dir = OpenOptions::new()
        .access_mode(
            FILE_LIST_DIRECTORY
                | FILE_ADD_FILE
                | FILE_ADD_SUBDIRECTORY
                | FILE_READ_ATTRIBUTES
                | SYNCHRONIZE,
        )
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)?;
    let metadata = dir.metadata()?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            Cause::NotAFolder(path.into()),
        ));
    }
    Ok(dir)
}

/// Renomme la cible `handle` en `to_name` dans le dossier ouvert `to_dir`, sans jamais
/// remplacer : une destination prise donne `AlreadyExists`.
///
/// `NtSetInformationFile(FileRenameInformation)` avec `RootDirectory` = `to_dir` et un
/// nom relatif. kernel32 (`FileRenameInfo`) refuse un `RootDirectory` non nul
/// (erreur 87, constaté à la tâche 2 du plan v0.2).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn rename_handle_noreplace(
    handle: &MoveHandle,
    to_dir: &File,
    to_name: &OsStr,
) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::{FILE_RENAME_INFORMATION, FileRenameInformation};
    use windows_sys::Win32::System::IO::{IO_STATUS_BLOCK, IO_STATUS_BLOCK_0};
    one_component(to_name)?;
    let name: Vec<u16> = to_name.encode_wide().collect();
    let too_long = || io::Error::new(io::ErrorKind::InvalidInput, Cause::NameTooLong);
    let name_bytes = u32::try_from(name.len() * 2).map_err(|_| too_long())?;
    let offset = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
    let size = (offset + (name.len() + 1) * 2).max(size_of::<FILE_RENAME_INFORMATION>());
    let size_u32 = u32::try_from(size).map_err(|_| too_long())?;
    // Tampon de u64 mis à zéro : aligné sur 8 octets, plus que ne l'exige la structure.
    // L'union de tête (remplacement et drapeaux) n'est pas écrite : elle reste à zéro,
    // donc « ne pas remplacer ».
    let mut buffer = vec![0u64; size.div_ceil(8)];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // SAFETY: `buffer` compte au moins `size` octets initialisés à zéro et alignés :
    // la structure, puis le nom, qui commence à `offset` (dans la structure) et tient
    // avec son NUL dans `size`. On écrit deux champs et le nom par le pointeur brut,
    // sans créer de référence ; tout le reste du tampon reste à zéro.
    unsafe {
        (*info).RootDirectory = to_dir.as_raw_handle();
        (*info).FileNameLength = name_bytes;
        let target = std::ptr::addr_of_mut!((*info).FileName).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), target, name.len());
    }
    let mut status_block = IO_STATUS_BLOCK {
        Anonymous: IO_STATUS_BLOCK_0 { Status: 0 },
        Information: 0,
    };
    // SAFETY: `handle` vient de `open_for_move`, donc synchrone : l'appel ne rend la
    // main qu'une fois `status_block` écrit. `to_dir` est emprunté à un `File` vivant.
    // `info` désigne `size_u32` octets initialisés, vivants jusqu'au retour.
    let status = unsafe {
        windows_sys::Wdk::Storage::FileSystem::NtSetInformationFile(
            handle.as_file().as_raw_handle(),
            &raw mut status_block,
            info.cast(),
            size_u32,
            FileRenameInformation,
        )
    };
    ntstatus_result(status)
}

/// Traduit un NTSTATUS : seul `STATUS_SUCCESS` (0) est un succès. Une collision
/// donne `AlreadyExists`, un autre volume `CrossesDevices`, par le code Win32
/// correspondant ; tout autre code, même informatif ou inconnu, est un échec.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn ntstatus_result(status: i32) -> io::Result<()> {
    if status == 0 {
        return Ok(());
    }
    // SAFETY: traduction sans pointeur, définie pour toute valeur ; la variante
    // `NoTeb` n'écrit pas non plus le dernier statut du thread.
    let code = unsafe { windows_sys::Wdk::Storage::FileSystem::RtlNtStatusToDosErrorNoTeb(status) };
    match i32::try_from(code) {
        Ok(code) if code != 0 => Err(io::Error::from_raw_os_error(code)),
        _ => Err(Cause::UnexpectedStatus(status).into()),
    }
}

/// Volume et identifiant 128 bits du fichier ouvert (`FileIdInfo`).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn file_id_info(file: &File) -> io::Result<(u64, u128)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ID_128, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_ID_INFO {
        VolumeSerialNumber: 0,
        FileId: FILE_ID_128 {
            Identifier: [0; 16],
        },
    };
    let size = u32::try_from(size_of::<FILE_ID_INFO>()).map_err(io::Error::other)?;
    // SAFETY: le handle est emprunté à un `File` vivant ; `info` est une structure
    // FILE_ID_INFO inscriptible de `size` octets, qui vit jusqu'à la fin de l'appel.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut info).cast(),
            size,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        info.VolumeSerialNumber,
        u128::from_le_bytes(info.FileId.Identifier),
    ))
}

/// Ouvre une entrée pour lire son identité, au scan : l'entrée elle-même, jamais la
/// cible d'un lien ; attributs seulement ; partage complet, pour ne gêner personne
/// et lire aussi un fichier tenu ouvert sans partage par un autre programme.
#[cfg(windows)]
pub fn open_for_identity(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Nombre de liens physiques du fichier ouvert (`FileStandardInfo`).
#[cfg(windows)]
pub fn link_count(file: &File) -> io::Result<u32> {
    Ok(standard_info(file)?.NumberOfLinks)
}

/// Place sur le disque du fichier ouvert (`FileStandardInfo`), juste aussi pour un
/// fichier creux ou compressé par NTFS (`allocated_size_of_compressed_file`).
#[cfg(windows)]
pub fn allocated_size(file: &File) -> io::Result<u64> {
    Ok(links_and_allocated(file)?.1)
}

/// `link_count` et `allocated_size` en un seul appel : le scan les lit pour chaque fichier.
#[cfg(windows)]
pub fn links_and_allocated(file: &File) -> io::Result<(u32, u64)> {
    let info = standard_info(file)?;
    let allocated = u64::try_from(info.AllocationSize).map_err(io::Error::other)?;
    Ok((info.NumberOfLinks, allocated))
}

/// Place sur le disque d'après `stat` : `st_blocks` compte des blocs de 512 octets,
/// quel que soit le bloc du système de fichiers.
#[cfg(unix)]
pub fn allocated_size(stat: &libc::stat) -> u64 {
    u64::try_from(stat.st_blocks)
        .unwrap_or(0)
        .saturating_mul(512)
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn standard_info(
    file: &File,
) -> io::Result<windows_sys::Win32::Storage::FileSystem::FILE_STANDARD_INFO> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_STANDARD_INFO, FileStandardInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_STANDARD_INFO::default();
    let size = u32::try_from(size_of::<FILE_STANDARD_INFO>()).map_err(io::Error::other)?;
    // SAFETY: le handle est emprunté à un `File` vivant ; `info` est une structure
    // FILE_STANDARD_INFO inscriptible de `size` octets, qui vit jusqu'à la fin de l'appel.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            (&raw mut info).cast(),
            size,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}

/// Chemin réel du fichier ou dossier ouvert (`GetFinalPathNameByHandleW`), forme
/// `\\?\C:\…` : jonctions résolues, points et espaces finaux déjà retirés.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn final_path(file: &File) -> io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };
    let mut buffer = vec![0u16; 512];
    loop {
        let capacity = u32::try_from(buffer.len()).map_err(io::Error::other)?;
        // SAFETY: le handle est emprunté à un `File` vivant ; `buffer` est inscriptible
        // sur `capacity` unités, et l'appel n'en écrit jamais plus.
        let needed = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                buffer.as_mut_ptr(),
                capacity,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        };
        let needed = usize::try_from(needed).map_err(io::Error::other)?;
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        // Réussite : longueur sans le NUL. Tampon trop court : taille nécessaire, NUL compris.
        if needed < buffer.len() {
            buffer.truncate(needed);
            return Ok(std::ffi::OsString::from_wide(&buffer).into());
        }
        buffer.resize(needed, 0);
    }
}

/// Nom du fichier de chaque processus, lu dans une photo de la liste du système :
/// aucun processus n'est ouvert, ni sa mémoire, ni sa ligne de commande.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn process_names() -> io::Result<Vec<String>> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{ERROR_NO_MORE_FILES, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: aucun pointeur ; le second argument est ignoré pour cette photo.
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: handle valide, tout juste créé, que personne d'autre ne possède.
    let snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).map_err(io::Error::other)?,
        ..Default::default()
    };
    let mut names = Vec::new();
    // SAFETY: `snapshot` est vivant ; `entry` est inscriptible, et sa taille est dite.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &raw mut entry) };
    while more != 0 {
        let name = &entry.szExeFile;
        let end = name.iter().position(|&unit| unit == 0);
        names.push(String::from_utf16_lossy(&name[..end.unwrap_or(name.len())]));
        // SAFETY: comme ci-dessus.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &raw mut entry) };
    }
    let error = io::Error::last_os_error();
    let end = i32::try_from(ERROR_NO_MORE_FILES).map_err(io::Error::other)?;
    // Il y a toujours au moins ce programme : une liste vide est un échec.
    if !names.is_empty() && error.raw_os_error() == Some(end) {
        Ok(names)
    } else {
        Err(error)
    }
}
