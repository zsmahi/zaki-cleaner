//! La page n'a aucun pouvoir : ni commande de Tauri, ni adresse extérieure (ADR 0008).

use std::fs;
use std::path::Path;

use serde_json::json;

mod support;

/// Les commandes propres à Tauri, une par famille, demandées depuis la vraie fenêtre
/// configurée : toutes refusées par les permissions.
#[test]
fn page_cannot_call_tauri_commands() {
    let bench = support::open(None);
    for cmd in [
        "plugin:app|version",
        "plugin:event|listen",
        "plugin:event|emit",
        "plugin:image|new",
        "plugin:menu|new",
        "plugin:path|resolve_directory",
        "plugin:resources|close",
        "plugin:tray|new",
        "plugin:webview|create_webview_window",
        "plugin:window|close",
        "plugin:window|title",
    ] {
        let refused = bench.call(cmd, json!({})).expect_err(cmd);
        assert!(
            refused.to_string().contains("not allowed"),
            "{cmd} : {refused}"
        );
    }
}

/// Nos commandes sont déclarées à Tauri : hors de la fenêtre qui en a la permission, elles
/// sont refusées. Sans déclaration, elles seraient ouvertes à toute page locale.
#[test]
fn our_commands_need_a_permission() {
    let bench = support::open(None);
    assert_eq!(
        bench.call("texts", json!({})).unwrap()["notice"],
        json!(null)
    );
    let other = bench.other_window();
    for cmd in [
        "texts",
        "home",
        "history",
        "problem",
        "analyse",
        "progress",
        "stop",
        "total",
        "files",
        "freeze",
        "abandon",
        "set_aside",
        "moved",
        "restore",
        "prepare_deletion",
        "delete",
    ] {
        let refused = support::call(&other, cmd, json!({})).unwrap_err();
        assert!(
            refused.to_string().contains("not allowed"),
            "{cmd} : {refused}"
        );
    }
}

#[test]
fn page_is_told_that_it_is_a_demonstration() {
    let bench = support::open(Some(["Démonstration", "Demonstration"]));
    for (choice, notice) in [("fr", "Démonstration"), ("en", "Demonstration")] {
        let page = bench.call("texts", json!({ "choice": choice })).unwrap();
        assert_eq!(
            (&page["lang"], &page["notice"]),
            (&json!(choice), &json!(notice))
        );
    }
    // Une valeur inconnue ne change rien.
    let page = bench.call("texts", json!({ "choice": "de" })).unwrap();
    assert_eq!(page["lang"], "en");
}

/// Aucune permission de Tauri n'est accordée, même parmi celles que le test précédent n'essaie pas.
#[test]
fn no_tauri_permission_is_granted() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let mut read = 0;
    for entry in fs::read_dir(file).unwrap() {
        let text = fs::read_to_string(entry.unwrap().path()).unwrap();
        let capability: serde_json::Value = serde_json::from_str(&text).unwrap();
        for permission in capability["permissions"].as_array().unwrap() {
            // Une permission d'une extension ou de Tauri porte un préfixe ; les nôtres, non.
            assert!(!permission.as_str().unwrap().contains(':'), "{permission}");
        }
        read += 1;
    }
    assert_eq!(read, 1);
}

/// Aucune adresse écrite dans les fichiers de la page, même sans protocole (`//exemple.fr`).
#[test]
fn page_has_no_external_address() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut read = 0;
    for entry in fs::read_dir(ui).unwrap() {
        let path = entry.unwrap().path();
        // `read_to_string` échoue sur un sous-dossier : aucun fichier n'est oublié.
        let text = fs::read_to_string(&path).unwrap();
        for (number, line) in text.lines().enumerate() {
            let address = ["://", "\"//", "'//", "`//", "=//", "url("]
                .iter()
                .any(|mark| line.contains(mark));
            assert!(!address, "{}:{} : {line}", path.display(), number + 1);
        }
        read += 1;
    }
    assert!(read >= 2, "page introuvable");
}

/// La politique de contenu entière : une directive retirée rouvrirait une porte, car
/// `base-uri` et `form-action` ne suivent pas `default-src`.
#[test]
fn content_policy_allows_only_the_page_and_rust() {
    let context = zaki_desktop::context::<tauri::test::MockRuntime>();
    let policy = context.config().app.security.csp.clone().unwrap();
    assert_eq!(
        policy.to_string(),
        "default-src 'none'; script-src 'self'; style-src 'self'; \
         connect-src ipc: http://ipc.localhost; base-uri 'none'; form-action 'none'"
    );
}

/// La politique de contenu ne couvre pas la navigation : la fenêtre ne quitte jamais la page.
#[test]
fn window_never_leaves_the_page() {
    let page = if cfg!(windows) {
        "http://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    let allowed = |url: &str| zaki_desktop::is_page(&url.parse().unwrap());
    assert!(allowed(page));
    assert!(allowed(&format!("{page}index.html#suite")));
    for url in [
        "https://example.com/?donnees",
        "http://tauri.localhost.example.com/",
        "http://tauri.localhost@example.com/",
        "http://tauri.localhost:8080/",
        "https://tauri.localhost/",
        "file:///C:/Windows/win.ini",
        "data:text/html,x",
        "javascript:alert(1)",
        "about:blank",
    ] {
        assert!(!allowed(url), "{url}");
    }
}
