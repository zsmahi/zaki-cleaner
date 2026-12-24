//! La fenêtre ne s'ouvre pas : ce qu'on en dit (plan v0.3, tâche 12).

use zaki_desktop::cannot_open;

#[test]
fn missing_webview_says_what_to_install() {
    let text = cannot_open(None);
    assert!(text.contains("WebView2") && text.contains("Microsoft"));
    assert!(text.contains("Aucun fichier n'a été touché"));
}

#[test]
fn another_failure_gives_its_reason_made_visible() {
    let text = cannot_open(Some("accès\u{202e} refusé"));
    assert!(text.contains(r"accès\u{202e} refusé"), "{text}");
    assert!(text.contains("Aucun fichier n'a été touché"));
    assert!(!text.contains("installez"));
}
