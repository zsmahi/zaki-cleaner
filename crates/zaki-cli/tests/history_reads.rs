//! Garde des sources (ADR 0011) : l'historique n'est lu que pour son écran. Rien de ce qui remet,
//! supprime ou réconcilie ne le voit.

use std::collections::BTreeMap;
use std::fs;

#[path = "support/source.rs"]
mod source;
use source::{code_and_strings, production_code, sources, workspace};

/// Où chaque nom peut apparaître, hors des tests.
const ALLOWED: [(&str, &[&str]); 5] = [
    (
        "past_notes",
        &[
            "zaki-application/src/history.rs",
            "zaki-application/src/ports.rs",
            "zaki-infra/src/quarantine.rs",
        ],
    ),
    ("history_file::read", &["zaki-infra/src/quarantine.rs"]),
    ("HISTORY", &["zaki-infra/src/history_file.rs"]),
    (
        "survey",
        &[
            "zaki-application/src/command.rs",
            "zaki-application/src/history.rs",
        ],
    ),
    // Le cas d'usage : appelé par la fenêtre seulement. Il est aussi générique, donc pas
    // suivi d'une parenthèse là où il est écrit.
    (
        "history(",
        &["zaki-desktop/src/desk.rs", "zaki-desktop/src/session.rs"],
    ),
];

#[test]
fn history_is_read_by_its_screen_only() {
    let crates = workspace().join("crates");
    let mut named = Vec::new();
    let mut found: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for file in sources() {
        if file.ends_with("tests.rs") {
            continue;
        }
        let source = fs::read_to_string(&file).unwrap();
        let (code, strings) = code_and_strings(&source);
        let code = production_code(&code, &mut BTreeMap::new());
        let name = file.strip_prefix(&crates).unwrap();
        let name = name.to_str().unwrap().replace('\\', "/");
        // Ouvrir le fichier par son nom serait une autre façon de le lire.
        if strings.iter().any(|(_, text)| *text == "\"history\"") {
            named.push(name.clone());
        }
        for (word, _) in ALLOWED {
            // « history( » seul : ni « note_history( », ni « add_history( ».
            let whole = |(at, _): (usize, &str)| {
                !code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_')
            };
            if code.match_indices(word).any(whole) {
                found.entry(word).or_default().push(name.clone());
            }
        }
    }
    // `build.rs` : la commande de la page.
    let expected = ["zaki-desktop/build.rs", "zaki-infra/src/history_file.rs"];
    assert_eq!(named, expected);
    for (word, allowed) in ALLOWED {
        assert_eq!(found[word], allowed, "{word}");
    }
}
