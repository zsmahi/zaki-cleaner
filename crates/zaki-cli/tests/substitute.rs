//! Ce que le rapport conseille pour un substitut, et la commande proposée, lancée sur
//! des liens du test. Aucun verrou n'est pris ici : ces tests lancent des processus.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use zaki_application::{EntryKind, Quarantine};
use zaki_cli::render::{display_path, removal_command, substitute};
use zaki_infra::FsQuarantine;

/// Le même interpréteur que l'utilisateur : PowerShell, ou `sh`.
fn run(command: &str) -> bool {
    let mut shell = if cfg!(windows) {
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-NonInteractive", "-Command"]);
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.arg("-c");
        shell
    };
    shell.arg(command).output().unwrap().status.success()
}

fn base(dir: &tempfile::TempDir) -> PathBuf {
    fs::canonicalize(dir.path()).unwrap()
}

/// Lien vers le dossier `target` : jonction sous Windows.
fn link_dir(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let mut mklink = Command::new("cmd");
        let (link, target) = (display_path(link), display_path(target));
        mklink.args(["/C", "mklink", "/J", &link, &target]);
        assert!(mklink.output().unwrap().status.success());
    }
}

/// Lien vers le fichier `target` ; `false` si Windows le refuse sans privilège.
fn link_file(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    if cfg!(unix) {
        made.as_ref().unwrap();
    }
    made.is_ok()
}

const LINK_TO_DIR: EntryKind = if cfg!(windows) {
    EntryKind::DirectoryLink
} else {
    EntryKind::FileLink
};

#[test]
fn substitute_kind_and_advice() {
    let dir = tempfile::tempdir().unwrap();
    let base = base(&dir);
    fs::create_dir(base.join("dossier")).unwrap();
    fs::write(base.join("fichier"), b"x").unwrap();
    link_dir(&base.join("dossier"), &base.join("lien-dossier"));
    let mut cases = vec![
        ("absent", EntryKind::Nothing, "substitut retiré"),
        ("fichier", EntryKind::File, "fichier ordinaire"),
        ("dossier", EntryKind::Directory, "vérifiez son contenu"),
        ("lien-dossier", LINK_TO_DIR, "Pour retirer le lien seul"),
    ];
    if link_file(&base.join("fichier"), &base.join("lien-fichier")) {
        cases.push((
            "lien-fichier",
            EntryKind::FileLink,
            "Pour retirer le lien seul",
        ));
    }
    #[cfg(unix)]
    {
        let _socket = std::os::unix::net::UnixListener::bind(base.join("autre")).unwrap();
        cases.push(("autre", EntryKind::Other, "type inconnu"));
    }
    for (name, kind, advice) in cases {
        let path = base.join(name);
        assert_eq!(FsQuarantine.kind_of(&path), kind, "{name}");
        let text = substitute(zaki_application::Lang::Fr, &path, kind);
        assert!(text.contains(advice), "{name} : {text}");
        let proposed = removal_command(&path, kind);
        assert_eq!(proposed.is_some(), name.starts_with("lien"), "{name}");
        if let Some(command) = proposed {
            assert!(text.contains(&command), "{name} : {text}");
        }
        if kind != EntryKind::Nothing {
            assert!(text.contains(&display_path(&path)), "{name} : {text}");
        }
    }
}

#[test]
fn unreadable_kind_gives_no_command() {
    let path = Path::new("/q/1/files/3");
    for kind in [EntryKind::Unreadable, EntryKind::Other] {
        assert_eq!(removal_command(path, kind), None);
        assert!(substitute(zaki_application::Lang::Fr, path, kind).contains("type inconnu"));
    }
}

#[test]
fn unfaithful_path_gives_no_command() {
    #[cfg(unix)]
    let not_unicode = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"/q/\xff/3").to_owned()
    };
    #[cfg(windows)]
    let not_unicode = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0x43, 0x3A, 0x5C, 0xD800])
    };
    for path in ["/q/a\nb/3".into(), "/q/\u{1b}[2J/3".into(), not_unicode] {
        for kind in [EntryKind::DirectoryLink, EntryKind::FileLink] {
            assert_eq!(removal_command(Path::new(&path), kind), None, "{path:?}");
        }
    }
}

/// PowerShell ferme aussi une chaîne sur les apostrophes typographiques.
#[test]
fn apostrophe_is_escaped() {
    let command = |path: &str| removal_command(Path::new(path), LINK_TO_DIR).unwrap();
    if cfg!(windows) {
        assert_eq!(
            command(r"C:\l'été\3"),
            r"[IO.Directory]::Delete('C:\l''été\3')"
        );
        assert_eq!(
            command("C:\\a\u{2019}b\\3"),
            "[IO.Directory]::Delete('C:\\a\u{2019}\u{2019}b\\3')"
        );
    } else {
        assert_eq!(command("/l'été/3"), r"unlink '/l'\''été/3'");
    }
}

/// La commande proposée est lancée : le lien part, sa cible reste. Un dossier plein
/// qui aurait pris sa place fait échouer la même commande, sans rien perdre.
#[test]
fn advised_removal_keeps_target() {
    let dir = tempfile::tempdir().unwrap();
    // Apostrophes : la commande doit les supporter pour de vrai.
    let base = base(&dir).join("l'été d\u{2019}ici");
    let (target, file) = (base.join("cible"), base.join("cible/fichier"));
    fs::create_dir_all(&target).unwrap();
    fs::write(&file, b"intact").unwrap();

    let link = base.join("lien-dossier");
    link_dir(&target, &link);
    let command = removal_command(&link, FsQuarantine.kind_of(&link)).unwrap();
    assert!(run(&command), "{command}");
    assert!(fs::symlink_metadata(&link).is_err(), "le lien est parti");
    assert_eq!(fs::read(&file).unwrap(), b"intact");

    fs::create_dir(&link).unwrap();
    fs::write(link.join("plein"), b"plein").unwrap();
    assert!(!run(&command), "{command}");
    assert_eq!(fs::read(link.join("plein")).unwrap(), b"plein");

    let link = base.join("lien-fichier");
    if link_file(&file, &link) {
        let command = removal_command(&link, FsQuarantine.kind_of(&link)).unwrap();
        assert!(run(&command), "{command}");
        assert!(fs::symlink_metadata(&link).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"intact");
        fs::create_dir(&link).unwrap();
        fs::write(link.join("plein"), b"plein").unwrap();
        assert!(!run(&command), "{command}");
        assert_eq!(fs::read(link.join("plein")).unwrap(), b"plein");
    }
}
