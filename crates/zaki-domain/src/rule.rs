use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
}

/// Variable de chemin d'une liste fermée : une règle ne désigne jamais un chemin libre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootVar {
    UserTemp,
    /// Cache de contenu de npm.
    NpmCache,
    /// Cache HTTP de NuGet.
    NugetHttp,
    /// Paquets d'extensions téléchargés par VS Code.
    VscodeVsix,
    /// Cache HTTP de pip.
    PipHttp,
    /// Navigateurs : `Cache` et `Code Cache` de chaque profil, donc plusieurs racines.
    Chrome,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    /// Modèles téléchargés par Hugging Face : seulement les fichiers que `takes` accepte.
    HuggingFace,
    /// Modèles téléchargés par Whisper.
    Whisper,
}

impl RootVar {
    /// Toutes les variables : la quarantaine est comparée à chacune de leurs racines.
    pub const ALL: [RootVar; 12] = [
        RootVar::UserTemp,
        RootVar::NpmCache,
        RootVar::NugetHttp,
        RootVar::VscodeVsix,
        RootVar::PipHttp,
        RootVar::Chrome,
        RootVar::Edge,
        RootVar::Brave,
        RootVar::Opera,
        RootVar::Vivaldi,
        RootVar::HuggingFace,
        RootVar::Whisper,
    ];

    /// Une racine par profil et par dossier de cache ; le navigateur doit être fermé.
    pub fn is_browser(self) -> bool {
        matches!(
            self,
            Self::Chrome | Self::Edge | Self::Brave | Self::Opera | Self::Vivaldi
        )
    }

    /// `path` est-il un fichier que cette racine permet de prendre ? Ne peut que retirer des
    /// fichiers : pour un modèle, seule la forme du chemin sous `root` compte.
    pub fn takes(self, root: &Path, path: &Path) -> bool {
        if !matches!(self, Self::HuggingFace | Self::Whisper) {
            return true;
        }
        let Ok(inside) = path.strip_prefix(root) else {
            return false;
        };
        let names: Option<Vec<&str>> = inside.iter().map(|name| name.to_str()).collect();
        match (self, names.as_deref()) {
            (Self::HuggingFace, Some([model, "blobs", file])) => {
                model.starts_with("models--") && is_fingerprint(file)
            }
            // Fichiers communs à plusieurs modèles, rangés par début d'empreinte.
            (Self::HuggingFace, Some(["blobs", start, file])) => {
                start.len() == 2 && file.starts_with(start) && is_fingerprint(file)
            }
            (Self::Whisper, Some([file])) => WHISPER_MODELS.contains(file),
            _ => false,
        }
    }
}

/// Les modèles que Whisper sait retélécharger (`_MODELS`, openai/whisper, 2 janvier 2027). Un
/// autre `.pt` est peut-être à l'utilisateur.
const WHISPER_MODELS: [&str; 12] = [
    "tiny.en.pt",
    "tiny.pt",
    "base.en.pt",
    "base.pt",
    "small.en.pt",
    "small.pt",
    "medium.en.pt",
    "medium.pt",
    "large-v1.pt",
    "large-v2.pt",
    "large-v3.pt",
    "large-v3-turbo.pt",
];

/// Nom d'un fichier fini de Hugging Face : SHA-1 ou SHA-256, en minuscules. Un téléchargement
/// en cours a un autre nom.
fn is_fingerprint(name: &str) -> bool {
    matches!(name.len(), 40 | 64)
        && name
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposedAction {
    Delete,
    Quarantine,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RuleId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: RuleId,
    pub version: u32,
    pub platforms: Vec<Platform>,
    pub root: RootVar,
    pub min_age: Duration,
    pub risk: RiskLevel,
    pub action: ProposedAction,
    /// En français, puis en anglais.
    pub explanation: [String; 2],
    /// Noms des processus qui se servent peut-être de la racine ; vide : aucun connu.
    pub used_by: Vec<String>,
}

#[cfg(test)]
mod root_var_tests {
    use super::RootVar;
    use crate::test_support::abs;

    #[test]
    fn only_model_files_are_taken() {
        let sha1 = "0123456789abcdef0123456789abcdef01234567";
        let sha256 = sha1.repeat(2)[..64].to_owned();
        let takes =
            |var: RootVar, inside: &str| var.takes(&abs("/hub"), &abs(&format!("/hub/{inside}")));
        for inside in [
            format!("models--a--b/blobs/{sha1}"),
            format!("models--a--b/blobs/{sha256}"),
            format!("blobs/01/{sha256}"),
        ] {
            assert!(takes(RootVar::HuggingFace, &inside), "{inside}");
        }
        for inside in [
            format!("models--a--b/blobs/{sha256}.incomplete"),
            format!("models--a--b/blobs/{}", &sha256[1..]),
            format!("models--a--b/blobs/{}", sha1.to_uppercase()),
            format!("models--a--b/blobs/x/{sha1}"),
            format!("models--a--b/refs/{sha1}"),
            format!("models--a--b/snapshots/{sha1}/model.bin"),
            format!("datasets--a--b/blobs/{sha1}"),
            format!("blobs/{sha256}"),
            format!("blobs/012/{sha256}"),
            format!("blobs/zz/{sha256}"),
            format!("other/01/{sha256}"),
            "blobs/.huggingface-shared-blobs".into(),
            "models--a--b/refs/main".into(),
            "CACHEDIR.TAG".into(),
            sha1.into(),
        ] {
            assert!(!takes(RootVar::HuggingFace, &inside), "{inside}");
        }
        assert!(takes(RootVar::Whisper, "large-v3.pt"));
        for inside in [
            "sub/large-v3.pt",
            "notes.txt",
            "large-v3.PT",
            "mon-modele.pt",
        ] {
            assert!(!takes(RootVar::Whisper, inside), "{inside}");
        }
        // Hors de la racine : jamais. Les autres racines prennent tout.
        assert!(!RootVar::Whisper.takes(&abs("/hub"), &abs("/autre/a.pt")));
        assert!(takes(RootVar::NpmCache, "a/b"));
    }

    /// Une nouvelle variante fait échouer la compilation ici : l'ajouter à `ALL`.
    #[test]
    fn all_lists_every_variant() {
        let mut ranks: Vec<usize> = RootVar::ALL
            .iter()
            .map(|var| match var {
                RootVar::UserTemp => 0,
                RootVar::NpmCache => 1,
                RootVar::NugetHttp => 2,
                RootVar::VscodeVsix => 3,
                RootVar::PipHttp => 4,
                RootVar::Chrome => 5,
                RootVar::Edge => 6,
                RootVar::Brave => 7,
                RootVar::Opera => 8,
                RootVar::Vivaldi => 9,
                RootVar::HuggingFace => 10,
                RootVar::Whisper => 11,
            })
            .collect();
        ranks.dedup();
        assert_eq!(ranks, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
    }
}
