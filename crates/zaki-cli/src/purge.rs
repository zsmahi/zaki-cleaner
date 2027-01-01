//! `zaki purge <exécution> [<élément>…]` : plan affiché, confirmation par le mot affiché (« purger » ou
//! « delete »),
//! puis destruction définitive. Aucune option ne saute la question.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::io::BufRead;

use zaki_application::{
    Environment, ExcludedItem, Lang, NotPurgeable, PurgeResult, PurgedItem, Quarantine, Selector,
    prepare_purge, purge, tr,
};
use zaki_domain::{ElementStatus, PurgeEntry, PurgePlan, RuleId};

use crate::question::{Decision, List, Word, ask, list_word};
use crate::render::{
    detail, disk_space, display_path, format_size, freed, ignore_reason, reconciled, refusal, say,
    still_there, stopped_line, substitute, unrecorded,
};
use crate::summary::{
    LISTED, Line, PROGRESS_EVERY, Tally, files, lost_label, many_lost, progress, report,
};

/// Code 0, 1 (refus), 3 (échec) ou 4 (abandon). Le verrou est tenu pendant la question.
pub fn run(
    lang: Lang,
    execution: &str,
    items: Option<&[Selector]>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut prepared = match prepare_purge(execution, items, env, quarantine) {
        Ok(prepared) => prepared,
        Err(refused) => return say(output, &format!("{}\n", refusal(lang, &refused)), 1),
    };
    let mut before = reconciled(lang, &prepared.reconciled, quarantine);
    let mut after = String::new();
    if !prepared.excluded.is_empty() {
        let lost = prepared.excluded.iter().filter(|item| lost(item));
        let many = many_lost(lost.map(|item| &item.rule_id));
        let lines: Vec<Line> = prepared
            .excluded
            .iter()
            .map(|item| excluded(lang, item, many.contains(&item.rule_id), quarantine))
            .collect();
        after = tr!(
            lang,
            "Ne sera pas purgé :\n{}",
            "Will not be purged:\n{}",
            report(lang, &lines)
        );
    }
    if prepared.partial_cache {
        after.push_str(
            &tr!(lang, "Une partie seulement d'un cache de navigateur : le reste ne pourra plus être remis en place.\n", "Only part of a browser cache: it will no longer be possible to put the rest back.\n"),
        );
    }
    let Some(plan) = prepared.plan.take() else {
        before.push_str(&after);
        before.push_str(&tr!(lang, "Rien à purger.\n", "Nothing to purge.\n"));
        return say(output, &before, if prepared.has_failure() { 3 } else { 0 });
    };
    let entries = plan.entries();
    // Le plan en mémoire : exactement ce qui sera purgé, dans le même ordre.
    let lines = |only: Option<&str>| -> Vec<String> {
        let kept = |entry: &&PurgeEntry| only.is_none_or(|rule| entry.rule_id.0 == rule);
        entries
            .iter()
            .filter(kept)
            .map(|entry| shown(lang, entry))
            .collect()
    };
    let list = (entries.len() > LISTED).then(|| List {
        rules: by_rule(&plan).keys().map(|rule| rule.0.as_str()).collect(),
        lines: &lines,
    });
    let text = || format!("{before}{}", plan_text(lang, &plan, &after));
    // Rien n'est lu ni détruit si l'utilisateur n'a pas pu voir le plan.
    let word = Word::purge(lang);
    match ask(lang, &text, list.as_ref(), word, input, output) {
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
                "\nRéponse non reconnue : seul « {} », en minuscules et sans espace, approuve.\nAbandon : rien n'a été touché.\n",
                "\nAnswer not recognised: only “{}”, in lower case and without spaces, approves.\nCancelled: nothing was touched.\n",
                word.text()
            );
            return say(output, &text, 4);
        }
        Decision::NotShown => return 1,
    }
    let purged_all = purge(
        prepared,
        plan.approve(),
        &mut progress(lang, output, PROGRESS_EVERY),
    );
    let mut text = tr!(lang, "\nExécution {execution} :\n", "\nRun {execution}:\n");
    let lines: Vec<Line> = purged_all
        .items
        .iter()
        .map(|item| purged(lang, item, quarantine))
        .collect();
    text.push_str(&report(lang, &lines));
    if let Some(stopped) = &purged_all.stopped {
        text.push_str(&stopped_line(lang, stopped));
    }
    text.push_str(&tr!(
        lang,
        "Espace libéré : environ {} de place sur le disque.\n",
        "Space freed: about {} on disk.\n",
        freed(lang, purged_all.freed_bytes())
    ));
    if let Some(reason) = &purged_all.unrecorded {
        text.push_str(&unrecorded(lang, reason));
        text.push('\n');
    }
    say(output, &text, if purged_all.has_failure() { 3 } else { 0 })
}

/// Le plan, ce qui n'en fait pas partie (`excluded`), les totaux et la question. Au-delà
/// de `LISTED` fichiers, un résumé par règle ; chaque « MODIFIÉ » reste listé en entier.
pub fn plan_text(lang: Lang, plan: &PurgePlan, excluded: &str) -> String {
    let entries = plan.entries();
    let mut text = tr!(
        lang,
        "À purger, exécution {} :\n",
        "To purge, run {}:\n",
        plan.execution()
    );
    let question = if entries.len() <= LISTED {
        for entry in entries {
            let _ = writeln!(text, "  {}", shown(lang, entry));
        }
        tr!(lang, " : ", ": ")
    } else {
        for (rule, tally) in by_rule(plan) {
            let _ = writeln!(text, "  {}  {}", rule.0, tally.line(lang));
        }
        let mut modified = entries.iter().filter(|entry| entry.modified).peekable();
        if modified.peek().is_some() {
            text.push_str(&tr!(
                lang,
                "MODIFIÉS depuis le scan, à vérifier avant de purger :\n",
                "CHANGED since the scan, check before purging:\n"
            ));
        }
        for entry in modified {
            let _ = writeln!(text, "  {}", shown(lang, entry));
        }
        let list = list_word(lang);
        tr!(
            lang,
            ", « {list} » ou « {list} <règle> » pour voir chaque fichier : ",
            ", “{list}” or “{list} <rule>” to see each file: "
        )
    };
    text.push_str(excluded);
    text.push_str(&totals(lang, plan));
    text.push_str(
        &tr!(lang, "Suppression définitive : « zaki restore » ne pourra plus les rendre.\nTapez « {} » pour détruire ces fichiers", "Permanent deletion: “zaki restore” will no longer be able to bring them back.\nType “{}” to destroy these files", Word::purge(lang).text()),
    );
    text + &question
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

fn shown(lang: Lang, entry: &PurgeEntry) -> String {
    let mut line = {
        let space = match entry.allocated {
            Some(allocated) => disk_space(lang, allocated, false),
            None => tr!(
                lang,
                "place sur le disque inconnue",
                "unknown space on disk"
            ),
        };
        tr!(
            lang,
            "{}  {}  taille {}, {space}",
            "{}  {}  size {}, {space}",
            entry.shown.item,
            display_path(&entry.origin),
            format_size(lang, entry.shown.identity.size)
        )
    };
    if entry.modified {
        line.push_str(&tr!(lang, ", MODIFIÉ", ", CHANGED"));
    }
    if entry.shown.links > 1 {
        line.push_str(&tr!(
            lang,
            ", autre lien physique : ne libérera rien",
            ", another hard link: will free nothing"
        ));
    }
    line
}

/// Taille de tout, place de ce qui n'a pas d'autre lien, puis les cas à part.
fn totals(lang: Lang, plan: &PurgePlan) -> String {
    let mut total = Tally::default();
    for tally in by_rule(plan).into_values() {
        total += tally;
    }
    let mut text = tr!(
        lang,
        "{} à libérer environ.\n",
        "{} to free, approximately.\n",
        total.line(lang)
    );
    let modified = plan.entries().iter().filter(|e| e.modified).count();
    if modified > 0 {
        text.push_str(&tr!(
            lang,
            "Dont {} MODIFIÉ depuis le scan.\n",
            "Including {} CHANGED since the scan.\n",
            files(lang, modified)
        ));
    }
    text + &total.linked_line(lang)
}

/// Introuvable depuis un arrêt, au journal ; pas un fichier de côté disparu depuis.
fn lost(item: &ExcludedItem) -> bool {
    item.reason == NotPurgeable::NotInQuarantine(ElementStatus::Missing)
}

/// `many_lost` : les introuvables d'un arrêt se comptent au lieu d'être listés.
fn excluded(
    lang: Lang,
    item: &ExcludedItem,
    many_lost: bool,
    quarantine: &impl Quarantine,
) -> Line {
    let place = display_path(&item.in_quarantine);
    let reason = match &item.reason {
        NotPurgeable::OtherFile => {
            tr!(
                lang,
                "ignoré, ce n'est pas le fichier mis en quarantaine ({place})",
                "skipped, this is not the file that was quarantined ({place})"
            )
        }
        NotPurgeable::Missing => tr!(
            lang,
            "INTROUVABLE en quarantaine ({place})",
            "NOT FOUND in quarantine ({place})"
        ),
        NotPurgeable::Substitute => substitute(
            lang,
            &item.in_quarantine,
            quarantine.kind_of(&item.in_quarantine),
        ),
        NotPurgeable::SubstituteRemoved => tr!(lang, "substitut retiré", "substitute removed"),
        NotPurgeable::AlreadyPurged => tr!(lang, "déjà purgé", "already purged"),
        NotPurgeable::NotInQuarantine(ElementStatus::Restored) => {
            tr!(
                lang,
                "restauré, pas en quarantaine",
                "restored, not in quarantine"
            )
        }
        NotPurgeable::NotInQuarantine(ElementStatus::Missing) => lost_label(lang).into(),
        NotPurgeable::NotInQuarantine(_) => tr!(
            lang,
            "pas en quarantaine : resté à sa place",
            "not in quarantine: left in place"
        ),
        NotPurgeable::Unreadable(error) => {
            tr!(
                lang,
                "ÉCHEC, disque illisible : {}",
                "FAILED, disk unreadable: {}",
                detail(lang, error)
            )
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
        text: tr!(
            lang,
            "{}  {} : {reason}",
            "{}  {}: {reason}",
            item.item,
            display_path(&item.origin)
        ),
        counted: counts.then_some(reason),
    }
}

fn purged(lang: Lang, item: &PurgedItem, quarantine: &impl Quarantine) -> Line {
    let counted = |label: String| (label, true);
    let (result, counts) = match &item.result {
        PurgeResult::Purged { links: 2.., .. } => counted(tr!(
            lang,
            "purgé, aucun espace libéré : un autre lien physique garde le contenu",
            "purged, no space freed: another hard link keeps the content"
        )),
        PurgeResult::Purged {
            allocated: None, ..
        } => counted(tr!(
            lang,
            "purgé, place sur le disque inconnue, non comptée",
            "purged, unknown space on disk, not counted"
        )),
        PurgeResult::Purged { .. } => counted(tr!(lang, "purgé", "purged")),
        // Ignoré, mais nommé : il a changé entre l'affichage et sa destruction.
        PurgeResult::Ignored(reason) => (
            tr!(
                lang,
                "ignoré, {} depuis l'affichage ; il reste en quarantaine ({})",
                "skipped, {} since it was shown; it stays in quarantine ({})",
                ignore_reason(lang, *reason),
                display_path(&item.in_quarantine)
            ),
            false,
        ),
        PurgeResult::Failed(reason) => (
            still_there(lang, reason, &item.in_quarantine, quarantine),
            false,
        ),
        PurgeResult::Undecided => (
            tr!(
                lang,
                "issue inconnue : en attente de réconciliation",
                "outcome unknown: waiting for reconciliation"
            ),
            false,
        ),
        PurgeResult::NotStarted => counted(tr!(lang, "non traité", "not processed")),
    };
    Line {
        rule: item.rule_id.clone(),
        text: tr!(
            lang,
            "{}  {} : {result}",
            "{}  {}: {result}",
            item.item,
            display_path(&item.origin)
        ),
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
            excluded(Lang::Fr, &item, false, &FsQuarantine).counted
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
            purged(Lang::Fr, &item, &FsQuarantine).counted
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
