use std::ffi::{OsStr, OsString};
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

impl ProtectedPaths {
    /// # Panics
    /// Si une entrée est relative ou contient `.` ou `..` : l'ignorer ferait perdre
    /// une protection en silence. L'appelant valide d'abord les chemins venant de
    /// l'environnement (variables, dossier personnel).
    pub fn new(exact: Vec<PathBuf>, subtrees: Vec<PathBuf>) -> Self {
        let keys = |paths: Vec<PathBuf>| -> Vec<Key> {
            paths
                .iter()
                .map(|p| {
                    key(p).unwrap_or_else(|| panic!("chemin protégé invalide : {}", p.display()))
                })
                .collect()
        };
        Self {
            exact: keys(exact),
            subtrees: keys(subtrees),
        }
    }

    /// Une racine est refusée si elle est protégée, sous un sous-arbre protégé,
    /// ou ancêtre d'un chemin protégé. Un chemin relatif ou contenant `..` est refusé.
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
    /// Un chemin relatif ou contenant `..` est refusé.
    pub fn allows_target(&self, target: &Path) -> bool {
        let Some(target) = key(target) else {
            return false;
        };
        let is_protected = self.exact.contains(&target);
        let under_subtree = self.subtrees.iter().any(|s| target.starts_with(s));
        !(is_protected || under_subtree)
    }
}

/// Insensible à la casse sur tous les OS : protéger trop n'est jamais dangereux.
/// `None` pour un chemin sans racine (`has_root`, pour que les tests tournent aussi
/// sous Windows) ou contenant `.` ou `..`.
///
/// Limite : sous Windows, `\Users\z` (racine sans lecteur) n'est comparé à aucune entrée
/// lettrée ; les appelants passent des chemins canonisés, qui ont toujours un lecteur.
fn key(path: &Path) -> Option<Key> {
    if !path.has_root() {
        return None;
    }
    path.components()
        .map(|c| match c {
            // `.` n'est gardé par Path::components qu'après `\\?\`, où Windows ne le résout pas.
            Component::ParentDir | Component::CurDir => None,
            Component::Prefix(p) => Some(prefix_key(p.kind(), c.as_os_str())),
            _ => Some(fold_case(c.as_os_str())),
        })
        .collect()
}

/// `\\?\C:` et `C:` (ou `\\?\UNC\srv\share` et `\\srv\share`) désignent le même volume.
fn prefix_key(kind: Prefix, raw: &OsStr) -> OsString {
    match kind {
        Prefix::Disk(d) | Prefix::VerbatimDisk(d) => {
            format!("{}:", d.to_ascii_lowercase() as char).into()
        }
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            let mut key = OsString::from(r"\\");
            key.push(fold_case(server));
            key.push(r"\");
            key.push(fold_case(share));
            key
        }
        // Limite : `\\?\Volume{…}` et `\\.\` restent distincts de leur forme lettrée ;
        // canonicalize ne les produit pas pour un dossier temporaire.
        Prefix::Verbatim(_) | Prefix::DeviceNS(_) => fold_case(raw),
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
    use std::path::Path;

    fn sut() -> ProtectedPaths {
        ProtectedPaths::new(
            vec!["/".into(), "/home/z".into()],
            vec!["/home/z/Documents".into()],
        )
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
            assert!(!p.allows_root(Path::new(root)), "{root}");
        }
        assert!(p.allows_root(Path::new("/home/z/.cache/tmp")));
    }

    #[test]
    fn ignores_case() {
        assert!(!sut().allows_target(Path::new("/home/z/DOCUMENTS/a.txt")));
        assert!(!sut().allows_root(Path::new("/HOME/Z")));
    }

    #[test]
    fn compares_whole_components() {
        assert!(sut().allows_target(Path::new("/home/z/Documents2/a")));
    }

    #[test]
    fn refuses_relative_and_parent_paths() {
        let p = sut();
        for path in ["home/z/.cache/tmp", "/home/z/.cache/../Documents/a"] {
            assert!(!p.allows_root(Path::new(path)), "{path}");
            assert!(!p.allows_target(Path::new(path)), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_windows_prefixes() {
        let p = ProtectedPaths::new(
            vec![r"C:\Users\z".into()],
            vec![r"C:\Users\z\Documents".into()],
        );
        assert!(!p.allows_target(Path::new(r"\\?\C:\Users\z\Documents\a.txt")));
        assert!(!p.allows_root(Path::new(r"\\?\c:\users\z")));
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_unc_prefixes() {
        let p = ProtectedPaths::new(vec![], vec![r"\\srv\share\Documents".into()]);
        assert!(!p.allows_target(Path::new(r"\\?\UNC\SRV\share\Documents\a.txt")));
    }

    #[cfg(windows)]
    #[test]
    fn refuses_current_dir_in_verbatim_path() {
        // Après `\\?\`, Path::components garde `.` au lieu de l'ignorer.
        let p = ProtectedPaths::new(vec![], vec![r"C:\Users\z\Documents".into()]);
        assert!(!p.allows_target(Path::new(r"\\?\C:\Users\z\.\Documents\a.txt")));
    }

    #[test]
    #[should_panic(expected = "chemin protégé invalide")]
    fn rejects_relative_protected_entry() {
        ProtectedPaths::new(vec!["home/z".into()], vec![]);
    }
}
