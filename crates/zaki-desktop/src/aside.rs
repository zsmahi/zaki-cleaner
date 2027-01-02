//! Ce qui est déjà de côté : une ligne par mise de côté, ses fichiers, ses problèmes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use zaki_application::text::{detail, display_path, reminder, screen_size};
use zaki_application::{
    EntryKind, Environment, ExecutionSummary, Lang, ListedElement, Listing, Quarantine,
    ReconcileError, Reconciled, partly_purged, tr,
};
use zaki_domain::{Detail, ElementStatus, Record, Rule};

use crate::files::{Shown, screen_files, size_text};
use crate::problem::Line;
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
    pub alerts: Vec<Alert>,
    /// Pour le rapport de problème.
    pub facts: Vec<Line>,
}

impl Aside {
    /// Rien n'a jamais été mis de côté.
    pub fn empty() -> Self {
        Self {
            facts: facts(0, (0, false), 0),
            ..Self::default()
        }
    }

    /// `dir` : le dossier de la quarantaine.
    pub fn new(
        lang: Lang,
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
            let (files, present) = files_of(lang, execution, quarantine);
            let stuck = Stuck::of(lang, execution, rules, env);
            if files.is_empty() && execution.occupied.bytes == 0 && execution.elements.is_ok() {
                continue;
            }
            rows.push(row(lang, execution, &files, &present, &stuck, rules));
            kept.insert(execution.name.clone(), files);
        }
        let (bytes, at_least) = listing.total_occupied();
        let executions = listing.executions.iter();
        let unreadable = executions.filter(|one| one.elements.is_err()).count();
        let facts = facts(rows.len(), (bytes, at_least), unreadable);
        let view = if rows.is_empty() {
            Value::Null
        } else {
            let old = listing.old_occupied();
            json!({
                "size": size_text(lang, bytes, at_least),
                "reminder": old.map(|(bytes, least)| reminder(lang, &screen_size(lang, bytes), least)),
                "rows": rows,
            })
        };
        Self {
            view,
            kept,
            alerts,
            facts,
        }
    }
}

fn facts(sets: usize, (bytes, at_least): (u64, bool), unreadable: usize) -> Vec<Line> {
    let aside = Line::Aside {
        sets,
        bytes,
        at_least,
    };
    vec![aside, Line::Journals(unreadable)]
}

/// Les caches de navigateur en partie supprimés, qui ne reviendront jamais.
struct Stuck {
    items: BTreeSet<u64>,
    /// « Une partie du cache d'Opera a déjà été supprimée. », une par navigateur.
    why: BTreeSet<String>,
}

impl Stuck {
    fn of(
        lang: Lang,
        execution: &ExecutionSummary,
        rules: &[Rule],
        env: &impl Environment,
    ) -> Self {
        let elements = execution.elements.as_deref().unwrap_or_default();
        let (mut items, mut why) = (BTreeSet::new(), BTreeSet::new());
        for (var, left) in partly_purged(elements, rules, env) {
            items.extend(left);
            let rule = rules.iter().find(|rule| rule.root == var);
            why.extend(rule.and_then(|rule| Some(words(lang, &rule.id)?.partly_deleted(lang))));
        }
        Self { items, why }
    }
}

/// `present` : les éléments bien là.
fn row(
    lang: Lang,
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
                tr!(
                    lang,
                    "Le reste ne peut plus être remis en place ; vous pouvez le supprimer.",
                    "The rest can no longer be put back; you can delete it."
                )
            }
            (_, _, 1) => tr!(
                lang,
                "{} ne peut plus être remis en place.",
                "{} can no longer be put back.",
                screen_files(lang, left)
            ),
            _ => tr!(
                lang,
                "{} ne peuvent plus être remis en place.",
                "{} can no longer be put back.",
                screen_files(lang, left)
            ),
        });
    }
    problems.extend(match (&execution.elements, to_check) {
        (Err(_), _) => Some(tr!(
            lang,
            "Liste illisible : ces fichiers ne sont pas touchés. Ils sont dans {}",
            "List unreadable: these files are not touched. They are in {}",
            display_path(&execution.folder)
        )),
        (_, 0) => None,
        (_, n) => Some(tr!(
            lang,
            "{} à vérifier : voir la liste.",
            "{} to check: see the list.",
            screen_files(lang, n)
        )),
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
        "files": screen_files(lang, present.len()),
        "size": size_text(lang, occupied.bytes, occupied.at_least),
        "restorable": restorable,
        "deletable": !present.is_empty(),
        "browser": browser,
        "listed": !files.is_empty(),
        "problem": (!problems.is_empty()).then(|| problems.join(" ")),
    })
}

pub fn milliseconds(date: SystemTime) -> Option<u64> {
    let elapsed = date.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(elapsed.as_millis()).ok()
}

/// Les fichiers à montrer, et les numéros de ceux qui sont bien là.
pub fn files_of(
    lang: Lang,
    execution: &ExecutionSummary,
    quarantine: &impl Quarantine,
) -> (Vec<Kept>, BTreeSet<u64>) {
    let mut present = BTreeSet::new();
    let mut files = Vec::new();
    for element in execution.elements.iter().flatten() {
        let (size, note, here) = match &element.state.status {
            // Le disque tranche : le journal ne sait pas ce qui a changé depuis.
            ElementStatus::InQuarantine { identity } => {
                let note = unusual(lang, element, quarantine);
                let here = note.is_none();
                (identity.size, note, here)
            }
            ElementStatus::KeptSubstitute
                if quarantine.kind_of(&element.in_quarantine) != EntryKind::Nothing =>
            {
                let note = substitute(lang, &element.in_quarantine);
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
fn unusual(lang: Lang, element: &ListedElement, quarantine: &impl Quarantine) -> Option<String> {
    let place = display_path(&element.in_quarantine);
    match quarantine.kind_of(&element.in_quarantine) {
        EntryKind::File => None,
        EntryKind::Nothing => Some(tr!(lang, "Introuvable : {place}", "Not found: {place}")),
        EntryKind::Unreadable => Some(tr!(lang, "Illisible : {place}", "Cannot be read: {place}")),
        _ => Some(tr!(
            lang,
            "Un dossier ou un lien a pris sa place : {place}",
            "A folder or a link has taken its place: {place}"
        )),
    }
}

/// Un problème vu en remettant les journaux en ordre. Gardé jusqu'à la fermeture, en données :
/// la langue peut changer entre-temps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alert {
    /// Une mise de côté laissée telle quelle.
    Left {
        why: Broken,
        folder: PathBuf,
    },
    /// Plusieurs introuvables d'un même arrêt.
    ManyLost {
        count: usize,
        folder: PathBuf,
    },
    Lost(PathBuf),
    /// Son chemin dans la quarantaine.
    Substitute(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Broken {
    Inconsistent,
    Unreadable,
    NotWritten(Detail),
    DiskUnreadable(Detail),
}

impl Alert {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Self::Left { why, folder } => {
                let why = match why {
                    Broken::Inconsistent => tr!(
                        lang,
                        "son journal est incohérent",
                        "its journal is inconsistent"
                    ),
                    Broken::Unreadable => tr!(
                        lang,
                        "son journal est illisible",
                        "its journal cannot be read"
                    ),
                    Broken::NotWritten(error) => tr!(
                        lang,
                        "son journal ne peut pas être écrit ({})",
                        "its journal cannot be written ({})",
                        detail(lang, error)
                    ),
                    Broken::DiskUnreadable(error) => tr!(
                        lang,
                        "le disque ne peut pas être lu ({})",
                        "the disk cannot be read ({})",
                        detail(lang, error)
                    ),
                };
                tr!(
                    lang,
                    "Une mise de côté est laissée telle quelle, {why} : {}",
                    "A set-aside is left as it is, {why}: {}",
                    display_path(folder)
                )
            }
            Self::ManyLost { count, folder } => tr!(
                lang,
                "{} introuvables après un arrêt, sans doute effacés ou changés depuis, par exemple par un navigateur. Mise de côté : {}",
                "{} not found after an interruption, probably deleted or changed since, for example by a browser. Set-aside: {}",
                screen_files(lang, *count),
                display_path(folder)
            ),
            Self::Lost(origin) => tr!(
                lang,
                "Fichier introuvable après un arrêt : {}",
                "File not found after an interruption: {}",
                display_path(origin)
            ),
            Self::Substitute(in_quarantine) => substitute(lang, in_quarantine),
        }
    }
}

/// Ce que la remise en ordre des journaux signale, une alerte par problème. Plusieurs introuvables
/// d'un même arrêt n'en font qu'une : un cache de navigateur peut en laisser des milliers.
pub fn alerts(reconciled: &[Reconciled], dir: &Path) -> Vec<Alert> {
    let mut alerts = Vec::new();
    for execution in reconciled.iter().filter(|one| one.needs_attention()) {
        let folder = dir.join(&execution.execution);
        match &execution.outcome {
            Err(error) => {
                let why = match error {
                    ReconcileError::Inconsistent(_) => Broken::Inconsistent,
                    ReconcileError::Unreadable(_) => Broken::Unreadable,
                    ReconcileError::Journal(error) => Broken::NotWritten(error.into()),
                    ReconcileError::Read(error) => Broken::DiskUnreadable(error.into()),
                };
                alerts.push(Alert::Left { why, folder });
            }
            Ok(items) => {
                let lost = |record: &Record| matches!(record, Record::Missing { .. });
                let count = items.iter().filter(|item| lost(&item.record)).count();
                if count > 1 {
                    alerts.push(Alert::ManyLost { count, folder });
                }
                alerts.extend(items.iter().filter_map(|item| match item.record {
                    Record::Missing { .. } if count > 1 => None,
                    Record::Missing { .. } | Record::RestoreMissing { .. } => {
                        Some(Alert::Lost(item.origin.clone()))
                    }
                    Record::KeptSubstitute { .. } => {
                        Some(Alert::Substitute(item.in_quarantine.clone()))
                    }
                    _ if item.not_a_file => Some(Alert::Substitute(item.in_quarantine.clone())),
                    _ => None,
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
        let said = alerts(&[one], Path::new("q"))[0].clone();
        let english = said.text(Lang::En);
        assert!(
            english.contains("(journal changed by another program)"),
            "{english}"
        );
        let said = said.text(Lang::Fr);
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
            let found = alerts(&[one], Path::new("quarantaine"));
            let texts = found.iter().map(|alert| alert.text(Lang::Fr));
            texts.collect::<Vec<_>>()
        };
        let one = shown(1, &[]);
        assert!(one.len() == 1 && one[0].contains("f0"), "{one:?}");
        let many = shown(3000, &[]);
        assert_eq!(many.len(), 1);
        assert!(
            many[0].starts_with(&screen_files(Lang::Fr, 3000)),
            "{many:?}"
        );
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
