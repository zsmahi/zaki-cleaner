//! `zaki quarantine` et `zaki restore <exécution> [<élément>…]`. Pas de
//! confirmation : une restauration n'écrase jamais rien.

use std::fmt::Write;

use zaki_application::{
    Environment, ExecutionRefused, ListedElement, Quarantine, RestoreResult, list, restore,
};
use zaki_domain::ElementStatus;

use crate::render::{
    display_path, failure, format_size, reconciled, say, stopped_line, substitute, unavailable,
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
    let mut text = reconciled(&listing.reconciled);
    if listing.executions.is_empty() {
        text.push_str("La quarantaine est vide.\n");
    }
    for execution in &listing.executions {
        match &execution.elements {
            Err(reason) => {
                let _ = writeln!(text, "Exécution {} : ILLISIBLE, {reason}", execution.name);
            }
            Ok(elements) => {
                let _ = writeln!(text, "Exécution {} :", execution.name);
                for element in elements {
                    let _ = writeln!(text, "  {}", listed(element));
                }
            }
        }
    }
    say(output, &text, if listing.has_failure() { 3 } else { 0 })
}

fn listed(element: &ListedElement) -> String {
    let planned = &element.state.planned;
    let place = display_path(&element.in_quarantine);
    let status = match &element.state.status {
        ElementStatus::InQuarantine { .. } => format!("en quarantaine ({place})"),
        ElementStatus::NotMoved => "resté à sa place".into(),
        ElementStatus::Restored => "restauré".into(),
        ElementStatus::Missing => "INTROUVABLE".into(),
        ElementStatus::KeptSubstitute => substitute(&element.in_quarantine),
        ElementStatus::Pending
        | ElementStatus::RestorePending { .. }
        | ElementStatus::PurgePending { .. } => "en attente de réconciliation".into(),
        ElementStatus::Purged { found_gone: false } => "purgé".into(),
        ElementStatus::Purged { found_gone: true } => "purgé, constaté après un arrêt".into(),
    };
    format!(
        "{}  {}  {}  : {status}",
        planned.item,
        display_path(&planned.origin),
        format_size(planned.identity.size)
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
    let mut text = reconciled(&report.reconciled);
    let _ = writeln!(text, "Exécution {execution} :");
    for item in &report.items {
        let _ = writeln!(
            text,
            "  {}  {} : {}",
            item.item,
            display_path(&item.origin),
            result(&item.result, &item.in_quarantine)
        );
    }
    if let Some(stopped) = &report.stopped {
        text.push_str(&stopped_line(stopped));
    }
    say(output, &text, if report.has_failure() { 3 } else { 0 })
}

fn refusal(refused: &ExecutionRefused) -> String {
    match refused {
        ExecutionRefused::Unavailable(error) => unavailable(error),
        ExecutionRefused::UnknownExecution(name) => format!("Exécution inconnue : {name}"),
        ExecutionRefused::Unreadable(reason) => {
            format!("Exécution non restaurable, journal illisible : {reason}")
        }
        ExecutionRefused::NotReconciled => "Exécution non réconciliée".into(),
        ExecutionRefused::UnknownElements(items) => {
            let items: Vec<String> = items.iter().map(u64::to_string).collect();
            format!("Éléments inconnus : {}", items.join(", "))
        }
    }
}

fn result(result: &RestoreResult, in_quarantine: &std::path::Path) -> String {
    match result {
        RestoreResult::Restored { modified: false } => "restauré".into(),
        RestoreResult::Restored { modified: true } => {
            "restauré, MODIFIÉ depuis sa mise en quarantaine".into()
        }
        RestoreResult::AlreadyRestored => "déjà restauré".into(),
        RestoreResult::Refused => {
            "REFUSÉ : hors de toute racine acceptée ou protégé, rien n'est écrit".into()
        }
        RestoreResult::Failed(reason) => {
            format!(
                "ÉCHEC, {} ; il reste en quarantaine ({})",
                failure(reason),
                display_path(in_quarantine)
            )
        }
        RestoreResult::Missing => "INTROUVABLE en quarantaine".into(),
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => substitute(in_quarantine),
        RestoreResult::NotRestorable(ElementStatus::Missing) => "INTROUVABLE".into(),
        RestoreResult::NotRestorable(
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. },
        ) => "en attente de réconciliation, non restauré".into(),
        RestoreResult::NotRestorable(ElementStatus::Purged { .. }) => {
            "purgé, ne peut plus être rendu".into()
        }
        RestoreResult::NotRestorable(
            ElementStatus::NotMoved | ElementStatus::Restored | ElementStatus::InQuarantine { .. },
        ) => "pas en quarantaine : resté à sa place".into(),
        RestoreResult::Interrupted => "interrompu, sera réconcilié".into(),
        RestoreResult::NotStarted => "non traité".into(),
    }
}
