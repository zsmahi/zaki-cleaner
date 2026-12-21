//! Cas d'usage de Zaki Cleaner : chargement des règles, scan, plan.

#![forbid(unsafe_code)]

mod plan;
mod ports;
mod rules;
mod scan;

pub use plan::{PrepareError, Prepared, prepare};
pub use ports::{Environment, FileSystem};
pub use rules::{RuleError, builtin_rules, parse_rule};
pub use scan::{IssueKind, ScanIssue, ScanReport, scan};
