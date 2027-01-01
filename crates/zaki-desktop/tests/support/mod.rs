#![allow(dead_code)] // chaque fichier de test n'en utilise qu'une partie

//! La vraie application et sa vraie configuration, sans écran, données dans un dossier
//! temporaire : sinon Tauri en crée un dans le profil de l'utilisateur, même ici.

use serde_json::Value;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{App, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use zaki_application::{Environment, FileSystem};
use zaki_desktop::Desk;
use zaki_infra::StdFileSystem;

#[path = "../../examples/demo/world.rs"]
pub mod world;

pub struct Bench {
    data: tempfile::TempDir,
    app: App<MockRuntime>,
    pub window: WebviewWindow<MockRuntime>,
}

/// Sur des fichiers d'exemple, dans le dossier temporaire du banc.
pub fn open(notice: Option<[&'static str; 2]>) -> Bench {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    open_with(data, Desk(env, StdFileSystem), notice)
}

pub fn open_with<E, F>(
    data: tempfile::TempDir,
    engine: Desk<E, F>,
    notice: Option<[&'static str; 2]>,
) -> Bench
where
    E: Environment + Send + Sync + 'static,
    F: FileSystem + Send + Sync + 'static,
{
    let app = zaki_desktop::build(mock_builder(), engine, zaki_desktop::Notice(notice)).unwrap();
    let window = zaki_desktop::open_window(&app, Some(data.path())).unwrap();
    // La langue du système ne change pas les tests.
    call(&window, "texts", serde_json::json!({ "choice": "fr" })).unwrap();
    Bench { data, app, window }
}

impl Bench {
    /// Appelle une commande comme la page le ferait.
    pub fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, cmd, args)
    }

    /// L'utilisateur ferme la fenêtre : vrai si elle peut se fermer.
    pub fn may_close(&self) -> bool {
        zaki_desktop::may_close(&self.app)
    }

    /// Une fenêtre sans permission.
    pub fn other_window(&self) -> WebviewWindow<MockRuntime> {
        WebviewWindowBuilder::new(&self.app, "other", WebviewUrl::default())
            .data_directory(self.data.path().into())
            .build()
            .unwrap()
    }
}

pub fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    let page = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: page.parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.into(),
    };
    get_ipc_response(window, request).map(|body| body.deserialize().unwrap())
}
