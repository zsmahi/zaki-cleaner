fn main() {
    // Avec cette déclaration, une commande doit aussi figurer dans les permissions de la
    // page (`capabilities/main.json`). Sans elle, toutes lui seraient ouvertes.
    let manifest = tauri_build::AppManifest::new().commands(&[
        "texts",
        "home",
        "history",
        "analyse",
        "progress",
        "stop",
        "total",
        "files",
        "freeze",
        "abandon",
        "set_aside",
        "moved",
        "problem",
        "restore",
        "prepare_deletion",
        "delete",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("configuration de Tauri");
}
