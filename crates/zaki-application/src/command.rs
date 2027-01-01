//! Début de toute commande qui touche la quarantaine, et la commande Nettoyer.
//!
//! L'ordre est tenu ici, pas par l'appelant : dossier validé, verrou, puis
//! réconciliation de chaque exécution, puis la commande. Sans verrou, aucun accès
//! aux exécutions : seul `LockedQuarantine` les ouvre ou les crée.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_domain::{
    ApprovedPlan, Cause, Detail, ElementState, ElementStatus, Header, JOURNAL_SCHEMA, Record, Rule,
    RuleId, Seen, element_states,
};

use crate::execute::{ExecutionReport, ReconcileError, execute, reconcile_all};
use crate::ports::{
    EntryKind, Environment, Execution, FoundEntry, LockedQuarantine, Progress, Quarantine,
    QuarantineStore, QuarantineUnavailable,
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
    /// Purge non exécutée parce qu'autre chose qu'un fichier porte ce numéro : l'outil
    /// ne le purgera pas.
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
    QuarantineUnavailable::Io(error.into())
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

/// Exécution refusée avant toute action : code 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionRefused {
    Unavailable(QuarantineUnavailable),
    UnknownExecution(String),
    /// Journal ou dossiers illisibles, ou journal incohérent.
    Unreadable(Detail),
    /// Purge seulement : le journal n'est pas en accord avec le disque.
    NotReconciled,
    UnknownElements(Vec<u64>),
    UnknownRule(String),
    ReversedRange(u64, u64),
    /// Restauration seulement : une partie d'un cache de navigateur, qui revient entier.
    PartialCache(RuleId),
}

/// Exécution ouverte, sa réconciliation faite, sous le verrou.
pub(crate) struct Opened<Q: Quarantine> {
    pub(crate) reconciled: Vec<Reconciled>,
    pub(crate) execution: OpenedExecution<Q>,
    pub(crate) states: Vec<ElementState>,
    // En dernier : le verrou est rendu après la fermeture de l'exécution.
    pub(crate) _locked: Q::Locked,
}

pub(crate) type OpenedExecution<Q> = Execution<
    <<Q as Quarantine>::Locked as LockedQuarantine>::Journal,
    <<Q as Quarantine>::Locked as LockedQuarantine>::Store,
>;

/// Début d'une commande sur une seule exécution : `begin`, puis l'exécution `name`,
/// relue après sa réconciliation.
pub(crate) fn open_execution<Q: Quarantine>(
    name: &str,
    env: &impl Environment,
    quarantine: &Q,
) -> Result<Opened<Q>, ExecutionRefused> {
    let (locked, reconciled) = begin(env, quarantine).map_err(ExecutionRefused::Unavailable)?;
    let names = locked
        .executions()
        .map_err(|error| ExecutionRefused::Unavailable(io_unavailable(error)))?;
    if !names.iter().any(|known| known == name) {
        return Err(ExecutionRefused::UnknownExecution(name.into()));
    }
    let execution = locked.open(name).map_err(ExecutionRefused::Unreadable)?;
    let states = element_states(&execution.records).map_err(|inconsistent| {
        ExecutionRefused::Unreadable(Cause::JournalInconsistent(inconsistent.record + 1).into())
    })?;
    Ok(Opened {
        reconciled,
        execution,
        states,
        _locked: locked,
    })
}

/// Ce qu'une commande désigne dans une exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Item(u64),
    /// Bornes comprises, toutes deux connues ; jamais développée.
    Range(u64, u64),
    Rule(String),
}

/// Les éléments choisis, sans doublon, et ceux nommés un par un.
pub(crate) struct Selection<'a> {
    pub(crate) states: Vec<&'a ElementState>,
    /// Désignés par leur numéro : ne rien pouvoir en faire est un échec. Une plage ou
    /// une règle ne prend, comme une commande sans liste, que ceux qui sont concernés.
    pub(crate) named: HashSet<u64>,
}

/// Les éléments désignés, dans l'ordre donné et sans doublon ; sans liste, ceux dont
/// l'état est `concerned`. Un seul élément, une seule borne ou une seule règle inconnus,
/// ou une plage inversée, et tout est refusé.
pub(crate) fn select<'a>(
    states: &'a [ElementState],
    selectors: Option<&[Selector]>,
    concerned: impl Fn(&ElementStatus) -> bool,
) -> Result<Selection<'a>, ExecutionRefused> {
    let concerned = |state: &&ElementState| concerned(&state.status);
    let Some(selectors) = selectors else {
        return Ok(Selection {
            states: states.iter().filter(concerned).collect(),
            named: HashSet::new(),
        });
    };
    let known: HashMap<u64, &ElementState> = states
        .iter()
        .map(|state| (state.planned.item, state))
        .collect();
    let mut unknown = Vec::new();
    for selector in selectors {
        let items = match selector {
            Selector::Item(item) => vec![*item],
            Selector::Range(first, last) if first > last => {
                return Err(ExecutionRefused::ReversedRange(*first, *last));
            }
            Selector::Range(first, last) => vec![*first, *last],
            Selector::Rule(rule) => {
                if !states.iter().any(|state| state.planned.rule_id.0 == *rule) {
                    return Err(ExecutionRefused::UnknownRule(rule.clone()));
                }
                Vec::new()
            }
        };
        unknown.extend(items.into_iter().filter(|item| !known.contains_key(item)));
    }
    if !unknown.is_empty() {
        return Err(ExecutionRefused::UnknownElements(unknown));
    }
    let (mut seen, mut named) = (HashSet::new(), HashSet::new());
    let mut selected = Vec::new();
    for selector in selectors {
        let chosen: Vec<&ElementState> = match selector {
            Selector::Item(item) => {
                named.insert(*item);
                known.get(item).copied().into_iter().collect()
            }
            Selector::Range(first, last) => states
                .iter()
                .filter(|state| (*first..=*last).contains(&state.planned.item))
                .filter(concerned)
                .collect(),
            Selector::Rule(rule) => states
                .iter()
                .filter(|state| state.planned.rule_id.0 == *rule)
                .filter(concerned)
                .collect(),
        };
        selected.extend(
            chosen
                .into_iter()
                .filter(|state| seen.insert(state.planned.item)),
        );
    }
    Ok(Selection {
        states: selected,
        named,
    })
}

/// Les issues ajoutées, avec le chemin d'origine (lu dans `Planned`) et le chemin
/// en quarantaine de leur élément. `Finished` n'en a pas.
fn with_paths(
    records: &[Record],
    store: &impl QuarantineStore,
    added: Vec<Record>,
) -> Vec<ReconciledItem> {
    let origins: HashMap<u64, &PathBuf> = records
        .iter()
        .filter_map(|record| match record {
            Record::Planned(planned) => Some((planned.item, &planned.origin)),
            _ => None,
        })
        .collect();
    added
        .into_iter()
        .filter_map(|record| {
            let item = record.item()?;
            Some(ReconciledItem {
                origin: (*origins.get(&item)?).clone(),
                in_quarantine: store.path_in_quarantine(item),
                not_a_file: matches!(record, Record::PurgeNotExecuted { .. })
                    && matches!(store.seen_in_quarantine(item), Ok(Seen::NotAFile)),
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
    progress: Progress,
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
                progress,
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
    /// Son dossier, pour un traitement à la main.
    pub folder: PathBuf,
    /// Jours entiers en quarantaine ; `None` : durée inconnue.
    pub days: Option<u64>,
    pub occupied: Occupied,
    /// Entrées de son dossier des fichiers que le journal n'attend pas : jamais purgées.
    pub unexpected: Vec<PathBuf>,
    /// Ses éléments, ou pourquoi elle est illisible.
    pub elements: Result<Vec<ListedElement>, Detail>,
}

/// Place sur le disque des fichiers ordinaires présents, à un seul lien physique.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Occupied {
    pub bytes: u64,
    /// Une place n'a pas pu être lue : `bytes` est un minimum.
    pub at_least: bool,
    /// Fichiers qui ont un autre lien physique : cités, non comptés.
    pub linked: Vec<PathBuf>,
}

fn occupied(contents: Option<&[FoundEntry]>) -> Occupied {
    let Some(contents) = contents else {
        return Occupied {
            at_least: true,
            ..Occupied::default()
        };
    };
    let mut occupied = Occupied::default();
    for entry in contents {
        match (entry.kind, entry.links, entry.allocated) {
            (EntryKind::File, Some(1), Some(allocated)) => {
                occupied.bytes = occupied.bytes.saturating_add(allocated);
            }
            (EntryKind::File, Some(2..), _) => occupied.linked.push(entry.path.clone()),
            (EntryKind::File | EntryKind::Unreadable, ..) => occupied.at_least = true,
            _ => {}
        }
    }
    occupied
}

#[derive(Debug, Default)]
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

    /// Place occupée par toutes les exécutions, et si c'est un minimum.
    pub fn total_occupied(&self) -> (u64, bool) {
        sum(self.executions.iter())
    }

    /// De quoi rappeler : la place de ce qui est de côté depuis 7 jours ou plus, et si c'est un
    /// minimum. Une durée inconnue ne compte pas, ni ce que Zaki ne saurait pas supprimer. Ne désigne rien à remettre ni à supprimer.
    pub fn old_occupied(&self) -> Option<(u64, bool)> {
        const DAYS: u64 = 7;
        let old = |e: &&ExecutionSummary| e.days.is_some_and(|days| days >= DAYS);
        let deletable = |e: &&ExecutionSummary| {
            let mut elements = e.elements.iter().flatten();
            elements.any(|e| matches!(e.state.status, ElementStatus::InQuarantine { .. }))
        };
        let old = self.executions.iter().filter(old).filter(deletable);
        Some(sum(old)).filter(|(bytes, _)| *bytes > 0)
    }
}

fn sum<'a>(executions: impl Iterator<Item = &'a ExecutionSummary>) -> (u64, bool) {
    executions.fold((0, false), |(bytes, at_least), e| {
        let occupied = &e.occupied;
        (
            bytes.saturating_add(occupied.bytes),
            at_least || occupied.at_least,
        )
    })
}

/// Les exécutions de la quarantaine et l'état de leurs éléments, après le
/// verrou et la réconciliation. Aucun fichier ne bouge ; la quarantaine est
/// créée vide si elle manque, comme par toute commande qui la verrouille.
pub fn list<Q: Quarantine>(
    env: &impl Environment,
    quarantine: &Q,
) -> Result<Listing, QuarantineUnavailable> {
    survey(env, quarantine, |_, _, _| {})
}

/// `each` voit aussi le journal de chaque exécution, vide s'il est illisible ou incohérent.
pub(crate) fn survey<Q: Quarantine>(
    env: &impl Environment,
    quarantine: &Q,
    mut each: impl FnMut(&Q::Locked, &str, &[Record]),
) -> Result<Listing, QuarantineUnavailable> {
    let (locked, reconciled) = begin(env, quarantine)?;
    let (dir, now) = (validated(env)?, env.now());
    // Relues après la réconciliation, qui a pu compléter leurs journaux.
    let names = locked.executions().map_err(io_unavailable)?;
    let executions = names
        .into_iter()
        .map(|name| {
            let contents = locked.contents(&name).ok();
            let (header, elements) = match locked.open(&name) {
                Err(reason) => {
                    each(&locked, &name, &[]);
                    (None, Err(reason))
                }
                Ok(execution) => {
                    let described = described(&execution.records, &execution.store);
                    let believed = described.1.is_ok();
                    let records = if believed { &*execution.records } else { &[] };
                    each(&locked, &name, records);
                    described
                }
            };
            ExecutionSummary {
                folder: dir.join(&name),
                days: header.as_ref().and_then(|h| h.days_in_quarantine(now)),
                occupied: occupied(contents.as_deref()),
                unexpected: unexpected(contents.as_deref(), &elements),
                name,
                header,
                elements,
            }
        })
        .collect();
    Ok(Listing {
        reconciled,
        executions,
    })
}

fn unexpected(
    contents: Option<&[FoundEntry]>,
    elements: &Result<Vec<ListedElement>, Detail>,
) -> Vec<PathBuf> {
    // Journal illisible : rien ne dit ce qui est attendu.
    let (Some(contents), Ok(elements)) = (contents, elements) else {
        return Vec::new();
    };
    let expected: HashSet<u64> = elements
        .iter()
        .filter(|element| match element.state.status {
            ElementStatus::InQuarantine { .. }
            | ElementStatus::KeptSubstitute
            | ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. } => true,
            ElementStatus::NotMoved
            | ElementStatus::Restored
            | ElementStatus::Missing
            | ElementStatus::Purged { .. } => false,
        })
        .map(|element| element.state.planned.item)
        .collect();
    contents
        .iter()
        .filter(|entry| !entry.item.is_some_and(|item| expected.contains(&item)))
        .map(|entry| entry.path.clone())
        .collect()
}

/// L'en-tête et les éléments, ou pourquoi ils sont illisibles.
fn described(
    records: &[Record],
    store: &impl QuarantineStore,
) -> (Option<Header>, Result<Vec<ListedElement>, Detail>) {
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
        .map_err(|inconsistent| Cause::JournalInconsistent(inconsistent.record + 1).into());
    (header, elements)
}

#[cfg(test)]
pub(crate) mod tests;
