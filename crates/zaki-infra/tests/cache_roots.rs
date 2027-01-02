//! Racines des caches de développement : fixes, sans débordement. Tout est dans un
//! dossier `tempfile` ; ni les caches ni les variables du système ne sont lus.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use zaki_application::{
    Environment, ItemResult, RestoreResult, ScanIssue, ScanReport, SkipReason, builtin_rules,
    clean, prepare, prepare_purge, quarantine_volume, restore, scan,
};
use zaki_domain::{Platform, RootVar, Rule, RuleId};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{TestEnvironment, link_dir, no_spawn};

/// `(racine, base, fin fixe)`, recopiés du plan (section 2).
const CACHES: [(RootVar, &str, &[&str]); 6] = [
    (RootVar::NpmCache, "Local", &["npm-cache", "_cacache"]),
    (RootVar::NugetHttp, "Local", &["NuGet", "v3-cache"]),
    (
        RootVar::VscodeVsix,
        "Roaming",
        &["Code", "CachedExtensionVSIXs"],
    ),
    (RootVar::PipHttp, "Local", &["pip", "Cache", "http-v2"]),
    (
        RootVar::HuggingFace,
        "Profile",
        &[".cache", "huggingface", "hub"],
    ),
    (RootVar::Whisper, "Profile", &[".cache", "whisper"]),
];

/// `(racine, variable, fin ajoutée par l'outil)`, lus dans les sources des outils.
const VARIABLES: [(RootVar, &str, &[&str]); 16] = [
    (RootVar::NpmCache, "npm_config_cache", &["_cacache"]),
    (
        RootVar::NpmCache,
        "LOCALAPPDATA",
        &["npm-cache", "_cacache"],
    ),
    (RootVar::NugetHttp, "NUGET_HTTP_CACHE_PATH", &[]),
    (RootVar::NugetHttp, "LOCALAPPDATA", &["NuGet", "v3-cache"]),
    (
        RootVar::VscodeVsix,
        "VSCODE_PORTABLE",
        &["user-data", "CachedExtensionVSIXs"],
    ),
    (
        RootVar::VscodeVsix,
        "VSCODE_APPDATA",
        &["Code", "CachedExtensionVSIXs"],
    ),
    (
        RootVar::VscodeVsix,
        "APPDATA",
        &["Code", "CachedExtensionVSIXs"],
    ),
    (RootVar::PipHttp, "PIP_CACHE_DIR", &["http-v2"]),
    (RootVar::PipHttp, "pip_cache_dir", &["http-v2"]),
    (RootVar::HuggingFace, "HF_HUB_CACHE", &[]),
    (RootVar::HuggingFace, "HUGGINGFACE_HUB_CACHE", &[]),
    (RootVar::HuggingFace, "HF_HOME", &["hub"]),
    (
        RootVar::HuggingFace,
        "XDG_CACHE_HOME",
        &["huggingface", "hub"],
    ),
    (
        RootVar::HuggingFace,
        "USERPROFILE",
        &[".cache", "huggingface", "hub"],
    ),
    (RootVar::Whisper, "XDG_CACHE_HOME", &["whisper"]),
    (RootVar::Whisper, "USERPROFILE", &[".cache", "whisper"]),
];

struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    env: TestEnvironment,
}

fn join(base: &Path, parts: &[&str]) -> PathBuf {
    parts
        .iter()
        .fold(base.to_path_buf(), |path, part| path.join(part))
}

fn write(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, path.display().to_string()).unwrap();
}

/// Dossiers `Local` et `Roaming` vides : aucun cache. `home` n'est pas créé : Zaki le crée
/// privé, et refuse sous Unix un dossier ouvert aux autres.
fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let mut env = TestEnvironment::new(&base);
    for folder in ["root", "Local", "Roaming", "Profile"] {
        fs::create_dir(base.join(folder)).unwrap();
    }
    env.caches.local = Some(base.join("Local"));
    env.caches.roaming = Some(base.join("Roaming"));
    env.caches.profile = Some(base.join("Profile"));
    Bench {
        _dir: dir,
        base,
        env,
    }
}

impl Bench {
    fn folder(&self, cache: RootVar) -> PathBuf {
        let (_, base, end) = CACHES.into_iter().find(|(var, ..)| *var == cache).unwrap();
        join(&self.base.join(base), end)
    }

    /// Le cache avec un fichier : `(dossier, fichier)`.
    fn fill(&self, cache: RootVar) -> (PathBuf, PathBuf) {
        let folder = self.folder(cache);
        let file = match cache {
            RootVar::HuggingFace => folder
                .join("models--a--b")
                .join("blobs")
                .join("0".repeat(64)),
            RootVar::Whisper => folder.join("small.pt"),
            _ => folder.join("ab").join("entry"),
        };
        write(&file);
        (folder, file)
    }

    fn set(&mut self, name: &str, value: impl Into<OsString>) {
        self.env.caches.variables = vec![(name.into(), value.into())];
    }

    fn scan(&self, rules: &[Rule]) -> ScanReport {
        scan(rules, &self.env, &StdFileSystem)
    }

    fn found(&self, rules: &[Rule]) -> Vec<PathBuf> {
        let report = self.scan(rules);
        assert_eq!(report.issues, vec![]);
        report.findings.into_iter().map(|f| f.path).collect()
    }

    /// Nettoie ce que `report` a trouvé.
    fn clean(&self, report: &ScanReport, rules: &[Rule]) -> Vec<(PathBuf, ItemResult)> {
        let volume = quarantine_volume(&self.env, &FsQuarantine).unwrap();
        let plan = prepare(report, volume).unwrap().plan.unwrap();
        clean(
            plan.approve(),
            rules,
            &self.env,
            &FsQuarantine,
            self.env.now(),
            &mut |_, _| {},
        )
        .unwrap()
        .report
        .items
    }
}

/// La règle de `temp.user`, appliquée à une autre racine, sur tous les systèmes.
fn rule(root: RootVar) -> Rule {
    let mut rule = builtin_rules().unwrap().remove(0);
    rule.id = RuleId(format!("test.{root:?}"));
    rule.root = root;
    rule.platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
    rule
}

/// Chemin et contenu de tous les fichiers sous `dir`, sans suivre de lien.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_dir() {
            files.extend(contents(&path));
        } else if kind.is_file() {
            files.insert(path.clone(), fs::read(&path).unwrap());
        }
    }
    files
}

fn skipped(report: &ScanReport) -> Vec<&SkipReason> {
    assert!(!report.has_refused_root(), "{:?}", report.issues);
    report.skipped.iter().map(|rule| &rule.reason).collect()
}

#[test]
fn default_cache_root_is_accepted() {
    let bench = bench();
    for (var, ..) in CACHES {
        let (folder, file) = bench.fill(var);
        assert_eq!(bench.env.resolve(var), Ok(folder.clone()));
        assert_eq!(bench.env.allowed_roots(var), vec![folder]);
        assert_eq!(bench.found(&[rule(var)]), vec![file]);
    }
}

/// La documentation de pip écrit `Cache`, un disque peut porter `cache`.
#[cfg(windows)]
#[test]
fn disk_case_is_kept() {
    let bench = bench();
    let real = bench
        .base
        .join("Local")
        .join("PIP")
        .join("cache")
        .join("http-v2");
    write(&real.join("entry"));
    let resolved = bench.env.resolve(RootVar::PipHttp).unwrap();
    assert_eq!(resolved.as_os_str(), real.as_os_str());
    assert_eq!(
        bench.found(&[rule(RootVar::PipHttp)]),
        vec![real.join("entry")]
    );
}

#[test]
fn missing_cache_skips_only_its_rule() {
    let bench = bench();
    let temp = bench.env.root.join("a.tmp");
    write(&temp);
    let (_, vsix) = bench.fill(RootVar::VscodeVsix);
    let caches = RootVar::ALL.into_iter().filter(|var| !var.is_browser());
    let report = bench.scan(&caches.map(rule).collect::<Vec<_>>());
    let paths: Vec<_> = report.findings.iter().map(|f| f.path.clone()).collect();
    assert_eq!(paths, vec![temp, vsix]);
    assert_eq!(report.issues, vec![]);
    let absent: Vec<_> = report
        .skipped
        .iter()
        .map(|rule| (rule.rule_id.0.as_str(), rule.path.clone(), &rule.reason))
        .collect();
    assert_eq!(
        absent,
        [
            ("test.NpmCache", RootVar::NpmCache),
            ("test.NugetHttp", RootVar::NugetHttp),
            ("test.PipHttp", RootVar::PipHttp),
            ("test.HuggingFace", RootVar::HuggingFace),
            ("test.Whisper", RootVar::Whisper),
        ]
        .map(|(id, var)| (id, Some(bench.folder(var)), &SkipReason::Absent))
    );
    assert!(!report.has_refused_root());
}

#[test]
fn missing_cache_does_not_block_restore_nor_purge() {
    let _guard = no_spawn();
    let bench = bench();
    let temp = bench.env.root.join("a.tmp");
    write(&temp);
    let rules = RootVar::ALL.map(rule);
    let cleaned = bench.clean(&bench.scan(&rules), &rules);
    assert_eq!(cleaned, vec![(temp.clone(), ItemResult::Done)]);
    let prepared = prepare_purge("1", None, &bench.env, &FsQuarantine).unwrap();
    assert!(prepared.plan.is_some());
    drop(prepared);
    let restored = restore("1", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert_eq!(
        restored.items[0].result,
        RestoreResult::Restored { modified: false }
    );
    assert!(temp.exists());
}

/// À côté des modèles : références, liens, jeux de données et téléchargement en cours restent.
#[test]
fn only_finished_model_files_are_found() {
    let bench = bench();
    let (hub, model) = bench.fill(RootVar::HuggingFace);
    let shared = hub.join("blobs").join("11").join("1".repeat(64));
    write(&shared);
    for left in [
        "CACHEDIR.TAG",
        "blobs/.huggingface-shared-blobs",
        "models--a--b/refs/main",
        "models--a--b/snapshots/x/config.json",
        "datasets--a--b/blobs/0000000000000000000000000000000000000000",
    ] {
        write(&join(&hub, &left.split('/').collect::<Vec<_>>()));
    }
    write(&model.with_extension("incomplete"));
    let outside = bench.base.join("Projets");
    write(&outside.join("blobs").join("2".repeat(64)));
    link_dir(&outside, &hub.join("models--lien"));
    let (whisper, voice) = bench.fill(RootVar::Whisper);
    write(&whisper.join("mon-modele.pt"));
    write(&whisper.join("essais").join("small.pt"));
    let rules = [rule(RootVar::HuggingFace), rule(RootVar::Whisper)];
    assert_eq!(bench.found(&rules), vec![shared, model, voice]);
}

/// Un fichier de cache revient dans son cache, pas ailleurs.
#[test]
fn cache_file_is_cleaned_then_restored() {
    let _guard = no_spawn();
    let bench = bench();
    for (index, (var, ..)) in CACHES.into_iter().enumerate() {
        let (_, file) = bench.fill(var);
        let rules = [rule(var)];
        let cleaned = bench.clean(&bench.scan(&rules), &rules);
        assert_eq!(cleaned, vec![(file.clone(), ItemResult::Done)]);
        assert!(!file.exists());
        let execution = (index + 1).to_string();
        let restored =
            restore(&execution, None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
        assert!(!restored.has_failure(), "{restored:?}");
        assert_eq!(
            fs::read(&file).unwrap(),
            file.display().to_string().as_bytes()
        );
    }
}

#[test]
fn variable_elsewhere_skips_the_rule() {
    for (var, name, end) in VARIABLES {
        let mut bench = bench();
        bench.fill(var);
        let elsewhere = bench.base.join("elsewhere");
        let target = join(&elsewhere, end);
        write(&target.join("entry"));
        bench.set(name, &elsewhere);
        let before = contents(&bench.base);
        let report = bench.scan(&[rule(var)]);
        assert_eq!(report.findings, vec![], "{name}");
        match skipped(&report)[..] {
            [SkipReason::Moved { variable }] => {
                assert!(variable.eq_ignore_ascii_case(name), "{variable} {name}");
            }
            ref other => panic!("{name} : {other:?}"),
        }
        assert_eq!(report.skipped[0].path, Some(target), "{name}");
        // La liste blanche ne s'élargit pas.
        assert_eq!(bench.env.allowed_roots(var), vec![bench.folder(var)]);
        assert_eq!(contents(&bench.base), before);
    }
}

/// Une variable qui mène ailleurs est dite même si le dossier par défaut manque.
#[test]
fn variable_elsewhere_is_said_without_default_cache() {
    for (var, name, _) in VARIABLES {
        let mut bench = bench();
        bench.set(name, bench.base.join("elsewhere"));
        let report = bench.scan(&[rule(var)]);
        assert!(
            matches!(skipped(&report)[..], [SkipReason::Moved { .. }]),
            "{name}"
        );
    }
}

/// La valeur de la variable qui désigne le dossier par défaut de `var`.
fn default_value(bench: &Bench, var: RootVar, end: &[&str]) -> PathBuf {
    let mut value = bench.folder(var);
    for _ in end {
        value.pop();
    }
    value
}

#[test]
fn variable_to_same_folder_is_accepted() {
    for (var, name, end) in VARIABLES {
        if name == "VSCODE_PORTABLE" {
            continue; // `user-data` n'est jamais `Code`.
        }
        let mut bench = bench();
        let value = default_value(&bench, var, end);
        bench.set(name, &value);
        // Absent d'abord : la variable ne mène pas ailleurs.
        assert_eq!(skipped(&bench.scan(&[rule(var)])), [&SkipReason::Absent]);
        let (_, file) = bench.fill(var);
        assert_eq!(bench.found(&[rule(var)]), vec![file.clone()], "{name}");
        // Par un lien : même dossier réel.
        let link = bench.base.join("link");
        link_dir(&value, &link);
        bench.set(name, &link);
        assert_eq!(bench.found(&[rule(var)]), vec![file], "{name}");
    }
}

/// Vide : comme absente, pour les quatre outils. Relative : elle dépend du dossier
/// où l'outil est lancé, donc jamais supposée égale au dossier par défaut.
#[test]
fn empty_or_relative_variable() {
    for (var, name, _) in VARIABLES {
        let mut bench = bench();
        let (_, file) = bench.fill(var);
        bench.set(name, "");
        assert_eq!(bench.found(&[rule(var)]), vec![file], "{name}");
        for value in ["cache", ".", "~/cache", " "] {
            bench.set(name, value);
            let report = bench.scan(&[rule(var)]);
            assert!(
                matches!(skipped(&report)[..], [SkipReason::Moved { .. }]),
                "{name}={value:?}"
            );
        }
    }
}

/// Une valeur relative qui mène au dossier par défaut depuis le dossier de Zaki : l'outil,
/// lancé d'ailleurs, irait autre part. Écartée.
#[test]
fn relative_variable_to_default_folder_is_refused() {
    let mut bench = bench();
    bench.fill(RootVar::PipHttp);
    let default = bench.base.join("Local").join("pip").join("Cache");
    #[cfg(unix)]
    let value = {
        let up = std::env::current_dir().unwrap().components().count() - 1;
        let path = PathBuf::from("../".repeat(up));
        path.join(default.strip_prefix("/").unwrap())
    };
    // « C:Users\\… » : relatif au dossier courant de ce lecteur, amené à sa racine par « .. ».
    #[cfg(windows)]
    let value = {
        let text = default.to_str().unwrap().trim_start_matches(r"\\?\");
        let (drive, rest) = text.split_once('\\').unwrap();
        PathBuf::from(format!("{drive}{}{rest}", r"..\".repeat(64)))
    };
    assert!(value.is_relative());
    assert_eq!(fs::canonicalize(&value).unwrap(), default);
    bench.set("PIP_CACHE_DIR", value);
    let report = bench.scan(&[rule(RootVar::PipHttp)]);
    assert!(
        matches!(skipped(&report)[..], [SkipReason::Moved { .. }]),
        "{report:?}"
    );
}

/// Sonde : les bases données par Windows, sans lire aucun cache.
#[cfg(windows)]
#[test]
#[ignore = "sonde lancée par bases_come_from_windows_not_from_variables"]
fn print_bases() {
    let caches = zaki_infra::CacheRoots::system();
    println!("BASES {:?} {:?}", caches.local, caches.roaming);
}

/// `LOCALAPPDATA` et `APPDATA` changés : les bases restent celles de Windows.
#[cfg(windows)]
#[test]
fn bases_come_from_windows_not_from_variables() {
    let caches = zaki_infra::CacheRoots::system();
    assert!(caches.local.is_some() && caches.roaming.is_some());
    let expected = format!("BASES {:?} {:?}", caches.local, caches.roaming);
    let elsewhere = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["print_bases", "--exact", "--ignored", "--nocapture"])
        .env("LOCALAPPDATA", elsewhere.path())
        .env("APPDATA", elsewhere.path())
        .output()
        .unwrap();
    let output = String::from_utf8(child.stdout).unwrap();
    assert!(output.contains(&expected), "{output} / {expected}");
}

#[test]
fn npm_variable_ignores_case() {
    for name in ["NPM_CONFIG_CACHE", "Npm_Config_Cache"] {
        let mut bench = bench();
        bench.fill(RootVar::NpmCache);
        bench.set(name, bench.base.join("elsewhere"));
        let report = bench.scan(&[rule(RootVar::NpmCache)]);
        assert_eq!(
            skipped(&report),
            [&SkipReason::Moved {
                variable: "npm_config_cache"
            }]
        );
    }
}

/// L'outil lit la première variable définie : les suivantes ne comptent pas.
#[test]
fn first_variable_wins() {
    let mut bench = bench();
    let (_, file) = bench.fill(RootVar::NpmCache);
    let elsewhere = bench.base.join("elsewhere");
    let default = bench.base.join("Local").join("npm-cache");
    bench.env.caches.variables = vec![
        ("LOCALAPPDATA".into(), elsewhere.clone().into()),
        ("npm_config_cache".into(), default.into()),
    ];
    assert_eq!(bench.found(&[rule(RootVar::NpmCache)]), vec![file]);
    bench.fill(RootVar::VscodeVsix);
    bench.env.caches.variables = vec![
        ("APPDATA".into(), bench.base.join("Roaming").into()),
        ("VSCODE_PORTABLE".into(), elsewhere.into()),
    ];
    let report = bench.scan(&[rule(RootVar::VscodeVsix)]);
    assert_eq!(
        skipped(&report),
        [&SkipReason::Moved {
            variable: "VSCODE_PORTABLE"
        }]
    );
}

/// À chaque niveau de chaque cache : ni le lien ni sa cible ne sont parcourus.
#[test]
fn junction_in_fixed_part_is_refused() {
    let _guard = no_spawn();
    for (var, base, end) in CACHES {
        for level in 0..end.len() {
            let bench = bench();
            let outside = bench.base.join("Projets");
            write(&join(&outside, &end[level + 1..]).join("source.rs"));
            let link = join(&bench.base.join(base), &end[..=level]);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            link_dir(&outside, &link);
            let before = contents(&bench.base);
            let report = bench.scan(&[rule(var)]);
            assert_eq!(report.findings, vec![], "{var:?} {level}");
            assert_eq!(skipped(&report), [&SkipReason::NotAFolder]);
            assert_eq!(report.skipped[0].path, Some(link));
            assert_eq!(contents(&bench.base), before);
        }
    }
}

#[test]
fn file_in_fixed_part_is_refused() {
    let bench = bench();
    let file = bench.base.join("Local").join("npm-cache");
    write(&file);
    let report = bench.scan(&[rule(RootVar::NpmCache)]);
    assert_eq!(skipped(&report), [&SkipReason::NotAFolder]);
    assert_eq!(report.skipped[0].path, Some(file));
}

#[test]
fn junction_below_root_is_not_followed() {
    let _guard = no_spawn();
    let bench = bench();
    let outside = bench.base.join("Projets");
    write(&outside.join("source.rs"));
    for (var, ..) in CACHES {
        let (folder, file) = bench.fill(var);
        link_dir(&outside, &folder.join("link"));
        assert_eq!(bench.found(&[rule(var)]), vec![file], "{var:?}");
    }
}

/// Rien des dossiers voisins n'est trouvé ni déplacé.
#[test]
fn sibling_folders_are_never_scanned() {
    let _guard = no_spawn();
    let bench = bench();
    let (local, roaming) = (bench.base.join("Local"), bench.base.join("Roaming"));
    let siblings = [
        local.join("npm-cache").join("_npx").join("x"),
        local.join("npm-cache").join("_logs").join("x.log"),
        local.join("npm-cache").join("_cacache2").join("x"),
        local.join("NuGet").join("plugins-cache").join("x"),
        local.join("pip").join("Cache").join("wheels").join("x.whl"),
        local.join("pip").join("Cache").join("http").join("x"),
        roaming.join("Code").join("User").join("settings.json"),
        roaming
            .join("Code - Insiders")
            .join("CachedExtensionVSIXs")
            .join("x"),
    ];
    siblings.iter().for_each(|path| write(path));
    let before = contents(&bench.base);
    let mut files: Vec<_> = CACHES.iter().map(|(var, ..)| bench.fill(*var).1).collect();
    files.sort();
    let rules = RootVar::ALL.map(rule);
    let report = bench.scan(&rules);
    let mut found: Vec<_> = report.findings.iter().map(|f| f.path.clone()).collect();
    found.sort();
    assert_eq!(found, files);
    let cleaned = bench.clean(&report, &rules);
    assert_eq!(cleaned.len(), CACHES.len());
    assert!(
        cleaned
            .iter()
            .all(|(_, result)| *result == ItemResult::Done)
    );
    let mut after = contents(&bench.base);
    after.retain(|path, _| !path.starts_with(&bench.env.home));
    assert_eq!(after, before);
}

/// Le cache devient une jonction entre le scan et l'exécution, vers un dossier qui
/// contient le même fichier : rien n'est déplacé.
#[test]
fn root_turned_into_junction_after_scan_moves_nothing() {
    let _guard = no_spawn();
    for (var, base, end) in CACHES {
        let bench = bench();
        let (_, file) = bench.fill(var);
        let rules = [rule(var)];
        let report = bench.scan(&rules);
        assert_eq!(report.findings.len(), 1);
        // Le vrai dossier est déplacé tel quel : mêmes fichiers, mêmes identités.
        let first = bench.base.join(base).join(end[0]);
        let outside = bench.base.join("Projets");
        fs::rename(&first, &outside).unwrap();
        link_dir(&outside, &first);
        let before = contents(&outside);
        assert!(file.exists(), "visible par la jonction");
        let cleaned = bench.clean(&report, &rules);
        assert!(
            matches!(cleaned[..], [(_, ItemResult::Ignored(_))]),
            "{var:?} {cleaned:?}"
        );
        assert_eq!(contents(&outside), before);
    }
}

/// Les règles livrées, chacune seule : son dossier et rien d'autre. Celles des navigateurs
/// ont leur essai, dans `browser_roots`.
#[test]
fn each_rule_finds_only_its_root() {
    let bench = bench();
    write(&bench.env.root.join("a.tmp"));
    let files = CACHES.map(|(var, ..)| (var, bench.fill(var).1));
    let mut rules = builtin_rules().unwrap();
    rules.retain(|rule| !rule.root.is_browser());
    assert_eq!(rules.len(), 7);
    for mut rule in rules {
        // Livrées pour Windows ; éprouvées partout.
        rule.platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
        let expected = files
            .iter()
            .find(|(var, _)| *var == rule.root)
            .map_or(bench.env.root.join("a.tmp"), |(_, file)| file.clone());
        assert_eq!(bench.found(&[rule]), vec![expected]);
    }
}

/// Sans dossiers de base (autre système que Windows), aucun cache.
#[test]
fn no_base_means_no_cache() {
    let caches = zaki_infra::CacheRoots::default();
    for (var, ..) in CACHES {
        assert_eq!(caches.allowed(var), None);
        assert!(matches!(
            caches.resolve(var),
            Err(ScanIssue {
                kind: zaki_application::IssueKind::Skipped(SkipReason::Absent),
                ..
            })
        ));
    }
}

/// Le cache pip d'un essai, nettoyé : `(fichier, élément en quarantaine)`.
fn cleaned_pip(bench: &Bench) -> (PathBuf, PathBuf) {
    let (_, file) = bench.fill(RootVar::PipHttp);
    let rules = [rule(RootVar::PipHttp)];
    let cleaned = bench.clean(&bench.scan(&rules), &rules);
    assert_eq!(cleaned.len(), 1);
    assert_eq!(cleaned[0].1, ItemResult::Done);
    assert!(!file.exists());
    (file, bench.env.quarantine().join("1/files/0"))
}

/// Rien n'est restauré, le dossier attendu est nommé, l'élément reste entier.
fn assert_root_gone(bench: &Bench, kept: &Path, expected: &Path, reason: SkipReason) {
    let restored = restore("1", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert!(restored.has_failure());
    assert_eq!(
        restored.items[0].result,
        RestoreResult::RootGone {
            expected: expected.into(),
            reason,
        }
    );
    assert!(kept.is_file());
}

#[test]
fn missing_root_is_named() {
    let _guard = no_spawn();
    let bench = bench();
    let (file, kept) = cleaned_pip(&bench);
    fs::remove_dir_all(bench.base.join("Local/pip")).unwrap();
    assert_root_gone(
        &bench,
        &kept,
        &bench.folder(RootVar::PipHttp),
        SkipReason::Absent,
    );
    assert!(!bench.base.join("Local/pip").exists(), "jamais recréé");
    // Recréé par l'outil : la même commande rend le fichier.
    fs::create_dir_all(bench.folder(RootVar::PipHttp)).unwrap();
    let restored = restore("1", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert!(!restored.has_failure() && file.is_file(), "{restored:?}");
}

/// Dossier déplacé, déplacé puis remplacé par un lien, ou cache réglé ailleurs : rien
/// n'arrive dans l'autre dossier.
#[test]
fn moved_root_restores_nothing() {
    let _guard = no_spawn();
    for case in ["déplacé", "lien", "variable"] {
        let mut bench = bench();
        let (_, kept) = cleaned_pip(&bench);
        let (folder, moved) = (bench.folder(RootVar::PipHttp), bench.base.join("ailleurs"));
        if case == "variable" {
            fs::create_dir_all(moved.join("http-v2")).unwrap();
            bench.set("PIP_CACHE_DIR", moved.clone());
        } else {
            fs::rename(&folder, &moved).unwrap();
        }
        if case == "lien" {
            link_dir(&moved, &folder);
        }
        let reason = match case {
            "déplacé" => SkipReason::Absent,
            "lien" => SkipReason::NotAFolder,
            _ => SkipReason::Moved {
                variable: "PIP_CACHE_DIR",
            },
        };
        assert_root_gone(&bench, &kept, &folder, reason);
        assert!(contents(&moved).is_empty(), "{case}");
    }
}

/// Cache rangé sous le dossier temporaire : deux racines acceptent le fichier. Quelle que
/// soit la règle notée, il revient à sa place, et un dossier disparu est recréé.
#[test]
fn nested_roots_restore_the_same_file_whatever_the_rule() {
    let _guard = no_spawn();
    for (id, root) in [
        ("temp.user", RootVar::UserTemp),
        ("pip.http", RootVar::PipHttp),
    ] {
        for missing in [false, true] {
            let mut bench = bench();
            bench.env.root = bench.base.join("Local");
            let (_, file) = bench.fill(RootVar::PipHttp);
            let mut rule = rule(root);
            rule.id = RuleId(id.into());
            let rules = [rule];
            bench.clean(&bench.scan(&rules), &rules);
            assert!(!file.exists());
            if missing {
                fs::remove_dir(file.parent().unwrap()).unwrap();
            }
            let restored = restore("1", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
            assert!(!restored.has_failure(), "{id} {missing} : {restored:?}");
            assert_eq!(
                fs::read_to_string(&file).unwrap(),
                file.display().to_string()
            );
        }
    }
}

/// Pris sous `pip\cache`, dossier supprimé, puis recréé `pip\\Cache` par l'outil.
#[cfg(windows)]
#[test]
fn restore_ignores_folder_case() {
    let _guard = no_spawn();
    let bench = bench();
    let lower = bench.base.join(r"Local\pip\cache");
    write(&lower.join(r"http-v2\ab\entry"));
    let (file, _) = cleaned_pip(&bench);
    let records = zaki_infra::JournalFile::read(&bench.env.quarantine().join("1")).unwrap();
    let planned = format!("{records:?}");
    assert!(planned.contains(r"\\pip\\cache\\http-v2"), "{planned}");
    fs::remove_dir_all(&lower).unwrap();
    // Le sous-dossier aussi revient dans une autre casse.
    let upper = bench.base.join(r"Local\pip\Cache\HTTP-v2\AB");
    fs::create_dir_all(&upper).unwrap();
    let restored = restore("1", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert!(!restored.has_failure(), "{restored:?}");
    assert_eq!(contents(&bench.base.join("Local")).len(), 1);
    assert!(upper.join("entry").is_file() && file.is_file());
}

/// Le dossier temporaire aussi est nommé quand il est réglé ailleurs depuis. Absent, il
/// fait refuser toute la commande plus tôt : la quarantaine ne peut pas être vérifiée.
#[test]
fn moved_temp_is_named() {
    let _guard = no_spawn();
    let mut bench = bench();
    let temp = bench.env.root.join("a.tmp");
    write(&temp);
    let rules = [rule(RootVar::UserTemp)];
    bench.clean(&bench.scan(&rules), &rules);
    let (root, kept) = (
        bench.env.root.clone(),
        bench.env.quarantine().join("1/files/0"),
    );
    let variable = if cfg!(windows) { "TMP/TEMP" } else { "TMPDIR" };
    bench.env.temp = Some(bench.base.join("Local"));
    assert_root_gone(&bench, &kept, &root, SkipReason::Moved { variable });
    assert!(contents(&bench.base.join("Local")).is_empty());
}
