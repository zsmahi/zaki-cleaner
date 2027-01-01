//! Emplacement de la quarantaine, contrôlé au début de chaque commande qui la touche.

use std::path::PathBuf;

use zaki_domain::{Detail, RootVar, is_within};

use crate::ports::Environment;
use crate::scan::IssueKind;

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
    Io(PathBuf, Detail),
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
        for root in env.reserved(var) {
            let overlaps = is_within(&quarantine, &root).ok_or_else(not_comparable)?
                || is_within(&root, &quarantine).ok_or_else(not_comparable)?;
            if overlaps {
                return Err(QuarantineRefused::OverlapsRoot(root));
            }
        }
        let resolved = match env.resolve(var) {
            Ok(resolved) => resolved,
            // Cache absent, déplacé ou illisible : son dossier attendu, s'il est connu,
            // vient d'être comparé. Une exécution ne dépend pas des outils installés.
            Err(issue) if matches!(issue.kind, IssueKind::Skipped(_)) => continue,
            Err(_) => return Err(QuarantineRefused::Unresolved),
        };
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

    use crate::scan::{ScanIssue, SkipReason};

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
        temp_missing: bool,
        /// Dossier attendu d'un cache absent.
        absent_cache: Option<PathBuf>,
    }

    impl crate::Processes for FakeEnv {
        fn names(&self) -> std::io::Result<Vec<String>> {
            Ok(Vec::new())
        }
    }

    impl Environment for FakeEnv {
        fn platform(&self) -> Platform {
            Platform::Linux
        }
        fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
            let refused = |kind| Err(ScanIssue { path: None, kind });
            match var {
                RootVar::UserTemp if self.temp_missing => refused(IssueKind::UnresolvedRoot),
                RootVar::UserTemp => Ok(self.temp.clone()),
                _ => refused(IssueKind::Skipped(SkipReason::Absent)),
            }
        }
        fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
            match var {
                RootVar::UserTemp => self.allowed.clone(),
                _ => self.absent_cache.clone().into_iter().collect(),
            }
        }
        fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
            self.allowed_roots(var)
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
            temp_missing: false,
            absent_cache: None,
        }
    }

    const USUAL: &str = "/home/z/.local/share/zaki-cleaner/quarantine";

    #[test]
    fn usual_quarantine_is_accepted() {
        assert_eq!(validate_quarantine_dir(&env(USUAL)), Ok(abs(USUAL)));
    }

    #[test]
    fn missing_temp_still_refuses_everything() {
        let mut env = env(USUAL);
        env.temp_missing = true;
        assert_eq!(
            validate_quarantine_dir(&env),
            Err(QuarantineRefused::Unresolved)
        );
    }

    /// Le cache n'existe pas encore : son chemin attendu compte quand même.
    #[test]
    fn quarantine_overlapping_absent_cache_is_refused() {
        for cache in ["/home/z/.local/share", USUAL, &format!("{USUAL}/x")] {
            let mut env = env(USUAL);
            env.absent_cache = Some(abs(cache));
            assert_eq!(
                validate_quarantine_dir(&env),
                Err(QuarantineRefused::OverlapsRoot(abs(cache)))
            );
        }
        let mut elsewhere = env(USUAL);
        elsewhere.absent_cache = Some(abs("/home/z/npm-cache/_cacache"));
        assert_eq!(validate_quarantine_dir(&elsewhere), Ok(abs(USUAL)));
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
