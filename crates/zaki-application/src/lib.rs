//! Cas d'usage de Zaki Cleaner : règles, scan, plan, nettoyage et restauration.

#![forbid(unsafe_code)]

mod command;
mod execute;
mod plan;
mod ports;
mod quarantine;
mod restore;
mod rules;
mod scan;

pub use command::{
    CleanReport, ExecutionSummary, ListedElement, Listing, Reconciled, ReconciledItem, clean, list,
    quarantine_volume,
};
pub use execute::{ExecutionReport, ItemResult, ReconcileError};
pub use plan::{PrepareError, Prepared, prepare};
pub use ports::{
    Environment, Execution, FileSystem, Journal, LockedQuarantine, Outcome, Quarantine,
    QuarantineStore, QuarantineUnavailable, RootCheck,
};
pub use quarantine::{QuarantineRefused, validate_quarantine_dir};
pub use restore::{RestoreRefused, RestoreReport, RestoreResult, RestoredItem, restore};
pub use rules::{RuleError, builtin_rules, parse_rule};
pub use scan::{IssueKind, ScanIssue, ScanReport, scan};
