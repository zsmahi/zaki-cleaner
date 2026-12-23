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
}

impl RootVar {
    /// Toutes les variables : la quarantaine est comparée à chacune de leurs racines.
    pub const ALL: [RootVar; 5] = [
        RootVar::UserTemp,
        RootVar::NpmCache,
        RootVar::NugetHttp,
        RootVar::VscodeVsix,
        RootVar::PipHttp,
    ];
}

#[cfg(test)]
mod root_var_tests {
    use super::RootVar;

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
            })
            .collect();
        ranks.dedup();
        assert_eq!(ranks, [0, 1, 2, 3, 4]);
    }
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
    pub explanation: String,
    /// Noms des processus qui se servent peut-être de la racine ; vide : aucun connu.
    pub used_by: Vec<String>,
}
