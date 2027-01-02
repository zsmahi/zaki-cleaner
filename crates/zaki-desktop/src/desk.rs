//! Le moteur, vu de la fenêtre : ses résultats en textes et en nombres.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Value, json};
use zaki_application::text::{
    Tally, browser_reason, detail, display_path, issue_label, screen_size, unavailable,
};
use zaki_application::{
    BrowserSkip, Environment, ExecutionRefused, FileSystem, IssueKind, Lang, Progress,
    QuarantineUnavailable, Reconciled, ScanIssue, ScanReport, SkipReason, ToolsInUse, clean,
    history, list, prepare, prepare_purge, quarantine_volume, restore, rules_for, scan_while,
    tools_in_use, tr,
};
use zaki_domain::{CleaningPlan, Finding, PlanRefusal, RiskLevel, Rule};
use zaki_infra::{FsQuarantine, disk_space};

use crate::aside::{Alert, Aside, alerts};
use crate::deletion::Deletion;
use crate::files::{DETAILS, screen_files, size_text};
use crate::problem::{Act, Code, Line, Why};
use crate::report::{self, Noted, Report, Verb};
use crate::words::{Words, words};
use crate::{past, problem};

/// Appelé avec le nom de la règle et le nombre de fichiers vus ; `Break` arrête.
pub type Watch<'a> = &'a mut dyn FnMut(&str, usize) -> ControlFlow<()>;

/// Le moteur, vu de la fenêtre. Chaque texte rendu est dans la langue demandée.
pub trait Engine: Send + Sync {
    /// `None` : arrêtée.
    fn analyse(&self, lang: Lang, watch: Watch) -> Option<Result<Exam, Refusal>>;
    /// Ce qui est déjà de côté, sans rien analyser.
    fn aside(&self, lang: Lang) -> Result<Aside, Refusal>;
    /// Ce que sont devenus les fichiers de chaque mise de côté, et les problèmes vus.
    fn history(&self, lang: Lang) -> Result<(Value, Vec<Alert>), Refusal>;
    /// Les lignes d'un plan figé, programmes ouverts relus à l'instant.
    fn rows(&self, lang: Lang, plan: &CleaningPlan) -> Vec<Value>;
    /// Met de côté un plan que l'utilisateur vient d'approuver.
    fn clean(&self, lang: Lang, frozen: Frozen, progress: Progress) -> Result<Report, Refusal>;
    /// Remet en place les fichiers d'une mise de côté. Ajoute à `found` les problèmes vus,
    /// même en cas de refus.
    fn restore(
        &self,
        lang: Lang,
        execution: &str,
        found: &mut Vec<Alert>,
        progress: Progress,
    ) -> Result<Report, Refusal>;
    /// Fige ce qu'une mise de côté contient, sous le verrou. Rien n'est détruit. Ajoute à
    /// `found` les problèmes vus, même en cas de refus.
    fn prepare_deletion(
        &self,
        lang: Lang,
        execution: &str,
        found: &mut Vec<Alert>,
    ) -> Result<Deletion, Refusal>;
    /// Le disque du dossier personnel. `null` : illisible, donc aucun chiffre.
    fn disk(&self, lang: Lang) -> Value;
}

/// Ce que l'analyse a trouvé et que la fenêtre montre.
pub struct Exam {
    /// Avant l'analyse.
    pub at: SystemTime,
    /// Le texte pour la page.
    pub view: Value,
    /// Les fichiers du plan, dans son ordre.
    pub planned: Vec<Finding>,
    /// Par règle proposée, ses fichiers.
    pub tallies: BTreeMap<String, Tally>,
    /// Ce qui est déjà de côté.
    pub aside: Aside,
    /// Pour le rapport de problème.
    pub facts: Vec<Line>,
    /// Le plan montré par l'écran de confirmation. Oublié avec l'examen.
    pub frozen: Option<Frozen>,
}

/// Un plan montré, en attente du bouton : `id` ne sert qu'une fois.
pub struct Frozen {
    pub id: u64,
    pub plan: CleaningPlan,
    pub scanned_at: SystemTime,
}

/// Aucun plan possible : pourquoi, et le détail.
pub struct Refusal {
    pub message: String,
    pub details: Vec<String>,
    /// Pour le rapport de problème : la raison, et ce qu'il y a à en dire.
    pub why: Why,
    /// Ce qui est de côté n'a pas pu être lu.
    pub unread: bool,
    pub facts: Vec<Line>,
}

/// Le vrai moteur, sur un environnement et un parcours donnés.
pub struct Desk<E, F>(pub E, pub F);

impl<E, F> Engine for Desk<E, F>
where
    E: Environment + Send + Sync,
    F: FileSystem + Send + Sync,
{
    fn analyse(&self, lang: Lang, watch: Watch) -> Option<Result<Exam, Refusal>> {
        let Self(env, fs) = self;
        let rules = match rules_for(env.platform()) {
            Ok(rules) => rules,
            // Un test interdit une règle intégrée invalide.
            Err(_) => {
                return Some(Err(Refusal::because(
                    lang,
                    Code::InvalidRule,
                    tr!(
                        lang,
                        "Une règle intégrée est invalide.",
                        "A built-in rule is invalid."
                    ),
                )));
            }
        };
        let at = env.now();
        let report = scan_while(&rules, env, fs, &mut |rule, seen| {
            watch(
                words(lang, &rule.id).map_or(&rule.id.0, |words| words.name),
                seen,
            )
        })?;
        Some(self.examine(lang, &rules, &report, at))
    }

    fn aside(&self, lang: Lang) -> Result<Aside, Refusal> {
        let env = &self.0;
        let Some(dir) = self.existing_quarantine(lang)? else {
            return Ok(Aside::empty());
        };
        let listing =
            list(env, &FsQuarantine).map_err(|error| Refusal::unavailable(lang, &error))?;
        let rules = rules_for(env.platform()).unwrap_or_default();
        Ok(Aside::new(lang, &listing, &dir, &FsQuarantine, &rules, env))
    }

    fn history(&self, lang: Lang) -> Result<(Value, Vec<Alert>), Refusal> {
        let (listing, pasts) = match self.existing_quarantine(lang)? {
            None => Default::default(),
            Some(_) => history(&self.0, &FsQuarantine)
                .map_err(|error| Refusal::unavailable(lang, &error))?,
        };
        let view = past::view(lang, &listing, &pasts, &FsQuarantine);
        Ok((view, self.alerts(&listing.reconciled)))
    }

    fn rows(&self, lang: Lang, plan: &CleaningPlan) -> Vec<Value> {
        let env = &self.0;
        let tallies = tallied(plan.entries());
        let rules = rules_for(env.platform()).unwrap_or_default();
        let running = tools_in_use(
            rules.iter().filter(|rule| tallies.contains_key(&rule.id.0)),
            env,
        );
        let row = |rule: &Rule| {
            let profiles = profiles(rule, plan.entries(), env);
            Some(offered(
                lang,
                rule,
                tallies.get(&rule.id.0)?,
                &running,
                profiles,
            ))
        };
        rules.iter().filter_map(row).collect()
    }

    fn clean(&self, lang: Lang, frozen: Frozen, progress: Progress) -> Result<Report, Refusal> {
        let env = &self.0;
        let rules = rules_for(env.platform()).map_err(|_| {
            Refusal::because(
                lang,
                Code::InvalidRule,
                tr!(
                    lang,
                    "Une règle intégrée est invalide.",
                    "A built-in rule is invalid."
                ),
            )
        })?;
        let shown = frozen.plan.entries().to_vec();
        let done = clean(
            frozen.plan.approve(),
            &rules,
            env,
            &FsQuarantine,
            frozen.scanned_at,
            progress,
        )
        .map_err(|error| Refusal::unavailable(lang, &error))?;
        let mut moved = Tally::default();
        let mut others = Vec::new();
        // Un résultat par fichier du plan, dans le même ordre.
        for (finding, (_, result)) in shown.iter().zip(&done.report.items) {
            let (aside, note) = report::set_aside(lang, result, &finding.rule_id);
            if aside {
                add(&mut moved, finding);
            }
            others.extend(note.map(|note| Noted {
                path: finding.path.clone(),
                size: Some(finding.identity.size),
                note,
                why: result.into(),
                problem: !aside,
            }));
        }
        let verb = Verb {
            act: Act::SetAside,
            one: lang.pick(["mis de côté", "set aside"]),
            many: lang.pick(["mis de côté", "set aside"]),
            incomplete: lang.pick(["Mise de côté incomplète", "Not everything was set aside"]),
        };
        Ok(Report::new(
            lang,
            &verb,
            moved.count,
            Some(size_text(lang, moved.space, moved.at_least)),
            others,
            done.report.stopped.as_ref(),
            self.alerts(&done.reconciled),
        ))
    }

    fn restore(
        &self,
        lang: Lang,
        execution: &str,
        found: &mut Vec<Alert>,
        progress: Progress,
    ) -> Result<Report, Refusal> {
        // Lue d'abord : un refus ne dirait rien des problèmes que la réconciliation vient
        // de voir, et elle ne les signale qu'une fois.
        found.extend(self.aside(lang)?.alerts);
        let done = restore(execution, None, &self.0, &FsQuarantine, progress)
            .map_err(|refused| Refusal::refused(lang, &refused))?;
        let mut count = 0;
        let mut others = Vec::new();
        for item in &done.items {
            let (back, note) =
                report::put_back(lang, &item.result, &item.rule_id, &item.in_quarantine);
            count += usize::from(back);
            others.extend(note.map(|note| Noted {
                path: item.origin.clone(),
                size: None,
                note,
                why: (&item.result).into(),
                problem: !back,
            }));
        }
        let verb = Verb {
            act: Act::PutBack,
            one: lang.pick(["remis en place", "put back"]),
            many: lang.pick(["remis en place", "put back"]),
            incomplete: lang.pick(["Remise en place incomplète", "Not everything was put back"]),
        };
        Ok(Report::new(
            lang,
            &verb,
            count,
            None,
            others,
            done.stopped.as_ref(),
            self.alerts(&done.reconciled),
        )
        .unrecorded(lang, done.unrecorded.as_ref()))
    }

    fn prepare_deletion(
        &self,
        lang: Lang,
        execution: &str,
        found: &mut Vec<Alert>,
    ) -> Result<Deletion, Refusal> {
        found.extend(self.aside(lang)?.alerts); // comme `restore`
        let prepared = prepare_purge(execution, None, &self.0, &FsQuarantine)
            .map_err(|refused| Refusal::refused(lang, &refused))?;
        found.extend(self.alerts(&prepared.reconciled));
        Deletion::new(lang, prepared, FsQuarantine)
    }

    fn disk(&self, lang: Lang) -> Value {
        let Ok(home) = self.0.home_dir() else {
            return Value::Null;
        };
        match disk_space(&home) {
            Ok(space) if space.total > 0 => json!({
                "name": disk_name(lang, &home),
                "free": screen_size(lang, space.free),
                "total": screen_size(lang, space.total),
                "used": 1.0 - space.free as f64 / space.total as f64,
            }),
            _ => Value::Null,
        }
    }
}

/// « Disque C: », ou « Disque » là où il n'a pas de lettre.
fn disk_name(lang: Lang, path: &Path) -> String {
    use std::path::{Component, Prefix::*};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Disk(letter) | VerbatimDisk(letter) => {
                tr!(lang, "Disque {}:", "Disk {}:", char::from(letter))
            }
            _ => tr!(lang, "Disque", "Disk"),
        },
        _ => tr!(lang, "Disque", "Disk"),
    }
}

impl<E: Environment + Send + Sync, F: FileSystem + Send + Sync> Desk<E, F> {
    /// `None` : absente. La lire la créerait : rien n'est créé à la première ouverture.
    fn existing_quarantine(&self, lang: Lang) -> Result<Option<PathBuf>, Refusal> {
        let dir = self.0.quarantine_dir().map_err(|refused| {
            Refusal::unavailable(lang, &QuarantineUnavailable::Refused(refused))
        })?;
        let absent = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
        Ok((!dir.symlink_metadata().is_err_and(absent)).then_some(dir))
    }

    fn alerts(&self, reconciled: &[Reconciled]) -> Vec<Alert> {
        let dir = self.0.quarantine_dir().unwrap_or_default();
        alerts(reconciled, &dir)
    }

    fn examine(
        &self,
        lang: Lang,
        rules: &[Rule],
        report: &ScanReport,
        at: SystemTime,
    ) -> Result<Exam, Refusal> {
        let env = &self.0;
        if report.has_refused_root() {
            let mut refusal = Refusal::because(
                lang,
                Code::WrongFolder,
                tr!(
                    lang,
                    "Un dossier à analyser n'est pas celui attendu.",
                    "A folder to scan is not the expected one."
                ),
            );
            refusal.details = details(lang, &report.issues);
            refusal.facts = unchecked(&report.issues);
            return Err(refusal);
        }
        let volume = quarantine_volume(env, &FsQuarantine)
            .map_err(|error| Refusal::unavailable(lang, &error))?;
        let prepared = prepare(report, volume).map_err(|_| {
            Refusal::because(
                lang,
                Code::WrongFolder,
                tr!(
                    lang,
                    "Un dossier à analyser n'est pas celui attendu.",
                    "A folder to scan is not the expected one."
                ),
            )
        })?;
        // Les chiffres montrés sont ceux du plan, pas ceux de l'analyse.
        let planned = match &prepared.plan {
            Ok(plan) => plan.entries().to_vec(),
            Err(refused) if refused.reasons == [PlanRefusal::Empty] => Vec::new(),
            Err(_) => {
                return Err(Refusal::because(
                    lang,
                    Code::UnsafePlan,
                    tr!(
                        lang,
                        "Un fichier trouvé ne peut pas être mis de côté sans risque.",
                        "A file that was found cannot be set aside safely."
                    ),
                ));
            }
        };
        let tallies = tallied(&planned);
        let shown = rules.iter().filter(|rule| tallies.contains_key(&rule.id.0));
        let running = tools_in_use(shown, env);
        let rows: Vec<Value> = rules
            .iter()
            .filter_map(|rule| {
                // Tout ce qui est laissé se dit, chaque phrase une fois.
                let mut left: Vec<String> = Vec::new();
                for skipped in report.skipped.iter().filter(|s| s.rule_id == rule.id) {
                    left.extend(
                        left_text(lang, rule, &skipped.reason).filter(|t| !left.contains(t)),
                    );
                }
                let Some(tally) = tallies.get(&rule.id.0) else {
                    return left_alone(lang, rule, &left);
                };
                let mut row = offered(lang, rule, tally, &running, profiles(rule, &planned, env));
                // Un profil laissé ne cache pas les autres.
                if !left.is_empty() {
                    left.splice(0..0, row["alert"].as_str().map(String::from));
                    row["alert"] = left.join(" ").into();
                }
                Some(row)
            })
            .collect();
        let view = json!({
            "state": "exam",
            "rows": rows,
            "otherDisk": match prepared.other_volume.len() {
                0 => Value::Null,
                n => tr!(lang, "{} sur un autre disque : pas proposés.", "{} on another disk: not offered.", screen_files(lang, n)).into(),
            },
            "issues": issues(lang, &report.issues),
        });
        let facts = facts(rules, report, &tallies, prepared.other_volume.len());
        // En dernier : un refus après elle perdrait les problèmes qu'elle a vus.
        let aside = match self.aside(lang) {
            Ok(aside) => aside,
            Err(mut refusal) => {
                refusal.facts = facts;
                return Err(refusal);
            }
        };
        Ok(Exam {
            at,
            view,
            planned,
            facts,
            tallies,
            aside,
            frozen: None,
        })
    }
}

/// L'analyse, pour le rapport de problème. Comme à l'écran, un outil absent ne se dit pas.
fn facts(
    rules: &[Rule],
    report: &ScanReport,
    tallies: &BTreeMap<String, Tally>,
    other_disk: usize,
) -> Vec<Line> {
    let mut facts = Vec::new();
    for rule in rules {
        facts.extend(tallies.get(&rule.id.0).map(|tally| Line::Found {
            tool: (&rule.id).into(),
            count: tally.count,
            bytes: tally.space,
            at_least: tally.at_least,
        }));
        let skipped = report.skipped.iter().filter(|one| one.rule_id == rule.id);
        let left: BTreeSet<Why> = skipped
            .filter(|one| one.reason != SkipReason::Absent)
            .map(|one| (&one.reason).into())
            .collect();
        facts.extend(
            left.into_iter()
                .map(|why| Line::Left((&rule.id).into(), why)),
        );
    }
    if other_disk > 0 {
        facts.push(Line::OtherDisk(other_disk));
    }
    facts.extend(unchecked(&report.issues));
    facts
}

fn unchecked(issues: &[ScanIssue]) -> Vec<Line> {
    problem::unchecked(issues.iter().map(|issue| &issue.kind))
}

fn tallied(findings: &[Finding]) -> BTreeMap<String, Tally> {
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    for finding in findings {
        add(
            tallies.entry(finding.rule_id.0.clone()).or_default(),
            finding,
        );
    }
    tallies
}

pub fn add(tally: &mut Tally, finding: &Finding) {
    tally.add(finding.identity.size, finding.link_count, finding.allocated);
}

impl Refusal {
    /// Le message et sa cause, à la suite.
    pub fn text(&self) -> String {
        let details = self.details.iter().map(String::as_str);
        let all: Vec<&str> = std::iter::once(&*self.message).chain(details).collect();
        all.join(" ")
    }

    pub fn view(&self) -> Value {
        json!({ "state": "refused", "message": self.message, "details": self.details })
    }

    pub fn because(lang: Lang, why: impl Into<Why>, message: String) -> Self {
        Self {
            message: tr!(
                lang,
                "{message} Aucun fichier n'a été touché.",
                "{message} No file was touched."
            ),
            details: Vec::new(),
            why: why.into(),
            unread: false,
            facts: Vec::new(),
        }
    }

    pub fn unavailable(lang: Lang, error: &QuarantineUnavailable) -> Self {
        if *error == QuarantineUnavailable::Locked {
            let mut refusal = Self::because(
                lang,
                Code::InUse,
                tr!(
                    lang,
                    "Une autre fenêtre ou une commande zaki utilise les fichiers mis de côté.",
                    "Another window or a zaki command is using the files set aside."
                ),
            );
            refusal.unread = true;
            refusal.details.push(tr!(
                lang,
                "Fermez l'autre fenêtre ou attendez la fin de la commande, puis réessayez.",
                "Close the other window or wait for the command to finish, then try again."
            ));
            return refusal;
        }
        let mut refusal = Self::because(
            lang,
            error,
            tr!(
                lang,
                "Le dossier des fichiers mis de côté ne peut pas être utilisé.",
                "The folder of the files set aside cannot be used."
            ),
        );
        refusal.unread = true;
        refusal.details.push(unavailable(lang, error));
        refusal
    }

    pub fn refused(lang: Lang, refused: &ExecutionRefused) -> Self {
        match refused {
            ExecutionRefused::Unavailable(error) => Self::unavailable(lang, error),
            ExecutionRefused::Unreadable(_) => Self::because(
                lang,
                refused,
                tr!(
                    lang,
                    "La liste de cette mise de côté est illisible.",
                    "The list of this set-aside cannot be read."
                ),
            ),
            ExecutionRefused::NotReconciled => Self::because(
                lang,
                refused,
                tr!(
                    lang,
                    "Le journal de cette mise de côté n'a pas pu être remis en ordre : elle est laissée telle quelle.",
                    "The journal of this set-aside could not be put in order: it is left as it is."
                ),
            ),
            // L'interface remet toujours une mise de côté entière.
            ExecutionRefused::PartialCache(_) => Self::because(
                lang,
                refused,
                tr!(
                    lang,
                    "Un cache de navigateur ne peut être remis en place qu'en entier.",
                    "A browser cache can only be put back whole."
                ),
            ),
            ExecutionRefused::UnknownExecution(_)
            | ExecutionRefused::UnknownElements(_)
            | ExecutionRefused::UnknownRule(_)
            | ExecutionRefused::ReversedRange(..) => Self::because(
                lang,
                refused,
                tr!(
                    lang,
                    "Ces fichiers ne sont plus parmi ceux mis de côté.",
                    "These files are no longer among those set aside."
                ),
            ),
        }
    }
}

/// Combien de profils d'un navigateur ont des fichiers dans `findings` ; 0 pour une autre règle.
fn profiles(rule: &Rule, findings: &[Finding], env: &impl Environment) -> usize {
    if !rule.root.is_browser() {
        return 0;
    }
    let mut names = BTreeSet::new();
    let mut last: Option<PathBuf> = None;
    for finding in findings.iter().filter(|finding| finding.rule_id == rule.id) {
        // Les fichiers d'un dossier se suivent : chacun n'est cherché qu'une fois.
        if last
            .as_ref()
            .is_some_and(|last| finding.path.starts_with(last))
        {
            continue;
        }
        last = env.cache_folder(rule.root, &finding.path).map(|f| f.path);
        // Opera range un même profil à deux endroits : le nom compte, pas le chemin.
        let profile = last
            .as_ref()
            .and_then(|folder| folder.parent()?.file_name());
        names.extend(profile.map(|name| name.to_ascii_lowercase()));
    }
    names.len()
}

/// Une ligne à cocher. `profiles` : voir la fonction du même nom.
fn offered(lang: Lang, rule: &Rule, tally: &Tally, running: &ToolsInUse, profiles: usize) -> Value {
    let words = words_of(lang, rule);
    let alert = running.get(&rule.id).map(|tools| {
        let tool = words.tool;
        if rule.root.is_browser() {
            return match tools {
                Some(_) => tr!(lang, "{tool} est ouvert, peut-être sans fenêtre visible : son cache sera laissé. Quittez-le avant de continuer.", "{tool} is open, perhaps with no visible window: its cache will be left. Close it completely before continuing."),
                None => {
                    tr!(lang, "Impossible de savoir si {tool} est ouvert : son cache sera laissé.", "Cannot tell whether {tool} is open: its cache will be left.")
                }
            };
        }
        let open = match tools {
            Some(_) => tr!(lang, "{tool} est peut-être ouvert", "{tool} may be open"),
            None => tr!(lang, "Impossible de savoir si {tool} est ouvert", "Cannot tell whether {tool} is open"),
        };
        tr!(lang, "{open} : mieux vaut le fermer avant de continuer.", "{open}: it is better to close it before continuing.")
    });
    let phrase = match profiles {
        0 | 1 => words.phrase.to_owned(),
        n => tr!(
            lang,
            "{n}\u{a0}profils. {}",
            "{n}\u{a0}profiles. {}",
            words.phrase
        ),
    };
    json!({
        "rule": rule.id.0,
        "name": words.name,
        "phrase": phrase,
        "browser": rule.root.is_browser(),
        "alert": alert,
        "size": screen_size(lang, tally.space),
        "atLeast": tally.at_least,
        "available": true,
        // Décochée d'avance : à prendre par un choix, jamais par oubli.
        "optional": rule.risk != RiskLevel::Low,
    })
}

/// Une ligne qui ne se coche pas. Un outil absent n'en a pas.
fn left_alone(lang: Lang, rule: &Rule, left: &[String]) -> Option<Value> {
    if left.is_empty() {
        return None;
    }
    let (name, alert) = (words_of(lang, rule).name, left.join(" "));
    Some(json!({ "rule": rule.id.0, "name": name, "alert": alert, "available": false }))
}

/// Ce qui est laissé, et quoi faire. `None` : un dossier absent ne se dit pas.
fn left_text(lang: Lang, rule: &Rule, reason: &SkipReason) -> Option<String> {
    Some(match reason {
        SkipReason::Absent => return None,
        SkipReason::Browser(BrowserSkip::BrowserOpen) => tr!(
            lang,
            "{} est ouvert, peut-être sans fenêtre visible. Quittez-le, en confirmant s'il vous le demande, puis cliquez sur « Analyser à nouveau ».",
            "{} is open, perhaps with no visible window. Close it completely, confirming if it asks you to, then click “Scan again”.",
            words_of(lang, rule).tool
        ),
        SkipReason::Moved { variable } => {
            tr!(
                lang,
                "Rangé ailleurs par le réglage {variable} : laissé tel quel.",
                "Stored elsewhere by the {variable} setting: left as it is."
            )
        }
        // Un navigateur a plusieurs dossiers : la phrase ne vaut que pour l'un d'eux.
        SkipReason::NotAFolder if rule.root.is_browser() => {
            tr!(
                lang,
                "Un de ses dossiers est un lien ou un fichier : laissé tel quel.",
                "One of its folders is a link or a file: left as it is."
            )
        }
        SkipReason::Unreadable(error) if rule.root.is_browser() => {
            let error = detail(lang, error);
            tr!(
                lang,
                "Un de ses dossiers est illisible, laissé tel quel : {error}.",
                "One of its folders cannot be read, left as it is: {error}."
            )
        }
        // Un seul de ses dossiers de cache, lui aussi.
        SkipReason::Browser(BrowserSkip::IndexMissing) => {
            tr!(
                lang,
                "L'index d'un de ses dossiers de cache est absent ou illisible : dossier laissé tel quel.",
                "The index of one of its cache folders is missing or cannot be read: folder left as it is."
            )
        }
        SkipReason::NotAFolder => {
            tr!(
                lang,
                "Son dossier est un lien ou un fichier : laissé tel quel.",
                "Its folder is a link or a file: left as it is."
            )
        }
        SkipReason::Unreadable(error) => {
            tr!(
                lang,
                "Dossier illisible, laissé tel quel : {}",
                "Folder cannot be read, left as it is: {}",
                detail(lang, error)
            )
        }
        SkipReason::Browser(
            reason @ (BrowserSkip::ProfilesElsewhere(_) | BrowserSkip::ProfilesUnlisted(_)),
        ) => format!("{}.", browser_reason(lang, reason)),
        SkipReason::Browser(reason) => tr!(
            lang,
            "Laissé tel quel : {}.",
            "Left as it is: {}.",
            browser_reason(lang, reason)
        ),
    })
}

fn words_of(lang: Lang, rule: &Rule) -> Words {
    // Un test interdit une règle intégrée sans texte.
    words(lang, &rule.id).unwrap_or(Words {
        name: lang.pick(["Autres fichiers", "Other files"]),
        tool: lang.pick(["un programme", "a program"]),
        phrase: "",
    })
}

fn issues(lang: Lang, issues: &[ScanIssue]) -> Value {
    let summary = match issues.len() {
        0 => return Value::Null,
        1 => tr!(
            lang,
            "1 élément n'a pas pu être vérifié : il n'est pas proposé.",
            "1 item could not be checked: it is not offered."
        ),
        n => tr!(
            lang,
            "{n} éléments n'ont pas pu être vérifiés : ils ne sont pas proposés.",
            "{n} items could not be checked: they are not offered."
        ),
    };
    json!({
        "summary": summary,
        "details": details(lang, issues),
        "more": issues.len().saturating_sub(DETAILS),
    })
}

fn details(lang: Lang, issues: &[ScanIssue]) -> Vec<String> {
    issues
        .iter()
        .take(DETAILS)
        .map(|issue| issue_text(lang, issue))
        .collect()
}

fn issue_text(lang: Lang, issue: &ScanIssue) -> String {
    let label = match &issue.kind {
        IssueKind::Vanished => tr!(lang, "disparu pendant l'analyse", "gone during the scan"),
        kind => issue_label(lang, kind),
    };
    match issue.path.as_deref() {
        Some(path) => tr!(lang, "{} : {label}", "{}: {label}", display_path(path)),
        None => label,
    }
}
