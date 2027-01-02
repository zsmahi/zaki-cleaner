//! `zaki quarantine [<exécution>]` et `zaki restore <exécution> [<élément>…]`. Pas de
//! confirmation : une restauration n'écrase jamais rien.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use zaki_application::{
    EntryKind, Environment, ExecutionRefused, ExecutionSummary, Lang, ListedElement, Quarantine,
    RestoreResult, Selector, SkipReason, list, restore, tr,
};
use zaki_domain::{ElementStatus, RuleId};

use crate::render::{
    browser_reason, cache_left, detail, disk_space, display_path, duration, format_size,
    reconciled, refusal, say, still_there, stopped_line, substitute, unavailable, unrecorded,
};
use crate::summary::{Line, PROGRESS_EVERY, files, lost_label, many_lost, progress, report};

/// Les exécutions, leurs éléments résumés par règle ; un problème est toujours listé, sauf
/// les introuvables d'un arrêt s'ils sont nombreux (`many_lost`).
/// Code 0, 1 (refus) ou 3.
pub fn quarantine(
    lang: Lang,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    shown(lang, None, env, quarantine, output)
}

/// Une seule exécution, avec chacun de ses éléments et son numéro.
pub fn quarantine_execution(
    lang: Lang,
    execution: &str,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    shown(lang, Some(execution), env, quarantine, output)
}

fn shown(
    lang: Lang,
    only: Option<&str>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    output: &mut dyn std::io::Write,
) -> u8 {
    let listing = match list(env, quarantine) {
        Ok(listing) => listing,
        Err(error) => return say(output, &format!("{}\n", unavailable(lang, &error)), 1),
    };
    let mut text = reconciled(lang, &listing.reconciled, quarantine);
    let mut executions = listing.executions.iter();
    if let Some(name) = only {
        let Some(execution) = executions.find(|execution| execution.name == name) else {
            let unknown = refusal(lang, &ExecutionRefused::UnknownExecution(name.into()));
            return say(output, &format!("{text}{unknown}\n"), 1);
        };
        text.push_str(&execution_text(lang, execution, true, quarantine));
    } else {
        for execution in executions {
            text.push_str(&execution_text(lang, execution, false, quarantine));
        }
        if listing.executions.is_empty() {
            text.push_str(&tr!(
                lang,
                "La quarantaine est vide.\n",
                "The quarantine is empty.\n"
            ));
        } else {
            let (bytes, at_least) = listing.total_occupied();
            text.push_str(&tr!(
                lang,
                "Total : {}\nChaque élément et son numéro : zaki quarantine <exécution>\n",
                "Total: {}\nEach item and its number: zaki quarantine <run>\n",
                disk_space(lang, bytes, at_least)
            ));
            if let Some((bytes, at_least)) = listing.old_occupied() {
                text.push_str(&tr!(
                    lang,
                    "De côté depuis plus de 7 jours : {}. Cette place ne sera libérée que si vous supprimez ces fichiers, avec « zaki purge <exécution> ».\n",
                    "Set aside for more than 7 days: {}. This space will only be freed if you delete these files, with “zaki purge <run>”.\n",
                    disk_space(lang, bytes, at_least)
                ));
            }
        }
    }
    say(output, &text, if listing.has_failure() { 3 } else { 0 })
}

/// `every` : un élément par ligne ; sinon comptés par règle et par état, sauf ceux qui
/// ont un problème. Les introuvables d'un arrêt se comptent aussi s'ils sont nombreux (`many_lost`).
fn execution_text(
    lang: Lang,
    execution: &ExecutionSummary,
    every: bool,
    quarantine: &impl Quarantine,
) -> String {
    let occupied = &execution.occupied;
    let since = match execution.days {
        Some(_) => tr!(
            lang,
            "{} en quarantaine",
            "{} in quarantine",
            duration(lang, execution.days)
        ),
        None => duration(lang, None),
    };
    let space = match occupied.bytes {
        0 if occupied.at_least => tr!(
            lang,
            "place sur le disque inconnue",
            "unknown space on disk"
        ),
        bytes => disk_space(lang, bytes, occupied.at_least),
    };
    let mut text = tr!(
        lang,
        "Exécution {} : {since}, {space}\n",
        "Run {}: {since}, {space}\n",
        execution.name
    );
    match &execution.elements {
        Err(reason) => {
            let (reason, folder) = (detail(lang, reason), display_path(&execution.folder));
            text.push_str(&tr!(
                lang,
                "  ILLISIBLE, {reason}. Son dossier : {folder}\n",
                "  UNREADABLE, {reason}. Its folder: {folder}\n"
            ));
        }
        Ok(elements) => {
            let mut counts: BTreeMap<(&RuleId, &str), (usize, u64)> = BTreeMap::new();
            let mut listed = String::new();
            let lost = |element: &ListedElement| element.state.status == ElementStatus::Missing;
            let gone = elements.iter().filter(|element| lost(element));
            let many = many_lost(gone.map(|element| &element.state.planned.rule_id));
            for element in elements {
                let (status, counted) = status(lang, element, quarantine);
                let many = many.contains(&element.state.planned.rule_id);
                let counted = counted.or((many && lost(element)).then_some(lost_label(lang)));
                let size = size(element);
                match counted {
                    Some(label) if !every => {
                        let rule = &element.state.planned.rule_id;
                        let (count, total) = counts.entry((rule, label)).or_default();
                        *count += 1;
                        *total = total.saturating_add(size);
                    }
                    _ => {
                        listed.push_str(&tr!(
                            lang,
                            "  {}  {}  taille {}  : {status}\n",
                            "  {}  {}  size {}: {status}\n",
                            element.state.planned.item,
                            display_path(&element.state.planned.origin),
                            format_size(lang, size)
                        ));
                    }
                }
            }
            for ((rule, label), (count, total)) in counts {
                let (count, total) = (files(lang, count), format_size(lang, total));
                text.push_str(&tr!(
                    lang,
                    "  {} : {count}, taille {total}, {label}\n",
                    "  {}: {count}, size {total}, {label}\n",
                    rule.0
                ));
            }
            text.push_str(&listed);
        }
    }
    for path in &occupied.linked {
        let path = display_path(path);
        text.push_str(&tr!(
            lang,
            "  Non compté, autre lien physique : {path}\n",
            "  Not counted, another hard link: {path}\n"
        ));
    }
    for path in &execution.unexpected {
        let path = display_path(path);
        text.push_str(&tr!(
            lang,
            "  INATTENDU, jamais purgé par l'outil : {path}\n",
            "  UNEXPECTED, never purged by the tool: {path}\n"
        ));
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
fn status(
    lang: Lang,
    element: &ListedElement,
    quarantine: &impl Quarantine,
) -> (String, Option<&'static str>) {
    let place = display_path(&element.in_quarantine);
    let counted = |label: &'static str| (label.to_owned(), Some(label));
    match &element.state.status {
        // Le disque tranche : le journal ne sait pas ce qui a changé depuis.
        ElementStatus::InQuarantine { .. } => match quarantine.kind_of(&element.in_quarantine) {
            EntryKind::File => {
                let label = lang.pick(["en quarantaine", "in quarantine"]);
                (format!("{label} ({place})"), Some(label))
            }
            EntryKind::Nothing => (
                tr!(
                    lang,
                    "INTROUVABLE en quarantaine ({place})",
                    "NOT FOUND in quarantine ({place})"
                ),
                None,
            ),
            EntryKind::Unreadable => (
                tr!(
                    lang,
                    "ILLISIBLE en quarantaine ({place})",
                    "UNREADABLE in quarantine ({place})"
                ),
                None,
            ),
            kind => (substitute(lang, &element.in_quarantine, kind), None),
        },
        ElementStatus::NotMoved => counted(lang.pick(["resté à sa place", "left in place"])),
        ElementStatus::Restored => counted(lang.pick(["restauré", "restored"])),
        ElementStatus::Missing => (lost_label(lang).into(), None),
        ElementStatus::KeptSubstitute => {
            let kind = quarantine.kind_of(&element.in_quarantine);
            (substitute(lang, &element.in_quarantine, kind), None)
        }
        ElementStatus::Pending
        | ElementStatus::RestorePending { .. }
        | ElementStatus::PurgePending { .. } => (
            tr!(
                lang,
                "en attente de réconciliation",
                "waiting for reconciliation"
            ),
            None,
        ),
        ElementStatus::Purged { found_gone: false } => counted(lang.pick(["purgé", "purged"])),
        ElementStatus::Purged { found_gone: true } => counted(lang.pick([
            "purgé, constaté après un arrêt",
            "purged, seen after an interruption",
        ])),
    }
}

/// Restaure les éléments nommés, ou tous ceux qui ont quitté leur place. Code 0,
/// 1 (refus) ou 3.
pub fn run(
    lang: Lang,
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
        &mut progress(lang, output, PROGRESS_EVERY),
    );
    let done = match restored {
        Ok(done) => done,
        Err(refused) => return say(output, &format!("{}\n", refusal(lang, &refused)), 1),
    };
    let mut text = reconciled(lang, &done.reconciled, quarantine);
    text.push_str(&tr!(
        lang,
        "Exécution {execution} :\n",
        "Run {execution}:\n"
    ));
    let lost = |result: &RestoreResult| {
        matches!(result, RestoreResult::NotRestorable(ElementStatus::Missing))
    };
    let gone = done.items.iter().filter(|item| lost(&item.result));
    let many = many_lost(gone.map(|item| &item.rule_id));
    let lines: Vec<Line> = done
        .items
        .iter()
        .map(|item| {
            let label = result(lang, &item.result, &item.in_quarantine, quarantine);
            let many = many.contains(&item.rule_id);
            Line {
                rule: item.rule_id.clone(),
                text: tr!(
                    lang,
                    "{}  {} : {label}",
                    "{}  {}: {label}",
                    item.item,
                    display_path(&item.origin)
                ),
                counted: (counts(&item.result) || many && lost(&item.result)).then_some(label),
            }
        })
        .collect();
    text.push_str(&report(lang, &lines));
    let gone: BTreeSet<(&PathBuf, &SkipReason)> = done
        .items
        .iter()
        .filter_map(|item| match &item.result {
            RestoreResult::RootGone { expected, reason } => Some((expected, reason)),
            _ => None,
        })
        .collect();
    for (expected, reason) in gone {
        let (why, then) = cause(lang, reason);
        let expected = display_path(expected);
        text.push_str(&tr!(
            lang,
            "Dossier attendu : {expected} ({why}). {then}\n",
            "Expected folder: {expected} ({why}). {then}\n"
        ));
    }
    if let Some(stopped) = &done.stopped {
        text.push_str(&stopped_line(lang, stopped));
    }
    if let Some(reason) = &done.unrecorded {
        text.push_str(&unrecorded(lang, reason));
        text.push('\n');
    }
    say(output, &text, if done.has_failure() { 3 } else { 0 })
}

/// Pourquoi le dossier attendu ne reçoit rien, et quoi faire.
fn cause(lang: Lang, reason: &SkipReason) -> (String, String) {
    match reason {
        SkipReason::Absent => (
            tr!(lang, "absent", "missing"),
            tr!(
                lang,
                "Zaki ne le recrée pas : quand il sera de nouveau là, relancez la commande.",
                "Zaki does not create it again: when it is back, run the command again."
            ),
        ),
        SkipReason::Moved { variable } => (
            tr!(
                lang,
                "la variable {} mène ailleurs",
                "the variable {} points elsewhere",
                zaki_application::text::variable(lang, variable)
            ),
            tr!(
                lang,
                "Rien n'est restauré ailleurs : retirez cette variable, puis relancez la commande.",
                "Nothing is restored elsewhere: remove this variable, then run the command again."
            ),
        ),
        SkipReason::NotAFolder => (
            tr!(
                lang,
                "un lien, une jonction ou un fichier a pris sa place",
                "a link, a junction or a file has taken its place"
            ),
            tr!(
                lang,
                "Rien n'est restauré à travers : remettez un vrai dossier, puis relancez la commande.",
                "Nothing is restored through it: put a real folder back, then run the command again."
            ),
        ),
        SkipReason::Unreadable(error) => (
            tr!(lang, "illisible, {}", "unreadable, {}", detail(lang, error)),
            tr!(
                lang,
                "Quand il sera lisible, relancez la commande.",
                "When it can be read, run the command again."
            ),
        ),
        SkipReason::Browser(reason) => (
            browser_reason(lang, reason),
            tr!(
                lang,
                "Relancez la commande plus tard.",
                "Run the command again later."
            ),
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
    lang: Lang,
    result: &RestoreResult,
    in_quarantine: &std::path::Path,
    quarantine: &impl Quarantine,
) -> String {
    match result {
        RestoreResult::Restored { modified: false } => tr!(lang, "restauré", "restored"),
        RestoreResult::Restored { modified: true } => {
            tr!(
                lang,
                "restauré, MODIFIÉ depuis sa mise en quarantaine",
                "restored, CHANGED since it was quarantined"
            )
        }
        RestoreResult::AlreadyRestored => tr!(lang, "déjà restauré", "already restored"),
        RestoreResult::Refused => {
            tr!(
                lang,
                "REFUSÉ : hors de toute racine acceptée ou protégé, rien n'est écrit",
                "REFUSED: outside every accepted root or protected, nothing is written"
            )
        }
        RestoreResult::RootGone { expected, .. } => tr!(
            lang,
            "REFUSÉ, dossier attendu indisponible : {}",
            "REFUSED, expected folder not available: {}",
            display_path(expected)
        ),
        RestoreResult::CacheLeft(left) => {
            tr!(
                lang,
                "LAISSÉ en quarantaine, {}",
                "LEFT in quarantine, {}",
                cache_left(lang, left)
            )
        }
        RestoreResult::Failed(reason) => still_there(lang, reason, in_quarantine, quarantine),
        RestoreResult::Missing => tr!(
            lang,
            "INTROUVABLE en quarantaine",
            "NOT FOUND in quarantine"
        ),
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute) => {
            substitute(lang, in_quarantine, quarantine.kind_of(in_quarantine))
        }
        RestoreResult::SubstituteRemoved => tr!(lang, "substitut retiré", "substitute removed"),
        RestoreResult::NotRestorable(ElementStatus::Missing) => lost_label(lang).into(),
        RestoreResult::NotRestorable(
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. },
        ) => tr!(
            lang,
            "en attente de réconciliation, non restauré",
            "waiting for reconciliation, not restored"
        ),
        RestoreResult::NotRestorable(ElementStatus::Purged { .. }) => {
            tr!(
                lang,
                "purgé, ne peut plus être restauré",
                "purged, can no longer be restored"
            )
        }
        RestoreResult::NotRestorable(
            ElementStatus::NotMoved | ElementStatus::Restored | ElementStatus::InQuarantine { .. },
        ) => tr!(
            lang,
            "pas en quarantaine : resté à sa place",
            "not in quarantine: left in place"
        ),
        RestoreResult::Interrupted => tr!(
            lang,
            "interrompu, sera réconcilié",
            "interrupted, will be reconciled"
        ),
        RestoreResult::NotStarted => tr!(lang, "non traité", "not processed"),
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
            let (why, then) = cause(Lang::Fr, &reason);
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
            assert_eq!(
                status(Lang::Fr, &element(kept()), &Fixed(kind)).1,
                None,
                "{kind:?}"
            );
        }
        for problem in [
            ElementStatus::Missing,
            ElementStatus::KeptSubstitute,
            ElementStatus::Pending,
        ] {
            let listed = status(
                Lang::Fr,
                &element(problem.clone()),
                &Fixed(EntryKind::Directory),
            );
            assert_eq!(listed.1, None, "{problem:?}");
        }
        let ordinary = status(Lang::Fr, &element(kept()), &Fixed(EntryKind::File));
        assert_eq!(ordinary.1, Some("en quarantaine"));
    }
}
