//! Le rapport de problème (ADR 0012) : ce que la fenêtre sait depuis son ouverture, en cas
//! énumérés et en nombres. Aucune ligne n'a de place pour un texte libre : un chemin, un nom ou un
//! message du système n'y entre pas.

use std::collections::BTreeMap;

use zaki_application::text::{cause, files, grouped};
use zaki_application::{
    BrowserSkip, CacheLeft, EntryKind, ExecutionRefused, IssueKind, ItemResult, Lang, NotPurgeable,
    ProfileListProblem, PurgeResult, QuarantineRefused, QuarantineUnavailable, RestoreResult,
    SkipReason, tr,
};
use zaki_domain::{Cause, Detail, ElementStatus, EvaluationIssue, Failure, IgnoreReason, RuleId};

use crate::aside::{Alert, Broken};
use crate::files::size_text;
use crate::report::Noted;

/// Les règles que le rapport nomme. Toute autre y est « autre ».
const RULES: [&str; 12] = [
    "temp.user",
    "npm.cache",
    "nuget.http",
    "pip.http",
    "vscode.vsix",
    "chrome.cache",
    "edge.cache",
    "brave.cache",
    "opera.cache",
    "vivaldi.cache",
    "huggingface.models",
    "whisper.models",
];

/// Un rang dans `RULES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tool(Option<usize>);

impl From<&RuleId> for Tool {
    fn from(rule: &RuleId) -> Self {
        Self(RULES.iter().position(|known| *known == rule.0))
    }
}

impl Tool {
    fn text(self, lang: Lang) -> &'static str {
        self.0
            .map_or(lang.pick(["autre", "other"]), |rank| RULES[rank])
    }
}

/// `same` : les causes sans valeur, dites comme ailleurs. `own` : les autres, avec leur texte.
macro_rules! codes {
    (same: $($same:ident)*; own: $($own:ident [$fr:literal, $en:literal];)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Code { $($same,)* $($own,)* }

        impl Code {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$same,)* $(Self::$own,)*];

            fn text(self, lang: Lang) -> String {
                match self {
                    $(Self::$same => cause(lang, &Cause::$same),)*
                    $(Self::$own => lang.pick([$fr, $en]).to_owned(),)*
                }
            }
        }

        impl From<&Cause> for Why {
            /// Tout ce que porte une cause s'arrête ici, sauf un nombre. Une cause nouvelle ne
            /// compile pas sans y être rangée.
            fn from(cause: &Cause) -> Self {
                let line = |code: Code, line: &usize| Self::from(code).number(*line);
                match cause {
                    $(Cause::$same => Code::$same.into(),)*
                    Cause::FolderOnOtherVolume(_) => Code::FolderOnOtherVolume.into(),
                    Cause::FolderMoved(_) => Code::FolderMoved.into(),
                    Cause::FolderNotLocked(_) => Code::FolderNotLocked.into(),
                    Cause::FolderOfOther(_) => Code::FolderOfOther.into(),
                    Cause::NotAFolder(_) => Code::NotAFolder.into(),
                    Cause::NotAFile(_) => Code::NotAFile.into(),
                    Cause::DanglingLink(_) => Code::DanglingLink.into(),
                    Cause::InvalidName(_) => Code::InvalidName.into(),
                    Cause::RenameRefused(reason) => Code::RenameRefused.because(*reason),
                    Cause::UnexpectedStatus(status) => Self {
                        number: Some(i64::from(*status)),
                        ..Code::UnexpectedStatus.into()
                    },
                    Cause::JournalLost(error) => Code::JournalLost.because(&**error),
                    Cause::JournalUnreadable(error) => Code::JournalUnreadable.because(&**error),
                    Cause::JournalInvalid(at) => line(Code::JournalInvalid, at),
                    Cause::JournalNewer(at) => line(Code::JournalNewer, at),
                    Cause::JournalInconsistent(at) => line(Code::JournalInconsistent, at),
                    Cause::UnknownExecution(_) => Code::UnknownExecution.into(),
                    Cause::FilesUnreadable(error) => Code::FilesUnreadable.because(&**error),
                }
            }
        }
    };
}

codes! {
    same:
        NoAncestor NoTempFolder DateOutOfRange FutureDate ChangedDuringScan LinksUnknown
        NameTooLong NoSafeRename NoImmediateDeletion JournalBroken HistoryUnusable JournalTouched
        JournalReplaced JournalModified JournalNotAFile NoFreeNumber OutsideRoot
        RealPathOutsideRoot RealPathChanged FolderReplaced NotFound NotAFileInQuarantine
        AbsentFromQuarantine MissingFromQuarantine ReplacedInQuarantine OtherPurgePlan
        StillVisible GoneAfterFailure;
    own:
        // Les causes qui portent un chemin, un nom ou une autre cause.
        FolderOnOtherVolume ["dossier sur un autre volume", "folder on another volume"];
        FolderMoved ["dossier déplacé ou remplacé", "folder moved or replaced"];
        FolderNotLocked ["ce n'est plus le dossier verrouillé", "no longer the locked folder"];
        FolderOfOther ["dossier d'un autre utilisateur", "another user's folder"];
        NotAFolder ["pas un dossier ordinaire", "not an ordinary folder"];
        NotAFile ["pas un fichier ordinaire", "not an ordinary file"];
        DanglingLink ["lien vers rien", "link to nothing"];
        InvalidName ["nom invalide pour un renommage", "invalid name for a rename"];
        RenameRefused ["renommage impossible", "cannot rename"];
        UnexpectedStatus ["NTSTATUS inattendu", "unexpected NTSTATUS"];
        JournalLost ["journal devenu illisible", "journal became unreadable"];
        JournalUnreadable ["journal illisible", "journal unreadable"];
        JournalInvalid ["journal invalide, ligne", "journal invalid, line"];
        JournalNewer ["journal d'une version plus récente, ligne", "journal from a newer version, line"];
        JournalInconsistent ["journal incohérent, enregistrement", "journal inconsistent, record"];
        UnknownExecution ["mise de côté inconnue", "unknown set-aside"];
        FilesUnreadable ["dossier des fichiers illisible", "files folder unreadable"];
        // Le système : son numéro, jamais son message.
        Windows ["erreur Windows", "Windows error"];
        System ["erreur du système", "system error"];
        Technical ["erreur technique", "technical error"];
        NotedElsewhere ["raison notée par une autre version", "reason noted by another version"];
        // Un fichier.
        Locked ["fichier verrouillé", "file locked"];
        Denied ["accès refusé", "access denied"];
        OtherVolume ["autre volume", "other volume"];
        Occupied ["emplacement occupé", "location already taken"];
        Changed ["le fichier a changé", "the file has changed"];
        Vanished ["le fichier a disparu", "the file is gone"];
        Protected ["chemin protégé ou hors de la racine", "path protected or outside the root"];
        NoLongerSelected ["la règle ne le retient plus", "the rule no longer selects it"];
        PutBack ["changé pendant le déplacement, remis à sa place", "changed during the move, put back in place"];
        KeptModified ["changé pendant le déplacement, mis de côté tel quel", "changed during the move, set aside as it is"];
        RestoredModified ["modifié depuis sa mise de côté, remis tel quel", "changed since it was set aside, put back as it is"];
        Missing ["introuvable parmi les fichiers mis de côté", "not found among the files set aside"];
        Substitute ["un dossier ou un lien a pris la place du fichier", "a folder or a link has taken the place of the file"];
        Undecided ["résultat non confirmé", "result not confirmed"];
        NotStarted ["pas traité", "not processed"];
        NotCleaned ["dossier d'origine que Zaki ne nettoie plus", "original folder no longer cleaned by Zaki"];
        RootGone ["dossier d'origine inutilisable", "original folder not usable"];
        Linked ["existe aussi ailleurs, rien de libéré", "also exists elsewhere, nothing freed"];
        OtherFile ["pas le fichier mis de côté", "not the file that was set aside"];
        Unreadable ["illisible", "unreadable"];
        Settled ["déjà réglé", "already settled"];
        // Un cache ou un navigateur.
        Absent ["dossier absent", "folder missing"];
        StoredElsewhere ["rangé ailleurs par un réglage", "stored elsewhere by a setting"];
        BrowserOpen ["navigateur ouvert", "browser open"];
        ProcessesUnreadable ["impossible de savoir si le navigateur est ouvert", "cannot tell whether the browser is open"];
        ProfilesElsewhere ["profils rangés ailleurs, nombre", "profiles stored elsewhere, number"];
        ProfilesUnlisted ["dossiers absents de la liste des profils, nombre", "folders missing from the profile list, number"];
        IndexMissing ["index du cache absent ou illisible", "cache index missing or unreadable"];
        ListAbsent ["liste des profils absente", "profile list missing"];
        ListUnreadable ["liste des profils illisible", "profile list unreadable"];
        ListReplaced ["liste des profils remplacée par un lien ou un dossier", "profile list replaced by a link or a folder"];
        ListTooBig ["liste des profils trop grande", "profile list too big"];
        ListEmpty ["liste des profils vide", "profile list empty"];
        ListUnknown ["liste des profils de format inconnu", "profile list in an unknown format"];
        ListTooLong ["liste des profils trop longue", "profile list too long"];
        IndexBlocked ["l'index de ce cache n'a pas pu être déplacé", "the index of this cache could not be moved"];
        PartlyPurged ["une partie de ce cache a déjà été supprimée", "part of this cache has already been deleted"];
        Incomplete ["ce cache n'est plus entier, ou a changé", "this cache is no longer complete, or has changed"];
        Newer ["cache repris par une mise de côté plus récente", "cache set aside again more recently"];
        NewerUnreadable ["mise de côté plus récente illisible", "more recent set-aside unreadable"];
        Rebuilt ["le navigateur a déjà refait ce cache", "the browser has already rebuilt this cache"];
        CacheStopped ["un autre fichier de ce cache n'a pas pu être remis en place", "another file of this cache could not be put back"];
        // L'analyse.
        RootNotAllowed ["racine non autorisée", "root not allowed"];
        ProtectedRoot ["racine protégée", "protected root"];
        InvalidProtected ["liste protégée invalide", "invalid protected list"];
        UnresolvedRoot ["dossier temporaire introuvable", "temporary folder not found"];
        ProtectedTarget ["cible protégée", "protected target"];
        WrongFolder ["un dossier à analyser n'est pas celui attendu", "a folder to scan is not the expected one"];
        InvalidRule ["une règle intégrée est invalide", "a built-in rule is invalid"];
        UnsafePlan ["un fichier ne peut pas être mis de côté sans risque", "a file cannot be set aside safely"];
        // Le dossier des fichiers mis de côté.
        InUse ["utilisé par une autre fenêtre ou une commande zaki", "in use by another window or a zaki command"];
        HomeUnresolved ["dossier personnel ou temporaire introuvable", "home or temporary folder not found"];
        NotComparable ["chemin non comparable", "path cannot be compared"];
        OutsideHome ["hors du dossier personnel", "outside the home folder"];
        OverlapsRoot ["chevauche une racine nettoyée", "overlaps a cleaned root"];
        UnderTemp ["sous le dossier temporaire", "inside the temporary folder"];
        OpenToOthers ["ouvert à d'autres utilisateurs", "open to other users"];
        Inconsistent ["journal incohérent", "journal inconsistent"];
        Quarantine ["dossier des fichiers mis de côté inutilisable", "folder of the files set aside not usable"];
        NotReconciled ["journal pas encore remis en ordre", "journal not put in order yet"];
        PartialCache ["partie d'un cache de navigateur", "part of a browser cache"];
        NotWritten ["journal impossible à écrire", "journal cannot be written"];
        DiskUnreadable ["disque illisible", "disk unreadable"];
        // La fenêtre.
        NothingToMove ["rien à mettre de côté", "nothing to set aside"];
        NothingToDelete ["rien à supprimer", "nothing to delete"];
        Closing ["la fenêtre se ferme", "the window is closing"];
        Busy ["une opération est déjà en cours", "an operation is already running"];
        Outdated ["cette liste n'est plus celle montrée", "this list is no longer the one shown"];
}

/// Une raison, celle qu'elle cache, et un seul nombre : erreur du système, ligne ou quantité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Why {
    code: Code,
    under: Option<Code>,
    number: Option<i64>,
}

impl From<Code> for Why {
    fn from(code: Code) -> Self {
        Self {
            code,
            under: None,
            number: None,
        }
    }
}

impl Code {
    fn because(self, reason: impl Into<Why>) -> Why {
        let reason = reason.into();
        Why {
            code: self,
            // La plus profonde : c'est à elle qu'appartient le nombre.
            under: Some(reason.under.unwrap_or(reason.code)),
            number: reason.number,
        }
    }
}

impl Why {
    fn number(self, number: usize) -> Self {
        Self {
            number: i64::try_from(number).ok(),
            ..self
        }
    }

    fn text(self, lang: Lang) -> String {
        let mut text = self.code.text(lang);
        if let Some(under) = self.under {
            text = format!("{text}, {}", under.text(lang));
        }
        match (self.under.unwrap_or(self.code), self.number) {
            (_, None) => text,
            // Windows écrit ses NTSTATUS sur 32 bits, en hexadécimal.
            (Code::UnexpectedStatus, Some(n)) => format!("{text} {:#x}", n as u32),
            (_, Some(n)) => format!("{text} {n}"),
        }
    }
}

impl From<&Detail> for Why {
    fn from(detail: &Detail) -> Self {
        match detail {
            Detail::Zaki(cause) => cause.into(),
            Detail::System { code: None, .. } => Code::Technical.into(),
            Detail::System { code, .. } => Self {
                number: code.map(i64::from),
                ..if cfg!(windows) {
                    Code::Windows
                } else {
                    Code::System
                }
                .into()
            },
            Detail::Noted(_) => Code::NotedElsewhere.into(),
        }
    }
}

impl From<IgnoreReason> for Why {
    fn from(reason: IgnoreReason) -> Self {
        match reason {
            IgnoreReason::Changed => Code::Changed,
            IgnoreReason::Vanished => Code::Vanished,
            IgnoreReason::Protected => Code::Protected,
            IgnoreReason::NoLongerSelected => Code::NoLongerSelected,
        }
        .into()
    }
}

impl From<&Failure> for Why {
    fn from(failure: &Failure) -> Self {
        match failure {
            Failure::Locked => Code::Locked,
            Failure::PermissionDenied => Code::Denied,
            Failure::OtherVolume => Code::OtherVolume,
            Failure::Occupied => Code::Occupied,
            Failure::Unsupported => Code::NoSafeRename,
            Failure::Io(detail) => return detail.into(),
        }
        .into()
    }
}

impl From<&SkipReason> for Why {
    fn from(reason: &SkipReason) -> Self {
        let browser = match reason {
            SkipReason::Absent => return Code::Absent.into(),
            SkipReason::Moved { .. } => return Code::StoredElsewhere.into(),
            SkipReason::NotAFolder => return Code::FolderReplaced.into(),
            SkipReason::Unreadable(error) => return Code::Unreadable.because(error),
            SkipReason::Browser(browser) => browser,
        };
        match browser {
            BrowserSkip::BrowserOpen => Code::BrowserOpen.into(),
            BrowserSkip::ProcessesUnreadable => Code::ProcessesUnreadable.into(),
            BrowserSkip::ProfilesElsewhere(n) => Self::from(Code::ProfilesElsewhere).number(*n),
            BrowserSkip::ProfilesUnlisted(n) => Self::from(Code::ProfilesUnlisted).number(*n),
            BrowserSkip::IndexMissing => Code::IndexMissing.into(),
            BrowserSkip::ProfileList(problem) => match problem {
                ProfileListProblem::Absent => Code::ListAbsent.into(),
                ProfileListProblem::Unreadable(error) => Code::ListUnreadable.because(error),
                ProfileListProblem::Replaced => Code::ListReplaced.into(),
                ProfileListProblem::TooBig => Code::ListTooBig.into(),
                ProfileListProblem::Empty => Code::ListEmpty.into(),
                ProfileListProblem::UnknownFormat => Code::ListUnknown.into(),
                ProfileListProblem::TooLong => Code::ListTooLong.into(),
            },
        }
    }
}

impl From<&CacheLeft> for Why {
    fn from(left: &CacheLeft) -> Self {
        match left {
            CacheLeft::Skipped(reason) => return reason.into(),
            CacheLeft::IndexBlocked => Code::IndexBlocked,
            CacheLeft::PartlyPurged => Code::PartlyPurged,
            CacheLeft::Incomplete => Code::Incomplete,
            CacheLeft::Newer => Code::Newer,
            CacheLeft::NewerUnreadable => Code::NewerUnreadable,
            CacheLeft::Rebuilt => Code::Rebuilt,
            CacheLeft::Stopped => Code::CacheStopped,
        }
        .into()
    }
}

impl From<&IssueKind> for Why {
    fn from(kind: &IssueKind) -> Self {
        match kind {
            IssueKind::PermissionDenied => Code::Denied,
            IssueKind::Vanished => Code::Vanished,
            IssueKind::RootNotAllowed => Code::RootNotAllowed,
            IssueKind::ProtectedRoot => Code::ProtectedRoot,
            IssueKind::InvalidProtectedPath(_) => Code::InvalidProtected,
            IssueKind::UnresolvedRoot => Code::UnresolvedRoot,
            IssueKind::Evaluation(EvaluationIssue::FutureTimestamp) => Code::FutureDate,
            IssueKind::Evaluation(EvaluationIssue::ProtectedTarget) => Code::ProtectedTarget,
            IssueKind::Skipped(reason) => return reason.into(),
            IssueKind::Other(detail) => return detail.into(),
        }
        .into()
    }
}

impl From<&QuarantineUnavailable> for Why {
    fn from(error: &QuarantineUnavailable) -> Self {
        let refused = match error {
            QuarantineUnavailable::Locked => return Code::InUse.into(),
            QuarantineUnavailable::Io(detail) => return Code::Quarantine.because(detail),
            QuarantineUnavailable::Refused(refused) => refused,
        };
        let why = match refused {
            QuarantineRefused::Unresolved => Code::HomeUnresolved,
            QuarantineRefused::NotComparable(_) => Code::NotComparable,
            QuarantineRefused::OutsideHome(_) => Code::OutsideHome,
            QuarantineRefused::OverlapsRoot(_) => Code::OverlapsRoot,
            QuarantineRefused::UnderTemp(_) => Code::UnderTemp,
            QuarantineRefused::NotADirectory(_) => Code::NotAFolder,
            QuarantineRefused::Moved(_) => Code::FolderMoved,
            QuarantineRefused::OwnedByOther(_) => Code::FolderOfOther,
            QuarantineRefused::OpenToOthers(_) => Code::OpenToOthers,
            QuarantineRefused::Io(_, detail) => return Code::Quarantine.because(detail),
        };
        Code::Quarantine.because(why)
    }
}

impl From<&ExecutionRefused> for Why {
    fn from(refused: &ExecutionRefused) -> Self {
        match refused {
            ExecutionRefused::Unavailable(error) => return error.into(),
            ExecutionRefused::Unreadable(detail) => return detail.into(),
            ExecutionRefused::NotReconciled => Code::NotReconciled,
            ExecutionRefused::PartialCache(_) => Code::PartialCache,
            ExecutionRefused::UnknownExecution(_)
            | ExecutionRefused::UnknownElements(_)
            | ExecutionRefused::UnknownRule(_)
            | ExecutionRefused::ReversedRange(..) => Code::UnknownExecution,
        }
        .into()
    }
}

/// Ce qu'est devenu un fichier qui n'est plus, ou pas, là où on l'attendait.
impl From<&ElementStatus> for Why {
    fn from(status: &ElementStatus) -> Self {
        match status {
            ElementStatus::Missing => Code::Missing,
            ElementStatus::KeptSubstitute => Code::Substitute,
            ElementStatus::Pending
            | ElementStatus::RestorePending { .. }
            | ElementStatus::PurgePending { .. } => Code::Undecided,
            ElementStatus::NotMoved
            | ElementStatus::Restored
            | ElementStatus::InQuarantine { .. }
            | ElementStatus::Purged { .. } => Code::Settled,
        }
        .into()
    }
}

impl From<&ItemResult> for Why {
    fn from(result: &ItemResult) -> Self {
        match result {
            ItemResult::Done => Code::Settled,
            ItemResult::Ignored(reason) => return (*reason).into(),
            ItemResult::PutBack => Code::PutBack,
            ItemResult::KeptModified => Code::KeptModified,
            ItemResult::Failed(failure) => return failure.into(),
            ItemResult::Missing => Code::Missing,
            ItemResult::KeptSubstitute { .. } => Code::Substitute,
            ItemResult::Undecided => Code::Undecided,
            ItemResult::CacheLeft(left) => return left.into(),
            ItemResult::NotStarted => Code::NotStarted,
        }
        .into()
    }
}

impl From<&RestoreResult> for Why {
    fn from(result: &RestoreResult) -> Self {
        match result {
            RestoreResult::Restored { modified: true } => Code::RestoredModified,
            RestoreResult::Restored { modified: false }
            | RestoreResult::AlreadyRestored
            | RestoreResult::SubstituteRemoved => Code::Settled,
            RestoreResult::Refused => Code::NotCleaned,
            RestoreResult::RootGone { reason, .. } => return Code::RootGone.because(reason),
            RestoreResult::CacheLeft(left) => return left.into(),
            RestoreResult::Failed(failure) => return failure.into(),
            RestoreResult::Missing => Code::Missing,
            RestoreResult::NotRestorable(status) => return status.into(),
            RestoreResult::Interrupted => Code::Undecided,
            RestoreResult::NotStarted => Code::NotStarted,
        }
        .into()
    }
}

/// `EntryKind` : ce qui se trouve maintenant à sa place dans la quarantaine.
impl From<(&PurgeResult, EntryKind)> for Why {
    fn from((result, kind): (&PurgeResult, EntryKind)) -> Self {
        match (result, kind) {
            (PurgeResult::Purged { links: 2.., .. }, _) => Code::Linked,
            (PurgeResult::Purged { .. }, _) => Code::Settled,
            (PurgeResult::Ignored(reason), _) => return (*reason).into(),
            (PurgeResult::Failed(failure), EntryKind::File | EntryKind::Unreadable) => {
                return failure.into();
            }
            (PurgeResult::Failed(_), EntryKind::Nothing) => Code::Missing,
            (
                PurgeResult::Failed(_),
                EntryKind::Directory
                | EntryKind::DirectoryLink
                | EntryKind::FileLink
                | EntryKind::Other,
            ) => Code::Substitute,
            (PurgeResult::Undecided, _) => Code::Undecided,
            (PurgeResult::NotStarted, _) => Code::NotStarted,
        }
        .into()
    }
}

impl From<&NotPurgeable> for Why {
    fn from(reason: &NotPurgeable) -> Self {
        match reason {
            NotPurgeable::OtherFile => Code::OtherFile,
            NotPurgeable::Missing => Code::Missing,
            NotPurgeable::Substitute => Code::Substitute,
            NotPurgeable::SubstituteRemoved | NotPurgeable::AlreadyPurged => Code::Settled,
            NotPurgeable::NotInQuarantine(status) => return status.into(),
            NotPurgeable::Unreadable(error) => return Code::Unreadable.because(error),
        }
        .into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    SetAside,
    PutBack,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// Commencée ; reste ainsi si elle s'est interrompue sans rien rendre.
    Unfinished,
    Stopped,
    Complete,
    Incomplete,
    Refused(Why),
}

/// Une ligne du rapport : un cas énuméré et des nombres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Scan(End),
    Found {
        tool: Tool,
        count: usize,
        bytes: u64,
        at_least: bool,
    },
    Left(Tool, Why),
    OtherDisk(usize),
    Unchecked(Why, usize),
    Operation(Act, End),
    Done(usize),
    /// `bool` : un problème, et pas une simple information.
    Item(bool, Why, usize),
    Halted(Why),
    Unrecorded(Why),
    Aside {
        sets: usize,
        bytes: u64,
        at_least: bool,
    },
    Journals(usize),
}

/// Preuve 1 de l'ADR 0012 : un texte ou un chemin lu pendant l'exécution n'est pas `Copy`.
const _: () = {
    const fn has_no_text<T: Copy + 'static>() {}
    has_no_text::<Line>();
};

impl Line {
    fn text(self, lang: Lang) -> String {
        match self {
            Self::Scan(end) => tr!(
                lang,
                "Dernière analyse : {}",
                "Last scan: {}",
                end.text(lang)
            ),
            Self::Found {
                tool,
                count,
                bytes,
                at_least,
            } => tr!(
                lang,
                "  {} : {}, {}",
                "  {}: {}, {}",
                tool.text(lang),
                files(lang, count),
                size_text(lang, bytes, at_least)
            ),
            Self::Left(tool, why) => tr!(
                lang,
                "  {} : laissé, {}",
                "  {}: left, {}",
                tool.text(lang),
                why.text(lang)
            ),
            Self::OtherDisk(count) => tr!(
                lang,
                "  sur un autre disque : {}",
                "  on another disk: {}",
                files(lang, count)
            ),
            Self::Unchecked(why, count) => tr!(
                lang,
                "  éléments non vérifiés : {}, {}",
                "  items not checked: {}, {}",
                grouped(lang, count),
                why.text(lang)
            ),
            Self::Operation(act, end) => {
                let act = lang.pick(match act {
                    Act::SetAside => ["mise de côté", "setting aside"],
                    Act::PutBack => ["remise en place", "putting back"],
                    Act::Delete => ["suppression", "deletion"],
                });
                let end = end.text(lang);
                tr!(
                    lang,
                    "Dernière opération : {act}, {end}",
                    "Last operation: {act}, {end}"
                )
            }
            Self::Done(count) => tr!(
                lang,
                "  réussis : {}",
                "  succeeded: {}",
                grouped(lang, count)
            ),
            Self::Item(problem, why, count) => {
                let kind = if problem {
                    lang.pick(["pas faits", "not done"])
                } else {
                    lang.pick(["à savoir", "for information"])
                };
                tr!(
                    lang,
                    "  {kind}, {} : {}",
                    "  {kind}, {}: {}",
                    why.text(lang),
                    grouped(lang, count)
                )
            }
            Self::Halted(why) => tr!(
                lang,
                "  tout s'est arrêté : {}",
                "  everything stopped: {}",
                why.text(lang)
            ),
            Self::Unrecorded(why) => tr!(
                lang,
                "  pas notée dans l'historique : {}",
                "  not recorded in the history: {}",
                why.text(lang)
            ),
            Self::Aside {
                sets,
                bytes,
                at_least,
            } => {
                let size = size_text(lang, bytes, at_least);
                match sets {
                    0 | 1 => tr!(
                        lang,
                        "Mis de côté : {sets} mise de côté, {size}",
                        "Set aside: {sets} set-aside, {size}"
                    ),
                    _ => tr!(
                        lang,
                        "Mis de côté : {} mises de côté, {size}",
                        "Set aside: {} set-asides, {size}",
                        grouped(lang, sets)
                    ),
                }
            }
            Self::Journals(count) => tr!(
                lang,
                "  journaux illisibles : {}",
                "  unreadable journals: {}",
                grouped(lang, count)
            ),
        }
    }
}

impl End {
    fn text(self, lang: Lang) -> String {
        match self {
            Self::Unfinished => tr!(lang, "pas terminée", "not finished"),
            Self::Stopped => tr!(lang, "arrêtée", "stopped"),
            Self::Complete => tr!(lang, "terminée", "finished"),
            Self::Incomplete => tr!(lang, "incomplète", "incomplete"),
            Self::Refused(why) => {
                tr!(lang, "refusée, {}", "refused, {}", why.text(lang))
            }
        }
    }
}

/// Ce que la fenêtre a vu depuis son ouverture. Chaque partie remplace la précédente.
#[derive(Default)]
pub struct Facts {
    pub scan: Vec<Line>,
    pub operation: Vec<Line>,
    pub aside: Vec<Line>,
    /// Une lecture plus récente de ce qui est de côté a été refusée : `aside` est périmé.
    pub unread: Option<Why>,
    /// Demandes de la page interrompues par une panique.
    pub crashes: usize,
}

impl Facts {
    /// Le texte entier : ce qui est montré est ce qui est copié.
    pub fn text(&self, lang: Lang, alerts: &[Alert]) -> String {
        let version = env!("CARGO_PKG_VERSION");
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            _ => "Linux",
        };
        let system = zaki_infra::system_build().map_or_else(
            || system.to_owned(),
            |build| format!("{system}, version {build}"),
        );
        let mut lines = vec![
            tr!(
                lang,
                "Zaki Cleaner {version}, fenêtre, français",
                "Zaki Cleaner {version}, window, English"
            ),
            system,
            String::new(),
        ];
        let part = |known: &[Line], none: String| match known {
            [] => vec![none, String::new()],
            known => {
                let said = known.iter().map(|line| line.text(lang));
                said.chain([String::new()]).collect()
            }
        };
        let none = tr!(lang, "Dernière analyse : aucune", "Last scan: none");
        lines.extend(part(&self.scan, none));
        let none = tr!(lang, "Dernière opération : aucune", "Last operation: none");
        lines.extend(part(&self.operation, none));
        let none = tr!(lang, "Mis de côté : inconnu", "Set aside: unknown");
        let mut aside = part(&self.aside, none);
        aside.pop();
        lines.extend(aside);
        lines.extend(self.unread.map(|why| {
            tr!(
                lang,
                "  lecture plus récente refusée : {}",
                "  more recent reading refused: {}",
                why.text(lang)
            )
        }));
        for (why, count) in counted(alerts.iter().map(seen)) {
            lines.push(tr!(
                lang,
                "  problème vu, {} : {}",
                "  problem seen, {}: {}",
                why.text(lang),
                grouped(lang, count)
            ));
        }
        if self.crashes > 0 {
            lines.push(String::new());
            lines.push(tr!(
                lang,
                "Pannes internes de Zaki : {}",
                "Internal failures of Zaki: {}",
                grouped(lang, self.crashes)
            ));
        }
        // Une espace insécable se colle mal dans certains messages.
        lines.join("\n").replace('\u{a0}', " ")
    }
}

/// Une alerte : sa raison, et le nombre de fichiers ou de mises de côté.
fn seen(alert: &Alert) -> (Why, usize) {
    match alert {
        Alert::Left { why, .. } => {
            let why = match why {
                Broken::Inconsistent => Code::Inconsistent.into(),
                Broken::Unreadable => Code::JournalUnreadable.into(),
                Broken::NotWritten(error) => Code::NotWritten.because(error),
                Broken::DiskUnreadable(error) => Code::DiskUnreadable.because(error),
            };
            (why, 1)
        }
        Alert::ManyLost { count, .. } => (Code::Missing.into(), *count),
        Alert::Lost(_) => (Code::Missing.into(), 1),
        Alert::Substitute(_) => (Code::Substitute.into(), 1),
    }
}

/// Chaque raison une fois, dans un ordre qui ne dépend d'aucun nom.
fn counted<K: Ord>(all: impl Iterator<Item = (K, usize)>) -> BTreeMap<K, usize> {
    let mut counts = BTreeMap::new();
    for (why, count) in all {
        *counts.entry(why).or_default() += count;
    }
    counts
}

/// Les éléments que l'analyse n'a pas pu vérifier.
pub fn unchecked<'a>(kinds: impl Iterator<Item = &'a IssueKind>) -> Vec<Line> {
    let counts = counted(kinds.map(|kind| (kind.into(), 1)));
    let line = |(why, count)| Line::Unchecked(why, count);
    counts.into_iter().map(line).collect()
}

/// Les fichiers dont un compte rendu parle, les problèmes d'abord.
pub fn items(others: &[Noted]) -> Vec<Line> {
    let counts = counted(others.iter().map(|one| ((!one.problem, one.why), 1)));
    let line = |((fine, why), count)| Line::Item(!fine, why, count);
    counts.into_iter().map(line).collect()
}

#[cfg(test)]
mod tests;
