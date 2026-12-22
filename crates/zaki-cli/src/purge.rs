//! `zaki purge <exécution> [<élément>…]` : plan affiché, confirmation par « purger »,
//! puis destruction définitive. Aucune option ne saute la question.

use std::fmt::Write;
use std::io::BufRead;

use zaki_application::{
    Environment, ExcludedItem, NotPurgeable, PurgeResult, PurgedItem, Quarantine, prepare_purge,
    purge,
};
use zaki_domain::{ElementStatus, PurgeEntry, PurgePlan};

use crate::render::{
    approved, disk_space, display_path, format_size, freed, ignore_reason, reconciled, refusal,
    say, still_there, stopped_line, substitute, visible,
};

/// Code 0, 1 (refus), 3 (échec) ou 4 (abandon). Le verrou est tenu pendant la question.
pub fn run(
    execution: &str,
    items: Option<&[u64]>,
    env: &impl Environment,
    quarantine: &impl Quarantine,
    input: &mut dyn BufRead,
    output: &mut dyn std::io::Write,
) -> u8 {
    let mut prepared = match prepare_purge(execution, items, env, quarantine) {
        Ok(prepared) => prepared,
        Err(refused) => return say(output, &format!("{}\n", refusal(&refused)), 1),
    };
    let mut text = reconciled(&prepared.reconciled, quarantine);
    if let Some(plan) = &prepared.plan {
        let _ = writeln!(text, "À purger, exécution {execution} :");
        for entry in plan.entries() {
            let _ = writeln!(text, "  {}", shown(entry));
        }
    }
    if !prepared.excluded.is_empty() {
        text.push_str("Ne sera pas purgé :\n");
        for item in &prepared.excluded {
            let _ = writeln!(text, "  {}", excluded(item, quarantine));
        }
    }
    let Some(plan) = prepared.plan.take() else {
        text.push_str("Rien à purger.\n");
        return say(output, &text, if prepared.has_failure() { 3 } else { 0 });
    };
    text.push_str(&totals(&plan));
    text.push_str(
        "Suppression définitive : « zaki restore » ne pourra plus les rendre.\n\
         Tapez « purger » pour détruire ces fichiers : ",
    );
    // Rien n'est lu ni détruit si l'utilisateur n'a pas pu voir le plan.
    if output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush())
        .is_err()
    {
        return 1;
    }
    if !approved(input, "purger") {
        return say(output, "\nAbandon : rien n'a été touché.\n", 4);
    }
    let report = purge(prepared, plan.approve());
    let mut text = format!("\nExécution {execution} :\n");
    for item in &report.items {
        let _ = writeln!(text, "  {}", purged(item, quarantine));
    }
    if let Some(stopped) = &report.stopped {
        text.push_str(&stopped_line(stopped));
    }
    let _ = writeln!(
        text,
        "Espace libéré : environ {} de place sur le disque.",
        freed(report.freed_bytes())
    );
    say(output, &text, if report.has_failure() { 3 } else { 0 })
}

fn shown(entry: &PurgeEntry) -> String {
    let mut line = format!(
        "{}  {}  taille {}, {}",
        entry.shown.item,
        display_path(&entry.origin),
        format_size(entry.shown.identity.size),
        match entry.allocated {
            Some(allocated) => disk_space(allocated, false),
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
    let entries = plan.entries();
    let count = |n: usize| format!("{n} fichier{}", if n > 1 { "s" } else { "" });
    let size = entries.iter().map(|e| e.shown.identity.size).sum();
    let single = || entries.iter().filter(|e| e.shown.links == 1);
    let space = single().filter_map(|e| e.allocated).sum();
    let at_least = single().any(|e| e.allocated.is_none());
    let mut text = format!(
        "{}, taille {}, {} à libérer environ.\n",
        count(entries.len()),
        format_size(size),
        disk_space(space, at_least)
    );
    let modified = entries.iter().filter(|e| e.modified).count();
    if modified > 0 {
        let _ = writeln!(text, "Dont {} MODIFIÉ depuis le scan.", count(modified));
    }
    let linked = entries.iter().filter(|e| e.shown.links > 1).count();
    if linked > 0 {
        let _ = writeln!(
            text,
            "Dont {} avec un autre lien physique, qui garde le contenu.",
            count(linked)
        );
    }
    text
}

fn excluded(item: &ExcludedItem, quarantine: &impl Quarantine) -> String {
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
        NotPurgeable::NotInQuarantine(_) => "pas en quarantaine : resté à sa place".into(),
        NotPurgeable::Unreadable(error) => format!("ÉCHEC, disque illisible : {}", visible(error)),
    };
    format!("{}  {} : {reason}", item.item, display_path(&item.origin))
}

fn purged(item: &PurgedItem, quarantine: &impl Quarantine) -> String {
    let result = match &item.result {
        PurgeResult::Purged { links: 2.., .. } => {
            "purgé, aucun espace libéré : un autre lien physique garde le contenu".into()
        }
        PurgeResult::Purged {
            allocated: None, ..
        } => "purgé, place sur le disque inconnue, non comptée".into(),
        PurgeResult::Purged { .. } => "purgé".into(),
        PurgeResult::Ignored(reason) => format!(
            "ignoré, {} depuis l'affichage ; il reste en quarantaine ({})",
            ignore_reason(*reason),
            display_path(&item.in_quarantine)
        ),
        PurgeResult::Failed(reason) => still_there(reason, &item.in_quarantine, quarantine),
        PurgeResult::Undecided => "issue inconnue : en attente de réconciliation".into(),
        PurgeResult::NotStarted => "non traité".into(),
    };
    format!("{}  {} : {result}", item.item, display_path(&item.origin))
}
