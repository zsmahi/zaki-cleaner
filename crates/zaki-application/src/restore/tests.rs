//! Restauration contre une quarantaine en mémoire : ordre des appels, issues, et
//! réconciliation après un arrêt.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

use zaki_domain::RuleId;

use crate::command::list;
use crate::command::tests::{FakeQuarantine, Stored, disk_with, position};
use crate::execute::tests::{Disk, FakeEnv, Log, abs, header, identity, now};

pub(crate) fn planned(item: u64, path: &str, file: u128) -> Record {
    Record::Planned(Planned {
        item,
        origin: abs(path),
        identity: identity(file),
        rule_id: RuleId("temp.user".into()),
        rule_version: 1,
    })
}

/// Exécution « 1 » terminée : chaque élément `(numéro, chemin, fichier)` est en
/// quarantaine, et son origine est libre.
pub(crate) fn finished(items: &[(u64, &str, u128)]) -> Stored {
    let mut records = vec![Record::Header(header())];
    records.extend(
        items
            .iter()
            .map(|(item, path, file)| planned(*item, path, *file)),
    );
    records.extend(
        items
            .iter()
            .map(|(item, _, _)| Record::Done { item: *item }),
    );
    records.push(Record::Finished);
    let quarantined: Vec<(u64, u128)> =
        items.iter().map(|(item, _, file)| (*item, *file)).collect();
    Stored {
        records: Rc::new(RefCell::new(records)),
        disk: Rc::new(RefCell::new(disk_with(&Disk::default(), &quarantined))),
    }
}

pub(crate) const THREE: [(u64, &str, u128); 3] = [
    (0, "/tmp/a.tmp", 1),
    (1, "/tmp/sub/b.tmp", 2),
    (2, "/tmp/c.tmp", 3),
];

/// La quarantaine et le disque de son exécution « 1 ».
pub(crate) fn bench(log: &Log, stored: Stored) -> (FakeQuarantine, Rc<RefCell<Disk>>) {
    let quarantine = FakeQuarantine::new(log);
    let disk = stored.disk.clone();
    quarantine
        .executions
        .borrow_mut()
        .insert("1".into(), Some(stored));
    (quarantine, disk)
}

fn run(
    quarantine: &FakeQuarantine,
    items: Option<&[u64]>,
) -> Result<RestoreReport, ExecutionRefused> {
    restore(
        "1",
        items,
        &FakeEnv { now: now() },
        &quarantine,
        &mut |_, _| {},
    )
}

fn results(report: &RestoreReport) -> Vec<RestoreResult> {
    report
        .items
        .iter()
        .map(|item| item.result.clone())
        .collect()
}

pub(crate) fn records(quarantine: &FakeQuarantine) -> Vec<Record> {
    let executions = quarantine.executions.borrow();
    let stored = executions["1"].as_ref().unwrap();
    stored.records.borrow().clone()
}

const RESTORED: RestoreResult = RestoreResult::Restored { modified: false };

#[test]
fn restores_every_element_planned_first() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE));
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RESTORED; 3]);
    assert!(!report.has_failure());
    for (item, path, file) in THREE {
        assert_eq!(disk.borrow().origin[&abs(path)], identity(file), "{item}");
    }
    assert!(disk.borrow().quarantine.is_empty());
    assert_eq!(report.items[1].origin, abs("/tmp/sub/b.tmp"));
    assert_eq!(report.items[1].in_quarantine, abs("/q/1/files/1"));

    let log = log.borrow();
    assert_eq!(position(&log, "lock"), 0, "{log:#?}");
    assert_eq!(log.last().map(String::as_str), Some("unlock"));
    // Pour chaque élément : prévu et synchronisé, puis le dossier, le
    // déplacement, et l'issue.
    let order = [
        "append+sync RestorePlanned",
        "open_destination",
        "move_out 0",
        "append+sync Restored",
    ];
    let positions: Vec<usize> = order.iter().map(|step| position(&log, step)).collect();
    assert!(positions.is_sorted(), "{log:#?}");
}

#[test]
fn restoring_twice_is_noop() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE));
    run(&quarantine, None).unwrap();
    let before = records(&quarantine);
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RestoreResult::AlreadyRestored; 3]);
    assert!(!report.has_failure(), "code 0");
    assert_eq!(records(&quarantine), before);
}

/// Un journal qui désigne un chemin protégé, ou hors de toute racine acceptée :
/// rien n'est écrit, ni sur le disque ni au journal.
#[test]
fn forged_destination_is_refused_and_nothing_written() {
    let log = Log::default();
    let items = [
        (0, "/home/z/Documents/vole.tmp", 1),
        (1, "/srv/ailleurs.tmp", 2),
        (2, "/tmp", 3),
    ];
    let (quarantine, disk) = bench(&log, finished(&items));
    let before = records(&quarantine);
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RestoreResult::Refused; 3]);
    assert!(report.has_failure());
    assert_eq!(records(&quarantine), before);
    assert_eq!(disk.borrow().quarantine.len(), 3);
    assert!(disk.borrow().origin.is_empty());
}

#[test]
fn occupied_destination_fails_and_keeps_element() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    disk.borrow_mut()
        .origin
        .insert(abs("/tmp/a.tmp"), identity(99));
    let report = run(&quarantine, None).unwrap();
    assert_eq!(
        results(&report),
        vec![RestoreResult::Failed(Failure::Occupied)]
    );
    assert!(report.has_failure());
    assert_eq!(disk.borrow().origin[&abs("/tmp/a.tmp")], identity(99));
    assert_eq!(disk.borrow().quarantine[&0], identity(1));
    let listing = list(&FakeEnv { now: now() }, &&quarantine).unwrap();
    let elements = listing.executions[0].elements.as_ref().unwrap();
    assert!(elements[0].state.can_restore(), "toujours en quarantaine");
}

#[test]
fn missing_parent_is_recreated_and_journaled() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[1..2]));
    disk.borrow_mut().missing_dirs.insert(abs("/tmp/sub"));
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RESTORED]);
    let tail = records(&quarantine).split_off(4);
    assert_eq!(
        tail,
        vec![
            Record::RestorePlanned {
                item: 1,
                identity: identity(2)
            },
            Record::DirCreated {
                path: abs("/tmp/sub")
            },
            Record::Restored { item: 1 },
        ]
    );
}

#[test]
fn parent_replaced_by_link_fails() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[1..2]));
    disk.borrow_mut().link_dirs.insert(abs("/tmp/sub"));
    let report = run(&quarantine, None).unwrap();
    assert!(matches!(
        results(&report)[..],
        [RestoreResult::Failed(Failure::Io(_))]
    ));
    assert_eq!(disk.borrow().quarantine.len(), 1);
    assert!(matches!(
        records(&quarantine).last(),
        Some(Record::RestoreFailed { item: 1, .. })
    ));
}

#[test]
fn modified_element_is_restored_and_reported() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    disk.borrow_mut().quarantine.insert(0, identity(8));
    let report = run(&quarantine, None).unwrap();
    assert_eq!(
        results(&report),
        vec![RestoreResult::Restored { modified: true }]
    );
    assert!(!report.has_failure());
    assert_eq!(disk.borrow().origin[&abs("/tmp/a.tmp")], identity(8));
}

/// Retiré à la main, un substitut conservé n'est plus un problème : code 0.
#[test]
fn removed_substitute_is_no_longer_a_problem() {
    let log = Log::default();
    let stored = finished(&THREE[..1]);
    stored.records.borrow_mut().pop(); // Finished
    stored.records.borrow_mut().extend([
        planned(1, "/tmp/c.tmp", 3),
        Record::KeptSubstitute { item: 1 },
        Record::Finished,
    ]);
    let (quarantine, disk) = bench(&log, stored);
    disk.borrow_mut().substitutes.insert(1);
    let env = FakeEnv { now: now() };
    let report = restore("1", Some(&[1]), &env, &&quarantine, &mut |_, _| {}).unwrap();
    let kept = RestoreResult::NotRestorable(ElementStatus::KeptSubstitute);
    assert_eq!(report.items[0].result, kept);
    assert!(report.has_failure());

    disk.borrow_mut().substitutes.remove(&1);
    let report = restore("1", Some(&[1]), &env, &&quarantine, &mut |_, _| {}).unwrap();
    assert_eq!(report.items[0].result, RestoreResult::SubstituteRemoved);
    assert!(!report.has_failure());
}

#[test]
fn quarantine_source_not_a_file_is_refused() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    disk.borrow_mut().quarantine.clear();
    disk.borrow_mut().substitutes.insert(0);
    let before = records(&quarantine);
    let report = run(&quarantine, None).unwrap();
    assert!(matches!(
        results(&report)[..],
        [RestoreResult::Failed(Failure::Io(_))]
    ));
    assert!(disk.borrow().origin.is_empty());
    assert_eq!(records(&quarantine), before, "rien n'a bougé, rien d'écrit");
}

#[test]
fn source_gone_from_quarantine_is_missing() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
    disk.borrow_mut().quarantine.clear();
    let before = records(&quarantine);
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RestoreResult::Missing]);
    assert!(report.has_failure());
    assert_eq!(records(&quarantine), before);
}

/// Nommés : dans l'ordre donné, sans doublon ; un numéro inconnu refuse tout ;
/// un élément non restaurable nommé est un échec. Sans liste : les éléments
/// restés à l'origine sont omis, un substitut conservé est cité, code 3.
#[test]
fn named_and_unnamed_selection() {
    let log = Log::default();
    let stored = finished(&THREE[..2]);
    stored.records.borrow_mut().pop(); // Finished
    stored.records.borrow_mut().extend([
        planned(2, "/tmp/c.tmp", 3),
        Record::PutBack { item: 2 },
        planned(3, "/tmp/d.tmp", 4),
        Record::KeptSubstitute { item: 3 },
        Record::Finished,
    ]);
    let (quarantine, disk) = bench(&log, stored);
    disk.borrow_mut().substitutes.insert(3);

    assert_eq!(
        run(&quarantine, Some(&[1, 9, 7])).unwrap_err(),
        ExecutionRefused::UnknownElements(vec![9, 7])
    );
    let report = run(&quarantine, None).unwrap();
    let items: Vec<u64> = report.items.iter().map(|item| item.item).collect();
    assert_eq!(items, vec![0, 1, 3]);
    assert_eq!(
        report.items[2].result,
        RestoreResult::NotRestorable(ElementStatus::KeptSubstitute)
    );
    assert_eq!(report.items[2].in_quarantine, abs("/q/1/files/3"));
    assert!(report.has_failure(), "substitut conservé : code 3");

    let report = run(&quarantine, Some(&[3, 0, 3])).unwrap();
    let items: Vec<u64> = report.items.iter().map(|item| item.item).collect();
    assert_eq!(items, vec![3, 0]);
    let report = run(&quarantine, Some(&[2])).unwrap();
    assert!(report.has_failure(), "resté à l'origine, nommé : code 3");
}

#[test]
fn unknown_or_unreadable_execution_is_refused() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE));
    let env = FakeEnv { now: now() };
    assert_eq!(
        restore("2", None, &env, &&quarantine, &mut |_, _| {}).unwrap_err(),
        ExecutionRefused::UnknownExecution("2".into())
    );
    quarantine.executions.borrow_mut().insert("1".into(), None);
    assert_eq!(
        run(&quarantine, None).unwrap_err(),
        ExecutionRefused::Unreadable("ligne 3 invalide".into())
    );
}

#[test]
fn journal_failure_stops_everything() {
    let log = Log::default();
    let (quarantine, disk) = bench(&log, finished(&THREE));
    // Rangs 0 à 7 : l'exécution. 8 et 9 : `RestorePlanned` et `Restored` du
    // premier élément. 10 : le `RestorePlanned` du deuxième, qui échoue.
    quarantine.journal_fail_at.set(Some(10));
    let report = run(&quarantine, None).unwrap();
    assert_eq!(
        results(&report),
        vec![
            RESTORED,
            RestoreResult::NotStarted,
            RestoreResult::NotStarted
        ]
    );
    assert!(report.has_failure());
    assert_eq!(disk.borrow().quarantine.len(), 2);
}

/// Arrêt après `RestorePlanned`, ou après le déplacement : la commande suivante
/// réconcilie d'après le disque, sans rien déplacer.
#[test]
fn halt_then_reconcile_restore() {
    // (arrêt du journal, arrêt du magasin, modifié en quarantaine, issue attendue)
    let cases = [
        (
            Some("RestorePlanned"),
            None,
            false,
            Record::RestoreNotExecuted { item: 0 },
        ),
        (None, Some("move_out"), false, Record::Restored { item: 0 }),
        // Modifié en quarantaine puis restauré : reconnu d'après `RestorePlanned`.
        (None, Some("move_out"), true, Record::Restored { item: 0 }),
    ];
    for (journal_halt, store_halt, modified, expected) in cases {
        let log = Log::default();
        let (quarantine, disk) = bench(&log, finished(&THREE[..1]));
        if modified {
            disk.borrow_mut().quarantine.insert(0, identity(8));
        }
        quarantine.journal_halt_after.set(journal_halt);
        quarantine.halt_after.set(store_halt);
        let halted =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&quarantine, None)));
        assert!(halted.is_err(), "{expected:?}");
        quarantine.journal_halt_after.set(None);
        quarantine.halt_after.set(None);
        let before = disk.borrow().clone();
        let listing = list(&FakeEnv { now: now() }, &&quarantine).unwrap();
        let reconciled = listing.reconciled[0].outcome.as_ref().unwrap();
        assert_eq!(reconciled[0].record, expected);
        assert_eq!(*disk.borrow(), before, "la réconciliation ne déplace rien");
    }
}

/// Dossiers non synchronisés après le déplacement : aucune issue n'est écrite,
/// tout s'arrête ; la commande suivante réconcilie d'après le disque.
#[test]
fn sync_failure_after_move_writes_no_outcome_then_stops() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE[..2]));
    quarantine.sync_fails.set(true);
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RESTORED, RestoreResult::NotStarted]);
    assert!(report.stopped.is_some());
    assert!(matches!(
        records(&quarantine).last(),
        Some(Record::RestorePlanned { item: 0, .. })
    ));
    quarantine.sync_fails.set(false);
    let listing = list(&FakeEnv { now: now() }, &&quarantine).unwrap();
    let reconciled = listing.reconciled[0].outcome.as_ref().unwrap();
    assert_eq!(reconciled[0].record, Record::Restored { item: 0 });
}

/// Un problème de réconciliation d'une autre exécution donne le code 3.
#[test]
fn reconciliation_problem_gives_code_three() {
    let log = Log::default();
    let (quarantine, _) = bench(&log, finished(&THREE[..1]));
    quarantine.executions.borrow_mut().insert("2".into(), None);
    let report = run(&quarantine, None).unwrap();
    assert_eq!(results(&report), vec![RESTORED]);
    assert!(report.has_failure());
}
