use std::path::PathBuf;
use std::time::SystemTime;

use crate::{ProposedAction, RiskLevel, RuleId};

/// Ce qui distingue un fichier précis au moment du scan ; revérifié avant toute action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetIdentity {
    pub volume: u64,
    pub file: u128,
    pub size: u64,
    pub modified: SystemTime,
}

/// Fichier rencontré pendant le scan, avant évaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub identity: TargetIdentity,
    /// Unix : `ctime` ; Windows : date de création.
    pub changed: SystemTime,
    /// `None` : non lu (Windows en v0.1).
    pub link_count: Option<u64>,
    /// Place sur le disque, pour l'affichage seul ; `None` : non lue.
    pub allocated: Option<u64>,
    pub owned_by_user: bool,
}

/// Candidat retenu par une règle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule_id: RuleId,
    pub rule_version: u32,
    pub path: PathBuf,
    pub identity: TargetIdentity,
    pub link_count: Option<u64>,
    /// Place sur le disque au scan ; hors de l'identité.
    pub allocated: Option<u64>,
    pub risk: RiskLevel,
    pub action: ProposedAction,
    /// En français, puis en anglais.
    pub explanation: [String; 2],
}
