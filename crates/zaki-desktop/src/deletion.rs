//! La suppression définitive : ce que la boîte montre, puis son compte rendu (ADR 0007).

use std::collections::BTreeSet;

use serde_json::{Value, json};
use zaki_application::text::{Tally, display_path};
use zaki_application::{
    ExcludedItem, PreparedPurge, Progress, PurgeReport, PurgeResult, Quarantine, purge,
};
use zaki_domain::{PurgeEntry, PurgePlan};

use crate::aside::Kept;
use crate::desk::Refusal;
use crate::files::{DETAILS, described, screen_files, size_text};
use crate::report::{self, Noted, Report, Verb};
use crate::words::words;

/// Ce que montre la boîte ouverte. Tient le verrou de la quarantaine jusqu'à son abandon.
pub struct Deletion {
    /// Le texte pour la page.
    pub view: Value,
    /// Les fichiers du plan, dans son ordre.
    pub files: Vec<Kept>,
    /// Approuve ce plan, et lui seul.
    pub approve: Box<dyn FnOnce(Progress) -> Report + Send>,
}

impl Deletion {
    pub fn new<Q>(mut prepared: PreparedPurge<Q>, quarantine: Q) -> Result<Self, Refusal>
    where
        Q: Quarantine + Send + 'static,
        PreparedPurge<Q>: Send,
    {
        let Some(plan) = prepared.plan.take() else {
            let mut refusal =
                Refusal::because("Il n'y a rien à supprimer dans cette mise de côté.");
            let why = noted(&prepared.excluded).take(DETAILS);
            refusal.details = why
                .map(|item| format!("{} : {}", display_path(&item.path), item.text()))
                .collect();
            return Err(refusal);
        };
        let excluded = noted(&prepared.excluded).count();
        Ok(Self {
            view: view(&plan, excluded, prepared.partial_cache),
            files: plan.entries().iter().map(kept).collect(),
            approve: Box::new(move |progress| {
                let done = purge(prepared, plan.approve(), progress);
                reported(&done, &quarantine)
            }),
        })
    }
}

fn view(plan: &PurgePlan, excluded: usize, partial_cache: bool) -> Value {
    let entries = plan.entries();
    let mut total = Tally::default();
    for entry in entries {
        let shown = &entry.shown;
        total.add(shown.identity.size, Some(shown.links), entry.allocated);
    }
    let rules: BTreeSet<_> = entries.iter().map(|entry| &entry.rule_id).collect();
    let name = |rule| words(rule).map_or("Autres fichiers", |words| words.name);
    let modified = entries.iter().filter(|entry| entry.modified);
    let excluded = match excluded {
        0 => None,
        1 => Some(
            "1\u{a0}fichier introuvable, illisible ou remplacé ne sera pas supprimé.".to_owned(),
        ),
        n => Some(format!(
            "{} introuvables, illisibles ou remplacés ne seront pas supprimés.",
            screen_files(n)
        )),
    };
    // La boîte prend toute la ligne : une partie ne reste que si des fichiers sont écartés.
    let condemned = if partial_cache {
        " Ce qui reste d'un cache de navigateur ne pourra plus être remis en place."
    } else {
        ""
    };
    json!({
        "state": "deletion",
        "count": total.count,
        "files": screen_files(total.count),
        "size": size_text(total.space, total.at_least),
        "from": rules.into_iter().map(name).collect::<Vec<_>>(),
        // Tous, sans limite : un fichier modifié est toujours nommé.
        "modified": modified.map(|entry| {
            let mut kept = kept(entry);
            kept.note = None; // dit une fois, au-dessus de la liste
            described(&kept.shown())
        }).collect::<Vec<_>>(),
        "excluded": excluded.map(|text| text + condemned),
        "linked": match total.linked {
            0 => None,
            1 => Some("1\u{a0}fichier existe aussi ailleurs : le supprimer ne libère rien.".to_owned()),
            n => Some(format!("{} existent aussi ailleurs : les supprimer ne libère rien.", screen_files(n))),
        },
    })
}

fn kept(entry: &PurgeEntry) -> Kept {
    Kept {
        path: entry.origin.clone(),
        size: entry.shown.identity.size,
        note: entry
            .modified
            .then(|| "Modifié depuis l'analyse.".to_owned()),
    }
}

/// Ce qui n'entre pas dans la boîte et dont il faut parler.
fn noted(excluded: &[ExcludedItem]) -> impl Iterator<Item = Noted> + '_ {
    excluded.iter().filter_map(|item| {
        Some(Noted {
            path: item.origin.clone(),
            size: None,
            note: report::not_deletable(&item.reason, &item.in_quarantine)?,
            problem: true,
        })
    })
}

fn reported(done: &PurgeReport, quarantine: &impl Quarantine) -> Report {
    let mut count = 0;
    let mut at_least = false;
    let mut others = Vec::new();
    for item in &done.items {
        let kind = quarantine.kind_of(&item.in_quarantine);
        let (deleted, note) = report::deleted(&item.result, &item.in_quarantine, kind);
        count += usize::from(deleted);
        at_least |= matches!(
            item.result,
            PurgeResult::Purged {
                allocated: None,
                links: 1
            }
        );
        others.extend(note.map(|note| Noted {
            path: item.origin.clone(),
            size: None,
            note,
            problem: !deleted,
        }));
    }
    others.extend(noted(&done.excluded));
    let verb = Verb {
        one: "supprimé",
        many: "supprimés",
        incomplete: "Suppression incomplète",
    };
    Report::new(
        &verb,
        count,
        Some(size_text(done.freed_bytes(), at_least)),
        others,
        done.stopped.as_deref(),
        Vec::new(), // déjà signalés à l'ouverture de la boîte
    )
}
