//! `zaki clean` : scan, plan affiché fichier par fichier ou
//! résumé par règle, confirmation par « oui »,
//! puis mise en quarantaine. Rien n'est supprimé ; l'espace libéré vaut zéro.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::BufRead;
use std::time::SystemTime;

use zaki_application::{
    CleanReport, Environment, FileSystem, ItemResult, Lang, PrepareError, Prepared, Processes,
    Quarantine, SkippedRule, clean, prepare, quarantine_volume, rules_for, scan, tools_in_use,
};
use zaki_domain::{Finding, PlanRefusal, Rule, RuleId};

use crate::question::{Decision, List, Word, ask};
use crate::render::{
    cache_left, display_path, failure, format_size, freed, ignore_reason, issue_lines, reconciled,
    rule_error, say, skipped_lines, stopped_line, substitute, unavailable, visible,
};
use crate::summary::{LISTED, Line, PROGRESS_EVERY, Tally, files, progress, report};

/// Applique les règles nommées, ou toutes celles du système si `names` est vide.
/// Code de sortie de la conception : 0, 1 (refus), 3 (échec) ou 4 (abandon).
pub fn run(
    names: &[String],
    env: &impl Environment,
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
    let skipped = skipped_text(&report.skipped, &report.findings);
    let volume = match quarantine_volume(env, quarantine) {
        Ok(volume) => volume,
        Err(error) => {
            return say(
                output,
                &format!("{skipped}{}\n", unavailable(Lang::Fr, &error)),
                1,
            );
        }
    };
    match prepare(&report, volume) {
        Err(PrepareError::RefusedRoot) => {
            let text = skipped + "Une racine a été refusée : aucun plan.\n";
            say(output, &text, 1)
        }
        Ok(prepared) => {
            confirm_and_clean(prepared, &rules, env, quarantine, scanned_at, input, output)
        }
    }
}

fn skipped_text<'a>(
    skipped: &[SkippedRule],
    found: impl IntoIterator<Item = &'a Finding>,
) -> String {
    if skipped.is_empty() {
        String::new()
    } else {
        skipped_lines(skipped, found)
    }
}

/// Montre le plan, demande « oui », exécute. Séparé de `run` pour éprouver les
/// plans que les règles intégrées ne produisent pas (suppression, autre volume).
pub fn confirm_and_clean(
    prepared: Prepared,
    rules: &[Rule],
    env: &impl Environment,
    quarantine: &impl Quarantine,
    scanned_at: SystemTime,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    // Rappelé chaque fois que la question est posée, comme le plan.
    let planned_entries = prepared
        .plan
        .as_ref()
        .map_or(&[][..], |plan| plan.entries());
    let found = planned_entries.iter().chain(&prepared.other_volume);
    let elsewhere = skipped_text(&prepared.skipped, found) + &other_volume(&prepared);
    let plan = match prepared.plan {
        Ok(plan) => plan,
        Err(refused) if refused.reasons == [PlanRefusal::Empty] => {
            let text = elsewhere + "Rien à mettre en quarantaine.\n";
            return say(output, &text, 0);
        }
        Err(refused) => {
            let mut text = elsewhere + "Plan refusé :\n";
            for reason in &refused.reasons {
                let _ = writeln!(text, "  {}", refusal(reason));
            }
            return say(output, &text, 1);
        }
    };
    let entries = plan.entries();
    // Le plan en mémoire : exactement ce qui sera exécuté, dans le même ordre.
    let lines = |only: Option<&str>| -> Vec<String> {
        let kept = |entry: &&Finding| only.is_none_or(|rule| entry.rule_id.0 == rule);
        entries.iter().filter(kept).map(planned).collect()
    };
    let rules_shown = by_rule(entries);
    let list = (entries.len() > LISTED).then(|| List {
        rules: rules_shown.keys().map(|rule| rule.0.as_str()).collect(),
        lines: &lines,
    });
    let shown = || {
        let text = if list.is_some() {
            summary(&rules_shown, rules, env)
        } else {
            every_file(entries, &rules_shown, rules, env)
        };
        format!("{elsewhere}{text}")
    };
    match ask(&shown, list.as_ref(), Word::AnyCase("oui"), input, output) {
        Decision::Approved => {}
        Decision::Abandoned => return say(output, "\nAbandon : rien n'a été touché.\n", 4),
        Decision::NotRecognised => {
            let text = "\nRéponse non reconnue : seul « oui », sans espace, approuve.\n\
                        Abandon : rien n'a été touché.\n";
            return say(output, text, 4);
        }
        Decision::NotShown => return 1,
    }
    let rule_ids: Vec<RuleId> = entries.iter().map(|entry| entry.rule_id.clone()).collect();
    let cleaned = clean(
        plan.approve(),
        rules,
        env,
        quarantine,
        scanned_at,
        &mut progress(output, PROGRESS_EVERY),
    );
    match cleaned {
        Err(error) => say(output, &format!("{}\n", unavailable(Lang::Fr, &error)), 1),
        Ok(cleaned) => {
            let code = if cleaned.has_failure() { 3 } else { 0 };
            say(
                output,
                &report_text(&cleaned, rule_ids, rules, env, quarantine),
                code,
            )
        }
    }
}

fn planned(entry: &Finding) -> String {
    format!(
        "{}  taille {}  ({})",
        display_path(&entry.path),
        format_size(Lang::Fr, entry.identity.size),
        entry.rule_id.0
    )
}

fn by_rule(entries: &[Finding]) -> BTreeMap<&RuleId, Tally> {
    let mut rules: BTreeMap<&RuleId, Tally> = BTreeMap::new();
    for entry in entries {
        let tally = rules.entry(&entry.rule_id).or_default();
        tally.add(entry.identity.size, entry.link_count, entry.allocated);
    }
    rules
}

/// Le plan fichier par fichier, puis la question.
fn every_file(
    entries: &[Finding],
    shown: &BTreeMap<&RuleId, Tally>,
    rules: &[Rule],
    processes: &impl Processes,
) -> String {
    let mut text = String::from("À mettre en quarantaine :\n");
    for entry in entries {
        let _ = writeln!(text, "  {}", planned(entry));
    }
    for (rule, warning) in warnings(shown, rules, processes) {
        let _ = writeln!(text, "{} : {warning}", rule.0);
    }
    let size = entries.iter().map(|entry| entry.identity.size).sum();
    let _ = write!(
        text,
        "{}, taille {}. Rien n'est supprimé.\n{}\
         Tapez « oui » pour mettre ces fichiers en quarantaine : ",
        files(Lang::Fr, entries.len()),
        format_size(Lang::Fr, size),
        browser_advice(shown.keys().copied(), rules)
    );
    text
}

/// Le plan résumé par règle, puis la question. `liste` donne chaque fichier.
fn summary(shown: &BTreeMap<&RuleId, Tally>, rules: &[Rule], env: &impl Environment) -> String {
    let mut text = String::from("À mettre en quarantaine :\n");
    let warnings = warnings(shown, rules, env);
    let mut total = Tally::default();
    for (id, tally) in shown {
        total += *tally;
        let _ = writeln!(text, "  {}  {}", id.0, tally.line(Lang::Fr));
        let rule = rules.iter().find(|rule| rule.id == **id);
        if let Some(root) = rule.and_then(|rule| env.resolve(rule.root).ok()) {
            let _ = writeln!(text, "      {}", display_path(&root));
        }
        if let Some(warning) = warnings.get(id) {
            let _ = writeln!(text, "      {warning}");
        }
    }
    let _ = write!(
        text,
        "Total : {}.\n{}\
         La place ne sera rendue qu'à la purge. Rien n'est supprimé.\n{}\
         Tapez « oui » pour mettre ces fichiers en quarantaine, « liste » ou \
         « liste <règle> » pour voir chaque fichier : ",
        total.line(Lang::Fr),
        total.linked_line(Lang::Fr),
        browser_advice(shown.keys().copied(), rules)
    );
    text
}

/// La limite de la remise en place, si une de ces règles est celle d'un navigateur.
fn browser_advice<'a>(mut ids: impl Iterator<Item = &'a RuleId>, rules: &[Rule]) -> &'static str {
    if ids.any(|id| is_browser(id, rules)) {
        "Un cache de navigateur ne peut en général être remis en place qu'avant de rouvrir le \
         navigateur.\n"
    } else {
        ""
    }
}

fn is_browser(id: &RuleId, rules: &[Rule]) -> bool {
    let mut rules = rules.iter();
    rules.any(|rule| rule.id == *id && rule.root.is_browser())
}

/// Ce que `clean` a fait. `rule_ids` : la règle de chaque élément, dans l'ordre du plan.
fn report_text(
    cleaned: &CleanReport,
    rule_ids: Vec<RuleId>,
    rules: &[Rule],
    env: &impl Environment,
    quarantine: &impl Quarantine,
) -> String {
    let mut text = reconciled(&cleaned.reconciled, quarantine);
    if let Some(name) = &cleaned.execution {
        let _ = writeln!(text, "Exécution {name} :");
    }
    let done = cleaned.report.items.iter().zip(&rule_ids);
    let done = done.filter(|((_, result), _)| *result == ItemResult::Done);
    let advice = browser_advice(done.map(|(_, id)| id), rules);
    let items = cleaned.report.items.iter().zip(rule_ids);
    let lines: Vec<Line> = items
        .map(|((path, result), rule)| {
            let label = item(result, quarantine);
            Line {
                rule,
                text: format!("{} : {label}", display_path(path)),
                counted: counts(result).then_some(label),
            }
        })
        .collect();
    text.push_str(&report(&lines));
    if let Some(stopped) = &cleaned.report.stopped {
        text.push_str(&stopped_line(stopped));
    }
    let _ = writeln!(
        text,
        "Mis en quarantaine : taille {}. Espace libéré : {} de place sur le disque.",
        format_size(Lang::Fr, cleaned.report.quarantined_bytes),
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
        text.push_str("Les dossiers vidés restent à leur place.\n");
        text.push_str(advice);
        let _ = writeln!(text, "Pour les remettre en place : zaki restore {name}");
    }
    text
}

/// Réussite, ignoré ou non traité : peut être compté. Le reste est toujours listé.
fn counts(result: &ItemResult) -> bool {
    match result {
        ItemResult::Done
        | ItemResult::Ignored(_)
        | ItemResult::PutBack
        | ItemResult::CacheLeft(_)
        | ItemResult::NotStarted => true,
        ItemResult::KeptModified
        | ItemResult::Failed(_)
        | ItemResult::Missing
        | ItemResult::KeptSubstitute { .. }
        | ItemResult::Undecided => false,
    }
}

/// Par règle du plan, ses programmes en cours d'utilisation.
fn warnings<'a>(
    shown: &BTreeMap<&RuleId, Tally>,
    rules: &'a [Rule],
    processes: &impl Processes,
) -> BTreeMap<&'a RuleId, String> {
    const HELD: &str = "un fichier tenu en écriture restera à sa place.";
    let planned = rules.iter().filter(|rule| shown.contains_key(&rule.id));
    let warning = |(id, tools): (&'a RuleId, Option<Vec<(&str, usize)>>)| {
        if is_browser(id, rules) {
            let text = match tools {
                Some(_) => {
                    "Navigateur ouvert, peut-être sans fenêtre visible : son cache sera laissé. \
                     Quittez-le avant de continuer."
                }
                None => "Impossible de savoir si le navigateur est ouvert : son cache sera laissé.",
            };
            return (id, text.to_owned());
        }
        let Some(tools) = tools else {
            let text = format!(
                "Programmes en cours d'utilisation : vérification impossible. \
                 Dans tous les cas, {HELD}"
            );
            return (id, text);
        };
        let tools: Vec<String> = tools
            .iter()
            .map(|(tool, count)| format!("{tool} ({count})"))
            .collect();
        let text = format!(
            "Peut-être en cours d'utilisation : {}. \
             Fermez ce qui utilise {} avant de continuer, ou laissez : {HELD}",
            tools.join(", "),
            id.0.split('.').next().unwrap_or(&id.0)
        );
        (id, text)
    };
    tools_in_use(planned, processes)
        .into_iter()
        .map(warning)
        .collect()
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
        ItemResult::Ignored(reason) => format!("ignoré, {}", ignore_reason(Lang::Fr, *reason)),
        ItemResult::PutBack => "remis en place, il a changé pendant le déplacement".into(),
        ItemResult::KeptModified => {
            "conservé en quarantaine, modifié, sa place a été reprise".into()
        }
        ItemResult::Failed(reason) => format!("ÉCHEC, {}", failure(Lang::Fr, reason)),
        ItemResult::Missing => "INTROUVABLE".into(),
        ItemResult::KeptSubstitute { in_quarantine } => {
            substitute(in_quarantine, quarantine.kind_of(in_quarantine))
        }
        ItemResult::Undecided => "déplacé, non confirmé : en attente de réconciliation".into(),
        ItemResult::CacheLeft(left) => format!("LAISSÉ à sa place, {}", cache_left(Lang::Fr, left)),
        ItemResult::NotStarted => "non traité".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use zaki_domain::Failure;

    /// Au-delà de 50, seul ce qui n'est pas un problème est compté.
    #[test]
    fn every_problem_is_listed() {
        let in_quarantine = PathBuf::from("absent");
        let problems = [
            ItemResult::Failed(Failure::OtherVolume),
            ItemResult::Missing,
            ItemResult::KeptModified,
            ItemResult::KeptSubstitute { in_quarantine },
            ItemResult::Undecided,
        ];
        for (result, lines) in problems
            .map(|result| (result, 60))
            .into_iter()
            .chain([(ItemResult::Done, 0), (ItemResult::NotStarted, 0)])
        {
            let items: Vec<_> = (0..60)
                .map(|n| (PathBuf::from(format!("{n}.fin")), result.clone()))
                .collect();
            let rules = vec![RuleId("temp.user".into()); 60];
            let cleaned = CleanReport {
                reconciled: Vec::new(),
                execution: None,
                report: zaki_application::ExecutionReport {
                    items,
                    quarantined_bytes: 0,
                    freed_bytes: 0,
                    stopped: None,
                },
            };
            let env = zaki_infra::SystemEnvironment::new();
            let text = report_text(&cleaned, rules, &[], &env, &zaki_infra::FsQuarantine);
            assert_eq!(
                text.matches(".fin : ").count(),
                lines,
                "{result:?} : {text}"
            );
        }
    }
}
