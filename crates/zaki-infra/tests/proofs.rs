//! Preuves de la tâche 2 du plan v0.2 : le renommage ne remplace jamais rien,
//! et il se fait relativement à un dossier déjà ouvert. Tout se passe dans un
//! dossier `tempfile` créé par chaque test.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use zaki_infra::sys;

/// Déplace `from` (un fichier) dans le dossier `to_dir`, sous le nom `to_name`.
fn move_into(from: &Path, to_dir: &Path, to_name: &str) -> std::io::Result<()> {
    let target = sys::open_directory(to_dir)?;
    #[cfg(unix)]
    {
        let source = sys::open_directory(from.parent().unwrap())?;
        sys::rename_noreplace(
            &source,
            from.file_name().unwrap(),
            &target,
            OsStr::new(to_name),
        )
    }
    #[cfg(windows)]
    {
        let file = sys::open_for_move(from)?;
        sys::rename_handle_noreplace(&file, &target, OsStr::new(to_name))
    }
}

/// Deux dossiers `src` et `dst`, et un fichier `src/a.tmp`.
fn layout() -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let dst = dir.path().join("dst");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    fs::write(src.join("a.tmp"), b"source").unwrap();
    (dir, src, dst)
}

#[test]
fn noreplace_moves_to_free_name() {
    let (_dir, src, dst) = layout();
    let before = file_identity(&src.join("a.tmp"));
    move_into(&src.join("a.tmp"), &dst, "1").unwrap();
    assert!(!src.join("a.tmp").exists());
    assert_eq!(fs::read(dst.join("1")).unwrap(), b"source");
    assert_eq!(file_identity(&dst.join("1")), before);
}

/// Volume et identifiant du fichier, lus sans passer par le code éprouvé.
fn file_identity(path: &Path) -> (u64, u128) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = fs::symlink_metadata(path).unwrap();
        (metadata.dev(), u128::from(metadata.ino()))
    }
    #[cfg(windows)]
    {
        sys::file_id_info(&fs::File::open(path).unwrap()).unwrap()
    }
}

#[test]
fn noreplace_refuses_existing_file() {
    let (_dir, src, dst) = layout();
    fs::write(dst.join("1"), b"occupant").unwrap();
    let error = move_into(&src.join("a.tmp"), &dst, "1").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
    assert_eq!(fs::read(dst.join("1")).unwrap(), b"occupant");
}

#[test]
fn noreplace_refuses_existing_directory() {
    let (_dir, src, dst) = layout();
    fs::create_dir(dst.join("1")).unwrap();
    fs::write(dst.join("1").join("inside"), b"occupant").unwrap();
    let error = move_into(&src.join("a.tmp"), &dst, "1").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
    assert_eq!(fs::read(dst.join("1").join("inside")).unwrap(), b"occupant");
}

/// Unix : lien symbolique ; Windows : jonction (sans privilège).
#[test]
fn noreplace_refuses_existing_symlink() {
    let (dir, src, dst) = layout();
    let pointed = dir.path().join("pointed");
    fs::create_dir(&pointed).unwrap();
    fs::write(pointed.join("kept"), b"occupant").unwrap();
    let link = dst.join("1");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&pointed, &link).unwrap();
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&pointed)
            .output()
            .unwrap();
        assert!(status.status.success(), "{status:?}");
    }
    let error = move_into(&src.join("a.tmp"), &dst, "1").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
    assert_eq!(fs::read(pointed.join("kept")).unwrap(), b"occupant");
    // Le lien est toujours là, toujours un lien.
    let metadata = fs::symlink_metadata(&link).unwrap();
    #[cfg(unix)]
    assert!(metadata.file_type().is_symlink());
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        assert_ne!(metadata.file_attributes() & 0x400, 0, "plus une jonction");
    }
}

/// Windows et macOS (APFS par défaut) ignorent la casse : `A.tmp` est déjà pris par `a.tmp`.
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn noreplace_refuses_case_variant() {
    let (_dir, src, dst) = layout();
    fs::write(dst.join("a.tmp"), b"occupant").unwrap();
    let error = move_into(&src.join("a.tmp"), &dst, "A.tmp").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
    assert_eq!(fs::read(dst.join("a.tmp")).unwrap(), b"occupant");
}

/// Unix : traduction de `errno` après un renommage sans écrasement. Un autre
/// volume se reconnaît à `CrossesDevices`, sans second disque.
#[cfg(unix)]
#[test]
fn rename_error_translation() {
    let kind = |errno| sys::rename_error(errno).kind();
    assert_eq!(kind(libc::EEXIST), ErrorKind::AlreadyExists);
    assert_eq!(kind(libc::EXDEV), ErrorKind::CrossesDevices);
    for errno in [libc::EINVAL, libc::ENOSYS, libc::ENOTSUP] {
        assert_eq!(kind(errno), ErrorKind::Unsupported, "{errno}");
    }
    assert_eq!(kind(libc::ENOENT), ErrorKind::NotFound);
}

#[test]
fn rejects_names_that_are_not_one_component() {
    let (_dir, src, dst) = layout();
    for name in ["", ".", "..", "x/y", "x\\y"] {
        if cfg!(unix) && name == "x\\y" {
            continue; // nom valide sous Unix
        }
        let error = move_into(&src.join("a.tmp"), &dst, name).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput, "{name:?} : {error}");
    }
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
}

/// Linux : `/dev/shm` est un tmpfs, qui connaît `RENAME_NOREPLACE` depuis Linux 3.17.
/// Le renommage y refuse une place prise et réussit vers une place libre.
#[cfg(target_os = "linux")]
#[test]
fn noreplace_on_tmpfs() {
    let shm = Path::new("/dev/shm");
    if !shm.is_dir() {
        eprintln!("/dev/shm absent : preuve non applicable sur cette machine");
        return;
    }
    let dir = tempfile::tempdir_in(shm).unwrap();
    fs::write(dir.path().join("a.tmp"), b"source").unwrap();
    fs::write(dir.path().join("b.tmp"), b"occupant").unwrap();
    let error = move_into(&dir.path().join("a.tmp"), dir.path(), "b.tmp").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    assert_eq!(fs::read(dir.path().join("b.tmp")).unwrap(), b"occupant");
    move_into(&dir.path().join("a.tmp"), dir.path(), "c.tmp").unwrap();
    assert_eq!(fs::read(dir.path().join("c.tmp")).unwrap(), b"source");
}

/// Unix : le renommage vise le dossier ouvert, même si son chemin désigne
/// ensuite un autre dossier.
#[cfg(unix)]
#[test]
fn rename_follows_directory_descriptor_not_path() {
    let (dir, src, dst) = layout();
    let target = sys::open_directory(&dst).unwrap();
    let moved = dir.path().join("moved");
    fs::rename(&dst, &moved).unwrap();
    fs::create_dir(&dst).unwrap();
    let source = sys::open_directory(&src).unwrap();
    sys::rename_noreplace(&source, OsStr::new("a.tmp"), &target, OsStr::new("1")).unwrap();
    assert_eq!(fs::read(moved.join("1")).unwrap(), b"source");
    assert!(!dst.join("1").exists());
}

/// Windows : `RootDirectory` non nul, nom relatif. Le fichier arrive dans le
/// dossier du handle et garde son identifiant.
#[cfg(windows)]
#[test]
fn rename_relative_to_directory_handle() {
    let (_dir, src, dst) = layout();
    let before = file_identity(&src.join("a.tmp"));
    let target = sys::open_directory(&dst).unwrap();
    let file = sys::open_for_move(&src.join("a.tmp")).unwrap();
    sys::rename_handle_noreplace(&file, &target, OsStr::new("1")).unwrap();
    drop(file);
    assert_eq!(file_identity(&dst.join("1")), before);
}

/// Windows : même preuve que `noreplace_refuses_existing_file`, par le handle.
#[cfg(windows)]
#[test]
fn rename_relative_refuses_existing() {
    let (_dir, src, dst) = layout();
    fs::write(dst.join("1"), b"occupant").unwrap();
    let target = sys::open_directory(&dst).unwrap();
    let file = sys::open_for_move(&src.join("a.tmp")).unwrap();
    let error = sys::rename_handle_noreplace(&file, &target, OsStr::new("1")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists, "{error}");
    drop(file);
    assert_eq!(fs::read(src.join("a.tmp")).unwrap(), b"source");
    assert_eq!(fs::read(dst.join("1")).unwrap(), b"occupant");
}

/// Windows : un dossier tenu ouvert par `open_directory` (sans partage en
/// suppression) ne peut être ni renommé ni supprimé, donc ni remplacé ; le refus
/// vient du partage. Libéré, il peut l'être.
#[cfg(windows)]
#[test]
fn held_directory_cannot_be_renamed() {
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION : refus dû au handle tenu.
    let refused = |error: std::io::Error| matches!(error.raw_os_error(), Some(5 | 32));
    let (dir, _src, dst) = layout();
    let other = dir.path().join("other");
    let held = sys::open_directory(&dst).unwrap();
    assert!(refused(fs::rename(&dst, &other).unwrap_err()));
    assert!(refused(fs::remove_dir(&dst).unwrap_err()));
    assert!(dst.is_dir());
    drop(held);
    fs::rename(&dst, &other).unwrap();
}

/// Windows : traduction des NTSTATUS de `NtSetInformationFile`. Seul
/// `STATUS_SUCCESS` (0) est un succès ; tout autre code est un échec.
#[cfg(windows)]
#[test]
fn ntstatus_translation() {
    assert!(sys::ntstatus_result(0).is_ok());
    let collision = sys::ntstatus_result(0xC000_0035_u32 as i32).unwrap_err();
    assert_eq!(collision.kind(), ErrorKind::AlreadyExists, "{collision}");
    let other_volume = sys::ntstatus_result(0xC000_00D4_u32 as i32).unwrap_err();
    assert_eq!(
        other_volume.kind(),
        ErrorKind::CrossesDevices,
        "{other_volume}"
    );
    // Pendant, informatif, avertissement, inconnu : jamais un succès.
    for status in [
        0x0000_0001_u32,
        0x0000_0103,
        0x4000_0000,
        0x8000_0005,
        0xC0FF_EE00,
    ] {
        assert!(sys::ntstatus_result(status as i32).is_err(), "{status:#x}");
    }
}

/// La liste du système contient ce test lui-même, sous son nom de fichier seul.
#[cfg(windows)]
#[test]
fn process_names_contain_this_process() {
    let exe = std::env::current_exe().unwrap();
    let own = exe.file_name().unwrap().to_str().unwrap();
    let names = sys::process_names().unwrap();
    assert!(names.iter().any(|name| name == own), "{own} : {names:?}");
    assert!(names.iter().all(|name| !name.contains('\\')), "{names:?}");
}
