//! Exécuter un plan approuvé, avec un journal écrit avant chaque déplacement, et
//! réconcilier une exécution interrompue.
//!
//! Appelés seulement par `command`, qui tient le verrou de la quarantaine.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};

use zaki_domain::{
    ApprovedPlan, ElementStatus, EvaluationIssue, Failure, Finding, Header, IgnoreReason,
    Inconsistent, Observed, Planned, Record, Rule, Seen, element_states, evaluate, reconcile_purge,
    reconcile_quarantine, reconcile_restore,
};

use crate::browser::{Browsers, CacheLeft};
use crate::ports::{Environment, Journal, Outcome, Progress, QuarantineStore, RootCheck, Step};

/// Issue d'un élément du plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemResult {
    Done,
    Ignored(IgnoreReason),
    PutBack,
    /// Resté en quarantaine : ce n'est pas la cible vérifiée, et sa place est prise.
    KeptModified,
    Failed(Failure),
    /// Introuvable après le déplacement : signalé en évidence.
    Missing,
    /// Un substitut (dossier, lien, jonction) a pris la place de la cible, a été
    /// déplacé et n'a pas pu être remis : conservé en `in_quarantine`, jamais
    /// restauré par l'outil. Signalé en évidence.
    KeptSubstitute {
        in_quarantine: PathBuf,
    },
    /// Déplacé, mais non confirmé (dossiers non synchronisés, ou quarantaine
    /// illisible) : laissé prévu, sans issue, pour qu'une réconciliation tranche.
    Undecided,
    /// Fichier d'un cache de navigateur, laissé à sa place sans être tenté : « non exécuté » au
    /// journal si son dossier était commencé, rien sinon.
    CacheLeft(CacheLeft),
    /// Pas traité : l'exécution s'était arrêtée.
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionReport {
    pub items: Vec<(PathBuf, ItemResult)>,
    /// Taille des éléments mis en quarantaine. Ce n'est pas de l'espace libéré.
    pub quarantined_bytes: u64,
    /// Toujours zéro en v0.2 : rien n'est purgé.
    pub freed_bytes: u64,
    /// Journal non écrit, dossiers non synchronisés ou quarantaine illisible :
    /// tout s'est arrêté là.
    pub stopped: Option<String>,
}

impl ExecutionReport {
    /// Rien n'a commencé : l'exécution n'a pas pu être créée.
    pub(crate) fn not_started(plan: &ApprovedPlan, error: &io::Error) -> Self {
        Self {
            items: plan
                .entries()
                .iter()
                .map(|finding| (finding.path.clone(), ItemResult::NotStarted))
                .collect(),
            quarantined_bytes: 0,
            freed_bytes: 0,
            stopped: Some(error.to_string()),
        }
    }

    /// Code 3 : un élément a échoué, est introuvable ou est un substitut conservé
    /// (à traiter à la main), des fichiers d'un cache de navigateur ont été laissés sans être tentés, ou
    /// l'exécution s'est arrêtée.
    pub fn has_failure(&self) -> bool {
        self.stopped.is_some()
            || self.items.iter().any(|(_, result)| {
                matches!(
                    result,
                    ItemResult::Failed(_)
                        | ItemResult::Missing
                        | ItemResult::KeptSubstitute { .. }
                        | ItemResult::CacheLeft(_)
                )
            })
    }
}

/// Pour chaque élément, dans l'ordre du plan : `Planned` écrit et synchronisé, puis
/// ouverture, relecture et réévaluation (heure et règles actuelles), déplacement,
/// synchronisation des dossiers, seconde lecture, issue écrite. Fin : `Finished`.
/// Si le journal ne peut plus être écrit, plus rien n'est déplacé.
/// Un cache de navigateur a ses conditions en plus (`Browsers`), et tous les `Planned` d'un
/// dossier sont écrits et synchronisés avant son premier déplacement : une remise en place sait
/// ainsi ce qui a été laissé (ADR 0010).
pub(crate) fn execute<S: QuarantineStore>(
    plan: ApprovedPlan,
    rules: &[Rule],
    env: &impl Environment,
    store: &S,
    journal: &mut impl Journal,
    header: Header,
    progress: Progress,
) -> ExecutionReport {
    let mut report = ExecutionReport {
        items: Vec::new(),
        quarantined_bytes: 0,
        freed_bytes: 0,
        stopped: None,
    };
    let entries = plan.entries();
    let stop = |report: &mut ExecutionReport, from: usize, error: io::Error| {
        report.stopped = Some(error.to_string());
        for finding in &entries[from..] {
            report
                .items
                .push((finding.path.clone(), ItemResult::NotStarted));
        }
    };
    if let Err(error) = journal.append(&Record::Header(header)) {
        stop(&mut report, 0, error);
        return report;
    }
    let mut browsers = Browsers::default();
    let mut noted = HashSet::new();
    for (index, finding) in entries.iter().enumerate() {
        let item = index as u64;
        let rule = rules.iter().find(|rule| rule.id == finding.rule_id);
        let mut left = browsers.leave(finding, rule, env);
        if left.is_none() && !noted.contains(&index) {
            let with_it = browsers.rest_of_folder(finding, &entries[index + 1..]);
            let ahead = !with_it.is_empty();
            for next in std::iter::once(index).chain(with_it.into_iter().map(|at| index + 1 + at)) {
                if let Err(error) = journal.append(&planned(next, &entries[next])) {
                    stop(&mut report, index, error);
                    return report;
                }
                noted.insert(next);
                if ahead {
                    // Rien de plus n'est traité, mais l'appelant sait que le travail avance.
                    progress(Step::Preparing(report.items.len()), entries.len());
                }
            }
            if ahead {
                // Écrire la liste a pris du temps : les processus sont relus avant de déplacer.
                browsers.recheck(finding);
                left = browsers.leave(finding, rule, env);
            }
        }
        if let Some(left) = left {
            if noted.contains(&index)
                && let Err(error) = journal.append(&Record::NotExecuted { item })
            {
                stop(&mut report, index, error);
                return report;
            }
            let left = ItemResult::CacheLeft(left);
            report.items.push((finding.path.clone(), left));
            progress(Step::Done(report.items.len()), entries.len());
            continue;
        }
        let processed = process(finding, item, rules, env, store);
        let written = match &processed.record {
            Some(record) => journal.append(record),
            None => Ok(()),
        };
        browsers.after(finding, processed.result == ItemResult::Done);
        report.quarantined_bytes += processed.quarantined_bytes;
        report.items.push((finding.path.clone(), processed.result));
        progress(Step::Done(report.items.len()), entries.len());
        if let Err(error) = written.and(processed.stop) {
            stop(&mut report, index + 1, error);
            return report;
        }
    }
    if let Err(error) = journal.append(&Record::Finished) {
        report.stopped = Some(error.to_string());
    }
    report
}

fn planned(index: usize, finding: &Finding) -> Record {
    Record::Planned(Planned {
        item: index as u64,
        origin: finding.path.clone(),
        identity: finding.identity.clone(),
        rule_id: finding.rule_id.clone(),
        rule_version: finding.rule_version,
    })
}

/// Ce que le traitement d'un élément a produit.
struct Processed {
    result: ItemResult,
    /// Enregistrement de l'issue ; aucun si elle n'a pas pu être établie.
    record: Option<Record>,
    /// Taille de ce qui est resté en quarantaine.
    quarantined_bytes: u64,
    /// Erreur qui arrête tout (synchronisation des dossiers, quarantaine illisible).
    stop: io::Result<()>,
}

fn process<S: QuarantineStore>(
    finding: &Finding,
    item: u64,
    rules: &[Rule],
    env: &impl Environment,
    store: &S,
) -> Processed {
    let recorded = |result, record, quarantined_bytes| Processed {
        result,
        record: Some(record),
        quarantined_bytes,
        stop: Ok(()),
    };
    // Rien n'est décidé ni écrit : l'élément reste prévu et tout s'arrête.
    let undecided = |error| Processed {
        result: ItemResult::Undecided,
        record: None,
        quarantined_bytes: 0,
        stop: Err(error),
    };
    let not_moved = |outcome: Outcome| match outcome {
        Outcome::Ignored(reason) => recorded(
            ItemResult::Ignored(reason),
            Record::Ignored { item, reason },
            0,
        ),
        Outcome::Failed(reason) => recorded(
            ItemResult::Failed(reason.clone()),
            Record::Failed { item, reason },
            0,
        ),
    };
    let target = match verify(finding, rules, env, store) {
        Ok(target) => target,
        Err(outcome) => return not_moved(outcome),
    };
    let moved = match store.move_in(target, item) {
        Ok(moved) => moved,
        Err(outcome) => return not_moved(outcome),
    };
    // Non synchronisé, le déplacement n'est peut-être pas durable : comme à la
    // restauration, aucune issue n'est écrite.
    if let Err(error) = store.sync_dirs(&moved) {
        return undecided(error);
    }
    // Illisible (antivirus, droits) : jamais « introuvable » sans avoir lu.
    let seen = match store.seen_in_quarantine(item) {
        Ok(seen) => seen,
        Err(error) => return undecided(error),
    };
    if seen == Seen::File(finding.identity.clone()) {
        let size = finding.identity.size;
        return recorded(ItemResult::Done, Record::Done { item }, size);
    }
    match (store.move_back(moved), seen) {
        (Ok(()), _) => recorded(ItemResult::PutBack, Record::PutBack { item }, 0),
        (Err(_), Seen::File(identity)) => {
            let size = identity.size;
            let record = Record::KeptModified { item, identity };
            recorded(ItemResult::KeptModified, record, size)
        }
        (Err(_), Seen::NotAFile) => {
            let in_quarantine = store.path_in_quarantine(item);
            let result = ItemResult::KeptSubstitute { in_quarantine };
            recorded(result, Record::KeptSubstitute { item }, 0)
        }
        // Rien en quarantaine, et rien remis.
        (Err(_), Seen::Nothing) => recorded(ItemResult::Missing, Record::Missing { item }, 0),
    }
}

/// Racine recontrôlée, cible ouverte et relue, puis réévaluée par le domaine avec
/// l'heure et les règles actuelles : même règle, même version, même identité.
fn verify<S: QuarantineStore>(
    finding: &Finding,
    rules: &[Rule],
    env: &impl Environment,
    store: &S,
) -> Result<S::Target, Outcome> {
    let ignored = Outcome::Ignored;
    let rule = rules
        .iter()
        .find(|rule| rule.id == finding.rule_id && rule.version == finding.rule_version)
        .filter(|rule| rule.platforms.contains(&env.platform()))
        .ok_or(ignored(IgnoreReason::NoLongerSelected))?;
    let protected = env
        .protected_paths()
        .map_err(|_| ignored(IgnoreReason::Protected))?;
    let root = accepted_root(rule, &finding.path, env).ok_or(ignored(IgnoreReason::Protected))?;
    if !protected.allows_root(&root) {
        return Err(ignored(IgnoreReason::Protected));
    }
    let check = RootCheck { root, protected };
    let target = store.open_target(&finding.path, &check)?;
    let candidate = store.reread(&target)?;
    if candidate.identity != finding.identity {
        return Err(ignored(IgnoreReason::Changed));
    }
    match evaluate(rule, &candidate, &check.protected, env.now()) {
        Ok(Some(_)) => Ok(target),
        Ok(None) => Err(ignored(IgnoreReason::NoLongerSelected)),
        Err(EvaluationIssue::ProtectedTarget) => Err(ignored(IgnoreReason::Protected)),
        // Un problème, pas un silence (conception, « Déterminisme ») : échec explicite.
        Err(EvaluationIssue::FutureTimestamp) => Err(Outcome::Failed(Failure::Io(
            "date de modification dans le futur".into(),
        ))),
    }
}

/// La racine de la règle, acceptée maintenant. Pour un navigateur, le dossier de cache où est
/// la cible.
fn accepted_root(rule: &Rule, target: &Path, env: &impl Environment) -> Option<PathBuf> {
    if rule.root.is_browser() {
        let folder = env.cache_folder(rule.root, target)?;
        return folder.unusable.is_none().then_some(folder.path);
    }
    let root = env.resolve(rule.root).ok()?;
    let allowed = env.allowed_roots(rule.root);
    let same = |allowed: &PathBuf| allowed.as_os_str() == root.as_os_str();
    allowed.iter().any(same).then_some(root)
}

#[derive(Debug)]
pub enum ReconcileError {
    /// Journal incohérent : exécution illisible, rien n'est ajouté.
    Inconsistent(Inconsistent),
    Journal(io::Error),
    /// Disque illisible : rien n'est ajouté, l'exécution reste à réconcilier.
    Read(io::Error),
    /// Journal illisible : l'exécution n'est ni réconciliée ni restaurable.
    Unreadable(String),
}

/// Remet le journal d'une exécution en accord avec le disque : une issue pour
/// chaque élément qui n'en a pas, puis `Finished` s'il manque. N'ajoute que des
/// enregistrements ; aucun fichier ne bouge (ADR 0002). Tout est lu avant d'écrire :
/// un disque illisible n'ajoute rien. Rend ce qui a été ajouté.
pub(crate) fn reconcile_all<S: QuarantineStore>(
    store: &S,
    records: &[Record],
    journal: &mut impl Journal,
) -> Result<Vec<Record>, ReconcileError> {
    let states = element_states(records).map_err(ReconcileError::Inconsistent)?;
    // En-tête jamais écrit : rien n'a bougé, et `Finished` sans en-tête rendrait
    // le journal incohérent.
    if records.is_empty() {
        return Ok(Vec::new());
    }
    let mut added = Vec::new();
    for state in &states {
        let planned = &state.planned;
        let in_quarantine = || {
            store
                .seen_in_quarantine(planned.item)
                .map_err(ReconcileError::Read)
        };
        let observe = || -> Result<Observed, ReconcileError> {
            Ok(Observed {
                in_quarantine: in_quarantine()?,
                at_origin: store
                    .seen_at(&planned.origin)
                    .map_err(ReconcileError::Read)?,
            })
        };
        let record = match &state.status {
            ElementStatus::Pending => reconcile_quarantine(planned, &observe()?),
            ElementStatus::RestorePending { source, .. } => {
                reconcile_restore(planned.item, source, &observe()?)
            }
            ElementStatus::PurgePending { .. } => reconcile_purge(planned.item, &in_quarantine()?),
            ElementStatus::InQuarantine { .. }
            | ElementStatus::NotMoved
            | ElementStatus::Restored
            | ElementStatus::Missing
            | ElementStatus::KeptSubstitute
            | ElementStatus::Purged { .. } => continue,
        };
        added.push(record);
    }
    if !records.contains(&Record::Finished) {
        added.push(Record::Finished);
    }
    for record in &added {
        journal.append(record).map_err(ReconcileError::Journal)?;
    }
    Ok(added)
}

#[cfg(test)]
pub(crate) mod tests;
