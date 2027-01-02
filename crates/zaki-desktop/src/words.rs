//! Les mots de l'écran pour chaque règle : courts, sans jargon, sans rien promettre que le
//! moteur ne garantit pas.

use zaki_application::{Lang, tr};
use zaki_domain::RuleId;

pub struct Words {
    pub name: &'static str,
    /// Le programme à fermer ; vide si la règle n'en nomme pas.
    pub tool: &'static str,
    /// Une phrase. L'avertissement de la règle y reste, en plus court.
    pub phrase: &'static str,
}

impl Words {
    /// « Une partie du cache d'Opera a déjà été supprimée. », pour un navigateur.
    pub fn partly_deleted(&self, lang: Lang) -> String {
        let name = self.name.replacen("Cache", "cache", 1);
        tr!(
            lang,
            "Une partie du {name} a déjà été supprimée.",
            "Part of the {name} has already been deleted."
        )
    }
}

/// Commune aux navigateurs (design.md, « Ce que dit l'interface »).
const BROWSER: [&str; 2] = [
    "Copies de pages et d'images gardées pour aller plus vite. Vos mots de \
     passe, favoris, historique et sites connectés ne changent pas. Les sites seront un peu plus \
     lents à la première visite.",
    "Copies of pages and images kept to go faster. Your passwords, bookmarks, history and \
     signed-in sites do not change. Sites will be a little slower on the first visit.",
];

const MODELS: [&str; 2] = [
    "Modèles d'IA téléchargés depuis 7 jours ou plus, même s'ils servent encore. Décochés d'avance : \
     longs à retélécharger, indisponibles hors ligne, et un modèle retiré du site ne revient pas.",
    "AI models downloaded 7 days ago or more, even if still in use. Unchecked by default: slow to \
     download again, unavailable offline, and a model removed from the site does not come back.",
];

/// `None` : règle sans texte ; un test l'interdit pour les règles intégrées.
pub fn words(lang: Lang, rule: &RuleId) -> Option<Words> {
    let (name, tool, phrase) = match rule.0.as_str() {
        "temp.user" => (
            ["Fichiers temporaires", "Temporary files"],
            "",
            ["Vieux de plus de 7 jours.", "More than 7 days old."],
        ),
        "npm.cache" => (
            ["Paquets gardés par npm", "Packages kept by npm"],
            "npm",
            [
                "npm les retélécharge au besoin, avec Internet.",
                "npm downloads them again when needed, with Internet access.",
            ],
        ),
        "nuget.http" => (
            ["Réponses gardées par NuGet", "Responses kept by NuGet"],
            "NuGet",
            [
                "NuGet les redemande au besoin, avec Internet.",
                "NuGet requests them again when needed, with Internet access.",
            ],
        ),
        "pip.http" => (
            ["Téléchargements gardés par pip", "Downloads kept by pip"],
            "pip",
            [
                "pip les refait au besoin, avec Internet.",
                "pip downloads them again when needed, with Internet access.",
            ],
        ),
        "vscode.vsix" => (
            [
                "Extensions téléchargées par VS Code",
                "Extensions downloaded by VS Code",
            ],
            "VS Code",
            [
                "VS Code les retélécharge au besoin, avec Internet. Celles installées restent.",
                "VS Code downloads them again when needed, with Internet access. Installed ones stay.",
            ],
        ),
        "chrome.cache" => (["Cache de Chrome", "Chrome cache"], "Chrome", BROWSER),
        "edge.cache" => (["Cache d'Edge", "Edge cache"], "Edge", BROWSER),
        "brave.cache" => (["Cache de Brave", "Brave cache"], "Brave", BROWSER),
        "opera.cache" => (["Cache d'Opera", "Opera cache"], "Opera", BROWSER),
        "vivaldi.cache" => (["Cache de Vivaldi", "Vivaldi cache"], "Vivaldi", BROWSER),
        "huggingface.models" => (
            ["Modèles de Hugging Face", "Hugging Face models"],
            "Python",
            MODELS,
        ),
        "whisper.models" => (["Modèles de Whisper", "Whisper models"], "Python", MODELS),
        _ => return None,
    };
    Some(Words {
        name: lang.pick(name),
        tool,
        phrase: lang.pick(phrase),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_rule_has_words() {
        let rules = zaki_application::builtin_rules().unwrap();
        assert!(!rules.is_empty());
        for rule in rules {
            for lang in [Lang::Fr, Lang::En] {
                let words =
                    words(lang, &rule.id).unwrap_or_else(|| panic!("sans texte : {}", rule.id.0));
                assert!(!words.name.is_empty() && words.phrase.ends_with('.'));
                assert_eq!(words.tool.is_empty(), rule.used_by.is_empty());
            }
        }
    }
}
