//! `zaki quarantine` et `zaki restore <exécution> [<élément>…]`. Pas de
//! confirmation : une restauration n'écrase jamais rien.

use std::fmt::Write;

use zaki_application::{
    EntryKind, Environment, ListedElement, Quarantine, RestoreResult, list, restore,
};
use zaki_domain::ElementStatus;

use crate::render::{
    disk_space, display_path, duration, format_size, reconciled, refusal, say, still_there,
    stopped_line, substitute, unavailable, visible,
};

/// Les exécutions et l'état de leurs éléments. Code 0, 1 (refus) ou 3.
pub fn quarantine(
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    let listing = match list(env, quarantine) {
        Ok(listing) => listing,
        Err(error) => return say(output, &format!("{}\n", unavailable(&error)), 1),
    };
    let mut text = reconciled(&listing.reconciled, quarantine);
    if listing.executions.is_empty() {
        text.push_str("La quarantaine est vide.\n");
    }
    for execution in &listing.executions {
        let occupied = &execution.occupied;
        let since = match execution.days {
            Some(_) => format!("{} en quarantaine", duration(execution.days)),
            None => duration(None),
        };
        let space = match occupied.bytes {
            0 if occupied.at_least => "place sur le disque inconnue".into(),
            bytes => disk_space(bytes, occupied.at_least),
        };
        let _ = writeln!(text, "Exécution {} : {since}, {space}", execution.name);
        match &execution.elements {
            Err(reason) => {
                let (reason, folder) = (visible(reason), display_path(&execution.folder));
                let _ = writeln!(text, "  ILLISIBLE, {reason}. Son dossier : {folder}");
            }
            Ok(elements) => {
                for element in elements {
                    let _ = writeln!(text, "  {}", listed(element, quarantine));
                }
            }
        }
        for path in &occupied.linked {
            let path = display_path(path);
            let _ = writeln!(text, "  Non compté, autre lien physique : {path}");
        }
        for path in &execution.unexpected {
            let path = display_path(path);
            let _ = writeln!(text, "  INATTENDU, jamais purgé par l'outil : {path}");
        }
    }
    if !listing.executions.is_empty() {
        let (bytes, at_least) = listing.total_occupied();
        let _ = writeln!(text, "Total : {}", disk_space(bytes, at_least));
    }
    say(output, &text, if listing.has_failure() { 3 } else { 0 })
}

fn listed(element: &ListedElement, quarantine: &impl Quarantine) -> String {
    let planned = &element.state.planned;
    let place = display_path(&element.in_quarantine);
    // Conservé modifié : sa taille n'est plus celle du scan.
    let size = match &element.state.status {
        ElementStatus::InQuarantine { identity } => identity.size,
        _ => planned.identity.size,
    };
    let status = match &element.state.status {
        // Le disque tranche : le journal ne sait pas ce qui a changé depuis.
        ElementStatus::InQuarantine { .. } => match quarantine.kind_of(&element.in_quarantine) {
            EntryKind::File => format!("en quarantaine ({place})"),
            EntryKind::Nothing => format!("INTROUVABLE en quarantaine ({place})"),
            EntryKind::Unreadable => format!("ILLISIBLE en quarantaine ({place})"),
            kind => substitute(&element.in_quarantine, kind),
        },
        ElementStatus::NotMoved => "resté à sa place".into(),
        ElementStatus::Restored => "restauré".into(),
        ElementStatus::Missing => "INTROUVABLE".into(),
        ElementStatus::KeptSubstitute => {
            let kind = quarantine.kind_of(&element.in_quarantine);
            substitute(&element.in_quarantine, kind)
        }
        ElementStatus::Pending
        | ElementStatus::RestorePending { .. }
        | ElementStatus::PurgePending { .. } => "en attente de réconciliation".into(),
        ElementStatus::Purged { found_gone: false } => "purgé".into(),
        ElementStatus::Purged { found_gone: true } => "purgé, constaté après un arrêt".into(),
    };
    format!(
        "{}  {}  taille {}  : {status}",
        planned.item,
        display_path(&planned.origin),
        format_size(size)
    )
}

/// Restaure les éléments nommés, ou tous ceux qui ont quitté leur place. Code 0,
/// 1 (refus) ou 3.
pub fn run(
    execution: &str,
    items: Option<&[u64]>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    let report = match restore(execution, items, env, quarantine) {
        Ok(report) => report,
        Err(refused) => return say(output, &format!("{}\n", refusal(&refused)), 1),
    };
    let mut text = reconciled(&report.reconciled, quarantine);
    let _ = writeln!(text, "Exécution {execution} :");
    for item in &report.items {
        let _ = writeln!(
            text,
            "  {}  {} : {}",
            item.item,
            display_path(&item.origin),
            result(&item.result, &item.in_quarantine, quarantine)
        );
    }
    if let Some(stopped) = &report.stopped {
        text.push_str(&stopped_line(stopped));
    }
    say(output, &text, if report.has_failure() { 3 } else { 0 })
}

fn result(
    result: &RestoreResult,
    in_quarantine: &std::path::Path,
    quarantine: &impl Quarantine,
) -> String {
    match result {
        RestoreResult::Restored { modified: false } => "restauré".into(),
        RestoreResult::Restored { modified: true } => {
            "restauré, MODIFIÉ depuis sa mise en quarantaine".into()
        }
        RestoreResult::AlreadyRestored => "déjà restauré".into(),
        RestoreResult::Refused => {
            "REFUSÉ : hors de toute racine acceptée ou protégé, rien n'est écrit".into()
        }
        RestoreResult::Failed(reason) => still_there(reason, in_quarantine, quarantine),
        RestoreResult::Missing => "INTROUVABLE en quarantaine".into(),
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => {
            substitute(in_quarantine, quarantine.kind_of(in_quarantine))
        }
        RestoreResult::SubstituteRemoved => "substitut retiré".into(),
        RestoreResult::NotRestorable(ElementStatus::Missing) => "INTROUVABLE".into(),
        RestoreResult::NotRestorable(
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. },
        ) => "en attente de réconciliation, non restauré".into(),
        RestoreResult::NotRestorable(ElementStatus::Purged { .. }) => {
            "purgé, ne peut plus être restauré".into()
        }
        RestoreResult::NotRestorable(
            ElementStatus::NotMoved | ElementStatus::Restored | ElementStatus::InQuarantine { .. },
        ) => "pas en quarantaine : resté à sa place".into(),
        RestoreResult::Interrupted => "interrompu, sera réconcilié".into(),
        RestoreResult::NotStarted => "non traité".into(),
    }
}
