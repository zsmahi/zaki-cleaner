//! Ce qui ne va pas, en données : une phrase de Zaki est un cas énuméré, traduit à
//! l'affichage ; un message du système est gardé tel quel, à part de son numéro.

use std::error::Error;
use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::IgnoreReason;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    Zaki(Cause),
    /// Message du système, dans sa langue, et son numéro s'il en a un.
    System {
        message: String,
        code: Option<i32>,
    },
    /// Texte relu d'un journal, écrit par une autre version : gardé, jamais traduit.
    Noted(String),
}

/// Tout ce que Zaki peut dire d'un problème sous la présentation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    FolderOnOtherVolume(PathBuf),
    /// Déplacé ou remplacé.
    FolderMoved(PathBuf),
    /// La quarantaine n'est plus le dossier verrouillé.
    FolderNotLocked(PathBuf),
    /// Dossier d'un autre utilisateur.
    FolderOfOther(PathBuf),
    NotAFolder(PathBuf),
    NotAFile(PathBuf),
    DanglingLink(PathBuf),
    /// Aucun dossier existant au-dessus.
    NoAncestor,
    NoTempFolder,
    DateOutOfRange,
    /// Modifié dans le futur.
    FutureDate,
    ChangedDuringScan,
    LinksUnknown,
    InvalidName(String),
    NameTooLong,
    /// Renommage sans écrasement non pris en charge.
    NoSafeRename,
    RenameRefused(IgnoreReason),
    UnexpectedStatus(i32),
    NoImmediateDeletion,

    /// Une écriture a déjà échoué.
    JournalBroken,
    /// `history` : trop long, ou pas un fichier ordinaire à un seul nom.
    HistoryUnusable,
    /// Modifié par un autre programme.
    JournalTouched,
    JournalLost(Box<Detail>),
    JournalReplaced,
    JournalModified,
    JournalUnreadable(Box<Detail>),
    /// Ligne invalide.
    JournalInvalid(usize),
    /// Ligne inconnue, écrite par une version plus récente.
    JournalNewer(usize),
    JournalNotAFile,
    /// Enregistrement incohérent, compté à partir de 1.
    JournalInconsistent(usize),

    UnknownExecution(String),
    FilesUnreadable(Box<Detail>),
    NoFreeNumber,

    OutsideRoot,
    RealPathOutsideRoot,
    RealPathChanged,
    /// Un lien ou un fichier à la place d'un dossier.
    FolderReplaced,
    NotFound,
    /// Autre chose qu'un fichier ordinaire en quarantaine.
    NotAFileInQuarantine,
    AbsentFromQuarantine,
    MissingFromQuarantine,
    /// Un dossier ou un lien a pris sa place en quarantaine.
    ReplacedInQuarantine,
    OtherPurgePlan,
    StillVisible,
    GoneAfterFailure,
}

/// Jamais montré : `Detail` est traduit à l'affichage.
impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl Error for Cause {}

impl From<Cause> for io::Error {
    fn from(cause: Cause) -> Self {
        Self::other(cause)
    }
}

impl From<Cause> for Detail {
    fn from(cause: Cause) -> Self {
        Self::Zaki(cause)
    }
}

impl From<&io::Error> for Detail {
    fn from(error: &io::Error) -> Self {
        if let Some(cause) = error.get_ref().and_then(|e| e.downcast_ref::<Cause>()) {
            return Self::Zaki(cause.clone());
        }
        let message = error.to_string();
        let Some(code) = error.raw_os_error() else {
            return Self::System {
                message,
                code: None,
            };
        };
        let end = os_number(code);
        Self::System {
            message: message.strip_suffix(&end).unwrap_or(&message).to_owned(),
            code: Some(code),
        }
    }
}

impl From<io::Error> for Detail {
    fn from(error: io::Error) -> Self {
        Self::from(&error)
    }
}

/// Ce que la bibliothèque standard ajoute au message : « (os error 5) ».
fn os_number(code: i32) -> String {
    format!(" (os error {code})")
}

impl Detail {
    /// Message du système écrit comme la bibliothèque standard l'écrit, numéro compris.
    pub fn joined(message: &str, code: Option<i32>) -> String {
        let number = code.map(os_number).unwrap_or_default();
        format!("{message}{number}")
    }

    /// L'inverse : un message qui finit par son numéro. `None` sans numéro.
    pub fn split(text: &str) -> Option<Self> {
        let (message, number) = text.strip_suffix(')')?.rsplit_once(" (os error ")?;
        Some(Self::System {
            message: message.to_owned(),
            code: Some(number.parse().ok()?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_message_and_number_are_kept_apart() {
        let error = io::Error::from_raw_os_error(5);
        let Detail::System { message, code } = Detail::from(&error) else {
            panic!("{error}");
        };
        assert_eq!(code, Some(5));
        assert!(
            !message.is_empty() && !message.contains("os error"),
            "{message}"
        );
        assert_eq!(Detail::joined(&message, code), error.to_string());
        assert_eq!(
            Detail::split(&error.to_string()),
            Some(Detail::System { message, code })
        );
        assert_eq!(Detail::split("disque plein"), None);
    }

    #[test]
    fn cause_goes_through_a_system_error() {
        let error = io::Error::new(io::ErrorKind::InvalidInput, Cause::NameTooLong);
        assert_eq!(Detail::from(error), Detail::Zaki(Cause::NameTooLong));
        let error = io::Error::other("disque plein");
        let expected = Detail::System {
            message: "disque plein".into(),
            code: None,
        };
        assert_eq!(Detail::from(error), expected);
    }
}
