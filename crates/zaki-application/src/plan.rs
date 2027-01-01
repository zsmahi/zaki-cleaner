//! Préparer un plan à partir d'un scan : ce qui sera montré avant la confirmation.

use zaki_domain::{CleaningPlan, Finding, PlanRefusal, PlanRefused};

use crate::scan::{ScanReport, SkippedRule};

/// Plan proposé, et constats écartés parce qu'ils sont sur un autre volume que la
/// quarantaine : affichés à part, jamais traités en v0.2.
#[derive(Debug, PartialEq, Eq)]
pub struct Prepared {
    pub plan: Result<CleaningPlan, PlanRefused>,
    pub other_volume: Vec<Finding>,
    /// Règles écartées au scan : rappelées avec le plan, avant la question.
    pub skipped: Vec<SkippedRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareError {
    /// Une racine a été refusée au scan : aucun plan.
    RefusedRoot,
}

/// Garde l'ordre du scan. `quarantine_volume` : volume de la quarantaine.
///
/// Tous les constats sont vérifiés avant d'écarter ceux d'un autre volume : une
/// suppression ou un risque non faible refuse le plan, où qu'il soit, avec sa raison.
pub fn prepare(report: &ScanReport, quarantine_volume: u64) -> Result<Prepared, PrepareError> {
    if report.has_refused_root() {
        return Err(PrepareError::RefusedRoot);
    }
    let (same, other_volume): (Vec<Finding>, Vec<Finding>) = report
        .findings
        .iter()
        .cloned()
        .partition(|finding| finding.identity.volume == quarantine_volume);
    let plan = match CleaningPlan::new(report.findings.clone()) {
        Err(refused) if !refused.reasons.contains(&PlanRefusal::Empty) => Err(refused),
        _ => CleaningPlan::new(same),
    };
    Ok(Prepared {
        plan,
        other_volume,
        skipped: report.skipped.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{IssueKind, ScanIssue};
    use std::path::PathBuf;
    use std::time::SystemTime;
    use zaki_domain::{ProposedAction, RiskLevel, RuleId, TargetIdentity};

    fn finding(path: &str, volume: u64) -> Finding {
        Finding {
            rule_id: RuleId("temp.user".into()),
            rule_version: 1,
            path: abs(path),
            identity: TargetIdentity {
                volume,
                file: 1,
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

    /// Chemin absolu sur tous les OS : `C:\tmp\a` sous Windows.
    fn abs(path: &str) -> PathBuf {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', "\\")).into()
        } else {
            path.into()
        }
    }

    fn report(findings: Vec<Finding>) -> ScanReport {
        ScanReport {
            findings,
            issues: vec![],
            skipped: vec![],
        }
    }

    #[test]
    fn refused_root_gives_no_plan() {
        let mut refused = report(vec![finding("/tmp/a", 1)]);
        refused.issues.push(ScanIssue {
            path: Some(abs("/tmp")),
            kind: IssueKind::RootNotAllowed,
        });
        assert_eq!(prepare(&refused, 1), Err(PrepareError::RefusedRoot));
    }

    #[test]
    fn other_volume_findings_are_kept_apart() {
        let prepared =
            prepare(&report(vec![finding("/tmp/a", 1), finding("/tmp/b", 2)]), 1).unwrap();
        assert_eq!(prepared.other_volume, vec![finding("/tmp/b", 2)]);
        assert_eq!(prepared.plan.unwrap().entries(), &[finding("/tmp/a", 1)]);
    }

    #[test]
    fn only_other_volume_gives_empty_plan() {
        let prepared = prepare(&report(vec![finding("/tmp/b", 2)]), 1).unwrap();
        assert_eq!(prepared.plan.unwrap_err().reasons, vec![PlanRefusal::Empty]);
        assert_eq!(prepared.other_volume.len(), 1);
    }

    /// La raison d'un refus n'est jamais perdue parce que le constat est ailleurs.
    #[test]
    fn delete_on_other_volume_refuses_plan() {
        let mut delete = finding("/tmp/b", 2);
        delete.action = ProposedAction::Delete;
        let prepared = prepare(&report(vec![finding("/tmp/a", 1), delete.clone()]), 1).unwrap();
        assert_eq!(
            prepared.plan.unwrap_err().reasons,
            vec![PlanRefusal::DeleteAction(abs("/tmp/b"))]
        );
        assert_eq!(prepared.other_volume, vec![delete]);
    }

    #[test]
    fn plan_keeps_scan_order() {
        let findings = vec![
            finding("/tmp/b", 1),
            finding("/tmp/a", 1),
            finding("/tmp/c", 1),
        ];
        let prepared = prepare(&report(findings.clone()), 1).unwrap();
        assert_eq!(prepared.plan.unwrap().entries(), findings.as_slice());
    }
}
