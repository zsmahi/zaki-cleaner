//! Purger des fichiers en quarantaine : montrer, puis, après approbation, détruire un
//! fichier à la fois ce qui a été montré et n'a pas changé. Une purge interrompue n'est
//! jamais reprise : la réconciliation lit le disque (ADR 0002).

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_domain::{
    ApprovedPurge, Cause, Comparison, Detail, ElementState, ElementStatus, Failure, FreedSpace,
    IgnoreReason, Operation, PurgeEntry, PurgePlan, Record, RuleId, Seen, Shown,
    compare_with_journal,
};

use crate::browser::Caches;
use crate::builtin_rules;
use crate::command::{
    ExecutionRefused, Opened, OpenedExecution, Reconciled, Selector, open_execution, select,
};
use crate::history::Recorded;
use crate::ports::{
    Environment, Inspected, Journal, Outcome, Progress, Quarantine, QuarantineStore, Step,
};

/// Pourquoi un élément n'entre pas dans le plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotPurgeable {
    /// Le fichier qui porte ce numéro n'est pas celui que le journal a noté.
    OtherFile,
    /// Introuvable en quarantaine.
    Missing,
    /// Autre chose qu'un fichier attendu : se traite à la main.
    Substitute,
    /// Substitut conservé, absent du disque : réglé.
    SubstituteRemoved,
    /// Déjà purgé : rien à faire.
    AlreadyPurged,
    /// Resté à sa place, ou restauré.
    NotInQuarantine(ElementStatus),
    /// Le disque n'a pas pu être lu.
    Unreadable(Detail),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedItem {
    pub item: u64,
    pub rule_id: RuleId,
    pub origin: PathBuf,
    /// Chemin complet en quarantaine.
    pub in_quarantine: PathBuf,
    pub reason: NotPurgeable,
}

impl ExcludedItem {
    /// `named` : les éléments désignés par leur numéro.
    fn is_failure(&self, named: &HashSet<u64>) -> bool {
        match self.reason {
            NotPurgeable::Missing | NotPurgeable::Substitute | NotPurgeable::Unreadable(_) => true,
            NotPurgeable::NotInQuarantine(ElementStatus::Missing) => true,
            NotPurgeable::NotInQuarantine(_) => named.contains(&self.item),
            NotPurgeable::OtherFile
            | NotPurgeable::SubstituteRemoved
            | NotPurgeable::AlreadyPurged => false,
        }
    }
}

/// Ce qui sera affiché, et l'exécution tenue ouverte sous le verrou jusqu'à la fin de
/// la purge, ou jusqu'à l'abandon de cette valeur.
pub struct PreparedPurge<Q: Quarantine> {
    pub reconciled: Vec<Reconciled>,
    /// `None` : rien à purger, donc aucune question.
    pub plan: Option<PurgePlan>,
    pub excluded: Vec<ExcludedItem>,
    /// Une partie d'un cache de navigateur restera de côté, choisie ou non, et ne reviendra plus.
    pub partial_cache: bool,
    named: HashSet<u64>,
    /// Copie du plan montré : seule son approbation est acceptée.
    shown: Vec<PurgeEntry>,
    /// Pour dater la purge : l'heure de l'environnement et celle du système, au même instant.
    clocks: (SystemTime, SystemTime),
    execution: OpenedExecution<Q>,
    // En dernier : le verrou est rendu après la fermeture de l'exécution.
    _locked: Q::Locked,
}

impl<Q: Quarantine> PreparedPurge<Q> {
    /// Code 3 même sans rien purger.
    pub fn has_failure(&self) -> bool {
        self.reconciled.iter().any(Reconciled::needs_attention)
            || self.excluded.iter().any(|e| e.is_failure(&self.named))
    }
}

/// Issue de la purge d'un élément.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PurgeResult {
    /// Détruit, absence constatée. `allocated` : sa place sur le disque lue juste avant.
    Purged { allocated: Option<u64>, links: u64 },
    /// Changé depuis l'affichage : toujours en quarantaine, pas un échec.
    Ignored(IgnoreReason),
    /// Échec explicite ; l'élément reste en quarantaine.
    Failed(Failure),
    /// Rien n'a pu être conclu : tout s'arrête, la réconciliation tranchera.
    Undecided,
    /// Pas traité : tout s'était arrêté.
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgedItem {
    pub item: u64,
    pub rule_id: RuleId,
    pub origin: PathBuf,
    /// Chemin complet en quarantaine.
    pub in_quarantine: PathBuf,
    pub result: PurgeResult,
}

#[derive(Debug)]
pub struct PurgeReport {
    pub reconciled: Vec<Reconciled>,
    pub excluded: Vec<ExcludedItem>,
    pub items: Vec<PurgedItem>,
    named: HashSet<u64>,
    /// Journal non écrit, effacé ou remplacé sur le disque, dossiers non synchronisés,
    /// déplacés ou illisibles, ou élément
    /// encore visible après sa destruction : tout s'est arrêté là.
    pub stopped: Option<Detail>,
    /// Pourquoi l'historique ne dit rien de cette purge. Jamais un échec.
    pub unrecorded: Option<Detail>,
}

impl PurgeReport {
    /// Place sur le disque des éléments purgés qui n'avaient aucun autre lien
    /// physique ; une place inconnue compte zéro.
    pub fn freed_bytes(&self) -> u64 {
        freed_space(&self.items).bytes
    }

    /// Code 3 : un élément a échoué, n'a pas été traité, est introuvable ou est un
    /// substitut conservé, tout s'est arrêté, ou la réconciliation a un problème.
    pub fn has_failure(&self) -> bool {
        self.stopped.is_some()
            || self.reconciled.iter().any(Reconciled::needs_attention)
            || self.excluded.iter().any(|e| e.is_failure(&self.named))
            || self.items.iter().any(|item| {
                matches!(
                    item.result,
                    PurgeResult::Failed(_) | PurgeResult::Undecided | PurgeResult::NotStarted
                )
            })
    }
}

fn freed_space(items: &[PurgedItem]) -> FreedSpace {
    let mut space = FreedSpace::default();
    for item in items {
        match item.result {
            PurgeResult::Purged {
                allocated: Some(allocated),
                links: 1,
            } => {
                space.bytes += allocated;
                space.measured += 1;
            }
            PurgeResult::Purged { links: 1, .. } => space.unknown += 1,
            PurgeResult::Purged { .. } => space.linked += 1,
            _ => {}
        }
    }
    space
}

/// Prépare la purge des éléments `items` de l'exécution `execution`, ou, sans liste,
/// de tous ceux en quarantaine : dossier validé, verrou, réconciliation, puis lecture
/// de chaque élément. Rien n'est écrit ni détruit.
pub fn prepare_purge<Q: Quarantine>(
    execution: &str,
    items: Option<&[Selector]>,
    env: &impl Environment,
    quarantine: &Q,
) -> Result<PreparedPurge<Q>, ExecutionRefused> {
    let Opened {
        _locked,
        reconciled,
        execution,
        states,
    } = open_execution(execution, env, quarantine)?;
    if reconciled
        .iter()
        .any(|r| r.execution == execution.name && r.outcome.is_err())
    {
        return Err(ExecutionRefused::NotReconciled);
    }
    let selected = select(&states, items, |status| {
        matches!(
            status,
            ElementStatus::InQuarantine { .. }
                | ElementStatus::KeptSubstitute
                | ElementStatus::Missing
        )
    })?;
    let mut entries = Vec::new();
    let mut excluded = Vec::new();
    for state in selected.states {
        match entry(state, &execution.store) {
            Ok(entry) => entries.push(entry),
            Err(reason) => excluded.push(ExcludedItem {
                item: state.planned.item,
                rule_id: state.planned.rule_id.clone(),
                origin: state.planned.origin.clone(),
                in_quarantine: execution.store.path_in_quarantine(state.planned.item),
                reason,
            }),
        }
    }
    // Sans liste, tout ce qui est de côté est choisi : une partie reste seulement si elle est
    // écartée.
    let partial_cache = (items.is_some() || !excluded.is_empty()) && {
        let purged = entries.iter().map(|entry| entry.shown.item).collect();
        let gone = excluded.iter().filter(|item| {
            matches!(
                item.reason,
                NotPurgeable::Missing | NotPurgeable::Substitute
            )
        });
        let gone = gone.map(|item| item.item).collect();
        let rules = builtin_rules().unwrap_or_default();
        Caches::group(&states, &execution.records, &rules, env).condemned(&purged, &gone)
    };
    Ok(PreparedPurge {
        reconciled,
        excluded,
        partial_cache,
        named: selected.named,
        shown: entries.clone(),
        clocks: (env.now(), SystemTime::now()),
        plan: PurgePlan::new(execution.name.clone(), entries),
        execution,
        _locked,
    })
}

/// L'élément tel qu'il sera affiché, ou pourquoi il ne se purge pas. Comparé à la
/// dernière identité notée : celle de la conservation pour un conservé modifié.
fn entry(state: &ElementState, store: &impl QuarantineStore) -> Result<PurgeEntry, NotPurgeable> {
    let planned = &state.planned;
    let inspect = || {
        store
            .inspect(planned.item)
            .map_err(|error| NotPurgeable::Unreadable(error.into()))
    };
    let noted = match &state.status {
        ElementStatus::InQuarantine { identity } => identity,
        ElementStatus::KeptSubstitute => {
            return Err(match inspect()? {
                Inspected::Nothing => NotPurgeable::SubstituteRemoved,
                Inspected::File { .. } | Inspected::NotAFile => NotPurgeable::Substitute,
            });
        }
        ElementStatus::Purged { .. } => return Err(NotPurgeable::AlreadyPurged),
        other => return Err(NotPurgeable::NotInQuarantine(other.clone())),
    };
    let (identity, links, allocated) = match inspect()? {
        Inspected::Nothing => return Err(NotPurgeable::Missing),
        Inspected::NotAFile => return Err(NotPurgeable::Substitute),
        Inspected::File {
            identity,
            links,
            allocated,
        } => (identity, links, allocated),
    };
    let modified = match compare_with_journal(noted, &identity) {
        Comparison::OtherFile => return Err(NotPurgeable::OtherFile),
        Comparison::Modified => true,
        // Conservé modifié : changé depuis le scan.
        Comparison::Unchanged => *noted != planned.identity,
    };
    Ok(PurgeEntry {
        shown: Shown {
            item: planned.item,
            identity,
            links,
        },
        rule_id: planned.rule_id.clone(),
        origin: planned.origin.clone(),
        allocated,
        modified,
    })
}

/// Purge ce qui a été approuvé, sous le verrou pris à la préparation. Première purge
/// de l'exécution : le journal passe d'abord au schéma 2 (ADR 0005). Un échec n'arrête
/// pas les autres éléments ; dès que le journal ne s'écrit plus ou qu'une issue ne peut
/// pas être établie, plus rien n'est détruit.
pub fn purge<Q: Quarantine>(
    prepared: PreparedPurge<Q>,
    approved: ApprovedPurge,
    progress: Progress,
) -> PurgeReport {
    let PreparedPurge {
        _locked: locked, // lié en premier, donc rendu en dernier
        reconciled,
        plan: _,
        partial_cache: _,
        excluded,
        named,
        shown,
        clocks: (shown_at, clock),
        mut execution,
    } = prepared;
    let other = approved.execution() != execution.name || approved.entries() != shown;
    let mut journal = Recorded::new(&mut execution.journal, execution.records.len());
    let mut stop = if other {
        Some(Cause::OtherPurgePlan.into())
    } else {
        // L'horloge du PC, qui avance aussi en veille et que l'on peut remettre à l'heure.
        let at = match SystemTime::now().duration_since(clock) {
            Ok(later) => shown_at + later,
            Err(earlier) => shown_at - earlier.duration(),
        };
        journal.start(Operation::Deletion, at, &locked, &execution.name);
        if execution.records.contains(&Record::SchemaRaised) {
            None
        } else {
            journal.append(&Record::SchemaRaised).err()
        }
    };
    let mut items = Vec::new();
    for entry in approved.entries() {
        let result = if stop.is_some() {
            PurgeResult::NotStarted
        } else {
            let (result, error) = purge_one(&entry.shown, &execution.store, &mut journal);
            stop = error;
            result
        };
        items.push(PurgedItem {
            item: entry.shown.item,
            rule_id: entry.rule_id.clone(),
            origin: entry.origin.clone(),
            in_quarantine: execution.store.path_in_quarantine(entry.shown.item),
            result,
        });
        progress(Step::Done(items.len()), approved.entries().len());
    }
    let unrecorded = journal.finish(freed_space(&items), &locked, &execution.name);
    PurgeReport {
        reconciled,
        excluded,
        items,
        named,
        unrecorded,
        stopped: stop.map(Detail::from),
    }
}

/// Un élément : son issue, et l'erreur qui arrête tout s'il y en a. Prévu et
/// synchronisé, relu et comparé, journal vérifié sur le disque, détruit, dossier synchronisé, absence constatée, puis
/// issue synchronisée.
fn purge_one<S: QuarantineStore>(
    shown: &Shown,
    store: &S,
    journal: &mut impl Journal,
) -> (PurgeResult, Option<io::Error>) {
    let item = shown.item;
    let planned = Record::PurgePlanned {
        item,
        identity: shown.identity.clone(),
    };
    if let Err(error) = journal.append(&planned) {
        return (PurgeResult::NotStarted, Some(error));
    }
    let undecided = |error| (PurgeResult::Undecided, Some(error));
    let failed = |reason: Failure| {
        let record = Record::PurgeFailed {
            item,
            reason: reason.clone(),
        };
        (PurgeResult::Failed(reason), record)
    };
    let (result, record) = match store.open_for_purge(shown) {
        Err(outcome) => {
            // Un dossier déplacé n'est pas l'échec d'un élément : il arrête tout.
            if let Err(error) = store.still_in_place() {
                return undecided(error);
            }
            match outcome {
                Outcome::Failed(reason) => failed(reason),
                // Ignoré : toujours un fichier en quarantaine. Introuvable ou
                // substitut : un échec, comme à l'affichage.
                Outcome::Ignored(reason) => match store.seen_in_quarantine(item) {
                    Ok(Seen::File(_)) => {
                        (PurgeResult::Ignored(reason), Record::PurgeIgnored { item })
                    }
                    Ok(Seen::Nothing) => failed(Failure::Io(Cause::MissingFromQuarantine.into())),
                    Ok(Seen::NotAFile) => failed(Failure::Io(Cause::ReplacedInQuarantine.into())),
                    Err(error) => return undecided(error),
                },
            }
        }
        Ok(element) => {
            // Sans journal, la destruction ne laisserait aucune trace.
            if let Err(error) = journal.still_on_disk() {
                return (PurgeResult::NotStarted, Some(error));
            }
            let allocated = store.allocated(&element);
            let destroyed = store.purge_element(element);
            if destroyed.is_ok()
                && let Err(error) = store.sync_files()
            {
                return undecided(error);
            }
            // Le disque tranche, pas la réponse du système.
            let seen = match store.seen_in_quarantine(item) {
                Ok(seen) => seen,
                Err(error) => return undecided(error),
            };
            match (destroyed, seen) {
                (Ok(()), Seen::Nothing) => (
                    PurgeResult::Purged {
                        allocated,
                        links: shown.links,
                    },
                    Record::Purged { item },
                ),
                (Err(reason), Seen::File(_) | Seen::NotAFile) => failed(reason),
                (Ok(()), Seen::File(_) | Seen::NotAFile) => {
                    return undecided(Cause::StillVisible.into());
                }
                (Err(_), Seen::Nothing) => {
                    return undecided(Cause::GoneAfterFailure.into());
                }
            }
        }
    };
    // Écrite dans un journal effacé entre-temps, l'issue serait perdue : tout s'arrête.
    let written = journal
        .append(&record)
        .and_then(|()| journal.still_on_disk());
    (result, written.err())
}

#[cfg(test)]
mod tests;
