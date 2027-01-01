//! L'historique (ADR 0011) : par mise de côté, même vidée, ce que sont devenus ses fichiers.
//! Une lecture seule : rien n'y désigne un fichier, et la page n'en reçoit aucun identifiant.

use serde_json::{Value, json};
use zaki_application::text::{display_path, screen_size};
use zaki_application::{ExecutionSummary, Lang, Listing, Quarantine, tr};
use zaki_domain::{ElementStatus, Freed, Operation, Past, PastOutcome};

use crate::aside::{files_of, milliseconds};
use crate::files::{screen_count, screen_files};

/// `pasts` : dans l'ordre des exécutions de `listing`.
pub fn view(lang: Lang, listing: &Listing, pasts: &[Past], quarantine: &impl Quarantine) -> Value {
    let total = pasts.iter().map(Past::freed);
    let total = total.fold(Freed::default(), Freed::and);
    let all = listing.executions.iter().zip(pasts);
    let unread = listing
        .executions
        .iter()
        .filter(|run| run.elements.is_err())
        .count();
    // La plus récente d'abord.
    let runs = all
        .rev()
        .filter_map(|(run, past)| one(lang, run, past, quarantine));
    json!({
        // Rien de supprimé : rien à dire de la place.
        "freed": (total != Freed::default() || unread > 0).then(|| total_freed(lang, total, unread)),
        "runs": runs.collect::<Vec<_>>(),
    })
}

/// `None` : arrêtée avant d'avoir rien noté.
fn one(
    lang: Lang,
    run: &ExecutionSummary,
    past: &Past,
    quarantine: &impl Quarantine,
) -> Option<Value> {
    let date = run.header.as_ref().map(|header| header.approved_at);
    let date = date.and_then(milliseconds);
    let Ok(elements) = &run.elements else {
        let unreadable = tr!(
            lang,
            "Liste illisible : ces fichiers ne sont pas touchés. Ils sont dans {}",
            "List unreadable: these files are not touched. They are in {}",
            display_path(&run.folder)
        );
        return Some(json!({ "date": date, "files": null, "dated": [], "now": [unreadable] }));
    };
    if elements.is_empty() {
        return None;
    }
    let count = |wanted: fn(&ElementStatus) -> bool| {
        let states = elements.iter().map(|element| &element.state.status);
        states.filter(|status| wanted(status)).count()
    };
    let left = count(|status| matches!(status, ElementStatus::NotMoved));
    let missing = count(|status| matches!(status, ElementStatus::Missing));
    // Le disque tranche, comme dans « Mis de côté ».
    let (files, present) = files_of(lang, run, quarantine);
    let pending = count(|status| {
        matches!(
            status,
            ElementStatus::Pending
                | ElementStatus::RestorePending { .. }
                | ElementStatus::PurgePending { .. }
        )
    });
    let to_check = files.len() - present.len() + pending;
    // Un dossier ou un lien mis de côté à la place d'un fichier, puis retiré à la main.
    let held = count(|status| {
        matches!(
            status,
            ElementStatus::InQuarantine { .. } | ElementStatus::KeptSubstitute
        )
    });
    let gone = missing + held - files.len();

    let dated = past.operations.iter().map(|operation| {
        json!({
            "date": operation.at.and_then(milliseconds),
            "text": happened(lang, operation.operation, operation.outcome),
        })
    });
    let undated = [
        (Operation::Deletion, past.undated_deleted),
        (Operation::Restoration, past.undated_restored),
    ];
    let undated = undated.into_iter().filter(|(_, files)| *files > 0);
    let undated = undated.map(|(operation, files)| {
        let outcome = PastOutcome::Done { files, space: None };
        json!({ "date": null, "text": happened(lang, operation, outcome) })
    });
    let now = [
        (present.len(), still as fn(Lang, usize) -> String),
        (to_check, checked),
        (left, in_place),
        (gone, not_found),
    ];
    let now = now.into_iter().filter(|(files, _)| *files > 0);
    Some(json!({
        "date": date,
        "files": tr!(
            lang,
            "{} mis de côté",
            "{} set aside",
            screen_files(lang, elements.len() - left - missing)
        ),
        "dated": dated.chain(undated).collect::<Vec<_>>(),
        "now": now.map(|(files, say)| say(lang, files)).collect::<Vec<_>>(),
    }))
}

fn happened(lang: Lang, operation: Operation, outcome: PastOutcome) -> String {
    match (operation, outcome) {
        (Operation::Deletion, PastOutcome::Done { files, space }) => {
            let count = number(lang, files);
            let done = if files > 1 {
                tr!(lang, "{count} supprimés.", "{count} deleted.")
            } else {
                tr!(lang, "{count} supprimé.", "{count} deleted.")
            };
            format!("{done} {}", freed(lang, Freed::of(files, space)))
        }
        (Operation::Restoration, PastOutcome::Done { files, .. }) => {
            tr!(
                lang,
                "{} remis en place.",
                "{} put back.",
                number(lang, files)
            )
        }
        (Operation::Deletion, PastOutcome::Unfinished { interrupted: true }) => tr!(
            lang,
            "suppression commencée, puis interrompue. Nombre de fichiers et espace libéré : inconnus.",
            "deletion started, then interrupted. Number of files and freed space: unknown."
        ),
        (Operation::Deletion, PastOutcome::Unfinished { interrupted: false }) => tr!(
            lang,
            "suppression commencée. Nombre de fichiers et espace libéré : inconnus.",
            "deletion started. Number of files and freed space: unknown."
        ),
        (Operation::Restoration, PastOutcome::Unfinished { interrupted: true }) => tr!(
            lang,
            "remise en place commencée, puis interrompue. Nombre de fichiers : inconnu.",
            "putting back started, then interrupted. Number of files: unknown."
        ),
        (Operation::Restoration, PastOutcome::Unfinished { interrupted: false }) => tr!(
            lang,
            "remise en place commencée. Nombre de fichiers : inconnu.",
            "putting back started. Number of files: unknown."
        ),
    }
}

/// Ce qui a été noté, jamais un minimum : la place gagnée peut être moindre.
fn freed(lang: Lang, freed: Freed) -> String {
    let Some(bytes) = freed.bytes else {
        return tr!(lang, "Espace libéré : inconnu.", "Freed space: unknown.");
    };
    let noted = tr!(
        lang,
        "Espace libéré noté : environ {}.",
        "Freed space recorded: about {}.",
        screen_size(lang, bytes)
    );
    let count = screen_files(
        lang,
        usize::try_from(freed.unmeasured).unwrap_or(usize::MAX),
    );
    match freed.unmeasured {
        0 => noted,
        1 => tr!(
            lang,
            "{noted} {count} non mesuré.",
            "{noted} {count} not measured."
        ),
        _ => tr!(
            lang,
            "{noted} {count} non mesurés.",
            "{noted} {count} not measured."
        ),
    }
}

/// `unread` : des mises de côté illisibles, dont rien n'est compté.
fn total_freed(lang: Lang, total: Freed, unread: usize) -> String {
    let said = freed(lang, total);
    match unread {
        0 => said,
        1 => tr!(
            lang,
            "{said} Une mise de côté illisible n'est pas comptée.",
            "{said} One unreadable set-aside is not counted."
        ),
        _ => tr!(
            lang,
            "{said} {} mises de côté illisibles ne sont pas comptées.",
            "{said} {} unreadable set-asides are not counted.",
            screen_count(lang, unread)
        ),
    }
}

fn number(lang: Lang, files: u64) -> String {
    screen_count(lang, usize::try_from(files).unwrap_or(usize::MAX))
}

fn still(lang: Lang, files: usize) -> String {
    let count = screen_count(lang, files);
    tr!(lang, "{count} encore de côté.", "{count} still set aside.")
}

fn checked(lang: Lang, files: usize) -> String {
    tr!(
        lang,
        "{} à vérifier, dans « Mis de côté ».",
        "{} to check, in “Set aside”.",
        screen_count(lang, files)
    )
}

fn in_place(lang: Lang, files: usize) -> String {
    let count = screen_count(lang, files);
    if files > 1 {
        tr!(
            lang,
            "{count} restés à leur place.",
            "{count} left in place."
        )
    } else {
        tr!(lang, "{count} resté à sa place.", "{count} left in place.")
    }
}

fn not_found(lang: Lang, files: usize) -> String {
    let count = screen_count(lang, files);
    if files > 1 {
        tr!(lang, "{count} introuvables.", "{count} not found.")
    } else {
        tr!(lang, "{count} introuvable.", "{count} not found.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::UNIX_EPOCH;
    use zaki_application::{ListedElement, Occupied};
    use zaki_domain::{Cause, ElementState, Planned, RuleId, TargetIdentity};
    use zaki_infra::FsQuarantine;

    fn run(elements: Result<Vec<ElementStatus>, Cause>) -> ExecutionSummary {
        let element = |(item, status)| ListedElement {
            state: ElementState {
                planned: Planned {
                    item,
                    origin: PathBuf::from(format!("f{item}")),
                    identity: identity(),
                    rule_id: RuleId("temp.user".into()),
                    rule_version: 1,
                },
                status,
            },
            in_quarantine: PathBuf::from("absent").join(item.to_string()),
        };
        ExecutionSummary {
            name: "1".into(),
            header: None,
            folder: PathBuf::from("dossier"),
            days: None,
            occupied: Occupied::default(),
            unexpected: Vec::new(),
            elements: match elements {
                Ok(all) => Ok((0..).zip(all).map(element).collect()),
                Err(cause) => Err(cause.into()),
            },
        }
    }

    fn identity() -> TargetIdentity {
        TargetIdentity {
            volume: 1,
            file: 1,
            size: 1,
            modified: UNIX_EPOCH,
        }
    }

    /// Chaque fichier est sur une ligne, et une seule.
    #[test]
    fn every_file_is_on_one_line() {
        let gone = ElementStatus::Purged { found_gone: false };
        let listing = Listing {
            reconciled: Vec::new(),
            executions: vec![run(Ok(vec![
                ElementStatus::NotMoved,
                ElementStatus::NotMoved,
                ElementStatus::Missing,
                ElementStatus::KeptSubstitute, // retiré à la main
                ElementStatus::InQuarantine {
                    identity: identity(),
                }, // disparu
                ElementStatus::Pending,
                gone,
            ]))],
        };
        let past = Past {
            undated_deleted: 1,
            ..Past::default()
        };
        let shown = view(Lang::Fr, &listing, &[past], &FsQuarantine);
        let run = &shown["runs"][0];
        assert_eq!(run["files"], "4\u{a0}fichiers mis de côté");
        assert_eq!(
            run["dated"][0]["text"],
            "1 supprimé. Espace libéré : inconnu."
        );
        let now = [
            "2 à vérifier, dans « Mis de côté ».",
            "2 restés à leur place.",
            "2 introuvables.",
        ];
        assert_eq!(run["now"], json!(now));
    }

    /// Le total ne tait pas ce qu'il ne sait pas.
    #[test]
    fn unreadable_runs_are_said_in_the_total() {
        let mut listing = Listing {
            reconciled: Vec::new(),
            executions: vec![run(Err(Cause::JournalInvalid(3)))],
        };
        let shown = view(Lang::Fr, &listing, &[Past::default()], &FsQuarantine);
        let one = "Espace libéré : inconnu. Une mise de côté illisible n'est pas comptée.";
        assert_eq!(shown["freed"], one);
        listing.executions.push(run(Err(Cause::JournalInvalid(3))));
        let pasts = [Past::default(), Past::default()];
        let shown = view(Lang::En, &listing, &pasts, &FsQuarantine);
        let two = "Freed space: unknown. 2 unreadable set-asides are not counted.";
        assert_eq!(shown["freed"], two);
    }

    /// La fin est peut-être une ligne abîmée : rien ne dit « interrompue ».
    #[test]
    fn interrupted_is_said_only_when_no_line_is_damaged() {
        for operation in [Operation::Deletion, Operation::Restoration] {
            for interrupted in [true, false] {
                let said = happened(Lang::Fr, operation, PastOutcome::Unfinished { interrupted });
                assert_eq!(said.contains("interrompue"), interrupted, "{said}");
            }
        }
    }
}
