//! Les mots de l'écran pour chaque règle : courts, sans jargon, sans rien promettre que le
//! moteur ne garantit pas.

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
    pub fn partly_deleted(&self) -> String {
        let name = self.name.replacen("Cache", "cache", 1);
        format!("Une partie du {name} a déjà été supprimée.")
    }
}

/// Commune aux navigateurs (design.md, « Ce que dit l'interface »).
const BROWSER: &str = "Copies de pages et d'images gardées pour aller plus vite. Vos mots de \
    passe, favoris, historique et sites connectés ne changent pas. Les sites seront un peu plus \
    lents à la première visite.";

/// `None` : règle sans texte ; un test l'interdit pour les règles intégrées.
pub fn words(rule: &RuleId) -> Option<Words> {
    let (name, tool, phrase) = match rule.0.as_str() {
        "temp.user" => ("Fichiers temporaires", "", "Vieux de plus de 7 jours."),
        "npm.cache" => (
            "Paquets gardés par npm",
            "npm",
            "npm les retélécharge au besoin, avec Internet.",
        ),
        "nuget.http" => (
            "Réponses gardées par NuGet",
            "NuGet",
            "NuGet les redemande au besoin, avec Internet.",
        ),
        "pip.http" => (
            "Téléchargements gardés par pip",
            "pip",
            "pip les refait au besoin, avec Internet.",
        ),
        "vscode.vsix" => (
            "Extensions téléchargées par VS Code",
            "VS Code",
            "VS Code les retélécharge au besoin, avec Internet. Celles installées restent.",
        ),
        "chrome.cache" => ("Cache de Chrome", "Chrome", BROWSER),
        "edge.cache" => ("Cache d'Edge", "Edge", BROWSER),
        "brave.cache" => ("Cache de Brave", "Brave", BROWSER),
        "opera.cache" => ("Cache d'Opera", "Opera", BROWSER),
        "vivaldi.cache" => ("Cache de Vivaldi", "Vivaldi", BROWSER),
        _ => return None,
    };
    Some(Words { name, tool, phrase })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_rule_has_words() {
        let rules = zaki_application::builtin_rules().unwrap();
        assert!(!rules.is_empty());
        for rule in rules {
            let words = words(&rule.id).unwrap_or_else(|| panic!("sans texte : {}", rule.id.0));
            assert!(!words.name.is_empty() && words.phrase.ends_with('.'));
            assert_eq!(words.tool.is_empty(), rule.used_by.is_empty());
        }
    }
}
