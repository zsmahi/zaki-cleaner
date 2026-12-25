//! La démonstration ne sort pas de son dossier, et montre ce qu'elle promet.

mod support;

use support::world;
use zaki_application::{
    Environment, SkipReason, list, prepare, prepare_purge, quarantine_volume, rules_for, scan,
};
use zaki_domain::RootVar;
use zaki_infra::{FsQuarantine, StdFileSystem};

#[test]
fn every_root_is_inside_the_demo_folder() {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let env = world::create(&base, 1024).unwrap();
    let mut roots = vec![env.quarantine_dir().unwrap(), env.home_dir().unwrap()];
    for var in RootVar::ALL {
        roots.extend(env.allowed_roots(var));
        roots.extend(env.reserved(var));
        roots.extend(env.resolve(var).ok());
    }
    assert!(roots.len() >= 4, "{roots:?}");
    for root in roots {
        assert!(root.starts_with(&base), "{}", root.display());
    }
}

/// Des fichiers à nettoyer, un trop récent, une mise de côté ancienne dont deux modifiés.
#[test]
fn demo_shows_what_the_plan_promises() {
    let dir = tempfile::tempdir().unwrap();
    let env = world::create(dir.path(), 1024).unwrap();
    let rules = rules_for(env.platform()).unwrap();
    let report = scan(&rules, &env, &StdFileSystem);
    assert_eq!(report.issues, []);
    let count = |rule: &str| {
        let of_rule = |finding: &&zaki_domain::Finding| finding.rule_id.0 == rule;
        report.findings.iter().filter(of_rule).count()
    };
    assert_eq!(count("temp.user"), 61);
    if cfg!(windows) {
        assert_eq!((count("npm.cache"), count("vscode.vsix")), (90, 2));
        let skipped: Vec<_> = report
            .skipped
            .iter()
            .map(|s| (&*s.rule_id.0, &s.reason))
            .collect();
        let moved = SkipReason::Moved {
            variable: "PIP_CACHE_DIR",
        };
        assert!(
            skipped.contains(&("nuget.http", &SkipReason::Absent)),
            "{skipped:?}"
        );
        assert!(skipped.contains(&("pip.http", &moved)), "{skipped:?}");
    }
    let volume = quarantine_volume(&env, &FsQuarantine).unwrap();
    assert!(prepare(&report, volume).unwrap().plan.is_ok());

    let listing = list(&env, &FsQuarantine).unwrap();
    assert!(!listing.has_failure());
    assert_eq!(listing.executions.len(), 1);
    assert_eq!(listing.executions[0].days, Some(41));
    // Préparée seulement, puis abandonnée : rien n'est détruit.
    let purge = prepare_purge("1", None, &env, &FsQuarantine).unwrap();
    let plan = purge.plan.as_ref().unwrap();
    assert_eq!(plan.entries().len(), 18);
    assert_eq!(plan.entries().iter().filter(|e| e.modified).count(), 2);
}
