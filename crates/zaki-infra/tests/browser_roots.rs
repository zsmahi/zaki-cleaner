//! Racines des navigateurs, sur de faux profils fabriqués dans un dossier `tempfile`.
//! Aucun vrai profil n'est lu : les bases `Local` et `Roaming` sont celles de l'essai.

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use zaki_application::{
    BrowserSkip, CacheFolder, CacheLeft, CleanReport, Environment, ExecutionRefused, IssueKind,
    ItemResult, ProfileListProblem, QuarantineRefused, RestoreReport, RestoreResult, ScanIssue,
    Selector, SkipReason, builtin_rules, clean, prepare, prepare_purge, purge, quarantine_volume,
    restore, scan, validate_quarantine_dir,
};
use zaki_domain::{CleaningPlan, Platform, ProfileName, RootVar, Rule, is_cache_index};
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{TestEnvironment, link_dir};

/// `(navigateur, base, emplacement, dossiers de cache)`, relevés avec les vrais
/// navigateurs (plan v0.4, tâche 3). Opera est partagé entre les deux bases.
const PLACES: [(RootVar, &str, &[&str], &[&str]); 6] = [
    (
        RootVar::Chrome,
        "Local",
        &["Google", "Chrome", "User Data"],
        &["Cache", "Code Cache"],
    ),
    (
        RootVar::Edge,
        "Local",
        &["Microsoft", "Edge", "User Data"],
        &["Cache", "Code Cache"],
    ),
    (
        RootVar::Brave,
        "Local",
        &["BraveSoftware", "Brave-Browser", "User Data"],
        &["Cache", "Code Cache"],
    ),
    (
        RootVar::Opera,
        "Local",
        &["Opera Software", "Opera Stable"],
        &["Cache"],
    ),
    (
        RootVar::Opera,
        "Roaming",
        &["Opera Software", "Opera Stable"],
        &["Code Cache"],
    ),
    (
        RootVar::Vivaldi,
        "Local",
        &["Vivaldi", "User Data"],
        &["Cache", "Code Cache"],
    ),
];

const BROWSERS: [RootVar; 5] = [
    RootVar::Chrome,
    RootVar::Edge,
    RootVar::Brave,
    RootVar::Opera,
    RootVar::Vivaldi,
];

struct Bench {
    _dir: tempfile::TempDir,
    base: PathBuf,
    env: TestEnvironment,
}

fn bench() -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(dir.path()).unwrap();
    let mut env = TestEnvironment::new(&base);
    for folder in ["root", "Local", "Roaming"] {
        fs::create_dir(base.join(folder)).unwrap();
    }
    env.caches.local = Some(base.join("Local"));
    env.caches.roaming = Some(base.join("Roaming"));
    Bench {
        _dir: dir,
        base,
        env,
    }
}

impl Bench {
    /// Dossiers de cache attendus d'un profil, sans rien créer.
    fn caches(&self, browser: RootVar, profile: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        for (_, base, folders, caches) in PLACES.iter().filter(|place| place.0 == browser) {
            let mut place = self.base.join(base);
            place.extend(*folders);
            found.extend(caches.iter().map(|cache| place.join(profile).join(cache)));
        }
        found
    }

    fn fill(&self, browser: RootVar, profile: &str) -> Vec<PathBuf> {
        let caches = self.caches(browser, profile);
        for cache in &caches {
            fs::create_dir_all(cache).unwrap();
            fs::write(cache.join("index"), b"x").unwrap();
        }
        caches
    }

    fn roots(&self, browser: RootVar, profiles: &[&str]) -> Vec<Result<PathBuf, ScanIssue>> {
        let names: Vec<_> = profiles
            .iter()
            .filter_map(|name| ProfileName::new(name))
            .collect();
        self.env.caches.profile_roots(browser, &names)
    }
}

fn accepted(roots: Vec<Result<PathBuf, ScanIssue>>) -> Vec<PathBuf> {
    roots.into_iter().map(|root| root.unwrap()).collect()
}

#[test]
fn each_profile_gives_its_two_cache_folders() {
    let bench = bench();
    let mut expected = Vec::new();
    for browser in BROWSERS {
        let mut both = bench.fill(browser, "Default");
        both.extend(bench.fill(browser, "Profile 1"));
        both.sort();
        expected.push(both);
    }
    for (browser, expected) in BROWSERS.into_iter().zip(expected) {
        let mut roots = accepted(bench.roots(browser, &["Default", "Profile 1"]));
        roots.sort();
        assert_eq!(roots, expected, "{browser:?}");
        assert!(roots.iter().all(|root| bench.env.accepts(browser, root)));
        // Une seule racine n'existe pas pour un navigateur : rien n'est lu pour le dire.
        assert!(bench.env.resolve(browser).is_err());
        assert_eq!(bench.env.allowed_roots(browser), Vec::<PathBuf>::new());
    }
}

/// Un profil sans cache, ou dont le dossier a disparu, n'est pas un problème.
#[test]
fn missing_folders_are_silent() {
    let bench = bench();
    let caches = bench.fill(RootVar::Chrome, "Default");
    fs::remove_dir_all(&caches[1]).unwrap();
    let roots = accepted(bench.roots(RootVar::Chrome, &["Default", "Disparu"]));
    assert_eq!(roots, [caches[0].clone()]);
}

/// Deux casses du même dossier : une seule racine, sous la casse du disque.
#[cfg(windows)]
#[test]
fn case_never_gives_a_folder_twice() {
    let bench = bench();
    let caches = bench.fill(RootVar::Edge, "Default");
    let roots = accepted(bench.roots(RootVar::Edge, &["DEFAULT", "Default", "default"]));
    assert_eq!(roots, caches);
}

/// Un lien ou une jonction à n'importe quel niveau sous la base : aucune racine par lui.
#[test]
fn link_at_any_level_is_refused() {
    for (browser, base, folders, ends) in PLACES {
        for end in ends {
            let mut levels: Vec<&str> = folders.to_vec();
            levels.extend(["Default", end]);
            for depth in 1..=levels.len() {
                let bench = bench();
                bench.fill(browser, "Default");
                let mut linked = bench.base.join(base);
                linked.extend(&levels[..depth]);
                let outside = bench.base.join("ailleurs");
                fs::rename(&linked, &outside).unwrap();
                link_dir(&outside, &linked);
                let case = format!("{browser:?} {}", linked.display());
                let roots = bench.roots(browser, &["Default"]);
                let refused = roots.iter().any(|root| {
                    let issue = root.as_ref().err();
                    issue.is_some_and(|issue| {
                        issue.kind == IssueKind::Skipped(SkipReason::NotAFolder)
                            && issue.path.as_ref() == Some(&linked)
                    })
                });
                assert!(refused, "{case} : {roots:?}");
                for root in roots.iter().flatten() {
                    assert!(!root.starts_with(&linked), "{case}");
                    assert!(!root.starts_with(&outside), "{case}");
                }
            }
        }
    }
}

/// Un fichier à la place du dossier de cache.
#[test]
fn file_in_place_of_a_cache_is_refused() {
    let bench = bench();
    let caches = bench.fill(RootVar::Brave, "Default");
    fs::remove_dir_all(&caches[0]).unwrap();
    fs::write(&caches[0], b"x").unwrap();
    let roots = bench.roots(RootVar::Brave, &["Default"]);
    assert_eq!(
        roots[0].as_ref().unwrap_err().kind,
        IssueKind::Skipped(SkipReason::NotAFolder)
    );
    assert_eq!(roots[1].as_ref().unwrap(), &caches[1]);
}

fn raw(place: &Path, end: &[&str]) -> PathBuf {
    let separator = std::path::MAIN_SEPARATOR_STR;
    let start = place.to_str().unwrap();
    [&[start], end].concat().join(separator).into()
}

/// Second contrôle : `base\<un seul dossier>\<fin fixe>`, écrit comme sur le disque, et rien
/// d'autre.
#[test]
fn only_the_fixed_shape_is_accepted() {
    let bench = bench();
    for browser in BROWSERS {
        bench.fill(browser, "Default");
        bench.fill(browser, "Profile 1");
    }
    for (browser, base, folders, ends) in PLACES {
        let mut place = bench.base.join(base);
        place.extend(folders);
        for end in ends {
            assert!(bench.env.accepts(browser, &place.join("Default").join(end)));
            assert!(
                bench
                    .env
                    .accepts(browser, &place.join("Profile 1").join(end))
            );
        }
        let end = ends[0];
        let other = if end == "Cache" { "cache2" } else { "Cache" };
        let mut wrong = vec![
            bench.base.clone(),
            place.clone(),
            place.join(end),
            place.join("Default"),
            place.join("Default").join(end).join("js"),
            place.join("Default").join(other),
            place.join("a").join("b").join(end),
            place.join("..").join(end),
            // En texte : `join` retire lui-même `..` d'un chemin `\\?\`.
            raw(&place, &["Default", "..", "x", end]),
            raw(&place, &["..", "User Data", "x", end]),
            place.join("a.").join(end),
            place.join("CON").join(end),
            place.parent().unwrap().join("Default").join(end),
            bench.base.join("Default").join(end),
            PathBuf::from("Default").join(end),
        ];
        // Les mêmes dossiers, écrits autrement que sur le disque.
        let real = place.join("Default").join(end);
        let text = real.to_str().unwrap();
        wrong.push(text.to_uppercase().into());
        wrong.push(format!("{text}{}", std::path::MAIN_SEPARATOR).into());
        #[cfg(windows)]
        wrong.push(text.strip_prefix(r"\\?\").unwrap().into());
        wrong.push(place.join("Absent").join(end));
        for sensitive in [
            "Cookies",
            "Login Data",
            "Bookmarks",
            "History",
            "Network",
            "Service Worker",
        ] {
            wrong.push(place.join("Default").join(sensitive));
        }
        for path in wrong {
            // Pour Opera, l'autre base accepte l'autre dossier, jamais ceux-ci.
            assert!(
                !bench.env.accepts(browser, &path),
                "{browser:?} {}",
                path.display()
            );
        }
        for stranger in RootVar::ALL.into_iter().filter(|var| *var != browser) {
            let path = place.join("Default").join(end);
            assert!(
                !bench.env.accepts(stranger, &path),
                "{stranger:?} {}",
                path.display()
            );
        }
    }
}

/// Quel que soit le nom lu, la racine reste `base\<un seul dossier>\<fin fixe>` : un dossier
/// voisin, plus haut ou plus bas n'est jamais rendu, même s'il existe.
#[test]
fn whatever_the_name_the_root_keeps_its_shape() {
    let bench = bench();
    let caches = bench.fill(RootVar::Chrome, "Default");
    let place = caches[0].parent().unwrap().parent().unwrap().to_path_buf();
    // Des dossiers `Cache` là où un nom hostile pourrait mener.
    for trap in [
        place.join("Cache"),
        place.parent().unwrap().join("Cache"),
        place.join("a/b/Cache"),
    ] {
        fs::create_dir_all(trap).unwrap();
    }
    let pieces = [
        "", ".", "..", "/", r"\", ":", " ", "Default", "a", "b", "C:", "::$DATA",
    ];
    let mut found = 0;
    for first in pieces {
        for second in pieces {
            for third in pieces {
                let text = format!("{first}{second}{third}");
                for root in bench.roots(RootVar::Chrome, &[&text]).into_iter().flatten() {
                    assert!(caches.contains(&root), "{text:?} : {}", root.display());
                    found += 1;
                }
            }
        }
    }
    // « Default », seul, avec un vide à deux des trois places : deux caches à chaque fois.
    assert_eq!(found, 6);
}

/// Aucun navigateur sans base, donc hors de Windows.
#[test]
fn no_base_means_no_browser() {
    let caches = zaki_infra::CacheRoots::default();
    for browser in BROWSERS {
        assert_eq!(
            caches.profile_roots(browser, &[ProfileName::new("Default").unwrap()]),
            []
        );
        assert_eq!(caches.reserved(browser), Vec::<PathBuf>::new());
        assert!(!caches.accepts(browser, Path::new("/Default/Cache")));
    }
}

/// La quarantaine ne peut pas être chez un navigateur, installé ou non.
#[test]
fn quarantine_never_overlaps_a_browser() {
    for (browser, base, folders, _) in PLACES {
        let mut bench = bench();
        let mut place = bench.base.join(base);
        place.extend(folders);
        for home in [place.clone(), place.join("Default")] {
            bench.env.home = home;
            let refused = validate_quarantine_dir(&bench.env);
            assert_eq!(
                refused,
                Err(QuarantineRefused::OverlapsRoot(place.clone())),
                "{browser:?}"
            );
        }
    }
}

/// La liste d'un navigateur, là où il la range.
fn list_folder(bench: &Bench, browser: RootVar) -> PathBuf {
    let (_, base, folders, _) = PLACES.iter().rfind(|place| place.0 == browser).unwrap();
    let mut folder = bench.base.join(base);
    folder.extend(*folders);
    folder
}

/// Noms et compte inventés, comme les écrit un navigateur.
fn write_list(bench: &Bench, browser: RootVar, profiles: &[&str]) {
    let entries: serde_json::Map<_, _> = profiles
        .iter()
        .map(|name| {
            let private = serde_json::json!({ "name": SECRETS[0], "user_name": SECRETS[1] });
            ((*name).to_owned(), private)
        })
        .collect();
    let state =
        serde_json::json!({ "profile": { "info_cache": entries, "last_used": SECRETS[2] } });
    let folder = list_folder(bench, browser);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("Local State"), state.to_string()).unwrap();
}

const SECRETS: [&str; 4] = [
    "Prenom Secret",
    "secret@exemple.test",
    "usage-secret",
    "nom-secret",
];

/// Les racines, et ce qui est laissé.
fn found(bench: &Bench, browser: RootVar) -> (Vec<PathBuf>, Vec<SkipReason>) {
    let (mut roots, mut left) = (Vec::new(), Vec::new());
    for root in bench.env.roots(browser) {
        match root {
            Ok(root) => roots.push(root),
            Err(ScanIssue {
                kind: IssueKind::Skipped(reason),
                ..
            }) => left.push(reason),
            Err(other) => panic!("{other:?}"),
        }
    }
    roots.sort();
    (roots, left)
}

#[test]
fn listed_profiles_give_their_caches() {
    for browser in BROWSERS {
        let bench = bench();
        let mut expected = bench.fill(browser, "Default");
        expected.extend(bench.fill(browser, "Profile 1"));
        expected.sort();
        // « Disparu » est listé, mais son dossier n'existe plus.
        write_list(&bench, browser, &["Default", "Profile 1", "Disparu"]);
        assert_eq!(found(&bench, browser), (expected, vec![]), "{browser:?}");
    }
}

/// Une liste inutilisable écarte le navigateur entier : aucun profil n'est deviné.
#[test]
fn unusable_list_leaves_the_browser() {
    let big = format!(
        "{}{}",
        r#"{"profile":{"info_cache":{"Default":{}}}}"#,
        " ".repeat(16 << 20)
    );
    let cases: [(&[u8], ProfileListProblem); 10] = [
        (b"", ProfileListProblem::Empty),
        (
            br#"{"profile":{"info_cache":{"Default":{"na"#,
            ProfileListProblem::UnknownFormat,
        ),
        (big.as_bytes(), ProfileListProblem::TooBig),
        (
            b"{\"profile\":{\"info_cache\":{\"Default\xff\":{}}}}",
            ProfileListProblem::UnknownFormat,
        ),
        (b"\xff\xfe{\0}\0", ProfileListProblem::UnknownFormat),
        (b"[]", ProfileListProblem::UnknownFormat),
        (b"{}", ProfileListProblem::UnknownFormat),
        (br#"{"profile":{}}"#, ProfileListProblem::UnknownFormat),
        (
            br#"{"profile":{"info_cache":["Default"]}}"#,
            ProfileListProblem::UnknownFormat,
        ),
        (
            br#"{"profile":{"info_cache":null}} nom-secret"#,
            ProfileListProblem::UnknownFormat,
        ),
    ];
    for browser in BROWSERS {
        let bench = bench();
        bench.fill(browser, "Default");
        let folder = list_folder(&bench, browser);
        let left = |why: ProfileListProblem| {
            (
                vec![],
                vec![SkipReason::Browser(BrowserSkip::ProfileList(why))],
            )
        };
        assert_eq!(
            found(&bench, browser),
            left(ProfileListProblem::Absent),
            "{browser:?}"
        );
        for (content, why) in cases.clone() {
            fs::write(folder.join("Local State"), content).unwrap();
            assert_eq!(found(&bench, browser), left(why), "{browser:?}");
        }
        fs::remove_file(folder.join("Local State")).unwrap();
        fs::create_dir(folder.join("Local State")).unwrap();
        assert_eq!(found(&bench, browser), left(ProfileListProblem::Replaced));
    }
}

/// Opera est en deux endroits : sans celui de la liste, il est écarté et on le dit.
#[test]
fn opera_without_its_list_folder_is_said() {
    let bench = bench();
    bench.fill(RootVar::Opera, "Default");
    fs::remove_dir_all(bench.base.join("Roaming").join("Opera Software")).unwrap();
    let expected = SkipReason::Browser(BrowserSkip::ProfileList(ProfileListProblem::Absent));
    assert_eq!(found(&bench, RootVar::Opera), (vec![], vec![expected]));
}

#[test]
fn browser_not_installed_or_without_cache_is_absent() {
    for browser in BROWSERS {
        let bench = bench();
        assert_eq!(found(&bench, browser), (vec![], vec![SkipReason::Absent]));
        write_list(&bench, browser, &["Default"]);
        assert_eq!(found(&bench, browser), (vec![], vec![SkipReason::Absent]));
    }
}

/// Un profil rangé ailleurs est compté, jamais touché ; les autres continuent.
#[test]
fn profile_elsewhere_is_counted_and_left() {
    for browser in BROWSERS {
        let bench = bench();
        let mut expected = bench.fill(browser, "Default");
        expected.sort();
        let outside = bench.base.join("ailleurs");
        fs::create_dir_all(outside.join("Cache")).unwrap();
        let absolute = outside.to_str().unwrap();
        write_list(
            &bench,
            browser,
            &["Default", absolute, r"..\ailleurs", "../ailleurs", "C:"],
        );
        let left = vec![SkipReason::Browser(BrowserSkip::ProfilesElsewhere(4))];
        assert_eq!(found(&bench, browser), (expected, left), "{browser:?}");
    }
}

/// Un dossier qui a un cache sans être listé est compté une fois, même pour Opera qui en a
/// deux morceaux. Les profils internes du navigateur ne sont pas signalés.
#[test]
fn unlisted_folder_with_a_cache_is_counted_and_left() {
    for browser in BROWSERS {
        let bench = bench();
        let mut expected = bench.fill(browser, "Default");
        expected.sort();
        bench.fill(browser, "Oublié");
        bench.fill(browser, "Guest Profile");
        bench.fill(browser, "System Profile");
        fs::create_dir_all(
            list_folder(&bench, browser)
                .join("Crashpad")
                .join("reports"),
        )
        .unwrap();
        write_list(&bench, browser, &["Default"]);
        let left = vec![SkipReason::Browser(BrowserSkip::ProfilesUnlisted(1))];
        assert_eq!(found(&bench, browser), (expected, left), "{browser:?}");
    }
}

/// Un profil non listé atteint par un lien, ou dont le cache est un lien, est compté aussi.
#[test]
fn unlisted_link_is_counted_and_not_followed() {
    let bench = bench();
    let expected = bench.fill(RootVar::Chrome, "Default");
    write_list(&bench, RootVar::Chrome, &["Default"]);
    let place = list_folder(&bench, RootVar::Chrome);
    let outside = bench.base.join("ailleurs");
    fs::create_dir_all(outside.join("Cache")).unwrap();
    link_dir(&outside, &place.join("Lien"));
    fs::create_dir(place.join("Profile 2")).unwrap();
    link_dir(&outside, &place.join("Profile 2").join("Cache"));
    let left = vec![SkipReason::Browser(BrowserSkip::ProfilesUnlisted(2))];
    assert_eq!(found(&bench, RootVar::Chrome), (expected, left));
}

#[test]
fn endless_list_is_refused() {
    let bench = bench();
    bench.fill(RootVar::Chrome, "Default");
    let names: Vec<String> = (0..1001).map(|n| format!("Profile {n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    write_list(&bench, RootVar::Chrome, &names);
    let left = vec![SkipReason::Browser(BrowserSkip::ProfileList(
        ProfileListProblem::TooLong,
    ))];
    assert_eq!(found(&bench, RootVar::Chrome), (vec![], left));
}

/// La même clé deux fois, ou deux casses : chaque cache une seule fois.
#[test]
fn duplicated_profile_is_taken_once() {
    let bench = bench();
    let expected = bench.fill(RootVar::Chrome, "Default");
    let twice = r#"{"profile":{"info_cache":{"Default":{},"Default":{}}}}"#;
    fs::write(
        list_folder(&bench, RootVar::Chrome).join("Local State"),
        twice,
    )
    .unwrap();
    assert_eq!(found(&bench, RootVar::Chrome), (expected.clone(), vec![]));
    #[cfg(windows)]
    {
        write_list(&bench, RootVar::Chrome, &["Default", "DEFAULT"]);
        assert_eq!(found(&bench, RootVar::Chrome), (expected, vec![]));
    }
}

/// La liste contient des noms de personnes : aucun n'en sort, ni une clé refusée.
#[test]
fn no_personal_name_leaves() {
    let bench = bench();
    bench.fill(RootVar::Chrome, "Default");
    let absolute = format!("C:/{}", SECRETS[3]);
    write_list(&bench, RootVar::Chrome, &["Default", &absolute]);
    let state = list_folder(&bench, RootVar::Chrome).join("Local State");
    let whole = fs::read_to_string(&state).unwrap();
    assert!(SECRETS.iter().all(|secret| whole.contains(secret)));
    // Coupée partout où un message d'erreur pourrait citer la suite.
    for end in (0..=whole.len()).rev() {
        fs::write(&state, &whole[..end]).unwrap();
        let said = format!("{:?}", bench.env.roots(RootVar::Chrome));
        assert!(!said.contains("ecret"), "{said}");
    }
}

/// Les règles livrées des navigateurs, éprouvées partout.
fn browser_rules() -> Vec<Rule> {
    let mut rules = builtin_rules().unwrap();
    rules.retain(|rule| rule.root.is_browser());
    for rule in &mut rules {
        rule.platforms = vec![Platform::Windows, Platform::MacOs, Platform::Linux];
    }
    rules
}

/// Un profil avec, à côté de ses caches, ce qui ne doit jamais être pris.
fn full_profile(bench: &Bench, browser: RootVar) -> Vec<PathBuf> {
    let caches = bench.fill(browser, "Default");
    let profile = caches[0].parent().unwrap();
    for kept in [
        "Cookies",
        "Login Data",
        "Bookmarks",
        "History",
        "Service Worker/x",
    ] {
        let path = profile.join(kept);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }
    write_list(bench, browser, &["Default"]);
    caches.iter().map(|cache| cache.join("index")).collect()
}

/// Chaque règle trouve les caches de son navigateur, quelle que soit leur date, et rien d'autre.
#[test]
fn each_browser_rule_finds_only_its_caches() {
    let bench = bench();
    let expected = BROWSERS.map(|browser| full_profile(&bench, browser));
    // Datés d'une heure, puis de demain : pris aussi.
    let hour = Duration::from_secs(3600);
    for files in &expected {
        for (file, date) in files
            .iter()
            .zip([bench.env.now() - hour, bench.env.now() + 24 * hour])
        {
            let file = fs::File::options().write(true).open(file).unwrap();
            file.set_modified(date).unwrap();
        }
    }
    let rules = browser_rules();
    assert_eq!(rules.len(), 5);
    for rule in &rules {
        let report = scan(std::slice::from_ref(rule), &bench.env, &StdFileSystem);
        let mut found: Vec<_> = report.findings.iter().map(|f| f.path.clone()).collect();
        let rank = BROWSERS.iter().position(|b| *b == rule.root).unwrap();
        let mut wanted = expected[rank].clone();
        found.sort();
        wanted.sort();
        assert_eq!(found, wanted, "{}", rule.id.0);
        assert_eq!((report.issues, report.skipped), (vec![], vec![]));
    }
}

/// Un profil rempli comme par un vrai navigateur : index, blocs et fichiers séparés.
fn real_cache(bench: &Bench, browser: RootVar) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for cache in bench.caches(browser, "Default") {
        let names: &[&str] = if cache.ends_with("Cache") && !cache.ends_with("Code Cache") {
            &[
                "Cache_Data/a_1",
                "Cache_Data/data_0",
                "Cache_Data/index",
                "No_Vary_Search/x",
            ]
        } else {
            &[
                "js/index-dir/the-real-index",
                "js/0a_0",
                "js/index",
                "wasm/index",
            ]
        };
        for name in names {
            let file = name
                .split('/')
                .fold(cache.clone(), |path, name| path.join(name));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, name).unwrap();
            files.push(file);
        }
    }
    write_list(bench, browser, &["Default"]);
    files
}

fn only(browser: RootVar) -> Vec<Rule> {
    let mut rules = browser_rules();
    rules.retain(|rule| rule.root == browser);
    rules
}

/// Le plan montré : dans chaque dossier de cache, les index avant tout le reste.
fn plan_of(bench: &Bench, rules: &[Rule]) -> CleaningPlan {
    let report = scan(rules, &bench.env, &StdFileSystem);
    assert_eq!((&report.issues, &report.skipped), (&vec![], &vec![]));
    let volume = quarantine_volume(&bench.env, &FsQuarantine).unwrap();
    prepare(&report, volume).unwrap().plan.unwrap()
}

fn clean_all(bench: &Bench, rules: &[Rule]) -> CleanReport {
    let (plan, now) = (plan_of(bench, rules).approve(), bench.env.now());
    clean(plan, rules, &bench.env, &FsQuarantine, now, &mut |_, _| {}).unwrap()
}

/// Les cinq navigateurs, mis de côté pour de vrai dans le dossier de l'essai : tout le cache,
/// dans l'ordre montré, et rien d'autre du profil.
#[test]
fn whole_cache_is_set_aside_index_first() {
    let _guard = support::no_spawn();
    for browser in BROWSERS {
        let bench = bench();
        let kept = full_profile(&bench, browser)[0]
            .ancestors()
            .nth(2)
            .unwrap()
            .join("Cookies");
        for cache in bench.caches(browser, "Default") {
            fs::remove_file(cache.join("index")).unwrap();
        }
        let files = real_cache(&bench, browser);
        let rules = only(browser);
        let shown: Vec<PathBuf> = plan_of(&bench, &rules)
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        for cache in bench.caches(browser, "Default") {
            let inside = shown.iter().filter(|file| file.starts_with(&cache));
            let ranks: Vec<bool> = inside.map(|file| !is_cache_index(&cache, file)).collect();
            assert!(!ranks[0] && ranks.is_sorted(), "{browser:?} {ranks:?}");
        }
        let done = clean_all(&bench, &rules).report;
        let moved: Vec<PathBuf> = done.items.iter().map(|(path, _)| path.clone()).collect();
        assert_eq!(moved, shown);
        assert!(
            done.items
                .iter()
                .all(|(_, result)| *result == ItemResult::Done)
        );
        assert!(!done.has_failure());
        assert_eq!(done.items.len(), files.len());
        assert!(files.iter().all(|file| !file.exists()));
        assert!(kept.exists());
    }
}

/// Un dossier de cache sans index est dit et laissé ; l'autre dossier du profil est pris.
#[test]
fn cache_without_its_index_is_left() {
    let bench = bench();
    real_cache(&bench, RootVar::Chrome);
    let [pages, code] = &bench.caches(RootVar::Chrome, "Default")[..] else {
        panic!("deux dossiers attendus")
    };
    fs::remove_file(pages.join("Cache_Data").join("index")).unwrap();
    let report = scan(&only(RootVar::Chrome), &bench.env, &StdFileSystem);
    assert!(!report.findings.is_empty());
    assert!(
        report
            .findings
            .iter()
            .all(|found| found.path.starts_with(code))
    );
    let left: Vec<_> = report
        .skipped
        .iter()
        .map(|s| (&s.path, &s.reason))
        .collect();
    assert_eq!(
        left,
        [(
            &Some(pages.clone()),
            &SkipReason::Browser(BrowserSkip::IndexMissing)
        )]
    );
}

/// Mêmes formes acceptées que `accepts`, à partir d'un fichier.
#[test]
fn cache_folder_of_a_file() {
    let bench = bench();
    for browser in BROWSERS {
        for cache in bench.fill(browser, "Default") {
            let folder = |path: &Path| bench.env.cache_folder(browser, path);
            let usable = Some(CacheFolder {
                path: cache.clone(),
                unusable: None,
            });
            assert_eq!(folder(&cache.join("index")), usable);
            assert_eq!(folder(&cache.join("a").join("b")), usable);
            let profile = cache.parent().unwrap();
            // Le dossier lui-même, son profil, un autre dossier, ou le cache d'un autre profil.
            assert_eq!(folder(&cache), None);
            assert_eq!(folder(&profile.join("Cookies")), None);
            assert_eq!(folder(&profile.join("GPUCache").join("index")), None);
            assert_eq!(folder(&bench.base.join("root").join("index")), None);
            let gone = profile
                .with_file_name("Parti")
                .join(cache.file_name().unwrap());
            let gone = folder(&gone.join("index")).unwrap();
            assert_eq!(gone.unusable, Some(SkipReason::Absent));
            for other in BROWSERS.into_iter().filter(|other| *other != browser) {
                assert_eq!(bench.env.cache_folder(other, &cache.join("index")), None);
            }
        }
    }
    // Une autre casse que celle du disque n'est pas le dossier.
    let other_case = bench.caches(RootVar::Chrome, "default")[0].join("index");
    let folder = bench.env.cache_folder(RootVar::Chrome, &other_case);
    assert!(folder.unwrap().unusable.is_some());
    let system = bench.caches(RootVar::Chrome, "NUL")[0].join("index");
    assert_eq!(bench.env.cache_folder(RootVar::Chrome, &system), None);
}

/// Un lien à la place du dossier de cache depuis l'analyse : rien n'est pris à travers.
#[test]
fn folder_replaced_by_a_link_is_left() {
    let _guard = support::no_spawn();
    let bench = bench();
    real_cache(&bench, RootVar::Chrome);
    let rules = only(RootVar::Chrome);
    let plan = plan_of(&bench, &rules).approve();
    let pages = &bench.caches(RootVar::Chrome, "Default")[0];
    let elsewhere = bench.base.join("ailleurs");
    fs::rename(pages, &elsewhere).unwrap();
    link_dir(&elsewhere, pages);
    let now = bench.env.now();
    let done = clean(plan, &rules, &bench.env, &FsQuarantine, now, &mut |_, _| {}).unwrap();
    let left = ItemResult::CacheLeft(CacheLeft::Skipped(SkipReason::NotAFolder));
    for (path, result) in &done.report.items {
        let expected = if path.starts_with(pages) {
            &left
        } else {
            &ItemResult::Done
        };
        assert_eq!(result, expected, "{}", path.display());
    }
    assert!(elsewhere.join("Cache_Data").join("index").exists());
}

fn put_back(bench: &Bench, items: Option<&[Selector]>) -> Result<RestoreReport, ExecutionRefused> {
    restore("1", items, &bench.env, &FsQuarantine, &mut |_, _| {})
}

/// Supprime pour de bon, dans la quarantaine de l'essai, les éléments choisis.
fn delete(bench: &Bench, items: Option<&[Selector]>) {
    let mut prepared = prepare_purge("1", items, &bench.env, &FsQuarantine).unwrap();
    let plan = prepared.plan.take().unwrap();
    let report = purge(prepared, plan.approve(), &mut |_, _| {});
    assert!(!report.has_failure(), "{report:?}");
}

/// Chaque issue de ce dossier est `expected`.
fn all_in(report: &RestoreReport, folder: &Path, expected: &RestoreResult) {
    let mut items = report
        .items
        .iter()
        .filter(|item| item.origin.starts_with(folder))
        .peekable();
    assert!(items.peek().is_some());
    for item in items {
        assert_eq!(item.result, *expected, "{}", item.origin.display());
    }
}

const BACK: RestoreResult = RestoreResult::Restored { modified: false };

/// Aller et retour pour les cinq navigateurs : chaque fichier revient avec son contenu.
#[test]
fn whole_cache_comes_back() {
    let _guard = support::no_spawn();
    for browser in BROWSERS {
        let bench = bench();
        let files = real_cache(&bench, browser);
        let before: Vec<Vec<u8>> = files.iter().map(|file| fs::read(file).unwrap()).collect();
        assert!(!clean_all(&bench, &only(browser)).has_failure());
        let report = put_back(&bench, None).unwrap();
        assert!(!report.has_failure(), "{browser:?} {report:?}");
        assert_eq!(report.items.len(), files.len());
        for cache in bench.caches(browser, "Default") {
            let inside = report
                .items
                .iter()
                .filter(|item| item.origin.starts_with(&cache));
            let ranks: Vec<bool> = inside
                .map(|item| is_cache_index(&cache, &item.origin))
                .collect();
            assert!(ranks.is_sorted() && ranks.ends_with(&[true]), "{ranks:?}");
        }
        for (file, before) in files.iter().zip(before) {
            assert_eq!(fs::read(file).unwrap(), before);
        }
    }
}

/// Navigateur rouvert : son nouvel index reste intact, l'ancien cache reste de côté entier, et
/// se supprime. L'autre dossier du profil revient.
#[test]
fn rebuilt_cache_is_never_mixed() {
    let _guard = support::no_spawn();
    let bench = bench();
    real_cache(&bench, RootVar::Chrome);
    clean_all(&bench, &only(RootVar::Chrome));
    let [pages, code] = &bench.caches(RootVar::Chrome, "Default")[..] else {
        panic!("deux dossiers attendus")
    };
    let index = pages.join("Cache_Data").join("index");
    fs::write(&index, b"nouveau").unwrap();
    let report = put_back(&bench, None).unwrap();
    all_in(
        &report,
        pages,
        &RestoreResult::CacheLeft(CacheLeft::Rebuilt),
    );
    all_in(&report, code, &BACK);
    assert!(report.has_failure());
    assert_eq!(fs::read(&index).unwrap(), b"nouveau");
    assert_eq!(fs::read_dir(pages.join("Cache_Data")).unwrap().count(), 1);
    delete(&bench, None);
    assert_eq!(fs::read(&index).unwrap(), b"nouveau");
}

/// Deux mises de côté du même cache : la seconde seule peut revenir.
#[test]
fn only_the_newest_copy_of_a_cache_comes_back() {
    let _guard = support::no_spawn();
    let bench = bench();
    for _ in 0..2 {
        real_cache(&bench, RootVar::Chrome);
        assert!(!clean_all(&bench, &only(RootVar::Chrome)).has_failure());
    }
    let report = put_back(&bench, None).unwrap();
    let refused = RestoreResult::CacheLeft(CacheLeft::Newer);
    assert!(
        report.items.iter().all(|item| item.result == refused),
        "{report:?}"
    );
    let report = restore("2", None, &bench.env, &FsQuarantine, &mut |_, _| {}).unwrap();
    assert!(!report.has_failure(), "{report:?}");
}

/// Après une suppression partielle : la remise est refusée, le reste se supprime.
#[test]
fn partly_deleted_cache_can_only_be_deleted() {
    let _guard = support::no_spawn();
    let bench = bench();
    real_cache(&bench, RootVar::Edge);
    clean_all(&bench, &only(RootVar::Edge));
    // L'élément 0 est le premier index du premier dossier.
    delete(&bench, Some(&[Selector::Item(1)]));
    let report = put_back(&bench, None).unwrap();
    let refused = RestoreResult::CacheLeft(CacheLeft::PartlyPurged);
    let left = report
        .items
        .iter()
        .filter(|item| item.result == refused)
        .count();
    assert_eq!(left, 3);
    assert_eq!(
        report
            .items
            .iter()
            .filter(|item| item.result == BACK)
            .count(),
        4
    );
    delete(&bench, None);
    let files = bench.env.quarantine().join("1").join("files");
    assert_eq!(fs::read_dir(files).unwrap().count(), 0);
}

/// Dossier de cache ou profil disparu ou devenu un lien : rien n'est recréé ni écrit à travers.
#[test]
fn folder_no_longer_accepted_gets_nothing_back() {
    let _guard = support::no_spawn();
    for reason in [SkipReason::Absent, SkipReason::NotAFolder] {
        let bench = bench();
        real_cache(&bench, RootVar::Vivaldi);
        clean_all(&bench, &only(RootVar::Vivaldi));
        let caches = bench.caches(RootVar::Vivaldi, "Default");
        let profile = caches[0].parent().unwrap();
        let elsewhere = bench.base.join("ailleurs");
        fs::rename(profile, &elsewhere).unwrap();
        if reason == SkipReason::NotAFolder {
            link_dir(&elsewhere, profile);
        }
        let report = put_back(&bench, None).unwrap();
        let left = RestoreResult::CacheLeft(CacheLeft::Skipped(reason));
        assert!(
            report.items.iter().all(|item| item.result == left),
            "{report:?}"
        );
        assert_eq!(
            fs::read_dir(elsewhere.join("Cache").join("Cache_Data"))
                .unwrap()
                .count(),
            0
        );
    }
}

/// Une partie nommée : refusée avant toute action.
#[test]
fn part_of_a_cache_is_refused() {
    let bench = bench();
    real_cache(&bench, RootVar::Brave);
    clean_all(&bench, &only(RootVar::Brave));
    let refused = put_back(&bench, Some(&[Selector::Item(0)])).unwrap_err();
    assert!(matches!(refused, ExecutionRefused::PartialCache(rule) if rule.0 == "brave.cache"));
    let files = bench.env.quarantine().join("1").join("files");
    assert_eq!(fs::read_dir(files).unwrap().count(), 8);
    let whole = Selector::Rule("brave.cache".into());
    assert!(!put_back(&bench, Some(&[whole])).unwrap().has_failure());
}
