#![allow(dead_code)] // chaque fichier de test n'en utilise qu'une partie

//! La vraie application et sa vraie configuration, sans écran, données dans un dossier
//! temporaire : sinon Tauri en crée un dans le profil de l'utilisateur, même ici.

use serde_json::Value;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{App, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub struct Bench {
    data: tempfile::TempDir,
    app: App<MockRuntime>,
    window: WebviewWindow<MockRuntime>,
}

pub fn open(notice: Option<&str>) -> Bench {
    let data = tempfile::tempdir().unwrap();
    let app = zaki_desktop::build(mock_builder(), notice).unwrap();
    let window = zaki_desktop::open_window(&app, Some(data.path())).unwrap();
    Bench { data, app, window }
}

impl Bench {
    /// Appelle une commande comme la page le ferait.
    pub fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        call(&self.window, cmd, args)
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
