//! Environnement réel : plateforme, dossier temporaire, liste blanche, dossiers protégés.
//!
//! Racine résolue et liste blanche passent par le même `fs::canonicalize` :
//! la comparaison exacte de `scan` voit donc la même forme des deux côtés.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_application::{
    CacheFolder, Environment, IssueKind, Processes, QuarantineRefused, ScanIssue,
};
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

    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        if var.is_browser() {
            return CacheRoots::system().browser_roots(var);
        }
        vec![self.resolve(var)]
    }
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        if var.is_browser() {
            return CacheRoots::system().accepts(var, root);
        }
        self.allowed_roots(var)
            .iter()
            .any(|allowed| allowed.as_os_str() == root.as_os_str())
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        CacheRoots::system().cache_folder(var, path)
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        if var.is_browser() {
            return CacheRoots::system().reserved(var);
        }
        self.allowed_roots(var)
    }
    /// La quarantaine est un sous-arbre protégé : un scan n'y propose rien.
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        let (exact, subtrees) = protected_folders();
        let read = |path: &Path| fs::canonicalize(path);
        let (exact, subtrees) = protected_lists(exact, subtrees, quarantine_location(), &read);
        ProtectedPaths::new(exact, subtrees)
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

/// Lecture de la forme canonique d'un chemin.
type Read<'a> = &'a dyn Fn(&Path) -> io::Result<PathBuf>;

/// Listes protégées (exacte, sous-arbres), relues à chaque appel : rien n'est gardé de l'un
/// à l'autre. Dans un même appel, un chemin en double dans une liste n'est lu qu'une fois ;
/// seule une quarantaine illisible ou absente est relue, pour trouver son ancêtre.
fn protected_lists(
    exact: Vec<PathBuf>,
    subtrees: Vec<PathBuf>,
    quarantine: Option<PathBuf>,
    read: Read,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut subtrees = canonical(subtrees, read);
    if let Some(location) = quarantine {
        match read(&location) {
            Ok(real) => subtrees.push(real),
            // Forme donnée et forme de son ancêtre : une erreur de lecture ne retire
            // pas la protection.
            Err(_) => {
                subtrees.extend(canonical_ancestor(&location).ok());
                subtrees.push(location);
            }
        }
        subtrees.sort();
        subtrees.dedup();
    }
    (canonical(exact, read), subtrees)
}

/// Canonisé quand il existe, sinon gardé tel quel : le domaine valide la forme.
fn canonical(paths: Vec<PathBuf>, read: Read) -> Vec<PathBuf> {
    // Seuls les chemins écrits à l'identique : `C:\WINDOWS` et `C:\Windows` sont lus tous deux.
    let mut seen = HashSet::new();
    let mut paths: Vec<PathBuf> = paths
        .into_iter()
        .filter(|path| seen.insert(path.as_os_str().to_owned()))
        .map(|path| read(&path).unwrap_or(path))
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
    // Cache commun aux programmes de Windows : Outlook peut y garder des pièces jointes.
    subtrees.extend(dirs::data_local_dir().map(|l| l.join(r"Microsoft\Windows\INetCache")));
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
        for path in canonical(exact, &|path| fs::canonicalize(path)) {
            println!("exact : {}", path.display());
        }
        for path in canonical(subtrees, &|path| fs::canonicalize(path)) {
            println!("sous-arbre : {}", path.display());
        }
        assert!(env.protected_paths().is_ok());
    }
    /// Lecture du chemin seulement : rien n'y est listé.
    #[cfg(windows)]
    #[test]
    fn inet_cache_is_protected() {
        let protected = SystemEnvironment::new().protected_paths().unwrap();
        let folder = dirs::data_local_dir()
            .unwrap()
            .join(r"Microsoft\Windows\INetCache");
        assert!(!protected.allows_root(&folder));
        assert!(!protected.allows_target(&folder.join("IE").join("x")));
        assert!(protected.allows_root(&folder.with_file_name("Autre")));
    }

    /// Le calcul d'avant la v0.4, qui relisait les doublons : la référence.
    fn reading_everything(paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = paths
            .iter()
            .map(|path| fs::canonicalize(path).unwrap_or(path.clone()))
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Dossiers en double, absents ou relatifs, quarantaine présente ou non : les mêmes
    /// listes qu'avant, aucun chemin relu dans une même liste.
    #[test]
    fn same_protected_lists_without_reading_a_folder_twice() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (here, absent) = (base.join("ici"), base.join("absent"));
        let quarantine = base.join("local").join("quarantine");
        fs::create_dir(&here).unwrap();
        let mixed = [&here, &absent, &here, &PathBuf::from("relatif"), &absent];
        let mixed: Vec<PathBuf> = mixed.into_iter().cloned().collect();
        let (system_exact, system_subtrees) = protected_folders();
        for (exact, subtrees) in [
            (system_exact, Vec::new()),
            (Vec::new(), system_subtrees),
            (mixed.clone(), Vec::new()),
            (Vec::new(), mixed),
        ] {
            for present in [false, true] {
                if present {
                    fs::create_dir_all(&quarantine).unwrap();
                } else if quarantine.exists() {
                    fs::remove_dir(&quarantine).unwrap();
                }
                let reads = std::cell::RefCell::new(Vec::new());
                let read = |path: &Path| {
                    reads.borrow_mut().push(path.as_os_str().to_owned());
                    fs::canonicalize(path)
                };
                let location = Some(quarantine.clone());
                let lists = protected_lists(exact.clone(), subtrees.clone(), location, &read);
                let mut before = subtrees.clone();
                before.push(quarantine.clone());
                before.push(canonical_ancestor(&quarantine).unwrap());
                assert_eq!(
                    lists,
                    (reading_everything(&exact), reading_everything(&before))
                );
                let reads = reads.into_inner();
                println!("{} lectures", reads.len());
                let once: HashSet<_> = reads.iter().collect();
                assert_eq!(once.len(), reads.len(), "relus : {reads:?}");
            }
        }
    }
}
