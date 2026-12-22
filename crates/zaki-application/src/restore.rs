//! Restaurer les éléments d'une exécution : chacun retourne à son chemin d'origine,
//! revalidé maintenant, sans jamais rien écraser. Pas de confirmation : une
//! restauration ne peut rien détruire.

use std::io;
use std::path::PathBuf;

use zaki_domain::{
    ElementState, ElementStatus, Failure, Planned, Record, RootVar, Seen, TargetIdentity,
    element_states, is_within,
};

use crate::command::{Reconciled, begin};
use crate::ports::{
    Environment, Journal, LockedQuarantine, Quarantine, QuarantineStore, QuarantineUnavailable,
    RootCheck,
};

/// Restauration refusée avant tout déplacement : code 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreRefused {
    Unavailable(QuarantineUnavailable),
    UnknownExecution(String),
    /// Journal illisible ou incohérent : l'exécution n'est pas restaurable.
    Unreadable(String),
    UnknownElements(Vec<u64>),
}

/// Issue de la restauration d'un élément.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreResult {
    /// Revenu à son chemin d'origine. `modified` : son identité en quarantaine
    /// n'était plus celle du journal ; il est restauré quand même, et signalé.
    Restored { modified: bool },
    /// Déjà restauré : rien à faire, pas un échec.
    AlreadyRestored,
    /// Chemin d'origine sous aucune racine acceptée maintenant, ou protégé : rien
    /// n'est écrit, pas même au journal.
    Refused,
    /// Échec explicite ; l'élément reste en quarantaine.
    Failed(Failure),
    /// Absent de la quarantaine.
    Missing,
    /// Pas en quarantaine : resté à l'origine, introuvable, ou substitut conservé.
    NotRestorable(ElementStatus),
    /// Commencé, puis tout s'est arrêté : la prochaine commande le réconcilie.
    Interrupted,
    /// Pas traité : tout s'était arrêté.
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredItem {
    pub item: u64,
    pub origin: PathBuf,
    /// Chemin complet en quarantaine.
    pub in_quarantine: PathBuf,
    pub result: RestoreResult,
}

#[derive(Debug)]
pub struct RestoreReport {
    pub reconciled: Vec<Reconciled>,
    pub items: Vec<RestoredItem>,
    /// Les éléments ont été nommés : un élément non restaurable est un échec.
    pub explicit: bool,
    /// Journal non écrit, dossiers non synchronisés ou quarantaine illisible :
    /// tout s'est arrêté là.
    pub stopped: Option<String>,
}

impl RestoreReport {
    /// Code 3 : un élément n'a pas pu être restauré, est introuvable ou est un
    /// substitut conservé, tout s'est arrêté, ou la réconciliation a quelque chose
    /// à signaler.
    pub fn has_failure(&self) -> bool {
        self.stopped.is_some()
            || self.reconciled.iter().any(Reconciled::needs_attention)
            || self.items.iter().any(|item| match &item.result {
                RestoreResult::Restored { .. } | RestoreResult::AlreadyRestored => false,
                RestoreResult::NotRestorable(
                    ElementStatus::Missing | ElementStatus::KeptSubstitute,
                ) => true,
                RestoreResult::NotRestorable(_) => self.explicit,
                _ => true,
            })
    }
}

/// Restaure les éléments `items` de l'exécution `execution`, ou, sans liste,
/// tous ceux qui ont quitté leur place. Commence comme toute commande : dossier
/// validé, verrou, réconciliation ; puis, pour chaque élément : destination
/// revalidée, `RestorePlanned` synchronisé, dossiers manquants recréés et notés,
/// déplacement sans écrasement, synchronisation, issue synchronisée.
pub fn restore<Q: Quarantine>(
    execution: &str,
    items: Option<&[u64]>,
    env: &impl Environment,
    quarantine: &Q,
) -> Result<RestoreReport, RestoreRefused> {
    let (locked, reconciled) = begin(env, quarantine).map_err(RestoreRefused::Unavailable)?;
    let names = locked.executions().map_err(|error| {
        RestoreRefused::Unavailable(QuarantineUnavailable::Io(error.to_string()))
    })?;
    if !names.iter().any(|name| name == execution) {
        return Err(RestoreRefused::UnknownExecution(execution.into()));
    }
    let mut opened = locked.open(execution).map_err(RestoreRefused::Unreadable)?;
    let states = element_states(&opened.records).map_err(|inconsistent| {
        RestoreRefused::Unreadable(format!(
            "journal incohérent (enregistrement {})",
            inconsistent.record + 1
        ))
    })?;
    let selected = select(&states, items)?;
    let mut report = RestoreReport {
        reconciled,
        items: Vec::new(),
        explicit: items.is_some(),
        stopped: None,
    };
    for state in selected {
        let planned = &state.planned;
        let result = if report.stopped.is_some() {
            RestoreResult::NotStarted
        } else {
            match &state.status {
                ElementStatus::Restored => RestoreResult::AlreadyRestored,
                ElementStatus::InQuarantine { identity } => {
                    let (result, stop) =
                        restore_one(planned, identity, env, &opened.store, &mut opened.journal);
                    report.stopped = stop.map(|error| error.to_string());
                    result
                }
                other => RestoreResult::NotRestorable(other.clone()),
            }
        };
        report.items.push(RestoredItem {
            item: planned.item,
            origin: planned.origin.clone(),
            in_quarantine: opened.store.path_in_quarantine(planned.item),
            result,
        });
    }
    Ok(report)
}

/// Les éléments nommés, dans l'ordre donné et sans doublon ; sans liste, ceux qui
/// ont quitté leur place.
fn select<'a>(
    states: &'a [ElementState],
    items: Option<&[u64]>,
) -> Result<Vec<&'a ElementState>, RestoreRefused> {
    let Some(items) = items else {
        return Ok(states
            .iter()
            .filter(|state| state.status != ElementStatus::NotMoved)
            .collect());
    };
    let find = |item: &u64| states.iter().find(|state| state.planned.item == *item);
    let unknown: Vec<u64> = items
        .iter()
        .filter(|item| find(item).is_none())
        .copied()
        .collect();
    if !unknown.is_empty() {
        return Err(RestoreRefused::UnknownElements(unknown));
    }
    let mut selected: Vec<&ElementState> = Vec::new();
    for state in items.iter().filter_map(find) {
        if !selected
            .iter()
            .any(|s| s.planned.item == state.planned.item)
        {
            selected.push(state);
        }
    }
    Ok(selected)
}

/// Un élément en quarantaine : son issue, et l'erreur qui arrête tout s'il y en a.
fn restore_one<S: QuarantineStore>(
    planned: &Planned,
    expected: &TargetIdentity,
    env: &impl Environment,
    store: &S,
    journal: &mut impl Journal,
) -> (RestoreResult, Option<io::Error>) {
    let item = planned.item;
    let Some(check) = destination_check(planned, env) else {
        return (RestoreResult::Refused, None);
    };
    let source = match store.seen_in_quarantine(item) {
        Err(error) => return (RestoreResult::NotStarted, Some(error)),
        Ok(Seen::Nothing) => return (RestoreResult::Missing, None),
        // Rien n'a bougé : rien à écrire au journal.
        Ok(Seen::NotAFile) => {
            let reason = Failure::Io("pas un fichier ordinaire en quarantaine".into());
            return (RestoreResult::Failed(reason), None);
        }
        Ok(Seen::File(identity)) => identity,
    };
    let planned_record = Record::RestorePlanned {
        item,
        identity: source,
    };
    if let Err(error) = journal.append(&planned_record) {
        return (RestoreResult::NotStarted, Some(error));
    }
    let (created, destination) = store.open_destination(&planned.origin, &check);
    for path in created {
        if let Err(error) = journal.append(&Record::DirCreated { path }) {
            return (RestoreResult::Interrupted, Some(error));
        }
    }
    let moved = destination.and_then(|destination| store.move_out(item, destination));
    let (result, record, synced) = match moved {
        Err(reason) => (
            RestoreResult::Failed(reason.clone()),
            Record::RestoreFailed { item, reason },
            Ok(()),
        ),
        Ok((identity, synced)) => (
            RestoreResult::Restored {
                modified: identity != *expected,
            },
            Record::Restored { item },
            synced,
        ),
    };
    // Dossiers non synchronisés : le déplacement n'est peut-être pas durable.
    // Aucune issue n'est écrite ; la réconciliation lira le disque.
    if let Err(error) = synced {
        return (result, Some(error));
    }
    match journal.append(&record) {
        Ok(()) => (result, None),
        Err(error) => (result, Some(error)),
    }
}

/// Le chemin d'origine doit être sous une racine acceptée maintenant (liste
/// blanche exacte, non protégée), sans l'être, et hors des chemins protégés. Un
/// journal ne fait jamais écrire ailleurs.
fn destination_check(planned: &Planned, env: &impl Environment) -> Option<RootCheck> {
    let origin = &planned.origin;
    let protected = env.protected_paths().ok()?;
    // Redondant tant qu'une racine acceptée ne contient aucun chemin protégé
    // (`allows_root`) : gardé si cette règle change.
    if !protected.allows_target(origin) {
        return None;
    }
    let root = RootVar::ALL.into_iter().find_map(|var| {
        let root = env.resolve(var).ok()?;
        let accepted = env
            .allowed_roots(var)
            .iter()
            .any(|allowed| allowed.as_os_str() == root.as_os_str())
            && protected.allows_root(&root);
        let under = is_within(origin, &root)? && origin != &root;
        (accepted && under).then_some(root)
    })?;
    Some(RootCheck { root, protected })
}

#[cfg(test)]
mod tests;
