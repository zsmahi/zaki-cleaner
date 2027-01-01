//! Rendu en français du rapport de scan, en texte ou en JSON.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

use crate::summary::{LISTED, LOST, files};
pub use zaki_application::text::{
    browser_reason, cache_left, detail, disk_space, display_path, failure, format_size, hidden,
    ignore_reason, issue_label, plain_path, profile_list, unavailable, visible,
};
use zaki_application::{
    BrowserSkip, EntryKind, ExecutionRefused, IssueKind, Lang, Quarantine, ReconcileError,
    Reconciled, RuleError, RuleProblem, ScanIssue, ScanReport, SkipReason, SkippedRule,
};
use zaki_domain::{
    Detail, EvaluationIssue, Failure, Finding, ProposedAction, Record, RiskLevel, Rule, RuleId,
};

/// Exemples affichés au plus par type de problème.
const EXAMPLES: usize = 3;
const NOTICE: &str = "Simulation : rien n'a été modifié.";
const LINKS_UNKNOWN: &str =
    "Liens physiques non détectés sur ce système : l'estimation peut être trop haute.";

pub fn text(report: &ScanReport, rules: &[Rule]) -> String {
    let mut out = String::new();
    // Une règle écartée n'a rien examiné : jamais « 0 fichier », voir plus bas. Un seul
    // profil écarté ne cache pas ce qui est trouvé dans les autres.
    let examined = |rule: &&Rule| {
        !report.skipped.iter().any(|s| s.rule_id == rule.id)
            || report.findings.iter().any(|f| f.rule_id == rule.id)
    };
    for rule in rules.iter().filter(examined) {
        let (count, size) = rule_totals(report, rule);
        let files = if count <= 1 { "fichier" } else { "fichiers" };
        let _ = writeln!(
            out,
            "Règle {} (v{}) : {count} {files}, {} (estimation)",
            rule.id.0,
            rule.version,
            format_size(Lang::Fr, size)
        );
        let _ = writeln!(
            out,
            "  risque {}, action proposée : {}",
            risk_label(rule.risk),
            action_label(rule.action)
        );
        let _ = writeln!(out, "  {}", rule.explanation);
    }
    if !report.skipped.is_empty() {
        let _ = write!(
            out,
            "\n{}",
            skipped_lines(&report.skipped, &report.findings)
        );
    }
    if !report.issues.is_empty() {
        let _ = write!(out, "\nProblèmes :\n{}", issue_lines(&report.issues));
    }
    if links_unknown(report) {
        let _ = writeln!(out, "\n{LINKS_UNKNOWN}");
    }
    let _ = writeln!(out, "\n{NOTICE}");
    out
}

/// Message français ; le texte d'origine de `toml` (en anglais) vient en détail.
pub fn rule_error(error: &RuleError) -> String {
    let reason = match error {
        RuleError::Syntax(detail) => format!("fichier TOML illisible. Détail : {detail}"),
        RuleError::Refused(problem) => rule_problem(*problem).into(),
        RuleError::UnsupportedSchema(version) => {
            format!("version de schéma {version} non prise en charge (attendues : 1, 2 et 3).")
        }
        RuleError::NoPlatform => "aucune plateforme dans « platforms ».".into(),
        RuleError::EmptyField(field) => format!("le champ « {field} » est vide."),
        RuleError::DuplicatePlatform => "plateforme en double dans « platforms ».".into(),
        RuleError::ZeroMinAge => "« min_age_days » doit être supérieur à 0.".into(),
        RuleError::MissingUsedBy => "« used_by » manque.".into(),
    };
    format!("Règle invalide : {reason}")
}

fn rule_problem(problem: RuleProblem) -> &'static str {
    match problem {
        RuleProblem::BrowserSchema => {
            "le schéma 3 et une racine de navigateur vont toujours ensemble"
        }
        RuleProblem::AgeInSchema3 => "« min_age_days » et « used_by » n'existent pas au schéma 3",
        RuleProblem::WholeCacheNotTrue => "le schéma 3 demande « whole_cache = true »",
        RuleProblem::SkipIfOpenMissing => "« skip_if_open » manque",
        RuleProblem::BrowserFields => {
            "« whole_cache » et « skip_if_open » demandent « schema_version = 3 »"
        }
        RuleProblem::MinAgeMissing => "« min_age_days » manque",
        RuleProblem::UsedByInSchema1 => "« used_by » demande « schema_version = 2 »",
    }
}

/// 1 si une racine a été écartée avant tout parcours, sinon 0 (même avec des problèmes).
pub fn exit_code(report: &ScanReport) -> u8 {
    u8::from(report.has_refused_root())
}

fn links_unknown(report: &ScanReport) -> bool {
    report.findings.iter().any(|f| f.link_count.is_none())
}

/// Champs dans un ordre fixe, listes déjà triées par `scan` : sortie stable.
#[derive(Serialize)]
struct JsonReport<'a> {
    simulation: bool,
    refused_root: bool,
    link_count_unknown: bool,
    rules: Vec<JsonRule<'a>>,
    skipped: Vec<JsonSkipped<'a>>,
    findings: Vec<JsonFinding<'a>>,
    issues: Vec<JsonIssue>,
}

#[derive(Serialize)]
struct JsonSkipped<'a> {
    rule_id: &'a str,
    reason: &'static str,
    path: Option<String>,
    variable: Option<&'static str>,
    detail: Option<String>,
    /// Profils laissés.
    count: Option<usize>,
}

#[derive(Serialize)]
struct JsonRule<'a> {
    id: &'a str,
    version: u32,
    risk: &'static str,
    action: &'static str,
    explanation: &'a str,
    files: usize,
    reclaimable_bytes: u64,
}

#[derive(Serialize)]
struct JsonFinding<'a> {
    rule_id: &'a str,
    rule_version: u32,
    path: String,
    size: u64,
    modified_unix_seconds: i64,
    link_count: Option<u64>,
}

#[derive(Serialize)]
struct JsonIssue {
    kind: &'static str,
    path: Option<String>,
    detail: Option<String>,
}

/// Les chemins passent en texte avec remplacement : un nom non Unicode ne fait
/// échouer ni le rendu ni le JSON.
pub fn json(report: &ScanReport, rules: &[Rule]) -> serde_json::Result<String> {
    let document = JsonReport {
        simulation: true,
        refused_root: report.has_refused_root(),
        link_count_unknown: links_unknown(report),
        rules: rules
            .iter()
            .map(|rule| {
                let (files, reclaimable_bytes) = rule_totals(report, rule);
                JsonRule {
                    id: &rule.id.0,
                    version: rule.version,
                    risk: risk_id(rule.risk),
                    action: action_id(rule.action),
                    explanation: &rule.explanation,
                    files,
                    reclaimable_bytes,
                }
            })
            .collect(),
        skipped: report
            .skipped
            .iter()
            .map(|rule| {
                let mut count = None;
                let (reason, variable, detail) = match &rule.reason {
                    SkipReason::Absent => ("absent", None, None),
                    SkipReason::Moved { variable } => ("moved", Some(*variable), None),
                    SkipReason::NotAFolder => ("not_a_folder", None, None),
                    SkipReason::Unreadable(error) => ("unreadable", None, Some(raw_detail(error))),
                    SkipReason::Browser(BrowserSkip::BrowserOpen) => ("browser_open", None, None),
                    SkipReason::Browser(BrowserSkip::ProcessesUnreadable) => {
                        ("processes_unreadable", None, None)
                    }
                    SkipReason::Browser(BrowserSkip::ProfileList(why)) => {
                        ("profile_list", None, Some(profile_list(Lang::Fr, why)))
                    }
                    SkipReason::Browser(BrowserSkip::ProfilesElsewhere(n)) => {
                        count = Some(*n);
                        ("profiles_elsewhere", None, None)
                    }
                    SkipReason::Browser(BrowserSkip::ProfilesUnlisted(n)) => {
                        count = Some(*n);
                        ("profiles_unlisted", None, None)
                    }
                    SkipReason::Browser(BrowserSkip::IndexMissing) => ("index_missing", None, None),
                };
                JsonSkipped {
                    rule_id: &rule.rule_id.0,
                    reason,
                    path: rule.path.as_deref().map(plain_path),
                    variable,
                    detail,
                    count,
                }
            })
            .collect(),
        findings: report
            .findings
            .iter()
            .map(|finding| JsonFinding {
                rule_id: &finding.rule_id.0,
                rule_version: finding.rule_version,
                path: plain_path(&finding.path),
                size: finding.identity.size,
                modified_unix_seconds: unix_seconds(finding.identity.modified),
                link_count: finding.link_count,
            })
            .collect(),
        issues: report
            .issues
            .iter()
            .map(|issue| {
                let (kind, detail) = issue_id(&issue.kind);
                JsonIssue {
                    kind,
                    path: issue.path.as_deref().map(plain_path),
                    detail,
                }
            })
            .collect(),
    };
    // Hors ASCII et DEL ne se trouvent que dans les chaînes : échappés à la façon de
    // JSON, les caractères invisibles se voient à l'écran et se relisent à l'identique.
    let mut out = String::new();
    for c in serde_json::to_string_pretty(&document)?.chars() {
        if hidden(c) && c != '\n' {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out.push('\n');
    Ok(out)
}

/// Secondes depuis 1970, négatives avant ; saturées aux bornes de `i64`.
fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_secs()).unwrap_or(i64::MAX),
        Err(before) => i64::try_from(before.duration().as_secs()).map_or(i64::MIN, |s| -s),
    }
}

/// Pour le JSON, qui échappe à sa façon : un message du système y reste à l'identique.
fn raw_detail(problem: &Detail) -> String {
    match problem {
        Detail::Zaki(_) => detail(Lang::Fr, problem),
        Detail::System { message, code } => Detail::joined(message, *code),
        Detail::Noted(text) => text.clone(),
    }
}

fn issue_id(kind: &IssueKind) -> (&'static str, Option<String>) {
    match kind {
        IssueKind::PermissionDenied => ("permission_denied", None),
        IssueKind::Vanished => ("vanished", None),
        IssueKind::RootNotAllowed => ("root_not_allowed", None),
        IssueKind::ProtectedRoot => ("protected_root", None),
        IssueKind::InvalidProtectedPath(entry) => {
            ("invalid_protected_path", Some(plain_path(&entry.0)))
        }
        IssueKind::UnresolvedRoot => ("unresolved_root", None),
        IssueKind::Evaluation(EvaluationIssue::FutureTimestamp) => ("future_timestamp", None),
        IssueKind::Evaluation(EvaluationIssue::ProtectedTarget) => ("protected_target", None),
        IssueKind::Skipped(_) => ("rule_skipped", None),
        IssueKind::Other(message) => ("other", Some(raw_detail(message))),
    }
}

fn risk_id(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "low",
        RiskLevel::Medium => "medium",
        RiskLevel::High => "high",
    }
}

fn action_id(action: ProposedAction) -> &'static str {
    match action {
        ProposedAction::Delete => "delete",
        ProposedAction::Quarantine => "quarantine",
    }
}

/// Nombre de constats et taille récupérable de la règle.
/// Limite : un fichier lié par deux règles compte zéro dans chacune (les racines ne se recouvrent pas).
fn rule_totals(report: &ScanReport, rule: &Rule) -> (usize, u64) {
    let only_rule = ScanReport {
        findings: report
            .findings
            .iter()
            .filter(|f| f.rule_id == rule.id)
            .cloned()
            .collect(),
        issues: Vec::new(),
        skipped: Vec::new(),
    };
    (only_rule.findings.len(), only_rule.reclaimable_size())
}

/// Une ligne par règle écartée. Même rendu pour `zaki scan` et `zaki clean`. Une règle qui a
/// quand même des constats dans `found` ne l'est qu'en partie.
pub fn skipped_lines<'a>(
    skipped: &[SkippedRule],
    found: impl IntoIterator<Item = &'a Finding>,
) -> String {
    let found: BTreeSet<&RuleId> = found.into_iter().map(|finding| &finding.rule_id).collect();
    let partial = |rule: &SkippedRule| {
        matches!(
            rule.reason,
            SkipReason::Browser(BrowserSkip::ProfilesElsewhere(_))
                | SkipReason::Browser(BrowserSkip::ProfilesUnlisted(_))
        ) || found.contains(&rule.rule_id)
    };
    let mut out = String::from(if skipped.iter().any(partial) {
        "Règles écartées, en tout ou en partie :\n"
    } else {
        "Règles écartées :\n"
    });
    for rule in skipped {
        let path = rule.path.as_deref().map(display_path).unwrap_or_default();
        let reason = match &rule.reason {
            SkipReason::Absent if path.is_empty() => "cache absent".into(),
            SkipReason::Absent => format!("cache absent : {path}"),
            SkipReason::Moved { variable } => format!("déplacé par {variable} vers {path}"),
            SkipReason::NotAFolder => {
                format!("lien, jonction ou fichier à la place d'un dossier : {path}")
            }
            SkipReason::Unreadable(error) => {
                format!("dossier illisible ({}) : {path}", detail(Lang::Fr, error))
            }
            SkipReason::Browser(reason) if path.is_empty() => browser_reason(Lang::Fr, reason),
            SkipReason::Browser(reason) => format!("{} : {path}", browser_reason(Lang::Fr, reason)),
        };
        let _ = writeln!(out, "  {} : {reason}", rule.rule_id.0);
    }
    out
}

/// Une ligne par sorte de problème : libellé, compte et premiers exemples. Même
/// rendu pour `zaki scan` et `zaki clean`.
pub fn issue_lines(issues: &[ScanIssue]) -> String {
    let mut out = String::new();
    for (label, (count, examples)) in issue_groups(issues) {
        let _ = write!(out, "- {label} ({count})");
        if !examples.is_empty() {
            let more = if count > examples.len() { ", …" } else { "" };
            let _ = write!(out, " : {}{more}", examples.join(", "));
        }
        out.push('\n');
    }
    out
}

/// Problèmes regroupés par libellé (ordre stable) : `(compte, exemples)`.
fn issue_groups(issues: &[ScanIssue]) -> BTreeMap<String, (usize, Vec<String>)> {
    let mut groups: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    for issue in issues {
        let group = groups
            .entry(issue_label(Lang::Fr, &issue.kind))
            .or_default();
        group.0 += 1;
        if let Some(path) = &issue.path
            && group.1.len() < EXAMPLES
        {
            group.1.push(display_path(path));
        }
    }
    groups
}

fn risk_label(risk: RiskLevel) -> &'static str {
    match risk {
        RiskLevel::Low => "faible",
        RiskLevel::Medium => "moyen",
        RiskLevel::High => "élevé",
    }
}

fn action_label(action: ProposedAction) -> &'static str {
    match action {
        ProposedAction::Delete => "suppression",
        ProposedAction::Quarantine => "quarantaine",
    }
}

/// Écrit le message et rend le code ; une sortie fermée ne change pas le code.
pub fn say(output: &mut dyn std::io::Write, text: &str, code: u8) -> u8 {
    let _ = output.write_all(text.as_bytes());
    code
}

/// Commande qui retire le lien seul, jamais sa cible, et échoue sur un dossier plein.
/// `None` : dossier, type inconnu, ou chemin qui ne s'écrit pas fidèlement.
pub fn removal_command(path: &Path, kind: EntryKind) -> Option<String> {
    let link = matches!(kind, EntryKind::DirectoryLink | EntryKind::FileLink);
    let faithful = path.to_str().is_some_and(|text| visible(text) == text);
    if !link || !faithful {
        return None;
    }
    let path = display_path(path);
    if cfg!(windows) {
        // PowerShell ferme aussi une chaîne sur les apostrophes typographiques ; chacune
        // s'échappe en se doublant.
        let mut quoted = String::new();
        for c in path.chars() {
            quoted.push(c);
            if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
                quoted.push(c);
            }
        }
        let class = match kind {
            EntryKind::DirectoryLink => "Directory",
            _ => "File",
        };
        Some(format!("[IO.{class}]::Delete('{quoted}')"))
    } else {
        Some(format!("unlink '{}'", path.replace('\'', r"'\''")))
    }
}

/// « moins d'un jour », « 3 jours » ou « durée inconnue ».
pub fn duration(days: Option<u64>) -> String {
    match days {
        None => "durée inconnue".into(),
        Some(0) => "moins d'un jour".into(),
        Some(1) => "1 jour".into(),
        Some(days) => format!("{days} jours"),
    }
}

/// Un substitut conservé : jamais restauré ni purgé par l'outil. Ce que c'est d'après
/// le disque, son chemin en quarantaine, et comment le retirer à la main. Même texte
/// pour toutes les commandes.
pub fn substitute(in_quarantine: &Path, kind: EntryKind) -> String {
    let what = match kind {
        EntryKind::Nothing => return "substitut retiré".into(),
        EntryKind::File => "fichier ordinaire",
        EntryKind::Directory => "dossier",
        EntryKind::DirectoryLink => "lien vers un dossier ou jonction",
        EntryKind::FileLink if cfg!(windows) => "lien vers un fichier",
        EntryKind::FileLink => "lien",
        EntryKind::Other | EntryKind::Unreadable => "type inconnu",
    };
    let advice = match (removal_command(in_quarantine, kind), kind) {
        (Some(command), _) if cfg!(windows) => {
            format!("Pour retirer le lien seul, dans PowerShell : {command}")
        }
        (Some(command), _) => format!("Pour retirer le lien seul : {command}"),
        (None, EntryKind::Directory) => {
            "Ouvrez-le et vérifiez son contenu avant de le supprimer".into()
        }
        (None, _) => "À vérifier à la main".into(),
    };
    format!(
        "SUBSTITUT CONSERVÉ, {what} : {}. {advice}",
        display_path(in_quarantine)
    )
}

/// `reason`, dit d'un élément resté en quarantaine ; si le disque y montre un dossier ou
/// un lien, ce que c'est et comment le retirer.
pub fn still_there(reason: &Failure, in_quarantine: &Path, quarantine: &impl Quarantine) -> String {
    let kind = quarantine.kind_of(in_quarantine);
    let place = match kind {
        EntryKind::Nothing | EntryKind::File | EntryKind::Unreadable => {
            format!("({})", display_path(in_quarantine))
        }
        _ => format!(": {}", substitute(in_quarantine, kind)),
    };
    format!("ÉCHEC, {} {place}", failure(Lang::Fr, reason))
}

pub fn stopped_line(stopped: &Detail) -> String {
    let stopped = detail(Lang::Fr, stopped);
    format!("ARRÊT : {stopped}. La suite n'a pas été traitée.\n")
}

/// L'espace libéré : nul, il est dit en toutes lettres.
pub fn freed(bytes: u64) -> String {
    if bytes == 0 {
        "0 octet".into()
    } else {
        format_size(Lang::Fr, bytes)
    }
}

/// Exécution refusée avant toute action.
pub fn refusal(refused: &ExecutionRefused) -> String {
    match refused {
        ExecutionRefused::Unavailable(error) => unavailable(Lang::Fr, error),
        ExecutionRefused::UnknownExecution(name) => format!("Exécution inconnue : {name}"),
        ExecutionRefused::Unreadable(reason) => {
            let reason = detail(Lang::Fr, reason);
            format!(
                "Exécution illisible, rien n'est fait : {reason}. Son dossier : zaki quarantine"
            )
        }
        ExecutionRefused::NotReconciled => {
            "Exécution non réconciliée, rien n'est purgé. Détail : zaki quarantine".into()
        }
        ExecutionRefused::UnknownElements(items) => {
            let items: Vec<String> = items.iter().map(u64::to_string).collect();
            format!("Éléments inconnus : {}", items.join(", "))
        }
        ExecutionRefused::UnknownRule(rule) => {
            format!("Règle absente de cette exécution : {}", visible(rule))
        }
        ExecutionRefused::ReversedRange(first, last) => {
            format!("Plage inversée : {first}-{last}")
        }
        ExecutionRefused::PartialCache(rule) => {
            let rule = visible(&rule.0);
            format!(
                "Rien n'est fait : un cache de navigateur se remet en place entier. \
                 Désignez toute la règle : {rule}"
            )
        }
    }
}

/// Ce que la réconciliation a ajouté, exécution par exécution ; les problèmes en
/// évidence, avec les deux chemins. Rien si elle n'a rien ajouté. Au-delà de `LISTED`, les
/// fichiers restés à leur place et les introuvables sont comptés, à part : un cache de navigateur
/// est noté d'avance en entier, et le navigateur l'a peut-être refait depuis.
pub fn reconciled(all: &[Reconciled], quarantine: &impl Quarantine) -> String {
    let mut out = String::new();
    for execution in all {
        match &execution.outcome {
            Ok(items) if items.is_empty() => {}
            Ok(items) => {
                let _ = writeln!(out, "Exécution {} réconciliée :", execution.execution);
                let many = |kind: fn(&Record) -> bool| {
                    let count = items.iter().filter(|item| kind(&item.record)).count();
                    (count > LISTED).then_some(count)
                };
                let stayed = many(|record| matches!(record, Record::NotExecuted { .. }));
                let lost = many(|record| matches!(record, Record::Missing { .. }));
                if let Some(count) = stayed {
                    let _ = writeln!(out, "  {} restés à leur place", files(Lang::Fr, count));
                }
                if let Some(count) = lost {
                    let _ = writeln!(
                        out,
                        "  {} {LOST}S après un arrêt, sans doute effacés ou changés depuis. \
                         Leur liste : zaki quarantine {}",
                        files(Lang::Fr, count),
                        execution.execution
                    );
                }
                let counted = |record: &Record| match record {
                    Record::NotExecuted { .. } => stayed.is_some(),
                    Record::Missing { .. } => lost.is_some(),
                    _ => false,
                };
                for item in items.iter().filter(|item| !counted(&item.record)) {
                    let _ = writeln!(
                        out,
                        "  {} : {}",
                        display_path(&item.origin),
                        if item.not_a_file {
                            let kind = quarantine.kind_of(&item.in_quarantine);
                            substitute(&item.in_quarantine, kind)
                        } else {
                            reconciled_record(&item.record, &item.in_quarantine, quarantine)
                        }
                    );
                }
            }
            Err(error) => {
                let _ = writeln!(
                    out,
                    "ATTENTION : exécution {} non réconciliée : {}",
                    execution.execution,
                    reconcile_error(error)
                );
            }
        }
    }
    out
}

/// Exhaustif : un nouvel enregistrement ne s'affiche pas sans libellé français.
fn reconciled_record(
    record: &Record,
    in_quarantine: &Path,
    quarantine: &impl Quarantine,
) -> String {
    let place = display_path(in_quarantine);
    match record {
        Record::Done { .. } => format!("en quarantaine ({place})"),
        Record::KeptModified { .. } => format!("en quarantaine, modifié ({place})"),
        Record::NotExecuted { .. } => "resté à sa place".into(),
        Record::Missing { .. } | Record::RestoreMissing { .. } => LOST.into(),
        Record::KeptSubstitute { .. } => {
            substitute(in_quarantine, quarantine.kind_of(in_quarantine))
        }
        Record::Restored { .. } => "restauré".into(),
        Record::RestoreNotExecuted { .. } | Record::PurgeNotExecuted { .. } => {
            format!("toujours en quarantaine ({place})")
        }
        Record::PurgeFoundGone { .. } => "purgé, constaté après un arrêt".into(),
        // La réconciliation n'ajoute pas ceux-ci ; libellés pour un rapport complet.
        Record::PutBack { .. } => "remis en place".into(),
        Record::Ignored { reason, .. } => format!("ignoré, {}", ignore_reason(Lang::Fr, *reason)),
        Record::Failed { reason, .. }
        | Record::RestoreFailed { reason, .. }
        | Record::PurgeFailed { reason, .. } => format!("ÉCHEC, {}", failure(Lang::Fr, reason)),
        Record::PurgePlanned { .. } => "purge prévue".into(),
        Record::Purged { .. } => "purgé".into(),
        Record::PurgeIgnored { .. } => format!("changé, non purgé ({place})"),
        Record::RestorePlanned { .. } => "restauration prévue".into(),
        Record::Header(_)
        | Record::Planned(_)
        | Record::DirCreated { .. }
        | Record::Finished
        | Record::SchemaRaised => "prévu".into(),
    }
}

fn reconcile_error(error: &ReconcileError) -> String {
    match error {
        ReconcileError::Inconsistent(inconsistent) => format!(
            "journal incohérent (enregistrement {})",
            inconsistent.record + 1
        ),
        ReconcileError::Journal(error) => {
            format!("journal non écrit : {}", detail(Lang::Fr, &error.into()))
        }
        ReconcileError::Read(error) => {
            format!("disque illisible : {}", detail(Lang::Fr, &error.into()))
        }
        ReconcileError::Unreadable(reason) => {
            format!("journal illisible : {}", detail(Lang::Fr, reason))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};
    use zaki_application::{IssueKind, ScanIssue, ScanReport, builtin_rules};
    use zaki_domain::{Finding, TargetIdentity};

    /// Un gros cache interrompu : ce qui est resté, puis ce qui manque, est compté ; peu nombreux,
    /// chacun garde sa ligne.
    #[test]
    fn files_left_by_an_interrupted_run_are_counted() {
        let shown = |stayed: usize, lost: u64| {
            let mut items: Vec<_> = (0..stayed as u64)
                .map(|item| Record::NotExecuted { item })
                .collect();
            items.extend((900..900 + lost).map(|item| Record::Missing { item }));
            let item = |record| zaki_application::ReconciledItem {
                record,
                origin: PathBuf::from("a"),
                in_quarantine: PathBuf::from("q"),
                not_a_file: false,
            };
            let one = Reconciled {
                execution: "1".into(),
                outcome: Ok(items.into_iter().map(item).collect()),
            };
            reconciled(&[one], &zaki_infra::FsQuarantine)
        };
        let few = shown(LISTED, 50);
        assert_eq!(few.matches("resté à sa place").count(), LISTED);
        assert_eq!(few.matches("a : INTROUVABLE").count(), 50);
        let many = shown(LISTED + 1, 1);
        assert_eq!(many.lines().count(), 3, "{many}");
        assert!(many.contains("  51 fichiers restés à leur place"), "{many}");
        assert!(many.contains("a : INTROUVABLE"), "{many}");
        let lost = shown(0, 51);
        assert_eq!(lost.lines().count(), 2, "{lost}");
        assert!(lost.contains("  51 fichiers INTROUVABLES"), "{lost}");
        assert!(lost.contains("zaki quarantine 1"), "{lost}");
    }

    fn finding(path: &str, file: u128, size: u64, link_count: Option<u64>) -> Finding {
        let rule = &builtin_rules().unwrap()[0];
        Finding {
            rule_id: rule.id.clone(),
            rule_version: rule.version,
            path: PathBuf::from(path),
            identity: TargetIdentity {
                volume: 1,
                file,
                size,
                modified: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            },
            link_count,
            allocated: Some(10),
            risk: rule.risk,
            action: rule.action,
            explanation: rule.explanation.clone(),
        }
    }

    fn issue(path: Option<&str>, kind: IssueKind) -> ScanIssue {
        ScanIssue {
            path: path.map(PathBuf::from),
            kind,
        }
    }

    #[test]
    fn text_lists_rules_issues_and_simulation_notice() {
        let report = ScanReport {
            findings: vec![
                finding("/t/a.tmp", 1, 1000, Some(1)),
                finding("/t/b.tmp", 2, 2048, Some(1)),
            ],
            issues: vec![issue(Some("/t/locked"), IssueKind::PermissionDenied)],
            skipped: Vec::new(),
        };
        let out = text(&report, &builtin_rules().unwrap());
        let expected = [
            "temp.user",
            "2 fichiers",
            "3,0 Kio (estimation)",
            "risque faible",
            "action proposée : quarantaine",
            "Fichiers temporaires âgés d'au moins 7 jours.",
            "accès refusé (1) : /t/locked",
        ];
        for part in expected {
            assert!(out.contains(part), "« {part} » absent de :\n{out}");
        }
        assert!(
            out.trim_end()
                .ends_with("Simulation : rien n'a été modifié."),
            "{out}"
        );
    }

    #[test]
    fn names_invalid_protected_entry() {
        let entry = zaki_domain::InvalidProtectedPath(PathBuf::from("relatif"));
        let report = ScanReport {
            findings: vec![],
            issues: vec![issue(None, IssueKind::InvalidProtectedPath(entry))],
            skipped: Vec::new(),
        };
        let out = text(&report, &builtin_rules().unwrap());
        assert!(out.contains("liste protégée invalide : relatif"), "{out}");
        assert!(!out.contains("racine non autorisée"), "{out}");
        assert_eq!(exit_code(&report), 1);
    }

    #[test]
    fn names_unresolved_root() {
        let report = ScanReport {
            findings: vec![],
            issues: vec![issue(Some("/absent"), IssueKind::UnresolvedRoot)],
            skipped: Vec::new(),
        };
        let out = text(&report, &builtin_rules().unwrap());
        assert!(
            out.contains("dossier temporaire introuvable (1) : /absent"),
            "{out}"
        );
        assert!(!out.contains("racine non autorisée"), "{out}");
        assert_eq!(exit_code(&report), 1);
    }

    #[test]
    fn groups_issues_by_kind() {
        let issues = (0..10)
            .map(|n| issue(Some(&format!("/t/{n}")), IssueKind::PermissionDenied))
            .collect();
        let report = ScanReport {
            findings: vec![],
            issues,
            skipped: Vec::new(),
        };
        let out = text(&report, &builtin_rules().unwrap());
        let lines: Vec<&str> = out.lines().filter(|l| l.contains("accès refusé")).collect();
        assert_eq!(lines, vec!["- accès refusé (10) : /t/0, /t/1, /t/2, …"]);
    }

    #[test]
    fn warns_when_link_count_unknown() {
        let warning =
            "Liens physiques non détectés sur ce système : l'estimation peut être trop haute.";
        let known = ScanReport {
            findings: vec![finding("/t/a.tmp", 1, 10, Some(1))],
            issues: vec![],
            skipped: Vec::new(),
        };
        assert!(!text(&known, &builtin_rules().unwrap()).contains(warning));
        let unknown = ScanReport {
            findings: vec![finding("/t/a.tmp", 1, 10, None)],
            issues: vec![],
            skipped: Vec::new(),
        };
        assert!(text(&unknown, &builtin_rules().unwrap()).contains(warning));
    }

    #[test]
    fn explains_rule_errors_in_french() {
        use zaki_application::RuleError;
        let cases = [
            (RuleError::UnsupportedSchema(9), "version de schéma 9"),
            (RuleError::NoPlatform, "« platforms »"),
            (RuleError::EmptyField("explanation"), "« explanation »"),
            (RuleError::DuplicatePlatform, "« platforms »"),
            (RuleError::ZeroMinAge, "« min_age_days »"),
        ];
        for (error, culprit) in cases {
            let message = rule_error(&error);
            assert!(message.starts_with("Règle invalide : "), "{message}");
            assert!(message.contains(culprit), "{message}");
        }
        let syntax = rule_error(&RuleError::Syntax("expected `=`".into()));
        assert!(
            syntax.starts_with("Règle invalide : fichier TOML illisible."),
            "{syntax}"
        );
        assert!(syntax.ends_with("Détail : expected `=`"), "{syntax}");
    }

    fn sample() -> ScanReport {
        ScanReport {
            findings: vec![
                finding("/t/a.tmp", 1, 1000, Some(1)),
                finding("/t/b.tmp", 2, 2048, None),
            ],
            issues: vec![issue(Some("/t/locked"), IssueKind::PermissionDenied)],
            skipped: Vec::new(),
        }
    }

    #[test]
    fn json_is_deterministic() {
        let rules = builtin_rules().unwrap();
        let first = json(&sample(), &rules).unwrap();
        assert_eq!(first, json(&sample(), &rules).unwrap());
        let value: serde_json::Value = serde_json::from_str(&first).unwrap();
        assert_eq!(value["simulation"], true);
        assert_eq!(value["rules"][0]["id"], "temp.user");
        assert_eq!(value["rules"][0]["files"], 2);
        assert_eq!(value["rules"][0]["reclaimable_bytes"], 3048);
        assert_eq!(value["rules"][0]["risk"], "low");
        assert_eq!(value["rules"][0]["action"], "quarantine");
        assert_eq!(value["findings"][0]["path"], "/t/a.tmp");
        assert_eq!(value["findings"][0]["modified_unix_seconds"], 1_700_000_000);
        assert_eq!(value["findings"][1]["link_count"], serde_json::Value::Null);
        assert_eq!(value["issues"][0]["kind"], "permission_denied");
        assert_eq!(value["issues"][0]["path"], "/t/locked");
        assert_eq!(value["link_count_unknown"], true);
        assert_eq!(value["refused_root"], false);
    }

    #[test]
    fn text_is_deterministic() {
        let rules = builtin_rules().unwrap();
        assert_eq!(text(&sample(), &rules), text(&sample(), &rules));
    }

    /// Fichier réel listé par `StdFileSystem`, dans le dossier `tempfile` du test.
    #[cfg(target_os = "linux")]
    #[test]
    fn non_unicode_file_name_in_json() {
        use std::os::unix::ffi::OsStrExt;
        use zaki_application::FileSystem;
        let dir = tempfile::tempdir().unwrap();
        let name = std::ffi::OsStr::from_bytes(b"bad\xff.tmp");
        std::fs::write(dir.path().join(name), b"x").unwrap();
        let candidate = zaki_infra::StdFileSystem
            .walk(dir.path())
            .remove(0)
            .unwrap();
        let mut found = finding("", 1, 1, Some(1));
        found.path = candidate.path.clone();
        found.identity = candidate.identity;
        let report = ScanReport {
            findings: vec![found],
            issues: vec![ScanIssue {
                path: Some(candidate.path),
                kind: IssueKind::Vanished,
            }],
            skipped: Vec::new(),
        };
        let rules = builtin_rules().unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&json(&report, &rules).unwrap()).unwrap();
        let shown = value["findings"][0]["path"].as_str().unwrap();
        assert!(shown.ends_with("bad\u{FFFD}.tmp"), "{shown}");
        assert!(text(&report, &rules).contains("bad\u{FFFD}.tmp"));
    }

    #[test]
    fn zero_and_one_are_singular() {
        let rules = builtin_rules().unwrap();
        assert!(text(&ScanReport::default(), &rules).contains(": 0 fichier,"));
        let one = ScanReport {
            findings: vec![finding("/t/a.tmp", 1, 10, Some(1))],
            issues: vec![],
            skipped: Vec::new(),
        };
        assert!(text(&one, &rules).contains(": 1 fichier,"));
    }

    /// Les chemins canonisés de Windows s'affichent sans le préfixe `\\?\`.
    #[cfg(windows)]
    #[test]
    fn hides_verbatim_prefix() {
        let report = ScanReport {
            findings: vec![finding(r"\\?\C:\t\a.tmp", 1, 10, None)],
            issues: vec![
                issue(Some(r"\\?\C:\t\x"), IssueKind::PermissionDenied),
                issue(Some(r"\\?\UNC\srv\share\y"), IssueKind::Vanished),
            ],
            skipped: Vec::new(),
        };
        let rules = builtin_rules().unwrap();
        let out = text(&report, &rules);
        assert!(out.contains(r"accès refusé (1) : C:\t\x"), "{out}");
        assert!(
            out.contains(r"pendant le scan (1) : \\srv\share\y"),
            "{out}"
        );
        let value: serde_json::Value =
            serde_json::from_str(&json(&report, &rules).unwrap()).unwrap();
        assert_eq!(value["findings"][0]["path"], r"C:\t\a.tmp");
    }

    #[test]
    fn sizes_round_to_the_next_unit() {
        assert_eq!(format_size(Lang::Fr, 1023), "1023 o");
        assert_eq!(format_size(Lang::Fr, 1024), "1,0 Kio");
        assert_eq!(format_size(Lang::Fr, 1_048_575), "1,0 Mio");
        assert_eq!(format_size(Lang::Fr, 1_572_864), "1,5 Mio");
    }

    #[test]
    fn issues_alone_keep_code_zero() {
        let report = ScanReport {
            findings: vec![],
            issues: vec![issue(Some("/t/x"), IssueKind::PermissionDenied)],
            skipped: Vec::new(),
        };
        assert_eq!(exit_code(&report), 0);
    }
}
