//! Réconciliation : remettre le journal en accord avec le disque après un arrêt.
//! Elle ne fait qu'ajouter des enregistrements ; aucun fichier ne bouge (ADR 0002).

use std::collections::BTreeMap;

use crate::TargetIdentity;
use crate::journal::{JOURNAL_SCHEMA, Planned, Record};

/// Ce que l'infrastructure a lu sur le disque pour un élément, sans suivre de lien.
/// `None` : absent, ou pas un fichier ordinaire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub in_quarantine: Option<TargetIdentity>,
    pub at_origin: Option<TargetIdentity>,
}

/// Issue d'un élément prévu, sans issue, d'après le disque. Un autre fichier au
/// chemin d'origine donne `Missing`, jamais `NotExecuted`.
pub fn reconcile_quarantine(planned: &Planned, observed: &Observed) -> Record {
    let item = planned.item;
    match (&observed.in_quarantine, &observed.at_origin) {
        (Some(found), _) if *found == planned.identity => Record::Done { item },
        (Some(found), _) => Record::KeptModified {
            item,
            identity: found.clone(),
        },
        (None, Some(origin)) if *origin == planned.identity => Record::NotExecuted { item },
        (None, _) => Record::Missing { item },
    }
}

/// La même table, lue dans l'autre sens : `expected` est l'identité de l'élément
/// en quarantaine. Un autre fichier à l'origine n'est jamais pris pour le nôtre ;
/// un fichier encore en quarantaine, même modifié, reste restaurable.
pub fn reconcile_restore(item: u64, expected: &TargetIdentity, observed: &Observed) -> Record {
    match (&observed.at_origin, &observed.in_quarantine) {
        (Some(origin), _) if origin == expected => Record::Restored { item },
        (_, Some(_)) => Record::RestoreNotExecuted { item },
        _ => Record::RestoreMissing { item },
    }
}

/// Où en est un élément, d'après ses enregistrements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElementStatus {
    /// Prévu, sans issue : à réconcilier.
    Pending,
    InQuarantine {
        identity: TargetIdentity,
    },
    /// Ignoré, échoué, remis en place ou non exécuté : resté à l'origine. Le
    /// rapport relit l'enregistrement pour distinguer ces issues.
    NotMoved,
    /// Restauration prévue, sans issue : à réconcilier.
    RestorePending {
        identity: TargetIdentity,
    },
    Restored,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementState {
    pub planned: Planned,
    pub status: ElementStatus,
}

impl ElementState {
    /// Seul un élément en quarantaine se restaure ; un élément sans issue, jamais.
    pub fn can_restore(&self) -> bool {
        matches!(self.status, ElementStatus::InQuarantine { .. })
    }
}

/// Journal incohérent : l'exécution est illisible, ni réconciliée ni restaurable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inconsistent {
    /// Rang (à partir de 0) de l'enregistrement fautif ; le nombre d'enregistrements
    /// si la faute est une absence (journal vide).
    pub record: usize,
}

/// États des éléments, dans l'ordre où ils ont été prévus. Le journal n'est jamais
/// cru à moitié : il est incohérent si son premier enregistrement n'est pas un
/// en-tête du schéma connu, s'il a un second en-tête, une issue sans élément
/// prévu, un élément prévu deux fois, une transition impossible, un élément prévu
/// après `Finished`, un second `Finished`, ou `Finished` avec un élément sans issue.
/// Les restaurations s'ajoutent après `Finished`.
pub fn element_states(records: &[Record]) -> Result<Vec<ElementState>, Inconsistent> {
    match records.first() {
        Some(Record::Header(header)) if header.schema == JOURNAL_SCHEMA => {}
        Some(_) => return Err(Inconsistent { record: 0 }),
        None => return Err(Inconsistent { record: 0 }),
    }
    let mut order = Vec::new();
    let mut states: BTreeMap<u64, ElementState> = BTreeMap::new();
    let mut finished = false;
    for (index, record) in records.iter().enumerate().skip(1) {
        let bad = Inconsistent { record: index };
        match record {
            Record::Header(_) => return Err(bad),
            Record::Finished => {
                let pending = states.values().any(|e| e.status == ElementStatus::Pending);
                if finished || pending {
                    return Err(bad);
                }
                finished = true;
            }
            Record::Planned(planned) => {
                if finished || states.contains_key(&planned.item) {
                    return Err(bad);
                }
                order.push(planned.item);
                states.insert(
                    planned.item,
                    ElementState {
                        planned: planned.clone(),
                        status: ElementStatus::Pending,
                    },
                );
            }
            Record::DirCreated { .. } => {}
            outcome => {
                let item = item_of(outcome).ok_or(bad.clone())?;
                let element = states.get_mut(&item).ok_or(bad.clone())?;
                element.status =
                    transition(&element.planned, &element.status, outcome).ok_or(bad)?;
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|item| states.remove(&item))
        .collect())
}

fn item_of(record: &Record) -> Option<u64> {
    match record {
        Record::Done { item }
        | Record::PutBack { item }
        | Record::KeptModified { item, .. }
        | Record::Ignored { item, .. }
        | Record::Failed { item, .. }
        | Record::NotExecuted { item }
        | Record::Missing { item }
        | Record::RestorePlanned { item }
        | Record::Restored { item }
        | Record::RestoreFailed { item, .. }
        | Record::RestoreNotExecuted { item }
        | Record::RestoreMissing { item } => Some(*item),
        Record::Header(_) | Record::Planned(_) | Record::DirCreated { .. } | Record::Finished => {
            None
        }
    }
}

fn transition(planned: &Planned, status: &ElementStatus, record: &Record) -> Option<ElementStatus> {
    use ElementStatus::{InQuarantine, Missing, NotMoved, Pending, RestorePending, Restored};
    match (status, record) {
        (Pending, Record::Done { .. }) => Some(InQuarantine {
            identity: planned.identity.clone(),
        }),
        (Pending, Record::KeptModified { identity, .. }) => Some(InQuarantine {
            identity: identity.clone(),
        }),
        (
            Pending,
            Record::PutBack { .. }
            | Record::Ignored { .. }
            | Record::Failed { .. }
            | Record::NotExecuted { .. },
        ) => Some(NotMoved),
        (Pending, Record::Missing { .. }) => Some(Missing),
        (InQuarantine { identity }, Record::RestorePlanned { .. }) => Some(RestorePending {
            identity: identity.clone(),
        }),
        (RestorePending { .. }, Record::Restored { .. }) => Some(Restored),
        (
            RestorePending { identity },
            Record::RestoreFailed { .. } | Record::RestoreNotExecuted { .. },
        ) => Some(InQuarantine {
            identity: identity.clone(),
        }),
        (RestorePending { .. }, Record::RestoreMissing { .. }) => Some(Missing),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleId;
    use crate::journal::{Failure, Header, IgnoreReason};
    use crate::test_support::abs;
    use ElementStatus::{InQuarantine, Missing, NotMoved, Pending, RestorePending, Restored};
    use std::time::SystemTime;

    fn id(file: u128) -> TargetIdentity {
        TargetIdentity {
            volume: 1,
            file,
            size: 10,
            modified: SystemTime::UNIX_EPOCH,
        }
    }

    fn planned(item: u64) -> Planned {
        Planned {
            item,
            origin: abs("/tmp/a"),
            identity: id(7),
            rule_id: RuleId("temp.user".into()),
            rule_version: 1,
        }
    }

    fn header(schema: u32) -> Record {
        Record::Header(Header {
            execution: "1".into(),
            scanned_at: SystemTime::UNIX_EPOCH,
            approved_at: SystemTime::UNIX_EPOCH,
            schema,
        })
    }

    /// Un journal : l'en-tête, puis `records`.
    fn journal(records: &[Record]) -> Vec<Record> {
        let mut all = vec![header(JOURNAL_SCHEMA)];
        all.extend_from_slice(records);
        all
    }

    fn seen(in_quarantine: Option<u128>, at_origin: Option<u128>) -> Observed {
        Observed {
            in_quarantine: in_quarantine.map(id),
            at_origin: at_origin.map(id),
        }
    }

    #[test]
    fn quarantine_table() {
        let item = 3;
        let cases = [
            (seen(Some(7), None), Record::Done { item }),
            (seen(Some(7), Some(9)), Record::Done { item }),
            (
                seen(Some(8), None),
                Record::KeptModified {
                    item,
                    identity: id(8),
                },
            ),
            (seen(None, Some(7)), Record::NotExecuted { item }),
            // Un autre fichier au même chemin : introuvable, jamais non exécuté.
            (seen(None, Some(9)), Record::Missing { item }),
            (seen(None, None), Record::Missing { item }),
        ];
        for (observed, expected) in cases {
            assert_eq!(
                reconcile_quarantine(&planned(item), &observed),
                expected,
                "{observed:?}"
            );
        }
    }

    #[test]
    fn restore_table() {
        let item = 3;
        let cases = [
            (seen(None, Some(7)), Record::Restored { item }),
            (seen(Some(7), None), Record::RestoreNotExecuted { item }),
            // Origine occupée par un autre fichier, le nôtre toujours en quarantaine.
            (seen(Some(7), Some(9)), Record::RestoreNotExecuted { item }),
            // Modifié en quarantaine : toujours là, donc toujours restaurable.
            (seen(Some(8), None), Record::RestoreNotExecuted { item }),
            (seen(None, Some(9)), Record::RestoreMissing { item }),
            (seen(None, None), Record::RestoreMissing { item }),
        ];
        for (observed, expected) in cases {
            assert_eq!(
                reconcile_restore(item, &id(7), &observed),
                expected,
                "{observed:?}"
            );
        }
    }

    fn status_after(records: &[Record]) -> ElementStatus {
        let mut all = vec![Record::Planned(planned(1))];
        all.extend_from_slice(records);
        let states = element_states(&journal(&all)).unwrap();
        assert_eq!(states.len(), 1);
        states[0].status.clone()
    }

    #[test]
    fn states_from_outcomes() {
        let item = 1;
        let quarantined = InQuarantine { identity: id(7) };
        assert_eq!(status_after(&[]), Pending);
        assert_eq!(status_after(&[Record::Done { item }]), quarantined);
        assert_eq!(
            status_after(&[Record::KeptModified {
                item,
                identity: id(8)
            }]),
            InQuarantine { identity: id(8) }
        );
        for outcome in [
            Record::PutBack { item },
            Record::Ignored {
                item,
                reason: IgnoreReason::Changed,
            },
            Record::Failed {
                item,
                reason: Failure::Locked,
            },
            Record::NotExecuted { item },
        ] {
            assert_eq!(
                status_after(std::slice::from_ref(&outcome)),
                NotMoved,
                "{outcome:?}"
            );
        }
        assert_eq!(status_after(&[Record::Missing { item }]), Missing);
        let restoring = [Record::Done { item }, Record::RestorePlanned { item }];
        assert_eq!(status_after(&restoring), RestorePending { identity: id(7) });
        for (outcome, expected) in [
            (Record::Restored { item }, Restored),
            (
                Record::RestoreFailed {
                    item,
                    reason: Failure::Occupied,
                },
                quarantined.clone(),
            ),
            (Record::RestoreNotExecuted { item }, quarantined.clone()),
            (Record::RestoreMissing { item }, Missing),
        ] {
            let records = [restoring.as_slice(), std::slice::from_ref(&outcome)].concat();
            assert_eq!(status_after(&records), expected, "{outcome:?}");
        }
        // Les restaurations s'ajoutent après la fin de l'exécution.
        let after_finish = [
            Record::Done { item },
            Record::Finished,
            Record::RestorePlanned { item },
            Record::Restored { item },
        ];
        assert_eq!(status_after(&after_finish), Restored);
    }

    #[test]
    fn only_quarantined_element_can_be_restored() {
        let states = element_states(&journal(&[
            Record::Planned(planned(1)),
            Record::Planned(planned(2)),
            Record::Done { item: 1 },
        ]))
        .unwrap();
        assert!(states[0].can_restore());
        // Sans issue : ne se restaure pas.
        assert!(!states[1].can_restore());
    }

    #[test]
    fn states_keep_planned_order() {
        let states = element_states(&journal(&[
            Record::DirCreated { path: abs("/tmp") },
            Record::Planned(planned(5)),
            Record::Planned(planned(2)),
        ]))
        .unwrap();
        let items: Vec<u64> = states.iter().map(|s| s.planned.item).collect();
        assert_eq!(items, vec![5, 2]);
    }

    #[test]
    fn inconsistent_journal_is_refused() {
        let p1 = || Record::Planned(planned(1));
        let done = Record::Done { item: 1 };
        let cases: Vec<(Vec<Record>, usize)> = vec![
            (vec![], 0),
            // Pas d'en-tête, ou schéma inconnu.
            (vec![p1()], 0),
            (vec![header(JOURNAL_SCHEMA + 1), p1()], 0),
            (journal(&[header(JOURNAL_SCHEMA)]), 1),
            // Issue d'un élément jamais prévu.
            (journal(&[Record::Done { item: 9 }]), 1),
            (journal(&[p1(), p1()]), 2),
            (
                journal(&[p1(), done.clone(), Record::NotExecuted { item: 1 }]),
                3,
            ),
            // Restauration d'un élément sans issue, ou resté à l'origine.
            (journal(&[p1(), Record::RestorePlanned { item: 1 }]), 2),
            (
                journal(&[
                    p1(),
                    Record::NotExecuted { item: 1 },
                    Record::RestorePlanned { item: 1 },
                ]),
                3,
            ),
            // Rien ne sort de « introuvable » ni de « restauré ».
            (
                journal(&[p1(), Record::Missing { item: 1 }, done.clone()]),
                3,
            ),
            (
                journal(&[
                    p1(),
                    done.clone(),
                    Record::RestorePlanned { item: 1 },
                    Record::Restored { item: 1 },
                    Record::RestorePlanned { item: 1 },
                ]),
                5,
            ),
            // Fin avec un élément sans issue, fin deux fois, prévu après la fin.
            (journal(&[p1(), Record::Finished]), 2),
            (
                journal(&[p1(), done.clone(), Record::Finished, Record::Finished]),
                4,
            ),
            (journal(&[Record::Finished, p1()]), 2),
        ];
        for (records, record) in cases {
            assert_eq!(
                element_states(&records),
                Err(Inconsistent { record }),
                "{records:?}"
            );
        }
    }
}
