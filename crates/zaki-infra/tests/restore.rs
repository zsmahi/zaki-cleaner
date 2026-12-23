//! Restauration de bout en bout sur un arbre témoin dans un dossier `tempfile` :
//! scan, plan, `clean`, puis `restore`, avec la vraie quarantaine du test. Le test
//! agit sur le disque entre les deux pour produire chaque issue.

use std::fs;
use std::path::PathBuf;

use zaki_application::{ExecutionRefused, RestoreReport, RestoreResult};
use zaki_domain::{Failure, Record};
use zaki_infra::{FsQuarantine, JournalFile, StdFileSystem};

use zaki_application::Selector;

mod support;
use support::{TestEnvironment, link_dir};

struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

/// `a.tmp`, `sub/b.tmp` et `sub/deep/c.tmp` sous la racine, mis en quarantaine
/// par l'exécution 1.
fn quarantined() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let root = base.join("root");
    fs::create_dir_all(root.join("sub/deep")).unwrap();
    fs::create_dir_all(base.join("outside")).unwrap();
    fs::write(root.join("a.tmp"), b"contenu a").unwrap();
    fs::write(root.join("sub/b.tmp"), b"contenu b, plus long").unwrap();
    fs::write(root.join("sub/deep/c.tmp"), b"c").unwrap();
    let bench = Bench {
        _dir: dir,
        base,
        root,
    };
    let env = bench.env();
    let rules = zaki_application::builtin_rules().unwrap();
    let report = zaki_application::scan(&rules, &env, &StdFileSystem);
    let volume = zaki_application::quarantine_volume(&env, &FsQuarantine).unwrap();
    let plan = zaki_application::prepare(&report, volume)
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(plan.entries().len(), 3, "{report:?}");
    let now = std::time::SystemTime::now();
    let cleaned = zaki_application::clean(
        plan.approve(),
        &rules,
        &env,
        &FsQuarantine,
        now,
        &mut |_, _| {},
    );
    assert!(!cleaned.unwrap().has_failure());
    assert!(!bench.root.join("a.tmp").exists());
    bench
}

impl Bench {
    fn env(&self) -> TestEnvironment {
        TestEnvironment::new(&self.base)
    }

    fn files(&self) -> PathBuf {
        self.env().quarantine().join("1/files")
    }

    /// Numéro de l'élément d'origine `relative` (l'ordre du scan peut varier).
    fn item(&self, relative: &str) -> u64 {
        let records = JournalFile::read(&self.env().quarantine().join("1"))
            .unwrap()
            .records;
        records
            .iter()
            .find_map(|record| match record {
                Record::Planned(planned) if planned.origin == self.root.join(relative) => {
                    Some(planned.item)
                }
                _ => None,
            })
            .unwrap()
    }

    fn restore_with(&self, env: &TestEnvironment, items: &[u64]) -> RestoreReport {
        let items: Vec<Selector> = items.iter().copied().map(Selector::Item).collect();
        let items = (!items.is_empty()).then_some(items.as_slice());
        zaki_application::restore("1", items, env, &FsQuarantine, &mut |_, _| {}).unwrap()
    }

    fn restore(&self, items: &[u64]) -> RestoreReport {
        self.restore_with(&self.env(), items)
    }

    fn journal(&self) -> Vec<Record> {
        JournalFile::read(&self.env().quarantine().join("1"))
            .unwrap()
            .records
    }
}

fn results(report: &RestoreReport) -> Vec<RestoreResult> {
    report
        .items
        .iter()
        .map(|item| item.result.clone())
        .collect()
}

const RESTORED: RestoreResult = RestoreResult::Restored { modified: false };

impl Bench {
    /// Une purge de l'élément `item` prévue, puis un arrêt.
    fn purge_planned(&self, item: u64) {
        let execution = self.env().quarantine().join("1");
        let (mut journal, content) = JournalFile::open(&execution).unwrap();
        let identity = content.records.iter().find_map(|record| match record {
            Record::Planned(planned) if planned.item == item => Some(planned.identity.clone()),
            _ => None,
        });
        journal.append(&Record::SchemaRaised).unwrap();
        journal
            .append(&Record::PurgePlanned {
                item,
                identity: identity.unwrap(),
            })
            .unwrap();
    }

    /// `files`, déplacé dans `moved`, est remplacé par un lien vers un dossier vide.
    fn link_files_to_empty_dir(&self) -> PathBuf {
        let (moved, empty) = (self.base.join("moved"), self.base.join("empty"));
        fs::rename(self.files(), &moved).unwrap();
        fs::create_dir(&empty).unwrap();
        link_dir(&empty, &self.files());
        moved
    }
}

/// Derrière un lien, « plus rien » ne prouve pas une purge : rien n'est conclu.
#[test]
fn gone_is_concluded_only_with_verified_files() {
    let bench = quarantined();
    bench.purge_planned(0);
    let before = bench.journal();
    let moved = bench.link_files_to_empty_dir();
    let listing = zaki_application::list(&bench.env(), &FsQuarantine).unwrap();
    assert!(listing.reconciled[0].outcome.is_err());
    assert!(listing.has_failure(), "code 3");
    assert_eq!(bench.journal(), before);
    assert_eq!(fs::read_dir(moved).unwrap().count(), 3);
}

#[test]
fn gone_after_planned_purge_is_found_gone() {
    let bench = quarantined();
    bench.purge_planned(0);
    // Un autre processus le retire ; pour le journal, la purge a eu lieu.
    fs::rename(bench.files().join("0"), bench.base.join("gone")).unwrap();
    let listing = zaki_application::list(&bench.env(), &FsQuarantine).unwrap();
    let items = listing.reconciled[0].outcome.as_ref().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].record, Record::PurgeFoundGone { item: 0 });
    assert!(!listing.has_failure(), "code 0");
    assert_eq!(
        bench.journal().last(),
        Some(&Record::PurgeFoundGone { item: 0 })
    );
}

/// Les fichiers d'un dossier mis derrière `files` ne sont pas ceux du journal.
#[test]
fn restore_refuses_linked_files() {
    let bench = quarantined();
    let before = bench.journal();
    let moved = bench.base.join("moved");
    fs::rename(bench.files(), &moved).unwrap();
    link_dir(&moved, &bench.files());
    let result = zaki_application::restore("1", None, &bench.env(), &FsQuarantine, &mut |_, _| {});
    assert!(
        matches!(result, Err(ExecutionRefused::Unreadable(_))),
        "{result:?}"
    );
    assert_eq!(bench.journal(), before);
    assert_eq!(fs::read_dir(&moved).unwrap().count(), 3);
    assert!(!bench.root.join("a.tmp").exists());
}

fn occupied() -> Vec<RestoreResult> {
    vec![RestoreResult::Failed(Failure::Occupied)]
}

#[test]
fn restores_to_original_path() {
    let bench = quarantined();
    let item = bench.item("sub/b.tmp");
    let in_quarantine = bench.files().join(item.to_string());
    let before = fs::metadata(&in_quarantine).unwrap();
    let report = bench.restore(&[]);
    assert_eq!(results(&report), vec![RESTORED; 3]);
    assert!(!report.has_failure());
    let path = bench.root.join("sub/b.tmp");
    assert_eq!(fs::read(&path).unwrap(), b"contenu b, plus long");
    let after = fs::metadata(&path).unwrap();
    assert_eq!(after.len(), before.len());
    assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    assert_eq!(fs::read(bench.root.join("a.tmp")).unwrap(), b"contenu a");
    assert_eq!(fs::read_dir(bench.files()).unwrap().count(), 0);
}

#[test]
fn restoring_twice_is_noop() {
    let bench = quarantined();
    bench.restore(&[]);
    let journal = bench.journal();
    let report = bench.restore(&[]);
    assert_eq!(results(&report), vec![RestoreResult::AlreadyRestored; 3]);
    assert!(!report.has_failure(), "code 0");
    assert_eq!(bench.journal(), journal);
}

#[test]
fn occupied_destination_fails_and_keeps_element() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    fs::write(bench.root.join("a.tmp"), b"nouveau").unwrap();
    let report = bench.restore(&[item]);
    assert_eq!(results(&report), occupied());
    assert!(report.has_failure());
    assert_eq!(fs::read(bench.root.join("a.tmp")).unwrap(), b"nouveau");
    assert_eq!(
        fs::read(bench.files().join(item.to_string())).unwrap(),
        b"contenu a"
    );
    // Toujours restaurable une fois la place libérée.
    fs::rename(bench.root.join("a.tmp"), bench.base.join("outside/a.tmp")).unwrap();
    assert_eq!(results(&bench.restore(&[item])), vec![RESTORED]);
}

/// Un autre nom que la casse seule distingue occupe la place sur les systèmes
/// de fichiers insensibles à la casse (NTFS, APFS par défaut).
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn case_variant_destination_fails() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    fs::write(bench.root.join("A.TMP"), b"autre").unwrap();
    assert_eq!(results(&bench.restore(&[item])), occupied());
    assert_eq!(fs::read(bench.root.join("A.TMP")).unwrap(), b"autre");
}

#[test]
fn destination_became_directory_fails() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    fs::create_dir(bench.root.join("a.tmp")).unwrap();
    assert_eq!(results(&bench.restore(&[item])), occupied());
    assert!(bench.root.join("a.tmp").is_dir());
}

#[test]
fn destination_became_link_fails() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    link_dir(&bench.base.join("outside"), &bench.root.join("a.tmp"));
    assert_eq!(results(&bench.restore(&[item])), occupied());
    assert_eq!(fs::read_dir(bench.base.join("outside")).unwrap().count(), 0);
}

#[test]
fn root_no_longer_accepted_fails() {
    let bench = quarantined();
    let mut env = bench.env();
    env.accepted = false;
    let journal = bench.journal();
    let report = bench.restore_with(&env, &[]);
    assert_eq!(results(&report), vec![RestoreResult::Refused; 3]);
    assert!(report.has_failure());
    assert_eq!(bench.journal(), journal, "rien n'est écrit au journal");
    assert!(!bench.root.join("a.tmp").exists());
}

/// Le journal désigne un dossier protégé maintenant (comme des Documents) :
/// rien n'y est écrit. Les protections sont celles de l'essai, jamais le vrai
/// dossier Documents.
#[test]
fn forged_journal_to_documents_is_refused() {
    let bench = quarantined();
    let mut env = bench.env();
    env.protected = Some(vec![bench.root.join("sub")]);
    let item = bench.item("sub/b.tmp");
    let report = bench.restore_with(&env, &[item]);
    assert_eq!(results(&report), vec![RestoreResult::Refused]);
    assert!(!bench.root.join("sub/b.tmp").exists());
}

/// Le dossier parent remplacé par un lien vers l'extérieur : rien n'est écrit
/// hors de la racine, l'élément reste en quarantaine.
#[test]
fn parent_replaced_by_link_before_move_fails() {
    let bench = quarantined();
    let item = bench.item("sub/b.tmp");
    fs::rename(bench.root.join("sub"), bench.base.join("sub-moved")).unwrap();
    link_dir(&bench.base.join("outside"), &bench.root.join("sub"));
    let report = bench.restore(&[item]);
    assert!(
        matches!(
            results(&report)[..],
            [RestoreResult::Failed(Failure::Io(_))]
        ),
        "{report:?}"
    );
    assert_eq!(fs::read_dir(bench.base.join("outside")).unwrap().count(), 0);
    assert!(bench.files().join(item.to_string()).exists());
}

/// Un dossier plus haut que le parent remplacé par un lien : la descente le
/// refuse, rien n'est écrit au-delà du lien.
#[test]
fn ancestor_replaced_by_link_before_move_fails() {
    let bench = quarantined();
    let item = bench.item("sub/deep/c.tmp");
    fs::rename(bench.root.join("sub"), bench.base.join("sub-moved")).unwrap();
    fs::create_dir(bench.base.join("outside/deep")).unwrap();
    link_dir(&bench.base.join("outside"), &bench.root.join("sub"));
    let report = bench.restore(&[item]);
    assert!(
        matches!(
            results(&report)[..],
            [RestoreResult::Failed(Failure::Io(_))]
        ),
        "{report:?}"
    );
    assert_eq!(
        fs::read_dir(bench.base.join("outside/deep"))
            .unwrap()
            .count(),
        0
    );
    assert!(bench.files().join(item.to_string()).exists());
}

#[test]
fn missing_parent_is_recreated_under_root() {
    let bench = quarantined();
    let item = bench.item("sub/b.tmp");
    fs::remove_dir(bench.root.join("sub/deep")).unwrap();
    fs::remove_dir(bench.root.join("sub")).unwrap();
    let report = bench.restore(&[item]);
    assert_eq!(results(&report), vec![RESTORED]);
    assert!(bench.root.join("sub/b.tmp").exists());
    assert!(bench.journal().contains(&Record::DirCreated {
        path: bench.root.join("sub")
    }));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(bench.root.join("sub"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "recréé en 0700 : {mode:o}");
    }
}

/// Unix : un dossier existant d'un autre utilisateur est refusé. Changer de
/// propriétaire demanderait root : on éprouve la fonction de contrôle.
#[cfg(unix)]
#[test]
fn existing_dir_owned_by_other_fails() {
    let dir = std::path::Path::new("/tmp/sub");
    assert!(zaki_infra::check_destination_owner(dir, 1000, 1000).is_ok());
    assert!(matches!(
        zaki_infra::check_destination_owner(dir, 0, 1000),
        Err(Failure::Io(_))
    ));
}

#[test]
fn quarantine_source_symlink_is_refused() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    let source = bench.files().join(item.to_string());
    fs::rename(&source, bench.base.join("outside/a.tmp")).unwrap();
    link_dir(&bench.base.join("outside"), &source);
    let report = bench.restore(&[item]);
    assert!(
        matches!(
            results(&report)[..],
            [RestoreResult::Failed(Failure::Io(_))]
        ),
        "{report:?}"
    );
    assert!(!bench.root.join("a.tmp").exists());
}

#[test]
fn modified_element_is_restored_and_reported() {
    let bench = quarantined();
    let item = bench.item("a.tmp");
    fs::write(
        bench.files().join(item.to_string()),
        b"modifie en quarantaine",
    )
    .unwrap();
    let report = bench.restore(&[item]);
    assert_eq!(
        results(&report),
        vec![RestoreResult::Restored { modified: true }]
    );
    assert_eq!(
        fs::read(bench.root.join("a.tmp")).unwrap(),
        b"modifie en quarantaine"
    );
}

#[test]
fn unreadable_journal_is_not_restored() {
    let bench = quarantined();
    let journal = bench.env().quarantine().join("1/journal");
    let mut bytes = fs::read(&journal).unwrap();
    bytes[3] ^= 1;
    fs::OpenOptions::new()
        .write(true)
        .open(&journal)
        .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
        .unwrap();
    let result = zaki_application::restore("1", None, &bench.env(), &FsQuarantine, &mut |_, _| {});
    assert!(
        matches!(result, Err(ExecutionRefused::Unreadable(_))),
        "{result:?}"
    );
    assert!(!bench.root.join("a.tmp").exists());
}

/// Preuve (Windows) : un dossier ouvert sans partage en suppression empêche de
/// renommer ses ancêtres. La descente de la restauration garde chaque dossier
/// ouvert : rien au-dessus ne peut être remplacé par une jonction pendant ce temps.
#[cfg(windows)]
#[test]
fn held_directory_pins_its_ancestors() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let dir = tempfile::tempdir().unwrap();
    let deep = dir.path().join("a/b");
    fs::create_dir_all(&deep).unwrap();
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(&deep)
        .unwrap();
    for ancestor in [dir.path().join("a"), deep.clone()] {
        let renamed = fs::rename(&ancestor, dir.path().join("x"));
        assert!(renamed.is_err(), "{} renommé", ancestor.display());
    }
    drop(held);
    fs::rename(dir.path().join("a"), dir.path().join("x")).unwrap();
}
