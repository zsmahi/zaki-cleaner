//! Le compte rendu d'une opération : ce qui a réussi, ce qui ne l'a pas été et pourquoi.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use zaki_application::text::{self, browser_reason, cache_left, detail, display_path, unrecorded};
use zaki_application::{
    BrowserSkip, CacheLeft, EntryKind, ItemResult, Lang, NotPurgeable, PurgeResult, RestoreResult,
    SkipReason, tr,
};
use zaki_domain::{Detail, ElementStatus, Failure, IgnoreReason, RuleId};

use crate::aside::Alert;
use crate::files::{DETAILS, Shown, screen_files};
use crate::problem::{self, Act, End, Line, Why};
use crate::words::words;

/// Une phrase, pour un fichier et pour plusieurs.
#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    one: String,
    many: String,
}

impl Note {
    fn new(one: String, many: String) -> Self {
        Self { one, many }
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
    /// Pour le rapport de problème.
    pub why: Why,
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
    pub act: Act,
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
    pub alerts: Vec<Alert>,
    /// Pour le rapport de problème.
    pub facts: Vec<Line>,
}

impl Report {
    /// Un seul problème ou un arrêt, et le titre ne dit plus que c'est réussi.
    pub fn new(
        lang: Lang,
        verb: &Verb,
        done: usize,
        size: Option<String>,
        mut others: Vec<Noted>,
        stopped: Option<&Detail>,
        alerts: Vec<Alert>,
    ) -> Self {
        others.sort_by_key(|other| !other.problem);
        let problem = stopped.is_some() || others.iter().any(|other| other.problem);
        let count = match done {
            0 => tr!(lang, "Aucun fichier {}", "No file {}", verb.one),
            1 => format!("{} {}", screen_files(lang, done), verb.one),
            _ => format!("{} {}", screen_files(lang, done), verb.many),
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
                tr!(lang, "Tout s'est arrêté : {}.", "Everything stopped: {}.", detail(lang, reason))
            }),
            "reasons": reasons(lang, &others),
            "others": others.len(),
        });
        let end = if problem {
            End::Incomplete
        } else {
            End::Complete
        };
        let mut facts = vec![Line::Operation(verb.act, end), Line::Done(done)];
        facts.extend(problem::items(&others));
        facts.extend(stopped.map(|reason| Line::Halted(reason.into())));
        Self {
            view,
            others,
            alerts,
            facts,
        }
    }

    /// Dit que l'historique ne montrera pas l'opération. Ne change rien d'autre au rapport.
    pub fn unrecorded(mut self, lang: Lang, reason: Option<&Detail>) -> Self {
        self.facts
            .extend(reason.map(|reason| Line::Unrecorded(reason.into())));
        self.view["unrecorded"] = json!(reason.map(|reason| unrecorded(lang, reason)));
        self
    }
}

/// Chaque raison une fois, avec son nombre de fichiers.
fn reasons(lang: Lang, others: &[Noted]) -> Vec<Value> {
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
            "text": tr!(lang, "{} : {}", "{}: {}", screen_files(lang, count), uncapitalized(text)),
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
pub fn set_aside(lang: Lang, result: &ItemResult, rule: &RuleId) -> (bool, Option<Note>) {
    let stays = Note::new(
        tr!(lang, "Il reste à sa place.", "It stays in place."),
        tr!(lang, "Ils restent à leur place.", "They stay in place."),
    );
    let note = match result {
        ItemResult::Done => return (true, None),
        ItemResult::KeptModified => {
            let note = Note::new(
                tr!(
                    lang,
                    "Modifié pendant le déplacement. Il est de côté tel quel.",
                    "Changed during the move. It is set aside as it is."
                ),
                tr!(
                    lang,
                    "Modifiés pendant le déplacement. Ils sont de côté tels quels.",
                    "Changed during the move. They are set aside as they are."
                ),
            );
            return (true, Some(note));
        }
        ItemResult::Ignored(IgnoreReason::Changed) => Note::new(
            tr!(
                lang,
                "Il a changé depuis l'analyse.",
                "It has changed since the scan."
            ),
            tr!(
                lang,
                "Ils ont changé depuis l'analyse.",
                "They have changed since the scan."
            ),
        )
        .then(&stays),
        ItemResult::Ignored(IgnoreReason::Vanished) => Note::new(
            tr!(
                lang,
                "Il a disparu depuis l'analyse.",
                "It has disappeared since the scan."
            ),
            tr!(
                lang,
                "Ils ont disparu depuis l'analyse.",
                "They have disappeared since the scan."
            ),
        ),
        ItemResult::Ignored(IgnoreReason::Protected) => Note::new(
            tr!(
                lang,
                "Il est maintenant protégé ou derrière un lien.",
                "It is now protected or behind a link."
            ),
            tr!(
                lang,
                "Ils sont maintenant protégés ou derrière un lien.",
                "They are now protected or behind a link."
            ),
        )
        .then(&stays),
        ItemResult::Ignored(IgnoreReason::NoLongerSelected) => Note::new(
            tr!(
                lang,
                "Il n'est plus à nettoyer.",
                "It no longer needs cleaning up."
            ),
            tr!(
                lang,
                "Ils ne sont plus à nettoyer.",
                "They no longer need cleaning up."
            ),
        )
        .then(&stays),
        ItemResult::PutBack => Note::new(
            tr!(
                lang,
                "Il a changé pendant le déplacement. Il a été remis à sa place.",
                "It changed during the move. It was put back in place."
            ),
            tr!(
                lang,
                "Ils ont changé pendant le déplacement. Ils ont été remis à leur place.",
                "They changed during the move. They were put back in place."
            ),
        ),
        // Pas « sa place » : c'est la destination, dans la quarantaine, qui est prise.
        ItemResult::Failed(Failure::Occupied) => Note::same(tr!(
            lang,
            "L'emplacement prévu est déjà occupé.",
            "The planned location is already taken."
        ))
        .then(&stays),
        ItemResult::Failed(failure) => cause(lang, failure).then(&stays),
        ItemResult::Missing => Note::new(
            tr!(
                lang,
                "Introuvable après le déplacement.",
                "Not found after the move."
            ),
            tr!(
                lang,
                "Introuvables après le déplacement.",
                "Not found after the move."
            ),
        ),
        ItemResult::KeptSubstitute { in_quarantine } => Note::same(substitute(lang, in_quarantine)),
        ItemResult::Undecided => unconfirmed(lang),
        ItemResult::CacheLeft(left) => {
            let text = match (left, words(lang, rule)) {
                (
                    CacheLeft::Skipped(SkipReason::Browser(BrowserSkip::BrowserOpen)),
                    Some(words),
                ) => {
                    tr!(
                        lang,
                        "Le navigateur {} a été ouvert entre-temps.",
                        "The {} browser was opened in the meantime.",
                        words.tool
                    )
                }
                (_, Some(words)) => {
                    tr!(
                        lang,
                        "{} laissé : {}.",
                        "The {} was left: {}.",
                        words.name,
                        cache_left(lang, left)
                    )
                }
                (_, None) => tr!(
                    lang,
                    "Cache laissé : {}.",
                    "Cache left: {}.",
                    cache_left(lang, left)
                ),
            };
            Note::same(text).then(&stays)
        }
        ItemResult::NotStarted => Note::new(
            tr!(lang, "Pas traité.", "Not processed."),
            tr!(lang, "Pas traités.", "Not processed."),
        )
        .then(&stays),
    };
    (false, Some(note))
}

/// Ce que devient un fichier remis en place : l'est-il, et ce qu'il faut en dire.
pub fn put_back(
    lang: Lang,
    result: &RestoreResult,
    rule: &RuleId,
    in_quarantine: &Path,
) -> (bool, Option<Note>) {
    let stays = Note::new(
        tr!(lang, "Il reste de côté.", "It stays set aside."),
        tr!(lang, "Ils restent de côté.", "They stay set aside."),
    );
    let note = match result {
        RestoreResult::Restored { modified: false } => return (true, None),
        RestoreResult::Restored { modified: true } => {
            let note = Note::new(
                tr!(
                    lang,
                    "Modifié depuis sa mise de côté. Il est remis en place tel quel.",
                    "Changed since it was set aside. It is put back as it is."
                ),
                tr!(
                    lang,
                    "Modifiés depuis leur mise de côté. Ils sont remis en place tels quels.",
                    "Changed since they were set aside. They are put back as they are."
                ),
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
        RestoreResult::Refused => Note::same(tr!(
            lang,
            "Le dossier d'origine n'est plus un dossier que Zaki nettoie.",
            "The original folder is no longer a folder that Zaki cleans."
        ))
        .then(&stays),
        RestoreResult::RootGone { expected, reason } => {
            let why = match reason {
                SkipReason::Absent => tr!(lang, "n'existe plus", "no longer exists"),
                SkipReason::Moved { variable } => tr!(
                    lang,
                    "a été changé par {}",
                    "was changed by {}",
                    text::variable(lang, variable)
                ),
                SkipReason::NotAFolder => tr!(
                    lang,
                    "est devenu un lien ou un fichier",
                    "has become a link or a file"
                ),
                SkipReason::Unreadable(error) => {
                    tr!(
                        lang,
                        "est illisible ({})",
                        "cannot be read ({})",
                        detail(lang, error)
                    )
                }
                SkipReason::Browser(reason) => {
                    tr!(
                        lang,
                        "est laissé tel quel ({})",
                        "is left as it is ({})",
                        browser_reason(lang, reason)
                    )
                }
            };
            let expected = display_path(expected);
            Note::same(tr!(
                lang,
                "Le dossier d'origine, {expected}, {why}.",
                "The original folder, {expected}, {why}."
            ))
            .then(&stays)
        }
        RestoreResult::CacheLeft(left) => {
            let text = match (left, words(lang, rule)) {
                (
                    CacheLeft::Skipped(SkipReason::Browser(BrowserSkip::BrowserOpen)),
                    Some(words),
                ) => tr!(
                    lang,
                    "Le navigateur {} est ouvert, peut-être sans fenêtre visible. Quittez-le, puis réessayez.",
                    "The {} browser is open, perhaps with no visible window. Close it completely, then try again.",
                    words.tool
                ),
                (CacheLeft::Rebuilt, Some(words)) => tr!(
                    lang,
                    "Le navigateur {} a déjà refait ce cache : l'ancien n'est pas remis en place.",
                    "The {} browser has already rebuilt this cache: the old one is not put back.",
                    words.tool
                ),
                (CacheLeft::PartlyPurged, Some(words)) => tr!(
                    lang,
                    "{} Le reste ne peut plus être remis en place.",
                    "{} The rest can no longer be put back.",
                    words.partly_deleted(lang)
                ),
                (_, Some(words)) => {
                    tr!(
                        lang,
                        "{} laissé : {}.",
                        "The {} was left: {}.",
                        words.name,
                        cache_left(lang, left)
                    )
                }
                (_, None) => tr!(
                    lang,
                    "Cache laissé : {}.",
                    "Cache left: {}.",
                    cache_left(lang, left)
                ),
            };
            Note::same(text).then(&stays)
        }
        RestoreResult::Failed(failure) => cause(lang, failure).then(&stays),
        RestoreResult::Missing | RestoreResult::NotRestorable(ElementStatus::Missing) => {
            missing(lang)
        }
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => {
            Note::same(substitute(lang, in_quarantine))
        }
        RestoreResult::Interrupted
        | RestoreResult::NotRestorable(
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. },
        ) => unconfirmed(lang),
        RestoreResult::NotStarted => Note::new(
            tr!(lang, "Pas traité.", "Not processed."),
            tr!(lang, "Pas traités.", "Not processed."),
        )
        .then(&stays),
    };
    (false, Some(note))
}

/// Ce que devient un fichier à supprimer : l'est-il, et ce qu'il faut en dire. `kind` : ce
/// qui se trouve maintenant à sa place dans la quarantaine.
pub fn deleted(
    lang: Lang,
    result: &PurgeResult,
    in_quarantine: &Path,
    kind: EntryKind,
) -> (bool, Option<Note>) {
    let stays = Note::new(
        tr!(lang, "Il reste de côté.", "It stays set aside."),
        tr!(lang, "Ils restent de côté.", "They stay set aside."),
    );
    let note = match result {
        PurgeResult::Purged { links: 2.., .. } => {
            let note = Note::new(
                tr!(
                    lang,
                    "Il existe aussi ailleurs : sa suppression n'a rien libéré.",
                    "It also exists elsewhere: deleting it freed nothing."
                ),
                tr!(
                    lang,
                    "Ils existent aussi ailleurs : leur suppression n'a rien libéré.",
                    "They also exist elsewhere: deleting them freed nothing."
                ),
            );
            return (true, Some(note));
        }
        PurgeResult::Purged { .. } => return (true, None),
        PurgeResult::Ignored(_) => Note::new(
            tr!(
                lang,
                "Il a changé depuis l'ouverture de la boîte.",
                "It has changed since the box was opened."
            ),
            tr!(
                lang,
                "Ils ont changé depuis l'ouverture de la boîte.",
                "They have changed since the box was opened."
            ),
        )
        .then(&stays),
        PurgeResult::Failed(failure) => match kind {
            EntryKind::File | EntryKind::Unreadable => cause(lang, failure).then(&stays),
            EntryKind::Nothing => missing(lang),
            _ => Note::same(substitute(lang, in_quarantine)),
        },
        PurgeResult::Undecided => Note::same(tr!(
            lang,
            "Suppression non confirmée. Regardez dans « Mis de côté ».",
            "Deletion not confirmed. Look in “Set aside”."
        )),
        PurgeResult::NotStarted => Note::new(
            tr!(lang, "Pas traité.", "Not processed."),
            tr!(lang, "Pas traités.", "Not processed."),
        )
        .then(&stays),
    };
    (false, Some(note))
}

/// Pourquoi un fichier de côté n'entre pas dans la boîte. `None` : déjà réglé, ou resté à
/// sa place.
pub fn not_deletable(lang: Lang, reason: &NotPurgeable, in_quarantine: &Path) -> Option<Note> {
    let place = display_path(in_quarantine);
    let note = match reason {
        NotPurgeable::OtherFile => Note::same(tr!(
            lang,
            "Ce n'est pas le fichier mis de côté : laissé tel quel ({place}).",
            "This is not the file that was set aside: left as it is ({place})."
        )),
        NotPurgeable::Substitute => Note::same(substitute(lang, in_quarantine)),
        NotPurgeable::Unreadable(error) => Note::same(tr!(
            lang,
            "Illisible ({}) : laissé tel quel.",
            "Cannot be read ({}): left as it is.",
            detail(lang, error)
        )),
        NotPurgeable::Missing | NotPurgeable::NotInQuarantine(ElementStatus::Missing) => {
            missing(lang)
        }
        NotPurgeable::SubstituteRemoved
        | NotPurgeable::AlreadyPurged
        | NotPurgeable::NotInQuarantine(_) => return None,
    };
    Some(note)
}

fn missing(lang: Lang) -> Note {
    Note::new(
        tr!(
            lang,
            "Introuvable parmi les fichiers mis de côté.",
            "Not found among the files set aside."
        ),
        tr!(
            lang,
            "Introuvables parmi les fichiers mis de côté.",
            "Not found among the files set aside."
        ),
    )
}

fn unconfirmed(lang: Lang) -> Note {
    Note::same(tr!(
        lang,
        "Déplacement non confirmé. Regardez dans « Mis de côté ».",
        "Move not confirmed. Look in “Set aside”."
    ))
}

pub fn substitute(lang: Lang, in_quarantine: &Path) -> String {
    tr!(
        lang,
        "Un dossier ou un lien a pris la place d'un fichier pendant le déplacement. À vérifier à la main : {}",
        "A folder or a link took the place of a file during the move. Check it by hand: {}",
        display_path(in_quarantine)
    )
}

fn cause(lang: Lang, failure: &Failure) -> Note {
    match failure {
        Failure::Locked => Note::new(
            tr!(lang, "Un programme l'utilise.", "A program is using it."),
            tr!(
                lang,
                "Un programme les utilise.",
                "A program is using them."
            ),
        ),
        Failure::PermissionDenied => Note::same(tr!(lang, "Accès refusé.", "Access denied.")),
        Failure::OtherVolume => Note::new(
            tr!(
                lang,
                "Il est sur un autre disque.",
                "It is on another disk."
            ),
            tr!(
                lang,
                "Ils sont sur un autre disque.",
                "They are on another disk."
            ),
        ),
        Failure::Occupied => Note::new(
            tr!(
                lang,
                "Un autre fichier a pris sa place.",
                "Another file has taken its place."
            ),
            tr!(
                lang,
                "D'autres fichiers ont pris leur place.",
                "Other files have taken their place."
            ),
        ),
        Failure::Unsupported => Note::new(
            tr!(
                lang,
                "Ce disque ne permet pas de le déplacer sans risque.",
                "This disk does not allow moving it safely."
            ),
            tr!(
                lang,
                "Ce disque ne permet pas de les déplacer sans risque.",
                "This disk does not allow moving them safely."
            ),
        ),
        Failure::Io(detail) => Note::same(tr!(
            lang,
            "Erreur du disque ({}).",
            "Disk error ({}).",
            text::detail(lang, detail)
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
            act: Act::SetAside,
            one: "mis de côté",
            many: "mis de côté",
            incomplete: "Mise de côté incomplète",
        };
        let stopped = Detail::Zaki(zaki_domain::Cause::JournalBroken);
        let report = Report::new(
            Lang::Fr,
            &verb,
            3,
            None,
            Vec::new(),
            Some(&stopped),
            Vec::new(),
        );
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
            assert!(not_deletable(Lang::Fr, &reason, Path::new("q")).is_some());
        }
        let back = NotPurgeable::NotInQuarantine(ElementStatus::Restored);
        assert!(not_deletable(Lang::Fr, &back, Path::new("q")).is_none());
    }
}
