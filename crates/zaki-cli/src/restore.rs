//! `zaki quarantine [<exécution>]` et `zaki restore <exécution> [<élément>…]`. Pas de
//! confirmation : une restauration n'écrase jamais rien.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::PathBuf;

use zaki_application::{
    EntryKind, Environment, ExecutionRefused, ExecutionSummary, Lang, ListedElement, Quarantine,
    RestoreResult, Selector, SkipReason, list, restore,
};
use zaki_domain::{ElementStatus, RuleId};

use crate::render::{
    browser_reason, cache_left, detail, disk_space, display_path, duration, format_size,
    reconciled, refusal, say, still_there, stopped_line, substitute, unavailable,
};
use crate::summary::{LOST, Line, PROGRESS_EVERY, files, many_lost, progress, report};

/// Les exécutions, leurs éléments résumés par règle ; un problème est toujours listé, sauf
/// les introuvables d'un arrêt s'ils sont nombreux (`many_lost`).
/// Code 0, 1 (refus) ou 3.
pub fn quarantine(
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    shown(None, env, quarantine, output)
}

/// Une seule exécution, avec chacun de ses éléments et son numéro.
pub fn quarantine_execution(
    execution: &str,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    shown(Some(execution), env, quarantine, output)
}

fn shown(
    only: Option<&str>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    let listing = match list(env, quarantine) {
        Ok(listing) => listing,
        Err(error) => return say(output, &format!("{}\n", unavailable(Lang::Fr, &error)), 1),
    };
    let mut text = reconciled(&listing.reconciled, quarantine);
    let mut executions = listing.executions.iter();
    if let Some(name) = only {
        let Some(execution) = executions.find(|execution| execution.name == name) else {
            let unknown = refusal(&ExecutionRefused::UnknownExecution(name.into()));
            return say(output, &format!("{text}{unknown}\n"), 1);
        };
        text.push_str(&execution_text(execution, true, quarantine));
    } else {
        for execution in executions {
            text.push_str(&execution_text(execution, false, quarantine));
        }
        if listing.executions.is_empty() {
            text.push_str("La quarantaine est vide.\n");
        } else {
            let (bytes, at_least) = listing.total_occupied();
            let _ = writeln!(
                text,
                "Total : {}\nChaque élément et son numéro : zaki quarantine <exécution>",
                disk_space(Lang::Fr, bytes, at_least)
            );
        }
    }
    say(output, &text, if listing.has_failure() { 3 } else { 0 })
}

/// `every` : un élément par ligne ; sinon comptés par règle et par état, sauf ceux qui
/// ont un problème. Les introuvables d'un arrêt se comptent aussi s'ils sont nombreux (`many_lost`).
fn execution_text(
    execution: &ExecutionSummary,
    every: bool,
    quarantine: &impl Quarantine,
) -> String {
    let occupied = &execution.occupied;
    let since = match execution.days {
        Some(_) => format!("{} en quarantaine", duration(execution.days)),
        None => duration(None),
    };
    let space = match occupied.bytes {
        0 if occupied.at_least => "place sur le disque inconnue".into(),
        bytes => disk_space(Lang::Fr, bytes, occupied.at_least),
    };
    let mut text = format!("Exécution {} : {since}, {space}\n", execution.name);
    match &execution.elements {
        Err(reason) => {
            let (reason, folder) = (detail(Lang::Fr, reason), display_path(&execution.folder));
            let _ = writeln!(text, "  ILLISIBLE, {reason}. Son dossier : {folder}");
        }
        Ok(elements) => {
            let mut counts: BTreeMap<(&RuleId, &str), (usize, u64)> = BTreeMap::new();
            let mut listed = String::new();
            let lost = |element: &ListedElement| element.state.status == ElementStatus::Missing;
            let gone = elements.iter().filter(|element| lost(element));
            let many = many_lost(gone.map(|element| &element.state.planned.rule_id));
            for element in elements {
                let (status, counted) = status(element, quarantine);
                let many = many.contains(&element.state.planned.rule_id);
                let counted = counted.or((many && lost(element)).then_some(LOST));
                let size = size(element);
                match counted {
                    Some(label) if !every => {
                        let rule = &element.state.planned.rule_id;
                        let (count, total) = counts.entry((rule, label)).or_default();
                        *count += 1;
                        *total = total.saturating_add(size);
                    }
                    _ => {
                        let _ = writeln!(
                            listed,
                            "  {}  {}  taille {}  : {status}",
                            element.state.planned.item,
                            display_path(&element.state.planned.origin),
                            format_size(Lang::Fr, size)
                        );
                    }
                }
            }
            for ((rule, label), (count, total)) in counts {
                let (count, total) = (files(Lang::Fr, count), format_size(Lang::Fr, total));
                let _ = writeln!(text, "  {} : {count}, taille {total}, {label}", rule.0);
            }
            text.push_str(&listed);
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
    text
}

/// Conservé modifié : sa taille n'est plus celle du scan.
fn size(element: &ListedElement) -> u64 {
    match &element.state.status {
        ElementStatus::InQuarantine { identity } => identity.size,
        _ => element.state.planned.identity.size,
    }
}

/// L'état d'un élément, et le libellé qui le compte ; `None` : un problème, toujours
/// listé.
fn status(element: &ListedElement, quarantine: &impl Quarantine) -> (String, Option<&'static str>) {
    let place = display_path(&element.in_quarantine);
    let counted = |label: &'static str| (label.to_owned(), Some(label));
    match &element.state.status {
        // Le disque tranche : le journal ne sait pas ce qui a changé depuis.
        ElementStatus::InQuarantine { .. } => match quarantine.kind_of(&element.in_quarantine) {
            EntryKind::File => {
                let label = "en quarantaine";
                (format!("{label} ({place})"), Some(label))
            }
            EntryKind::Nothing => (format!("INTROUVABLE en quarantaine ({place})"), None),
            EntryKind::Unreadable => (format!("ILLISIBLE en quarantaine ({place})"), None),
            kind => (substitute(&element.in_quarantine, kind), None),
        },
        ElementStatus::NotMoved => counted("resté à sa place"),
        ElementStatus::Restored => counted("restauré"),
        ElementStatus::Missing => (LOST.into(), None),
        ElementStatus::KeptSubstitute => {
            let kind = quarantine.kind_of(&element.in_quarantine);
            (substitute(&element.in_quarantine, kind), None)
        }
        ElementStatus::Pending
        | ElementStatus::RestorePending { .. }
        | ElementStatus::PurgePending { .. } => ("en attente de réconciliation".into(), None),
        ElementStatus::Purged { found_gone: false } => counted("purgé"),
        ElementStatus::Purged { found_gone: true } => counted("purgé, constaté après un arrêt"),
    }
}

/// Restaure les éléments nommés, ou tous ceux qui ont quitté leur place. Code 0,
/// 1 (refus) ou 3.
pub fn run(
    execution: &str,
    items: Option<&[Selector]>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    let restored = restore(
        execution,
        items,
        env,
        quarantine,
        &mut progress(output, PROGRESS_EVERY),
    );
    let done = match restored {
        Ok(done) => done,
        Err(refused) => return say(output, &format!("{}\n", refusal(&refused)), 1),
    };
    let mut text = reconciled(&done.reconciled, quarantine);
    let _ = writeln!(text, "Exécution {execution} :");
    let lost = |result: &RestoreResult| {
        matches!(result, RestoreResult::NotRestorable(ElementStatus::Missing))
    };
    let gone = done.items.iter().filter(|item| lost(&item.result));
    let many = many_lost(gone.map(|item| &item.rule_id));
    let lines: Vec<Line> = done
        .items
        .iter()
        .map(|item| {
            let label = result(&item.result, &item.in_quarantine, quarantine);
            let many = many.contains(&item.rule_id);
            Line {
                rule: item.rule_id.clone(),
                text: format!("{}  {} : {label}", item.item, display_path(&item.origin)),
                counted: (counts(&item.result) || many && lost(&item.result)).then_some(label),
            }
        })
        .collect();
    text.push_str(&report(&lines));
    let gone: BTreeSet<(&PathBuf, &SkipReason)> = done
        .items
        .iter()
        .filter_map(|item| match &item.result {
            RestoreResult::RootGone { expected, reason } => Some((expected, reason)),
            _ => None,
        })
        .collect();
    for (expected, reason) in gone {
        let (why, then) = cause(reason);
        let expected = display_path(expected);
        let _ = writeln!(text, "Dossier attendu : {expected} ({why}). {then}");
    }
    if let Some(stopped) = &done.stopped {
        text.push_str(&stopped_line(stopped));
    }
    say(output, &text, if done.has_failure() { 3 } else { 0 })
}

/// Pourquoi le dossier attendu ne reçoit rien, et quoi faire.
fn cause(reason: &SkipReason) -> (String, &'static str) {
    match reason {
        SkipReason::Absent => (
            "absent".into(),
            "Zaki ne le recrée pas : quand il sera de nouveau là, relancez la commande.",
        ),
        SkipReason::Moved { variable } => (
            format!("la variable {variable} mène ailleurs"),
            "Rien n'est restauré ailleurs : retirez cette variable, puis relancez la commande.",
        ),
        SkipReason::NotAFolder => (
            "un lien, une jonction ou un fichier a pris sa place".into(),
            "Rien n'est restauré à travers : remettez un vrai dossier, puis relancez la commande.",
        ),
        SkipReason::Unreadable(error) => (
            format!("illisible, {}", detail(Lang::Fr, error)),
            "Quand il sera lisible, relancez la commande.",
        ),
        SkipReason::Browser(reason) => (
            browser_reason(Lang::Fr, reason),
            "Relancez la commande plus tard.",
        ),
    }
}

/// Réussite ou rien à faire : peut être compté. Le reste est toujours listé.
fn counts(result: &RestoreResult) -> bool {
    match result {
        RestoreResult::Restored { modified } => !modified,
        RestoreResult::AlreadyRestored
        | RestoreResult::SubstituteRemoved
        | RestoreResult::CacheLeft(_)
        | RestoreResult::NotStarted => true,
        RestoreResult::NotRestorable(status) => matches!(
            status,
            ElementStatus::NotMoved | ElementStatus::Restored | ElementStatus::Purged { .. }
        ),
        RestoreResult::Refused
        | RestoreResult::RootGone { .. }
        | RestoreResult::Failed(_)
        | RestoreResult::Missing
        | RestoreResult::Interrupted => false,
    }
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
        RestoreResult::RootGone { expected, .. } => format!(
            "REFUSÉ, dossier attendu indisponible : {}",
            display_path(expected)
        ),
        RestoreResult::CacheLeft(left) => {
            format!("LAISSÉ en quarantaine, {}", cache_left(Lang::Fr, left))
        }
        RestoreResult::Failed(reason) => still_there(reason, in_quarantine, quarantine),
        RestoreResult::Missing => "INTROUVABLE en quarantaine".into(),
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => {
            substitute(in_quarantine, quarantine.kind_of(in_quarantine))
        }
        RestoreResult::SubstituteRemoved => "substitut retiré".into(),
        RestoreResult::NotRestorable(ElementStatus::Missing) => LOST.into(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use zaki_application::QuarantineUnavailable;
    use zaki_domain::{Failure, Planned, TargetIdentity};
    use zaki_infra::{FsQuarantine, LockedFsQuarantine};

    /// Chaque problème garde sa ligne, quel que soit le nombre d'éléments.
    #[test]
    fn every_restore_problem_is_listed() {
        let identity = TargetIdentity {
            volume: 1,
            file: 1,
            size: 1,
            modified: std::time::SystemTime::UNIX_EPOCH,
        };
        let gone = RestoreResult::RootGone {
            expected: "x".into(),
            reason: SkipReason::Absent,
        };
        for problem in [
            RestoreResult::Restored { modified: true },
            RestoreResult::Refused,
            gone,
            RestoreResult::Failed(Failure::Occupied),
            RestoreResult::Missing,
            RestoreResult::Interrupted,
            RestoreResult::NotRestorable(ElementStatus::KeptSubstitute),
            RestoreResult::NotRestorable(ElementStatus::Missing),
            RestoreResult::NotRestorable(ElementStatus::Pending),
            RestoreResult::NotRestorable(ElementStatus::PurgePending { identity }),
        ] {
            assert!(!counts(&problem), "{problem:?}");
        }
        assert!(counts(&RestoreResult::Restored { modified: false }));
        assert!(counts(&RestoreResult::AlreadyRestored));
    }

    #[test]
    fn each_cause_has_its_own_words() {
        let said = |reason: SkipReason| {
            let (why, then) = cause(&reason);
            format!("{why} | {then}")
        };
        let absent = said(SkipReason::Absent);
        assert!(absent.starts_with("absent | Zaki ne le recrée pas"));
        let variable = "PIP_CACHE_DIR";
        let moved = said(SkipReason::Moved { variable });
        assert!(moved.starts_with("la variable PIP_CACHE_DIR mène ailleurs | "));
        assert!(moved.contains("retirez cette variable"));
        let link = said(SkipReason::NotAFolder);
        assert!(link.starts_with("un lien, une jonction ou un fichier a pris sa place | "));
        let unreadable = said(SkipReason::Unreadable(zaki_domain::Detail::Noted(
            "refusé\n".into(),
        )));
        assert!(unreadable.starts_with("illisible, noté au journal : refusé\\u{a} | "));
    }

    /// Dit toujours la même chose de ce qui est en quarantaine.
    struct Fixed(EntryKind);

    impl Quarantine for Fixed {
        type Locked = LockedFsQuarantine;
        fn volume(&self, dir: &Path) -> std::io::Result<u64> {
            FsQuarantine.volume(dir)
        }
        fn lock(&self, dir: &Path) -> Result<LockedFsQuarantine, QuarantineUnavailable> {
            FsQuarantine.lock(dir)
        }
        fn kind_of(&self, _: &Path) -> EntryKind {
            self.0
        }
    }

    /// `zaki quarantine` : un problème n'est jamais seulement compté.
    #[test]
    fn every_listing_problem_is_listed() {
        let identity = TargetIdentity {
            volume: 1,
            file: 1,
            size: 1,
            modified: std::time::SystemTime::UNIX_EPOCH,
        };
        let element = |status| ListedElement {
            state: zaki_domain::ElementState {
                planned: Planned {
                    item: 0,
                    origin: "x".into(),
                    identity: identity.clone(),
                    rule_id: RuleId("temp.user".into()),
                    rule_version: 1,
                },
                status,
            },
            in_quarantine: "0".into(),
        };
        let kept = || ElementStatus::InQuarantine {
            identity: identity.clone(),
        };
        for kind in [
            EntryKind::Nothing,
            EntryKind::Unreadable,
            EntryKind::Directory,
            EntryKind::DirectoryLink,
            EntryKind::FileLink,
            EntryKind::Other,
        ] {
            assert_eq!(status(&element(kept()), &Fixed(kind)).1, None, "{kind:?}");
        }
        for problem in [
            ElementStatus::Missing,
            ElementStatus::KeptSubstitute,
            ElementStatus::Pending,
        ] {
            let listed = status(&element(problem.clone()), &Fixed(EntryKind::Directory));
            assert_eq!(listed.1, None, "{problem:?}");
        }
        let ordinary = status(&element(kept()), &Fixed(EntryKind::File));
        assert_eq!(ordinary.1, Some("en quarantaine"));
    }
}
