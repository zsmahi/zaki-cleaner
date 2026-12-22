//! Début de toute commande qui touche la quarantaine, et la commande Nettoyer.
//!
//! L'ordre est tenu ici, pas par l'appelant : dossier validé, verrou, puis
//! réconciliation de chaque exécution, puis la commande. Sans verrou, aucun accès
//! aux exécutions : seul `LockedQuarantine` les ouvre ou les crée.

use std::path::PathBuf;
use std::time::SystemTime;

use zaki_domain::{
    ApprovedPlan, ElementState, Header, JOURNAL_SCHEMA, Record, Rule, Seen, element_states,
};

use crate::execute::{ExecutionReport, ReconcileError, execute, reconcile_all};
use crate::ports::{
    Environment, LockedQuarantine, Quarantine, QuarantineStore, QuarantineUnavailable,
};
use crate::quarantine::validate_quarantine_dir;

/// Ce que la réconciliation a fait d'une exécution.
#[derive(Debug)]
pub struct Reconciled {
    pub execution: String,
    /// Issues ajoutées, élément par élément, ou pourquoi l'exécution n'a pas été
    /// réconciliée.
    pub outcome: Result<Vec<ReconciledItem>, ReconcileError>,
}

/// Une issue ajoutée par la réconciliation, avec les deux chemins de l'élément.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciledItem {
    pub record: Record,
    pub origin: PathBuf,
    pub in_quarantine: PathBuf,
    /// Purge non exécutée parce qu'autre chose qu'un fichier porte ce numéro, ou que
    /// cela n'a pas pu être relu : l'outil ne le purgera pas.
    pub not_a_file: bool,
}

impl Reconciled {
    /// Exécution non réconciliée, ou élément introuvable, substitut conservé ou purge
    /// empêchée par autre chose qu'un fichier : à signaler en évidence, code 3.
    pub fn needs_attention(&self) -> bool {
        match &self.outcome {
            Err(_) => true,
            Ok(items) => items.iter().any(|item| {
                item.not_a_file
                    || matches!(
                        item.record,
                        Record::Missing { .. }
                            | Record::KeptSubstitute { .. }
                            | Record::RestoreMissing { .. }
                    )
            }),
        }
    }
}

fn io_unavailable(error: std::io::Error) -> QuarantineUnavailable {
    QuarantineUnavailable::Io(error.to_string())
}

fn validated(env: &impl Environment) -> Result<PathBuf, QuarantineUnavailable> {
    validate_quarantine_dir(env).map_err(QuarantineUnavailable::Refused)
}

/// Dossier de la quarantaine validé, et le volume où il est ou sera créé : un
/// constat d'un autre volume n'entre pas dans le plan. Rien n'est créé.
pub fn quarantine_volume(
    env: &impl Environment,
    quarantine: &impl Quarantine,
) -> Result<u64, QuarantineUnavailable> {
    quarantine.volume(&validated(env)?).map_err(io_unavailable)
}

/// Dossier validé, verrou pris, chaque exécution réconciliée. Le verrou est tenu
/// par la valeur rendue. Une exécution illisible ou non réconciliée est
/// signalée et n'arrête pas les autres, indépendantes d'elle.
pub(crate) fn begin<Q: Quarantine>(
    env: &impl Environment,
    quarantine: &Q,
) -> Result<(Q::Locked, Vec<Reconciled>), QuarantineUnavailable> {
    let locked = quarantine.lock(&validated(env)?)?;
    let names = locked.executions().map_err(io_unavailable)?;
    let reconciled = names
        .into_iter()
        .map(|name| {
            let outcome = match locked.open(&name) {
                Err(reason) => Err(ReconcileError::Unreadable(reason)),
                Ok(mut execution) => {
                    reconcile_all(&execution.store, &execution.records, &mut execution.journal)
                        .map(|added| with_paths(&execution.records, &execution.store, added))
                }
            };
            Reconciled {
                execution: name,
                outcome,
            }
        })
        .collect();
    Ok((locked, reconciled))
}

/// Les issues ajoutées, avec le chemin d'origine (lu dans `Planned`) et le chemin
/// en quarantaine de leur élément. `Finished` n'en a pas.
fn with_paths(
    records: &[Record],
    store: &impl QuarantineStore,
    added: Vec<Record>,
) -> Vec<ReconciledItem> {
    let origin = |item: u64| {
        records.iter().find_map(|record| match record {
            Record::Planned(planned) if planned.item == item => Some(planned.origin.clone()),
            _ => None,
        })
    };
    added
        .into_iter()
        .filter_map(|record| {
            let item = record.item()?;
            Some(ReconciledItem {
                origin: origin(item)?,
                in_quarantine: store.path_in_quarantine(item),
                not_a_file: matches!(record, Record::PurgeNotExecuted { .. })
                    && !matches!(store.seen_in_quarantine(item), Ok(Seen::File(_))),
                record,
            })
        })
        .collect()
}

/// Ce que la commande Nettoyer a fait.
#[derive(Debug)]
pub struct CleanReport {
    pub reconciled: Vec<Reconciled>,
    /// Nom de l'exécution ; aucun si elle n'a pas pu être créée.
    pub execution: Option<String>,
    pub report: ExecutionReport,
}

impl CleanReport {
    /// Code 3 : l'exécution a un échec, ou la réconciliation a quelque chose à
    /// signaler.
    pub fn has_failure(&self) -> bool {
        self.report.has_failure() || self.reconciled.iter().any(Reconciled::needs_attention)
    }
}

/// Exécute un plan approuvé à l'instant : quarantaine validée et verrouillée,
/// exécutions précédentes réconciliées, nouvelle exécution créée, puis le plan.
/// Si l'exécution ne peut pas être créée, rien ne bouge et le rapport le dit.
pub fn clean<Q: Quarantine>(
    plan: ApprovedPlan,
    rules: &[Rule],
    env: &impl Environment,
    quarantine: &Q,
    scanned_at: SystemTime,
) -> Result<CleanReport, QuarantineUnavailable> {
    let approved_at = env.now();
    let (locked, reconciled) = begin(env, quarantine)?;
    let (execution, report) = match locked.create() {
        Err(error) => (None, ExecutionReport::not_started(&plan, &error)),
        Ok(mut execution) => {
            let header = Header {
                execution: execution.name.clone(),
                scanned_at,
                approved_at,
                schema: JOURNAL_SCHEMA,
            };
            let report = execute(
                plan,
                rules,
                env,
                &execution.store,
                &mut execution.journal,
                header,
            );
            (Some(execution.name), report)
        }
    };
    Ok(CleanReport {
        reconciled,
        execution,
        report,
    })
}

/// Un élément d'une exécution, avec son chemin complet en quarantaine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedElement {
    pub state: ElementState,
    pub in_quarantine: PathBuf,
}

/// Une exécution telle que son journal la décrit après réconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionSummary {
    pub name: String,
    pub header: Option<Header>,
    /// Ses éléments, ou pourquoi elle est illisible.
    pub elements: Result<Vec<ListedElement>, String>,
}

#[derive(Debug)]
pub struct Listing {
    pub reconciled: Vec<Reconciled>,
    pub executions: Vec<ExecutionSummary>,
}

impl Listing {
    /// Code 3 : une exécution illisible, ou la réconciliation a quelque chose à
    /// signaler.
    pub fn has_failure(&self) -> bool {
        self.reconciled.iter().any(Reconciled::needs_attention)
            || self.executions.iter().any(|e| e.elements.is_err())
    }
}

/// Les exécutions de la quarantaine et l'état de leurs éléments, après le
/// verrou et la réconciliation. Aucun fichier ne bouge ; la quarantaine est
/// créée vide si elle manque, comme par toute commande qui la verrouille.
pub fn list<Q: Quarantine>(
    env: &impl Environment,
    quarantine: &Q,
) -> Result<Listing, QuarantineUnavailable> {
    let (locked, reconciled) = begin(env, quarantine)?;
    // Relues après la réconciliation, qui a pu compléter leurs journaux.
    let names = locked.executions().map_err(io_unavailable)?;
    let executions = names
        .into_iter()
        .map(|name| match locked.open(&name) {
            Err(reason) => ExecutionSummary {
                name,
                header: None,
                elements: Err(reason),
            },
            Ok(execution) => summary(name, &execution.records, &execution.store),
        })
        .collect();
    Ok(Listing {
        reconciled,
        executions,
    })
}

fn summary(name: String, records: &[Record], store: &impl QuarantineStore) -> ExecutionSummary {
    let header = match records.first() {
        Some(Record::Header(header)) => Some(header.clone()),
        _ => None,
    };
    let elements = element_states(records)
        .map(|states| {
            states
                .into_iter()
                .map(|state| ListedElement {
                    in_quarantine: store.path_in_quarantine(state.planned.item),
                    state,
                })
                .collect()
        })
        .map_err(|inconsistent| {
            format!(
                "journal incohérent (enregistrement {})",
                inconsistent.record + 1
            )
        });
    ExecutionSummary {
        name,
        header,
        elements,
    }
}

#[cfg(test)]
pub(crate) mod tests;
