//! Liste des profils d'un navigateur, dans son fichier `Local State` : une entrée non fiable.
//!
//! Seules les clés de `profile.info_cache` en sortent : ce sont des noms de dossiers. Le reste
//! du fichier (noms des profils et des comptes) est abandonné ici, jamais cité dans une erreur.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::Path;

use serde_json::Value;
use zaki_application::ProfileListProblem;
use zaki_domain::ProfileName;

use crate::cache_roots::is_plain_dir;
use crate::store::is_link;

/// Bien plus que les vraies listes, qui font moins d'un mégaoctet.
const MAX_SIZE: u64 = 16 * 1024 * 1024;
/// Bien plus que de vrais profils : une liste falsifiée ne doit pas faire durer l'analyse.
const MAX_PROFILES: usize = 1000;
/// Profils internes du navigateur, jamais dans sa liste.
const INTERNAL: [&str; 2] = ["Guest Profile", "System Profile"];

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Listed {
    pub names: Vec<ProfileName>,
    /// Noms qui ne désignent pas un dossier direct : comptés, jamais montrés.
    pub elsewhere: usize,
}

/// Les profils listés dans `location`, ou ce qui ne va pas.
pub(crate) fn listed(location: &Path) -> Result<Listed, ProfileListProblem> {
    let path = location.join("Local State");
    let failed = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => ProfileListProblem::Absent,
        _ => ProfileListProblem::Unreadable(error.into()),
    };
    let metadata = fs::symlink_metadata(&path).map_err(failed)?;
    if !metadata.is_file() || is_link(&metadata) {
        return Err(ProfileListProblem::Replaced);
    }
    let mut content = Vec::new();
    // Bornée à la lecture : le fichier peut grandir après son contrôle.
    fs::File::open(&path)
        .and_then(|file| file.take(MAX_SIZE + 1).read_to_end(&mut content))
        .map_err(failed)?;
    if content.len() as u64 > MAX_SIZE {
        return Err(ProfileListProblem::TooBig);
    }
    if content.is_empty() {
        return Err(ProfileListProblem::Empty);
    }
    // Le message de `serde_json` n'est pas repris : il pourrait citer le contenu.
    let unknown = || ProfileListProblem::UnknownFormat;
    let state: Value = serde_json::from_slice(&content).map_err(|_| unknown())?;
    let cache = state.pointer("/profile/info_cache");
    let cache = cache.and_then(Value::as_object).ok_or_else(unknown)?;
    if cache.len() > MAX_PROFILES {
        return Err(ProfileListProblem::TooLong);
    }
    let mut listed = Listed::default();
    for name in cache.keys() {
        match ProfileName::new(name) {
            Some(name) => listed.names.push(name),
            None => listed.elsewhere += 1,
        }
    }
    Ok(listed)
}

/// Dossiers directs de `location` qui ont un des `caches` sans être dans `names`, en minuscules.
/// Un lien n'est pas suivi : on ne sait pas s'il mène à un cache, donc il compte. Un dossier
/// illisible compte aussi.
pub(crate) fn unlisted(
    location: &Path,
    caches: &[&str],
    names: &[ProfileName],
) -> io::Result<BTreeSet<String>> {
    let known: BTreeSet<String> = names
        .iter()
        .map(ProfileName::as_str)
        .chain(INTERNAL)
        .map(str::to_lowercase)
        .collect();
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(location)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let folder = entry.path();
        if !known.contains(&name)
            && match kind(&folder) {
                Kind::Folder => caches
                    .iter()
                    .any(|cache| !matches!(kind(&folder.join(cache)), Kind::Other)),
                Kind::Doubtful => true,
                Kind::Other => false,
            }
        {
            found.insert(name);
        }
    }
    Ok(found)
}

enum Kind {
    Folder,
    /// Lien, jonction ou élément illisible.
    Doubtful,
    /// Fichier, ou rien.
    Other,
}

fn kind(path: &Path) -> Kind {
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_plain_dir(&metadata) => Kind::Folder,
        Ok(metadata) if is_link(&metadata) => Kind::Doubtful,
        Ok(_) => Kind::Other,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Kind::Other,
        Err(_) => Kind::Doubtful,
    }
}
