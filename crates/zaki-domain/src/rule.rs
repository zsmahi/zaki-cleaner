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
