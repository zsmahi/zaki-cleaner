//! Cas d'usage de Zaki Cleaner : règles, scan, plan, nettoyage, restauration et purge.

#![forbid(unsafe_code)]

mod browser;
mod command;
mod execute;
mod history;
mod lang;
mod plan;
mod ports;
mod purge;
mod quarantine;
mod restore;
mod rules;
mod scan;
pub mod text;
mod tools;

pub use browser::{CacheLeft, partly_purged};
pub use command::{
    CleanReport, ExecutionRefused, ExecutionSummary, ListedElement, Listing, Occupied, Reconciled,
    ReconciledItem, Selector, clean, list, quarantine_volume,
};
pub use execute::{ExecutionReport, ItemResult, ReconcileError};
pub use history::history;
pub use lang::Lang;
#[doc(hidden)]
pub use lang::same_values;
pub use plan::{PrepareError, Prepared, prepare};
pub use ports::{
    CacheFolder, EntryKind, Environment, Execution, FileSystem, FoundEntry, Inspected, Journal,
    LockedQuarantine, Outcome, Processes, Progress, Quarantine, QuarantineStore,
    QuarantineUnavailable, RootCheck, Step, TooRecent, Visited, Visitor,
};
pub use purge::{
    ExcludedItem, NotPurgeable, PreparedPurge, PurgeReport, PurgeResult, PurgedItem, prepare_purge,
    purge,
};
pub use quarantine::{QuarantineRefused, validate_quarantine_dir};
pub use restore::{RestoreReport, RestoreResult, RestoredItem, restore};
pub use rules::{RuleError, RuleProblem, builtin_rules, parse_rule, rules_for};
pub use scan::{
    BrowserSkip, IssueKind, ProfileListProblem, ScanIssue, ScanReport, SkipReason, SkippedRule,
    scan, scan_while,
};
pub use tools::{ToolsInUse, tools_in_use};
