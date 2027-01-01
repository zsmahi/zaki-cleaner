//! La langue des textes. Elle ne change jamais ce que fait le moteur : ni les fichiers
//! trouvés, ni le plan, ni les codes de sortie, ni le journal.

/// Langues de Zaki. En ajouter une oblige à compléter `tr!` : sinon, rien ne compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

impl Lang {
    /// Pour un nom court gardé dans une table, comme une unité : `[français, anglais]`.
    pub fn pick<T>(self, [fr, en]: [T; 2]) -> T {
        match self {
            Self::Fr => fr,
            Self::En => en,
        }
    }
}

/// Une phrase et sa traduction, écrites ensemble : en oublier une ne compile pas. Les deux
/// reçoivent les mêmes valeurs, comme `format!`, et chacune doit les montrer toutes :
///
/// ```
/// use zaki_application::{Lang, tr};
/// let size = "1,7 Go";
/// assert_eq!(tr!(Lang::En, "{size} libérés", "{size} freed"), "1,7 Go freed");
/// ```
///
/// Une valeur nommée oubliée dans une langue ne compile pas :
///
/// ```compile_fail,E0080
/// use zaki_application::{Lang, tr};
/// let size = "1,7 Go";
/// tr!(Lang::En, "{size} libérés", "freed");
/// ```
///
/// Une valeur donnée à part non plus :
///
/// ```compile_fail
/// use zaki_application::{Lang, tr};
/// tr!(Lang::En, "{} libérés", "freed", "1,7 Go");
/// ```
#[macro_export]
macro_rules! tr {
    ($lang:expr, $fr:literal, $en:literal $(, $value:expr)* $(,)?) => {{
        const _: () = ::core::assert!(
            $crate::same_values($fr, $en),
            "une valeur manque dans une des deux langues"
        );
        match $lang {
            $crate::Lang::Fr => ::std::format!($fr $(, $value)*),
            $crate::Lang::En => ::std::format!($en $(, $value)*),
        }
    }};
}

/// Les deux textes nomment les mêmes valeurs (`{size}`), dans n'importe quel ordre.
#[doc(hidden)]
pub const fn same_values(fr: &str, en: &str) -> bool {
    has_all(fr.as_bytes(), en.as_bytes()) && has_all(en.as_bytes(), fr.as_bytes())
}

/// Chaque valeur nommée de `from` est dans `into`.
const fn has_all(from: &[u8], into: &[u8]) -> bool {
    let mut at = 0;
    while let Some((start, end)) = next_value(from, at) {
        let (mut other, mut found) = (0, false);
        while let Some((s, e)) = next_value(into, other) {
            found = found || same(from, start, end, into, s, e);
            other = e;
        }
        if !found {
            return false;
        }
        at = end;
    }
    true
}

/// Début et fin du nom de la prochaine valeur, sans son format ; `{{` n'en est pas une.
const fn next_value(text: &[u8], mut at: usize) -> Option<(usize, usize)> {
    while at < text.len() {
        if text[at] == b'{' {
            if at + 1 < text.len() && text[at + 1] == b'{' {
                at += 2;
                continue;
            }
            let start = at + 1;
            let mut end = start;
            while end < text.len() && text[end] != b'}' && text[end] != b':' {
                end += 1;
            }
            return Some((start, end));
        }
        at += 1;
    }
    None
}

const fn same(
    a: &[u8],
    a_start: usize,
    a_end: usize,
    b: &[u8],
    b_start: usize,
    b_end: usize,
) -> bool {
    if a_end - a_start != b_end - b_start {
        return false;
    }
    let mut at = 0;
    while at < a_end - a_start {
        if a[a_start + at] != b[b_start + at] {
            return false;
        }
        at += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_missing_in_one_language_is_seen() {
        for (fr, en, same) in [
            ("rien", "nothing", true),
            ("{n} sur {total}", "of {total}, {n}", true),
            ("{size:.1} {{x}}", "{size}", true),
            ("{} et {n}", "{n} and {}", true),
            ("{n} fichiers", "files", false),
            ("fichiers", "{n} files", false),
            ("{n} et {name}", "{n} and {names}", false),
            ("{n}", "{{n}}", false),
        ] {
            assert_eq!(same_values(fr, en), same, "{fr} / {en}");
        }
    }
}
