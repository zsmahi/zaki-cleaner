//! Environnement réel : plateforme, dossier temporaire, liste blanche, dossiers protégés.
//!
//! Racine résolue et liste blanche passent par le même `fs::canonicalize` :
//! la comparaison exacte de `scan` voit donc la même forme des deux côtés.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_application::{Environment, IssueKind, Processes, QuarantineRefused, ScanIssue};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};

use crate::cache_roots::CacheRoots;

#[derive(Debug, Default)]
pub struct SystemEnvironment;

impl SystemEnvironment {
    pub fn new() -> Self {
        Self
    }
}

impl Processes for SystemEnvironment {
    #[cfg(windows)]
    fn names(&self) -> io::Result<Vec<String>> {
        crate::sys::process_names()
    }
    /// Seules les règles de Windows nomment des programmes.
    #[cfg(not(windows))]
    fn names(&self) -> io::Result<Vec<String>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Environment for SystemEnvironment {
    fn platform(&self) -> Platform {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }

    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        match var {
            RootVar::UserTemp => {
                let temp = std::env::temp_dir();
                fs::canonicalize(&temp).map_err(|_| ScanIssue {
                    path: Some(temp),
                    kind: IssueKind::UnresolvedRoot,
                })
            }
            cache => CacheRoots::system().resolve(cache),
        }
    }

    /// Entrées canonisées ; une entrée absente ou illisible est écartée.
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        match var {
            RootVar::UserTemp => user_temp_candidates()
                .iter()
                .filter_map(|path| fs::canonicalize(path).ok())
                .collect(),
            // Un cache absent garde son chemin attendu : la quarantaine ne doit pas le
            // recouvrir le jour où il apparaît.
            cache => CacheRoots::system().allowed(cache).into_iter().collect(),
        }
    }

    /// La quarantaine est un sous-arbre protégé : un scan n'y propose rien.
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        let (exact, mut subtrees) = protected_folders();
        // Forme lue telle quelle et forme canonique : une erreur de lecture ne
        // retire pas la protection.
        subtrees.extend(quarantine_location());
        subtrees.extend(self.quarantine_dir().ok());
        ProtectedPaths::new(canonical(exact), canonical(subtrees))
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        let path = quarantine_location().ok_or(QuarantineRefused::Unresolved)?;
        canonical_ancestor(&path).map_err(|error| QuarantineRefused::Io(path, error.to_string()))
    }

    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        let home = dirs::home_dir().ok_or(QuarantineRefused::Unresolved)?;
        fs::canonicalize(&home).map_err(|error| QuarantineRefused::Io(home, error.to_string()))
    }
}

/// Windows et macOS : `ZakiCleaner/quarantine` sous les données locales ;
/// Linux : `zaki-cleaner/quarantine` sous `$XDG_DATA_HOME` (`~/.local/share`).
fn quarantine_location() -> Option<PathBuf> {
    let app = if cfg!(any(windows, target_os = "macos")) {
        "ZakiCleaner"
    } else {
        "zaki-cleaner"
    };
    Some(dirs::data_local_dir()?.join(app).join("quarantine"))
}

/// Forme canonique d'un chemin qui n'existe peut-être pas encore : son plus
/// proche ancêtre existant, canonisé, suivi des noms manquants. Rien n'est créé.
pub(crate) fn canonical_ancestor(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // Un lien dont la cible manque existe : sa cible pourrait apparaître.
            if fs::symlink_metadata(path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("lien pendant : {}", path.display()),
                ));
            }
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(error);
            };
            Ok(canonical_ancestor(parent)?.join(name))
        }
        result => result,
    }
}

/// Canonisé quand il existe, sinon gardé tel quel : le domaine valide la forme.
fn canonical(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = paths
        .into_iter()
        .map(|path| fs::canonicalize(&path).unwrap_or(path))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Dossiers personnels connus : leur contenu entier est protégé.
fn user_folders() -> Vec<PathBuf> {
    [
        dirs::document_dir(),
        dirs::desktop_dir(),
        dirs::download_dir(),
        dirs::picture_dir(),
        dirs::audio_dir(),
        dirs::video_dir(),
        dirs::public_dir(),
        dirs::template_dir(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(windows)]
fn user_temp_candidates() -> Vec<PathBuf> {
    dirs::data_local_dir()
        .map(|local| local.join("Temp"))
        .into_iter()
        .collect()
}

#[cfg(target_os = "macos")]
fn user_temp_candidates() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = crate::sys::darwin_user_temp_dir().into_iter().collect();
    roots.push(PathBuf::from("/private/tmp"));
    roots
}

#[cfg(all(unix, not(target_os = "macos")))]
fn user_temp_candidates() -> Vec<PathBuf> {
    vec![PathBuf::from("/tmp"), PathBuf::from("/var/tmp")]
}

/// `(exacts, sous-arbres)`. Une variable d'environnement invalide (relative,
/// vide…) est gardée : `ProtectedPaths::new` la refuse, sans panique.
#[cfg(windows)]
fn protected_folders() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    // `C:` + `\` : racine du lecteur système.
    let mut drive = std::env::var_os("SystemDrive").unwrap_or_else(|| "C:".into());
    drive.push("\\");
    let drive_root = PathBuf::from(drive);
    let mut exact = vec![
        drive_root.join("Users"),
        drive_root,
        PathBuf::from("C:\\"),
        PathBuf::from("C:\\Users"),
    ];
    exact.extend(dirs::home_dir());
    let mut subtrees: Vec<PathBuf> = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .into_iter()
    .filter_map(var)
    .collect();
    // Valeurs par défaut aussi : une variable redirigée ne doit pas les découvrir.
    subtrees.extend(
        [
            "Windows",
            "Program Files",
            "Program Files (x86)",
            "ProgramData",
        ]
        .into_iter()
        .map(|name| std::path::Path::new("C:\\").join(name)),
    );
    subtrees.extend(user_folders());
    (exact, subtrees)
}

#[cfg(target_os = "macos")]
fn protected_folders() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut exact = paths(&[
        "/",
        "/Users",
        "/private",
        "/private/var",
        "/private/var/folders",
    ]);
    exact.extend(dirs::home_dir());
    let mut subtrees = paths(&[
        "/System",
        "/Library",
        "/Applications",
        "/usr",
        "/bin",
        "/sbin",
        "/private/etc",
    ]);
    subtrees.extend(user_folders());
    (exact, subtrees)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn protected_folders() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut exact = paths(&["/", "/home", "/var"]);
    exact.extend(dirs::home_dir());
    let mut subtrees = paths(&[
        "/bin", "/boot", "/etc", "/lib", "/lib64", "/opt", "/root", "/sbin", "/srv", "/usr",
        "/var/lib", "/var/log",
    ]);
    subtrees.extend(user_folders());
    // Sans `user-dirs.dirs`, `dirs` ne connaît aucun dossier XDG : les noms par
    // défaut sous le dossier personnel restent protégés, en plus des déclarés.
    if let Some(home) = dirs::home_dir() {
        subtrees.extend(DEFAULT_HOME_FOLDERS.iter().map(|name| home.join(name)));
    }
    (exact, subtrees)
}

/// Dossiers personnels par défaut sous Linux (`xdg-user-dirs`, en anglais).
#[cfg(all(unix, not(target_os = "macos")))]
const DEFAULT_HOME_FOLDERS: [&str; 8] = [
    "Documents",
    "Desktop",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
    "Public",
    "Templates",
];

#[cfg(unix)]
fn paths(list: &[&str]) -> Vec<PathBuf> {
    list.iter().map(PathBuf::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tableau réel de la machine. Lisible avec `-- --nocapture` (étape dédiée de la CI).
    #[test]
    fn roots_table() {
        let env = SystemEnvironment::new();
        println!("plateforme : {:?}", env.platform());
        println!("racine résolue : {:?}", env.resolve(RootVar::UserTemp));
        for root in env.allowed_roots(RootVar::UserTemp) {
            println!("autorisée : {}", root.display());
        }
        let (exact, subtrees) = protected_folders();
        for path in canonical(exact) {
            println!("exact : {}", path.display());
        }
        for path in canonical(subtrees) {
            println!("sous-arbre : {}", path.display());
        }
        assert!(env.protected_paths().is_ok());
    }
}
