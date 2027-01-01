use std::time::SystemTime;

use crate::{Candidate, Finding, ProtectedPaths, Rule};

/// Fait anormal relevé en évaluant un candidat : signalé, jamais ignoré.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EvaluationIssue {
    FutureTimestamp,
    ProtectedTarget,
}

impl Rule {
    /// La date `latest` est-elle trop récente pour la règle ? Une date future est une erreur.
    /// Sans âge minimal, tout le dossier est pris : aucune date ne compte, même future.
    pub fn too_recent(&self, latest: SystemTime, now: SystemTime) -> Result<bool, EvaluationIssue> {
        if self.min_age.is_zero() {
            return Ok(false);
        }
        now.duration_since(latest)
            .map(|age| age < self.min_age)
            .map_err(|_| EvaluationIssue::FutureTimestamp)
    }
}

/// `Ok(None)` : la règle écarte le candidat ; `Err` : un problème à signaler.
pub fn evaluate(
    rule: &Rule,
    candidate: &Candidate,
    protected: &ProtectedPaths,
    now: SystemTime,
) -> Result<Option<Finding>, EvaluationIssue> {
    // Sous une racine acceptée, une cible protégée trahit un défaut : on le signale.
    if !protected.allows_target(&candidate.path) {
        return Err(EvaluationIssue::ProtectedTarget);
    }
    // Un fichier extrait d'une archive garde une vieille date de modification.
    let reference = candidate.identity.modified.max(candidate.changed);
    if rule.too_recent(reference, now)? || !candidate.owned_by_user {
        return Ok(None);
    }
    Ok(Some(Finding {
        rule_id: rule.id.clone(),
        rule_version: rule.version,
        path: candidate.path.clone(),
        identity: candidate.identity.clone(),
        link_count: candidate.link_count,
        allocated: candidate.allocated,
        risk: rule.risk,
        action: rule.action,
        explanation: rule.explanation.clone(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::abs;
    use crate::{Platform, ProposedAction, RiskLevel, RootVar, RuleId, TargetIdentity};
    use std::time::Duration;

    const DAY: u64 = 24 * 60 * 60;

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000)
    }

    /// Négatif : dans le futur.
    fn days_ago(days: i64) -> SystemTime {
        let offset = Duration::from_secs(days.unsigned_abs() * DAY);
        if days >= 0 {
            now() - offset
        } else {
            now() + offset
        }
    }

    /// Un cache entier : le laisser à moitié serait pire que de prendre un fichier daté de demain.
    #[test]
    fn rule_without_age_takes_every_date() {
        let mut whole = rule();
        whole.min_age = Duration::ZERO;
        for days in [-400, -1, 0, 1, 400] {
            assert_eq!(whole.too_recent(days_ago(days), now()), Ok(false), "{days}");
        }
    }

    fn rule() -> Rule {
        Rule {
            id: RuleId("temp.user".into()),
            version: 1,
            platforms: vec![Platform::Linux],
            root: RootVar::UserTemp,
            min_age: Duration::from_secs(7 * DAY),
            risk: RiskLevel::Low,
            action: ProposedAction::Quarantine,
            explanation: [
                "Fichiers temporaires âgés d'au moins 7 jours.".into(),
                "Temporary files.".into(),
            ],
            used_by: Vec::new(),
        }
    }

    fn candidate(
        path: &str,
        modified_days_ago: i64,
        changed_days_ago: i64,
        owned: bool,
    ) -> Candidate {
        Candidate {
            path: abs(path),
            identity: TargetIdentity {
                volume: 1,
                file: 42,
                size: 10,
                modified: days_ago(modified_days_ago),
            },
            changed: days_ago(changed_days_ago),
            link_count: Some(1),
            allocated: Some(10),
            owned_by_user: owned,
        }
    }

    fn protected() -> ProtectedPaths {
        ProtectedPaths::new(vec![abs("/home/z")], vec![abs("/home/z/Documents")]).unwrap()
    }

    fn eval(candidate: Candidate) -> Result<Option<Finding>, EvaluationIssue> {
        evaluate(&rule(), &candidate, &protected(), now())
    }

    #[test]
    fn keeps_old_owned_file() {
        let found = eval(candidate("/tmp/a", 8, 8, true));
        let Ok(Some(finding)) = found else {
            panic!("constat attendu, obtenu {found:?}");
        };
        assert_eq!(finding.rule_id, RuleId("temp.user".into()));
        assert_eq!(finding.path, abs("/tmp/a"));
        assert_eq!(finding.action, ProposedAction::Quarantine);
    }

    #[test]
    fn keeps_file_exactly_min_age_old() {
        let found = eval(candidate("/tmp/a", 7, 7, true));
        assert!(matches!(found, Ok(Some(_))), "{found:?}");
    }

    #[test]
    fn skips_recent_file() {
        let found = eval(candidate("/tmp/a", 6, 6, true));
        assert!(matches!(found, Ok(None)), "{found:?}");
    }

    #[test]
    fn skips_recently_extracted_file() {
        let found = eval(candidate("/tmp/a", 30, 1, true));
        assert!(matches!(found, Ok(None)), "{found:?}");
    }

    #[test]
    fn skips_other_users_file() {
        let found = eval(candidate("/tmp/a", 8, 8, false));
        assert!(matches!(found, Ok(None)), "{found:?}");
    }

    #[test]
    fn reports_future_timestamp() {
        let found = eval(candidate("/tmp/a", -1, 8, true));
        assert_eq!(found, Err(EvaluationIssue::FutureTimestamp));
    }

    #[test]
    fn reports_future_change_date() {
        let found = eval(candidate("/tmp/a", 8, -1, true));
        assert_eq!(found, Err(EvaluationIssue::FutureTimestamp));
    }

    #[test]
    fn reports_protected_target() {
        let found = eval(candidate("/home/z/Documents/a", 8, 8, true));
        assert_eq!(found, Err(EvaluationIssue::ProtectedTarget));
    }
}
