//! Purge contre une quarantaine en mémoire : ce qui est montré, l'ordre des appels,
//! les arrêts, et ce que la réconciliation en conclut.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

use zaki_domain::HistoryNote;

use crate::command::list;
use crate::command::tests::{FakeQuarantine, position};
use crate::execute::tests::{Disk, FakeEnv, Log, PurgeFault, abs, allocated, identity, now};
use crate::restore::restore;
use crate::restore::tests::{THREE, bench, finished, planned, records};

type Prepared<'a> = PreparedPurge<&'a FakeQuarantine>;

fn prepare<'a>(
    quarantine: &&'a FakeQuarantine,
    items: Option<&[Selector]>,
) -> Result<Prepared<'a>, ExecutionRefused> {
    prepare_purge("1", items, &FakeEnv { now: now() }, quarantine)
}

fn approve_and_purge(mut prepared: Prepared) -> PurgeReport {
    let approved = prepared.plan.take().unwrap().approve();
    purge(prepared, approved, &mut |_, _| {})
}

fn run(quarantine: &FakeQuarantine) -> PurgeReport {
    approve_and_purge(prepare(&quarantine, None).unwrap())
}

fn results(report: &PurgeReport) -> Vec<PurgeResult> {
    report.items.iter().map(|i| i.result.clone()).collect()
}

fn purged(file: u128) -> PurgeResult {
    PurgeResult::Purged {
        allocated: Some(allocated(&identity(file))),
        links: 1,
    }
}

fn excluded(prepared: &Prepared) -> Vec<(u64, NotPurgeable)> {
    let excluded = prepared.excluded.iter();
    excluded.map(|e| (e.item, e.reason.clone())).collect()
}

fn three(log: &Log) -> (FakeQuarantine, Rc<RefCell<Disk>>) {
    bench(log, finished(&THREE))
}

fn count(log: &Log, prefix: &str) -> usize {
    let log = log.borrow();
    log.iter().filter(|line| line.starts_with(prefix)).count()
}

#[test]
fn approved_elements_are_purged() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let report = run(&quarantine);
    assert_eq!(results(&report), [purged(1), purged(2), purged(3)]);
    assert!(!report.has_failure());
    assert!(disk.borrow().quarantine.is_empty());
    assert_eq!(report.items[1].origin, abs("/tmp/sub/b.tmp"));
    assert_eq!(report.items[1].in_quarantine, abs("/q/1/files/1"));

    // De nouveau : rien à purger, aucune question ; nommés, déjà purgés. Code 0.
    let again = prepare(&&quarantine, None).unwrap();
    assert_eq!((again.plan.is_none(), again.has_failure()), (true, false));
    drop(again);
    let named = prepare(&&quarantine, Some(&[1].map(Selector::Item))).unwrap();
    assert_eq!(excluded(&named), [(1, NotPurgeable::AlreadyPurged)]);
    assert!(!named.has_failure());
}

/// Montrer n'écrit rien ; abandonner non plus.
#[test]
fn abandoned_purge_destroys_and_writes_nothing() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let before = records(&quarantine);
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(prepared.plan.as_ref().unwrap().entries().len(), 3);
    drop(prepared);
    assert_eq!(records(&quarantine), before);
    assert_eq!(disk.borrow().quarantine.len(), 3);
}

#[test]
fn other_file_at_display_is_ignored() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    disk.borrow_mut().quarantine.insert(1, identity(99));
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(excluded(&prepared), [(1, NotPurgeable::OtherFile)]);
    assert!(!prepared.has_failure());
    let report = approve_and_purge(prepared);
    assert_eq!(results(&report), [purged(1), purged(3)]);
    assert_eq!(disk.borrow().quarantine[&1], identity(99));
}

#[test]
fn modified_at_display_stays_purgeable() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    let mut changed = identity(1);
    changed.size += 1;
    disk.borrow_mut().quarantine.insert(0, changed.clone());
    let prepared = prepare(&&quarantine, None).unwrap();
    let entry = prepared.plan.as_ref().unwrap().entries()[0].clone();
    assert!(entry.modified);
    assert_eq!(entry.shown.identity, changed);
    assert!(matches!(
        results(&approve_and_purge(prepared))[..],
        [PurgeResult::Purged { .. }]
    ));
    assert!(disk.borrow().quarantine.is_empty());
}

/// Tout écart avec ce qui a été affiché, nombre de liens compris.
#[test]
fn changed_after_display_is_ignored() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    disk.borrow_mut().links.insert(1, 2);
    let prepared = prepare(&&quarantine, None).unwrap();
    disk.borrow_mut().quarantine.get_mut(&0).unwrap().size += 1;
    disk.borrow_mut().links.remove(&1);
    let report = approve_and_purge(prepared);
    let ignored = PurgeResult::Ignored(IgnoreReason::Changed);
    assert_eq!(results(&report), [ignored.clone(), ignored, purged(3)]);
    assert!(!report.has_failure(), "ignorés : code 0");
    assert_eq!(disk.borrow().quarantine.len(), 2);
    assert!(records(&quarantine).contains(&Record::PurgeIgnored { item: 0 }));

    // Toujours restaurable.
    let env = FakeEnv { now: now() };
    let restored = restore(
        "1",
        Some(&[1].map(Selector::Item)),
        &env,
        &&quarantine,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(!restored.has_failure());
}

#[test]
fn kept_modified_is_compared_with_its_kept_identity() {
    let log = Log::default();
    let stored = finished(&THREE[..1]);
    stored.records.borrow_mut()[2] = Record::KeptModified {
        item: 0,
        identity: identity(8),
    };
    let (quarantine, disk) = bench(&log, stored);
    // Le fichier du scan n'est pas celui qui a été conservé.
    assert_eq!(disk.borrow().quarantine[&0], identity(1));
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(excluded(&prepared), [(0, NotPurgeable::OtherFile)]);
    drop(prepared);

    disk.borrow_mut().quarantine.insert(0, identity(8));
    let prepared = prepare(&&quarantine, None).unwrap();
    assert!(prepared.plan.as_ref().unwrap().entries()[0].modified);
    assert_eq!(results(&approve_and_purge(prepared)), [purged(8)]);
}

#[test]
fn lock_is_held_until_purge_ends() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(position(&log.borrow(), "lock"), 0);
    assert!(position(&log.borrow(), "inspect 0") > 0);
    assert_eq!(count(&log, "unlock"), 0, "tenu pendant la question");
    approve_and_purge(prepared);
    assert_eq!(count(&log, "lock"), 1, "pris une seule fois");
    assert_eq!(log.borrow().last().map(String::as_str), Some("unlock"));
    let last = log.borrow()[log.borrow().len() - 3].clone();
    assert_eq!(last, "append+sync Purged");
}

/// Ce que la purge écrit et fait, dans l'ordre, après l'affichage.
fn purge_log(quarantine: &FakeQuarantine, log: &Log) -> Vec<String> {
    let prepared = prepare(&quarantine, None).unwrap();
    log.borrow_mut().clear();
    approve_and_purge(prepared);
    log.borrow().clone()
}

#[test]
fn schema_line_is_synced_before_planned_purge() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE[..1]));
    let steps = purge_log(&quarantine, &log);
    assert_eq!(
        steps[..2],
        ["append+sync SchemaRaised", "append+sync PurgePlanned"]
    );
}

#[test]
fn planned_purge_is_synced_before_destruction() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE[..1]));
    let steps = purge_log(&quarantine, &log);
    assert_eq!(
        steps[1..],
        [
            "append+sync PurgePlanned",
            "open_for_purge 0",
            "journal checked",
            "purge_element 0",
            "sync_files ",
            "identity 0",
            "append+sync Purged",
            "journal checked",
            "unlock",
        ]
    );
}

#[test]
fn schema_line_is_written_once() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    for item in [0, 1] {
        approve_and_purge(prepare(&&quarantine, Some(&[item].map(Selector::Item))).unwrap());
    }
    let raised = |record: &&Record| **record == Record::SchemaRaised;
    assert_eq!(records(&quarantine).iter().filter(raised).count(), 1);
    assert!(prepare(&&quarantine, None).is_ok(), "journal cohérent");
}

/// Rangs 0 à 7 : l'exécution. Puis la ligne de schéma, et deux ajouts par élément.
#[test]
fn journal_failure_stops_all_destruction() {
    for fail_at in 8..=14 {
        let log = Log::default();
        let (quarantine, disk) = three(&log);
        quarantine.journal_fail_at.set(Some(fail_at));
        let report = run(&quarantine);
        assert!(
            report.has_failure() && report.stopped.is_some(),
            "{fail_at}"
        );
        assert_eq!(report.items.len(), 3, "{fail_at}");
        let failed = position(&log.borrow(), "append failed");
        assert!(
            !log.borrow()[failed..]
                .iter()
                .any(|line| line.starts_with("purge_element")),
            "destruction après l'échec du journal ({fail_at}) : {log:?}"
        );
        // Rien n'a disparu sans sa purge prévue.
        let written = records(&quarantine);
        for item in 0..3 {
            let planned = written
                .iter()
                .any(|r| matches!(r, Record::PurgePlanned { item: i, .. } if *i == item));
            let there = disk.borrow().quarantine.contains_key(&item);
            assert!(there || planned, "{fail_at}, élément {item}");
        }
        // La commande suivante remet le journal d'accord avec le disque.
        quarantine.journal_fail_at.set(None);
        let left = disk.borrow().quarantine.len();
        let listing = list(&FakeEnv { now: now() }, &&quarantine).unwrap();
        assert!(!listing.has_failure(), "{fail_at}");
        assert_eq!(disk.borrow().quarantine.len(), left, "{fail_at}");
    }
}

/// Une issue qui ne peut pas être établie n'est pas écrite, et tout s'arrête.
fn assert_undecided(quarantine: &FakeQuarantine, log: &Log, destructions: usize) {
    let report = run(quarantine);
    assert_eq!(
        results(&report),
        [
            PurgeResult::Undecided,
            PurgeResult::NotStarted,
            PurgeResult::NotStarted
        ]
    );
    assert!(report.stopped.is_some() && report.has_failure());
    assert_eq!(report.freed_bytes(), 0);
    assert_eq!(count(log, "purge_element"), destructions);
    let last = records(quarantine).pop().unwrap();
    assert!(
        matches!(last, Record::PurgePlanned { item: 0, .. }),
        "{last:?}"
    );
}

#[test]
fn still_visible_after_destruction_writes_no_outcome() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    quarantine.purge_fault.set(PurgeFault::StillVisible(0));
    assert_undecided(&quarantine, &log, 1);
}

/// Refusé par le système, et pourtant plus rien : ni purgé, ni toujours là.
#[test]
fn refused_but_gone_writes_no_outcome() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    quarantine.purge_fault.set(PurgeFault::RefusedButGone(0));
    assert_undecided(&quarantine, &log, 1);
}

/// Illisible à l'affichage : hors du plan, code 3 ; les autres sont purgés.
#[test]
fn unreadable_at_display_is_never_in_the_plan() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    quarantine.purge_fault.set(PurgeFault::Unreadable(1));
    let prepared = prepare(&&quarantine, None).unwrap();
    assert!(matches!(
        excluded(&prepared)[..],
        [(1, NotPurgeable::Unreadable(_))]
    ));
    assert!(prepared.has_failure());
    let report = approve_and_purge(prepared);
    assert_eq!(results(&report), [purged(1), purged(3)]);
    assert!(disk.borrow().quarantine.contains_key(&1));
}

#[test]
fn sync_failure_writes_no_outcome() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    quarantine.sync_fails.set(true);
    assert_undecided(&quarantine, &log, 1);
}

#[test]
fn folder_moved_stops_everything() {
    for (fault, destructions) in [
        (PurgeFault::MovedBefore(0), 0),
        (PurgeFault::MovedAfter(0), 1),
    ] {
        let log = Log::default();
        let (quarantine, _) = three(&log);
        quarantine.purge_fault.set(fault);
        assert_undecided(&quarantine, &log, destructions);
    }
}

#[test]
fn failed_element_does_not_stop_others() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    quarantine.purge_fault.set(PurgeFault::Refused(1));
    let report = run(&quarantine);
    let failed = PurgeResult::Failed(Failure::PermissionDenied);
    assert_eq!(results(&report), [purged(1), failed, purged(3)]);
    assert!(report.has_failure() && report.stopped.is_none());
    assert_eq!(disk.borrow().quarantine.len(), 1);
    assert!(records(&quarantine).contains(&Record::PurgeFailed {
        item: 1,
        reason: Failure::PermissionDenied
    }));

    // Une nouvelle purge, avec une nouvelle confirmation, est possible.
    quarantine.purge_fault.set(PurgeFault::None);
    assert_eq!(results(&run(&quarantine)), [purged(2)]);
}

/// Le journal désigne un document : son chemin est affiché, le fichier intact.
#[test]
fn forged_origin_is_only_displayed() {
    let log = Log::default();
    let document = "/home/z/Documents/precieux.odt";
    let (quarantine, disk) = bench(&log, finished(&[(0, document, 1)]));
    disk.borrow_mut().origin.insert(abs(document), identity(1));
    let prepared = prepare(&&quarantine, None).unwrap();
    let entry = &prepared.plan.as_ref().unwrap().entries()[0];
    assert_eq!(entry.origin, abs(document));
    assert_eq!(results(&approve_and_purge(prepared)), [purged(1)]);
    assert_eq!(disk.borrow().origin[&abs(document)], identity(1));
}

#[test]
fn unreadable_or_unreconciled_execution_is_refused() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    // La réconciliation d'une purge prévue ne peut pas s'écrire.
    quarantine.executions.borrow()["1"]
        .as_ref()
        .unwrap()
        .records
        .borrow_mut()
        .extend([
            Record::SchemaRaised,
            Record::PurgePlanned {
                item: 0,
                identity: identity(1),
            },
        ]);
    quarantine.journal_fail_at.set(Some(0));
    assert_eq!(
        prepare(&&quarantine, None).err(),
        Some(ExecutionRefused::NotReconciled)
    );
    quarantine.executions.borrow_mut().insert("1".into(), None);
    assert_eq!(
        prepare(&&quarantine, None).err(),
        Some(ExecutionRefused::Unreadable(
            Cause::JournalInvalid(3).into()
        ))
    );
    let env = FakeEnv { now: now() };
    assert_eq!(
        prepare_purge("7", None, &env, &&quarantine).err(),
        Some(ExecutionRefused::UnknownExecution("7".into()))
    );
    assert_eq!(disk.borrow().quarantine.len(), 1);
    assert_eq!(count(&log, "purge_element"), 0);
}

/// Conservé comme tel, ou apparu à la place d'un fichier ; retiré à la main, il ne
/// compte plus.
#[test]
fn substitute_is_never_in_the_plan() {
    let log = Log::default();
    let stored = finished(&THREE[..2]);
    stored.records.borrow_mut().pop(); // Finished
    stored.records.borrow_mut().extend([
        planned(2, "/tmp/c.tmp", 3),
        Record::KeptSubstitute { item: 2 },
        Record::Finished,
    ]);
    let (quarantine, disk) = bench(&log, stored);
    disk.borrow_mut().quarantine.remove(&1);
    disk.borrow_mut().substitutes.extend([1, 2]);
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(
        excluded(&prepared),
        [(1, NotPurgeable::Substitute), (2, NotPurgeable::Substitute)]
    );
    assert!(prepared.has_failure(), "code 3");
    let report = approve_and_purge(prepared);
    assert_eq!(results(&report), [purged(1)]);
    assert!(report.has_failure(), "code 3");
    assert_eq!(disk.borrow().substitutes.len(), 2);

    disk.borrow_mut().substitutes.remove(&2);
    let prepared = prepare(&&quarantine, Some(&[2].map(Selector::Item))).unwrap();
    assert_eq!(excluded(&prepared), [(2, NotPurgeable::SubstituteRemoved)]);
    assert!(prepared.plan.is_none() && !prepared.has_failure());
}

#[test]
fn unknown_element_refuses_everything() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    assert_eq!(
        prepare(&&quarantine, Some(&[0, 9, 7].map(Selector::Item))).err(),
        Some(ExecutionRefused::UnknownElements(vec![9, 7]))
    );
    assert_eq!(disk.borrow().quarantine.len(), 3);
}

/// Nommé, un élément qui n'est pas en quarantaine est un échec ; sans liste, il n'est
/// pas cité. Introuvable, toujours un échec.
#[test]
fn named_element_not_in_quarantine_is_a_failure() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let env = FakeEnv { now: now() };
    restore(
        "1",
        Some(&[0].map(Selector::Item)),
        &env,
        &&quarantine,
        &mut |_, _| {},
    )
    .unwrap();
    let prepared = prepare(&&quarantine, Some(&[0].map(Selector::Item))).unwrap();
    assert_eq!(
        excluded(&prepared),
        [(0, NotPurgeable::NotInQuarantine(ElementStatus::Restored))]
    );
    assert!(prepared.has_failure());
    drop(prepared);
    let prepared = prepare(&&quarantine, None).unwrap();
    assert!(prepared.excluded.is_empty() && !prepared.has_failure());
    drop(prepared);
    disk.borrow_mut().quarantine.remove(&1);
    let prepared = prepare(&&quarantine, None).unwrap();
    assert_eq!(excluded(&prepared), [(1, NotPurgeable::Missing)]);
    assert!(prepared.has_failure());
}

#[test]
fn freed_space_counts_only_confirmed_single_link_files() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    disk.borrow_mut().links.insert(1, 2);
    quarantine.purge_fault.set(PurgeFault::Refused(2));
    let report = run(&quarantine);
    assert!(matches!(
        results(&report)[..],
        [
            PurgeResult::Purged { links: 1, .. },
            PurgeResult::Purged { links: 2, .. },
            PurgeResult::Failed(_)
        ]
    ));
    // La place sur le disque, pas la taille : 101 octets, 1010 alloués.
    assert_eq!(report.freed_bytes(), 1010);
}

/// Disparu ou remplacé par un dossier pendant la question : introuvable ou substitut,
/// donc un échec, comme à l'affichage ; les autres sont purgés.
#[test]
fn gone_or_replaced_after_display_is_a_failure() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let prepared = prepare(&&quarantine, None).unwrap();
    disk.borrow_mut().quarantine.remove(&0);
    disk.borrow_mut().quarantine.remove(&1);
    disk.borrow_mut().substitutes.insert(1);
    let report = approve_and_purge(prepared);
    assert!(
        matches!(
            results(&report)[..],
            [
                PurgeResult::Failed(_),
                PurgeResult::Failed(_),
                PurgeResult::Purged { .. }
            ]
        ),
        "{report:?}"
    );
    assert!(report.has_failure() && report.stopped.is_none(), "code 3");
    assert!(disk.borrow().substitutes.contains(&1));
}

/// Une approbation ne vaut que pour ce qui vient d'être montré : périmée, elle
/// n'écrit rien, et le journal reste lisible.
#[test]
fn stale_approval_writes_and_destroys_nothing() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let mut shown = prepare(&&quarantine, None).unwrap();
    let approved = shown.plan.take().unwrap().approve();
    drop(shown);
    restore(
        "1",
        Some(&[0].map(Selector::Item)),
        &FakeEnv { now: now() },
        &&quarantine,
        &mut |_, _| {},
    )
    .unwrap();
    let before = records(&quarantine);
    let report = purge(
        prepare(&&quarantine, None).unwrap(),
        approved,
        &mut |_, _| {},
    );
    assert_eq!(results(&report), vec![PurgeResult::NotStarted; 3]);
    assert!(report.has_failure());
    assert_eq!(records(&quarantine), before);
    assert_eq!(disk.borrow().quarantine.len(), 2);
}

/// Une approbation ne vaut que pour l'exécution montrée.
#[test]
fn approval_of_another_execution_destroys_nothing() {
    let log = Log::default();
    let (quarantine, disk) = three(&log);
    let mut other = finished(&THREE);
    other.disk = Rc::clone(&disk);
    quarantine
        .executions
        .borrow_mut()
        .insert("2".into(), Some(other));
    let env = FakeEnv { now: now() };
    let mut shown = prepare_purge("2", None, &env, &&quarantine).unwrap();
    let approved = shown.plan.take().unwrap().approve();
    drop(shown);
    let report = purge(
        prepare(&&quarantine, None).unwrap(),
        approved,
        &mut |_, _| {},
    );
    assert_eq!(results(&report), vec![PurgeResult::NotStarted; 3]);
    assert!(report.has_failure());
    assert_eq!(disk.borrow().quarantine.len(), 3);
}

/// Pour chaque fichier, une écriture synchronisée avant la destruction et une après.
#[test]
fn two_syncs_per_file_in_order() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    let mut steps = purge_log(&quarantine, &log);
    steps.retain(|line| line.starts_with("append+sync") || line.starts_with("purge_element"));
    let file = |item: u64| {
        [
            "append+sync PurgePlanned".to_owned(),
            format!("purge_element {item}"),
            "append+sync Purged".to_owned(),
        ]
    };
    assert_eq!(steps[0], "append+sync SchemaRaised");
    assert_eq!(steps[1..], [file(0), file(1), file(2)].concat());
}

/// Notée avant la première écriture au journal, puis après la dernière. En panne, l'historique ne
/// change rien d'autre que sa propre phrase.
#[test]
fn purge_is_recorded_around_its_journal_lines() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    let before = records(&quarantine).len() as u64;
    let report = run(&quarantine);
    let notes = quarantine.history.take();
    let [
        Some(HistoryNote::Started(begun)),
        Some(HistoryNote::Finished {
            begun: same,
            to,
            space,
        }),
    ] = notes[..]
    else {
        panic!("{notes:?}");
    };
    assert_eq!((begun, begun.from), (same, before));
    assert_eq!(to, records(&quarantine).len() as u64);
    assert_eq!((space.bytes, space.measured), (report.freed_bytes(), 3));
    assert_eq!(report.unrecorded, None);

    let other = Log::default();
    let (quarantine, _) = three(&other);
    quarantine.history_fails.set(true);
    let failed = run(&quarantine);
    assert_eq!(results(&failed), results(&report));
    assert_eq!((failed.has_failure(), failed.stopped), (false, None));
    assert!(failed.unrecorded.is_some());
    assert_eq!(*other.borrow(), *log.borrow());
}

/// Un plan qui n'est pas celui montré ne fait rien : rien à noter non plus.
#[test]
fn a_refused_plan_is_not_recorded() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    let mut shown = prepare(&&quarantine, None).unwrap();
    shown.plan.take();
    let only = [Selector::Item(0)];
    let other = three(&Log::default()).0;
    let approved = prepare(&&other, Some(&only)).unwrap().plan.take().unwrap();
    let report = purge(shown, approved.approve(), &mut |_, _| {});
    assert!(report.stopped.is_some());
    assert_eq!(
        (report.unrecorded, quarantine.history.take()),
        (None, vec![])
    );
}

/// Un journal incohérent n'est pas cru : aucun nombre n'en sort.
#[test]
fn an_inconsistent_journal_has_no_past() {
    let log = Log::default();
    let (quarantine, _) = three(&log);
    run(&quarantine);
    let env = FakeEnv { now: now() };
    let (_, pasts) = crate::history(&env, &&quarantine).unwrap();
    assert_eq!(pasts[0].operations.len(), 1);
    let executions = quarantine.executions.borrow();
    let stored = executions["1"].as_ref().unwrap();
    stored.records.borrow_mut().push(Record::Purged { item: 0 });
    drop(executions);
    let (listing, pasts) = crate::history(&env, &&quarantine).unwrap();
    assert!(listing.executions[0].elements.is_err());
    assert_eq!(pasts, [zaki_domain::Past::default()]);
}
