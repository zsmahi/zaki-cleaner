//! `zaki purge <exécution> [<élément>…]` : plan affiché, confirmation par « purger »,
//! puis destruction définitive. Aucune option ne saute la question.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::BufRead;

use zaki_application::{
    Environment, ExcludedItem, Lang, NotPurgeable, PurgeResult, PurgedItem, Quarantine, Selector,
    prepare_purge, purge,
};
use zaki_domain::{ElementStatus, PurgeEntry, PurgePlan, RuleId};

use crate::question::{Decision, List, Word, ask};
use crate::render::{
    detail, disk_space, display_path, format_size, freed, ignore_reason, reconciled, refusal, say,
    still_there, stopped_line, substitute,
};
use crate::summary::{
    LISTED, LOST, Line, PROGRESS_EVERY, Tally, files, many_lost, progress, report,
};

/// Code 0, 1 (refus), 3 (échec) ou 4 (abandon). Le verrou est tenu pendant la question.
pub fn run(
    execution: &str,
    items: Option<&[Selector]>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut prepared = match prepare_purge(execution, items, env, quarantine) {
        Ok(prepared) => prepared,
        Err(refused) => return say(output, &format!("{}\n", refusal(&refused)), 1),
    };
    let mut before = reconciled(&prepared.reconciled, quarantine);
    let mut after = String::new();
    if !prepared.excluded.is_empty() {
        let lost = prepared.excluded.iter().filter(|item| lost(item));
        let many = many_lost(lost.map(|item| &item.rule_id));
        let lines: Vec<Line> = prepared
            .excluded
            .iter()
            .map(|item| excluded(item, many.contains(&item.rule_id), quarantine))
            .collect();
        after = format!("Ne sera pas purgé :\n{}", report(&lines));
    }
    if prepared.partial_cache {
        after.push_str(
            "Une partie seulement d'un cache de navigateur : le reste ne pourra plus être remis \
             en place.\n",
        );
    }
    let Some(plan) = prepared.plan.take() else {
        before.push_str(&after);
        before.push_str("Rien à purger.\n");
        return say(output, &before, if prepared.has_failure() { 3 } else { 0 });
    };
    let entries = plan.entries();
    // Le plan en mémoire : exactement ce qui sera purgé, dans le même ordre.
    let lines = |only: Option<&str>| -> Vec<String> {
        let kept = |entry: &&PurgeEntry| only.is_none_or(|rule| entry.rule_id.0 == rule);
        entries.iter().filter(kept).map(shown).collect()
    };
    let list = (entries.len() > LISTED).then(|| List {
        rules: by_rule(&plan).keys().map(|rule| rule.0.as_str()).collect(),
        lines: &lines,
    });
    let text = || format!("{before}{}", plan_text(&plan, &after));
    // Rien n'est lu ni détruit si l'utilisateur n'a pas pu voir le plan.
    match ask(&text, list.as_ref(), Word::Exact("purger"), input, output) {
        Decision::Approved => {}
        Decision::Abandoned => return say(output, "\nAbandon : rien n'a été touché.\n", 4),
        Decision::NotRecognised => {
            let text = "\nRéponse non reconnue : seul « purger », en minuscules et sans espace, \
                        approuve.\nAbandon : rien n'a été touché.\n";
            return say(output, text, 4);
        }
        Decision::NotShown => return 1,
    }
    let purged_all = purge(
        prepared,
        plan.approve(),
        &mut progress(output, PROGRESS_EVERY),
    );
    let mut text = format!("\nExécution {execution} :\n");
    let lines: Vec<Line> = purged_all
        .items
        .iter()
        .map(|item| purged(item, quarantine))
        .collect();
    text.push_str(&report(&lines));
    if let Some(stopped) = &purged_all.stopped {
        text.push_str(&stopped_line(stopped));
    }
    let _ = writeln!(
        text,
        "Espace libéré : environ {} de place sur le disque.",
        freed(purged_all.freed_bytes())
    );
    say(output, &text, if purged_all.has_failure() { 3 } else { 0 })
}

/// Le plan, ce qui n'en fait pas partie (`excluded`), les totaux et la question. Au-delà
/// de `LISTED` fichiers, un résumé par règle ; chaque « MODIFIÉ » reste listé en entier.
pub fn plan_text(plan: &PurgePlan, excluded: &str) -> String {
    let entries = plan.entries();
    let mut text = format!("À purger, exécution {} :\n", plan.execution());
    let question = if entries.len() <= LISTED {
        for entry in entries {
            let _ = writeln!(text, "  {}", shown(entry));
        }
        " : "
    } else {
        for (rule, tally) in by_rule(plan) {
            let _ = writeln!(text, "  {}  {}", rule.0, tally.line(Lang::Fr));
        }
        let mut modified = entries.iter().filter(|entry| entry.modified).peekable();
        if modified.peek().is_some() {
            text.push_str("MODIFIÉS depuis le scan, à vérifier avant de purger :\n");
        }
        for entry in modified {
            let _ = writeln!(text, "  {}", shown(entry));
        }
        ", « liste » ou « liste <règle> » pour voir chaque fichier : "
    };
    text.push_str(excluded);
    text.push_str(&totals(plan));
    text.push_str(
        "Suppression définitive : « zaki restore » ne pourra plus les rendre.\n\
         Tapez « purger » pour détruire ces fichiers",
    );
    text + question
}

fn by_rule(plan: &PurgePlan) -> BTreeMap<&RuleId, Tally> {
    let mut rules: BTreeMap<&RuleId, Tally> = BTreeMap::new();
    for entry in plan.entries() {
        let size = entry.shown.identity.size;
        let tally = rules.entry(&entry.rule_id).or_default();
        tally.add(size, Some(entry.shown.links), entry.allocated);
    }
    rules
}

fn shown(entry: &PurgeEntry) -> String {
    let mut line = format!(
        "{}  {}  taille {}, {}",
        entry.shown.item,
        display_path(&entry.origin),
        format_size(Lang::Fr, entry.shown.identity.size),
        match entry.allocated {
            Some(allocated) => disk_space(Lang::Fr, allocated, false),
            None => "place sur le disque inconnue".into(),
        }
    );
    if entry.modified {
        line.push_str(", MODIFIÉ");
    }
    if entry.shown.links > 1 {
        line.push_str(", autre lien physique : ne libérera rien");
    }
    line
}

/// Taille de tout, place de ce qui n'a pas d'autre lien, puis les cas à part.
fn totals(plan: &PurgePlan) -> String {
    let mut total = Tally::default();
    for tally in by_rule(plan).into_values() {
        total += tally;
    }
    let mut text = format!("{} à libérer environ.\n", total.line(Lang::Fr));
    let modified = plan.entries().iter().filter(|e| e.modified).count();
    if modified > 0 {
        let _ = writeln!(
            text,
            "Dont {} MODIFIÉ depuis le scan.",
            files(Lang::Fr, modified)
        );
    }
    text + &total.linked_line(Lang::Fr)
}

/// Introuvable depuis un arrêt, au journal ; pas un fichier de côté disparu depuis.
fn lost(item: &ExcludedItem) -> bool {
    item.reason == NotPurgeable::NotInQuarantine(ElementStatus::Missing)
}

/// `many_lost` : les introuvables d'un arrêt se comptent au lieu d'être listés.
fn excluded(item: &ExcludedItem, many_lost: bool, quarantine: &impl Quarantine) -> Line {
    let place = display_path(&item.in_quarantine);
    let reason = match &item.reason {
        NotPurgeable::OtherFile => {
            format!("ignoré, ce n'est pas le fichier mis en quarantaine ({place})")
        }
        NotPurgeable::Missing => format!("INTROUVABLE en quarantaine ({place})"),
        NotPurgeable::Substitute => {
            substitute(&item.in_quarantine, quarantine.kind_of(&item.in_quarantine))
        }
        NotPurgeable::SubstituteRemoved => "substitut retiré".into(),
        NotPurgeable::AlreadyPurged => "déjà purgé".into(),
        NotPurgeable::NotInQuarantine(ElementStatus::Restored) => {
            "restauré, pas en quarantaine".into()
        }
        NotPurgeable::NotInQuarantine(ElementStatus::Missing) => LOST.into(),
        NotPurgeable::NotInQuarantine(_) => "pas en quarantaine : resté à sa place".into(),
        NotPurgeable::Unreadable(error) => {
            format!("ÉCHEC, disque illisible : {}", detail(Lang::Fr, error))
        }
    };
    let counts = matches!(
        item.reason,
        NotPurgeable::AlreadyPurged
            | NotPurgeable::NotInQuarantine(_)
            | NotPurgeable::SubstituteRemoved
    ) && (many_lost || !lost(item));
    Line {
        rule: item.rule_id.clone(),
        text: format!("{}  {} : {reason}", item.item, display_path(&item.origin)),
        counted: counts.then_some(reason),
    }
}

fn purged(item: &PurgedItem, quarantine: &impl Quarantine) -> Line {
    let counted = |label: &str| (label.to_owned(), true);
    let (result, counts) = match &item.result {
        PurgeResult::Purged { links: 2.., .. } => {
            counted("purgé, aucun espace libéré : un autre lien physique garde le contenu")
        }
        PurgeResult::Purged {
            allocated: None, ..
        } => counted("purgé, place sur le disque inconnue, non comptée"),
        PurgeResult::Purged { .. } => counted("purgé"),
        // Ignoré, mais nommé : il a changé entre l'affichage et sa destruction.
        PurgeResult::Ignored(reason) => (
            format!(
                "ignoré, {} depuis l'affichage ; il reste en quarantaine ({})",
                ignore_reason(Lang::Fr, *reason),
                display_path(&item.in_quarantine)
            ),
            false,
        ),
        PurgeResult::Failed(reason) => {
            (still_there(reason, &item.in_quarantine, quarantine), false)
        }
        PurgeResult::Undecided => (
            "issue inconnue : en attente de réconciliation".into(),
            false,
        ),
        PurgeResult::NotStarted => counted("non traité"),
    };
    Line {
        rule: item.rule_id.clone(),
        text: format!("{}  {} : {result}", item.item, display_path(&item.origin)),
        counted: counts.then_some(result),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zaki_domain::{Failure, IgnoreReason};
    use zaki_infra::FsQuarantine;

    /// Chaque problème garde sa ligne, quel que soit le nombre d'éléments.
    #[test]
    fn every_excluded_or_failed_item_is_listed() {
        let line = |reason| {
            let item = ExcludedItem {
                item: 0,
                rule_id: RuleId("temp.user".into()),
                origin: "x".into(),
                in_quarantine: "0".into(),
                reason,
            };
            excluded(&item, false, &FsQuarantine).counted
        };
        for problem in [
            NotPurgeable::OtherFile,
            NotPurgeable::Missing,
            NotPurgeable::NotInQuarantine(ElementStatus::Missing),
            NotPurgeable::Substitute,
            NotPurgeable::Unreadable(zaki_domain::Detail::Noted("refusé".into())),
        ] {
            assert_eq!(line(problem.clone()), None, "{problem:?}");
        }
        assert!(line(NotPurgeable::AlreadyPurged).is_some());

        let line = |result| {
            let item = PurgedItem {
                item: 0,
                rule_id: RuleId("temp.user".into()),
                origin: "x".into(),
                in_quarantine: "0".into(),
                result,
            };
            purged(&item, &FsQuarantine).counted
        };
        for problem in [
            PurgeResult::Ignored(IgnoreReason::Changed),
            PurgeResult::Failed(Failure::Locked),
            PurgeResult::Undecided,
        ] {
            assert_eq!(line(problem.clone()), None, "{problem:?}");
        }
        assert!(line(PurgeResult::NotStarted).is_some());
    }
}
