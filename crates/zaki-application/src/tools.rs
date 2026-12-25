//! Programmes ouverts qui se servent peut-être d'un cache. Jamais un refus ici : rien ne dit
//! qu'un `node.exe` est npm, et chaque fichier est de toute façon revérifié. Un navigateur
//! ouvert, lui, est écarté par `scan` (ADR 0010).

use std::collections::BTreeMap;

use zaki_domain::{Rule, RuleId};

use crate::ports::Processes;

/// Par règle, ses programmes ouverts et leur nombre ; seulement les règles concernées.
/// `None` : elle nomme des programmes, mais la liste n'a pas pu être lue.
pub type ToolsInUse<'a> = BTreeMap<&'a RuleId, Option<Vec<(&'a str, usize)>>>;

/// Rien n'est lu si aucune des règles ne nomme de programme.
pub fn tools_in_use<'a>(
    rules: impl IntoIterator<Item = &'a Rule>,
    processes: &(impl Processes + ?Sized),
) -> ToolsInUse<'a> {
    let mut concerned = rules
        .into_iter()
        .filter(|rule| !rule.used_by.is_empty())
        .peekable();
    if concerned.peek().is_none() {
        return BTreeMap::new();
    }
    let Ok(names) = processes.names() else {
        return concerned.map(|rule| (&rule.id, None)).collect();
    };
    let mut running: BTreeMap<String, usize> = BTreeMap::new();
    for name in names {
        *running.entry(name.to_lowercase()).or_default() += 1;
    }
    concerned
        .filter_map(|rule| {
            let tools: Vec<(&str, usize)> = rule
                .used_by
                .iter()
                .filter_map(|tool| Some((tool.as_str(), *running.get(&tool.to_lowercase())?)))
                .collect();
            (!tools.is_empty()).then_some((&rule.id, Some(tools)))
        })
        .collect()
}
