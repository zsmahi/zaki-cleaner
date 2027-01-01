//! `history`, à côté du journal d'une exécution (ADR 0011) : deux lignes par suppression ou
//! remise en place, de la même forme que celles du journal. En ajout seul, jamais tronqué.
//! Une entrée non fiable, que seul l'écran de l'historique lit.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use zaki_domain::{Begun, Cause, FreedSpace, HistoryNote, Operation};

use crate::crc32::crc32;
use crate::journal_file::{
    has_valid_checksum, is_single_regular_file, number, parse_time, refuse_links, sync_dir, time,
};

/// Nom du fichier dans le dossier d'une exécution.
pub const HISTORY: &str = "history";

/// Des milliers d'opérations. Au-delà, rien n'est écrit ni lu.
const LIMIT: u64 = 1024 * 1024;

/// Ajoute `note` et synchronise. `still_in_place` vérifie le dossier une fois le fichier ouvert
/// par son chemin, avant toute écriture.
pub fn append(
    execution_dir: &Path,
    note: &HistoryNote,
    still_in_place: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let path = execution_dir.join(HISTORY);
    let mut options = OpenOptions::new();
    options.read(true).append(true).create(true);
    let mut file = refuse_links(&mut options).open(path)?;
    still_in_place()?;
    let len = usable(&file)?;
    let mut line = encode(note);
    if len > 0 {
        let mut last = [0];
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
        // Une écriture coupée ne perd que sa propre ligne.
        if last != *b"\n" {
            line.insert(0, '\n');
        }
    }
    if len + line.len() as u64 > LIMIT {
        return Err(Cause::HistoryUnusable.into());
    }
    file.write_all(line.as_bytes())?;
    file.sync_all()?;
    if len == 0 {
        sync_dir(execution_dir)?;
    }
    Ok(())
}

/// Ses lignes, `None` pour une ligne abîmée. Absent ou illisible : rien.
pub fn read(execution_dir: &Path) -> Vec<Option<HistoryNote>> {
    let mut bytes = Vec::new();
    let read = || -> io::Result<()> {
        let mut options = OpenOptions::new();
        let file = refuse_links(options.read(true)).open(execution_dir.join(HISTORY))?;
        usable(&file)?;
        file.take(LIMIT).read_to_end(&mut bytes)?;
        Ok(())
    };
    if { read }().is_err() {
        return Vec::new();
    }
    let lines = bytes.split(|byte| *byte == b'\n');
    lines.filter(|line| !line.is_empty()).map(decode).collect()
}

/// Sa longueur, s'il est un fichier ordinaire à un seul lien, pas trop long.
fn usable(file: &File) -> io::Result<u64> {
    let len = file.metadata()?.len();
    if len > LIMIT || !is_single_regular_file(file)? {
        return Err(Cause::HistoryUnusable.into());
    }
    Ok(len)
}

fn encode(note: &HistoryNote) -> String {
    let start = |tag: &str, begun: &Begun| {
        let operation = match begun.operation {
            Operation::Deletion => "S",
            Operation::Restoration => "R",
        };
        format!("{tag}\t{operation}\t{}\t{}", time(begun.at), begun.from)
    };
    let fields = match note {
        HistoryNote::Started(begun) => start("C", begun),
        HistoryNote::Finished { begun, to, space } => {
            let FreedSpace {
                bytes,
                measured,
                linked,
                unknown,
            } = space;
            let start = start("T", begun);
            format!("{start}\t{to}\t{bytes}\t{measured}\t{linked}\t{unknown}")
        }
    };
    format!("{:08x} {fields}\n", crc32(fields.as_bytes()))
}

/// Sous sa seule écriture, comme une ligne du journal.
fn decode(line: &[u8]) -> Option<HistoryNote> {
    if !has_valid_checksum(line) {
        return None;
    }
    let text = std::str::from_utf8(line).ok()?;
    let fields: Vec<&str> = text.split_once(' ')?.1.split('\t').collect();
    let begun = |fields: &[&str]| {
        Some(Begun {
            operation: match fields[1] {
                "S" => Operation::Deletion,
                "R" => Operation::Restoration,
                _ => return None,
            },
            at: parse_time(fields[2])?,
            from: number(fields[3])?,
        })
    };
    let note = match (fields[0], fields.len()) {
        ("C", 4) => HistoryNote::Started(begun(&fields)?),
        ("T", 9) => HistoryNote::Finished {
            begun: begun(&fields)?,
            to: number(fields[4])?,
            space: FreedSpace {
                bytes: number(fields[5])?,
                measured: number(fields[6])?,
                linked: number(fields[7])?,
                unknown: number(fields[8])?,
            },
        },
        _ => return None,
    };
    (encode(&note).trim_end_matches('\n') == text).then_some(note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, UNIX_EPOCH};

    fn notes() -> [HistoryNote; 3] {
        let begun = |operation, from| Begun {
            operation,
            at: UNIX_EPOCH + Duration::new(1_800_000_000, 123_456_700),
            from,
        };
        let deletion = begun(Operation::Deletion, 9);
        [
            HistoryNote::Started(deletion),
            HistoryNote::Finished {
                begun: deletion,
                to: 30,
                space: FreedSpace {
                    bytes: 4096,
                    measured: 7,
                    linked: 2,
                    unknown: 1,
                },
            },
            HistoryNote::Started(begun(Operation::Restoration, 30)),
        ]
    }

    fn add(dir: &Path, note: &HistoryNote) -> io::Result<()> {
        append(dir, note, || Ok(()))
    }

    fn written() -> (tempfile::TempDir, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        for note in notes() {
            add(dir.path(), &note).unwrap();
        }
        let bytes = fs::read(dir.path().join(HISTORY)).unwrap();
        (dir, bytes)
    }

    /// Le format, écrit ici à la main : le changer demande un accord.
    #[test]
    fn lines_are_written_then_read() {
        let (dir, bytes) = written();
        let fields: Vec<&str> = std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| &line[9..])
            .collect();
        let expected = [
            "C\tS\t1800000000123456700\t9",
            "T\tS\t1800000000123456700\t9\t30\t4096\t7\t2\t1",
            "C\tR\t1800000000123456700\t30",
        ];
        assert_eq!(fields, expected);
        assert_eq!(read(dir.path()), notes().map(Some));
        assert_eq!(read(&dir.path().join("absent")), []);
    }

    /// Chaque octet changé, et chaque coupure : au plus deux lignes perdues, celles qu'il touche.
    #[test]
    fn damage_loses_only_its_own_line() {
        let (dir, bytes) = written();
        let path = dir.path().join(HISTORY);
        let good = notes().map(Some);
        for at in 0..bytes.len() {
            for byte in [b'\n', 0, bytes[at] ^ 1] {
                let mut damaged = bytes.clone();
                damaged[at] = byte;
                fs::write(&path, &damaged).unwrap();
                let found = read(dir.path());
                let kept = good.iter().filter(|note| found.contains(note)).count();
                let lost = if bytes[at] == b'\n' { 2 } else { 1 };
                assert!(kept + lost >= 3, "{at} : {found:?}");
                let invented = |note: &&Option<HistoryNote>| note.is_some() && !good.contains(note);
                assert_eq!(found.iter().find(invented), None, "{at}");
            }
            // Coupé là : la ligne suivante n'en souffre pas. Un octet sur cinq : chaque ajout
            // est synchronisé.
            if at % 5 != 0 {
                continue;
            }
            fs::write(&path, &bytes[..at]).unwrap();
            add(dir.path(), &notes()[2]).unwrap();
            assert_eq!(read(dir.path()).last(), Some(&good[2]), "{at}");
        }
    }

    /// Trop long, à deux noms, ou pas un fichier : ni écrit ni lu, et laissé tel quel.
    #[test]
    fn an_unusable_history_is_left_alone() {
        let (dir, bytes) = written();
        let path = dir.path().join(HISTORY);
        let other = dir.path().join("other");
        fs::hard_link(&path, &other).unwrap();
        assert!(add(dir.path(), &notes()[0]).is_err());
        assert_eq!(read(dir.path()), []);
        assert_eq!(fs::read(&other).unwrap(), bytes);

        let long = vec![b'\n'; usize::try_from(LIMIT).unwrap()];
        for more in [0, 1] {
            let full = dir.path().join(format!("full{more}"));
            fs::create_dir(&full).unwrap();
            let content = [&long[..], &b"x"[..more]].concat();
            fs::write(full.join(HISTORY), &content).unwrap();
            assert!(add(&full, &notes()[0]).is_err());
            assert_eq!(read(&full), []);
            assert_eq!(fs::read(full.join(HISTORY)).unwrap(), content);
        }

        let folder = dir.path().join("folder");
        fs::create_dir_all(folder.join(HISTORY)).unwrap();
        assert!(add(&folder, &notes()[0]).is_err());
        assert_eq!(read(&folder), []);
    }

    #[test]
    fn a_moved_folder_receives_nothing() {
        let (dir, bytes) = written();
        let moved = || Err(io::Error::other("déplacé"));
        assert!(append(dir.path(), &notes()[0], moved).is_err());
        assert_eq!(fs::read(dir.path().join(HISTORY)).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        let (dir, bytes) = written();
        let linked = dir.path().join("linked");
        fs::create_dir(&linked).unwrap();
        std::os::unix::fs::symlink(dir.path().join(HISTORY), linked.join(HISTORY)).unwrap();
        assert!(add(&linked, &notes()[0]).is_err());
        assert_eq!(read(&linked), []);
        assert_eq!(fs::read(dir.path().join(HISTORY)).unwrap(), bytes);
    }
}
