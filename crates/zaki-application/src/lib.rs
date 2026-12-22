//! Cas d'usage de Zaki Cleaner : chargement des règles, scan, plan.

#![forbid(unsafe_code)]

mod execute;
mod plan;
mod ports;
mod quarantine;
mod rules;
mod scan;

pub use execute::{ExecutionReport, ItemResult, ReconcileError, execute, reconcile_all};
pub use plan::{PrepareError, Prepared, prepare};
pub use ports::{Environment, FileSystem, Journal, Outcome, QuarantineStore, RootCheck};
pub use quarantine::{QuarantineRefused, validate_quarantine_dir};
pub use rules::{RuleError, builtin_rules, parse_rule};
pub use scan::{IssueKind, ScanIssue, ScanReport, scan};
