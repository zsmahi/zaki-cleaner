//! Plan de nettoyage : les constats retenus, vérifiés en bloc, puis approuvés.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::{Finding, ProposedAction, RiskLevel};

/// Raison d'un refus de plan. Le plan est refusé en entier : aucun constat n'est
/// écarté en silence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanRefusal {
    Empty,
    /// Suppression : non exécutable en v0.2.
    DeleteAction(PathBuf),
    HighRisk(PathBuf),
    DuplicatePath(PathBuf),
}

/// Toutes les raisons du refus, dans l'ordre des constats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanRefused {
    pub reasons: Vec<PlanRefusal>,
}

/// Plan vérifié, pas encore approuvé : ce qui est montré avant la confirmation.
/// Il ne se construit que par `new`, donc avec ses vérifications.
///
/// ```compile_fail
/// let plan = zaki_domain::CleaningPlan { entries: Vec::new() };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleaningPlan {
    entries: Vec<Finding>,
}

impl CleaningPlan {
    /// Non vide, mise en quarantaine seulement, aucun risque élevé, chemins uniques.
    /// Deux liens physiques d'un même fichier sont deux entrées.
    pub fn new(selected: Vec<Finding>) -> Result<Self, PlanRefused> {
        let mut reasons = Vec::new();
        if selected.is_empty() {
            reasons.push(PlanRefusal::Empty);
        }
        let mut seen = BTreeSet::new();
        for finding in &selected {
            if finding.action == ProposedAction::Delete {
                reasons.push(PlanRefusal::DeleteAction(finding.path.clone()));
            }
            if finding.risk == RiskLevel::High {
                reasons.push(PlanRefusal::HighRisk(finding.path.clone()));
            }
            if !seen.insert(&finding.path) {
                reasons.push(PlanRefusal::DuplicatePath(finding.path.clone()));
            }
        }
        if reasons.is_empty() {
            Ok(Self { entries: selected })
        } else {
            Err(PlanRefused { reasons })
        }
    }

    pub fn entries(&self) -> &[Finding] {
        &self.entries
    }

    /// Seul chemin vers un plan approuvé : l'approbation vit en mémoire, avec le
    /// processus (ADR 0001).
    pub fn approve(self) -> ApprovedPlan {
        ApprovedPlan {
            entries: self.entries,
        }
    }
}

/// Plan approuvé : exactement ce qui a été montré. Il ne se construit qu'en
/// approuvant un `CleaningPlan` ; ses entrées ne se modifient pas.
///
/// ```compile_fail
/// let plan = zaki_domain::ApprovedPlan { entries: Vec::new() };
/// ```
///
/// Pas de `Clone` : une exécution consomme le plan, qui ne s'exécute qu'une fois.
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovedPlan {
    entries: Vec<Finding>,
}

impl ApprovedPlan {
    pub fn entries(&self) -> &[Finding] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::abs;
    use crate::{RuleId, TargetIdentity};
    use std::time::SystemTime;

    fn finding(path: &str, file: u128) -> Finding {
        Finding {
            rule_id: RuleId("temp.user".into()),
            rule_version: 1,
            path: abs(path),
            identity: TargetIdentity {
                volume: 1,
                file,
                size: 10,
                modified: SystemTime::UNIX_EPOCH,
            },
            link_count: Some(1),
            allocated: Some(10),
            risk: RiskLevel::Low,
            action: ProposedAction::Quarantine,
            explanation: ["Fichiers temporaires.".into(), "Temporary files.".into()],
        }
    }

    fn reasons(selected: Vec<Finding>) -> Vec<PlanRefusal> {
        CleaningPlan::new(selected).unwrap_err().reasons
    }

    #[test]
    fn valid_plan_keeps_order() {
        let selected = vec![finding("/tmp/b", 2), finding("/tmp/a", 1)];
        let plan = CleaningPlan::new(selected.clone()).unwrap();
        assert_eq!(plan.entries(), selected.as_slice());
        assert_eq!(plan.approve().entries(), selected.as_slice());
    }

    #[test]
    fn empty_plan_is_refused() {
        assert_eq!(reasons(vec![]), vec![PlanRefusal::Empty]);
    }

    #[test]
    fn delete_finding_refuses_whole_plan() {
        let mut delete = finding("/tmp/b", 2);
        delete.action = ProposedAction::Delete;
        assert_eq!(
            reasons(vec![finding("/tmp/a", 1), delete]),
            vec![PlanRefusal::DeleteAction(abs("/tmp/b"))]
        );
    }

    /// Un risque moyen n'est pris que nommé ou coché (plan v0.5.1) ; un risque élevé, jamais.
    #[test]
    fn only_high_risk_is_refused() {
        let mut medium = finding("/tmp/a", 1);
        medium.risk = RiskLevel::Medium;
        assert!(CleaningPlan::new(vec![medium]).is_ok());
        let mut high = finding("/tmp/a", 1);
        high.risk = RiskLevel::High;
        assert_eq!(
            reasons(vec![high]),
            vec![PlanRefusal::HighRisk(abs("/tmp/a"))]
        );
    }

    #[test]
    fn duplicate_path_is_refused() {
        assert_eq!(
            reasons(vec![finding("/tmp/a", 1), finding("/tmp/a", 1)]),
            vec![PlanRefusal::DuplicatePath(abs("/tmp/a"))]
        );
    }

    #[test]
    fn all_reasons_are_listed() {
        let mut delete = finding("/tmp/a", 1);
        delete.action = ProposedAction::Delete;
        let mut high = finding("/tmp/b", 2);
        high.risk = RiskLevel::High;
        assert_eq!(
            reasons(vec![delete, high, finding("/tmp/b", 2)]),
            vec![
                PlanRefusal::DeleteAction(abs("/tmp/a")),
                PlanRefusal::HighRisk(abs("/tmp/b")),
                PlanRefusal::DuplicatePath(abs("/tmp/b")),
            ]
        );
    }

    #[test]
    fn hard_links_are_two_entries() {
        let plan = CleaningPlan::new(vec![finding("/tmp/a", 7), finding("/tmp/b", 7)]).unwrap();
        assert_eq!(plan.entries().len(), 2);
    }
}
