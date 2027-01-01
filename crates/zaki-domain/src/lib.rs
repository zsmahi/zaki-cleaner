//! Domaine de Zaki Cleaner : règles et décisions, sans entrées-sorties.

#![forbid(unsafe_code)]

mod cache_index;
mod detail;
mod evaluate;
mod finding;
mod history;
mod journal;
mod plan;
mod profile;
mod protected;
mod purge;
mod reconcile;
mod rule;
#[cfg(test)]
mod test_support;

pub use cache_index::{is_cache_index, lacks_cache_index};
pub use detail::{Cause, Detail};
pub use evaluate::{EvaluationIssue, evaluate};
pub use finding::{Candidate, Finding, TargetIdentity};
pub use history::{
    Begun, Freed, FreedSpace, HistoryNote, Operation, Past, PastOperation, PastOutcome, past,
};
pub use journal::{Failure, Header, IgnoreReason, JOURNAL_SCHEMA, PURGE_SCHEMA, Planned, Record};
pub use plan::{ApprovedPlan, CleaningPlan, PlanRefusal, PlanRefused};
pub use profile::ProfileName;
pub use protected::{InvalidProtectedPath, ProtectedPaths, is_within};
pub use purge::{ApprovedPurge, Comparison, PurgeEntry, PurgePlan, Shown, compare_with_journal};
pub use reconcile::{
    ElementState, ElementStatus, Inconsistent, Observed, Seen, element_states, reconcile_purge,
    reconcile_quarantine, reconcile_restore,
};
pub use rule::{Platform, ProposedAction, RiskLevel, RootVar, Rule, RuleId};
