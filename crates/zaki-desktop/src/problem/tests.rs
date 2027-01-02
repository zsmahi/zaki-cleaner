//! Les preuves 2 et 3 de l'ADR 0012, sur tout ce qu'une raison peut porter.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::SystemTime;

use zaki_domain::{InvalidProtectedPath, TargetIdentity};

use super::*;

/// Ce qu'une personne a de particulier, glissé partout où un texte ou un chemin entre.
struct Person(&'static str);

impl Person {
    fn path(&self) -> PathBuf {
        format!(r"C:\Users\{0}\AppData\Local\{0}.tmp", self.0).into()
    }

    fn details(&self) -> Vec<Detail> {
        let text = || self.0.to_owned();
        let system = |code| Detail::System {
            message: format!("Accès refusé à {} (os error 5)", self.path().display()),
            code,
        };
        let inner = || Box::new(system(Some(5)));
        let mut details = vec![system(Some(32)), system(None), Detail::Noted(text())];
        details.extend(
            [
                Cause::FolderOnOtherVolume(self.path()),
                Cause::FolderMoved(self.path()),
                Cause::FolderNotLocked(self.path()),
                Cause::FolderOfOther(self.path()),
                Cause::NotAFolder(self.path()),
                Cause::NotAFile(self.path()),
                Cause::DanglingLink(self.path()),
                Cause::InvalidName(text()),
                Cause::RenameRefused(IgnoreReason::Changed),
                Cause::UnexpectedStatus(-1_073_741_790),
                Cause::JournalLost(inner()),
                Cause::JournalUnreadable(Box::new(Detail::Noted(text()))),
                Cause::JournalInvalid(3),
                Cause::JournalNewer(4),
                Cause::JournalInconsistent(5),
                Cause::UnknownExecution(text()),
                Cause::FilesUnreadable(inner()),
                Cause::JournalTouched,
            ]
            .map(Detail::Zaki),
        );
        details
    }

    fn skips(&self) -> Vec<SkipReason> {
        let mut skips = vec![
            SkipReason::Absent,
            SkipReason::Moved {
                variable: "PIP_CACHE_DIR",
            },
            SkipReason::NotAFolder,
        ];
        skips.extend(self.details().into_iter().map(SkipReason::Unreadable));
        let lists = self.details().into_iter();
        let lists = lists.map(ProfileListProblem::Unreadable).chain([
            ProfileListProblem::Absent,
            ProfileListProblem::Replaced,
            ProfileListProblem::TooBig,
            ProfileListProblem::Empty,
            ProfileListProblem::UnknownFormat,
            ProfileListProblem::TooLong,
        ]);
        let browsers = lists.map(BrowserSkip::ProfileList).chain([
            BrowserSkip::BrowserOpen,
            BrowserSkip::ProcessesUnreadable,
            BrowserSkip::ProfilesElsewhere(2),
            BrowserSkip::ProfilesUnlisted(3),
            BrowserSkip::IndexMissing,
        ]);
        skips.extend(browsers.map(SkipReason::Browser));
        skips
    }

    fn lefts(&self) -> Vec<CacheLeft> {
        let skips = self.skips().into_iter().map(CacheLeft::Skipped);
        skips
            .chain([
                CacheLeft::IndexBlocked,
                CacheLeft::PartlyPurged,
                CacheLeft::Incomplete,
                CacheLeft::Newer,
                CacheLeft::NewerUnreadable,
                CacheLeft::Rebuilt,
                CacheLeft::Stopped,
            ])
            .collect()
    }

    fn failures(&self) -> Vec<Failure> {
        let known = [
            Failure::Locked,
            Failure::PermissionDenied,
            Failure::OtherVolume,
            Failure::Occupied,
            Failure::Unsupported,
        ];
        let details = self.details().into_iter().map(Failure::Io);
        known.into_iter().chain(details).collect()
    }

    fn unavailable(&self) -> Vec<QuarantineUnavailable> {
        let refused = [
            QuarantineRefused::Unresolved,
            QuarantineRefused::NotComparable(self.path()),
            QuarantineRefused::OutsideHome(self.path()),
            QuarantineRefused::OverlapsRoot(self.path()),
            QuarantineRefused::UnderTemp(self.path()),
            QuarantineRefused::NotADirectory(self.path()),
            QuarantineRefused::Moved(self.path()),
            QuarantineRefused::OwnedByOther(self.path()),
            QuarantineRefused::OpenToOthers(self.path()),
        ];
        let details = self.details().into_iter();
        let io = details
            .clone()
            .map(|detail| QuarantineRefused::Io(self.path(), detail));
        let refused = refused.into_iter().chain(io);
        refused
            .map(QuarantineUnavailable::Refused)
            .chain(details.map(QuarantineUnavailable::Io))
            .chain([QuarantineUnavailable::Locked])
            .collect()
    }

    /// Toutes les raisons qu'un refus, un échec ou une analyse peut donner.
    fn whys(&self) -> Vec<Why> {
        let text = || self.0.to_owned();
        let mut whys: Vec<Why> = Vec::new();
        whys.extend(self.details().iter().map(Why::from));
        whys.extend(self.failures().iter().map(Why::from));
        whys.extend(self.unavailable().iter().map(Why::from));
        for left in self.lefts() {
            whys.push((&left).into());
            whys.push((&ItemResult::CacheLeft(left.clone())).into());
            whys.push((&RestoreResult::CacheLeft(left)).into());
        }
        for reason in self.skips() {
            whys.push((&IssueKind::Skipped(reason.clone())).into());
            let gone = RestoreResult::RootGone {
                expected: self.path(),
                reason,
            };
            whys.push((&gone).into());
        }
        for detail in self.details() {
            whys.push((&IssueKind::Other(detail.clone())).into());
            whys.push((&NotPurgeable::Unreadable(detail.clone())).into());
            whys.push((&ExecutionRefused::Unreadable(detail)).into());
        }
        for failure in self.failures() {
            whys.push((&ItemResult::Failed(failure.clone())).into());
            whys.push((&RestoreResult::Failed(failure.clone())).into());
            for kind in [EntryKind::File, EntryKind::Nothing, EntryKind::Unreadable] {
                whys.push((&PurgeResult::Failed(failure.clone()), kind).into());
            }
        }
        let issues = [
            IssueKind::PermissionDenied,
            IssueKind::Vanished,
            IssueKind::RootNotAllowed,
            IssueKind::ProtectedRoot,
            IssueKind::InvalidProtectedPath(InvalidProtectedPath(self.path())),
            IssueKind::UnresolvedRoot,
            IssueKind::Evaluation(EvaluationIssue::FutureTimestamp),
            IssueKind::Evaluation(EvaluationIssue::ProtectedTarget),
        ];
        whys.extend(issues.iter().map(Why::from));
        let refused = [
            ExecutionRefused::UnknownExecution(text()),
            ExecutionRefused::NotReconciled,
            ExecutionRefused::UnknownElements(vec![1]),
            ExecutionRefused::UnknownRule(text()),
            ExecutionRefused::ReversedRange(2, 1),
            ExecutionRefused::PartialCache(RuleId(text())),
        ];
        whys.extend(refused.iter().map(Why::from));
        for error in self.unavailable() {
            whys.push((&ExecutionRefused::Unavailable(error)).into());
        }
        let identity = || TargetIdentity {
            volume: 1,
            file: 2,
            size: 3,
            modified: SystemTime::UNIX_EPOCH,
        };
        for status in [
            ElementStatus::Pending,
            ElementStatus::InQuarantine {
                identity: identity(),
            },
            ElementStatus::NotMoved,
            ElementStatus::RestorePending {
                identity: identity(),
                source: identity(),
            },
            ElementStatus::Restored,
            ElementStatus::Missing,
            ElementStatus::KeptSubstitute,
            ElementStatus::PurgePending {
                identity: identity(),
            },
        ] {
            whys.push((&status).into());
            whys.push((&RestoreResult::NotRestorable(status.clone())).into());
            whys.push((&NotPurgeable::NotInQuarantine(status)).into());
        }
        for reason in [
            IgnoreReason::Changed,
            IgnoreReason::Vanished,
            IgnoreReason::Protected,
            IgnoreReason::NoLongerSelected,
        ] {
            whys.push((&ItemResult::Ignored(reason)).into());
            whys.push((&PurgeResult::Ignored(reason), EntryKind::File).into());
        }
        let linked = PurgeResult::Purged {
            allocated: None,
            links: 2,
        };
        for result in [linked, PurgeResult::Undecided, PurgeResult::NotStarted] {
            whys.push((&result, EntryKind::Nothing).into());
        }
        whys.push((&PurgeResult::Failed(Failure::Locked), EntryKind::Other).into());
        whys.extend(
            [
                ItemResult::PutBack,
                ItemResult::KeptModified,
                ItemResult::Missing,
                ItemResult::Undecided,
                ItemResult::NotStarted,
            ]
            .iter()
            .map(Why::from),
        );
        whys.extend(
            [
                RestoreResult::Restored { modified: true },
                RestoreResult::Refused,
                RestoreResult::Missing,
                RestoreResult::Interrupted,
                RestoreResult::NotStarted,
            ]
            .iter()
            .map(Why::from),
        );
        let excluded = [
            NotPurgeable::OtherFile,
            NotPurgeable::Missing,
            NotPurgeable::Substitute,
        ];
        whys.extend(excluded.iter().map(Why::from));
        let substitute = ItemResult::KeptSubstitute {
            in_quarantine: self.path(),
        };
        whys.push((&substitute).into());
        whys
    }

    fn alerts(&self) -> Vec<Alert> {
        let folder = || self.path();
        let broken = [Broken::Inconsistent, Broken::Unreadable];
        let details = self.details().into_iter();
        let broken = broken
            .into_iter()
            .chain(details.clone().map(Broken::NotWritten))
            .chain(details.map(Broken::DiskUnreadable));
        broken
            .map(|why| Alert::Left {
                why,
                folder: folder(),
            })
            .chain([
                Alert::ManyLost {
                    count: 3000,
                    folder: folder(),
                },
                Alert::Lost(folder()),
                Alert::Substitute(folder()),
            ])
            .collect()
    }

    /// Un rapport qui contient chaque sorte de ligne, avec chaque raison.
    fn report(&self, lang: Lang) -> String {
        let whys = self.whys();
        let other = Tool::from(&RuleId(self.0.to_owned()));
        let every = |line: fn(Why) -> Line| whys.iter().copied().map(line);
        let scan = every(|why| Line::Scan(End::Refused(why)))
            .chain(whys.iter().map(|why| Line::Left(other, *why)))
            .chain(every(|why| Line::Unchecked(why, 2)))
            .collect();
        let operation = every(|why| Line::Operation(Act::Delete, End::Refused(why)))
            .chain(every(|why| Line::Item(true, why, 2)))
            .chain(every(|why| Line::Item(false, why, 1)))
            .chain(every(Line::Halted))
            .chain(every(Line::Unrecorded))
            .collect();
        let facts = Facts {
            scan,
            operation,
            aside: vec![Line::Journals(1)],
            unread: whys.last().copied(),
            crashes: 1,
        };
        facts.text(lang, &self.alerts())
    }
}

/// Le rapport entier, mot pour mot, dans les deux langues.
#[test]
fn a_report_reads_as_designed() {
    let tool = |id: &str| Tool::from(&RuleId(id.into()));
    let facts = Facts {
        scan: vec![
            Line::Scan(End::Complete),
            Line::Found {
                tool: tool("temp.user"),
                count: 1394,
                bytes: 1_503_238_554,
                at_least: false,
            },
            Line::Left(tool("chrome.cache"), Code::BrowserOpen.into()),
            Line::OtherDisk(1),
            Line::Unchecked(Code::Denied.into(), 3),
        ],
        operation: vec![
            Line::Operation(Act::SetAside, End::Incomplete),
            Line::Done(1390),
            Line::Item(true, Code::Locked.into(), 4),
            Line::Item(
                true,
                Why {
                    number: Some(1392),
                    ..Code::Windows.into()
                },
                1,
            ),
        ],
        aside: vec![
            Line::Aside {
                sets: 2,
                bytes: 640 << 20,
                at_least: true,
            },
            Line::Journals(0),
        ],
        unread: Some(Code::InUse.into()),
        crashes: 1,
    };
    let body = |text: String| {
        let (head, body) = text.split_once("\n\n").unwrap();
        (head.lines().next().unwrap().to_owned(), body.to_owned())
    };
    let version = env!("CARGO_PKG_VERSION");
    let (head, french) = body(facts.text(Lang::Fr, &[Alert::Lost("x".into())]));
    assert_eq!(head, format!("Zaki Cleaner {version}, fenêtre, français"));
    assert_eq!(
        french,
        "\
Dernière analyse : terminée
  temp.user : 1 394 fichiers, 1,4 Go
  chrome.cache : laissé, navigateur ouvert
  sur un autre disque : 1 fichier
  éléments non vérifiés : 3, accès refusé

Dernière opération : mise de côté, incomplète
  réussis : 1 390
  pas faits, fichier verrouillé : 4
  pas faits, erreur Windows 1392 : 1

Mis de côté : 2 mises de côté, 640 Mo au moins
  journaux illisibles : 0
  lecture plus récente refusée : utilisé par une autre fenêtre ou une commande zaki
  problème vu, introuvable parmi les fichiers mis de côté : 1

Pannes internes de Zaki : 1"
    );
    let (head, english) = body(facts.text(Lang::En, &[Alert::Lost("x".into())]));
    assert_eq!(head, format!("Zaki Cleaner {version}, window, English"));
    assert_eq!(
        english,
        "\
Last scan: finished
  temp.user: 1,394 files, 1.4 GB
  chrome.cache: left, browser open
  on another disk: 1 file
  items not checked: 3, access denied

Last operation: setting aside, incomplete
  succeeded: 1,390
  not done, file locked: 4
  not done, Windows error 1392: 1

Set aside: 2 set-asides, at least 640 MB
  unreadable journals: 0
  more recent reading refused: in use by another window or a zaki command
  problem seen, not found among the files set aside: 1

Internal failures of Zaki: 1"
    );
}

/// Preuve 2 : deux personnes à qui il arrive la même chose ont le même rapport.
#[test]
fn nothing_personal_changes_the_report() {
    for lang in [Lang::Fr, Lang::En] {
        let one = Person("Zoé Vraiment").report(lang);
        assert!(one.lines().count() > 300, "{}", one.lines().count());
        assert_eq!(one, Person("bob-42").report(lang));
    }
}

fn words(text: &str) -> BTreeSet<String> {
    let words = text.split(|c: char| !c.is_alphabetic());
    words
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Les mots des chaînes d'une source, sans ses commentaires ni son code.
fn written(source: &str) -> BTreeSet<String> {
    let lines = source.lines().filter(|l| !l.trim_start().starts_with("//"));
    let code = lines.collect::<Vec<_>>().join("\n");
    let strings = code.split('"').skip(1).step_by(2);
    strings.flat_map(words).collect()
}

/// Un nombre garde le nom de ce qu'il compte, même sous deux autres raisons.
#[test]
fn an_error_number_keeps_its_name() {
    let error = Detail::System {
        message: "x".into(),
        code: Some(5),
    };
    let gone = RestoreResult::RootGone {
        expected: "x".into(),
        reason: SkipReason::Unreadable(error.clone()),
    };
    let system = Why::from(&error).text(Lang::Fr);
    assert!(system.ends_with(" 5") && system.starts_with("erreur "));
    assert_eq!(
        Why::from(&gone).text(Lang::Fr),
        format!("dossier d'origine inutilisable, {system}")
    );
    let quarantine = QuarantineUnavailable::Refused(QuarantineRefused::Io("x".into(), error));
    assert_eq!(
        Why::from(&quarantine).text(Lang::Fr),
        format!("dossier des fichiers mis de côté inutilisable, {system}")
    );
}

/// Preuve 3 : retirés les mots écrits dans les textes de Zaki, il ne reste que des chiffres et
/// de la ponctuation.
#[test]
fn a_report_has_only_words_of_zaki() {
    let mut known = written(include_str!("../problem.rs"));
    known.extend(written(include_str!(
        "../../../zaki-application/src/text.rs"
    )));
    let person = Person("Zoé Vraiment");
    for personal in words(person.0) {
        assert!(!known.contains(&personal), "{personal}");
    }
    for lang in [Lang::Fr, Lang::En] {
        // Un NTSTATUS est un nombre, écrit en hexadécimal.
        let mut report = person.report(lang).replace("0xc0000022", "");
        for code in Code::ALL {
            let text = code.text(lang);
            assert!(!text.is_empty(), "{code:?}");
            report += &text;
            report.push('\n');
        }
        let unknown: Vec<_> = words(&report).difference(&known).cloned().collect();
        assert!(unknown.is_empty(), "{unknown:?}");
    }
}

/// Une règle intégrée est nommée ; toute autre est « autre ».
#[test]
fn only_builtin_rules_are_named() {
    let rules = zaki_application::builtin_rules().unwrap();
    assert_eq!(rules.len(), RULES.len());
    for rule in rules {
        assert_eq!(Tool::from(&rule.id).text(Lang::Fr), rule.id.0);
    }
    let other = Tool::from(&RuleId("zoe.cache".into()));
    assert_eq!(
        (other.text(Lang::Fr), other.text(Lang::En)),
        ("autre", "other")
    );
}
