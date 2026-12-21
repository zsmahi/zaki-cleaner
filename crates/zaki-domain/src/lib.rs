//! Domaine de Zaki Cleaner : règles et décisions, sans entrées-sorties.

#![forbid(unsafe_code)]

mod evaluate;
mod finding;
mod plan;
mod protected;
mod rule;
#[cfg(test)]
mod test_support;

pub use evaluate::{EvaluationIssue, evaluate};
pub use finding::{Candidate, Finding, TargetIdentity};
pub use plan::{ApprovedPlan, CleaningPlan, PlanRefusal, PlanRefused};
pub use protected::{InvalidProtectedPath, ProtectedPaths};
pub use rule::{Platform, ProposedAction, RiskLevel, RootVar, Rule, RuleId};
