//! Index d'un cache de navigateur : ce qui part en premier et revient en dernier (ADR 0010).
//!
//! Emplacements relevés avec les vrais navigateurs (plan v0.4, tâche 3) : `Cache_Data\index`
//! sous `Cache` ; `js\index` et `wasm\index` sous `Code Cache`, chacun avec
//! `index-dir\the-real-index`.

use std::collections::BTreeSet;
use std::path::Path;

const INDEX: &str = "index";
const INDEX_DIR: &str = "index-dir";
/// Dossier de `Cache` qui n'a pas d'index.
const WITHOUT_INDEX: &str = "no_vary_search";

/// `file` est-il un index du dossier de cache `folder`, dont il vient ?
pub fn is_cache_index(folder: &Path, file: &Path) -> bool {
    let names = inside(folder, file);
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    matches!(
        names[..],
        [INDEX] | [_, INDEX] | [INDEX_DIR, "the-real-index"] | [_, INDEX_DIR, "the-real-index"]
    )
}

/// Vrai si une partie du dossier de cache a des fichiers sans son index : un format que Zaki ne
/// connaît pas, ou un cache déjà pris en partie. Le doute vaut « sans index ».
pub fn lacks_cache_index<'a>(folder: &Path, files: impl IntoIterator<Item = &'a Path>) -> bool {
    let (mut filled, mut indexed) = (BTreeSet::new(), BTreeSet::new());
    for file in files {
        let mut names = inside(folder, file);
        // Les fichiers directs du dossier forment une partie à eux seuls.
        let part = match names.len() {
            0 | 1 => String::new(),
            _ if names[0] == INDEX_DIR => String::new(),
            _ => names.remove(0),
        };
        if part == WITHOUT_INDEX {
            continue;
        }
        if names == [INDEX] {
            indexed.insert(part.clone());
        }
        filled.insert(part);
    }
    filled != indexed
}

/// Noms de `file` sous `folder`, en minuscules comme Windows les compare.
fn inside(folder: &Path, file: &Path) -> Vec<String> {
    file.components()
        .skip(folder.components().count())
        .map(|name| name.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::abs;
    use std::path::PathBuf;

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .map(|name| abs(&format!("/c/{name}")))
            .collect()
    }

    #[test]
    fn known_indexes_and_nothing_else() {
        for name in [
            "Cache_Data/index",
            "js/index",
            "wasm/index-dir/the-real-index",
            "JS/INDEX",
            "index",
            "index-dir/the-real-index",
        ] {
            assert!(is_cache_index(&abs("/c"), &files(&[name])[0]), "{name}");
        }
        for name in [
            "Cache_Data/data_0",
            "Cache_Data/index.txt",
            "js/a/index",
            "js/the-real-index",
            "js/index-dir/temp-index",
        ] {
            assert!(!is_cache_index(&abs("/c"), &files(&[name])[0]), "{name}");
        }
    }

    #[test]
    fn every_filled_part_needs_its_index() {
        let lacks = |names: &[&str]| {
            let files = files(names);
            lacks_cache_index(&abs("/c"), files.iter().map(PathBuf::as_path))
        };
        for whole in [
            &[][..],
            &["Cache_Data/index", "Cache_Data/data_0", "No_Vary_Search/x"],
            &["js/index", "js/a_0", "js/index-dir/the-real-index"],
            &["index", "a_0", "index-dir/the-real-index"],
        ] {
            assert!(!lacks(whole), "{whole:?}");
        }
        for partial in [
            &["Cache_Data/data_0"][..],
            &["js/index", "js/a_0", "wasm/b_0"],
            &["js/a_0", "js/index-dir/the-real-index"],
            &["Cache_Data/index", "inconnu.db"],
            &["Cache_Data/index", "Nouveau/x"],
        ] {
            assert!(lacks(partial), "{partial:?}");
        }
    }
}
