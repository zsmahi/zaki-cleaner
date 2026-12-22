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
}

impl RootVar {
    /// Toutes les variables : la quarantaine est comparée à chacune de leurs racines.
    pub const ALL: [RootVar; 1] = [RootVar::UserTemp];
}

#[cfg(test)]
mod root_var_tests {
    use super::RootVar;

    /// Une nouvelle variante fait échouer la compilation ici : l'ajouter à `ALL`.
    #[test]
    fn all_lists_every_variant() {
        for var in RootVar::ALL {
            match var {
                RootVar::UserTemp => {}
            }
        }
        assert_eq!(RootVar::ALL.len(), 1);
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

#[derive(Debug, Clone, PartialEq, Eq)]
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
}
