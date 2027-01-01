//! Ce qui est déjà de côté : une ligne par mise de côté, ses fichiers, ses problèmes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zaki_application::text::{detail, display_path};
use zaki_application::{
    EntryKind, Environment, ExecutionSummary, Lang, ListedElement, Listing, Quarantine,
    ReconcileError, Reconciled, partly_purged,
};
use zaki_domain::{ElementStatus, Record, Rule};

use crate::files::{Shown, screen_files, size_text};
use crate::report::substitute;
use crate::words::words;

/// Un fichier de côté.
pub struct Kept {
    pub path: PathBuf,
    pub size: u64,
    pub note: Option<String>,
}

impl Kept {
    pub fn shown(&self) -> Shown<'_> {
        Shown {
            path: &self.path,
            size: Some(self.size),
            note: self.note.as_deref(),
        }
    }
}

#[derive(Default)]
pub struct Aside {
    /// `null` : rien de côté.
    pub view: Value,
    /// Par mise de côté montrée, ses fichiers.
    pub kept: BTreeMap<String, Vec<Kept>>,
    /// Les problèmes, en toutes lettres.
    pub alerts: Vec<String>,
}

impl Aside {
    /// `dir` : le dossier de la quarantaine.
    pub fn new(
        listing: &Listing,
        dir: &Path,
        quarantine: &impl Quarantine,
        rules: &[Rule],
        env: &impl Environment,
    ) -> Self {
        let alerts = alerts(&listing.reconciled, dir);
        let mut rows = Vec::new();
        let mut kept = BTreeMap::new();
        // La plus récente d'abord.
        for execution in listing.executions.iter().rev() {
            let (files, present) = files_of(execution, quarantine);
            let stuck = Stuck::of(execution, rules, env);
            if files.is_empty() && execution.occupied.bytes == 0 && execution.elements.is_ok() {
                continue;
            }
            rows.push(row(execution, &files, &present, &stuck, rules));
            kept.insert(execution.name.clone(), files);
        }
        let (bytes, at_least) = listing.total_occupied();
        let view = if rows.is_empty() {
            Value::Null
        } else {
            json!({ "size": size_text(bytes, at_least), "rows": rows })
        };
        Self { view, kept, alerts }
    }
}

/// Les caches de navigateur en partie supprimés, qui ne reviendront jamais.
struct Stuck {
    items: BTreeSet<u64>,
    /// « Une partie du cache d'Opera a déjà été supprimée. », une par navigateur.
    why: BTreeSet<String>,
}

impl Stuck {
    fn of(execution: &ExecutionSummary, rules: &[Rule], env: &impl Environment) -> Self {
        let elements = execution.elements.as_deref().unwrap_or_default();
        let (mut items, mut why) = (BTreeSet::new(), BTreeSet::new());
        for (var, left) in partly_purged(elements, rules, env) {
            items.extend(left);
            let rule = rules.iter().find(|rule| rule.root == var);
            why.extend(rule.and_then(|rule| Some(words(&rule.id)?.partly_deleted())));
        }
        Self { items, why }
    }
}

/// `present` : les éléments bien là.
fn row(
    execution: &ExecutionSummary,
    files: &[Kept],
    present: &BTreeSet<u64>,
    stuck: &Stuck,
    rules: &[Rule],
) -> Value {
    let approved = execution.header.as_ref().map(|header| header.approved_at);
    let occupied = &execution.occupied;
    let to_check = files.len() - present.len();
    let left = present.intersection(&stuck.items).count();
    let restorable = present.len() > left;
    let mut problems: Vec<String> = stuck.why.iter().cloned().collect();
    if !problems.is_empty() && left > 0 {
        problems.push(match (restorable, to_check, left) {
            // Seulement si toute la ligne est perdue : le bouton la supprime entière.
            (false, 0, _) => {
                "Le reste ne peut plus être remis en place ; vous pouvez le supprimer.".to_owned()
            }
            (_, _, 1) => format!("{} ne peut plus être remis en place.", screen_files(left)),
            _ => format!(
                "{} ne peuvent plus être remis en place.",
                screen_files(left)
            ),
        });
    }
    problems.extend(match (&execution.elements, to_check) {
        (Err(_), _) => Some(format!(
            "Liste illisible : ces fichiers ne sont pas touchés. Ils sont dans {}",
            display_path(&execution.folder)
        )),
        (_, 0) => None,
        (_, n) => Some(format!("{} à vérifier : voir la liste.", screen_files(n))),
    });
    let browsers = rules.iter().filter(|rule| rule.root.is_browser());
    let browsers: BTreeSet<_> = browsers.map(|rule| &rule.id).collect();
    let mut elements = execution.elements.iter().flatten();
    let browser = elements.any(|element| {
        present.contains(&element.state.planned.item)
            && browsers.contains(&element.state.planned.rule_id)
    });
    json!({
        "id": execution.name,
        "date": approved.and_then(milliseconds),
        "files": screen_files(present.len()),
        "size": size_text(occupied.bytes, occupied.at_least),
        "restorable": restorable,
        "deletable": !present.is_empty(),
        "browser": browser,
        "listed": !files.is_empty(),
        "problem": (!problems.is_empty()).then(|| problems.join(" ")),
    })
}

fn milliseconds(date: SystemTime) -> Option<u64> {
    let elapsed = date.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(elapsed.as_millis()).ok()
}

/// Les fichiers à montrer, et les numéros de ceux qui sont bien là.
fn files_of(
    execution: &ExecutionSummary,
    quarantine: &impl Quarantine,
) -> (Vec<Kept>, BTreeSet<u64>) {
    let mut present = BTreeSet::new();
    let mut files = Vec::new();
    for element in execution.elements.iter().flatten() {
        let (size, note, here) = match &element.state.status {
            // Le disque tranche : le journal ne sait pas ce qui a changé depuis.
            ElementStatus::InQuarantine { identity } => {
                let note = unusual(element, quarantine);
                let here = note.is_none();
                (identity.size, note, here)
            }
            ElementStatus::KeptSubstitute
                if quarantine.kind_of(&element.in_quarantine) != EntryKind::Nothing =>
            {
                let note = substitute(&element.in_quarantine);
                (element.state.planned.identity.size, Some(note), false)
            }
            _ => continue,
        };
        if here {
            present.insert(element.state.planned.item);
        }
        files.push(Kept {
            path: element.state.planned.origin.clone(),
            size,
            note,
        });
    }
    (files, present)
}

/// Pourquoi un fichier de côté n'est pas là où il devrait être.
fn unusual(element: &ListedElement, quarantine: &impl Quarantine) -> Option<String> {
    let place = display_path(&element.in_quarantine);
    match quarantine.kind_of(&element.in_quarantine) {
        EntryKind::File => None,
        EntryKind::Nothing => Some(format!("Introuvable : {place}")),
        EntryKind::Unreadable => Some(format!("Illisible : {place}")),
        _ => Some(format!("Un dossier ou un lien a pris sa place : {place}")),
    }
}

/// Ce que la remise en ordre des journaux signale, une phrase par problème. Plusieurs introuvables
/// d'un même arrêt n'en font qu'une : un cache de navigateur peut en laisser des milliers.
pub fn alerts(reconciled: &[Reconciled], dir: &Path) -> Vec<String> {
    let mut alerts = Vec::new();
    for execution in reconciled.iter().filter(|one| one.needs_attention()) {
        let folder = display_path(&dir.join(&execution.execution));
        match &execution.outcome {
            Err(error) => {
                let why = match error {
                    ReconcileError::Inconsistent(_) => "son journal est incohérent".to_owned(),
                    ReconcileError::Unreadable(_) => "son journal est illisible".to_owned(),
                    ReconcileError::Journal(error) => {
                        format!(
                            "son journal ne peut pas être écrit ({})",
                            detail(Lang::Fr, &error.into())
                        )
                    }
                    ReconcileError::Read(error) => {
                        format!(
                            "le disque ne peut pas être lu ({})",
                            detail(Lang::Fr, &error.into())
                        )
                    }
                };
                alerts.push(format!(
                    "Une mise de côté est laissée telle quelle, {why} : {folder}"
                ));
            }
            Ok(items) => {
                let lost = |record: &Record| matches!(record, Record::Missing { .. });
                let count = items.iter().filter(|item| lost(&item.record)).count();
                if count > 1 {
                    alerts.push(format!(
                        "{} introuvables après un arrêt, sans doute effacés ou changés depuis, par \
                         exemple par un navigateur. Mise de côté : {folder}",
                        screen_files(count)
                    ));
                }
                alerts.extend(items.iter().filter_map(|item| {
                    let origin = display_path(&item.origin);
                    match item.record {
                        Record::Missing { .. } if count > 1 => None,
                        Record::Missing { .. } | Record::RestoreMissing { .. } => {
                            Some(format!("Fichier introuvable après un arrêt : {origin}"))
                        }
                        Record::KeptSubstitute { .. } => Some(substitute(&item.in_quarantine)),
                        _ if item.not_a_file => Some(substitute(&item.in_quarantine)),
                        _ => None,
                    }
                }))
            }
        }
    }
    alerts
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaki_application::ReconciledItem;

    /// Jamais un nom du code : la phrase de la ligne de commande.
    #[test]
    fn a_journal_problem_is_said_in_words() {
        let one = Reconciled {
            execution: "1".into(),
            outcome: Err(ReconcileError::Journal(
                zaki_domain::Cause::JournalTouched.into(),
            )),
        };
        let said = alerts(&[one], Path::new("q")).concat();
        assert!(
            said.contains("(journal modifié par un autre programme)"),
            "{said}"
        );
    }

    /// Un seul introuvable est nommé ; des milliers ne font qu'une alerte, avec leur nombre.
    #[test]
    fn many_lost_files_are_one_alert() {
        let shown = |count: u64, others: &[Record]| {
            let lost = (0..count).map(|item| Record::Missing { item });
            let item = |(item, record)| ReconciledItem {
                record,
                origin: format!("f{item}").into(),
                in_quarantine: "q".into(),
                not_a_file: false,
            };
            let one = Reconciled {
                execution: "1".into(),
                outcome: Ok(lost.chain(others.to_vec()).enumerate().map(item).collect()),
            };
            alerts(&[one], Path::new("quarantaine"))
        };
        let one = shown(1, &[]);
        assert!(one.len() == 1 && one[0].contains("f0"), "{one:?}");
        let many = shown(3000, &[]);
        assert_eq!(many.len(), 1);
        assert!(many[0].starts_with(&screen_files(3000)), "{many:?}");
        // Un fichier qui a vraiment été de côté, ou un substitut, garde son alerte.
        let others = [
            Record::RestoreMissing { item: 3000 },
            Record::KeptSubstitute { item: 3001 },
        ];
        let mixed = shown(3000, &others);
        assert_eq!(mixed.len(), 3, "{mixed:?}");
        assert!(mixed[1].contains("f3000"), "{mixed:?}");
    }
}
