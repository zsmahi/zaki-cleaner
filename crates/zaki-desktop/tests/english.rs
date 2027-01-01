//! Un parcours entier en anglais : chaque texte que Rust rend à la page.

use serde_json::{Value, json};

mod support;

/// Chaque texte d'une réponse, sauf les noms et dossiers des fichiers.
fn texts(answer: &Value, found: &mut Vec<String>) {
    match answer {
        Value::String(text) => found.push(text.clone()),
        Value::Array(all) => all.iter().for_each(|one| texts(one, found)),
        Value::Object(all) => {
            let named = all.contains_key("folder");
            for (key, value) in all {
                if !(named && matches!(key.as_str(), "name" | "folder")) {
                    texts(value, found);
                }
            }
        }
        _ => {}
    }
}

#[test]
fn a_whole_visit_is_in_english() {
    let bench = support::open(None);
    let mut said = Vec::new();
    let mut call = |command: &str, args: Value| {
        let answer = bench.call(command, args).unwrap();
        texts(&answer, &mut said);
        answer
    };
    call("texts", json!({ "choice": "en" }));
    call("home", json!({}));
    let exam = call("analyse", json!({}));
    assert_eq!(exam["state"], "exam", "{exam}");
    let rules = json!({ "rules": ["temp.user"] });
    call("total", rules.clone());
    let plan = call("freeze", rules);
    call("files", json!({ "plan": plan["id"], "from": 0 }));
    let report = call("set_aside", json!({ "id": plan["id"] }));
    let title = report["title"].as_str().unwrap();
    assert!(title.ends_with("files set aside"), "{title}");
    let home = call("home", json!({}));
    let id = home["aside"]["rows"][0]["id"].clone();
    call("files", json!({ "execution": id, "from": 0 }));
    let shown = call("prepare_deletion", json!({ "id": id }));
    assert_eq!(shown["state"], "deletion", "{shown}");
    call("abandon", json!({ "id": shown["id"] }));
    let report = call("restore", json!({ "id": id }));
    let title = report["title"].as_str().unwrap();
    assert!(title.ends_with("files put back"), "{title}");
    call("history", json!({}));
    // Un refus : cette liste n'est plus celle montrée.
    let late = call("set_aside", json!({ "id": plan["id"] }));
    let message = "This list is no longer the one you were shown. No file was touched.";
    assert_eq!(late["message"], message);
    // Toute suppression abandonnée ou inconnue est refusée, en anglais aussi.
    let late = call("delete", json!({ "id": shown["id"] }));
    assert_eq!(late["state"], "refused", "{late}");

    assert!(said.len() > 100, "{}", said.len());
    for text in said {
        let french = [" fichier", " le ", " la ", " les ", " de ", " est ", "«"];
        let accented = text.chars().any(|c| c.is_alphabetic() && !c.is_ascii());
        let left = french.iter().any(|word| text.contains(word));
        assert!(!accented && !left, "{text}");
    }
}
