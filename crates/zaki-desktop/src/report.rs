//! Le compte rendu d'une opération : ce qui a réussi, ce qui ne l'a pas été et pourquoi.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zaki_application::text::{self, browser_reason, cache_left, detail, display_path};
use zaki_application::{
    BrowserSkip, CacheLeft, EntryKind, ItemResult, Lang, NotPurgeable, PurgeResult, RestoreResult,
    SkipReason,
};
use zaki_domain::{Detail, ElementStatus, Failure, IgnoreReason, RuleId};

use crate::files::{DETAILS, Shown, screen_files};
use crate::words::words;

/// Une phrase, pour un fichier et pour plusieurs.
#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    one: String,
    many: String,
}

impl Note {
    fn new(one: &str, many: &str) -> Self {
        Self {
            one: one.into(),
            many: many.into(),
        }
    }

    fn same(text: String) -> Self {
        Self {
            one: text.clone(),
            many: text,
        }
    }

    fn then(self, next: &Self) -> Self {
        Self {
            one: format!("{} {}", self.one, next.one),
            many: format!("{} {}", self.many, next.many),
        }
    }
}

/// Un fichier dont le rapport a quelque chose à dire.
pub struct Noted {
    pub path: PathBuf,
    pub size: Option<u64>,
    pub note: Note,
    /// Il n'est pas là où on l'attendait. Sinon, simple information.
    pub problem: bool,
}

impl Noted {
    pub fn text(&self) -> &str {
        &self.note.one
    }

    pub fn shown(&self) -> Shown<'_> {
        Shown {
            path: &self.path,
            size: self.size,
            note: Some(&self.note.one),
        }
    }
}

/// Les mots d'une opération : « supprimé », « supprimés », « Suppression incomplète ».
pub struct Verb {
    pub one: &'static str,
    pub many: &'static str,
    pub incomplete: &'static str,
}

pub struct Report {
    /// Le texte pour la page.
    pub view: Value,
    /// Les fichiers à signaler, les problèmes d'abord.
    pub others: Vec<Noted>,
    /// Les problèmes qui touchent des fichiers déjà mis de côté.
    pub alerts: Vec<String>,
}

impl Report {
    /// Un seul problème ou un arrêt, et le titre ne dit plus que c'est réussi.
    pub fn new(
        verb: &Verb,
        done: usize,
        size: Option<String>,
        mut others: Vec<Noted>,
        stopped: Option<&Detail>,
        alerts: Vec<String>,
    ) -> Self {
        others.sort_by_key(|other| !other.problem);
        let problem = stopped.is_some() || others.iter().any(|other| other.problem);
        let count = match done {
            0 => format!("Aucun fichier {}", verb.one),
            1 => format!("{} {}", screen_files(done), verb.one),
            _ => format!("{} {}", screen_files(done), verb.many),
        };
        let partial = problem && done > 0;
        let view = json!({
            "state": "report",
            "title": if partial { verb.incomplete } else { &count },
            "done": partial.then_some(&count),
            "size": size.filter(|_| done > 0),
            "problem": problem,
            "stopped": stopped.map(|reason| {
                // Les fichiers pas traités, s'il y en a, sont dits dans les raisons.
                format!("Tout s'est arrêté : {}.", detail(Lang::Fr, reason))
            }),
            "reasons": reasons(&others),
            "others": others.len(),
        });
        Self {
            view,
            others,
            alerts,
        }
    }
}

/// Chaque raison une fois, avec son nombre de fichiers.
fn reasons(others: &[Noted]) -> Vec<Value> {
    let mut counts: Vec<(&Noted, usize)> = Vec::new();
    for other in others {
        if let Some((_, count)) = counts.iter_mut().find(|(o, _)| o.note == other.note) {
            *count += 1;
        } else if counts.len() < DETAILS {
            counts.push((other, 1)); // le reste se lit dans la liste
        }
    }
    let line = |(other, count): (&Noted, usize)| {
        let Note { one, many } = &other.note;
        let text = if count > 1 { many } else { one };
        json!({
            "text": format!("{} : {}", screen_files(count), uncapitalized(text)),
            "problem": other.problem,
        })
    };
    counts.into_iter().map(line).collect()
}

fn uncapitalized(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(char::to_lowercase);
    first.into_iter().flatten().chain(chars).collect()
}

/// Ce que devient un fichier du plan : est-il de côté, et ce qu'il faut en dire.
pub fn set_aside(result: &ItemResult, rule: &RuleId) -> (bool, Option<Note>) {
    let stays = Note::new("Il reste à sa place.", "Ils restent à leur place.");
    let note = match result {
        ItemResult::Done => return (true, None),
        ItemResult::KeptModified => {
            let note = Note::new(
                "Modifié pendant le déplacement. Il est de côté tel quel.",
                "Modifiés pendant le déplacement. Ils sont de côté tels quels.",
            );
            return (true, Some(note));
        }
        ItemResult::Ignored(IgnoreReason::Changed) => Note::new(
            "Il a changé depuis l'analyse.",
            "Ils ont changé depuis l'analyse.",
        )
        .then(&stays),
        ItemResult::Ignored(IgnoreReason::Vanished) => Note::new(
            "Il a disparu depuis l'analyse.",
            "Ils ont disparu depuis l'analyse.",
        ),
        ItemResult::Ignored(IgnoreReason::Protected) => Note::new(
            "Il est maintenant protégé ou derrière un lien.",
            "Ils sont maintenant protégés ou derrière un lien.",
        )
        .then(&stays),
        ItemResult::Ignored(IgnoreReason::NoLongerSelected) => {
            Note::new("Il n'est plus à nettoyer.", "Ils ne sont plus à nettoyer.").then(&stays)
        }
        ItemResult::PutBack => Note::new(
            "Il a changé pendant le déplacement. Il a été remis à sa place.",
            "Ils ont changé pendant le déplacement. Ils ont été remis à leur place.",
        ),
        // Pas « sa place » : c'est la destination, dans la quarantaine, qui est prise.
        ItemResult::Failed(Failure::Occupied) => {
            Note::same("L'emplacement prévu est déjà occupé.".into()).then(&stays)
        }
        ItemResult::Failed(failure) => cause(failure).then(&stays),
        ItemResult::Missing => Note::new(
            "Introuvable après le déplacement.",
            "Introuvables après le déplacement.",
        ),
        ItemResult::KeptSubstitute { in_quarantine } => Note::same(substitute(in_quarantine)),
        ItemResult::Undecided => unconfirmed(),
        ItemResult::CacheLeft(left) => {
            let text = match (left, words(rule)) {
                (
                    CacheLeft::Skipped(SkipReason::Browser(BrowserSkip::BrowserOpen)),
                    Some(words),
                ) => {
                    format!("Le navigateur {} a été ouvert entre-temps.", words.tool)
                }
                (_, Some(words)) => {
                    format!("{} laissé : {}.", words.name, cache_left(Lang::Fr, left))
                }
                (_, None) => format!("Cache laissé : {}.", cache_left(Lang::Fr, left)),
            };
            Note::same(text).then(&stays)
        }
        ItemResult::NotStarted => Note::new("Pas traité.", "Pas traités.").then(&stays),
    };
    (false, Some(note))
}

/// Ce que devient un fichier remis en place : l'est-il, et ce qu'il faut en dire.
pub fn put_back(
    result: &RestoreResult,
    rule: &RuleId,
    in_quarantine: &Path,
) -> (bool, Option<Note>) {
    let stays = Note::new("Il reste de côté.", "Ils restent de côté.");
    let note = match result {
        RestoreResult::Restored { modified: false } => return (true, None),
        RestoreResult::Restored { modified: true } => {
            let note = Note::new(
                "Modifié depuis sa mise de côté. Il est remis en place tel quel.",
                "Modifiés depuis leur mise de côté. Ils sont remis en place tels quels.",
            );
            return (true, Some(note));
        }
        // Réglés avant : rien à en dire.
        RestoreResult::AlreadyRestored
        | RestoreResult::SubstituteRemoved
        | RestoreResult::NotRestorable(
            ElementStatus::NotMoved
            | ElementStatus::Restored
            | ElementStatus::InQuarantine { .. }
            | ElementStatus::Purged { .. },
        ) => return (false, None),
        RestoreResult::Refused => {
            Note::same("Le dossier d'origine n'est plus un dossier que Zaki nettoie.".into())
                .then(&stays)
        }
        RestoreResult::RootGone { expected, reason } => {
            let why = match reason {
                SkipReason::Absent => "n'existe plus".to_owned(),
                SkipReason::Moved { variable } => format!("a été changé par {variable}"),
                SkipReason::NotAFolder => "est devenu un lien ou un fichier".to_owned(),
                SkipReason::Unreadable(error) => {
                    format!("est illisible ({})", detail(Lang::Fr, error))
                }
                SkipReason::Browser(reason) => {
                    format!("est laissé tel quel ({})", browser_reason(Lang::Fr, reason))
                }
            };
            let expected = display_path(expected);
            Note::same(format!("Le dossier d'origine, {expected}, {why}.")).then(&stays)
        }
        RestoreResult::CacheLeft(left) => {
            let text = match (left, words(rule)) {
                (
                    CacheLeft::Skipped(SkipReason::Browser(BrowserSkip::BrowserOpen)),
                    Some(words),
                ) => format!(
                    "Le navigateur {} est ouvert, peut-être sans fenêtre visible. Quittez-le, \
                     puis réessayez.",
                    words.tool
                ),
                (CacheLeft::Rebuilt, Some(words)) => format!(
                    "Le navigateur {} a déjà refait ce cache : l'ancien n'est pas remis en place.",
                    words.tool
                ),
                (CacheLeft::PartlyPurged, Some(words)) => format!(
                    "{} Le reste ne peut plus être remis en place.",
                    words.partly_deleted()
                ),
                (_, Some(words)) => {
                    format!("{} laissé : {}.", words.name, cache_left(Lang::Fr, left))
                }
                (_, None) => format!("Cache laissé : {}.", cache_left(Lang::Fr, left)),
            };
            Note::same(text).then(&stays)
        }
        RestoreResult::Failed(failure) => cause(failure).then(&stays),
        RestoreResult::Missing | RestoreResult::NotRestorable(ElementStatus::Missing) => missing(),
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => {
            Note::same(substitute(in_quarantine))
        }
        RestoreResult::Interrupted
        | RestoreResult::NotRestorable(
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. },
        ) => unconfirmed(),
        RestoreResult::NotStarted => Note::new("Pas traité.", "Pas traités.").then(&stays),
    };
    (false, Some(note))
}

/// Ce que devient un fichier à supprimer : l'est-il, et ce qu'il faut en dire. `kind` : ce
/// qui se trouve maintenant à sa place dans la quarantaine.
pub fn deleted(
    result: &PurgeResult,
    in_quarantine: &Path,
    kind: EntryKind,
) -> (bool, Option<Note>) {
    let stays = Note::new("Il reste de côté.", "Ils restent de côté.");
    let note = match result {
        PurgeResult::Purged { links: 2.., .. } => {
            let note = Note::new(
                "Il existe aussi ailleurs : sa suppression n'a rien libéré.",
                "Ils existent aussi ailleurs : leur suppression n'a rien libéré.",
            );
            return (true, Some(note));
        }
        PurgeResult::Purged { .. } => return (true, None),
        PurgeResult::Ignored(_) => Note::new(
            "Il a changé depuis l'ouverture de la boîte.",
            "Ils ont changé depuis l'ouverture de la boîte.",
        )
        .then(&stays),
        PurgeResult::Failed(failure) => match kind {
            EntryKind::File | EntryKind::Unreadable => cause(failure).then(&stays),
            EntryKind::Nothing => missing(),
            _ => Note::same(substitute(in_quarantine)),
        },
        PurgeResult::Undecided => {
            Note::same("Suppression non confirmée. Regardez dans « Mis de côté ».".into())
        }
        PurgeResult::NotStarted => Note::new("Pas traité.", "Pas traités.").then(&stays),
    };
    (false, Some(note))
}

/// Pourquoi un fichier de côté n'entre pas dans la boîte. `None` : déjà réglé, ou resté à
/// sa place.
pub fn not_deletable(reason: &NotPurgeable, in_quarantine: &Path) -> Option<Note> {
    let place = display_path(in_quarantine);
    let note = match reason {
        NotPurgeable::OtherFile => Note::same(format!(
            "Ce n'est pas le fichier mis de côté : laissé tel quel ({place})."
        )),
        NotPurgeable::Substitute => Note::same(substitute(in_quarantine)),
        NotPurgeable::Unreadable(error) => Note::same(format!(
            "Illisible ({}) : laissé tel quel.",
            detail(Lang::Fr, error)
        )),
        NotPurgeable::Missing | NotPurgeable::NotInQuarantine(ElementStatus::Missing) => missing(),
        NotPurgeable::SubstituteRemoved
        | NotPurgeable::AlreadyPurged
        | NotPurgeable::NotInQuarantine(_) => return None,
    };
    Some(note)
}

fn missing() -> Note {
    Note::new(
        "Introuvable parmi les fichiers mis de côté.",
        "Introuvables parmi les fichiers mis de côté.",
    )
}

fn unconfirmed() -> Note {
    Note::same("Déplacement non confirmé. Regardez dans « Mis de côté ».".into())
}

pub fn substitute(in_quarantine: &Path) -> String {
    format!(
        "Un dossier ou un lien a pris la place d'un fichier pendant le déplacement. À vérifier à la main : {}",
        display_path(in_quarantine)
    )
}

fn cause(failure: &Failure) -> Note {
    match failure {
        Failure::Locked => Note::new("Un programme l'utilise.", "Un programme les utilise."),
        Failure::PermissionDenied => Note::same("Accès refusé.".into()),
        Failure::OtherVolume => Note::new(
            "Il est sur un autre disque.",
            "Ils sont sur un autre disque.",
        ),
        Failure::Occupied => Note::new(
            "Un autre fichier a pris sa place.",
            "D'autres fichiers ont pris leur place.",
        ),
        Failure::Unsupported => Note::new(
            "Ce disque ne permet pas de le déplacer sans risque.",
            "Ce disque ne permet pas de les déplacer sans risque.",
        ),
        Failure::Io(detail) => Note::same(format!(
            "Erreur du disque ({}).",
            text::detail(Lang::Fr, detail)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tout est traité, mais la fin n'a pas pu être notée : ce n'est pas une réussite, et
    /// rien ne prétend qu'il reste des fichiers.
    #[test]
    fn a_stop_is_never_a_success() {
        let verb = Verb {
            one: "mis de côté",
            many: "mis de côté",
            incomplete: "Mise de côté incomplète",
        };
        let stopped = Detail::Zaki(zaki_domain::Cause::JournalBroken);
        let report = Report::new(&verb, 3, None, Vec::new(), Some(&stopped), Vec::new());
        assert_eq!(report.view["title"], "Mise de côté incomplète");
        assert_eq!(report.view["problem"], true);
        assert_eq!(report.view["done"], "3\u{a0}fichiers mis de côté");
        assert_eq!(
            report.view["stopped"],
            "Tout s'est arrêté : journal en échec : plus aucun ajout."
        );
    }

    /// Introuvable au journal ou sur le disque : la boîte de suppression le dit.
    #[test]
    fn lost_file_is_said_before_deleting() {
        let lost = NotPurgeable::NotInQuarantine(ElementStatus::Missing);
        for reason in [lost, NotPurgeable::Missing] {
            assert!(not_deletable(&reason, Path::new("q")).is_some());
        }
        let back = NotPurgeable::NotInQuarantine(ElementStatus::Restored);
        assert!(not_deletable(&back, Path::new("q")).is_none());
    }
}
