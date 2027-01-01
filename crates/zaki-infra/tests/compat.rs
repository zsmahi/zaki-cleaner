//! Compatibilité avec un journal réel de la v0.2.0, produit par le code du tag sur un
//! runner jetable (`fixtures/v0.2.0`), un par encodage de chemin. Ses éléments : 0
//! réussi, 1 ignoré, 2 restauré (dossier recréé), 3 conservé modifié.
//!
//! Tout se passe dans un dossier `tempfile` créé par chaque test.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use zaki_application::{PurgeResult, RestoreResult, prepare_purge, purge, restore};
use zaki_domain::{
    Candidate, Detail, ElementStatus, Failure, Record, TargetIdentity, element_states,
};
use zaki_infra::{FsQuarantine, JournalFile, identity};

mod support;
use support::TestEnvironment;

#[cfg(unix)]
const FROZEN: &[u8] = include_bytes!("fixtures/v0.2.0/unix.journal");
#[cfg(windows)]
const FROZEN: &[u8] = include_bytes!("fixtures/v0.2.0/windows.journal");

#[cfg(unix)]
const ROOT: &str = "/tmp/fixture/root";
#[cfg(windows)]
const ROOT: &str = r"\\?\C:\fixture\root";

/// CRC-32 (IEEE) bit à bit, écrit pour ce test : l'encodeur de production ne se
/// vérifie pas lui-même.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}

#[cfg(unix)]
fn hex(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let bytes = path.as_os_str().as_bytes();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(windows)]
fn hex(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    let units = path.as_os_str().encode_wide();
    units.map(|unit| format!("{unit:04x}")).collect()
}

#[test]
fn v0_2_0_journal_is_read() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("journal"), FROZEN).unwrap();
    let content = JournalFile::read(dir.path()).unwrap();
    assert!(!content.dropped_tail);
    let Record::Header(header) = &content.records[0] else {
        panic!("{:?}", content.records[0]);
    };
    assert_eq!((header.execution.as_str(), header.schema), ("1", 1));

    let states = element_states(&content.records).unwrap();
    let origins: Vec<PathBuf> = states.iter().map(|s| s.planned.origin.clone()).collect();
    let names = ["a.tmp", "b é.tmp", "sub/c.tmp", "z.tmp"];
    let expected: Vec<PathBuf> = names
        .iter()
        .map(|name| {
            name.split('/')
                .fold(ROOT.into(), |path: PathBuf, n| path.join(n))
        })
        .collect();
    assert_eq!(origins, expected);

    let sizes: Vec<u64> = states.iter().map(|s| s.planned.identity.size).collect();
    assert_eq!(sizes, [5, 8, 9, 5]);
    assert_eq!(
        states[0].status,
        ElementStatus::InQuarantine {
            identity: states[0].planned.identity.clone()
        }
    );
    assert_eq!(states[1].status, ElementStatus::NotMoved);
    assert_eq!(states[2].status, ElementStatus::Restored);
    // Conservé modifié : l'identité de la conservation, pas celle du scan.
    let ElementStatus::InQuarantine { identity } = &states[3].status else {
        panic!("{:?}", states[3].status);
    };
    assert_eq!(identity.file, states[3].planned.identity.file);
    assert_eq!(identity.size, 23);
}

/// Journal écrit par la v0.4.2, avec chaque texte d'erreur qu'elle y mettait. Il se lit, chaque
/// texte est reconnu, et la version actuelle écrit les mêmes octets : la v0.4.2 lit donc ce
/// qu'elle écrit.
#[test]
fn v0_4_2_failures_are_read_and_written_alike() {
    let frozen = include_bytes!("fixtures/v0.4.2/failures.journal");
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("journal"), frozen).unwrap();
    let content = JournalFile::read(dir.path()).unwrap();
    assert!(!content.dropped_tail);
    assert!(content.records.len() > 20, "{}", content.records.len());
    let mut texts = 0;
    for record in &content.records {
        if let Record::Failed {
            reason: Failure::Io(detail),
            ..
        } = record
        {
            texts += 1;
            let unknown = matches!(detail, Detail::Noted(text) if text != "disque plein");
            assert!(!unknown, "{detail:?}");
        }
    }
    assert!(texts > 15, "{texts}");

    let again = dir.path().join("2");
    let mut journal = JournalFile::create(&again).unwrap();
    for record in &content.records {
        journal.append(record).unwrap();
    }
    assert_eq!(fs::read(again.join("journal")).unwrap(), frozen);
}

/// Le journal figé et deux vrais fichiers en quarantaine, les éléments 0 et 3.
struct Bench {
    _dir: tempfile::TempDir,
    env: TestEnvironment,
}

const CONTENTS: [(u64, &[u8]); 2] = [(0, b"a.tmp"), (3, b"z.tmp, contenu change")];

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let env = TestEnvironment::new(&fs::canonicalize(dir.path()).unwrap());
    fs::create_dir_all(&env.root).unwrap();
    // La quarantaine privée, créée par la production ; l'exécution, par le test.
    zaki_infra::prepare_store(&env.quarantine()).unwrap();
    let files = env.quarantine().join("1/files");
    fs::create_dir_all(&files).unwrap();
    for (item, content) in CONTENTS {
        fs::write(files.join(item.to_string()), content).unwrap();
    }
    let journal = adapted(&env, &files);
    fs::write(env.quarantine().join("1/journal"), journal).unwrap();
    Bench { _dir: dir, env }
}

fn read(path: &Path) -> Candidate {
    #[cfg(unix)]
    {
        let dir = fs::File::open(path.parent().unwrap()).unwrap();
        identity::read_at(&dir, path.file_name().unwrap(), path).unwrap()
    }
    #[cfg(windows)]
    {
        let file = zaki_infra::sys::open_for_identity(path).unwrap();
        identity::read_handle(&file, path).unwrap()
    }
}

/// Les champs volume, identifiant, taille et date d'une identité.
fn fields(id: &TargetIdentity) -> [String; 4] {
    let modified = id.modified.duration_since(UNIX_EPOCH).unwrap().as_nanos();
    [
        id.volume.to_string(),
        id.file.to_string(),
        id.size.to_string(),
        modified.to_string(),
    ]
}

/// Le journal figé, dont seuls le chemin, le volume, l'identifiant, la taille et la
/// date sont remplacés par ceux des fichiers du test, et la somme recalculée.
fn adapted(env: &TestEnvironment, files: &Path) -> String {
    let frozen_root = hex(Path::new(ROOT));
    let root = hex(&env.root);
    let mut out = String::new();
    for line in std::str::from_utf8(FROZEN).unwrap().lines() {
        let (_, body) = line.split_once(' ').unwrap();
        let mut f: Vec<String> = body.split('\t').map(str::to_owned).collect();
        let (path, id) = match f[0].as_str() {
            "P" => (Some(2), Some(3)),
            "DC" => (Some(1), None),
            "K" => (None, Some(2)),
            _ => (None, None),
        };
        if let Some(at) = path {
            f[at] = format!("{root}{}", f[at].strip_prefix(&frozen_root).unwrap());
        }
        let file = files.join(f.get(1).map_or("", String::as_str));
        if let Some(at) = id.filter(|_| file.is_file()) {
            // L'élément 3 a changé depuis le scan : sa taille et sa date d'alors restent.
            let changed = if f[0] == "P" && f[1] == "3" { 2 } else { 4 };
            let read = fields(&read(&file).identity).into_iter().take(changed);
            f.splice(at..at + changed, read);
        }
        let body = f.join("\t");
        out.push_str(&format!("{:08x} {body}\n", crc(body.as_bytes())));
    }
    out
}

#[test]
fn v0_2_0_journal_is_restored() {
    let Bench { _dir, env } = bench();
    let report = restore("1", None, &env, &FsQuarantine, &mut |_, _| {}).unwrap();
    let results: Vec<_> = report
        .items
        .iter()
        .map(|item| (item.item, item.result.clone()))
        .collect();
    assert_eq!(
        results,
        [
            (0, RestoreResult::Restored { modified: false }),
            (2, RestoreResult::AlreadyRestored),
            (3, RestoreResult::Restored { modified: false }),
        ]
    );
    assert!(!report.has_failure());
    assert_eq!(fs::read(env.root.join("a.tmp")).unwrap(), CONTENTS[0].1);
    assert_eq!(fs::read(env.root.join("z.tmp")).unwrap(), CONTENTS[1].1);
}

#[test]
fn v0_2_0_journal_is_purged() {
    let Bench { _dir, env } = bench();
    let mut prepared = prepare_purge("1", None, &env, &FsQuarantine).unwrap();
    let plan = prepared.plan.take().unwrap();
    let shown: Vec<_> = plan
        .entries()
        .iter()
        .map(|entry| (entry.shown.item, entry.modified))
        .collect();
    assert_eq!(shown, [(0, false), (3, true)]);
    assert!(prepared.excluded.is_empty());
    let report = purge(prepared, plan.approve(), &mut |_, _| {});
    assert!(!report.has_failure(), "{report:?}");
    for item in &report.items {
        assert!(matches!(item.result, PurgeResult::Purged { links: 1, .. }));
    }
    let execution = env.quarantine().join("1");
    assert_eq!(fs::read_dir(execution.join("files")).unwrap().count(), 0);

    // L'en-tête et les lignes d'origine n'ont pas changé ; le schéma 2 est ajouté.
    let records = JournalFile::read(&execution).unwrap().records;
    assert!(matches!(&records[0], Record::Header(header) if header.schema == 1));
    assert_eq!(records[13], Record::SchemaRaised);
    assert_eq!(records.len(), 18);
    let states = element_states(&records).unwrap();
    assert_eq!(
        states[3].status,
        ElementStatus::Purged { found_gone: false }
    );
}

/// Un journal d'avant l'historique : ce qu'il sait est compté, le reste est sans date. Lire ne le
/// change pas, et une suppression d'aujourd'hui y est datée.
#[test]
fn v0_2_0_journal_has_an_undated_past() {
    let Bench { _dir, env } = bench();
    let journal = env.quarantine().join("1/journal");
    let before = fs::read(&journal).unwrap();
    let past = || {
        let (_, mut pasts) = zaki_application::history(&env, &FsQuarantine).unwrap();
        pasts.remove(0)
    };
    let old = past();
    assert_eq!(old.operations, []);
    assert_eq!((old.undated_deleted, old.undated_restored), (0, 1));
    assert_eq!(fs::read(&journal).unwrap(), before);

    let mut prepared = prepare_purge("1", None, &env, &FsQuarantine).unwrap();
    let plan = prepared.plan.take().unwrap();
    purge(prepared, plan.approve(), &mut |_, _| {});
    let new = past();
    assert_eq!(new.operations.len(), 1);
    // Le journal figé est daté d'avant : la date d'aujourd'hui est crue.
    assert!(new.operations[0].at.is_some());
    assert_eq!((new.undated_deleted, new.undated_restored), (0, 1));
}
