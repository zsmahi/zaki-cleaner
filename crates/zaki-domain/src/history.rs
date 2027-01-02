//! L'historique d'une exécution (ADR 0011) : ce que `history` a noté, cru seulement si le journal
//! le confirme. Pour l'écran de l'historique seul : rien ici ne décide d'une remise en place ni
//! d'une suppression.

use std::collections::BTreeSet;
use std::ops::Range;
use std::time::SystemTime;

use crate::journal::Record;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Operation {
    Deletion,
    Restoration,
}

/// Le début d'une opération : la désigne aussi, une fois finie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Begun {
    pub operation: Operation,
    pub at: SystemTime,
    /// Rang, au journal, de la première ligne qu'elle écrira.
    pub from: u64,
}

/// La place des fichiers détruits, lue juste avant. Tout à zéro pour une remise en place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FreedSpace {
    pub bytes: u64,
    /// Fichiers dont la place est dans `bytes`.
    pub measured: u64,
    /// Un autre nom les garde sur le disque : ils n'ont rien libéré.
    pub linked: u64,
    /// Place illisible.
    pub unknown: u64,
}

/// Une ligne de `history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryNote {
    Started(Begun),
    /// Se suffit : « commencée » peut manquer. `to` : rang après sa dernière ligne au journal.
    Finished {
        begun: Begun,
        to: u64,
        space: FreedSpace,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PastOutcome {
    /// `files` vient du journal. `space` : suppression seulement ; `None` : inconnue.
    Done {
        files: u64,
        space: Option<FreedSpace>,
    },
    /// Commencée ; rien ne dit jusqu'où. `no_end` : aucune fin notée, qu'elle ait été interrompue
    /// ou que seule cette ligne n'ait pas pu s'écrire ; faux si sa fin est peut-être une ligne
    /// abîmée.
    Unfinished { no_end: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PastOperation {
    pub operation: Operation,
    /// `None` : date future, ou antérieure à la mise de côté.
    pub at: Option<SystemTime>,
    pub outcome: PastOutcome,
}

/// Ce qui est arrivé aux fichiers d'une exécution, dans l'ordre du journal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Past {
    pub operations: Vec<PastOperation>,
    /// Supprimés et remis en place selon le journal, hors de toute opération crue.
    pub undated_deleted: u64,
    pub undated_restored: u64,
}

/// L'espace libéré noté, et combien de fichiers supprimés n'ont pas été mesurés.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Freed {
    /// `None` : rien n'est connu.
    pub bytes: Option<u64>,
    pub unmeasured: u64,
}

impl Freed {
    pub fn of(files: u64, space: Option<FreedSpace>) -> Self {
        Self {
            bytes: space.map(|space| space.bytes),
            unmeasured: space.map_or(files, |space| space.unknown),
        }
    }

    pub fn and(self, other: Self) -> Self {
        let bytes = [self.bytes, other.bytes].into_iter().flatten();
        Self {
            bytes: bytes.reduce(u64::saturating_add),
            unmeasured: self.unmeasured + other.unmeasured,
        }
    }
}

impl Past {
    pub fn freed(&self) -> Freed {
        let done = self.operations.iter().filter_map(|one| match one {
            PastOperation {
                operation: Operation::Deletion,
                outcome: PastOutcome::Done { files, space },
                ..
            } => Some(Freed::of(*files, *space)),
            _ => None,
        });
        done.fold(Freed::of(self.undated_deleted, None), Freed::and)
    }
}

/// Combien de lignes du journal, avant chaque rang, sont d'un genre : une partie se contrôle sans
/// la relire.
struct Counts(Vec<[u64; 4]>);

impl Counts {
    const DELETED: usize = 2;
    const RESTORED: usize = 3;

    fn new(records: &[Record]) -> Self {
        let mut counts = vec![[0; 4]];
        let mut sum = [0; 4];
        for record in records {
            let deletion = matches!(
                record,
                Record::SchemaRaised
                    | Record::PurgePlanned { .. }
                    | Record::Purged { .. }
                    | Record::PurgeIgnored { .. }
                    | Record::PurgeFailed { .. }
            );
            let restoration = matches!(
                record,
                Record::RestorePlanned { .. }
                    | Record::DirCreated { .. }
                    | Record::Restored { .. }
                    | Record::RestoreFailed { .. }
            );
            let gone = matches!(
                record,
                Record::Purged { .. } | Record::PurgeFoundGone { .. }
            );
            let back = matches!(record, Record::Restored { .. });
            for (count, one) in sum.iter_mut().zip([deletion, restoration, gone, back]) {
                *count += u64::from(one);
            }
            counts.push(sum);
        }
        Self(counts)
    }

    fn records(&self) -> usize {
        self.0.len() - 1
    }

    fn within(&self, part: &Range<usize>, kind: usize) -> u64 {
        self.0[part.end][kind] - self.0[part.start][kind]
    }

    /// Les fichiers de l'opération, si sa partie existe et n'a que des lignes de son genre.
    fn files(&self, operation: Operation, part: &Range<usize>) -> Option<u64> {
        // Le rang 0 est l'en-tête.
        if part.start == 0 || part.start > part.end || part.end > self.records() {
            return None;
        }
        let (kind, done) = match operation {
            Operation::Deletion => (0, Self::DELETED),
            Operation::Restoration => (1, Self::RESTORED),
        };
        (self.within(part, kind) == part.len() as u64).then(|| self.within(part, done))
    }
}

struct Believed {
    begun: Begun,
    part: Range<usize>,
    files: u64,
    space: FreedSpace,
}

/// Le passé d'une exécution. `notes` : les lignes de `history`, `None` pour une ligne abîmée.
/// `approved_at` : sa mise de côté.
pub fn past(
    records: &[Record],
    notes: &[Option<HistoryNote>],
    approved_at: SystemTime,
    now: SystemTime,
) -> Past {
    let counts = Counts::new(records);
    let mut ended = BTreeSet::new();
    let mut believed = Vec::new();
    for note in notes.iter().flatten() {
        let HistoryNote::Finished { begun, to, space } = *note else {
            continue;
        };
        ended.insert(begun);
        let (Ok(from), Ok(to)) = (usize::try_from(begun.from), usize::try_from(to)) else {
            continue;
        };
        let part = from..to;
        let files = counts.files(begun.operation, &part);
        // Rien d'écrit au journal : rien n'est arrivé.
        if let Some(files) = files.filter(|_| !part.is_empty()) {
            believed.push(Believed {
                begun,
                part,
                files,
                space,
            });
        }
    }
    let believed = apart(believed);

    let at = |begun: &Begun| (approved_at..=now).contains(&begun.at).then_some(begun.at);
    let mut operations: Vec<(u64, PastOperation)> = believed
        .iter()
        .filter(|one| one.files > 0)
        .map(|one| {
            let FreedSpace {
                measured,
                linked,
                unknown,
                ..
            } = one.space;
            let told = measured.checked_add(linked);
            let all = told.and_then(|told| told.checked_add(unknown));
            let known = one.begun.operation == Operation::Deletion
                && all == Some(one.files)
                && told != Some(0);
            let outcome = PastOutcome::Done {
                files: one.files,
                space: known.then_some(one.space),
            };
            (one.begun, outcome)
        })
        .chain(unfinished(notes, &ended, &believed, counts.records()))
        .map(|(begun, outcome)| {
            let one = PastOperation {
                operation: begun.operation,
                at: at(&begun),
                outcome,
            };
            (begun.from, one)
        })
        .collect();
    operations.sort_by_key(|(from, _)| *from);

    let undated = |operation, kind| {
        let dated = believed
            .iter()
            .filter(|one| one.begun.operation == operation);
        counts.within(&(0..counts.records()), kind) - dated.map(|one| one.files).sum::<u64>()
    };
    Past {
        undated_deleted: undated(Operation::Deletion, Counts::DELETED),
        undated_restored: undated(Operation::Restoration, Counts::RESTORED),
        operations: operations.into_iter().map(|(_, one)| one).collect(),
    }
}

/// Sans celles qui se recouvrent : laquelle croire ? Aucune.
fn apart(mut all: Vec<Believed>) -> Vec<Believed> {
    all.sort_by_key(|one| one.part.start);
    let mut refused = BTreeSet::new();
    // Celle qui va le plus loin, parmi les précédentes.
    let mut furthest: Option<usize> = None;
    for (index, one) in all.iter().enumerate() {
        if let Some(before) = furthest
            && one.part.start < all[before].part.end
        {
            refused.extend([before, index]);
        }
        if furthest.is_none_or(|before| one.part.end > all[before].part.end) {
            furthest = Some(index);
        }
    }
    let kept = all.into_iter().enumerate();
    kept.filter(|(index, _)| !refused.contains(index))
        .map(|(_, one)| one)
        .collect()
}

/// Les opérations commencées dont aucune fin n'est notée.
fn unfinished(
    notes: &[Option<HistoryNote>],
    ended: &BTreeSet<Begun>,
    believed: &[Believed],
    records: usize,
) -> Vec<(Begun, PastOutcome)> {
    let damaged = notes.iter().rposition(Option::is_none);
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for (rank, note) in notes.iter().enumerate() {
        let Some(HistoryNote::Started(begun)) = note else {
            continue;
        };
        let from = usize::try_from(begun.from).unwrap_or(usize::MAX);
        let inside = |one: &Believed| one.part.contains(&from);
        let possible = (1..=records).contains(&from) && !believed.iter().any(inside);
        if possible && !ended.contains(begun) && seen.insert(*begun) {
            let no_end = damaged.is_none_or(|damaged| damaged < rank);
            found.push((*begun, PastOutcome::Unfinished { no_end }));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::TargetIdentity;
    use crate::journal::{Header, JOURNAL_SCHEMA};
    use std::time::Duration;

    const HOUR: Duration = Duration::from_secs(3600);

    fn day(n: u32) -> SystemTime {
        SystemTime::UNIX_EPOCH + HOUR * 24 * (20_000 + n)
    }

    fn identity() -> TargetIdentity {
        TargetIdentity {
            volume: 1,
            file: 1,
            size: 1,
            modified: SystemTime::UNIX_EPOCH,
        }
    }

    /// Le journal : un en-tête, puis 3 suppressions (rangs 1 à 7), 2 remises (7 à 11), et une
    /// suppression constatée par la réconciliation (11).
    fn journal() -> Vec<Record> {
        let mut records = vec![Record::Header(Header {
            execution: "1".into(),
            scanned_at: day(0),
            approved_at: day(0),
            schema: JOURNAL_SCHEMA,
        })];
        for item in 0..3 {
            let identity = identity();
            records.push(Record::PurgePlanned { item, identity });
            records.push(Record::Purged { item });
        }
        for item in 3..5 {
            let identity = identity();
            records.push(Record::RestorePlanned { item, identity });
            records.push(Record::Restored { item });
        }
        records.push(Record::PurgeFoundGone { item: 5 });
        records
    }

    fn begun(operation: Operation, on: u32, from: u64) -> Begun {
        let at = day(on);
        Begun {
            operation,
            at,
            from,
        }
    }

    fn space(bytes: u64, measured: u64, linked: u64, unknown: u64) -> FreedSpace {
        FreedSpace {
            bytes,
            measured,
            linked,
            unknown,
        }
    }

    fn deletion() -> [HistoryNote; 2] {
        let begun = begun(Operation::Deletion, 1, 1);
        let (to, space) = (7, space(100, 1, 1, 1));
        [
            HistoryNote::Started(begun),
            HistoryNote::Finished { begun, to, space },
        ]
    }

    fn restoration() -> [HistoryNote; 2] {
        let begun = begun(Operation::Restoration, 2, 7);
        let (to, space) = (11, FreedSpace::default());
        [
            HistoryNote::Started(begun),
            HistoryNote::Finished { begun, to, space },
        ]
    }

    fn read(notes: &[HistoryNote]) -> Past {
        let notes: Vec<_> = notes.iter().copied().map(Some).collect();
        past(&journal(), &notes, day(0), day(30))
    }

    fn done(
        operation: Operation,
        on: Option<u32>,
        files: u64,
        space: Option<FreedSpace>,
    ) -> PastOperation {
        PastOperation {
            operation,
            at: on.map(day),
            outcome: PastOutcome::Done { files, space },
        }
    }

    fn whole() -> [HistoryNote; 4] {
        let ([a, b], [c, d]) = (deletion(), restoration());
        [a, b, c, d]
    }

    #[test]
    fn each_operation_has_its_date_and_the_rest_is_undated() {
        let found = read(&whole());
        let deleted = done(Operation::Deletion, Some(1), 3, Some(space(100, 1, 1, 1)));
        let restored = done(Operation::Restoration, Some(2), 2, None);
        assert_eq!(found.operations, [deleted, restored]);
        assert_eq!((found.undated_deleted, found.undated_restored), (1, 0));
        // Un fichier de place illisible, un autre supprimé sans être noté.
        let freed = Freed {
            bytes: Some(100),
            unmeasured: 2,
        };
        assert_eq!(found.freed(), freed);
        // « Terminée » se suffit.
        assert_eq!(read(&[whole()[1], whole()[3]]), found);
    }

    /// Un journal d'avant la v0.5 : tout est compté, rien n'est daté ni estimé.
    #[test]
    fn nothing_noted_is_unknown() {
        let found = read(&[]);
        assert_eq!(found.operations, []);
        assert_eq!((found.undated_deleted, found.undated_restored), (4, 2));
        let freed = Freed {
            bytes: None,
            unmeasured: 4,
        };
        assert_eq!(found.freed(), freed);
        assert_eq!(past(&[], &[], day(0), day(1)), Past::default());
    }

    /// Le journal a toujours raison : ce qui le contredit est écarté, et lui seul.
    #[test]
    fn a_contradiction_loses_only_its_own_operation() {
        let [_, good] = restoration();
        let finished = |operation, from, to| HistoryNote::Finished {
            begun: begun(operation, 1, from),
            to,
            space: space(100, 3, 0, 0),
        };
        use Operation::{Deletion, Restoration};
        for (case, wrong) in [
            ("en-tête compris", finished(Deletion, 0, 7)),
            ("à l'envers", finished(Deletion, 7, 1)),
            ("au-delà du journal", finished(Deletion, 1, 99)),
            ("rangs énormes", finished(Deletion, u64::MAX - 1, u64::MAX)),
            ("autre genre", finished(Restoration, 1, 7)),
            ("lignes d'un autre genre", finished(Deletion, 1, 9)),
            ("constat de la réconciliation", finished(Deletion, 11, 12)),
        ] {
            let found = read(&[wrong, good]);
            let restored = done(Restoration, Some(2), 2, None);
            assert_eq!(found.operations, [restored], "{case}");
            assert_eq!(found.undated_deleted, 4, "{case}");
        }
        // Deux opérations pour les mêmes lignes : aucune n'est crue.
        let found = read(&[finished(Deletion, 1, 7), finished(Deletion, 3, 5), good]);
        assert_eq!(found.operations.len(), 1);
        assert_eq!(found.undated_deleted, 4);
    }

    /// Les nombres de fichiers mesurés doivent faire exactement ceux du journal.
    #[test]
    fn space_is_believed_only_if_it_counts_every_file() {
        for (told, known) in [
            (space(100, 3, 0, 0), true),
            (space(0, 0, 3, 0), true),
            (space(100, 2, 0, 0), false),
            (space(100, 4, 0, 0), false),
            (space(100, u64::MAX, 1, 3), false),
            // Aucune place lue : pas « 0 ».
            (space(0, 0, 0, 3), false),
        ] {
            let note = HistoryNote::Finished {
                begun: begun(Operation::Deletion, 1, 1),
                to: 7,
                space: told,
            };
            let expected = done(Operation::Deletion, Some(1), 3, known.then_some(told));
            assert_eq!(read(&[note]).operations, [expected], "{told:?}");
        }
    }

    #[test]
    fn an_incoherent_date_is_unknown() {
        let [_, note] = deletion();
        for (approved, now, known) in [
            (day(0), day(30), true),
            (day(1), day(1), true),
            (day(2), day(30), false),
            (day(0), day(0), false),
        ] {
            let found = past(&journal(), &[Some(note)], approved, now);
            assert_eq!(found.operations[0].at.is_some(), known);
        }
    }

    /// Commencée, jamais finie : sa date reste, ses fichiers sont sans date.
    #[test]
    fn an_unfinished_operation_keeps_its_date_only() {
        let [started, finished] = deletion();
        let unfinished = |no_end| PastOperation {
            operation: Operation::Deletion,
            at: Some(day(1)),
            outcome: PastOutcome::Unfinished { no_end },
        };
        let found = read(&[started]);
        assert_eq!(found.operations, [unfinished(true)]);
        assert_eq!(found.undated_deleted, 4);
        // Une ligne abîmée ensuite est peut-être sa fin : on ne dit pas « sans fin notée ».
        let found = past(&journal(), &[Some(started), None], day(0), day(30));
        assert_eq!(found.operations, [unfinished(false)]);
        // Abîmée avant : elle n'a rien à voir.
        let found = past(&journal(), &[None, Some(started)], day(0), day(30));
        assert_eq!(found.operations, [unfinished(true)]);
        // Notée deux fois, hors du journal, ou au milieu d'une autre : pas une de plus.
        assert_eq!(read(&[started, started]).operations.len(), 1);
        for from in [0, 3, 99, u64::MAX] {
            let stray = HistoryNote::Started(begun(Operation::Deletion, 5, from));
            assert_eq!(read(&[finished, stray]).operations.len(), 1, "{from}");
        }
    }
}
