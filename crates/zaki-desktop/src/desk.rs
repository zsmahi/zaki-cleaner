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
    QuarantineUnavailable, Reconciled, ScanIssue, ScanReport, SkipReason, ToolsInUse, clean, list,
    prepare, prepare_purge, quarantine_volume, restore, rules_for, scan_while, tools_in_use,
};
use zaki_domain::{CleaningPlan, Finding, PlanRefusal, Rule};
use zaki_infra::{FsQuarantine, disk_space};

use crate::aside::{Aside, alerts};
use crate::deletion::Deletion;
use crate::files::{DETAILS, screen_files, size_text};
use crate::report::{self, Noted, Report, Verb};
use crate::words::{Words, words};

/// Appelé avec le nom de la règle et le nombre de fichiers vus ; `Break` arrête.
pub type Watch<'a> = &'a mut dyn FnMut(&str, usize) -> ControlFlow<()>;

/// Le moteur, vu de la fenêtre.
pub trait Engine: Send + Sync {
    /// `None` : arrêtée.
    fn analyse(&self, watch: Watch) -> Option<Result<Exam, Refusal>>;
    /// Ce qui est déjà de côté, sans rien analyser.
    fn aside(&self) -> Result<Aside, Refusal>;
    /// Les lignes d'un plan figé, programmes ouverts relus à l'instant.
    fn rows(&self, plan: &CleaningPlan) -> Vec<Value>;
    /// Met de côté un plan que l'utilisateur vient d'approuver.
    fn clean(&self, frozen: Frozen, progress: Progress) -> Result<Report, Refusal>;
    /// Remet en place les fichiers d'une mise de côté. Ajoute à `found` les problèmes vus,
    /// même en cas de refus.
    fn restore(
        &self,
        execution: &str,
        found: &mut Vec<String>,
        progress: Progress,
    ) -> Result<Report, Refusal>;
    /// Fige ce qu'une mise de côté contient, sous le verrou. Rien n'est détruit. Ajoute à
    /// `found` les problèmes vus, même en cas de refus.
    fn prepare_deletion(
        &self,
        execution: &str,
        found: &mut Vec<String>,
    ) -> Result<Deletion, Refusal>;
    /// Le disque du dossier personnel. `null` : illisible, donc aucun chiffre.
    fn disk(&self) -> Value;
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
}

/// Le vrai moteur , sur un environnement et un parcours donnés.
pub struct Desk<E, F>(pub E, pub F);

impl<E, F> Engine for Desk<E, F>
where
    E: Environment + Send + Sync,
    F: FileSystem + Send + Sync,
{
    fn analyse(&self, watch: Watch) -> Option<Result<Exam, Refusal>> {
        let Self(env, fs) = self;
        let rules = match rules_for(env.platform()) {
            Ok(rules) => rules,
            // Un test interdit une règle intégrée invalide.
            Err(_) => return Some(Err(Refusal::because("Une règle intégrée est invalide."))),
        };
        let at = env.now();
        let report = scan_while(&rules, env, fs, &mut |rule, seen| {
            watch(words(&rule.id).map_or(&rule.id.0, |words| words.name), seen)
        })?;
        Some(self.examine(&rules, &report, at))
    }

    fn aside(&self) -> Result<Aside, Refusal> {
        let env = &self.0;
        let dir = env
            .quarantine_dir()
            .map_err(|refused| Refusal::from(&QuarantineUnavailable::Refused(refused)))?;
        // Absente, la lire la créerait : rien n'est créé à la première ouverture.
        let absent = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
        if dir.symlink_metadata().is_err_and(absent) {
            return Ok(Aside::default());
        }
        let listing = list(env, &FsQuarantine).map_err(|error| Refusal::from(&error))?;
        let rules = rules_for(env.platform()).unwrap_or_default();
        Ok(Aside::new(&listing, &dir, &FsQuarantine, &rules, env))
    }

    fn rows(&self, plan: &CleaningPlan) -> Vec<Value> {
        let env = &self.0;
        let tallies = tallied(plan.entries());
        let rules = rules_for(env.platform()).unwrap_or_default();
        let running = tools_in_use(
            rules.iter().filter(|rule| tallies.contains_key(&rule.id.0)),
            env,
        );
        let row = |rule: &Rule| {
            let profiles = profiles(rule, plan.entries(), env);
            Some(offered(rule, tallies.get(&rule.id.0)?, &running, profiles))
        };
        rules.iter().filter_map(row).collect()
    }

    fn clean(&self, frozen: Frozen, progress: Progress) -> Result<Report, Refusal> {
        let env = &self.0;
        let rules = rules_for(env.platform())
            .map_err(|_| Refusal::because("Une règle intégrée est invalide."))?;
        let shown = frozen.plan.entries().to_vec();
        let done = clean(
            frozen.plan.approve(),
            &rules,
            env,
            &FsQuarantine,
            frozen.scanned_at,
            progress,
        )
        .map_err(|error| Refusal::from(&error))?;
        let mut moved = Tally::default();
        let mut others = Vec::new();
        // Un résultat par fichier du plan, dans le même ordre.
        for (finding, (_, result)) in shown.iter().zip(&done.report.items) {
            let (aside, note) = report::set_aside(result, &finding.rule_id);
            if aside {
                add(&mut moved, finding);
            }
            others.extend(note.map(|note| Noted {
                path: finding.path.clone(),
                size: Some(finding.identity.size),
                note,
                problem: !aside,
            }));
        }
        let verb = Verb {
            one: "mis de côté",
            many: "mis de côté",
            incomplete: "Mise de côté incomplète",
        };
        Ok(Report::new(
            &verb,
            moved.count,
            Some(size_text(moved.space, moved.at_least)),
            others,
            done.report.stopped.as_ref(),
            self.alerts(&done.reconciled),
        ))
    }

    fn restore(
        &self,
        execution: &str,
        found: &mut Vec<String>,
        progress: Progress,
    ) -> Result<Report, Refusal> {
        // Lue d'abord : un refus ne dirait rien des problèmes que la réconciliation vient
        // de voir, et elle ne les signale qu'une fois.
        found.extend(self.aside()?.alerts);
        let done = restore(execution, None, &self.0, &FsQuarantine, progress)
            .map_err(|refused| Refusal::from(&refused))?;
        let mut count = 0;
        let mut others = Vec::new();
        for item in &done.items {
            let (back, note) = report::put_back(&item.result, &item.rule_id, &item.in_quarantine);
            count += usize::from(back);
            others.extend(note.map(|note| Noted {
                path: item.origin.clone(),
                size: None,
                note,
                problem: !back,
            }));
        }
        let verb = Verb {
            one: "remis en place",
            many: "remis en place",
            incomplete: "Remise en place incomplète",
        };
        Ok(Report::new(
            &verb,
            count,
            None,
            others,
            done.stopped.as_ref(),
            self.alerts(&done.reconciled),
        ))
    }

    fn prepare_deletion(
        &self,
        execution: &str,
        found: &mut Vec<String>,
    ) -> Result<Deletion, Refusal> {
        found.extend(self.aside()?.alerts); // comme `restore`
        let prepared = prepare_purge(execution, None, &self.0, &FsQuarantine)
            .map_err(|refused| Refusal::from(&refused))?;
        found.extend(self.alerts(&prepared.reconciled));
        Deletion::new(prepared, FsQuarantine)
    }

    fn disk(&self) -> Value {
        let Ok(home) = self.0.home_dir() else {
            return Value::Null;
        };
        match disk_space(&home) {
            Ok(space) if space.total > 0 => json!({
                "name": disk_name(&home),
                "free": screen_size(Lang::Fr, space.free),
                "total": screen_size(Lang::Fr, space.total),
                "used": 1.0 - space.free as f64 / space.total as f64,
            }),
            _ => Value::Null,
        }
    }
}

/// « Disque C: », ou « Disque » là où il n'a pas de lettre.
fn disk_name(path: &Path) -> String {
    use std::path::{Component, Prefix::*};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Disk(letter) | VerbatimDisk(letter) => format!("Disque {}:", char::from(letter)),
            _ => "Disque".to_owned(),
        },
        _ => "Disque".to_owned(),
    }
}

impl<E: Environment + Send + Sync, F: FileSystem + Send + Sync> Desk<E, F> {
    fn alerts(&self, reconciled: &[Reconciled]) -> Vec<String> {
        let dir = self.0.quarantine_dir().unwrap_or_default();
        alerts(reconciled, &dir)
    }

    fn examine(
        &self,
        rules: &[Rule],
        report: &ScanReport,
        at: SystemTime,
    ) -> Result<Exam, Refusal> {
        let env = &self.0;
        if report.has_refused_root() {
            let mut refusal = Refusal::because("Un dossier à analyser n'est pas celui attendu.");
            refusal.details = details(&report.issues);
            return Err(refusal);
        }
        let volume =
            quarantine_volume(env, &FsQuarantine).map_err(|error| Refusal::from(&error))?;
        let prepared = prepare(report, volume)
            .map_err(|_| Refusal::because("Un dossier à analyser n'est pas celui attendu."))?;
        // Les chiffres montrés sont ceux du plan, pas ceux de l'analyse.
        let planned = match &prepared.plan {
            Ok(plan) => plan.entries().to_vec(),
            Err(refused) if refused.reasons == [PlanRefusal::Empty] => Vec::new(),
            Err(_) => {
                return Err(Refusal::because(
                    "Un fichier trouvé ne peut pas être mis de côté sans risque.",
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
                    left.extend(left_text(rule, &skipped.reason).filter(|t| !left.contains(t)));
                }
                let Some(tally) = tallies.get(&rule.id.0) else {
                    return left_alone(rule, &left);
                };
                let mut row = offered(rule, tally, &running, profiles(rule, &planned, env));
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
                n => format!("{} sur un autre disque : pas proposés.", screen_files(n)).into(),
            },
            "issues": issues(&report.issues),
        });
        Ok(Exam {
            at,
            view,
            planned,
            tallies,
            // En dernier : un refus après elle perdrait les problèmes qu'elle a vus.
            aside: self.aside()?,
            frozen: None,
        })
    }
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

    pub fn because(message: &str) -> Self {
        Self {
            message: format!("{message} Aucun fichier n'a été touché."),
            details: Vec::new(),
        }
    }
}

impl From<&QuarantineUnavailable> for Refusal {
    fn from(error: &QuarantineUnavailable) -> Self {
        if *error == QuarantineUnavailable::Locked {
            let mut refusal = Self::because(
                "Une autre fenêtre ou une commande zaki utilise les fichiers mis de côté.",
            );
            let what = "Fermez l'autre fenêtre ou attendez la fin de la commande, puis réessayez.";
            refusal.details.push(what.to_owned());
            return refusal;
        }
        let mut refusal =
            Self::because("Le dossier des fichiers mis de côté ne peut pas être utilisé.");
        refusal.details.push(unavailable(Lang::Fr, error));
        refusal
    }
}

impl From<&ExecutionRefused> for Refusal {
    fn from(refused: &ExecutionRefused) -> Self {
        match refused {
            ExecutionRefused::Unavailable(error) => Self::from(error),
            ExecutionRefused::Unreadable(_) => {
                Self::because("La liste de cette mise de côté est illisible.")
            }
            ExecutionRefused::NotReconciled => Self::because(
                "Le journal de cette mise de côté n'a pas pu être remis en ordre : elle est laissée telle quelle.",
            ),
            // L'interface remet toujours une mise de côté entière.
            ExecutionRefused::PartialCache(_) => {
                Self::because("Un cache de navigateur ne peut être remis en place qu'en entier.")
            }
            ExecutionRefused::UnknownExecution(_)
            | ExecutionRefused::UnknownElements(_)
            | ExecutionRefused::UnknownRule(_)
            | ExecutionRefused::ReversedRange(..) => {
                Self::because("Ces fichiers ne sont plus parmi ceux mis de côté.")
            }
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
fn offered(rule: &Rule, tally: &Tally, running: &ToolsInUse, profiles: usize) -> Value {
    let words = words_of(rule);
    let alert = running.get(&rule.id).map(|tools| {
        let tool = words.tool;
        if rule.root.is_browser() {
            return match tools {
                Some(_) => format!(
                    "{tool} est ouvert, peut-être sans fenêtre visible : son cache sera laissé. \
                     Quittez-le avant de continuer."
                ),
                None => {
                    format!("Impossible de savoir si {tool} est ouvert : son cache sera laissé.")
                }
            };
        }
        let open = match tools {
            Some(_) => format!("{tool} est peut-être ouvert"),
            None => format!("Impossible de savoir si {tool} est ouvert"),
        };
        format!("{open} : mieux vaut le fermer avant de continuer.")
    });
    let phrase = match profiles {
        0 | 1 => words.phrase.to_owned(),
        n => format!("{n}\u{a0}profils. {}", words.phrase),
    };
    json!({
        "rule": rule.id.0,
        "name": words.name,
        "phrase": phrase,
        "browser": rule.root.is_browser(),
        "alert": alert,
        "size": screen_size(Lang::Fr, tally.space),
        "atLeast": tally.at_least,
        "available": true,
    })
}

/// Une ligne qui ne se coche pas. Un outil absent n'en a pas.
fn left_alone(rule: &Rule, left: &[String]) -> Option<Value> {
    if left.is_empty() {
        return None;
    }
    let (name, alert) = (words_of(rule).name, left.join(" "));
    Some(json!({ "rule": rule.id.0, "name": name, "alert": alert, "available": false }))
}

/// Ce qui est laissé, et quoi faire. `None` : un dossier absent ne se dit pas.
fn left_text(rule: &Rule, reason: &SkipReason) -> Option<String> {
    Some(match reason {
        SkipReason::Absent => return None,
        SkipReason::Browser(BrowserSkip::BrowserOpen) => format!(
            "{} est ouvert, peut-être sans fenêtre visible. Quittez-le, en confirmant s'il vous \
             le demande, puis cliquez sur « Analyser à nouveau ».",
            words_of(rule).tool
        ),
        SkipReason::Moved { variable } => {
            format!("Rangé ailleurs par le réglage {variable} : laissé tel quel.")
        }
        // Un navigateur a plusieurs dossiers : la phrase ne vaut que pour l'un d'eux.
        SkipReason::NotAFolder if rule.root.is_browser() => {
            "Un de ses dossiers est un lien ou un fichier : laissé tel quel.".to_owned()
        }
        SkipReason::Unreadable(error) if rule.root.is_browser() => {
            let error = detail(Lang::Fr, error);
            format!("Un de ses dossiers est illisible, laissé tel quel : {error}.")
        }
        // Un seul de ses dossiers de cache, lui aussi.
        SkipReason::Browser(BrowserSkip::IndexMissing) => {
            "L'index d'un de ses dossiers de cache est absent ou illisible : dossier laissé tel quel.".to_owned()
        }
        SkipReason::NotAFolder => {
            "Son dossier est un lien ou un fichier : laissé tel quel.".to_owned()
        }
        SkipReason::Unreadable(error) => {
            format!("Dossier illisible, laissé tel quel : {}", detail(Lang::Fr, error))
        }
        SkipReason::Browser(
            reason @ (BrowserSkip::ProfilesElsewhere(_) | BrowserSkip::ProfilesUnlisted(_)),
        ) => format!("{}.", browser_reason(Lang::Fr, reason)),
        SkipReason::Browser(reason) => format!("Laissé tel quel : {}.", browser_reason(Lang::Fr, reason)),
    })
}

fn words_of(rule: &Rule) -> Words {
    // Un test interdit une règle intégrée sans texte.
    words(&rule.id).unwrap_or(Words {
        name: "Autres fichiers",
        tool: "un programme",
        phrase: "",
    })
}

fn issues(issues: &[ScanIssue]) -> Value {
    let summary = match issues.len() {
        0 => return Value::Null,
        1 => "1 élément n'a pas pu être vérifié : il n'est pas proposé.".to_owned(),
        n => format!("{n} éléments n'ont pas pu être vérifiés : ils ne sont pas proposés."),
    };
    json!({
        "summary": summary,
        "details": details(issues),
        "more": issues.len().saturating_sub(DETAILS),
    })
}

fn details(issues: &[ScanIssue]) -> Vec<String> {
    issues.iter().take(DETAILS).map(issue_text).collect()
}

fn issue_text(issue: &ScanIssue) -> String {
    let label = match &issue.kind {
        IssueKind::Vanished => "disparu pendant l'analyse".into(),
        kind => issue_label(Lang::Fr, kind),
    };
    match issue.path.as_deref() {
        Some(path) => format!("{} : {label}", display_path(path)),
        None => label,
    }
}
