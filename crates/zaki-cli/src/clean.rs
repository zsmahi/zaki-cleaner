//! `zaki clean` : scan, plan affiché fichier par fichier, confirmation par « oui »,
//! puis mise en quarantaine. Rien n'est supprimé ; l'espace libéré vaut zéro.

use std::fmt::Write;
use std::io::BufRead;
use std::time::SystemTime;

use zaki_application::{
    Environment, FileSystem, ItemResult, PrepareError, Prepared, Processes, Quarantine, clean,
    prepare, quarantine_volume, rules_for, scan,
};
use zaki_domain::{CleaningPlan, PlanRefusal, Rule};

use crate::render::{
    approved, display_path, failure, format_size, freed, ignore_reason, issue_lines, reconciled,
    rule_error, say, skipped_lines, stopped_line, substitute, unavailable, visible,
};

/// Applique les règles nommées, ou toutes celles du système si `names` est vide.
/// Code de sortie de la conception : 0, 1 (refus), 3 (échec) ou 4 (abandon).
pub fn run(
    names: &[String],
    env: &(impl Environment + Processes),
    fs: &impl FileSystem,
    quarantine: &impl Quarantine,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut rules = match rules_for(env.platform()) {
        Ok(rules) => rules,
        Err(error) => return say(output, &format!("{}\n", rule_error(&error)), 1),
    };
    // Une seule inconnue refuse tout : jamais un nettoyage différent de la demande.
    if let Some(unknown) = names
        .iter()
        .find(|name| !rules.iter().any(|rule| rule.id.0 == **name))
    {
        let known: Vec<&str> = rules.iter().map(|rule| rule.id.0.as_str()).collect();
        let text = format!(
            "Règle inconnue sur ce système : {}. Règles : {}.\n",
            visible(unknown),
            known.join(", ")
        );
        return say(output, &text, 1);
    }
    if !names.is_empty() {
        rules.retain(|rule| names.contains(&rule.id.0));
    }
    let scanned_at = env.now();
    let report = scan(&rules, env, fs);
    if !report.issues.is_empty() {
        // Rien n'est écarté en silence : détail avant la question, comme `zaki scan`.
        let text = format!("Problèmes au scan :\n{}", issue_lines(&report.issues));
        say(output, &text, 0);
    }
    if !report.skipped.is_empty() {
        say(output, &skipped_lines(&report.skipped), 0);
    }
    let volume = match quarantine_volume(env, quarantine) {
        Ok(volume) => volume,
        Err(error) => return say(output, &format!("{}\n", unavailable(&error)), 1),
    };
    match prepare(&report, volume) {
        Err(PrepareError::RefusedRoot) => {
            say(output, "Une racine a été refusée : aucun plan.\n", 1)
        }
        Ok(prepared) => {
            confirm_and_clean(prepared, &rules, env, quarantine, scanned_at, input, output)
        }
    }
}

/// Montre le plan, demande « oui », exécute. Séparé de `run` pour éprouver les
/// plans que les règles intégrées ne produisent pas (suppression, autre volume).
pub fn confirm_and_clean(
    prepared: Prepared,
    rules: &[Rule],
    env: &(impl Environment + Processes),
    quarantine: &impl Quarantine,
    scanned_at: SystemTime,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut text = other_volume(&prepared);
    let plan = match prepared.plan {
        Ok(plan) => plan,
        Err(refused) if refused.reasons == [PlanRefusal::Empty] => {
            text.push_str("Rien à mettre en quarantaine.\n");
            return say(output, &text, 0);
        }
        Err(refused) => {
            text.push_str("Plan refusé :\n");
            for reason in &refused.reasons {
                let _ = writeln!(text, "  {}", refusal(reason));
            }
            return say(output, &text, 1);
        }
    };
    let entries = plan.entries();
    let total: u64 = entries.iter().map(|entry| entry.identity.size).sum();
    text.push_str("À mettre en quarantaine :\n");
    for entry in entries {
        let _ = writeln!(
            text,
            "  {}  taille {}  ({})",
            display_path(&entry.path),
            format_size(entry.identity.size),
            entry.rule_id.0
        );
    }
    text.push_str(&tools_in_use(&plan, rules, env));
    let _ = write!(
        text,
        "{} fichier{}, taille {}. Rien n'est supprimé.\n\
         Tapez « oui » pour mettre ces fichiers en quarantaine : ",
        entries.len(),
        if entries.len() > 1 { "s" } else { "" },
        format_size(total)
    );
    if output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush())
        .is_err()
    {
        return 1;
    }
    if !approved(input, "oui") {
        return say(output, "\nAbandon : rien n'a été touché.\n", 4);
    }
    match clean(plan.approve(), rules, env, quarantine, scanned_at) {
        Err(error) => say(output, &format!("{}\n", unavailable(&error)), 1),
        Ok(cleaned) => {
            let mut text = reconciled(&cleaned.reconciled, quarantine);
            if let Some(name) = &cleaned.execution {
                let _ = writeln!(text, "Exécution {name} :");
            }
            for (path, result) in &cleaned.report.items {
                let _ = writeln!(
                    text,
                    "  {} : {}",
                    display_path(path),
                    item(result, quarantine)
                );
            }
            if let Some(stopped) = &cleaned.report.stopped {
                text.push_str(&stopped_line(stopped));
            }
            let _ = writeln!(
                text,
                "Mis en quarantaine : taille {}. Espace libéré : {} de place sur le disque.",
                format_size(cleaned.report.quarantined_bytes),
                freed(cleaned.report.freed_bytes)
            );
            // Non confirmé : déplacé quand même ; `restore` réconcilie d'abord.
            let moved = cleaned.report.items.iter().any(|(_, result)| {
                matches!(
                    result,
                    ItemResult::Done | ItemResult::KeptModified | ItemResult::Undecided
                )
            });
            if let (Some(name), true) = (&cleaned.execution, moved) {
                if let Ok(quarantine) = env.quarantine_dir() {
                    let folder = display_path(&quarantine.join(name));
                    let _ = writeln!(text, "Dossier de l'exécution : {folder}");
                }
                let _ = writeln!(text, "Pour les remettre en place : zaki restore {name}");
            }
            say(output, &text, if cleaned.has_failure() { 3 } else { 0 })
        }
    }
}

/// Par règle du plan, ses programmes en cours d'utilisation. Jamais un refus : rien ne
/// dit qu'un `node.exe` est npm, et chaque fichier est de toute façon revérifié.
fn tools_in_use(plan: &CleaningPlan, rules: &[Rule], processes: &impl Processes) -> String {
    const HELD: &str = "un fichier tenu en écriture restera à sa place.";
    let mut text = String::new();
    let mut names = None;
    for rule in rules {
        let planned = plan.entries().iter().any(|entry| entry.rule_id == rule.id);
        if rule.used_by.is_empty() || !planned {
            continue;
        }
        let id = &rule.id.0;
        let Ok(names) = names.get_or_insert_with(|| processes.names()) else {
            let _ = writeln!(
                text,
                "{id}, programmes en cours d'utilisation : vérification impossible. \
                 Dans tous les cas, {HELD}"
            );
            continue;
        };
        let running: Vec<String> = rule
            .used_by
            .iter()
            .filter_map(|tool| {
                let same = |name: &&String| name.to_lowercase() == tool.to_lowercase();
                let count = names.iter().filter(same).count();
                (count > 0).then(|| format!("{tool} ({count})"))
            })
            .collect();
        if !running.is_empty() {
            let _ = writeln!(
                text,
                "{id}, peut-être en cours d'utilisation : {}. \
                 Fermez {} avant de continuer, ou laissez : {HELD}",
                running.join(", "),
                id.split('.').next().unwrap_or(id)
            );
        }
    }
    text
}

fn other_volume(prepared: &Prepared) -> String {
    let mut text = String::new();
    if !prepared.other_volume.is_empty() {
        text.push_str("Sur un autre volume que la quarantaine, non pris en charge en v0.2 :\n");
        for finding in &prepared.other_volume {
            let _ = writeln!(text, "  {}", display_path(&finding.path));
        }
    }
    text
}

fn refusal(reason: &PlanRefusal) -> String {
    match reason {
        PlanRefusal::Empty => "plan vide".into(),
        PlanRefusal::DeleteAction(path) => format!(
            "suppression proposée, non exécutable en v0.2 : {}",
            display_path(path)
        ),
        PlanRefusal::RiskNotLow(path) => format!("risque non faible : {}", display_path(path)),
        PlanRefusal::DuplicatePath(path) => format!("chemin en double : {}", display_path(path)),
    }
}

fn item(result: &ItemResult, quarantine: &impl Quarantine) -> String {
    match result {
        ItemResult::Done => "mis en quarantaine".into(),
        ItemResult::Ignored(reason) => format!("ignoré, {}", ignore_reason(*reason)),
        ItemResult::PutBack => "remis en place, il a changé pendant le déplacement".into(),
        ItemResult::KeptModified => {
            "conservé en quarantaine, modifié, sa place a été reprise".into()
        }
        ItemResult::Failed(reason) => format!("ÉCHEC, {}", failure(reason)),
        ItemResult::Missing => "INTROUVABLE".into(),
        ItemResult::KeptSubstitute { in_quarantine } => {
            substitute(in_quarantine, quarantine.kind_of(in_quarantine))
        }
        ItemResult::Undecided => "déplacé, non confirmé : en attente de réconciliation".into(),
        ItemResult::NotStarted => "non traité".into(),
    }
}
