//! Racines fixes des caches de développement (plan v0.2.2, section 2).
//!
//! La base vient de Windows, la fin du chemin est écrite ici. Seule la base est
//! canonisée : chaque dossier suivant est vérifié et ne doit pas être un lien. Une
//! variable d'environnement ne donne jamais une racine ; elle peut seulement écarter
//! la règle, quand l'outil range son cache ailleurs.
//!
//! Tout est donné en entrée (bases, variables), pour être éprouvé dans un dossier
//! temporaire sans toucher à l'environnement du test.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use zaki_application::{
    BrowserSkip, CacheFolder, IssueKind, ProfileListProblem, ScanIssue, SkipReason,
};
use zaki_domain::{ProfileName, RootVar, is_within};

use crate::env::canonical_ancestor;
use crate::profiles;

/// `(nom, fin de chemin que l'outil ajoute à sa valeur)`.
type Variable = (&'static str, &'static [&'static str]);

/// Où se trouve un cache, et ce qui le déplace. L'outil lit la première variable
/// définie et non vide ; les suivantes ne comptent alors plus.
struct Cache<'a> {
    base: Option<&'a Path>,
    folders: &'static [&'static str],
    variables: &'static [Variable],
}

#[derive(Clone, Copy)]
enum Base {
    Local,
    Roaming,
}

/// Un emplacement fixe de navigateur : ses profils sont ses dossiers directs, et `caches`
/// les seuls dossiers pris dans chacun.
struct Place {
    base: Base,
    folders: &'static [&'static str],
    caches: &'static [&'static str],
}

const BOTH: &[&str] = &["Cache", "Code Cache"];
const OPERA: &[&str] = &["Opera Software", "Opera Stable"];

/// Emplacements relevés avec les vrais navigateurs (plan v0.4, tâche 3) ; vide pour les
/// autres racines. La liste des profils est dans le dernier.
fn places(var: RootVar) -> &'static [Place] {
    const fn local(folders: &'static [&'static str]) -> Place {
        let base = Base::Local;
        Place {
            base,
            folders,
            caches: BOTH,
        }
    }
    match var {
        RootVar::Chrome => const { &[local(&["Google", "Chrome", "User Data"])] },
        RootVar::Edge => const { &[local(&["Microsoft", "Edge", "User Data"])] },
        RootVar::Brave => const { &[local(&["BraveSoftware", "Brave-Browser", "User Data"])] },
        RootVar::Vivaldi => const { &[local(&["Vivaldi", "User Data"])] },
        RootVar::Opera => &[
            Place {
                base: Base::Local,
                folders: OPERA,
                caches: &["Cache"],
            },
            Place {
                base: Base::Roaming,
                folders: OPERA,
                caches: &["Code Cache"],
            },
        ],
        RootVar::UserTemp
        | RootVar::NpmCache
        | RootVar::NugetHttp
        | RootVar::VscodeVsix
        | RootVar::PipHttp
        | RootVar::HuggingFace
        | RootVar::Whisper => &[],
    }
}

#[derive(Debug, Clone, Default)]
pub struct CacheRoots {
    /// `AppData\Local`.
    pub local: Option<PathBuf>,
    /// `AppData\Roaming`.
    pub roaming: Option<PathBuf>,
    /// Dossier personnel, celui de `.cache`.
    pub profile: Option<PathBuf>,
    /// Variables d'environnement, noms comparés sans la casse comme sous Windows.
    pub variables: Vec<(OsString, OsString)>,
}

impl CacheRoots {
    /// Dossiers donnés par Windows, jamais par une variable ; ailleurs, aucun cache.
    pub fn system() -> Self {
        if !cfg!(windows) {
            return Self::default();
        }
        Self {
            local: dirs::data_local_dir(),
            roaming: dirs::data_dir(),
            profile: dirs::home_dir(),
            variables: std::env::vars_os().collect(),
        }
    }

    /// `Environment::roots` : pour un navigateur, une racine par profil ; sinon, celle que
    /// donne `single`.
    pub fn roots_or_else(
        &self,
        var: RootVar,
        single: impl FnOnce() -> Result<PathBuf, ScanIssue>,
    ) -> Vec<Result<PathBuf, ScanIssue>> {
        if var.is_browser() {
            return self.browser_roots(var);
        }
        vec![single()]
    }

    /// `Environment::accepts` : pour un navigateur, le chemin refait depuis son emplacement
    /// fixe ; sinon, une racine de `allowed`, casse comprise.
    pub fn accepts_or_else(
        &self,
        var: RootVar,
        root: &Path,
        allowed: impl FnOnce() -> Vec<PathBuf>,
    ) -> bool {
        if var.is_browser() {
            return self.accepts(var, root);
        }
        let same = |allowed: &PathBuf| allowed.as_os_str() == root.as_os_str();
        allowed().iter().any(same)
    }

    /// `Environment::reserved` : pour un navigateur, tout son emplacement ; sinon, `allowed`.
    pub fn reserved_or_else(
        &self,
        var: RootVar,
        allowed: impl FnOnce() -> Vec<PathBuf>,
    ) -> Vec<PathBuf> {
        if var.is_browser() {
            return self.reserved(var);
        }
        allowed()
    }

    /// Racines de tous les profils d'un navigateur, d'après sa liste. À n'appeler que s'il est
    /// fermé. Ce qui est laissé est dit à côté : le reste est quand même parcouru.
    pub fn browser_roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        let alone = |path, reason| vec![Err(skipped(path, reason))];
        let mut locations = Vec::new();
        let mut absent = None;
        for (base, place) in self.located_places(var) {
            match fixed_folder(base, place.folders) {
                Ok(location) => locations.push((location, place)),
                Err((path, SkipReason::Absent)) => absent = Some(path),
                Err((path, reason)) => return alone(Some(path), reason),
            }
        }
        // La liste est dans le dernier emplacement : `absent` après lui, elle manque.
        let list_place = places(var).last();
        let Some((location, _)) = locations
            .iter()
            .find(|(_, place)| list_place.is_some_and(|last| std::ptr::eq(last, *place)))
        else {
            return match locations.first() {
                None => alone(absent, SkipReason::Absent),
                Some(_) => alone(
                    absent,
                    SkipReason::Browser(BrowserSkip::ProfileList(ProfileListProblem::Absent)),
                ),
            };
        };
        let listed = match profiles::listed(location) {
            Ok(listed) => listed,
            Err(why) => {
                return alone(
                    Some(location.clone()),
                    SkipReason::Browser(BrowserSkip::ProfileList(why)),
                );
            }
        };
        let mut roots = self.profile_roots(var, &listed.names);
        if listed.elsewhere > 0 {
            let reason = SkipReason::Browser(BrowserSkip::ProfilesElsewhere(listed.elsewhere));
            roots.push(Err(skipped(Some(location.clone()), reason)));
        }
        let mut unlisted = BTreeSet::new();
        for (location, place) in &locations {
            match profiles::unlisted(location, place.caches, &listed.names) {
                Ok(found) => unlisted.extend(found),
                Err(error) => {
                    let reason = SkipReason::Unreadable(error.into());
                    roots.push(Err(skipped(Some(location.clone()), reason)));
                }
            }
        }
        if !unlisted.is_empty() {
            let reason = SkipReason::Browser(BrowserSkip::ProfilesUnlisted(unlisted.len()));
            roots.push(Err(skipped(Some(location.clone()), reason)));
        }
        if roots.is_empty() {
            return alone(Some(location.clone()), SkipReason::Absent);
        }
        roots
    }

    /// Dossiers de cache des profils `names`, chacun vérifié à chaque niveau. Un dossier absent
    /// est tu : un profil peut n'avoir encore aucun cache.
    pub fn profile_roots(
        &self,
        var: RootVar,
        names: &[ProfileName],
    ) -> Vec<Result<PathBuf, ScanIssue>> {
        let mut roots = Vec::new();
        for (base, place) in self.located_places(var) {
            for name in names {
                for cache in place.caches {
                    let mut folders = place.folders.to_vec();
                    folders.extend([name.as_str(), cache]);
                    let root = match fixed_folder(base, &folders) {
                        Err((_, SkipReason::Absent)) => continue,
                        Err((path, reason)) => Err(skipped(Some(path), reason)),
                        Ok(root) => Ok(root),
                    };
                    // Deux casses du même nom, ou un même lien vu pour chaque cache.
                    if !roots.contains(&root) {
                        roots.push(root);
                    }
                }
            }
        }
        roots
    }

    /// Second contrôle : le chemin réel, refait depuis l'emplacement fixe, un seul dossier au
    /// nom permis et un dossier de cache fixe, est exactement `root`, casse comprise.
    pub fn accepts(&self, var: RootVar, root: &Path) -> bool {
        let name = root
            .parent()
            .and_then(|profile| profile.file_name()?.to_str());
        let Some(name) = name.and_then(ProfileName::new) else {
            return false;
        };
        self.profile_roots(var, &[name])
            .iter()
            .flatten()
            .any(|real| real.as_os_str() == root.as_os_str())
    }

    /// Le dossier de cache où est `path`, refait depuis l'emplacement fixe comme dans `accepts`.
    /// Seuls les noms du profil et du cache viennent de `path`, et sont contrôlés.
    pub fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        for (base, place) in self.located_places(var) {
            let Ok(location) = expected(base, place.folders) else {
                continue;
            };
            if is_within(path, &location) != Some(true) {
                continue;
            }
            let depth = location.components().count();
            let mut names = path
                .components()
                .skip(depth)
                .map(|c| c.as_os_str().to_str());
            let (Some(Some(profile)), Some(Some(cache)), Some(_)) =
                (names.next(), names.next(), names.next())
            else {
                continue;
            };
            let Some(profile) = ProfileName::new(profile) else {
                continue;
            };
            let same = |fixed: &&&str| fixed.eq_ignore_ascii_case(cache);
            let Some(cache) = place.caches.iter().find(same) else {
                continue;
            };
            let mut folders = place.folders.to_vec();
            folders.extend([profile.as_str(), cache]);
            // Le dossier tel que `path` l'écrit : le chemin réel doit être exactement lui.
            let written: PathBuf = path.components().take(depth + 2).collect();
            let unusable = match fixed_folder(base, &folders) {
                Ok(real) if real.as_os_str() == written.as_os_str() => None,
                Ok(_) => Some(SkipReason::NotAFolder),
                Err((_, reason)) => Some(reason),
            };
            return Some(CacheFolder {
                path: written,
                unusable,
            });
        }
        None
    }

    /// Emplacements entiers d'un navigateur, installé ou non. Seule la base est lue.
    pub fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        self.located_places(var)
            .filter_map(|(base, place)| expected(base, place.folders).ok())
            .collect()
    }

    fn located_places(&self, var: RootVar) -> impl Iterator<Item = (&Path, &'static Place)> {
        places(var).iter().filter_map(|place| {
            let base = match place.base {
                Base::Local => self.local.as_deref(),
                Base::Roaming => self.roaming.as_deref(),
            };
            Some((base?, place))
        })
    }

    /// Racine du cache sous sa forme réelle, ou la raison d'écarter sa règle.
    pub fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        let Some((cache, base)) = self.located(var) else {
            return Err(skipped(None, SkipReason::Absent));
        };
        let found = fixed_folder(base, cache.folders);
        // Un lien ou un dossier illisible est dit tel quel, où que mène la variable.
        if let Ok(_) | Err((_, SkipReason::Absent)) = &found
            && let Some((variable, target)) = self.moved(&cache, base)
        {
            return Err(skipped(Some(target), SkipReason::Moved { variable }));
        }
        found.map_err(|(path, reason)| skipped(Some(path), reason))
    }

    /// Seule racine acceptée pour ce cache, présent ou non : son dossier par défaut.
    pub fn allowed(&self, var: RootVar) -> Option<PathBuf> {
        let (cache, base) = self.located(var)?;
        fixed_folder(base, cache.folders)
            .or_else(|_| expected(base, cache.folders))
            .ok()
    }

    fn located(&self, var: RootVar) -> Option<(Cache<'_>, &Path)> {
        let cache = self.cache(var)?;
        let base = cache.base?;
        Some((cache, base))
    }

    /// Fins de chemin lues dans les sources des outils (plan, tâche 3).
    fn cache(&self, var: RootVar) -> Option<Cache<'_>> {
        let (local, roaming) = (self.local.as_deref(), self.roaming.as_deref());
        Some(match var {
            RootVar::UserTemp
            | RootVar::Chrome
            | RootVar::Edge
            | RootVar::Brave
            | RootVar::Opera
            | RootVar::Vivaldi => return None,
            RootVar::NpmCache => Cache {
                base: local,
                folders: &["npm-cache", "_cacache"],
                variables: &[
                    ("npm_config_cache", &["_cacache"]),
                    ("LOCALAPPDATA", &["npm-cache", "_cacache"]),
                ],
            },
            RootVar::NugetHttp => Cache {
                base: local,
                folders: &["NuGet", "v3-cache"],
                variables: &[
                    ("NUGET_HTTP_CACHE_PATH", &[]),
                    ("LOCALAPPDATA", &["NuGet", "v3-cache"]),
                ],
            },
            RootVar::VscodeVsix => Cache {
                base: roaming,
                folders: &["Code", "CachedExtensionVSIXs"],
                variables: &[
                    ("VSCODE_PORTABLE", &["user-data", "CachedExtensionVSIXs"]),
                    ("VSCODE_APPDATA", &["Code", "CachedExtensionVSIXs"]),
                    ("APPDATA", &["Code", "CachedExtensionVSIXs"]),
                ],
            },
            // `LOCALAPPDATA` ne compte pas : pip demande le dossier à Windows.
            RootVar::PipHttp => Cache {
                base: local,
                folders: &["pip", "Cache", "http-v2"],
                variables: &[("PIP_CACHE_DIR", &["http-v2"])],
            },
            RootVar::HuggingFace => Cache {
                base: self.profile.as_deref(),
                folders: &[".cache", "huggingface", "hub"],
                variables: &[
                    ("HF_HUB_CACHE", &[]),
                    ("HUGGINGFACE_HUB_CACHE", &[]),
                    ("HF_HOME", &["hub"]),
                    ("XDG_CACHE_HOME", &["huggingface", "hub"]),
                    ("USERPROFILE", &[".cache", "huggingface", "hub"]),
                ],
            },
            RootVar::Whisper => Cache {
                base: self.profile.as_deref(),
                folders: &[".cache", "whisper"],
                variables: &[
                    ("XDG_CACHE_HOME", &["whisper"]),
                    ("USERPROFILE", &[".cache", "whisper"]),
                ],
            },
        })
    }

    /// La variable que l'outil suit et le dossier où elle mène, s'il n'est pas le
    /// dossier par défaut. Une valeur relative ou illisible mène ailleurs.
    fn moved(&self, cache: &Cache<'_>, base: &Path) -> Option<(&'static str, PathBuf)> {
        let (variable, end, value) = cache.variables.iter().find_map(|(name, end)| {
            let (_, value) = self.variables.iter().find(|(key, value)| {
                !value.is_empty() && key.to_str().is_some_and(|k| k.eq_ignore_ascii_case(name))
            })?;
            Some((*name, *end, value))
        })?;
        let mut target = PathBuf::from(value);
        target.extend(end);
        let same = target.is_absolute()
            && match (canonical_ancestor(&target), expected(base, cache.folders)) {
                (Ok(target), Ok(expected)) => same_path(&target, &expected),
                _ => false,
            };
        (!same).then_some((variable, target))
    }
}

fn skipped(path: Option<PathBuf>, reason: SkipReason) -> ScanIssue {
    ScanIssue {
        path,
        kind: IssueKind::Skipped(reason),
    }
}

/// Base réelle suivie de la fin fixe, sans lire cette fin sur le disque.
fn expected(base: &Path, folders: &[&str]) -> io::Result<PathBuf> {
    let mut path = canonical_ancestor(base)?;
    path.extend(folders);
    Ok(path)
}

/// Forme réelle de `base` suivi de `folders`, si chacun est un vrai dossier.
fn fixed_folder(base: &Path, folders: &[&str]) -> Result<PathBuf, (PathBuf, SkipReason)> {
    let unreadable =
        |path: &Path, error: io::Error| (path.into(), SkipReason::Unreadable(error.into()));
    let expected = expected(base, folders).map_err(|error| unreadable(base, error))?;
    let mut path = canonical_ancestor(base).map_err(|error| unreadable(base, error))?;
    for folder in folders {
        path.push(folder);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if is_plain_dir(&metadata) => {}
            Ok(_) => return Err((path, SkipReason::NotAFolder)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err((expected, SkipReason::Absent));
            }
            Err(error) => return Err(unreadable(&path, error)),
        }
    }
    real_folder(path, &expected)
}

/// Casse du disque (`pip\cache`). Un dossier remplacé par un lien depuis sa vérification
/// mène ailleurs que prévu : refusé.
fn real_folder(path: PathBuf, expected: &Path) -> Result<PathBuf, (PathBuf, SkipReason)> {
    match fs::canonicalize(&path) {
        Ok(real) if same_path(&real, expected) => Ok(real),
        Ok(_) => Err((path, SkipReason::NotAFolder)),
        Err(error) => Err((path, SkipReason::Unreadable(error.into()))),
    }
}

/// Égalité de la liste protégée : sans la casse, `\\?\C:` et `C:` confondus.
fn same_path(a: &Path, b: &Path) -> bool {
    is_within(a, b) == Some(true) && is_within(b, a) == Some(true)
}

#[cfg(unix)]
pub(crate) fn is_plain_dir(metadata: &Metadata) -> bool {
    metadata.is_dir()
}

/// Tout point d'analyse est refusé, comme au parcours (`fs`), pas seulement les liens.
#[cfg(windows)]
pub(crate) fn is_plain_dir(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le second contrôle seul, comme si le lien était posé juste après le premier.
    #[test]
    fn folder_replaced_after_its_check_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let (folder, outside) = (base.join("cache"), base.join("Projets"));
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&outside).unwrap();
        assert_eq!(real_folder(folder.clone(), &folder), Ok(folder.clone()));
        fs::remove_dir(&folder).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &folder).unwrap();
        #[cfg(windows)]
        {
            let mut mklink = std::process::Command::new("cmd");
            mklink.args(["/C", "mklink", "/J"]).arg(&folder);
            assert!(mklink.arg(&outside).output().unwrap().status.success());
        }
        assert_eq!(
            real_folder(folder.clone(), &folder),
            Err((folder, SkipReason::NotAFolder))
        );
    }
}
