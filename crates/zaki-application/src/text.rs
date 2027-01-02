//! Textes communs à la ligne de commande et à l'interface : tailles, chemins, raisons.

use std::path::Path;

use zaki_domain::{Cause, Detail, EvaluationIssue, Failure, IgnoreReason};

use crate::browser::CacheLeft;
use crate::lang::Lang;
use crate::ports::QuarantineUnavailable;
use crate::quarantine::QuarantineRefused;
use crate::scan::{BrowserSkip, IssueKind, ProfileListProblem, SkipReason};
use crate::tr;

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

/// Unités binaires, une décimale ; virgule en français, point en anglais.
/// Limite : précision de `f64`, sans effet visible sous 8 Pio.
pub fn format_size(lang: Lang, bytes: u64) -> String {
    const UNITS: [[&str; 2]; 4] = [
        ["Kio", "KiB"],
        ["Mio", "MiB"],
        ["Gio", "GiB"],
        ["Tio", "TiB"],
    ];
    if bytes < 1024 {
        return tr!(lang, "{bytes} o", "{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // 1023,95 s'arrondirait en « 1024,0 » : on passe à l'unité suivante.
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    decimal(lang, format!("{value:.1} {}", lang.pick(UNITS[unit])))
}

fn decimal(lang: Lang, number: String) -> String {
    match lang {
        Lang::Fr => number.replace('.', ","),
        Lang::En => number,
    }
}

/// « place sur le disque 8,0 Kio », ou « au moins » si une place est inconnue.
pub fn disk_space(lang: Lang, bytes: u64, at_least: bool) -> String {
    let size = format_size(lang, bytes);
    if at_least {
        tr!(
            lang,
            "place sur le disque au moins {size}",
            "space on disk at least {size}"
        )
    } else {
        tr!(lang, "place sur le disque {size}", "space on disk {size}")
    }
}

/// Dans la fenêtre, le rappel de ce qui est de côté depuis longtemps. Un texte : Zaki ne supprime rien de lui-même.
pub fn reminder(lang: Lang, size: &str, at_least: bool) -> String {
    if at_least {
        tr!(
            lang,
            "{size} au moins sont de côté depuis plus de 7 jours. Cette place ne sera libérée que si vous supprimez ces fichiers, dans « Mis de côté ».",
            "At least {size} has been set aside for more than 7 days. This space will only be freed if you delete these files, in “Set aside”."
        )
    } else {
        tr!(
            lang,
            "{size} sont de côté depuis plus de 7 jours. Cette place ne sera libérée que si vous supprimez ces fichiers, dans « Mis de côté ».",
            "{size} has been set aside for more than 7 days. This space will only be freed if you delete these files, in “Set aside”."
        )
    }
}

/// L'opération est faite, mais l'historique ne le dira pas.
pub fn unrecorded(lang: Lang, reason: &Detail) -> String {
    tr!(
        lang,
        "Cette opération n'a pas pu être notée dans l'historique : {}.",
        "This operation could not be recorded in the history: {}.",
        detail(lang, reason)
    )
}

pub fn failure(lang: Lang, failure: &Failure) -> String {
    match failure {
        Failure::Locked => tr!(lang, "fichier verrouillé", "file locked"),
        Failure::PermissionDenied => tr!(lang, "accès refusé", "access denied"),
        Failure::OtherVolume => tr!(lang, "autre volume", "other volume"),
        Failure::Occupied => tr!(lang, "emplacement occupé", "location already taken"),
        Failure::Unsupported => tr!(
            lang,
            "renommage sans écrasement non pris en charge",
            "renaming without overwriting is not supported"
        ),
        Failure::Io(detail) => tr!(
            lang,
            "erreur d'entrée-sortie : {}",
            "input/output error: {}",
            self::detail(lang, detail)
        ),
    }
}

/// Les deux variables que Windows lit pour le dossier temporaire.
pub const TMP_OR_TEMP: &str = "TMP/TEMP";

/// Le réglage qui mène une racine ailleurs, comme il se lit.
pub fn variable(lang: Lang, name: &str) -> &str {
    match name {
        TMP_OR_TEMP => lang.pick(["TMP ou TEMP", "TMP or TEMP"]),
        name => name,
    }
}

pub fn ignore_reason(lang: Lang, reason: IgnoreReason) -> String {
    match reason {
        IgnoreReason::Changed => tr!(lang, "le fichier a changé", "the file has changed"),
        IgnoreReason::Vanished => tr!(lang, "le fichier a disparu", "the file is gone"),
        IgnoreReason::Protected => tr!(
            lang,
            "chemin protégé ou hors de la racine",
            "path protected or outside the root"
        ),
        IgnoreReason::NoLongerSelected => tr!(
            lang,
            "la règle ne le retient plus",
            "the rule no longer selects it"
        ),
    }
}

/// Ce qui ne va pas. Un message du système est annoncé comme tel, dans la langue du système.
pub fn detail(lang: Lang, detail: &Detail) -> String {
    match detail {
        Detail::Zaki(cause) => self::cause(lang, cause),
        Detail::System { message, code } => {
            let message = visible(message.trim_end().trim_end_matches('.'));
            let number = code.map(|code| format!(" {code}")).unwrap_or_default();
            if code.is_none() {
                // Sans numéro, il vient de Rust, pas du système.
                tr!(
                    lang,
                    "message technique : {message}",
                    "technical message: {message}"
                )
            } else if cfg!(windows) {
                tr!(
                    lang,
                    "message de Windows{number} : {message}",
                    "Windows message{number}: {message}"
                )
            } else {
                tr!(
                    lang,
                    "message du système{number} : {message}",
                    "system message{number}: {message}"
                )
            }
        }
        Detail::Noted(text) => tr!(
            lang,
            "noté au journal : {}",
            "as noted in the journal: {}",
            visible(text)
        ),
    }
}

/// Le français de ce texte est aussi ce que le journal garde : le changer changerait son
/// format (test `noted_texts_never_change`).
pub fn cause(lang: Lang, cause: &Cause) -> String {
    worded(lang, cause, visible, detail)
}

/// Comme `detail`, sans rien échapper ni annoncer : pour le JSON, qui a son propre
/// échappement, et pour le journal.
pub fn raw_detail(lang: Lang, detail: &Detail) -> String {
    match detail {
        Detail::Zaki(cause) => worded(lang, cause, str::to_owned, raw_detail),
        Detail::System { message, code } => Detail::joined(message, *code),
        Detail::Noted(text) => text.clone(),
    }
}

fn worded(
    lang: Lang,
    cause: &Cause,
    shown: fn(&str) -> String,
    detail: fn(Lang, &Detail) -> String,
) -> String {
    let path = |path: &Path| shown(&path.display().to_string());
    match cause {
        Cause::FolderOnOtherVolume(folder) => tr!(
            lang,
            "{} est sur un autre volume",
            "{} is on another volume",
            path(folder)
        ),
        Cause::FolderMoved(folder) => tr!(
            lang,
            "{} a été déplacé ou remplacé",
            "{} has been moved or replaced",
            path(folder)
        ),
        Cause::FolderNotLocked(folder) => tr!(
            lang,
            "{} n'est plus le dossier verrouillé",
            "{} is no longer the locked folder",
            path(folder)
        ),
        Cause::FolderOfOther(folder) => tr!(
            lang,
            "dossier d'un autre utilisateur : {}",
            "folder of another user: {}",
            path(folder)
        ),
        Cause::NotAFolder(folder) => tr!(
            lang,
            "pas un dossier ordinaire : {}",
            "not an ordinary folder: {}",
            path(folder)
        ),
        Cause::NotAFile(file) => tr!(
            lang,
            "pas un fichier ordinaire : {}",
            "not an ordinary file: {}",
            path(file)
        ),
        Cause::DanglingLink(link) => {
            tr!(
                lang,
                "lien vers rien : {}",
                "link to nothing: {}",
                path(link)
            )
        }
        Cause::NoAncestor => tr!(lang, "aucun ancêtre existant", "no existing folder above"),
        Cause::NoTempFolder => tr!(
            lang,
            "dossier temporaire inconnu du système",
            "temporary folder unknown to the system"
        ),
        Cause::DateOutOfRange => tr!(lang, "date hors limites", "date out of range"),
        Cause::FutureDate => tr!(
            lang,
            "date de modification dans le futur",
            "modified date in the future"
        ),
        Cause::ChangedDuringScan => {
            tr!(lang, "changé pendant l'analyse", "changed during the scan")
        }
        Cause::LinksUnknown => tr!(
            lang,
            "nombre de liens physiques inconnu",
            "number of hard links unknown"
        ),
        Cause::InvalidName(name) => tr!(
            lang,
            "nom invalide pour un renommage : {}",
            "invalid name for a rename: {}",
            shown(name)
        ),
        Cause::NameTooLong => tr!(lang, "nom trop long", "name too long"),
        Cause::NoSafeRename => self::failure(lang, &Failure::Unsupported),
        Cause::RenameRefused(reason) => tr!(
            lang,
            "renommage impossible ({})",
            "cannot rename ({})",
            ignore_reason(lang, *reason)
        ),
        Cause::UnexpectedStatus(status) => tr!(
            lang,
            "NTSTATUS inattendu : {status:#x}",
            "unexpected NTSTATUS: {status:#x}"
        ),
        Cause::NoImmediateDeletion => tr!(
            lang,
            "suppression immédiate non prise en charge par ce système de fichiers",
            "immediate deletion is not supported by this file system"
        ),
        Cause::HistoryUnusable => tr!(
            lang,
            "son historique est trop long ou n'est pas un fichier ordinaire",
            "its history is too long or is not an ordinary file"
        ),
        Cause::JournalBroken => tr!(
            lang,
            "journal en échec : plus aucun ajout",
            "journal failed: nothing more is added"
        ),
        Cause::JournalTouched => tr!(
            lang,
            "journal modifié par un autre programme",
            "journal changed by another program"
        ),
        Cause::JournalLost(error) => tr!(
            lang,
            "journal devenu illisible ({}) pendant la purge",
            "journal became unreadable ({}) during the purge",
            detail(lang, error)
        ),
        Cause::JournalReplaced => tr!(
            lang,
            "journal remplacé pendant la purge",
            "journal replaced during the purge"
        ),
        Cause::JournalModified => tr!(
            lang,
            "journal modifié pendant la purge",
            "journal changed during the purge"
        ),
        Cause::JournalUnreadable(error) => tr!(
            lang,
            "journal illisible : {}",
            "journal unreadable: {}",
            detail(lang, error)
        ),
        Cause::JournalInvalid(line) => tr!(
            lang,
            "journal invalide à la ligne {line}",
            "journal invalid at line {line}"
        ),
        Cause::JournalNewer(line) => tr!(
            lang,
            "journal d'une version plus récente (ligne {line} inconnue)",
            "journal from a newer version (line {line} unknown)"
        ),
        Cause::JournalNotAFile => tr!(
            lang,
            "journal : pas un fichier ordinaire",
            "journal: not an ordinary file"
        ),
        Cause::JournalInconsistent(record) => tr!(
            lang,
            "journal incohérent (enregistrement {record})",
            "journal inconsistent (record {record})"
        ),
        Cause::UnknownExecution(name) => tr!(
            lang,
            "exécution inconnue : {}",
            "unknown run: {}",
            shown(name)
        ),
        Cause::FilesUnreadable(error) => tr!(
            lang,
            "dossier des fichiers illisible : {}",
            "files folder unreadable: {}",
            detail(lang, error)
        ),
        Cause::NoFreeNumber => tr!(
            lang,
            "plus aucun numéro d'exécution libre",
            "no run number left"
        ),
        Cause::OutsideRoot => tr!(
            lang,
            "hors de la racine acceptée",
            "outside the accepted root"
        ),
        Cause::RealPathOutsideRoot => tr!(
            lang,
            "chemin réel hors de la racine",
            "real path outside the root"
        ),
        Cause::RealPathChanged => tr!(
            lang,
            "le chemin réel du dossier a changé",
            "the real path of the folder has changed"
        ),
        Cause::FolderReplaced => tr!(
            lang,
            "un lien ou un fichier à la place d'un dossier",
            "a link or a file in place of a folder"
        ),
        Cause::NotFound => tr!(lang, "introuvable", "not found"),
        Cause::NotAFileInQuarantine => tr!(
            lang,
            "pas un fichier ordinaire en quarantaine",
            "not an ordinary file in quarantine"
        ),
        Cause::AbsentFromQuarantine => {
            tr!(lang, "absent de la quarantaine", "missing from quarantine")
        }
        Cause::MissingFromQuarantine => tr!(
            lang,
            "introuvable en quarantaine",
            "not found in quarantine"
        ),
        Cause::ReplacedInQuarantine => tr!(
            lang,
            "un dossier ou un lien a pris sa place en quarantaine",
            "a folder or a link has taken its place in quarantine"
        ),
        Cause::OtherPurgePlan => tr!(
            lang,
            "approbation d'un autre plan de purge",
            "approval of another purge plan"
        ),
        Cause::StillVisible => tr!(
            lang,
            "encore visible après sa destruction",
            "still visible after its deletion"
        ),
        Cause::GoneAfterFailure => tr!(
            lang,
            "destruction en échec, mais plus rien en quarantaine",
            "deletion failed, but nothing is left in quarantine"
        ),
    }
}

/// « 9 012 fichiers », « 9,012 files ».
pub fn files(lang: Lang, count: usize) -> String {
    let count_text = grouped(lang, count);
    match (lang, count) {
        (Lang::Fr, 0 | 1) | (Lang::En, 1) => tr!(lang, "{count_text} fichier", "{count_text} file"),
        _ => tr!(lang, "{count_text} fichiers", "{count_text} files"),
    }
}

/// Chiffres groupés par trois : « 9 012 », « 9,012 ».
pub fn grouped(lang: Lang, count: usize) -> String {
    let separator = match lang {
        Lang::Fr => ' ',
        Lang::En => ',',
    };
    let digits = count.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(separator);
        }
        text.push(digit);
    }
    text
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
    pub fn line(&self, lang: Lang) -> String {
        tr!(
            lang,
            "{}, taille {}, {}",
            "{}, size {}, {}",
            files(lang, self.count),
            format_size(lang, self.size),
            disk_space(lang, self.space, self.at_least)
        )
    }

    pub fn linked_line(&self, lang: Lang) -> String {
        if self.linked == 0 {
            return String::new();
        }
        tr!(
            lang,
            "Dont {} avec un autre lien physique, qui garde le contenu.\n",
            "Including {} with another hard link, which keeps the content.\n",
            files(lang, self.linked)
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
pub fn issue_label(lang: Lang, kind: &IssueKind) -> String {
    match kind {
        IssueKind::PermissionDenied => tr!(lang, "accès refusé", "access denied"),
        IssueKind::Vanished => tr!(
            lang,
            "fichier disparu pendant le scan",
            "file gone during the scan"
        ),
        IssueKind::RootNotAllowed => tr!(lang, "racine non autorisée", "root not allowed"),
        IssueKind::ProtectedRoot => tr!(lang, "racine protégée", "protected root"),
        IssueKind::InvalidProtectedPath(entry) => tr!(
            lang,
            "liste protégée invalide : {}",
            "invalid protected list: {}",
            display_path(&entry.0)
        ),
        IssueKind::UnresolvedRoot => tr!(
            lang,
            "dossier temporaire introuvable",
            "temporary folder not found"
        ),
        IssueKind::Evaluation(EvaluationIssue::FutureTimestamp) => {
            tr!(lang, "date dans le futur", "date in the future")
        }
        IssueKind::Evaluation(EvaluationIssue::ProtectedTarget) => {
            tr!(lang, "cible protégée", "protected target")
        }
        IssueKind::Skipped(_) => tr!(lang, "règle écartée", "rule skipped"),
        IssueKind::Other(message) => tr!(
            lang,
            "problème inattendu : {}",
            "unexpected problem: {}",
            detail(lang, message)
        ),
    }
}

/// Pourquoi la quarantaine ne peut pas servir.
pub fn unavailable(lang: Lang, error: &QuarantineUnavailable) -> String {
    match error {
        QuarantineUnavailable::Locked => tr!(
            lang,
            "La quarantaine est utilisée par une autre commande zaki.",
            "The quarantine is in use by another zaki command."
        ),
        QuarantineUnavailable::Io(detail) => tr!(
            lang,
            "Quarantaine inaccessible : {}",
            "Quarantine not accessible: {}",
            self::detail(lang, detail)
        ),
        QuarantineUnavailable::Refused(refused) => quarantine_refused(lang, refused),
    }
}

fn quarantine_refused(lang: Lang, refused: &QuarantineRefused) -> String {
    let (why, path) = match refused {
        QuarantineRefused::Unresolved => {
            return tr!(
                lang,
                "Quarantaine refusée : dossier personnel ou temporaire introuvable.",
                "Quarantine refused: home or temporary folder not found."
            );
        }
        QuarantineRefused::NotComparable(path) => (
            tr!(lang, "chemin non comparable", "path cannot be compared"),
            path,
        ),
        QuarantineRefused::OutsideHome(path) => (
            tr!(lang, "hors du dossier personnel", "outside the home folder"),
            path,
        ),
        QuarantineRefused::OverlapsRoot(path) => (
            tr!(
                lang,
                "chevauche une racine nettoyée",
                "overlaps a cleaned root"
            ),
            path,
        ),
        QuarantineRefused::UnderTemp(path) => (
            tr!(
                lang,
                "sous le dossier temporaire",
                "inside the temporary folder"
            ),
            path,
        ),
        QuarantineRefused::NotADirectory(path) => (
            tr!(lang, "pas un dossier ordinaire", "not an ordinary folder"),
            path,
        ),
        QuarantineRefused::Moved(path) => (
            tr!(
                lang,
                "déplacée pendant le contrôle",
                "moved during the check"
            ),
            path,
        ),
        QuarantineRefused::OwnedByOther(path) => (
            tr!(
                lang,
                "appartient à un autre utilisateur",
                "belongs to another user"
            ),
            path,
        ),
        QuarantineRefused::OpenToOthers(path) => (
            tr!(
                lang,
                "ouverte au groupe ou aux autres",
                "open to the group or to others"
            ),
            path,
        ),
        QuarantineRefused::Io(path, detail) => {
            return tr!(
                lang,
                "Quarantaine refusée ({}) : {}",
                "Quarantine refused ({}): {}",
                display_path(path),
                self::detail(lang, detail)
            );
        }
    };
    tr!(
        lang,
        "Quarantaine refusée, {why} : {}",
        "Quarantine refused, {why}: {}",
        display_path(path)
    )
}

/// Taille pour l'interface, comme l'Explorateur de Windows : unités binaires nommées
/// « Ko », « Mo », « Go » (« KB », « MB », « GB »), une décimale sous 10, espace insécable.
pub fn screen_size(lang: Lang, bytes: u64) -> String {
    const UNITS: [[&str; 2]; 5] = [
        ["o", "B"],
        ["Ko", "KB"],
        ["Mo", "MB"],
        ["Go", "GB"],
        ["To", "TB"],
    ];
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023,5 s'arrondirait en « 1024 » : on passe à l'unité suivante.
    while value >= 1023.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    // 9,95 s'arrondirait en « 10,0 ».
    let decimals = usize::from(unit > 0 && value < 9.95);
    let text = format!("{value:.decimals$}\u{a0}{}", lang.pick(UNITS[unit]));
    decimal(lang, text)
}

/// Pourquoi un navigateur, ou une partie de ses profils, est laissé. Aucun nom de profil.
pub fn browser_reason(lang: Lang, reason: &BrowserSkip) -> String {
    match reason {
        BrowserSkip::BrowserOpen => tr!(
            lang,
            "navigateur ouvert, peut-être sans fenêtre visible",
            "browser open, perhaps with no visible window"
        ),
        BrowserSkip::ProcessesUnreadable => tr!(
            lang,
            "impossible de savoir si le navigateur est ouvert",
            "cannot tell whether the browser is open"
        ),
        BrowserSkip::ProfileList(why) => tr!(
            lang,
            "liste des profils {}",
            "profile list {}",
            profile_list(lang, why, detail)
        ),
        BrowserSkip::ProfilesElsewhere(1) => tr!(
            lang,
            "1 profil rangé ailleurs, laissé tel quel",
            "1 profile stored elsewhere, left as is"
        ),
        BrowserSkip::ProfilesElsewhere(n) => tr!(
            lang,
            "{n} profils rangés ailleurs, laissés tels quels",
            "{n} profiles stored elsewhere, left as is"
        ),
        BrowserSkip::ProfilesUnlisted(1) => tr!(
            lang,
            "1 dossier absent de la liste des profils, avec un cache, un lien ou un élément illisible, laissé tel quel",
            "1 folder missing from the profile list, with a cache, a link or an unreadable item, left as is"
        ),
        BrowserSkip::ProfilesUnlisted(n) => tr!(
            lang,
            "{n} dossiers absents de la liste des profils, avec un cache, un lien ou un élément illisible, laissés tels quels",
            "{n} folders missing from the profile list, with a cache, a link or an unreadable item, left as is"
        ),
        BrowserSkip::IndexMissing => tr!(
            lang,
            "index du cache absent ou illisible, cache laissé tel quel",
            "cache index missing or unreadable, cache left as is"
        ),
    }
}

/// Ce qui ne va pas dans la liste des profils : la suite de « liste des profils ».
pub fn profile_list(
    lang: Lang,
    problem: &ProfileListProblem,
    detail: fn(Lang, &Detail) -> String,
) -> String {
    match problem {
        ProfileListProblem::Absent => tr!(lang, "absente", "missing"),
        ProfileListProblem::Unreadable(error) => tr!(
            lang,
            "illisible ({})",
            "unreadable ({})",
            detail(lang, error)
        ),
        ProfileListProblem::Replaced => tr!(
            lang,
            "remplacée par un lien ou un dossier",
            "replaced by a link or a folder"
        ),
        ProfileListProblem::TooBig => tr!(lang, "trop grande", "too big"),
        ProfileListProblem::Empty => tr!(lang, "vide", "empty"),
        ProfileListProblem::UnknownFormat => {
            tr!(lang, "de format inconnu", "in an unknown format")
        }
        ProfileListProblem::TooLong => tr!(lang, "trop longue", "too long"),
    }
}

/// Pourquoi un fichier d'un cache de navigateur est laissé où il est.
pub fn cache_left(lang: Lang, left: &CacheLeft) -> String {
    match left {
        CacheLeft::Skipped(SkipReason::Absent) => {
            tr!(lang, "dossier de cache absent", "cache folder missing")
        }
        CacheLeft::Skipped(SkipReason::NotAFolder) => tr!(
            lang,
            "lien, jonction ou fichier à la place d'un dossier du cache",
            "link, junction or file in place of a cache folder"
        ),
        CacheLeft::Skipped(SkipReason::Unreadable(error)) => tr!(
            lang,
            "dossier de cache illisible ({})",
            "cache folder unreadable ({})",
            detail(lang, error)
        ),
        // Jamais rendu pour un navigateur : aucune variable ne le déplace.
        CacheLeft::Skipped(SkipReason::Moved { .. }) => {
            tr!(lang, "dossier inutilisable", "folder not usable")
        }
        CacheLeft::Skipped(SkipReason::Browser(reason)) => browser_reason(lang, reason),
        CacheLeft::IndexBlocked => tr!(
            lang,
            "l'index de ce cache n'a pas pu être déplacé",
            "the index of this cache could not be moved"
        ),
        CacheLeft::PartlyPurged => tr!(
            lang,
            "une partie de ce cache a déjà été supprimée : le reste ne peut plus être remis en place, vous pouvez le supprimer",
            "part of this cache has already been deleted: the rest can no longer be put back, you can delete it"
        ),
        CacheLeft::Incomplete => tr!(
            lang,
            "ce cache n'est plus entier, ou a changé",
            "this cache is no longer complete, or has changed"
        ),
        CacheLeft::Newer => tr!(
            lang,
            "une mise de côté plus récente a déjà pris ce cache : cette copie plus ancienne ne peut plus être remise en place",
            "this cache has been set aside again since: this older copy can no longer be put back"
        ),
        CacheLeft::NewerUnreadable => tr!(
            lang,
            "les mises de côté plus récentes n'ont pas toutes pu être lues : dans le doute, ce cache n'est pas remis en place ; réessayez, et si cela se répète, gardez-les toutes",
            "some of what was set aside more recently could not be read: to be safe, this cache is not put back; try again, and if it keeps happening, keep all of it"
        ),
        CacheLeft::Rebuilt => tr!(
            lang,
            "le navigateur a déjà refait ce cache",
            "the browser has already rebuilt this cache"
        ),
        CacheLeft::Stopped => tr!(
            lang,
            "un autre fichier de ce cache n'a pas pu être remis en place",
            "another file of this cache could not be put back"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::Lang::{En, Fr};

    #[test]
    fn counts_are_grouped_by_thousands() {
        for (count, fr, en) in [
            (0, "0 fichier", "0 files"),
            (1, "1 fichier", "1 file"),
            (999, "999 fichiers", "999 files"),
            (9_053, "9 053 fichiers", "9,053 files"),
            (1_234_567, "1 234 567 fichiers", "1,234,567 files"),
        ] {
            assert_eq!((files(Fr, count), files(En, count)), (fr.into(), en.into()));
        }
    }

    const KIO: u64 = 1024;
    const MIO: u64 = 1024 * KIO;
    const GIO: u64 = 1024 * MIO;

    #[test]
    fn screen_sizes_read_like_windows() {
        for (bytes, fr, en) in [
            (0, "0 o", "0 B"),
            (1023, "1023 o", "1023 B"),
            (KIO, "1,0 Ko", "1.0 KB"),
            (10 * KIO - 1, "10 Ko", "10 KB"),
            (310 * MIO, "310 Mo", "310 MB"),
            (GIO - 1, "1,0 Go", "1.0 GB"),
            (GIO * 17 / 10, "1,7 Go", "1.7 GB"),
            (5000 * 1024 * GIO, "5000 To", "5000 TB"),
        ] {
            let shown = |text: &str| text.replace(' ', "\u{a0}");
            assert_eq!(screen_size(Fr, bytes), shown(fr));
            assert_eq!(screen_size(En, bytes), shown(en));
        }
    }

    #[test]
    fn command_sizes_name_their_binary_unit() {
        for (bytes, fr, en) in [
            (1023, "1023 o", "1023 B"),
            (KIO, "1,0 Kio", "1.0 KiB"),
            (GIO * 17 / 10, "1,7 Gio", "1.7 GiB"),
        ] {
            assert_eq!(format_size(Fr, bytes), fr);
            assert_eq!(format_size(En, bytes), en);
        }
    }

    #[test]
    fn reminder_says_when_a_space_is_unknown() {
        let said = reminder(Fr, "640 Mo", true);
        assert!(said.starts_with("640 Mo au moins sont de côté"), "{said}");
        let said = reminder(En, "640 MB", true);
        assert!(
            said.starts_with("At least 640 MB has been set aside"),
            "{said}"
        );
    }

    #[test]
    fn tally_is_told_in_both_languages() {
        let mut tally = Tally::default();
        tally.add(KIO, Some(1), Some(2 * KIO));
        tally.add(KIO, Some(2), Some(KIO));
        tally.add(KIO, Some(1), None);
        assert_eq!(
            tally.line(Fr),
            "3 fichiers, taille 3,0 Kio, place sur le disque au moins 2,0 Kio"
        );
        assert_eq!(
            tally.line(En),
            "3 files, size 3.0 KiB, space on disk at least 2.0 KiB"
        );
        assert_eq!(
            tally.linked_line(En),
            "Including 1 file with another hard link, which keeps the content.\n"
        );
    }

    /// Une phrase avec le détail d'un problème, et un nom invisible qui reste échappé.
    #[test]
    fn reasons_keep_their_details_in_both_languages() {
        let io = Failure::Io(Detail::Noted("x\n".into()));
        assert_eq!(
            failure(Fr, &io),
            "erreur d'entrée-sortie : noté au journal : x\\u{a}"
        );
        assert_eq!(
            failure(En, &io),
            "input/output error: as noted in the journal: x\\u{a}"
        );
        let refused = QuarantineUnavailable::Refused(QuarantineRefused::OutsideHome("q".into()));
        assert_eq!(
            unavailable(Fr, &refused),
            "Quarantaine refusée, hors du dossier personnel : q"
        );
        assert_eq!(
            unavailable(En, &refused),
            "Quarantine refused, outside the home folder: q"
        );
        for (count, text) in [
            (1, "1 profile stored elsewhere, left as is"),
            (2, "2 profiles stored elsewhere, left as is"),
        ] {
            assert_eq!(
                browser_reason(En, &BrowserSkip::ProfilesElsewhere(count)),
                text
            );
        }
    }
}
