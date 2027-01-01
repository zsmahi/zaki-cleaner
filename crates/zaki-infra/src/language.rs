//! La langue du système : le français s'il est réglé en français, l'anglais sinon.

#[cfg(any(unix, test))]
use std::ffi::OsString;

use zaki_application::Lang;

/// Langue d'affichage de Windows, ou celle des variables d'environnement sous Unix.
// ponytail: sous macOS, une application ouverte du Finder n'a pas ces variables : à lire dans
// les préférences du système pour la publication sur macOS (v1.2).
pub fn system_language() -> Lang {
    #[cfg(windows)]
    return from_windows(crate::sys::ui_language());
    #[cfg(unix)]
    return from_locales(["LC_ALL", "LC_MESSAGES", "LANG"].map(std::env::var_os));
}

/// Les dix bits bas d'un identifiant de langue disent la langue, les autres le pays.
#[cfg(any(windows, test))]
fn from_windows(id: u16) -> Lang {
    const FRENCH: u16 = 0x0C;
    if id & 0x3FF == FRENCH {
        Lang::Fr
    } else {
        Lang::En
    }
}

/// Une variable vide compte comme absente (POSIX).
#[cfg(any(unix, test))]
fn from_locales(values: [Option<OsString>; 3]) -> Lang {
    let set = values.into_iter().flatten().find(|value| !value.is_empty());
    let locale = set.unwrap_or_default();
    // « fr_FR.UTF-8 », « fr_BE@euro » ou « fr ».
    let language = locale.to_string_lossy();
    if language.split(['_', '.', '@']).next() == Some("fr") {
        Lang::Fr
    } else {
        Lang::En
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Identifiants de la documentation de Microsoft (MS-LCID).
    #[test]
    fn windows_is_french_in_every_french_speaking_country() {
        for (id, lang) in [
            (0x040C, Lang::Fr), // France
            (0x080C, Lang::Fr), // Belgique
            (0x0C0C, Lang::Fr), // Canada
            (0x0409, Lang::En), // États-Unis
            (0x0407, Lang::En), // Allemagne
            (0x0C0A, Lang::En), // Espagne
            (0, Lang::En),
        ] {
            assert_eq!(from_windows(id), lang, "{id:#06x}");
        }
    }

    /// `LC_ALL`, puis `LC_MESSAGES`, puis `LANG` : la première qui dit quelque chose gagne.
    #[test]
    fn first_unix_locale_that_is_set_wins() {
        for (values, lang) in [
            ([None, None, Some("fr_FR.UTF-8")], Lang::Fr),
            ([None, Some("fr_CA"), Some("en_US.UTF-8")], Lang::Fr),
            ([Some("fr"), Some("de_DE"), Some("de_DE")], Lang::Fr),
            ([Some("C"), None, Some("fr_FR.UTF-8")], Lang::En),
            ([Some(""), None, Some("fr_BE@euro")], Lang::Fr),
            ([None, None, Some("fro_FR")], Lang::En),
            ([None, None, None], Lang::En),
        ] {
            let values = values.map(|value| value.map(OsString::from));
            assert_eq!(from_locales(values.clone()), lang, "{values:?}");
        }
    }
}
