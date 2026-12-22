//! Réconciliation : remettre le journal en accord avec le disque après un arrêt.
//! Elle ne fait qu'ajouter des enregistrements ; aucun fichier ne bouge (ADR 0002).

use std::collections::BTreeMap;

use crate::TargetIdentity;
use crate::journal::{JOURNAL_SCHEMA, Planned, Record};

/// Ce qui occupe une place, lu sans suivre de lien.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    File(TargetIdentity),
    /// Dossier, lien symbolique, jonction ou autre : pas un fichier ordinaire.
    NotAFile,
}

/// Ce que l'infrastructure a lu sur le disque pour un élément.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub in_quarantine: Seen,
    pub at_origin: Seen,
}

/// Issue d'un élément prévu, sans issue, d'après le disque. Un autre fichier au
/// chemin d'origine donne `Missing`, jamais `NotExecuted` ; autre chose qu'un
/// fichier en quarantaine, `KeptSubstitute`.
pub fn reconcile_quarantine(planned: &Planned, observed: &Observed) -> Record {
    let item = planned.item;
    match (&observed.in_quarantine, &observed.at_origin) {
        (Seen::File(found), _) if *found == planned.identity => Record::Done { item },
        (Seen::File(found), _) => Record::KeptModified {
            item,
            identity: found.clone(),
        },
        (Seen::NotAFile, _) => Record::KeptSubstitute { item },
        (Seen::Nothing, Seen::File(origin)) if *origin == planned.identity => {
            Record::NotExecuted { item }
        }
        (Seen::Nothing, _) => Record::Missing { item },
    }
}

/// La même table, lue dans l'autre sens : `expected` est l'identité de l'élément
/// en quarantaine. Un autre fichier à l'origine n'est jamais pris pour le nôtre ;
/// un fichier encore en quarantaine, même modifié, reste restaurable.
pub fn reconcile_restore(item: u64, expected: &TargetIdentity, observed: &Observed) -> Record {
    match (&observed.at_origin, &observed.in_quarantine) {
        (Seen::File(origin), _) if origin == expected => Record::Restored { item },
        (_, Seen::File(_) | Seen::NotAFile) => Record::RestoreNotExecuted { item },
        (_, Seen::Nothing) => Record::RestoreMissing { item },
    }
}

/// Issue d'une purge prévue, sans issue, d'après ce que montre `files`, ouvert et
/// vérifié. Un élément encore là, même modifié, n'est pas purgé et ne le sera pas
/// sans nouvelle confirmation (ADR 0002).
pub fn reconcile_purge(item: u64, in_quarantine: &Seen) -> Record {
    match in_quarantine {
        Seen::Nothing => Record::PurgeFoundGone { item },
        Seen::File(_) | Seen::NotAFile => Record::PurgeNotExecuted { item },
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
    /// Restauration prévue, sans issue : à réconcilier. `source` : l'identité lue
    /// en quarantaine au moment de la prévoir.
    RestorePending {
        identity: TargetIdentity,
        source: TargetIdentity,
    },
    Restored,
    Missing,
    /// Un substitut (dossier, lien, jonction) déplacé à la place de la cible, que
    /// l'outil ne restaure pas et qu'aucune purge ne supprime sans confirmation.
    KeptSubstitute,
    /// Purge prévue, sans issue : à réconcilier. `identity` : celle de l'élément en
    /// quarantaine, qu'il retrouve si la purge n'a pas eu lieu.
    PurgePending {
        identity: TargetIdentity,
    },
    /// Détruit par une purge. `found_gone` : constaté après un arrêt.
    Purged {
        found_gone: bool,
    },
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

/// États des éléments, dans l'ordre où ils ont été prévus. Un journal vide (en-tête
/// jamais écrit) n'a aucun élément. Le journal n'est jamais
/// cru à moitié : il est incohérent si son premier enregistrement n'est pas un
/// en-tête du schéma connu, s'il a un second en-tête, une issue sans élément
/// prévu, un élément prévu deux fois, une transition impossible, un élément prévu
/// après `Finished`, un second `Finished`, ou `Finished` avec un élément sans issue ;
/// de même s'il passe deux fois au schéma 2, ou s'il a une purge prévue sans y être
/// passé. Les restaurations et les purges s'ajoutent après `Finished`.
pub fn element_states(records: &[Record]) -> Result<Vec<ElementState>, Inconsistent> {
    match records.first() {
        Some(Record::Header(header)) if header.schema == JOURNAL_SCHEMA => {}
        // Exécution créée, en-tête jamais écrit : rien n'a bougé.
        None => return Ok(Vec::new()),
        Some(_) => return Err(Inconsistent { record: 0 }),
    }
    let mut order = Vec::new();
    let mut states: BTreeMap<u64, ElementState> = BTreeMap::new();
    let mut finished = false;
    let mut raised = false;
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
            Record::SchemaRaised if raised => return Err(bad),
            Record::SchemaRaised => raised = true,
            Record::PurgePlanned { .. } if !raised => return Err(bad),
            outcome => {
                let item = outcome.item().ok_or(bad.clone())?;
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

fn transition(planned: &Planned, status: &ElementStatus, record: &Record) -> Option<ElementStatus> {
    use ElementStatus::{
        InQuarantine, KeptSubstitute, Missing, NotMoved, Pending, PurgePending, Purged,
        RestorePending, Restored,
    };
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
        (Pending, Record::KeptSubstitute { .. }) => Some(KeptSubstitute),
        (
            InQuarantine { identity },
            Record::RestorePlanned {
                identity: source, ..
            },
        ) => Some(RestorePending {
            identity: identity.clone(),
            source: source.clone(),
        }),
        (RestorePending { .. }, Record::Restored { .. }) => Some(Restored),
        (
            RestorePending { identity, .. },
            Record::RestoreFailed { .. } | Record::RestoreNotExecuted { .. },
        ) => Some(InQuarantine {
            identity: identity.clone(),
        }),
        (RestorePending { .. }, Record::RestoreMissing { .. }) => Some(Missing),
        (InQuarantine { identity }, Record::PurgePlanned { .. }) => Some(PurgePending {
            identity: identity.clone(),
        }),
        (
            PurgePending { identity },
            Record::PurgeIgnored { .. }
            | Record::PurgeFailed { .. }
            | Record::PurgeNotExecuted { .. },
        ) => Some(InQuarantine {
            identity: identity.clone(),
        }),
        (PurgePending { .. }, Record::Purged { .. }) => Some(Purged { found_gone: false }),
        (PurgePending { .. }, Record::PurgeFoundGone { .. }) => Some(Purged { found_gone: true }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RuleId;
    use crate::journal::{Failure, Header, IgnoreReason};
    use crate::test_support::abs;
    use ElementStatus::{
        InQuarantine, KeptSubstitute, Missing, NotMoved, Pending, PurgePending, Purged,
        RestorePending, Restored,
    };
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

    /// Une place : un fichier d'identité `file`, ou rien.
    fn file(file: Option<u128>) -> Seen {
        file.map_or(Seen::Nothing, |file| Seen::File(id(file)))
    }

    fn seen(in_quarantine: Option<u128>, at_origin: Option<u128>) -> Observed {
        Observed {
            in_quarantine: file(in_quarantine),
            at_origin: file(at_origin),
        }
    }

    /// En quarantaine, autre chose qu'un fichier : dossier, lien, jonction.
    fn substitute(at_origin: Option<u128>) -> Observed {
        Observed {
            in_quarantine: Seen::NotAFile,
            at_origin: file(at_origin),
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
            // Un substitut (dossier, lien, jonction) : conservé, quoi qu'il y ait à
            // l'origine, même notre fichier.
            (substitute(None), Record::KeptSubstitute { item }),
            (substitute(Some(7)), Record::KeptSubstitute { item }),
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
            // Autre chose qu'un fichier en quarantaine : rien n'a bougé ; la
            // restauration le refusera, il reste en place.
            (substitute(None), Record::RestoreNotExecuted { item }),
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

    #[test]
    fn reconcile_purge_table() {
        let item = 3;
        let cases = [
            (Seen::File(id(7)), Record::PurgeNotExecuted { item }),
            // Modifié : toujours là, donc pas purgé.
            (Seen::File(id(8)), Record::PurgeNotExecuted { item }),
            // Autre chose qu'un fichier : jamais purgé par l'outil.
            (Seen::NotAFile, Record::PurgeNotExecuted { item }),
            (Seen::Nothing, Record::PurgeFoundGone { item }),
        ];
        for (seen, expected) in cases {
            assert_eq!(reconcile_purge(item, &seen), expected, "{seen:?}");
        }
    }

    fn purge_planned(item: u64) -> Record {
        Record::PurgePlanned {
            item,
            identity: id(8),
        }
    }

    /// Le journal d'un élément 1 en quarantaine, schéma 2, puis `records`.
    fn after_purge(records: &[Record]) -> Result<Vec<ElementState>, Inconsistent> {
        let mut all = vec![
            Record::Planned(planned(1)),
            Record::Done { item: 1 },
            Record::Finished,
            Record::SchemaRaised,
        ];
        all.extend_from_slice(records);
        element_states(&journal(&all))
    }

    #[test]
    fn purge_transitions() {
        let item = 1;
        let status = |records: &[Record]| after_purge(records).unwrap()[0].status.clone();
        let quarantined = InQuarantine { identity: id(7) };
        assert_eq!(status(&[]), quarantined);
        let pending = after_purge(&[purge_planned(item)]).unwrap();
        assert_eq!(pending[0].status, PurgePending { identity: id(7) });
        assert!(!pending[0].can_restore());

        // Toujours là : restaurable, et purgeable de nouveau.
        for outcome in [
            Record::PurgeIgnored { item },
            Record::PurgeFailed {
                item,
                reason: Failure::Locked,
            },
            Record::PurgeNotExecuted { item },
        ] {
            let first = [purge_planned(item), outcome.clone()];
            assert_eq!(status(&first), quarantined, "{outcome:?}");
            let again = [&first[..], &[purge_planned(item), Record::Purged { item }]].concat();
            assert_eq!(status(&again), Purged { found_gone: false }, "{outcome:?}");
            let restore = Record::RestorePlanned {
                item,
                identity: id(7),
            };
            let restored = [&first[..], &[restore, Record::Restored { item }]].concat();
            assert_eq!(status(&restored), Restored, "{outcome:?}");
        }

        // Purgé : ni restaurable, ni purgeable.
        for (outcome, found_gone) in [
            (Record::Purged { item }, false),
            (Record::PurgeFoundGone { item }, true),
        ] {
            let purged = [purge_planned(item), outcome];
            assert_eq!(status(&purged), Purged { found_gone });
            assert!(!after_purge(&purged).unwrap()[0].can_restore());
            for next in [
                purge_planned(item),
                Record::RestorePlanned {
                    item,
                    identity: id(7),
                },
            ] {
                let bad = [&purged[..], &[next]].concat();
                assert_eq!(after_purge(&bad), Err(Inconsistent { record: 7 }));
            }
        }

        // Une issue de purge sans purge prévue.
        assert_eq!(
            after_purge(&[Record::Purged { item }]),
            Err(Inconsistent { record: 5 })
        );
    }

    /// Seul un élément en quarantaine se purge.
    #[test]
    fn only_quarantined_element_can_be_purged() {
        for outcome in [
            Record::NotExecuted { item: 1 },
            Record::Missing { item: 1 },
            Record::KeptSubstitute { item: 1 },
        ] {
            let records = journal(&[
                Record::Planned(planned(1)),
                outcome.clone(),
                Record::SchemaRaised,
                purge_planned(1),
            ]);
            assert_eq!(
                element_states(&records),
                Err(Inconsistent { record: 4 }),
                "{outcome:?}"
            );
        }
    }

    #[test]
    fn purge_planned_without_schema_2_is_inconsistent() {
        let records = journal(&[
            Record::Planned(planned(1)),
            Record::Done { item: 1 },
            Record::Finished,
            purge_planned(1),
        ]);
        assert_eq!(element_states(&records), Err(Inconsistent { record: 4 }));
    }

    #[test]
    fn second_schema_line_is_inconsistent() {
        assert_eq!(
            after_purge(&[Record::SchemaRaised]),
            Err(Inconsistent { record: 5 })
        );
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
        assert_eq!(
            status_after(&[Record::KeptSubstitute { item }]),
            KeptSubstitute
        );
        let restoring = [
            Record::Done { item },
            Record::RestorePlanned {
                item,
                identity: id(8),
            },
        ];
        assert_eq!(
            status_after(&restoring),
            RestorePending {
                identity: id(7),
                source: id(8)
            }
        );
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
            Record::RestorePlanned {
                item,
                identity: id(7),
            },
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
        // Un substitut conservé : jamais par l'outil.
        let states = element_states(&journal(&[
            Record::Planned(planned(1)),
            Record::KeptSubstitute { item: 1 },
        ]))
        .unwrap();
        assert!(!states[0].can_restore());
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
    fn empty_journal_has_no_element() {
        assert_eq!(element_states(&[]), Ok(Vec::new()));
    }

    #[test]
    fn inconsistent_journal_is_refused() {
        let p1 = || Record::Planned(planned(1));
        let done = Record::Done { item: 1 };
        let cases: Vec<(Vec<Record>, usize)> = vec![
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
            (
                journal(&[
                    p1(),
                    Record::RestorePlanned {
                        item: 1,
                        identity: id(7),
                    },
                ]),
                2,
            ),
            (
                journal(&[
                    p1(),
                    Record::NotExecuted { item: 1 },
                    Record::RestorePlanned {
                        item: 1,
                        identity: id(7),
                    },
                ]),
                3,
            ),
            // Rien ne sort de « introuvable », de « substitut conservé » ni de « restauré ».
            (
                journal(&[
                    p1(),
                    Record::KeptSubstitute { item: 1 },
                    Record::RestorePlanned {
                        item: 1,
                        identity: id(7),
                    },
                ]),
                3,
            ),
            (
                journal(&[p1(), Record::Missing { item: 1 }, done.clone()]),
                3,
            ),
            (
                journal(&[
                    p1(),
                    done.clone(),
                    Record::RestorePlanned {
                        item: 1,
                        identity: id(7),
                    },
                    Record::Restored { item: 1 },
                    Record::RestorePlanned {
                        item: 1,
                        identity: id(7),
                    },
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
