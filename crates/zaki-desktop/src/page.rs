//! Les textes écrits par la page. Elle n'en contient aucun : elle demande ceux d'une langue, et y
//! met elle-même ses nombres et ses noms (`{files}`).

use serde_json::{Map, Value, json};
use tauri::State;
use zaki_application::{Lang, same_values};

use crate::Notice;
use crate::session::Session;

/// Comme `tr!` : une traduction absente, ou une valeur montrée dans une seule langue, ne compile
/// pas.
macro_rules! texts {
    ($($key:literal: $fr:literal, $en:literal;)*) => {
        const TEXTS: &[(&str, [&str; 2])] = &[$(($key, {
            assert!(same_values($fr, $en), "une valeur manque dans une des deux langues");
            [$fr, $en]
        })),*];
    };
}

texts! {
    "nav": "Navigation", "Navigation";
    "cleaning": "Nettoyage", "Cleanup";
    "aside": "Mis de côté", "Set aside";
    "analyse": "Analyser", "Scan";
    "home.note": "L’analyse ne déplace et ne supprime rien.", "The scan does not move or delete anything.";
    "home.unread": "Les fichiers déjà mis de côté n’ont pas pu être lus.", "The files already set aside could not be read.";
    "home.capacity": "libres sur {total}", "free of {total}";
    "home.unknown": "Espace libre inconnu", "Free space unknown";
    "attention": "Un problème touche des fichiers déjà mis de côté.", "A problem affects files already set aside.";
    "working.title": "Analyse en cours…", "Scanning…";
    "working.stop": "Arrêter", "Stop";
    "working.note": "Aucun fichier n’est déplacé pendant l’analyse.", "No file is moved during the scan.";
    "refused.scan": "L’analyse n’a pas abouti", "The scan did not succeed";
    "refused.cut": "L’analyse s’est interrompue.", "The scan was interrupted.";
    "refused.list": "La liste n’a pas pu être préparée. Aucun fichier n’a été touché.", "The list could not be prepared. No file was touched.";
    "refused.aside": "Rien n’a été mis de côté", "Nothing was set aside";
    "refused.retry": "Recommencer", "Start again";
    "exam.title": "Vous pouvez mettre de côté", "You can set aside";
    "exam.none": "Rien à nettoyer pour l’instant.", "Nothing to clean up for now.";
    "exam.total": "\u{a0}à mettre de côté", "\u{a0}to set aside";
    "exam.least": "au minimum", "or more";
    "exam.go": "Continuer", "Continue";
    "exam.note": "La place sera libérée à la suppression. Rien n’est supprimé à cette étape.", "The space will be freed when the files are deleted. Nothing is deleted at this step.";
    "exam.again": "Analyser à nouveau", "Scan again";
    "exam.more": "Et {count} de plus.", "And {count} more.";
    "on_disk": "de place sur le disque", "of disk space";
    "at_least": "{size} au moins", "at least {size}";
    "see.one": "Voir le fichier", "See the file";
    "see.many": "Voir les {files}", "See the {files}";
    "see.files": "Voir les fichiers", "See the files";
    "confirm.title": "Mettre de côté {files}\u{a0}?", "Set aside {files}?";
    "confirm.browsers": "Une fois un navigateur rouvert, son cache ne peut généralement plus être remis en place. Des copies de pages visitées restent sur le disque jusqu’à la suppression définitive.", "Once a browser has been opened again, its cache can usually no longer be put back. Copies of visited pages stay on the disk until they are permanently deleted.";
    "confirm.moved": "Ces fichiers seront déplacés, pas supprimés.", "These files will be moved, not deleted.";
    "confirm.back": "Ces fichiers seront déplacés, pas supprimés\u{a0}: vous pourrez les remettre en place.", "These files will be moved, not deleted: you will be able to put them back.";
    "confirm.space": "La place ne sera libérée qu’à la suppression.", "The space will only be freed when the files are deleted.";
    "confirm.go": "Mettre de côté", "Set aside";
    "back": "Retour", "Back";
    "moving.aside": "Mise de côté en cours…", "Setting aside…";
    "moving.back": "Remise en place en cours…", "Putting back…";
    "moving.delete": "Suppression en cours…", "Deleting…";
    "moving.preparing": "Préparation…", "Preparing…";
    "moving.browsers": "N’ouvrez pas vos navigateurs avant la fin.", "Do not open your browsers until this is finished.";
    "moving.closing": "La fenêtre pourra être fermée à la fin.", "You will be able to close the window when this is finished.";
    "count": "{done} sur {total}", "{done} of {total}";
    "report.cut": "L’opération s’est interrompue", "The operation was interrupted";
    "report.look": "Regardez dans « Mis de côté » où en sont les fichiers.", "Look in “Set aside” to see where the files are.";
    "report.later": "La place n’est pas encore libérée : elle le sera à la suppression.", "The space is not freed yet: it will be when the files are deleted.";
    "report.freed": "C’est la place libérée, environ.", "This is the space freed, approximately.";
    "report.one": "Voir ce fichier", "See this file";
    "report.many": "Voir ces {count} fichiers", "See these {count} files";
    "report.end": "Terminer", "Done";
    "held.date": "Mis de côté le {day}", "Set aside on {day}";
    "held.unknown": "Date inconnue", "Unknown date";
    "held.day": "{date} à {time}", "{date} at {time}";
    "held.back": "Remettre en place", "Put back";
    "held.delete": "Supprimer définitivement…", "Delete permanently…";
    "held.empty": "Aucun fichier n’est mis de côté.", "No file is set aside.";
    "held.space": "La place sera libérée à la suppression.", "The space will be freed when the files are deleted.";
    "held.reload": "Actualiser", "Refresh";
    "history.open": "Voir l’historique", "See the history";
    "history.title": "Historique", "History";
    "history.measure": "C’est la place des fichiers supprimés, notée juste avant. La place gagnée sur le disque peut être différente.", "This is the space of the deleted files, recorded just before. The space gained on the disk may be different.";
    "history.reading": "Lecture en cours…", "Reading…";
    "history.waiting": "L’historique s’affichera à la fin de l’analyse en cours…", "The history will appear when the current scan is finished…";
    "history.ready": "Historique affiché.", "History shown.";
    "history.empty": "Aucun fichier n’a encore été mis de côté.", "No file has been set aside yet.";
    "history.unread": "L’historique n’a pas pu être lu.", "The history could not be read.";
    "history.run": "{when} · {files}", "{when} · {files}";
    "history.line": "{when}\u{a0}: {what}", "{when}: {what}";
    "list.aside": "Fichiers à mettre de côté", "Files to set aside";
    "list.check": "À vérifier", "To check";
    "list.sizes": "Avec la taille de chaque fichier.", "With the size of each file.";
    "list.more": "Afficher la suite", "Show more";
    "problem.open": "Signaler un problème…", "Report a problem…";
    "problem.title": "Rapport de problème", "Problem report";
    "problem.nameless": "Ce texte est sans nom ni chemin.", "This text contains no name and no path.";
    "problem.note": "Zaki n’envoie rien. Relisez ce texte, puis collez-le vous-même dans votre message. Il montre quels navigateurs et outils Zaki a trouvés. Si l’historique du presse-papiers est synchronisé, Windows peut en envoyer une copie à Microsoft.", "Zaki sends nothing. Read this text, then paste it into your message yourself. It shows which browsers and tools Zaki found. If your clipboard history is synced, Windows may send a copy of it to Microsoft.";
    "problem.copy": "Copier", "Copy";
    "problem.copied": "Copié.", "Copied.";
    "problem.by_hand": "La copie n’a pas marché. Le texte est sélectionné\u{a0}: appuyez sur Ctrl+C.", "Copying did not work. The text is selected: press Ctrl+C.";
    "box.unread": "Ces fichiers n’ont pas pu être lus. Rien n’a été supprimé.", "These files could not be read. Nothing was deleted.";
    "box.title": "Supprimer définitivement {files} ({size} sur le disque)\u{a0}?", "Permanently delete {files} ({size} on disk)?";
    "box.from": "{title}\u{a0}: {names}.", "{title}: {names}.";
    "box.warning": "Impossible à récupérer ensuite.", "Cannot be recovered afterwards.";
    "box.files": "Fichiers", "Files";
    "box.all": "Tous les fichiers", "All the files";
    "box.changed_one": "{count}\u{a0}fichier modifié depuis l’analyse\u{a0}:", "{count}\u{a0}file changed since the scan:";
    "box.changed_many": "{count}\u{a0}fichiers modifiés depuis l’analyse\u{a0}:", "{count}\u{a0}files changed since the scan:";
    "box.delete": "Supprimer définitivement", "Delete permanently";
    "box.cancel": "Annuler", "Cancel";
}

/// Les textes de la page dans la langue `choice`, `fr` ou `en` ; sans choix, dans celle de la
/// session, qui commence par celle du système.
#[tauri::command]
pub fn texts(
    session: State<'_, Session>,
    notice: State<'_, Notice>,
    choice: Option<&str>,
) -> Value {
    match choice {
        Some("fr") => session.speak(Lang::Fr),
        Some("en") => session.speak(Lang::En),
        _ => {}
    }
    let lang = session.lang();
    let texts = TEXTS.iter();
    let texts: Map<_, _> = texts
        .map(|(key, pair)| ((*key).to_owned(), lang.pick(*pair).into()))
        .collect();
    json!({
        "lang": lang.pick(["fr", "en"]),
        "notice": notice.0.map(|notice| lang.pick(notice)),
        "texts": texts,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::TEXTS;

    const HTML: &str = include_str!("../ui/index.html");
    const JS: &str = include_str!("../ui/app.js");

    /// Ce qui suit chaque `start`, jusqu'à `end`.
    fn between<'a>(text: &'a str, start: &str, end: char) -> Vec<&'a str> {
        let parts = text.split(start).skip(1);
        parts.map(|part| part.split(end).next().unwrap()).collect()
    }

    /// Ce qui suit chaque appel `t(` de la page.
    fn calls() -> Vec<&'static str> {
        let word = |c: char| c.is_alphanumeric() || "_$.".contains(c);
        let found = JS.match_indices("t(");
        let found = found.filter(|(at, _)| !JS[..*at].ends_with(word));
        found.map(|(at, call)| &JS[at + call.len()..]).collect()
    }

    /// La clé d'un appel, et ce qui la suit. Une clé calculée échapperait à ces tests.
    fn key(call: &str) -> (&str, &str) {
        let quoted = call.strip_prefix('"').expect("clé calculée");
        quoted.split_once('"').unwrap()
    }

    /// Une clé inconnue s'afficherait vide ; une clé inutile serait traduite pour rien.
    #[test]
    fn every_key_is_used_and_every_used_key_exists() {
        let known: BTreeSet<&str> = TEXTS.iter().map(|(key, _)| *key).collect();
        assert_eq!(known.len(), TEXTS.len(), "clé en double");
        let mut used: BTreeSet<&str> = calls().into_iter().map(|call| key(call).0).collect();
        used.extend(between(HTML, "data-text=\"", '"'));
        used.extend(between(HTML, "data-label=\"", '"'));
        assert_eq!(used, known);
    }

    /// Chaque valeur d'un texte est donnée par la page, là où elle le demande.
    #[test]
    fn every_value_is_given() {
        let known: BTreeMap<&str, [&str; 2]> = TEXTS.iter().copied().collect();
        for call in calls() {
            let (key, rest) = key(call);
            let given = rest
                .strip_prefix(", {")
                .map_or("", |rest| rest.split('}').next().unwrap());
            let given: BTreeSet<&str> = given
                .split(',')
                .map(|value| value.split(':').next().unwrap().trim())
                .filter(|name| !name.is_empty())
                .collect();
            let wanted: BTreeSet<&str> = between(known[key][0], "{", '}').into_iter().collect();
            assert!(
                wanted.is_subset(&given),
                "{key} : {wanted:?}, donné : {given:?}"
            );
        }
        // Un texte posé tel quel dans la page n'a pas de valeur à recevoir.
        for key in between(HTML, "data-text=\"", '"') {
            assert!(!known[key][0].contains('{'), "{key}");
        }
    }
}
