//! Propriétés de `zaki.exe` sous Windows : éditeur, nom et version. Celles de la fenêtre
//! viennent de `tauri.conf.json`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        tauri_winres::WindowsResource::new()
            .set("CompanyName", "Zakaria Smahi")
            .set("ProductName", "Zaki Cleaner")
            .set("FileDescription", "Zaki Cleaner, ligne de commande")
            .compile()
            .expect("propriétés de zaki.exe");
    }
}
