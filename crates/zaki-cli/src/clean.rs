//! `zaki clean` : scan, plan affiché fichier par fichier ou
//! résumé par règle, confirmation par le mot affiché (« oui » ou « yes »),
//! puis mise en quarantaine. Rien n'est supprimé ; l'espace libéré vaut zéro.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::BufRead;
use std::time::SystemTime;

use zaki_application::{
    CleanReport, Environment, FileSystem, IssueKind, ItemResult, Lang, PrepareError, Prepared,
    Processes, Quarantine, SkipReason, SkippedRule, clean, prepare, quarantine_volume, rules_for,
    scan, tools_in_use, tr,
};
use zaki_domain::{Finding, PlanRefusal, RiskLevel, Rule, RuleId};

use crate::question::{Decision, List, Word, ask, list_word};
use crate::render::{
    cache_left, display_path, failure, format_size, freed, ignore_reason, issue_lines, reconciled,
    rule_error, say, skipped_lines, stopped_line, substitute, unavailable, visible,
};
use crate::summary::{LISTED, Line, PROGRESS_EVERY, Tally, files, progress, report};

/// Applique les règles nommées, ou toutes celles du système à risque faible si `names` est vide.
/// Code de sortie de la conception : 0, 1 (refus), 3 (échec) ou 4 (abandon).
pub fn run(
    lang: Lang,
    names: &[String],
    env: &impl Environment,
    fs: &impl FileSystem,
    quarantine: &impl Quarantine,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut rules = match rules_for(env.platform()) {
        Ok(rules) => rules,
        Err(error) => return say(output, &format!("{}\n", rule_error(lang, &error)), 1),
    };
    // Une seule inconnue refuse tout : jamais un nettoyage différent de la demande.
    if let Some(unknown) = names
        .iter()
        .find(|name| !rules.iter().any(|rule| rule.id.0 == **name))
    {
        let known: Vec<&str> = rules.iter().map(|rule| rule.id.0.as_str()).collect();
        let text = tr!(
            lang,
            "Règle inconnue sur ce système : {}. Règles : {}.\n",
            "Unknown rule on this system: {}. Rules: {}.\n",
            visible(unknown),
            known.join(", ")
        );
        return say(output, &text, 1);
    }
    if names.is_empty() {
        // Un outil absent ne se dit pas ; un dossier déplacé ou illisible, si : la nommer dira
        // pourquoi elle est écartée.
        let absent = IssueKind::Skipped(SkipReason::Absent);
        let found = |rule: &&Rule| {
            let roots = env.roots(rule.root);
            roots
                .iter()
                .any(|root| !root.as_ref().is_err_and(|issue| issue.kind == absent))
        };
        let left: Vec<&str> = rules
            .iter()
            .filter(|rule| rule.risk != RiskLevel::Low)
            .filter(found)
            .map(|rule| rule.id.0.as_str())
            .collect();
        if !left.is_empty() {
            let text = tr!(
                lang,
                "Laissées, à nommer pour les prendre : {}.\n",
                "Left alone, name them to take them: {}.\n",
                left.join(", ")
            );
            say(output, &text, 0);
        }
        rules.retain(|rule| rule.risk == RiskLevel::Low);
    } else {
        rules.retain(|rule| names.contains(&rule.id.0));
    }
    let scanned_at = env.now();
    let report = scan(&rules, env, fs);
    if !report.issues.is_empty() {
        // Rien n'est écarté en silence : détail avant la question, comme `zaki scan`.
        let text = tr!(
            lang,
            "Problèmes au scan :\n{}",
            "Problems during the scan:\n{}",
            issue_lines(lang, &report.issues)
        );
        say(output, &text, 0);
    }
    let skipped = skipped_text(lang, &report.skipped, &report.findings);
    let volume = match quarantine_volume(env, quarantine) {
        Ok(volume) => volume,
        Err(error) => {
            return say(
                output,
                &format!("{skipped}{}\n", unavailable(lang, &error)),
                1,
            );
        }
    };
    match prepare(&report, volume) {
        Err(PrepareError::RefusedRoot) => {
            let text = skipped
                + &tr!(
                    lang,
                    "Une racine a été refusée : aucun plan.\n",
                    "A root was refused: no plan.\n"
                );
            say(output, &text, 1)
        }
        Ok(prepared) => confirm_and_clean(
            lang, prepared, &rules, env, quarantine, scanned_at, input, output,
        ),
    }
}

fn skipped_text<'a>(
    lang: Lang,
    skipped: &[SkippedRule],
    found: impl IntoIterator<Item = &'a Finding>,
) -> String {
    if skipped.is_empty() {
        String::new()
    } else {
        skipped_lines(lang, skipped, found)
    }
}

/// Montre le plan, demande le mot, exécute. Séparé de `run` pour éprouver les
/// plans que les règles intégrées ne produisent pas (suppression, autre volume).
#[expect(
    clippy::too_many_arguments,
    reason = "chaque port est remplacé par les tests"
)]
pub fn confirm_and_clean(
    lang: Lang,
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
    let elsewhere = skipped_text(lang, &prepared.skipped, found) + &other_volume(lang, &prepared);
    let plan = match prepared.plan {
        Ok(plan) => plan,
        Err(refused) if refused.reasons == [PlanRefusal::Empty] => {
            let text = elsewhere
                + &tr!(
                    lang,
                    "Rien à mettre en quarantaine.\n",
                    "Nothing to quarantine.\n"
                );
            return say(output, &text, 0);
        }
        Err(refused) => {
            let mut text = elsewhere + &tr!(lang, "Plan refusé :\n", "Plan refused:\n");
            for reason in &refused.reasons {
                let _ = writeln!(text, "  {}", refusal(lang, reason));
            }
            return say(output, &text, 1);
        }
    };
    let entries = plan.entries();
    // Le plan en mémoire : exactement ce qui sera exécuté, dans le même ordre.
    let lines = |only: Option<&str>| -> Vec<String> {
        let kept = |entry: &&Finding| only.is_none_or(|rule| entry.rule_id.0 == rule);
        entries
            .iter()
            .filter(kept)
            .map(|entry| planned(lang, entry))
            .collect()
    };
    let rules_shown = by_rule(entries);
    let list = (entries.len() > LISTED).then(|| List {
        rules: rules_shown.keys().map(|rule| rule.0.as_str()).collect(),
        lines: &lines,
    });
    let shown = || {
        let text = if list.is_some() {
            summary(lang, &rules_shown, rules, env)
        } else {
            every_file(lang, entries, &rules_shown, rules, env)
        };
        format!("{elsewhere}{text}")
    };
    let word = Word::quarantine(lang);
    match ask(lang, &shown, list.as_ref(), word, input, output) {
        Decision::Approved => {}
        Decision::Abandoned => {
            return say(
                output,
                &tr!(
                    lang,
                    "\nAbandon : rien n'a été touché.\n",
                    "\nCancelled: nothing was touched.\n"
                ),
                4,
            );
        }
        Decision::NotRecognised => {
            let text = tr!(
                lang,
                "\nRéponse non reconnue : seul « {} », sans espace, approuve.\nAbandon : rien n'a été touché.\n",
                "\nAnswer not recognised: only “{}”, without spaces, approves.\nCancelled: nothing was touched.\n",
                word.text()
            );
            return say(output, &text, 4);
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
        &mut progress(lang, output, PROGRESS_EVERY),
    );
    match cleaned {
        Err(error) => say(output, &format!("{}\n", unavailable(lang, &error)), 1),
        Ok(cleaned) => {
            let code = if cleaned.has_failure() { 3 } else { 0 };
            say(
                output,
                &report_text(lang, &cleaned, rule_ids, rules, env, quarantine),
                code,
            )
        }
    }
}

fn planned(lang: Lang, entry: &Finding) -> String {
    tr!(
        lang,
        "{}  taille {}  ({})",
        "{}  size {}  ({})",
        display_path(&entry.path),
        format_size(lang, entry.identity.size),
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
    lang: Lang,
    entries: &[Finding],
    shown: &BTreeMap<&RuleId, Tally>,
    rules: &[Rule],
    processes: &impl Processes,
) -> String {
    let mut text = tr!(lang, "À mettre en quarantaine :\n", "To quarantine:\n");
    for entry in entries {
        let _ = writeln!(text, "  {}", planned(lang, entry));
    }
    for (rule, warning) in warnings(lang, shown, rules, processes) {
        text.push_str(&tr!(lang, "{} : {warning}\n", "{}: {warning}\n", rule.0));
    }
    let size = entries.iter().map(|entry| entry.identity.size).sum();
    text.push_str(&tr!(lang, "{}, taille {}. Rien n'est supprimé.\n{}Tapez « {} » pour mettre ces fichiers en quarantaine : ", "{}, size {}. Nothing is deleted.\n{}Type “{}” to quarantine these files: ", files(lang, entries.len()), format_size(lang, size), browser_advice(lang, shown.keys().copied(), rules), Word::quarantine(lang).text()));
    text
}

/// Le plan résumé par règle, puis la question. `list_word` donne chaque fichier.
fn summary(
    lang: Lang,
    shown: &BTreeMap<&RuleId, Tally>,
    rules: &[Rule],
    env: &impl Environment,
) -> String {
    let mut text = tr!(lang, "À mettre en quarantaine :\n", "To quarantine:\n");
    let warnings = warnings(lang, shown, rules, env);
    let mut total = Tally::default();
    for (id, tally) in shown {
        total += *tally;
        let _ = writeln!(text, "  {}  {}", id.0, tally.line(lang));
        let rule = rules.iter().find(|rule| rule.id == **id);
        if let Some(root) = rule.and_then(|rule| env.resolve(rule.root).ok()) {
            let _ = writeln!(text, "      {}", display_path(&root));
        }
        if let Some(warning) = warnings.get(id) {
            let _ = writeln!(text, "      {warning}");
        }
    }
    let (word, list) = (Word::quarantine(lang), list_word(lang));
    text.push_str(&tr!(lang, "Total : {}.\n{}La place ne sera rendue qu'à la purge. Rien n'est supprimé.\n{}Tapez « {} » pour mettre ces fichiers en quarantaine, « {list} » ou « {list} <règle> » pour voir chaque fichier : ", "Total: {}.\n{}The space will only be freed by the purge. Nothing is deleted.\n{}Type “{}” to quarantine these files, “{list}” or “{list} <rule>” to see each file: ", total.line(lang), total.linked_line(lang), browser_advice(lang, shown.keys().copied(), rules), word.text()));
    text
}

/// La limite de la remise en place, si une de ces règles est celle d'un navigateur.
fn browser_advice<'a>(
    lang: Lang,
    mut ids: impl Iterator<Item = &'a RuleId>,
    rules: &[Rule],
) -> String {
    if ids.any(|id| is_browser(id, rules)) {
        tr!(
            lang,
            "Un cache de navigateur ne peut en général être remis en place qu'avant de rouvrir le navigateur.\n",
            "A browser cache can usually be put back only before the browser is opened again.\n"
        )
    } else {
        String::new()
    }
}

fn is_browser(id: &RuleId, rules: &[Rule]) -> bool {
    let mut rules = rules.iter();
    rules.any(|rule| rule.id == *id && rule.root.is_browser())
}

/// Ce que `clean` a fait. `rule_ids` : la règle de chaque élément, dans l'ordre du plan.
fn report_text(
    lang: Lang,
    cleaned: &CleanReport,
    rule_ids: Vec<RuleId>,
    rules: &[Rule],
    env: &impl Environment,
    quarantine: &impl Quarantine,
) -> String {
    let mut text = reconciled(lang, &cleaned.reconciled, quarantine);
    if let Some(name) = &cleaned.execution {
        text.push_str(&tr!(lang, "Exécution {name} :\n", "Run {name}:\n"));
    }
    let done = cleaned.report.items.iter().zip(&rule_ids);
    let done = done.filter(|((_, result), _)| *result == ItemResult::Done);
    let advice = browser_advice(lang, done.map(|(_, id)| id), rules);
    let items = cleaned.report.items.iter().zip(rule_ids);
    let lines: Vec<Line> = items
        .map(|((path, result), rule)| {
            let label = item(lang, result, quarantine);
            Line {
                rule,
                text: tr!(lang, "{} : {label}", "{}: {label}", display_path(path)),
                counted: counts(result).then_some(label),
            }
        })
        .collect();
    text.push_str(&report(lang, &lines));
    if let Some(stopped) = &cleaned.report.stopped {
        text.push_str(&stopped_line(lang, stopped));
    }
    text.push_str(&tr!(
        lang,
        "Mis en quarantaine : taille {}. Espace libéré : {} de place sur le disque.\n",
        "Quarantined: size {}. Space freed: {} on disk.\n",
        format_size(lang, cleaned.report.quarantined_bytes),
        freed(lang, cleaned.report.freed_bytes)
    ));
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
            text.push_str(&tr!(
                lang,
                "Dossier de l'exécution : {folder}\n",
                "Folder of the run: {folder}\n"
            ));
        }
        text.push_str(&tr!(
            lang,
            "Les dossiers vidés restent à leur place.\n",
            "Emptied folders stay in place.\n"
        ));
        text.push_str(&advice);
        text.push_str(&tr!(
            lang,
            "Pour les remettre en place : zaki restore {name}\n",
            "To put them back: zaki restore {name}\n"
        ));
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
    lang: Lang,
    shown: &BTreeMap<&RuleId, Tally>,
    rules: &'a [Rule],
    processes: &impl Processes,
) -> BTreeMap<&'a RuleId, String> {
    let planned = rules.iter().filter(|rule| shown.contains_key(&rule.id));
    let warning = |(id, tools): (&'a RuleId, Option<Vec<(&str, usize)>>)| {
        if is_browser(id, rules) {
            let text = match tools {
                Some(_) => {
                    tr!(
                        lang,
                        "Navigateur ouvert, peut-être sans fenêtre visible : son cache sera laissé. Quittez-le avant de continuer.",
                        "Browser open, perhaps with no visible window: its cache will be left. Close it completely before going on."
                    )
                }
                None => tr!(
                    lang,
                    "Impossible de savoir si le navigateur est ouvert : son cache sera laissé.",
                    "Cannot tell whether the browser is open: its cache will be left."
                ),
            };
            return (id, text);
        }
        let Some(tools) = tools else {
            let text = tr!(
                lang,
                "Programmes en cours d'utilisation : vérification impossible. Dans tous les cas, un fichier tenu en écriture restera à sa place.",
                "Programs in use: cannot check. In any case, a file held open for writing will stay in place."
            );
            return (id, text);
        };
        let tools: Vec<String> = tools
            .iter()
            .map(|(tool, count)| format!("{tool} ({count})"))
            .collect();
        let text = tr!(
            lang,
            "Peut-être en cours d'utilisation : {}. Fermez ce qui utilise {} avant de continuer, ou laissez : un fichier tenu en écriture restera à sa place.",
            "Perhaps in use: {}. Close what uses {} before going on, or leave it: a file held open for writing will stay in place.",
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

fn other_volume(lang: Lang, prepared: &Prepared) -> String {
    let mut text = String::new();
    if !prepared.other_volume.is_empty() {
        text.push_str(&tr!(
            lang,
            "Sur un autre volume que la quarantaine, non pris en charge en v0.2 :\n",
            "On another volume than the quarantine, not supported in v0.2:\n"
        ));
        for finding in &prepared.other_volume {
            let _ = writeln!(text, "  {}", display_path(&finding.path));
        }
    }
    text
}

fn refusal(lang: Lang, reason: &PlanRefusal) -> String {
    match reason {
        PlanRefusal::Empty => tr!(lang, "plan vide", "empty plan"),
        PlanRefusal::DeleteAction(path) => tr!(
            lang,
            "suppression proposée, non exécutable en v0.2 : {}",
            "deletion proposed, cannot be run in v0.2: {}",
            display_path(path)
        ),
        PlanRefusal::HighRisk(path) => tr!(
            lang,
            "risque élevé : {}",
            "high risk: {}",
            display_path(path)
        ),
        PlanRefusal::DuplicatePath(path) => tr!(
            lang,
            "chemin en double : {}",
            "duplicate path: {}",
            display_path(path)
        ),
    }
}

fn item(lang: Lang, result: &ItemResult, quarantine: &impl Quarantine) -> String {
    match result {
        ItemResult::Done => tr!(lang, "mis en quarantaine", "quarantined"),
        ItemResult::Ignored(reason) => tr!(
            lang,
            "ignoré, {}",
            "skipped, {}",
            ignore_reason(lang, *reason)
        ),
        ItemResult::PutBack => tr!(
            lang,
            "remis en place, il a changé pendant le déplacement",
            "put back, it changed during the move"
        ),
        ItemResult::KeptModified => {
            tr!(
                lang,
                "conservé en quarantaine, modifié, sa place a été reprise",
                "kept in quarantine, changed, its place has been taken"
            )
        }
        ItemResult::Failed(reason) => tr!(lang, "ÉCHEC, {}", "FAILED, {}", failure(lang, reason)),
        ItemResult::Missing => tr!(lang, "INTROUVABLE", "NOT FOUND"),
        ItemResult::KeptSubstitute { in_quarantine } => {
            substitute(lang, in_quarantine, quarantine.kind_of(in_quarantine))
        }
        ItemResult::Undecided => tr!(
            lang,
            "déplacé, non confirmé : en attente de réconciliation",
            "moved, not confirmed: waiting for reconciliation"
        ),
        ItemResult::CacheLeft(left) => tr!(
            lang,
            "LAISSÉ à sa place, {}",
            "LEFT in place, {}",
            cache_left(lang, left)
        ),
        ItemResult::NotStarted => tr!(lang, "non traité", "not processed"),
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
            let text = report_text(
                Lang::Fr,
                &cleaned,
                rules,
                &[],
                &env,
                &zaki_infra::FsQuarantine,
            );
            assert_eq!(
                text.matches(".fin : ").count(),
                lines,
                "{result:?} : {text}"
            );
        }
    }
}
