//! L'interface de Zaki Cleaner : une page locale sans pouvoir (ADR 0008).

#![forbid(unsafe_code)]

pub mod words;

use std::path::Path;

use tauri::{App, Builder, Context, Manager, Runtime, WebviewWindow, WebviewWindowBuilder};

/// Ce que la page affiche en permanence : « Démonstration : fichiers d'exemple ».
struct Notice(Option<String>);

#[tauri::command]
fn notice(notice: tauri::State<'_, Notice>) -> Option<String> {
    notice.0.clone()
}

/// Configuration, page et permissions, embarquées à la compilation.
pub fn context<R: Runtime>() -> Context<R> {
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

/// L'application sans sa fenêtre : commandes, état et refus de quitter la page.
pub fn build<R: Runtime>(builder: Builder<R>, notice_text: Option<&str>) -> tauri::Result<App<R>> {
    let stay_on_page = tauri::plugin::Builder::<R>::new("stay-on-page")
        .on_navigation(|_, url| is_page(url))
        .build();
    builder
        .plugin(stay_on_page)
        .manage(Notice(notice_text.map(str::to_owned)))
        .invoke_handler(tauri::generate_handler![notice])
        .build(context())
}

/// La fenêtre configurée. `data` : où WebView2 range ses données ; à défaut, le profil.
pub fn open_window<R: Runtime, M: Manager<R>>(
    app: &M,
    data: Option<&Path>,
) -> tauri::Result<WebviewWindow<R>> {
    let window = &app.config().app.windows[0];
    let mut builder = WebviewWindowBuilder::from_config(app, window)?;
    if let Some(data) = data {
        builder = builder.data_directory(data.into());
    }
    builder.build()
}

/// Ouvre la fenêtre et rend la main à sa fermeture.
pub fn run() -> tauri::Result<()> {
    show(None, None)
}

/// Comme `run`, avec les données de la fenêtre dans `data` et un bandeau permanent.
pub fn run_in(data: &Path, notice: &str) -> tauri::Result<()> {
    show(Some(data), Some(notice))
}

fn show(data: Option<&Path>, notice: Option<&str>) -> tauri::Result<()> {
    let app = build(Builder::default(), notice)?;
    open_window(&app, data)?;
    app.run_return(|_, _| {});
    Ok(())
}
