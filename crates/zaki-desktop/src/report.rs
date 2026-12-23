//! Le compte rendu d'un déplacement : ce qui a réussi, ce qui ne l'a pas été et pourquoi.

use std::path::PathBuf;

use serde_json::{Value, json};
use zaki_application::ItemResult;
use zaki_application::text::{display_path, visible};
use zaki_domain::{Failure, IgnoreReason};

use crate::files::Shown;
use crate::session::{DETAILS, screen_files};

/// Un fichier dont le rapport a quelque chose à dire.
pub struct Noted {
    pub path: PathBuf,
    pub size: u64,
    pub note: String,
    /// Il n'est pas là où on l'attendait. Sinon, simple information.
    pub problem: bool,
}

impl Noted {
    pub fn shown(&self) -> Shown<'_> {
        Shown {
            path: &self.path,
            size: self.size,
            note: Some(&self.note),
        }
    }
}

/// Les mots d'un déplacement : « mis de côté », « Mise de côté incomplète ».
pub struct Verb {
    pub done: &'static str,
    pub incomplete: &'static str,
}

pub struct Report {
    /// Le texte pour la page.
    pub view: Value,
    /// Les fichiers à signaler, les problèmes d'abord.
    pub others: Vec<Noted>,
    /// Un problème touche des fichiers déjà mis de côté.
    pub attention: bool,
}

impl Report {
    /// Un seul problème ou un arrêt, et le titre ne dit plus que c'est réussi.
    pub fn new(
        verb: &Verb,
        done: usize,
        size: Option<String>,
        mut others: Vec<Noted>,
        stopped: Option<&str>,
        attention: bool,
    ) -> Self {
        others.sort_by_key(|other| !other.problem);
        let problem = stopped.is_some() || others.iter().any(|other| other.problem);
        let count = match done {
            0 => format!("Aucun fichier {}", verb.done),
            _ => format!("{} {}", screen_files(done), verb.done),
        };
        let partial = problem && done > 0;
        let view = json!({
            "state": "report",
            "title": if partial { verb.incomplete } else { &count },
            "done": partial.then_some(&count),
            "size": size.filter(|_| done > 0),
            "problem": problem,
            "stopped": stopped.map(|reason| {
                format!("Tout s'est arrêté : {}. La suite n'a pas été traitée.", visible(reason))
            }),
            "reasons": reasons(&others),
            "others": others.len(),
        });
        Self {
            view,
            others,
            attention,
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
        json!({
            "text": format!("{} : {}", screen_files(count), uncapitalized(&other.note)),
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
pub fn set_aside(result: &ItemResult) -> (bool, Option<String>) {
    const STAYS: &str = "Il reste à sa place.";
    let note = match result {
        ItemResult::Done => return (true, None),
        ItemResult::KeptModified => {
            let note = "Modifié pendant le déplacement. Il est de côté tel quel.";
            return (true, Some(note.into()));
        }
        ItemResult::Ignored(IgnoreReason::Changed) => {
            format!("Il a changé depuis l'analyse. {STAYS}")
        }
        ItemResult::Ignored(IgnoreReason::Vanished) => {
            "Il a disparu depuis l'analyse. Rien à mettre de côté.".into()
        }
        ItemResult::Ignored(IgnoreReason::Protected) => {
            format!("Il est maintenant protégé ou derrière un lien. {STAYS}")
        }
        ItemResult::Ignored(IgnoreReason::NoLongerSelected) => {
            format!("Il n'est plus à nettoyer. {STAYS}")
        }
        ItemResult::PutBack => {
            "Il a changé pendant le déplacement. Il a été remis à sa place.".into()
        }
        ItemResult::Failed(failure) => format!("{}. {STAYS}", cause(failure)),
        ItemResult::Missing => "Introuvable après le déplacement.".into(),
        ItemResult::KeptSubstitute { in_quarantine } => substitute(in_quarantine),
        ItemResult::Undecided => "Déplacement non confirmé. Regardez dans « Mis de côté ».".into(),
        ItemResult::NotStarted => format!("Pas traité. {STAYS}"),
    };
    (false, Some(note))
}

pub fn substitute(in_quarantine: &std::path::Path) -> String {
    format!(
        "Un dossier ou un lien a pris sa place pendant le déplacement. À vérifier à la main : {}",
        display_path(in_quarantine)
    )
}

pub fn cause(failure: &Failure) -> String {
    match failure {
        Failure::Locked => "Un programme l'utilise".into(),
        Failure::PermissionDenied => "Accès refusé".into(),
        Failure::OtherVolume => "Il est sur un autre disque".into(),
        Failure::Occupied => "Un autre fichier a pris sa place".into(),
        Failure::Unsupported => "Ce disque ne permet pas de le déplacer sans risque".into(),
        Failure::Io(detail) => format!("Erreur du disque ({})", visible(detail)),
    }
}
