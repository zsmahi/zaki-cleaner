//! L'espace du disque, lu au système.

use zaki_infra::disk_space;

#[test]
fn reads_the_disk_of_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let space = disk_space(&dir.path().canonicalize().unwrap()).unwrap();
    assert!(space.free <= space.total, "{space:?}");
    // Aucun disque où ces tests se compilent ne fait moins d'un gigaoctet.
    assert!(space.total > 1 << 30, "{space:?}");
}

/// Un dossier absent est une erreur, jamais un chiffre.
#[test]
fn missing_folder_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    assert!(disk_space(&dir.path().join("absent")).is_err());
}
