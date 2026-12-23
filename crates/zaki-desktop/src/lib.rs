//! L'interface de Zaki Cleaner : une page locale sans pouvoir (ADR 0008).

#![forbid(unsafe_code)]

/// Configuration, page et permissions, embarquées à la compilation.
pub fn context<R: tauri::Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

/// Vrai si l'adresse est celle de la page embarquée : la seule que la fenêtre affiche.
pub fn is_page(url: &tauri::Url) -> bool {
    let page = if cfg!(windows) {
        "http://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    url.as_str().starts_with(page)
}

/// Ouvre la fenêtre et rend la main à sa fermeture.
pub fn run() -> tauri::Result<()> {
    let stay_on_page = tauri::plugin::Builder::<_>::new("stay-on-page")
        .on_navigation(|_, url| is_page(url))
        .build();
    tauri::Builder::default()
        .plugin(stay_on_page)
        .run(context())
}
