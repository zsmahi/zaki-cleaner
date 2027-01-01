//! Démonstration : la vraie fenêtre et le vrai moteur, sur des fichiers d'exemple créés
//! dans un dossier temporaire, retiré à la fermeture. Aucun autre dossier n'est analysé.
//! Sous macOS, les données de la page elle-même vont dans le profil : Tauri n'y offre pas
//! le choix du dossier.
//!
//! `cargo run -p zaki-desktop --example demo`
//!
//! Avec de faux navigateurs, sous Windows ; `-- sans-navigateurs` les retire, pour l'essai
//! d'affichage de la CI.

mod world;

use std::time::Duration;

use zaki_desktop::Desk;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::Builder::new().prefix("zaki-demo-").tempdir()?;
    let mut env = world::create(dir.path(), 1024 * 1024)?;
    if std::env::args().nth(1).as_deref() != Some("sans-navigateurs") {
        world::add_browsers(&mut env, 1024 * 1024)?;
    }
    println!("Fichiers d'exemple : {}", dir.path().display());
    // Ralentie exprès : 20 ms par fichier, le temps de voir l'avancement et « Arrêter ».
    env.pause = Duration::from_millis(20);
    let engine = Desk(env, world::SlowFileSystem(Duration::from_millis(20)));
    zaki_desktop::run_in(
        engine,
        &dir.path().join("WebView"),
        [
            "Démonstration : fichiers d'exemple, vrai espace libre du disque",
            "Demonstration: sample files, real free space of the disk",
        ],
    )?;
    // WebView2 finit de se fermer après la fenêtre et tient encore ses fichiers.
    for _ in 0..20 {
        if std::fs::remove_dir_all(dir.path()).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    println!("Dossier à retirer à la main : {}", dir.keep().display());
    Ok(())
}
