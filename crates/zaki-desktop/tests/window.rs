//! La fenêtre ne s'ouvre pas : ce qu'on en dit (plan v0.3, tâche 12).

use zaki_desktop::cannot_open;

#[test]
fn missing_webview_says_what_to_install() {
    let text = cannot_open(zaki_application::Lang::Fr, None);
    assert!(text.contains("WebView2") && text.contains("Microsoft"));
    assert!(text.contains("Aucun fichier n'a été touché"));
}

#[test]
fn another_failure_gives_its_reason_made_visible() {
    let text = cannot_open(zaki_application::Lang::Fr, Some("accès\u{202e} refusé"));
    assert!(text.contains(r"accès\u{202e} refusé"), "{text}");
    assert!(text.contains("Aucun fichier n'a été touché"));
    assert!(!text.contains("installez"));
}

#[test]
fn it_is_said_in_english_too() {
    for reason in [None, Some("x")] {
        let text = cannot_open(zaki_application::Lang::En, reason);
        assert!(text.contains("No file was touched"), "{text}");
        assert!(
            !text.contains("fichier") && !text.contains("fenêtre"),
            "{text}"
        );
    }
}
