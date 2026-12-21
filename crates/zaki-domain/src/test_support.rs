//! Aides partagées par les tests du domaine.

use std::path::PathBuf;

/// Chemin de test absolu : `/home/z` sous Unix, `C:\home\z` sous Windows.
pub fn abs(path: &str) -> PathBuf {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\")).into()
    } else {
        path.into()
    }
}
