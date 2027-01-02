//! Cas d'usage Scanner : parcours en lecture seule, rien n'est modifié.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use zaki_domain::{
    Cause, Detail, EvaluationIssue, Finding, InvalidProtectedPath, Rule, RuleId, evaluate,
    is_cache_index, lacks_cache_index,
};

use crate::ports::{Environment, FileSystem, Visited};
use crate::tools::maybe_open;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueKind {
    PermissionDenied,
    Vanished,
    RootNotAllowed,
    ProtectedRoot,
    InvalidProtectedPath(InvalidProtectedPath),
    UnresolvedRoot,
    Evaluation(EvaluationIssue),
    /// La règle est écartée, les autres continuent : pas une racine refusée.
    Skipped(SkipReason),
    Other(Detail),
}

/// Pourquoi une règle de cache est écartée.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipReason {
    /// Dossier absent : outil non installé, ou cache jamais rempli.
    Absent,
    /// Une variable d'environnement mène ailleurs.
    Moved {
        variable: &'static str,
    },
    /// Un lien, une jonction ou un fichier dans la partie fixe du chemin.
    NotAFolder,
    Unreadable(Detail),
    /// Propre à un navigateur.
    Browser(BrowserSkip),
}

/// Pourquoi un navigateur, un de ses profils ou un de ses dossiers de cache est laissé.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum BrowserSkip {
    /// Navigateur ouvert : rien n'y est lu.
    BrowserOpen,
    /// Liste des processus illisible : le navigateur est peut-être ouvert.
    ProcessesUnreadable,
    /// Liste des profils d'un navigateur inutilisable.
    ProfileList(ProfileListProblem),
    /// Profils que la liste range hors de l'emplacement fixe. Un nombre, jamais un nom.
    ProfilesElsewhere(usize),
    /// Dossiers qui ont un cache sans être dans la liste.
    ProfilesUnlisted(usize),
    /// Un dossier de cache a des fichiers sans index : format inconnu, ou déjà pris en partie.
    IndexMissing,
}

/// Ce qui ne va pas dans la liste des profils, sans rien citer de son contenu.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProfileListProblem {
    Absent,
    Unreadable(Detail),
    /// Un lien ou un dossier à la place du fichier.
    Replaced,
    TooBig,
    Empty,
    UnknownFormat,
    /// Trop de profils.
    TooLong,
}

/// Règle écartée, en tout ou pour un seul de ses dossiers ; toujours signalée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRule {
    pub rule_id: RuleId,
    pub path: Option<PathBuf>,
    pub reason: SkipReason,
}

/// Problème : signalé pendant le scan, sans l'arrêter.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ScanIssue {
    pub path: Option<PathBuf>,
    pub kind: IssueKind,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanReport {
    pub findings: Vec<Finding>,
    pub issues: Vec<ScanIssue>,
    /// Dans l'ordre des règles.
    pub skipped: Vec<SkippedRule>,
}

impl ScanReport {
    /// Estimation de l'espace qu'une action libérerait. Un fichier compte une
    /// fois ; s'il a des liens physiques hors des chemins trouvés, il compte zéro.
    pub fn reclaimable_size(&self) -> u64 {
        let mut groups: BTreeMap<_, (u64, Option<u64>, BTreeSet<&Path>)> = BTreeMap::new();
        for finding in &self.findings {
            let identity = &finding.identity;
            groups
                .entry((identity.volume, identity.file))
                .or_insert((identity.size, finding.link_count, BTreeSet::new()))
                .2
                .insert(&finding.path);
        }
        groups
            .values()
            .filter(|(_, links, paths)| links.is_none_or(|n| n <= paths.len() as u64))
            .map(|(size, _, _)| size)
            .sum()
    }

    /// Vrai si une racine a été écartée avant tout parcours : la CLI sort alors en code 1.
    pub fn has_refused_root(&self) -> bool {
        self.issues.iter().any(|issue| {
            matches!(
                issue.kind,
                IssueKind::RootNotAllowed
                    | IssueKind::ProtectedRoot
                    | IssueKind::InvalidProtectedPath(_)
                    | IssueKind::UnresolvedRoot
            )
        })
    }
}

pub fn scan(rules: &[Rule], env: &dyn Environment, fs: &dyn FileSystem) -> ScanReport {
    let mut report = ScanReport::default();
    // Ne s'arrête jamais : le rapport est complet.
    let _ = scan_into(&mut report, rules, env, fs, &mut |_, _| {
        ControlFlow::Continue(())
    });
    report
}

/// Comme `scan`, en appelant `watch` au début de chaque règle puis à chaque entrée, avec
/// la règle et le nombre de fichiers vus depuis le début. `watch` arrête l'analyse en
/// rendant `Break` ; rien n'en sort alors, donc aucun plan.
pub fn scan_while(
    rules: &[Rule],
    env: &dyn Environment,
    fs: &dyn FileSystem,
    watch: &mut dyn FnMut(&Rule, usize) -> ControlFlow<()>,
) -> Option<ScanReport> {
    let mut report = ScanReport::default();
    scan_into(&mut report, rules, env, fs, watch)
        .is_continue()
        .then_some(report)
}

fn scan_into(
    report: &mut ScanReport,
    rules: &[Rule],
    env: &dyn Environment,
    fs: &dyn FileSystem,
    watch: &mut dyn FnMut(&Rule, usize) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let mut seen = 0;
    // Dossiers de cache de navigateur parcourus : leur index passe en premier.
    let mut folders = BTreeSet::new();
    // Un seul instant pour tout le scan.
    let now = env.now();
    // Sans liste protégée valide, aucune racine n'est parcourue.
    let protected = match env.protected_paths() {
        Ok(protected) => protected,
        Err(invalid) => {
            report.issues.push(ScanIssue {
                path: None,
                kind: IssueKind::InvalidProtectedPath(invalid),
            });
            return ControlFlow::Continue(());
        }
    };
    let platform = env.platform();
    for rule in rules.iter().filter(|r| r.platforms.contains(&platform)) {
        watch(rule, seen)?;
        if let Some(reason) = maybe_open(rule, env) {
            report.skipped.push(SkippedRule {
                rule_id: rule.id.clone(),
                path: None,
                reason,
            });
            continue;
        }
        let before = (
            report.findings.len(),
            report.issues.len(),
            report.skipped.len(),
        );
        let mut roots = env.roots(rule.root).into_iter();
        // Relu avant chaque dossier, et après le dernier.
        loop {
            // Ouvert depuis : plus rien n'y est lu, et la règle entière est écartée. Un seul
            // profil trouvé avant ne dirait pas la taille du cache.
            if let Some(reason) = maybe_open(rule, env) {
                report.findings.truncate(before.0);
                report.issues.truncate(before.1);
                report.skipped.truncate(before.2);
                report.skipped.push(SkippedRule {
                    rule_id: rule.id.clone(),
                    path: None,
                    reason,
                });
                break;
            }
            let Some(root) = roots.next() else { break };
            let root = match root {
                Ok(root) => root,
                Err(ScanIssue {
                    path,
                    kind: IssueKind::Skipped(reason),
                }) => {
                    report.skipped.push(SkippedRule {
                        rule_id: rule.id.clone(),
                        path,
                        reason,
                    });
                    continue;
                }
                Err(issue) => {
                    report.issues.push(issue);
                    continue;
                }
            };
            let accepted = env.accepts(rule.root, &root);
            // Un cache de profil peut disparaître pendant l'analyse : les autres continuent.
            if !accepted && rule.root.is_browser() {
                report.skipped.push(SkippedRule {
                    rule_id: rule.id.clone(),
                    path: Some(root),
                    reason: SkipReason::Unreadable(Cause::ChangedDuringScan.into()),
                });
                continue;
            }
            if !accepted {
                report.issues.push(ScanIssue {
                    path: Some(root),
                    kind: IssueKind::RootNotAllowed,
                });
                continue;
            }
            if !protected.allows_root(&root) {
                report.issues.push(ScanIssue {
                    path: Some(root),
                    kind: IssueKind::ProtectedRoot,
                });
                continue;
            }
            let start = report.findings.len();
            let mut state = ControlFlow::Continue(());
            // Écarté avant toute lecture, sauf un défaut à signaler : `evaluate` le dira.
            let can_skip = |path: &Path, latest| {
                !rule.root.takes(&root, path)
                    || protected.allows_target(path) && rule.too_recent(latest, now) == Ok(true)
            };
            fs.visit(&root, &can_skip, &mut |entry| {
                match entry {
                    Visited::Other => {}
                    Visited::Recent => seen += 1,
                    Visited::Read(Ok(candidate)) if !rule.root.takes(&root, &candidate.path) => {
                        seen += 1;
                    }
                    Visited::Read(Ok(candidate)) => {
                        seen += 1;
                        match evaluate(rule, &candidate, &protected, now) {
                            Ok(Some(finding)) => report.findings.push(finding),
                            Ok(None) => {}
                            Err(issue) => report.issues.push(ScanIssue {
                                path: Some(candidate.path),
                                kind: IssueKind::Evaluation(issue),
                            }),
                        }
                    }
                    Visited::Read(Err(issue)) => report.issues.push(issue),
                }
                state = watch(rule, seen);
                state
            });
            state?;
            if rule.root.is_browser() {
                let found = report.findings[start..].iter();
                if lacks_cache_index(&root, found.map(|finding| finding.path.as_path())) {
                    report.findings.truncate(start);
                    report.skipped.push(SkippedRule {
                        rule_id: rule.id.clone(),
                        path: Some(root),
                        reason: SkipReason::Browser(BrowserSkip::IndexMissing),
                    });
                } else {
                    folders.insert(root);
                }
            }
        }
    }
    // Ordre total : (rule_id, path), puis l'identité si un chemin revient. Les fichiers d'un
    // dossier de cache de navigateur se suivent, son index d'abord.
    report.findings.sort_by_cached_key(|finding| {
        let folder = finding.path.ancestors().find(|a| folders.contains(*a));
        let index = folder.is_some_and(|folder| is_cache_index(folder, &finding.path));
        let id = &finding.identity;
        (
            finding.rule_id.clone(),
            folder.map(Path::to_path_buf),
            !index,
            finding.path.clone(),
            (id.volume, id.file, id.size, id.modified),
        )
    });
    // Ordre (path, kind) : indépendant de l'ordre du parcours.
    report.issues.sort();
    ControlFlow::Continue(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{TooRecent, Visitor};
    use std::cell::Cell;
    use std::time::{Duration, SystemTime};
    use zaki_domain::{
        Candidate, Platform, ProposedAction, ProtectedPaths, RiskLevel, RootVar, RuleId,
        TargetIdentity,
    };

    const DAY: u64 = 24 * 60 * 60;

    /// Chemin de test absolu : `/tmp` sous Unix, `C:\tmp` sous Windows.
    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', "\\")).into()
        } else {
            path.into()
        }
    }

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    fn rule(platform: Platform) -> Rule {
        Rule {
            id: RuleId("temp.user".into()),
            version: 1,
            platforms: vec![platform],
            root: RootVar::UserTemp,
            min_age: Duration::from_secs(7 * DAY),
            risk: RiskLevel::Low,
            action: ProposedAction::Quarantine,
            explanation: [
                "Fichiers temporaires âgés d'au moins 7 jours.".into(),
                "Temporary files.".into(),
            ],
            used_by: Vec::new(),
        }
    }

    struct FakeEnv {
        root: PathBuf,
        allowed: Vec<PathBuf>,
        protected_exact: Vec<PathBuf>,
        unresolved: bool,
    }

    impl crate::Processes for FakeEnv {
        fn names(&self) -> std::io::Result<Vec<String>> {
            Ok(Vec::new())
        }
    }

    impl Environment for FakeEnv {
        fn platform(&self) -> Platform {
            Platform::Linux
        }
        fn resolve(&self, _var: RootVar) -> Result<PathBuf, ScanIssue> {
            if self.unresolved {
                return Err(ScanIssue {
                    path: None,
                    kind: IssueKind::UnresolvedRoot,
                });
            }
            Ok(self.root.clone())
        }
        fn allowed_roots(&self, _var: RootVar) -> Vec<PathBuf> {
            self.allowed.clone()
        }
        fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
            self.allowed_roots(var)
        }
        fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
            ProtectedPaths::new(self.protected_exact.clone(), vec![abs("/home/z/Documents")])
        }
        fn now(&self) -> SystemTime {
            now()
        }
        fn quarantine_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
            unreachable!("le scan ne touche pas la quarantaine")
        }
        fn home_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
            unreachable!("le scan ne touche pas la quarantaine")
        }
    }

    /// Racine résolue `root`, liste blanche `allowed`, chemins protégés usuels.
    fn env(root: &str, allowed: &[&str]) -> FakeEnv {
        FakeEnv {
            root: abs(root),
            allowed: allowed.iter().map(|p| abs(p)).collect(),
            protected_exact: vec![abs("/"), abs("/home/z")],
            unresolved: false,
        }
    }

    /// Écarte ce qu'on lui dit trop récent. Compte ses appels : un parcours interdit doit
    /// rester à zéro.
    #[derive(Default)]
    struct FakeFs {
        entries: Vec<Result<Candidate, ScanIssue>>,
        calls: Cell<usize>,
        /// Entrées données avant l'arrêt.
        given: Cell<usize>,
        /// Fichiers trop récents, laissés sans être lus.
        left: Cell<usize>,
    }

    impl FileSystem for FakeFs {
        fn visit(&self, _root: &Path, too_recent: TooRecent, visitor: Visitor) {
            self.calls.set(self.calls.get() + 1);
            for entry in &self.entries {
                self.given.set(self.given.get() + 1);
                let recent = entry.as_ref().is_ok_and(|file| {
                    too_recent(&file.path, file.identity.modified.max(file.changed))
                });
                let entry = if recent {
                    self.left.set(self.left.get() + 1);
                    Visited::Recent
                } else {
                    Visited::Read(entry.clone())
                };
                if visitor(entry).is_break() {
                    return;
                }
            }
        }
    }

    fn file(path: &str, days_ago: u64, file_id: u128, link_count: Option<u64>) -> Candidate {
        let date = now() - Duration::from_secs(days_ago * DAY);
        Candidate {
            path: abs(path),
            identity: TargetIdentity {
                volume: 1,
                file: file_id,
                size: 10,
                modified: date,
            },
            changed: date,
            link_count,
            allocated: Some(10),
            owned_by_user: true,
        }
    }

    fn kinds(report: &ScanReport) -> Vec<IssueKind> {
        report.issues.iter().map(|i| i.kind.clone()).collect()
    }

    /// Arrêtée au milieu d'un dossier : le parcours cesse là, et aucun rapport n'en sort.
    #[test]
    fn stopped_scan_gives_no_report() {
        let fs = FakeFs {
            entries: (0..100)
                .map(|n| Ok(file(&format!("/tmp/{n}"), 30, n, Some(1))))
                .collect(),
            ..FakeFs::default()
        };
        let stop_at_7 = &mut |_: &Rule, seen| {
            if seen == 7 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let rules = [rule(Platform::Linux), rule(Platform::Linux)];
        let env = env("/tmp", &["/tmp"]);
        assert_eq!(scan_while(&rules, &env, &fs, stop_at_7), None);
        assert_eq!((fs.calls.get(), fs.given.get()), (1, 7));
    }

    /// Suivie jusqu'au bout : même rapport que `scan`, chaque fichier compté une fois, ceux
    /// qui sont trop récents compris.
    #[test]
    fn watched_scan_gives_the_same_report() {
        let fs = FakeFs {
            entries: vec![
                Ok(file("/tmp/a", 30, 1, Some(1))),
                Ok(file("/tmp/b", 1, 2, Some(1))),
                Err(ScanIssue {
                    path: Some(abs("/tmp/c")),
                    kind: IssueKind::Vanished,
                }),
            ],
            ..FakeFs::default()
        };
        let rules = [rule(Platform::Linux)];
        let env = env("/tmp", &["/tmp"]);
        let mut steps = Vec::new();
        let watched = scan_while(&rules, &env, &fs, &mut |rule, seen| {
            steps.push((rule.id.0.clone(), seen));
            ControlFlow::Continue(())
        });
        assert_eq!(watched, Some(scan(&rules, &env, &fs)));
        let seen: Vec<usize> = steps.iter().map(|(_, seen)| *seen).collect();
        assert_eq!(seen, [0, 1, 2, 2]);
        // « b », vu deux fois : à l'analyse suivie, puis à l'autre.
        assert_eq!(fs.left.get(), 2);
        assert!(steps.iter().all(|(rule, _)| rule == "temp.user"));
    }

    /// Une règle à plusieurs racines : celle qui est écartée ou refusée n'arrête pas les autres.
    #[test]
    fn each_root_of_a_rule_stands_alone() {
        struct Several(FakeEnv);
        impl crate::Processes for Several {
            fn names(&self) -> std::io::Result<Vec<String>> {
                self.0.names()
            }
        }

        impl Environment for Several {
            fn platform(&self) -> Platform {
                self.0.platform()
            }
            fn resolve(&self, _: RootVar) -> Result<PathBuf, ScanIssue> {
                unreachable!("les racines viennent de `roots`")
            }
            fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
                self.0.allowed_roots(var)
            }
            fn roots(&self, _: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
                let skipped = ScanIssue {
                    path: Some(abs("/lien")),
                    kind: IssueKind::Skipped(SkipReason::NotAFolder),
                };
                vec![Err(skipped), Ok(abs("/hors-liste")), Ok(abs("/tmp"))]
            }
            fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
                self.0.reserved(var)
            }
            fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
                self.0.protected_paths()
            }
            fn now(&self) -> SystemTime {
                self.0.now()
            }
            fn quarantine_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.0.quarantine_dir()
            }
            fn home_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.0.home_dir()
            }
        }
        let fs = FakeFs {
            entries: vec![Ok(file("/tmp/a", 30, 1, Some(1)))],
            ..FakeFs::default()
        };
        let env = Several(env("/tmp", &["/tmp"]));
        let report = scan(&[rule(Platform::Linux)], &env, &fs);
        assert_eq!((report.findings.len(), fs.calls.get()), (1, 1));
        assert_eq!(kinds(&report), vec![IssueKind::RootNotAllowed]);
        let skipped: Vec<_> = report
            .skipped
            .iter()
            .map(|s| (&s.path, &s.reason))
            .collect();
        assert_eq!(skipped, [(&Some(abs("/lien")), &SkipReason::NotAFolder)]);
    }

    /// Ouvert pendant l'analyse : les profils suivants ne sont pas lus, et ce qui était trouvé
    /// est abandonné, mais rien de ce qu'une autre règle a trouvé ou signalé. Un cache
    /// disparu, lui, n'écarte que lui-même.
    #[test]
    fn browser_opened_or_changed_during_the_scan() {
        struct Changing {
            env: FakeEnv,
            /// Relevés des processus avant l'ouverture.
            closed_for: Cell<usize>,
        }
        impl crate::Processes for Changing {
            fn names(&self) -> std::io::Result<Vec<String>> {
                let left = self.closed_for.get();
                self.closed_for.set(left.saturating_sub(1));
                Ok(if left == 0 {
                    vec!["chrome.exe".into()]
                } else {
                    vec![]
                })
            }
        }
        impl Environment for Changing {
            fn platform(&self) -> Platform {
                self.env.platform()
            }
            fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
                self.env.resolve(var)
            }
            fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
                self.env.allowed_roots(var)
            }
            fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
                if !var.is_browser() {
                    let skipped = ScanIssue {
                        path: Some(abs("/lien")),
                        kind: IssueKind::Skipped(SkipReason::NotAFolder),
                    };
                    return vec![Err(skipped), self.env.resolve(var)];
                }
                ["/a", "/disparu", "/b"].map(|root| Ok(abs(root))).into()
            }
            fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
                self.env.reserved(var)
            }
            fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
                self.env.protected_paths()
            }
            fn now(&self) -> SystemTime {
                self.env.now()
            }
            fn quarantine_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.env.quarantine_dir()
            }
            fn home_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.env.home_dir()
            }
        }
        let mut browser = rule(Platform::Linux);
        browser.root = RootVar::Chrome;
        browser.used_by = vec!["chrome.exe".into()];
        browser.id = RuleId("chrome.cache".into());
        let rules = [rule(Platform::Linux), browser];
        let vanished = ScanIssue {
            path: Some(abs("/a/y")),
            kind: IssueKind::Vanished,
        };
        // Un relevé avant la liste des profils, un avant chacun des trois dossiers, un après.
        for (closed_for, walked) in [(1, 0), (2, 1), (3, 1), (4, 2), (5, 2)] {
            let fs = FakeFs {
                entries: vec![Ok(file("/a/index", 30, 1, Some(1))), Err(vanished.clone())],
                ..FakeFs::default()
            };
            let env = Changing {
                env: env("/a", &["/a", "/b"]),
                closed_for: Cell::new(closed_for),
            };
            let report = scan(&rules, &env, &fs);
            // L'autre règle, passée avant, a parcouru son dossier.
            assert_eq!(fs.calls.get(), 1 + walked, "{closed_for}");
            assert!(!report.has_refused_root());
            let found: Vec<_> = report.findings.iter().map(|f| &*f.rule_id.0).collect();
            let left: Vec<_> = report
                .skipped
                .iter()
                .map(|s| (&*s.rule_id.0, &s.reason))
                .collect();
            assert_eq!(left[0], ("temp.user", &SkipReason::NotAFolder));
            if closed_for < 5 {
                assert_eq!(found, ["temp.user"], "{closed_for}");
                assert_eq!(report.issues, std::slice::from_ref(&vanished));
                assert_eq!(
                    left[1..],
                    [(
                        "chrome.cache",
                        &SkipReason::Browser(BrowserSkip::BrowserOpen)
                    )]
                );
            } else {
                assert_eq!(found, ["chrome.cache", "chrome.cache", "temp.user"]);
                assert_eq!(report.issues.len(), 3);
                assert!(
                    matches!(left[1..], [("chrome.cache", SkipReason::Unreadable(_))]),
                    "{left:?}"
                );
            }
        }
    }

    /// Navigateur ouvert, processus illisibles, ou règle qui n'en nomme aucun : ni sa liste de
    /// profils ni ses dossiers ne sont demandés. Les autres règles continuent.
    #[test]
    fn open_browser_is_left_before_anything_is_read() {
        struct Watched(FakeEnv, Option<Vec<String>>);
        impl crate::Processes for Watched {
            fn names(&self) -> std::io::Result<Vec<String>> {
                self.1.clone().ok_or(std::io::ErrorKind::Other.into())
            }
        }
        impl Environment for Watched {
            fn platform(&self) -> Platform {
                self.0.platform()
            }
            fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
                assert!(!var.is_browser(), "lu : {var:?}");
                self.0.resolve(var)
            }
            fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
                assert!(!var.is_browser(), "lu : {var:?}");
                self.0.allowed_roots(var)
            }
            fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
                self.allowed_roots(var)
            }
            fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
                self.0.protected_paths()
            }
            fn now(&self) -> SystemTime {
                self.0.now()
            }
            fn quarantine_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.0.quarantine_dir()
            }
            fn home_dir(&self) -> Result<PathBuf, crate::QuarantineRefused> {
                self.0.home_dir()
            }
        }
        let open = || Some(vec!["explorer.exe".into(), "CHROME.EXE".into()]);
        let cases = [
            (
                open(),
                vec!["chrome.exe"],
                SkipReason::Browser(BrowserSkip::BrowserOpen),
            ),
            (
                None,
                vec!["chrome.exe"],
                SkipReason::Browser(BrowserSkip::ProcessesUnreadable),
            ),
            (
                open(),
                vec![],
                SkipReason::Browser(BrowserSkip::ProcessesUnreadable),
            ),
        ];
        for (processes, programs, expected) in cases {
            let mut browser = rule(Platform::Linux);
            browser.id = RuleId("chrome.cache".into());
            browser.root = RootVar::Chrome;
            browser.min_age = Duration::ZERO;
            browser.used_by = programs.into_iter().map(String::from).collect();
            let fs = FakeFs {
                entries: vec![Ok(file("/tmp/a", 30, 1, Some(1)))],
                ..FakeFs::default()
            };
            let env = Watched(env("/tmp", &["/tmp"]), processes);
            let report = scan(&[browser, rule(Platform::Linux)], &env, &fs);
            let left: Vec<_> = report
                .skipped
                .iter()
                .map(|s| (&s.path, &s.reason))
                .collect();
            assert_eq!(left, [(&None, &expected)]);
            assert_eq!((report.findings.len(), fs.calls.get()), (1, 1));
            assert!(!report.has_refused_root());
        }
    }

    #[test]
    fn unlisted_root_is_refused_and_not_walked() {
        let fs = FakeFs::default();
        let report = scan(
            &[rule(Platform::Linux)],
            &env("/data/photos", &["/tmp"]),
            &fs,
        );
        assert_eq!(kinds(&report), vec![IssueKind::RootNotAllowed]);
        assert!(report.has_refused_root());
        assert_eq!(fs.calls.get(), 0);
    }

    #[test]
    fn root_match_is_exact() {
        let fs = FakeFs::default();
        let report = scan(&[rule(Platform::Linux)], &env("/TMP", &["/tmp"]), &fs);
        assert_eq!(kinds(&report), vec![IssueKind::RootNotAllowed]);
        assert_eq!(fs.calls.get(), 0);
    }

    #[test]
    fn protected_root_is_refused_and_not_walked() {
        let fs = FakeFs::default();
        let report = scan(
            &[rule(Platform::Linux)],
            &env("/home/z", &["/tmp", "/home/z"]),
            &fs,
        );
        assert_eq!(kinds(&report), vec![IssueKind::ProtectedRoot]);
        assert!(report.has_refused_root());
        assert_eq!(fs.calls.get(), 0);
    }

    #[test]
    fn invalid_protected_list_refuses_scan() {
        let fs = FakeFs::default();
        let mut env = env("/tmp", &["/tmp"]);
        env.protected_exact.push(PathBuf::from("home/z"));
        let report = scan(&[rule(Platform::Linux)], &env, &fs);
        assert_eq!(
            kinds(&report),
            vec![IssueKind::InvalidProtectedPath(InvalidProtectedPath(
                "home/z".into()
            ))]
        );
        assert!(report.has_refused_root());
        assert_eq!(fs.calls.get(), 0);
    }

    #[test]
    fn findings_are_sorted() {
        let fs = FakeFs {
            entries: vec![
                Ok(file("/tmp/b", 8, 2, Some(1))),
                Ok(file("/tmp/a", 8, 1, Some(1))),
            ],
            ..FakeFs::default()
        };
        let report = scan(&[rule(Platform::Linux)], &env("/tmp", &["/tmp"]), &fs);
        let paths: Vec<_> = report.findings.iter().map(|f| f.path.clone()).collect();
        assert_eq!(paths, vec![abs("/tmp/a"), abs("/tmp/b")]);
        assert_eq!(fs.calls.get(), 1);
    }

    #[test]
    fn issue_does_not_stop_scan() {
        let denied = ScanIssue {
            path: Some(abs("/tmp/locked")),
            kind: IssueKind::PermissionDenied,
        };
        let fs = FakeFs {
            entries: vec![Err(denied), Ok(file("/tmp/a", 8, 1, Some(1)))],
            ..FakeFs::default()
        };
        let report = scan(&[rule(Platform::Linux)], &env("/tmp", &["/tmp"]), &fs);
        assert_eq!(kinds(&report), vec![IssueKind::PermissionDenied]);
        assert_eq!(report.findings.len(), 1);
    }

    #[test]
    fn evaluation_issue_is_reported() {
        let mut future = file("/tmp/future", 8, 1, Some(1));
        future.identity.modified = now() + Duration::from_secs(DAY);
        let fs = FakeFs {
            entries: vec![Ok(future), Ok(file("/tmp/a", 8, 2, Some(1)))],
            ..FakeFs::default()
        };
        let report = scan(&[rule(Platform::Linux)], &env("/tmp", &["/tmp"]), &fs);
        assert_eq!(
            report.issues,
            vec![ScanIssue {
                path: Some(abs("/tmp/future")),
                kind: IssueKind::Evaluation(EvaluationIssue::FutureTimestamp),
            }]
        );
        assert_eq!(report.findings.len(), 1);
    }

    /// Un défaut (cible protégée, date future) reste signalé, si récent que soit le fichier.
    #[test]
    fn recent_file_with_a_defect_is_read_and_reported() {
        let mut future = file("/tmp/future", 1, 1, Some(1));
        future.changed = now() + Duration::from_secs(1);
        let guarded = file("/home/z/Documents/a", 1, 2, Some(1));
        let fs = FakeFs {
            entries: vec![Ok(future), Ok(guarded)],
            ..FakeFs::default()
        };
        let report = scan(&[rule(Platform::Linux)], &env("/tmp", &["/tmp"]), &fs);
        assert_eq!(
            kinds(&report),
            [
                IssueKind::Evaluation(EvaluationIssue::ProtectedTarget),
                IssueKind::Evaluation(EvaluationIssue::FutureTimestamp),
            ]
        );
        assert_eq!(fs.left.get(), 0);
    }

    #[test]
    fn report_order_does_not_depend_on_walk_order() {
        let issue = |name: &str| {
            Err(ScanIssue {
                path: Some(abs(name)),
                kind: IssueKind::Vanished,
            })
        };
        let entries = vec![
            issue("/tmp/y"),
            Ok(file("/tmp/b", 8, 2, Some(1))),
            Ok(file("/tmp/c", 8, 4, Some(1))),
            issue("/tmp/x"),
            Ok(file("/tmp/a", 8, 1, Some(1))),
            Ok(file("/tmp/c", 8, 3, Some(1))),
        ];
        let reversed = entries.iter().rev().cloned().collect();
        let env = env("/tmp", &["/tmp"]);
        let rules = [rule(Platform::Linux)];
        let first = scan(
            &rules,
            &env,
            &FakeFs {
                entries,
                ..FakeFs::default()
            },
        );
        let second = scan(
            &rules,
            &env,
            &FakeFs {
                entries: reversed,
                ..FakeFs::default()
            },
        );
        assert_eq!(first, second);
    }

    #[test]
    fn skips_rules_for_other_platforms() {
        let fs = FakeFs {
            entries: vec![Ok(file("/tmp/a", 8, 1, Some(1)))],
            ..FakeFs::default()
        };
        let report = scan(&[rule(Platform::Windows)], &env("/tmp", &["/tmp"]), &fs);
        assert_eq!(report, ScanReport::default());
        assert_eq!(fs.calls.get(), 0);
    }

    fn report_of(files: Vec<Candidate>) -> ScanReport {
        let fs = FakeFs {
            entries: files.into_iter().map(Ok).collect(),
            ..FakeFs::default()
        };
        scan(&[rule(Platform::Linux)], &env("/tmp", &["/tmp"]), &fs)
    }

    #[test]
    fn unknown_link_count_is_counted() {
        let report = report_of(vec![file("/tmp/a", 8, 1, None)]);
        assert_eq!(report.reclaimable_size(), 10);
    }

    #[test]
    fn hard_links_counted_once() {
        let report = report_of(vec![
            file("/tmp/a", 8, 1, Some(2)),
            file("/tmp/b", 8, 1, Some(2)),
        ]);
        assert_eq!(report.reclaimable_size(), 10);
    }

    #[test]
    fn hard_link_outside_scan_is_not_reclaimable() {
        let report = report_of(vec![file("/tmp/a", 8, 1, Some(2))]);
        assert_eq!(report.reclaimable_size(), 0);
    }

    #[test]
    fn root_match_is_exact_for_trailing_separator() {
        let fs = FakeFs::default();
        let report = scan(&[rule(Platform::Linux)], &env("/tmp/", &["/tmp"]), &fs);
        assert_eq!(kinds(&report), vec![IssueKind::RootNotAllowed]);
        assert_eq!(fs.calls.get(), 0);
    }

    #[cfg(windows)]
    #[test]
    fn root_match_is_exact_for_drive_letter() {
        let fs = FakeFs::default();
        let mut env = env("/tmp", &["/tmp"]);
        env.root = PathBuf::from(r"c:\tmp");
        let report = scan(&[rule(Platform::Linux)], &env, &fs);
        assert_eq!(kinds(&report), vec![IssueKind::RootNotAllowed]);
        assert_eq!(fs.calls.get(), 0);
    }

    #[test]
    fn unresolved_root_is_reported_and_not_walked() {
        let fs = FakeFs::default();
        let mut env = env("/tmp", &["/tmp"]);
        env.unresolved = true;
        let report = scan(&[rule(Platform::Linux)], &env, &fs);
        assert_eq!(kinds(&report), vec![IssueKind::UnresolvedRoot]);
        assert!(report.has_refused_root());
        assert_eq!(fs.calls.get(), 0);
    }
}
