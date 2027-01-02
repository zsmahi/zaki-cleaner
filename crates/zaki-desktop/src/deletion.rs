//! La suppression définitive : ce que la boîte montre, puis son compte rendu (ADR 0007).

use std::collections::BTreeSet;

use serde_json::{Value, json};
use zaki_application::text::{Tally, display_path};
use zaki_application::{
    ExcludedItem, Lang, PreparedPurge, Progress, PurgeReport, PurgeResult, Quarantine, purge, tr,
};
use zaki_domain::{PurgeEntry, PurgePlan};

use crate::aside::Kept;
use crate::desk::Refusal;
use crate::files::{DETAILS, described, screen_files, size_text};
use crate::problem::{self, Act, Code};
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
    pub fn new<Q>(
        lang: Lang,
        mut prepared: PreparedPurge<Q>,
        quarantine: Q,
    ) -> Result<Self, Refusal>
    where
        Q: Quarantine + Send + 'static,
        PreparedPurge<Q>: Send,
    {
        let Some(plan) = prepared.plan.take() else {
            let mut refusal = Refusal::because(
                lang,
                Code::NothingToDelete,
                tr!(
                    lang,
                    "Il n'y a rien à supprimer dans cette mise de côté.",
                    "There is nothing to delete in this set-aside."
                ),
            );
            let why = noted(lang, &prepared.excluded).take(DETAILS);
            refusal.details = why
                .map(|item| {
                    tr!(
                        lang,
                        "{} : {}",
                        "{}: {}",
                        display_path(&item.path),
                        item.text()
                    )
                })
                .collect();
            let excluded: Vec<Noted> = noted(lang, &prepared.excluded).collect();
            refusal.facts = problem::items(&excluded);
            return Err(refusal);
        };
        let excluded = noted(lang, &prepared.excluded).count();
        Ok(Self {
            view: view(lang, &plan, excluded, prepared.partial_cache),
            files: plan
                .entries()
                .iter()
                .map(|entry| kept(lang, entry))
                .collect(),
            approve: Box::new(move |progress| {
                let done = purge(prepared, plan.approve(), progress);
                reported(lang, &done, &quarantine)
            }),
        })
    }
}

fn view(lang: Lang, plan: &PurgePlan, excluded: usize, partial_cache: bool) -> Value {
    let entries = plan.entries();
    let mut total = Tally::default();
    for entry in entries {
        let shown = &entry.shown;
        total.add(shown.identity.size, Some(shown.links), entry.allocated);
    }
    let rules: BTreeSet<_> = entries.iter().map(|entry| &entry.rule_id).collect();
    let name = |rule| {
        words(lang, rule).map_or(lang.pick(["Autres fichiers", "Other files"]), |words| {
            words.name
        })
    };
    let modified = entries.iter().filter(|entry| entry.modified);
    let excluded = match excluded {
        0 => None,
        1 => Some(tr!(
            lang,
            "1\u{a0}fichier introuvable, illisible ou remplacé ne sera pas supprimé.",
            "1\u{a0}file that is missing, unreadable or replaced will not be deleted."
        )),
        n => Some(tr!(
            lang,
            "{} introuvables, illisibles ou remplacés ne seront pas supprimés.",
            "{} that are missing, unreadable or replaced will not be deleted.",
            screen_files(lang, n)
        )),
    };
    json!({
        "state": "deletion",
        "count": total.count,
        "files": screen_files(lang, total.count),
        "size": size_text(lang, total.space, total.at_least),
        "from": rules.into_iter().map(name).collect::<Vec<_>>(),
        // Tous, sans limite : un fichier modifié est toujours nommé.
        "modified": modified.map(|entry| {
            let mut kept = kept(lang, entry);
            kept.note = None; // dit une fois, au-dessus de la liste
            described(lang, &kept.shown())
        }).collect::<Vec<_>>(),
        "excluded": excluded,
        // La boîte prend toute la ligne : une partie ne reste que si des fichiers sont écartés.
        "condemned": partial_cache.then(|| tr!(lang, "Ce qui reste d'un cache de navigateur ne pourra plus être remis en place.", "It will no longer be possible to put back what remains of a browser cache.")),
        "linked": match total.linked {
            0 => None,
            1 => Some(tr!(lang, "1\u{a0}fichier existe aussi ailleurs : le supprimer ne libère rien.", "1\u{a0}file also exists elsewhere: deleting it frees nothing.")),
            n => Some(tr!(lang, "{} existent aussi ailleurs : les supprimer ne libère rien.", "{} also exist elsewhere: deleting them frees nothing.", screen_files(lang, n))),
        },
    })
}

fn kept(lang: Lang, entry: &PurgeEntry) -> Kept {
    Kept {
        path: entry.origin.clone(),
        size: entry.shown.identity.size,
        note: entry
            .modified
            .then(|| tr!(lang, "Modifié depuis l'analyse.", "Changed since the scan.")),
    }
}

/// Ce qui n'entre pas dans la boîte et dont il faut parler.
fn noted(lang: Lang, excluded: &[ExcludedItem]) -> impl Iterator<Item = Noted> + '_ {
    excluded.iter().filter_map(move |item| {
        Some(Noted {
            path: item.origin.clone(),
            size: None,
            note: report::not_deletable(lang, &item.reason, &item.in_quarantine)?,
            why: (&item.reason).into(),
            problem: true,
        })
    })
}

fn reported(lang: Lang, done: &PurgeReport, quarantine: &impl Quarantine) -> Report {
    let mut count = 0;
    let mut at_least = false;
    let mut others = Vec::new();
    for item in &done.items {
        let kind = quarantine.kind_of(&item.in_quarantine);
        let (deleted, note) = report::deleted(lang, &item.result, &item.in_quarantine, kind);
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
            why: (&item.result, kind).into(),
            problem: !deleted,
        }));
    }
    others.extend(noted(lang, &done.excluded));
    let verb = Verb {
        act: Act::Delete,
        one: lang.pick(["supprimé", "deleted"]),
        many: lang.pick(["supprimés", "deleted"]),
        incomplete: lang.pick(["Suppression incomplète", "Not everything was deleted"]),
    };
    Report::new(
        lang,
        &verb,
        count,
        Some(size_text(lang, done.freed_bytes(), at_least)),
        others,
        done.stopped.as_ref(),
        Vec::new(), // déjà signalés à l'ouverture de la boîte
    )
    .unrecorded(lang, done.unrecorded.as_ref())
}
