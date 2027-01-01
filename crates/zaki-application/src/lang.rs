//! La langue des textes. Elle ne change jamais ce que fait le moteur : ni les fichiers
//! trouvés, ni le plan, ni les codes de sortie, ni le journal.

/// Langues de Zaki. En ajouter une oblige à compléter `tr!` : sinon, rien ne compile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

/// Une phrase et sa traduction, écrites ensemble : en oublier une ne compile pas. Les deux
/// reçoivent les mêmes valeurs, comme `format!`. Une valeur nommée dans le texte (`{size}`) et
/// oubliée dans une seule langue n'est pas vue : à la relecture de le voir.
#[macro_export]
macro_rules! tr {
    ($lang:expr, $fr:literal, $en:literal $(, $value:expr)* $(,)?) => {
        match $lang {
            $crate::Lang::Fr => ::std::format!($fr $(, $value)*),
            $crate::Lang::En => ::std::format!($en $(, $value)*),
        }
    };
}
