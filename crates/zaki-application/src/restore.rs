//! Restaurer les éléments d'une exécution : chacun retourne à son chemin d'origine,
//! revalidé maintenant, sans jamais rien écraser. Pas de confirmation : une
//! restauration ne peut rien détruire.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use zaki_domain::{
    Cause, Detail, ElementStatus, Failure, FreedSpace, Operation, Planned, Platform, Record,
    RootVar, Rule, RuleId, Seen, TargetIdentity, is_within,
};

use crate::browser::{CacheLeft, Caches};
use crate::command::{ExecutionRefused, Opened, Reconciled, Selector, open_execution, select};
use crate::history::Recorded;
use crate::ports::{Environment, Journal, Progress, Quarantine, QuarantineStore, RootCheck, Step};
use crate::rules::builtin_rules;
use crate::scan::{IssueKind, SkipReason};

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
    /// Son dossier de racine n'est plus là ou n'est plus celui que l'outil utilise : rien
    /// n'est écrit, et Zaki ne le recrée pas.
    RootGone {
        expected: PathBuf,
        reason: SkipReason,
    },
    /// Fichier d'un cache de navigateur qui ne peut pas revenir entier : rien n'est écrit.
    CacheLeft(CacheLeft),
    /// Échec explicite ; l'élément reste en quarantaine.
    Failed(Failure),
    /// Absent de la quarantaine.
    Missing,
    /// Pas en quarantaine : resté à l'origine, introuvable, ou substitut conservé.
    NotRestorable(ElementStatus),
    /// Substitut conservé, absent du disque : réglé.
    SubstituteRemoved,
    /// Commencé, puis tout s'est arrêté : la prochaine commande le réconcilie.
    Interrupted,
    /// Pas traité : tout s'était arrêté.
    NotStarted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoredItem {
    pub item: u64,
    pub rule_id: RuleId,
    pub origin: PathBuf,
    /// Chemin complet en quarantaine.
    pub in_quarantine: PathBuf,
    pub result: RestoreResult,
}

#[derive(Debug)]
pub struct RestoreReport {
    pub reconciled: Vec<Reconciled>,
    pub items: Vec<RestoredItem>,
    /// Désignés par leur numéro : un élément non restaurable est alors un échec.
    named: HashSet<u64>,
    /// Journal non écrit, dossiers non synchronisés ou quarantaine illisible :
    /// tout s'est arrêté là.
    pub stopped: Option<Detail>,
    /// Pourquoi l'historique ne dit rien de cette restauration. Jamais un échec.
    pub unrecorded: Option<Detail>,
}

impl RestoreReport {
    /// Code 3 : un élément n'a pas pu être restauré, est introuvable ou est un
    /// substitut conservé, tout s'est arrêté, ou la réconciliation a quelque chose
    /// à signaler.
    pub fn has_failure(&self) -> bool {
        self.stopped.is_some()
            || self.reconciled.iter().any(Reconciled::needs_attention)
            || self.items.iter().any(|item| match &item.result {
                RestoreResult::Restored { .. }
                | RestoreResult::AlreadyRestored
                | RestoreResult::SubstituteRemoved => false,
                RestoreResult::NotRestorable(
                    ElementStatus::Missing | ElementStatus::KeptSubstitute,
                ) => true,
                RestoreResult::NotRestorable(_) => self.named.contains(&item.item),
                _ => true,
            })
    }
}

/// Restaure les éléments `items` de l'exécution `execution`, ou, sans liste,
/// tous ceux qui ont quitté leur place. Commence comme toute commande : dossier
/// validé, verrou, réconciliation ; puis, pour chaque élément : destination
/// revalidée, `RestorePlanned` synchronisé, dossiers manquants recréés et notés,
/// déplacement sans écrasement, synchronisation, issue synchronisée. Un dossier de cache de
/// navigateur revient entier, son index en dernier, ou pas du tout (`Caches`).
pub fn restore<Q: Quarantine>(
    execution: &str,
    items: Option<&[Selector]>,
    env: &impl Environment,
    quarantine: &Q,
    progress: Progress,
) -> Result<RestoreReport, ExecutionRefused> {
    let Opened {
        _locked: locked, // lié en premier, donc rendu en dernier
        reconciled,
        execution: mut opened,
        states,
    } = open_execution(execution, env, quarantine)?;
    // Sans liste, ceux qui ont quitté leur place.
    let mut selected = select(&states, items, |status| *status != ElementStatus::NotMoved)?;
    // Pour l'ordre des racines et les programmes des navigateurs : sans elles, le contrôle des
    // chemins reste le même et aucun cache de navigateur ne revient.
    let rules = builtin_rules().unwrap_or_default();
    let mut caches = Caches::group(&states, &opened.records, &rules, env);
    if let Some(rule) = caches.partial(&selected.states) {
        return Err(ExecutionRefused::PartialCache(rule));
    }
    caches.compare_newer(execution, &locked);
    caches.sort(&mut selected.states);
    let mut report = RestoreReport {
        reconciled,
        items: Vec::new(),
        named: selected.named,
        stopped: None,
        unrecorded: None,
    };
    let mut journal = Recorded::new(&mut opened.journal, opened.records.len());
    if (selected.states.iter()).any(|state| state.can_restore()) {
        journal.start(Operation::Restoration, env.now(), &locked, execution);
    }
    let total = selected.states.len();
    for state in selected.states {
        let planned = &state.planned;
        let result = if report.stopped.is_some() {
            RestoreResult::NotStarted
        } else {
            match &state.status {
                ElementStatus::Restored => RestoreResult::AlreadyRestored,
                ElementStatus::InQuarantine { identity } => {
                    if let Some(left) = caches.leave(state, &rules, env, &opened.store) {
                        RestoreResult::CacheLeft(left)
                    } else {
                        let (result, stop) = restore_one(
                            planned,
                            identity,
                            caches.var(planned.item),
                            env,
                            &rules,
                            &opened.store,
                            &mut journal,
                        );
                        report.stopped = stop.map(Detail::from);
                        let back = matches!(result, RestoreResult::Restored { .. });
                        caches.after(planned.item, back);
                        result
                    }
                }
                ElementStatus::KeptSubstitute
                    if matches!(
                        opened.store.seen_in_quarantine(planned.item),
                        Ok(Seen::Nothing)
                    ) =>
                {
                    RestoreResult::SubstituteRemoved
                }
                other => RestoreResult::NotRestorable(other.clone()),
            }
        };
        report.items.push(RestoredItem {
            item: planned.item,
            rule_id: planned.rule_id.clone(),
            origin: planned.origin.clone(),
            in_quarantine: opened.store.path_in_quarantine(planned.item),
            result,
        });
        progress(Step::Done(report.items.len()), total);
    }
    report.unrecorded = journal.finish(FreedSpace::default(), &locked, execution);
    Ok(report)
}

/// Un élément en quarantaine : son issue, et l'erreur qui arrête tout s'il y en a.
fn restore_one<S: QuarantineStore>(
    planned: &Planned,
    expected: &TargetIdentity,
    browser: Option<RootVar>,
    env: &impl Environment,
    rules: &[Rule],
    store: &S,
    journal: &mut impl Journal,
) -> (RestoreResult, Option<io::Error>) {
    let item = planned.item;
    let check = match destination_check(planned, browser, env, rules) {
        Ok(check) => check,
        Err(refused) => return (refused, None),
    };
    let source = match store.seen_in_quarantine(item) {
        Err(error) => return (RestoreResult::NotStarted, Some(error)),
        Ok(Seen::Nothing) => return (RestoreResult::Missing, None),
        // Rien n'a bougé : rien à écrire au journal.
        Ok(Seen::NotAFile) => {
            let reason = Failure::Io(Cause::NotAFileInQuarantine.into());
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
fn destination_check(
    planned: &Planned,
    browser: Option<RootVar>,
    env: &impl Environment,
    rules: &[Rule],
) -> Result<RootCheck, RestoreResult> {
    let origin = &planned.origin;
    let protected = env.protected_paths().map_err(|_| RestoreResult::Refused)?;
    // Redondant tant qu'une racine acceptée ne contient aucun chemin protégé
    // (`allows_root`) : gardé si cette règle change.
    if !protected.allows_target(origin) {
        return Err(RestoreResult::Refused);
    }
    // Dans un cache de navigateur : son dossier, contrôlé de nouveau pour ce fichier.
    if let Some(var) = browser {
        let folder = env
            .cache_folder(var, origin)
            .ok_or(RestoreResult::Refused)?;
        if let Some(reason) = folder.unusable {
            return Err(RestoreResult::CacheLeft(CacheLeft::Skipped(reason)));
        }
        let root = folder.path;
        return match protected.allows_root(&root) {
            true => Ok(RootCheck { root, protected }),
            false => Err(RestoreResult::Refused),
        };
    }
    // Le journal n'est pas fiable : sa règle ne donne que la première racine essayée. Si elle
    // ne convient pas, toutes sont relues dans l'ordre fixe, qui seul donne la raison du refus.
    // Hors de Windows, seul le dossier temporaire est une racine : à revoir avant d'y ajouter des
    // caches, car deux racines emboîtées n'y donnent pas les mêmes contrôles de propriétaire.
    let noted = rules.iter().find(|rule| rule.id == planned.rule_id);
    let first = noted.map(|rule| rule.root);
    let mut gone = None;
    for var in first.into_iter().chain(RootVar::ALL) {
        let allowed = env.allowed_roots(var);
        let under = |root: &&PathBuf| origin != *root && is_within(origin, root) == Some(true);
        let Some(home) = allowed.iter().find(under) else {
            continue;
        };
        match env.resolve(var) {
            Ok(root) if root.as_os_str() == home.as_os_str() => {
                if protected.allows_root(&root) {
                    return Ok(RootCheck { root, protected });
                }
            }
            // Seul le dossier temporaire se résout ailleurs sans erreur.
            Ok(_) => {
                let variable = match env.platform() {
                    Platform::Windows => crate::text::TMP_OR_TEMP,
                    Platform::MacOs | Platform::Linux => "TMPDIR",
                };
                gone = Some((home.clone(), SkipReason::Moved { variable }));
            }
            Err(issue) => {
                let reason = match issue.kind {
                    IssueKind::Skipped(reason) => reason,
                    _ => SkipReason::Absent,
                };
                gone = Some((home.clone(), reason));
            }
        }
    }
    Err(match gone {
        Some((expected, reason)) => RestoreResult::RootGone { expected, reason },
        None => RestoreResult::Refused,
    })
}

#[cfg(test)]
pub(crate) mod tests;
