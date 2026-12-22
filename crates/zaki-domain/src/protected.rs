use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Component, Path, PathBuf, Prefix};

/// Chemins que Zaki Cleaner ne doit jamais toucher.
///
/// `exact` : le chemin lui-même est refusé, son contenu reste examinable
/// (le dossier personnel, par exemple). `subtrees` : tout ce qui est dessous est refusé.
pub struct ProtectedPaths {
    exact: Vec<Key>,
    subtrees: Vec<Key>,
}

/// Chemin découpé en composants comparables.
type Key = Vec<OsString>;

/// Entrée de la liste protégée qui ne peut pas être comparée de façon sûre.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct InvalidProtectedPath(pub PathBuf);

impl fmt::Display for InvalidProtectedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "chemin protégé invalide : {}", self.0.display())
    }
}

impl std::error::Error for InvalidProtectedPath {}

impl ProtectedPaths {
    /// Refuse toute la liste si une entrée n'est pas comparable (relative, `.` ou `..`) :
    /// l'ignorer ferait perdre une protection en silence.
    pub fn new(exact: Vec<PathBuf>, subtrees: Vec<PathBuf>) -> Result<Self, InvalidProtectedPath> {
        let keys = |paths: Vec<PathBuf>| -> Result<Vec<Key>, InvalidProtectedPath> {
            paths
                .into_iter()
                .map(|p| key(&p).ok_or(InvalidProtectedPath(p)))
                .collect()
        };
        Ok(Self {
            exact: keys(exact)?,
            subtrees: keys(subtrees)?,
        })
    }

    /// Une racine est refusée si elle est protégée, sous un sous-arbre protégé,
    /// ou ancêtre d'un chemin protégé. Un chemin non comparable est refusé (voir `key`).
    pub fn allows_root(&self, root: &Path) -> bool {
        let Some(root) = key(root) else { return false };
        let protects_from_above = self.subtrees.iter().any(|s| root.starts_with(s));
        let contains_protected = self
            .exact
            .iter()
            .chain(&self.subtrees)
            .any(|p| p.starts_with(&root));
        !(protects_from_above || contains_protected)
    }

    /// Une cible est refusée si elle est protégée ou sous un sous-arbre protégé.
    /// Un chemin non comparable est refusé (voir `key`).
    pub fn allows_target(&self, target: &Path) -> bool {
        let Some(target) = key(target) else {
            return false;
        };
        let is_protected = self.exact.contains(&target);
        let under_subtree = self.subtrees.iter().any(|s| target.starts_with(s));
        !(is_protected || under_subtree)
    }
}

/// Vrai si `path` est `ancestor` ou se trouve dessous ; `None` si l'un des deux
/// n'est pas comparable de façon sûre (même règle, même casse que la liste protégée).
pub fn is_within(path: &Path, ancestor: &Path) -> Option<bool> {
    Some(key(path)?.starts_with(&key(ancestor)?))
}

/// Insensible à la casse sur tous les OS : protéger trop n'est jamais dangereux.
///
/// `None` (donc refusé) pour un chemin qu'on ne sait pas comparer de façon sûre :
/// sans racine, contenant `.` ou `..`, ou, sous Windows, sans lecteur ni partage UNC
/// (`\Users\z` dépend du lecteur courant ; `\\?\Volume{…}` et `\\.\` n'ont pas de forme lettrée).
fn key(path: &Path) -> Option<Key> {
    let mut components = path.components();
    let has_prefix = matches!(components.next(), Some(Component::Prefix(_)));
    if (cfg!(windows) && !has_prefix) || !path.has_root() {
        return None;
    }
    let mut key: Key = path
        .components()
        .map(|c| match c {
            // `.` n'est gardé par Path::components qu'après `\\?\`, où Windows ne le résout pas.
            Component::ParentDir | Component::CurDir => None,
            Component::Prefix(p) => prefix_key(p.kind()),
            _ => Some(fold_case(c.as_os_str())),
        })
        .collect::<Option<_>>()?;
    // `\\?\C:` et `\\srv\share` ont une racine implicite : l'écrire comme celle de `C:\`.
    if has_prefix && components.next() != Some(Component::RootDir) {
        key.insert(1, fold_case(Component::RootDir.as_os_str()));
    }
    Some(key)
}

/// `\\?\C:` et `C:` (ou `\\?\UNC\srv\share` et `\\srv\share`) désignent le même volume.
fn prefix_key(kind: Prefix) -> Option<OsString> {
    match kind {
        Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
            Some(format!("{}:", d.to_ascii_lowercase() as char).into())
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            let mut key = OsString::from(r"\\");
            key.push(fold_case(server));
            key.push(r"\");
            key.push(fold_case(share));
            Some(key)
        }
        Prefix::Verbatim(_) | Prefix::DeviceNS(_) => None,
    }
}

/// Composant non UTF-8 : comparé tel quel (il ne peut égaler aucun composant replié).
fn fold_case(component: &OsStr) -> OsString {
    match component.to_str() {
        Some(s) => s.to_lowercase().into(),
        None => component.to_os_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::abs;

    #[test]
    fn is_within_compares_components() {
        assert_eq!(is_within(&abs("/home/z/q"), &abs("/home/z")), Some(true));
        assert_eq!(is_within(&abs("/home/z"), &abs("/home/z")), Some(true));
        assert_eq!(is_within(&abs("/Home/Z/q"), &abs("/home/z")), Some(true));
        assert_eq!(is_within(&abs("/home/zz"), &abs("/home/z")), Some(false));
        assert_eq!(is_within(&abs("/home"), &abs("/home/z")), Some(false));
        assert_eq!(is_within(Path::new("q"), &abs("/home/z")), None);
        assert_eq!(is_within(&abs("/home/z/../q"), &abs("/home/z")), None);
    }

    fn sut() -> ProtectedPaths {
        ProtectedPaths::new(
            vec![abs("/"), abs("/home/z")],
            vec![abs("/home/z/Documents")],
        )
        .unwrap()
    }

    #[test]
    fn refuses_dangerous_roots() {
        let p = sut();
        for root in [
            "/",
            "/home",
            "/home/z",
            "/home/z/Documents",
            "/home/z/Documents/tmp",
        ] {
            assert!(!p.allows_root(&abs(root)), "{root}");
        }
        assert!(p.allows_root(&abs("/home/z/.cache/tmp")));
    }

    #[test]
    fn ignores_case() {
        assert!(!sut().allows_target(&abs("/home/z/DOCUMENTS/a.txt")));
        assert!(!sut().allows_root(&abs("/HOME/Z")));
    }

    #[test]
    fn compares_whole_components() {
        assert!(sut().allows_target(&abs("/home/z/Documents2/a")));
    }

    #[test]
    fn refuses_relative_and_parent_paths() {
        let p = sut();
        for path in [
            PathBuf::from("home/z/.cache/tmp"),
            abs("/home/z/.cache/../Documents/a"),
        ] {
            assert!(!p.allows_root(&path), "{}", path.display());
            assert!(!p.allows_target(&path), "{}", path.display());
        }
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_windows_prefixes() {
        let p = ProtectedPaths::new(
            vec![r"C:\Users\z".into()],
            vec![r"C:\Users\z\Documents".into()],
        )
        .unwrap();
        assert!(!p.allows_target(Path::new(r"\\?\C:\Users\z\Documents\a.txt")));
        assert!(!p.allows_root(Path::new(r"\\?\c:\users\z")));
    }

    #[cfg(windows)]
    #[test]
    fn requires_drive_or_unc_on_windows() {
        let p = ProtectedPaths::new(vec![], vec![r"C:\Users\z\Documents".into()]).unwrap();
        for path in [
            r"\Users\z\Documents\a.txt",
            r"\\?\Volume{0b1c2d3e-0000-0000-0000-000000000000}\Users\z\Documents\a.txt",
            r"\\.\C:\Users\z\Documents\a.txt",
            r"C:Users\z\Documents\a.txt",
        ] {
            assert!(!p.allows_target(Path::new(path)), "{path}");
            assert!(!p.allows_root(Path::new(path)), "{path}");
        }
        assert!(ProtectedPaths::new(vec![r"\Users\z".into()], vec![]).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn implicit_root_matches_explicit_root() {
        // `\\?\C:` et `\\srv\share` n'ont pas de composant racine, `C:\` et `\\srv\share\` si.
        let p = ProtectedPaths::new(vec![r"C:\".into(), r"\\srv\share\".into()], vec![]).unwrap();
        for path in [r"\\?\C:", r"\\srv\share", r"\\?\UNC\srv\share"] {
            assert!(!p.allows_target(Path::new(path)), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_unc_prefixes() {
        let p = ProtectedPaths::new(vec![], vec![r"\\srv\share\Documents".into()]).unwrap();
        assert!(!p.allows_target(Path::new(r"\\?\UNC\SRV\share\Documents\a.txt")));
    }

    #[cfg(windows)]
    #[test]
    fn refuses_current_dir_in_verbatim_path() {
        // Après `\\?\`, Path::components garde `.` au lieu de l'ignorer.
        let p = ProtectedPaths::new(vec![], vec![r"C:\Users\z\Documents".into()]).unwrap();
        assert!(!p.allows_target(Path::new(r"\\?\C:\Users\z\.\Documents\a.txt")));
    }

    #[test]
    fn rejects_invalid_protected_entry() {
        let Err(err) = ProtectedPaths::new(vec!["home/z".into()], vec![]) else {
            panic!("une entrée relative doit être refusée");
        };
        assert_eq!(err.to_string(), "chemin protégé invalide : home/z");
    }
}
