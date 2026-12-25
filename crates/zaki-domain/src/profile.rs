//! Nom d'un dossier de profil, lu dans la liste d'un navigateur : une entrée non fiable.

/// Nom qui ne peut désigner qu'un dossier direct de l'emplacement où il est ajouté.
///
/// Mêmes règles sur tous les systèmes, celles de Windows : refuser trop n'est pas dangereux.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProfileName(String);

impl ProfileName {
    pub fn new(name: &str) -> Option<Self> {
        // `:` ouvre un flux ou un lecteur ; `\`, `/` changent de dossier.
        let forbidden = |c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c);
        // Windows retire le point et l'espace de fin : le dossier ouvert serait un autre.
        // `.` et `..` sont refusés par là aussi.
        let refused = name.is_empty()
            || name.encode_utf16().count() > 255
            || name.contains(forbidden)
            || name.ends_with(['.', ' '])
            || is_device(name);
        (!refused).then(|| Self(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Noms que Windows réserve à des périphériques, avec ou sans extension.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let stem = stem.trim_end_matches(' ').to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let number = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    number.is_some_and(|n| {
        let mut digits = n.chars();
        let digit = digits.next().is_some_and(|c| "0123456789¹²³".contains(c));
        digit && digits.next().is_none()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::abs;
    use std::path::{Component, Path};

    #[test]
    fn real_profile_names_are_accepted() {
        for name in [
            "Default",
            "Profile 1",
            "Profil été",
            ".caché",
            "COMBO",
            "COM10",
            "a.b",
            "~",
        ] {
            assert_eq!(ProfileName::new(name).unwrap().as_str(), name);
        }
    }

    #[test]
    fn dangerous_names_are_refused() {
        let long = "a".repeat(256);
        for name in [
            "",
            ".",
            "..",
            "...",
            " ",
            "a.",
            "a ",
            "a/b",
            r"a\b",
            "../x",
            r"..\x",
            "/",
            r"\",
            "/etc",
            r"C:\x",
            "C:",
            "C:x",
            "a:b",
            "Default::$DATA",
            r"\\srv\part",
            r"\\?\C:\x",
            "a*",
            "a?",
            "a\"",
            "a<",
            "a>",
            "a|",
            "a\0",
            "a\n",
            "\u{7f}",
            "CON",
            "con",
            "Nul.txt",
            "AUX .x",
            "PRN",
            "COM1",
            "lpt9.log",
            "COM¹",
            "CONIN$",
            "conout$",
            &long,
        ] {
            assert_eq!(ProfileName::new(name), None, "{name:?}");
        }
    }

    /// Tous les noms d'au plus trois morceaux pris dans une liste hostile : un nom accepté
    /// désigne toujours un seul dossier, directement sous la base.
    #[test]
    fn accepted_name_is_always_one_folder_under_the_base() {
        let pieces = [
            "", ".", "..", "/", r"\", ":", " ", "a", "Default", "C:", "CON", "NUL", "COM1", "~1",
            "\0", "\u{202e}", "é", "*", r"\\?\", "$DATA",
        ];
        let base = abs("/base");
        let mut accepted = 0;
        for first in pieces {
            for second in pieces {
                for third in pieces {
                    let text = format!("{first}{second}{third}");
                    let Some(name) = ProfileName::new(&text) else {
                        continue;
                    };
                    accepted += 1;
                    let components: Vec<_> = Path::new(name.as_str()).components().collect();
                    assert_eq!(components, [Component::Normal(text.as_ref())], "{text:?}");
                    let path = base.join(name.as_str());
                    assert_eq!(path.parent(), Some(base.as_path()), "{text:?}");
                    assert_eq!(path.file_name(), Some(text.as_ref()), "{text:?}");
                }
            }
        }
        assert!(accepted > 100, "{accepted}");
    }
}
