//! L'interface de Zaki Cleaner : une page locale sans pouvoir (ADR 0008).

#![forbid(unsafe_code)]

mod aside;
mod deletion;
mod desk;
mod files;
mod report;
mod session;
pub mod words;

pub use desk::Desk;
use desk::Engine;
use session::Session;

use std::path::Path;

use tauri::{
    App, Builder, Context, Manager, RunEvent, Runtime, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use zaki_application::text::visible;
use zaki_infra::{StdFileSystem, SystemEnvironment, show_error};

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

/// La fermeture demandée : fausse au milieu d'une opération, que la page annonce alors.
/// Vraie, plus aucune opération ne commence.
pub fn may_close<R: Runtime>(app: &impl Manager<R>) -> bool {
    app.state::<Session>().may_close()
}

/// L'application sans sa fenêtre : commandes, état et refus de quitter la page.
pub fn build<R: Runtime>(
    builder: Builder<R>,
    engine: impl Engine + 'static,
    notice_text: Option<&str>,
) -> tauri::Result<App<R>> {
    let stay_on_page = tauri::plugin::Builder::<R>::new("stay-on-page")
        .on_navigation(|_, url| is_page(url))
        .build();
    builder
        // Sous macOS, « Quitter » du menu fourni par Tauri arrête tout sans rien demander.
        // Celui du Dock reste à traiter avant la publication sur macOS (v1.3).
        .enable_macos_default_menu(false)
        .plugin(stay_on_page)
        .manage(Notice(notice_text.map(str::to_owned)))
        .manage(Session::new(engine))
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && !may_close(window)
            {
                api.prevent_close();
            }
        })
        .invoke_handler(tauri::generate_handler![
            notice,
            session::home,
            session::analyse,
            session::progress,
            session::stop,
            session::total,
            session::files,
            session::freeze,
            session::abandon,
            session::set_aside,
            session::moved,
            session::restore,
            session::prepare_deletion,
            session::delete
        ])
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
    show(Desk(SystemEnvironment::new(), StdFileSystem), None, None)
}

/// Comme `run`, sur `engine`, avec les données de la fenêtre dans `data` et un bandeau
/// permanent.
pub fn run_in(engine: impl Engine + 'static, data: &Path, notice: &str) -> tauri::Result<()> {
    show(engine, Some(data), Some(notice))
}

/// Pourquoi la fenêtre ne s'ouvre pas, et que faire. `None` : WebView2 est absent.
pub fn cannot_open(reason: Option<&str>) -> String {
    let why = match reason {
        None => "Il manque WebView2, un composant de Windows dont Zaki Cleaner a besoin pour \
                 s'afficher.\n\nSur le site de Microsoft, cherchez « WebView2 Runtime », \
                 installez-le, puis rouvrez Zaki Cleaner."
            .to_owned(),
        Some(reason) => format!(
            "La fenêtre n'a pas pu s'ouvrir.\n\nRedémarrez l'ordinateur, puis réessayez.\n\n\
             Détail : {}",
            visible(reason)
        ),
    };
    format!("{why}\n\nAucun fichier n'a été touché.")
}

/// Sans fenêtre, un double-clic resterait sans effet : le système affiche pourquoi.
fn show(
    engine: impl Engine + 'static,
    data: Option<&Path>,
    notice: Option<&str>,
) -> tauri::Result<()> {
    // Vérifié d'abord : Tauri afficherait son propre message, en anglais.
    let missing = cfg!(windows) && tauri::webview_version().is_err();
    let opened = if missing {
        Err(std::io::Error::other("WebView2 absent").into())
    } else {
        open(engine, data, notice)
    };
    if let Err(error) = &opened {
        let reason = error.to_string();
        show_error("Zaki Cleaner", &cannot_open((!missing).then_some(&reason)));
    }
    opened
}

fn open(
    engine: impl Engine + 'static,
    data: Option<&Path>,
    notice: Option<&str>,
) -> tauri::Result<()> {
    let app = build(Builder::default(), engine, notice)?;
    open_window(&app, data)?;
    // Une sortie demandée autrement que par la fenêtre.
    app.run_return(|app, event| {
        if let RunEvent::ExitRequested { api, .. } = event
            && !may_close(app)
        {
            api.prevent_exit();
        }
    });
    Ok(())
}
