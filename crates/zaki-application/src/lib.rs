//! Cas d'usage de Zaki Cleaner : chargement des règles, scan.

#![forbid(unsafe_code)]

mod ports;
mod rules;
mod scan;

pub use ports::{Environment, FileSystem};
pub use rules::{RuleError, builtin_rules, parse_rule};
pub use scan::{IssueKind, ScanIssue, ScanReport, scan};
