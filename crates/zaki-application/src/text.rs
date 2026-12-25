//! Textes communs à la ligne de commande et à l'interface : tailles, chemins, raisons.

use std::path::Path;

use zaki_domain::{EvaluationIssue, Failure, IgnoreReason};

use crate::browser::CacheLeft;
use crate::ports::QuarantineUnavailable;
use crate::quarantine::QuarantineRefused;
use crate::scan::{IssueKind, SkipReason};

/// Limite : un nom non Unicode est rendu avec le caractère de remplacement (U+FFFD),
/// donc pas forcément réutilisable tel quel. Sous Windows, sans le préfixe `\\?\` de la forme canonique.
pub fn display_path(path: &Path) -> String {
    visible(&plain_path(path))
}

/// Le texte, ses caractères invisibles écrits `\u{…}` : un nom de fichier ou un journal ne
/// peut ni effacer ou forger une ligne du rapport, ni en inverser le sens de lecture.
pub fn visible(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) {
            shown.extend(c.escape_unicode());
        } else {
            shown.push(c);
        }
    }
    shown
}

/// Contrôle, fin de ligne, ou caractère qu'Unicode dit ignorable à l'affichage
/// (`Default_Ignorable_Code_Point` : sens d'écriture, sans largeur, remplissage,
/// sélecteurs de variante, « tags ») ; de même les marques d'annotation.
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF0}'..='\u{FFFB}'
            | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}' | '\u{E0000}'..='\u{E0FFF}')
}

/// Comme `display_path`, sans rien échapper : JSON, qui a son propre échappement.
pub fn plain_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return rest.to_owned();
        }
    }
    text.into_owned()
}

/// Unités binaires, une décimale, virgule française.
/// Limite : précision de `f64`, sans effet visible sous 8 Pio.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["Kio", "Mio", "Gio", "Tio"];
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // 1023,95 s'arrondirait en « 1024,0 » : on passe à l'unité suivante.
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit]).replace('.', ",")
}

/// « place sur le disque 8,0 Kio », ou « au moins » si une place est inconnue.
pub fn disk_space(bytes: u64, at_least: bool) -> String {
    let at_least = if at_least { "au moins " } else { "" };
    format!("place sur le disque {at_least}{}", format_size(bytes))
}

pub fn failure(failure: &Failure) -> String {
    match failure {
        Failure::Locked => "fichier verrouillé".into(),
        Failure::PermissionDenied => "accès refusé".into(),
        Failure::OtherVolume => "autre volume".into(),
        Failure::Occupied => "emplacement occupé".into(),
        Failure::Unsupported => "renommage sans écrasement non pris en charge".into(),
        Failure::Io(detail) => format!("erreur d'entrée-sortie : {}", visible(detail)),
    }
}

pub fn ignore_reason(reason: IgnoreReason) -> &'static str {
    match reason {
        IgnoreReason::Changed => "le fichier a changé",
        IgnoreReason::Vanished => "le fichier a disparu",
        IgnoreReason::Protected => "chemin protégé ou hors de la racine",
        IgnoreReason::NoLongerSelected => "la règle ne le retient plus",
    }
}

/// « 9 012 fichiers ».
pub fn files(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(' ');
        }
        text.push(digit);
    }
    format!("{text} fichier{}", if count > 1 { "s" } else { "" })
}

/// Taille de tous les fichiers, et place de ceux qui n'ont pas d'autre lien physique.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tally {
    pub count: usize,
    pub size: u64,
    pub space: u64,
    /// Une place n'a pas pu être lue : `space` est un minimum.
    pub at_least: bool,
    /// Fichiers qui ont un autre lien physique : leur contenu restera.
    pub linked: usize,
}

impl Tally {
    pub fn add(&mut self, size: u64, links: Option<u64>, allocated: Option<u64>) {
        self.count += 1;
        self.size = self.size.saturating_add(size);
        match (links, allocated) {
            (Some(2..), _) => self.linked += 1,
            (_, Some(allocated)) => self.space = self.space.saturating_add(allocated),
            (_, None) => self.at_least = true,
        }
    }

    /// « 9 012 fichiers, taille 2,0 Gio, place sur le disque 2,0 Gio ».
    pub fn line(&self) -> String {
        format!(
            "{}, taille {}, {}",
            files(self.count),
            format_size(self.size),
            disk_space(self.space, self.at_least)
        )
    }

    pub fn linked_line(&self) -> String {
        if self.linked == 0 {
            return String::new();
        }
        format!(
            "Dont {} avec un autre lien physique, qui garde le contenu.\n",
            files(self.linked)
        )
    }
}

impl std::ops::AddAssign for Tally {
    fn add_assign(&mut self, other: Self) {
        self.count += other.count;
        self.size = self.size.saturating_add(other.size);
        self.space = self.space.saturating_add(other.space);
        self.at_least |= other.at_least;
        self.linked += other.linked;
    }
}

/// Pourquoi une entrée n'a pas été analysée.
pub fn issue_label(kind: &IssueKind) -> String {
    match kind {
        IssueKind::PermissionDenied => "accès refusé".into(),
        IssueKind::Vanished => "fichier disparu pendant le scan".into(),
        IssueKind::RootNotAllowed => "racine non autorisée".into(),
        IssueKind::ProtectedRoot => "racine protégée".into(),
        IssueKind::InvalidProtectedPath(entry) => {
            format!("liste protégée invalide : {}", display_path(&entry.0))
        }
        IssueKind::UnresolvedRoot => "dossier temporaire introuvable".into(),
        IssueKind::Evaluation(EvaluationIssue::FutureTimestamp) => "date dans le futur".into(),
        IssueKind::Evaluation(EvaluationIssue::ProtectedTarget) => "cible protégée".into(),
        IssueKind::Skipped(_) => "règle écartée".into(),
        IssueKind::Other(message) => format!("problème inattendu : {}", visible(message)),
    }
}

/// Pourquoi la quarantaine ne peut pas servir.
pub fn unavailable(error: &QuarantineUnavailable) -> String {
    match error {
        QuarantineUnavailable::Locked => {
            "La quarantaine est utilisée par une autre commande zaki.".into()
        }
        QuarantineUnavailable::Io(detail) => {
            format!("Quarantaine inaccessible : {}", visible(detail))
        }
        QuarantineUnavailable::Refused(refused) => {
            let (why, path) = match refused {
                QuarantineRefused::Unresolved => {
                    return "Quarantaine refusée : dossier personnel ou temporaire introuvable."
                        .into();
                }
                QuarantineRefused::NotComparable(path) => ("chemin non comparable", path),
                QuarantineRefused::OutsideHome(path) => ("hors du dossier personnel", path),
                QuarantineRefused::OverlapsRoot(path) => ("chevauche une racine nettoyée", path),
                QuarantineRefused::UnderTemp(path) => ("sous le dossier temporaire", path),
                QuarantineRefused::NotADirectory(path) => ("pas un dossier ordinaire", path),
                QuarantineRefused::Moved(path) => ("déplacée pendant le contrôle", path),
                QuarantineRefused::OwnedByOther(path) => {
                    ("appartient à un autre utilisateur", path)
                }
                QuarantineRefused::OpenToOthers(path) => ("ouverte au groupe ou aux autres", path),
                QuarantineRefused::Io(path, detail) => {
                    return format!(
                        "Quarantaine refusée ({}) : {}",
                        display_path(path),
                        visible(detail)
                    );
                }
            };
            format!("Quarantaine refusée, {why} : {}", display_path(path))
        }
    }
}

/// Taille pour l'interface, comme l'Explorateur de Windows : unités binaires nommées
/// « Ko », « Mo », « Go », une décimale sous 10, espace insécable.
pub fn screen_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["o", "Ko", "Mo", "Go", "To"];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023,5 s'arrondirait en « 1024 » : on passe à l'unité suivante.
    while value >= 1023.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    // 9,95 s'arrondirait en « 10,0 ».
    let decimals = usize::from(unit > 0 && value < 9.95);
    format!("{value:.decimals$}\u{a0}{}", UNITS[unit]).replace('.', ",")
}

/// Pourquoi un navigateur, ou une partie de ses profils, est laissé. Aucun nom de profil.
pub fn browser_reason(reason: &SkipReason) -> String {
    let several = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    match reason {
        SkipReason::BrowserOpen => "navigateur ouvert, peut-être sans fenêtre visible".into(),
        SkipReason::ProcessesUnreadable => {
            "impossible de savoir si le navigateur est ouvert".into()
        }
        SkipReason::ProfileList(why) => format!("liste des profils {}", visible(why)),
        SkipReason::ProfilesElsewhere(n) => several(
            *n,
            "profil rangé ailleurs, laissé tel quel",
            "profils rangés ailleurs, laissés tels quels",
        ),
        SkipReason::ProfilesUnlisted(n) => several(
            *n,
            "dossier absent de la liste des profils, avec un cache, un lien ou un élément illisible, laissé tel quel",
            "dossiers absents de la liste des profils, avec un cache, un lien ou un élément illisible, laissés tels quels",
        ),
        SkipReason::IndexMissing => {
            "index du cache absent ou illisible, cache laissé tel quel".into()
        }
        // Dites par l'appelant, avec le dossier.
        SkipReason::Absent
        | SkipReason::Moved { .. }
        | SkipReason::NotAFolder
        | SkipReason::Unreadable(_) => "dossier inutilisable".into(),
    }
}

/// Pourquoi un fichier d'un cache de navigateur est laissé où il est.
pub fn cache_left(left: &CacheLeft) -> String {
    match left {
        CacheLeft::Skipped(SkipReason::Absent) => "dossier de cache absent".into(),
        CacheLeft::Skipped(SkipReason::NotAFolder) => {
            "lien, jonction ou fichier à la place d'un dossier du cache".into()
        }
        CacheLeft::Skipped(SkipReason::Unreadable(error)) => {
            format!("dossier de cache illisible ({})", visible(error))
        }
        CacheLeft::Skipped(reason) => browser_reason(reason),
        CacheLeft::IndexBlocked => "l'index de ce cache n'a pas pu être déplacé".into(),
        CacheLeft::PartlyPurged => "une partie de ce cache a déjà été supprimée : le reste ne \
             peut plus être remis en place, vous pouvez le supprimer"
            .into(),
        CacheLeft::Incomplete => "ce cache n'est plus entier, ou a changé".into(),
        CacheLeft::Newer => {
            "une mise de côté plus récente a déjà pris ce cache : cette copie plus \
             ancienne ne peut plus être remise en place"
                .into()
        }
        CacheLeft::NewerUnreadable => {
            "les mises de côté plus récentes n'ont pas toutes pu être lues : dans le doute, ce \
             cache n'est pas remis en place ; réessayez, et si cela se répète, gardez-les toutes"
                .into()
        }
        CacheLeft::Rebuilt => "le navigateur a déjà refait ce cache".into(),
        CacheLeft::Stopped => "un autre fichier de ce cache n'a pas pu être remis en place".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_by_thousands() {
        for (count, text) in [
            (0, "0 fichier"),
            (1, "1 fichier"),
            (999, "999 fichiers"),
            (9_053, "9 053 fichiers"),
            (1_234_567, "1 234 567 fichiers"),
        ] {
            assert_eq!(files(count), text);
        }
    }

    #[test]
    fn screen_sizes_read_like_windows() {
        const KIO: u64 = 1024;
        const MIO: u64 = 1024 * KIO;
        const GIO: u64 = 1024 * MIO;
        for (bytes, text) in [
            (0, "0 o"),
            (1023, "1023 o"),
            (KIO, "1,0 Ko"),
            (10 * KIO - 1, "10 Ko"),
            (310 * MIO, "310 Mo"),
            (GIO - 1, "1,0 Go"),
            (GIO * 17 / 10, "1,7 Go"),
            (5000 * 1024 * GIO, "5000 To"),
        ] {
            assert_eq!(screen_size(bytes), text.replace(' ', "\u{a0}"));
        }
    }
}
