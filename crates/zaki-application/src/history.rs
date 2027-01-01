//! L'historique (ADR 0011). L'écrire ne change jamais l'issue d'une opération ; le lire ne sert
//! qu'à l'écran de l'historique.

use std::io;
use std::time::SystemTime;

use zaki_domain::{Begun, Detail, FreedSpace, HistoryNote, Operation, Past, Record, past};

use crate::command::{Listing, survey};
use crate::ports::{Environment, Journal, LockedQuarantine, Quarantine, QuarantineUnavailable};

/// Le journal pendant une opération, dont les lignes sont comptées pour l'historique.
pub(crate) struct Recorded<'a, J> {
    journal: &'a mut J,
    /// Combien de lignes il a.
    records: u64,
    /// `None` : rien à noter.
    begun: Option<Begun>,
}

impl<'a, J: Journal> Recorded<'a, J> {
    pub(crate) fn new(journal: &'a mut J, records: usize) -> Self {
        Self {
            journal,
            records: records as u64,
            begun: None,
        }
    }

    /// Avant le premier fichier. Un échec n'est pas dit : la fin se suffit.
    pub(crate) fn start(
        &mut self,
        operation: Operation,
        at: SystemTime,
        locked: &impl LockedQuarantine,
        name: &str,
    ) {
        let begun = Begun {
            operation,
            at,
            from: self.records,
        };
        let _ = locked.note_history(name, &HistoryNote::Started(begun));
        self.begun = Some(begun);
    }

    /// Après le dernier. Pourquoi l'opération n'a pas pu être notée : à dire, et rien de plus.
    pub(crate) fn finish(
        self,
        space: FreedSpace,
        locked: &impl LockedQuarantine,
        name: &str,
    ) -> Option<Detail> {
        let note = HistoryNote::Finished {
            begun: self.begun?,
            to: self.records,
            space,
        };
        let noted = locked.note_history(name, &note);
        noted.err().map(Detail::from)
    }
}

impl<J: Journal> Journal for Recorded<'_, J> {
    fn append(&mut self, record: &Record) -> io::Result<()> {
        self.journal.append(record)?;
        self.records += 1;
        Ok(())
    }

    fn still_on_disk(&self) -> io::Result<()> {
        self.journal.still_on_disk()
    }
}

/// Les exécutions, comme `list`, et le passé de chacune, dans le même ordre.
pub fn history<Q: Quarantine>(
    env: &impl Environment,
    quarantine: &Q,
) -> Result<(Listing, Vec<Past>), QuarantineUnavailable> {
    let mut pasts = Vec::new();
    let now = env.now();
    let listing = survey(env, quarantine, |locked: &Q::Locked, name, records| {
        pasts.push(match records.first() {
            Some(Record::Header(header)) => {
                past(records, &locked.past_notes(name), header.approved_at, now)
            }
            _ => Past::default(),
        });
    })?;
    Ok((listing, pasts))
}
