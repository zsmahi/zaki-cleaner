//! Emplacement de la quarantaine, contrôlé au début de chaque commande qui la touche.

use std::path::PathBuf;

use zaki_domain::{RootVar, is_within};

use crate::ports::Environment;

/// Quarantaine refusée : code 1, rien n'est fait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineRefused {
    /// Dossier personnel, données de l'utilisateur ou dossier temporaire introuvable.
    Unresolved,
    /// Chemin qu'on ne sait pas comparer de façon sûre (relatif, `..`).
    NotComparable(PathBuf),
    OutsideHome(PathBuf),
    /// Égale à une racine de la liste blanche, dessous, ou ancêtre.
    OverlapsRoot(PathBuf),
    UnderTemp(PathBuf),
    /// Existe mais n'est pas un dossier ordinaire (fichier, lien).
    NotADirectory(PathBuf),
    /// Après création, le chemin réel n'est plus celui qui a été contrôlé.
    Moved(PathBuf),
    /// Unix : n'appartient pas à l'utilisateur.
    OwnedByOther(PathBuf),
    /// Unix : ouvre des droits au groupe ou aux autres.
    OpenToOthers(PathBuf),
    Io(PathBuf, String),
}

/// Chemin de la quarantaine s'il est sûr : sous le dossier personnel (sans
/// l'être), sans recouvrement avec une racine de la liste blanche, hors du
/// dossier temporaire résolu.
pub fn validate_quarantine_dir(env: &impl Environment) -> Result<PathBuf, QuarantineRefused> {
    let quarantine = env.quarantine_dir()?;
    let home = env.home_dir()?;
    // `HOME=/` : « sous le dossier personnel » ne filtrerait plus rien.
    if home.parent().is_none() {
        return Err(QuarantineRefused::Unresolved);
    }
    let not_comparable = || QuarantineRefused::NotComparable(quarantine.clone());
    let under_home = is_within(&quarantine, &home).ok_or_else(not_comparable)?;
    let contains_home = is_within(&home, &quarantine).ok_or_else(not_comparable)?;
    if !under_home || contains_home {
        return Err(QuarantineRefused::OutsideHome(quarantine));
    }
    for var in RootVar::ALL {
        for root in env.allowed_roots(var) {
            let overlaps = is_within(&quarantine, &root).ok_or_else(not_comparable)?
                || is_within(&root, &quarantine).ok_or_else(not_comparable)?;
            if overlaps {
                return Err(QuarantineRefused::OverlapsRoot(root));
            }
        }
        let resolved = env
            .resolve(var)
            .map_err(|_| QuarantineRefused::Unresolved)?;
        if is_within(&quarantine, &resolved).ok_or_else(not_comparable)? {
            return Err(QuarantineRefused::UnderTemp(resolved));
        }
    }
    Ok(quarantine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::time::SystemTime;
    use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths};

    use crate::scan::ScanIssue;

    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', "\\")).into()
        } else {
            path.into()
        }
    }

    struct FakeEnv {
        quarantine: PathBuf,
        home: PathBuf,
        temp: PathBuf,
        allowed: Vec<PathBuf>,
    }

    impl Environment for FakeEnv {
        fn platform(&self) -> Platform {
            Platform::Linux
        }
        fn resolve(&self, _var: RootVar) -> Result<PathBuf, ScanIssue> {
            Ok(self.temp.clone())
        }
        fn allowed_roots(&self, _var: RootVar) -> Vec<PathBuf> {
            self.allowed.clone()
        }
        fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
            ProtectedPaths::new(vec![], vec![])
        }
        fn now(&self) -> SystemTime {
            SystemTime::UNIX_EPOCH
        }
        fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
            Ok(self.quarantine.clone())
        }
        fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
            Ok(self.home.clone())
        }
    }

    fn env(quarantine: &str) -> FakeEnv {
        FakeEnv {
            quarantine: abs(quarantine),
            home: abs("/home/z"),
            temp: abs("/home/z/tmp"),
            allowed: vec![abs("/tmp"), abs("/home/z/tmp")],
        }
    }

    const USUAL: &str = "/home/z/.local/share/zaki-cleaner/quarantine";

    #[test]
    fn usual_quarantine_is_accepted() {
        assert_eq!(validate_quarantine_dir(&env(USUAL)), Ok(abs(USUAL)));
    }

    #[test]
    fn quarantine_under_allowed_root_is_refused() {
        assert_eq!(
            validate_quarantine_dir(&env("/home/z/tmp/q")),
            Err(QuarantineRefused::OverlapsRoot(abs("/home/z/tmp")))
        );
        assert_eq!(
            validate_quarantine_dir(&env("/home/z/tmp")),
            Err(QuarantineRefused::OverlapsRoot(abs("/home/z/tmp")))
        );
    }

    #[test]
    fn quarantine_ancestor_of_root_is_refused() {
        let mut env = env("/home/z/data");
        env.allowed = vec![abs("/home/z/data/tmp")];
        assert_eq!(
            validate_quarantine_dir(&env),
            Err(QuarantineRefused::OverlapsRoot(abs("/home/z/data/tmp")))
        );
    }

    #[test]
    fn quarantine_under_resolved_temp_is_refused() {
        // Dossier temporaire résolu hors de la liste blanche (variable modifiée).
        let mut env = env("/home/z/t/q");
        env.temp = abs("/home/z/t");
        assert_eq!(
            validate_quarantine_dir(&env),
            Err(QuarantineRefused::UnderTemp(abs("/home/z/t")))
        );
    }

    #[test]
    fn quarantine_outside_home_is_refused() {
        for quarantine in ["/srv/q", "/home/z", "/home", "/home/zz/q"] {
            assert_eq!(
                validate_quarantine_dir(&env(quarantine)),
                Err(QuarantineRefused::OutsideHome(abs(quarantine))),
                "{quarantine}"
            );
        }
    }

    #[test]
    fn root_as_home_is_refused() {
        let mut env = env("/q");
        env.home = abs("/");
        assert_eq!(
            validate_quarantine_dir(&env),
            Err(QuarantineRefused::Unresolved)
        );
    }

    #[test]
    fn quarantine_not_comparable_is_refused() {
        let mut relative = env(USUAL);
        relative.quarantine = Path::new("q").to_path_buf();
        assert_eq!(
            validate_quarantine_dir(&relative),
            Err(QuarantineRefused::NotComparable(PathBuf::from("q")))
        );
        let dotdot = env("/home/z/../q");
        assert!(matches!(
            validate_quarantine_dir(&dotdot),
            Err(QuarantineRefused::NotComparable(_))
        ));
    }
}
