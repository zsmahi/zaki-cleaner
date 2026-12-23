//! La session de la fenêtre : une analyse à la fois, suivie, arrêtable, gardée ici.
//! La page n'en reçoit que des textes et des nombres.

use std::collections::BTreeMap;
use std::io;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tauri::State;
use zaki_application::text::{
    self, Tally, display_path, issue_label, screen_size, unavailable, visible,
};
use zaki_application::{
    Environment, FileSystem, IssueKind, Listing, Processes, Progress, QuarantineUnavailable,
    Reconciled, ScanIssue, ScanReport, SkipReason, ToolsInUse, clean, list, prepare,
    quarantine_volume, rules_for, scan_while, tools_in_use,
};
use zaki_domain::{CleaningPlan, ElementStatus, Finding, PlanRefusal, Rule};
use zaki_infra::{FsQuarantine, disk_space};

use crate::files::{Shown, page};
use crate::report::{self, Noted, Report, Verb};
use crate::words::{Words, words};

/// Problèmes détaillés au plus ; les autres sont comptés.
pub const DETAILS: usize = 50;

/// Appelé avec le nom de la règle et le nombre de fichiers vus ; `Break` arrête.
pub type Watch<'a> = &'a mut dyn FnMut(&str, usize) -> ControlFlow<()>;

/// Le moteur, vu de la fenêtre.
pub trait Engine: Send + Sync {
    /// `None` : arrêtée.
    fn analyse(&self, watch: Watch) -> Option<Result<Exam, Refusal>>;
    /// Ce qui est déjà de côté, sans rien analyser.
    fn set_aside(&self) -> Result<SetAside, Refusal>;
    /// Les lignes d'un plan figé, programmes ouverts relus à l'instant.
    fn rows(&self, plan: &CleaningPlan) -> Vec<Value>;
    /// Met de côté un plan que l'utilisateur vient d'approuver.
    fn clean(&self, frozen: Frozen, progress: Progress) -> Result<Report, Refusal>;
    /// Le disque du dossier personnel. `null` : illisible, donc aucun chiffre.
    fn disk(&self) -> Value;
}

/// « Déjà mis de côté », et si un problème le touche.
#[derive(Default)]
pub struct SetAside {
    view: Value,
    attention: bool,
}

/// Ce que l'analyse a trouvé et que la fenêtre montre.
pub struct Exam {
    /// Avant l'analyse.
    at: SystemTime,
    /// Le texte pour la page.
    view: Value,
    /// Les fichiers du plan, dans son ordre.
    planned: Vec<Finding>,
    /// Par règle proposée, ses fichiers.
    tallies: BTreeMap<String, Tally>,
    /// Un problème touche des fichiers déjà mis de côté.
    attention: bool,
    /// Le plan montré par l'écran de confirmation. Oublié avec l'examen.
    frozen: Option<Frozen>,
}

/// Un plan montré, en attente du bouton : `id` ne sert qu'une fois.
pub struct Frozen {
    id: u64,
    plan: CleaningPlan,
    scanned_at: SystemTime,
}

/// Aucun plan possible : pourquoi, et le détail.
pub struct Refusal {
    message: String,
    details: Vec<String>,
}

/// Le vrai moteur , sur un environnement et un parcours donnés.
pub struct Desk<E, F>(pub E, pub F);

impl<E, F> Engine for Desk<E, F>
where
    E: Environment + Processes + Send + Sync,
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

    fn set_aside(&self) -> Result<SetAside, Refusal> {
        let env = &self.0;
        let dir = env
            .quarantine_dir()
            .map_err(|refused| Refusal::from(&QuarantineUnavailable::Refused(refused)))?;
        // Absente, la lire la créerait : rien n'est créé à la première ouverture.
        let absent = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
        if dir.symlink_metadata().is_err_and(absent) {
            return Ok(SetAside::default());
        }
        let listing = list(env, &FsQuarantine).map_err(|error| Refusal::from(&error))?;
        Ok(SetAside {
            view: aside(&listing),
            attention: listing.has_failure(),
        })
    }

    fn rows(&self, plan: &CleaningPlan) -> Vec<Value> {
        let env = &self.0;
        let tallies = tallied(plan.entries());
        let rules = rules_for(env.platform()).unwrap_or_default();
        let running = tools_in_use(
            rules.iter().filter(|rule| tallies.contains_key(&rule.id.0)),
            env,
        );
        let row = |rule: &Rule| Some(offered(rule, tallies.get(&rule.id.0)?, &running));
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
            let (aside, note) = report::set_aside(result);
            if aside {
                add(&mut moved, finding);
            }
            others.extend(note.map(|note| Noted {
                path: finding.path.clone(),
                size: finding.identity.size,
                note,
                problem: !aside,
            }));
        }
        let verb = Verb {
            done: "mis de côté",
            incomplete: "Mise de côté incomplète",
        };
        Ok(Report::new(
            &verb,
            moved.count,
            Some(at_least(&moved)),
            others,
            done.report.stopped.as_deref(),
            done.reconciled.iter().any(Reconciled::needs_attention),
        ))
    }

    fn disk(&self) -> Value {
        let Ok(home) = self.0.home_dir() else {
            return Value::Null;
        };
        match disk_space(&home) {
            Ok(space) if space.total > 0 => json!({
                "name": disk_name(&home),
                "free": screen_size(space.free),
                "total": screen_size(space.total),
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

impl<E: Environment + Processes, F> Desk<E, F> {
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
        let listing = list(env, &FsQuarantine).map_err(|error| Refusal::from(&error))?;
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
                let skipped = report.skipped.iter().find(|s| s.rule_id == rule.id);
                match (tallies.get(&rule.id.0), skipped) {
                    (Some(tally), _) => Some(offered(rule, tally, &running)),
                    (None, Some(skipped)) => left_alone(rule, &skipped.reason),
                    (None, None) => None,
                }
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
            "aside": aside(&listing),
        });
        Ok(Exam {
            at,
            view,
            planned,
            tallies,
            attention: listing.has_failure(),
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

fn add(tally: &mut Tally, finding: &Finding) {
    tally.add(finding.identity.size, finding.link_count, finding.allocated);
}

fn at_least(tally: &Tally) -> String {
    let size = screen_size(tally.space);
    if tally.at_least {
        format!("{size} au moins")
    } else {
        size
    }
}

impl Refusal {
    fn view(&self) -> Value {
        json!({ "state": "refused", "message": self.message, "details": self.details })
    }

    fn because(message: &str) -> Self {
        Self {
            message: format!("{message} Aucun fichier n'a été déplacé."),
            details: Vec::new(),
        }
    }
}

impl From<&QuarantineUnavailable> for Refusal {
    fn from(error: &QuarantineUnavailable) -> Self {
        if *error == QuarantineUnavailable::Locked {
            return Self::because(
                "Une autre fenêtre ou une commande zaki utilise les fichiers mis de côté.",
            );
        }
        let mut refusal =
            Self::because("Le dossier des fichiers mis de côté ne peut pas être utilisé.");
        refusal.details.push(unavailable(error));
        refusal
    }
}

/// Une ligne à cocher.
fn offered(rule: &Rule, tally: &Tally, running: &ToolsInUse) -> Value {
    let words = words_of(rule);
    let alert = running.get(&rule.id).map(|tools| {
        let tool = words.tool;
        let open = match tools {
            Some(_) => format!("{tool} est peut-être ouvert"),
            None => format!("Impossible de savoir si {tool} est ouvert"),
        };
        format!("{open} : mieux vaut le fermer avant de continuer.")
    });
    json!({
        "rule": rule.id.0,
        "name": words.name,
        "phrase": words.phrase,
        "alert": alert,
        "size": screen_size(tally.space),
        "atLeast": tally.at_least,
        "available": true,
    })
}

/// Une ligne qui ne se coche pas. Un outil absent n'en a pas.
fn left_alone(rule: &Rule, reason: &SkipReason) -> Option<Value> {
    let alert = match reason {
        SkipReason::Absent => return None,
        SkipReason::Moved { variable } => {
            format!("Rangé ailleurs par le réglage {variable} : laissé tel quel.")
        }
        SkipReason::NotAFolder => {
            "Son dossier est un lien ou un fichier : laissé tel quel.".to_owned()
        }
        SkipReason::Unreadable(error) => {
            format!("Dossier illisible, laissé tel quel : {}", visible(error))
        }
    };
    let words = words_of(rule);
    Some(json!({ "rule": rule.id.0, "name": words.name, "alert": alert, "available": false }))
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

/// « 1 394 fichiers », sans coupure de ligne.
pub fn screen_files(count: usize) -> String {
    text::files(count).replace(' ', "\u{a0}")
}

fn issue_text(issue: &ScanIssue) -> String {
    let label = match &issue.kind {
        IssueKind::Vanished => "disparu pendant l'analyse".into(),
        kind => issue_label(kind),
    };
    match issue.path.as_deref() {
        Some(path) => format!("{} : {label}", display_path(path)),
        None => label,
    }
}

/// « Déjà mis de côté » : sa place et sa date la plus ancienne. `null` : rien.
fn aside(listing: &Listing) -> Value {
    let held = |status: &ElementStatus| matches!(status, ElementStatus::InQuarantine { .. });
    let kept = listing.executions.iter().filter(|execution| {
        let elements = execution.elements.as_ref();
        execution.occupied.bytes > 0
            || elements.map_or(true, |all| all.iter().any(|e| held(&e.state.status)))
    });
    let mut kept = kept.peekable();
    if kept.peek().is_none() {
        return Value::Null;
    }
    let since = kept
        .filter_map(|execution| execution.header.as_ref())
        .map(|header| header.approved_at)
        .min()
        .and_then(|date| date.duration_since(UNIX_EPOCH).ok())
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok());
    let (bytes, at_least) = listing.total_occupied();
    json!({
        "size": screen_size(bytes),
        "atLeast": at_least,
        "since": since,
    })
}

/// Une analyse en cours : son arrêt et son avancement.
#[derive(Default)]
struct Run {
    stopped: AtomicBool,
    rule: Mutex<String>,
    seen: AtomicUsize,
}

/// Un déplacement en cours, et la fermeture demandée pendant ce temps.
#[derive(Default)]
struct Moving {
    active: bool,
    done: usize,
    total: usize,
    /// L'utilisateur a voulu fermer la fenêtre pendant le déplacement.
    closing: bool,
    /// La fenêtre se ferme : plus rien ne commence.
    closed: bool,
}

/// Rend la main à la fin du déplacement, même interrompu par une panique.
struct Busy<'a>(&'a Mutex<Moving>);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(self.0).active = false;
    }
}

pub struct Session {
    engine: Box<dyn Engine>,
    /// Dernier identifiant donné à un plan ; jamais deux fois le même.
    last_id: AtomicU64,
    moving: Mutex<Moving>,
    /// Les fichiers à signaler du dernier rapport.
    others: Mutex<Vec<Noted>>,
    /// Tenu pendant toute une analyse : deux ne tournent jamais ensemble.
    working: Mutex<()>,
    /// La dernière analyse demandée.
    current: Mutex<Arc<Run>>,
    /// Le résultat de la dernière, si elle est allée au bout.
    exam: Mutex<Option<Exam>>,
    /// Reste vrai jusqu'à la fermeture : la réconciliation ne signale un problème qu'une
    /// fois, même si l'analyse qui l'a vu est arrêtée ou refaite.
    attention: AtomicBool,
}

/// Un fil interrompu par une panique ne bloque pas la fenêtre.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub fn new(engine: impl Engine + 'static) -> Self {
        Self {
            engine: Box::new(engine),
            last_id: AtomicU64::default(),
            moving: Mutex::default(),
            others: Mutex::default(),
            working: Mutex::default(),
            current: Mutex::default(),
            exam: Mutex::default(),
            attention: AtomicBool::default(),
        }
    }

    /// L'accueil. Attend la fin d'une analyse arrêtée, qui tient peut-être la quarantaine.
    fn home(&self) -> Value {
        // Hors du verrou : un disque réseau qui tarde ne retient pas l'analyse.
        let disk = self.engine.disk();
        let _working = lock(&self.working);
        let (aside, message) = match self.engine.set_aside() {
            Ok(found) => {
                self.attention.fetch_or(found.attention, Ordering::Relaxed);
                (found.view, None)
            }
            Err(refusal) => (Value::Null, Some(refusal.message)),
        };
        json!({
            "aside": aside,
            "attention": self.attention.load(Ordering::Relaxed),
            "message": message,
            "disk": disk,
        })
    }

    /// Arrête la précédente, en oublie le résultat, puis analyse.
    fn analyse(&self) -> Value {
        let run = Arc::new(Run::default());
        {
            let mut current = lock(&self.current);
            current.stopped.store(true, Ordering::Relaxed);
            *current = Arc::clone(&run);
            *lock(&self.exam) = None;
        }
        let _working = lock(&self.working);
        let found = self.engine.analyse(&mut |rule, seen| {
            let mut shown = lock(&run.rule);
            if *shown != rule {
                rule.clone_into(&mut shown);
            }
            run.seen.store(seen, Ordering::Relaxed);
            if run.stopped.load(Ordering::Relaxed) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        if matches!(&found, Some(Ok(exam)) if exam.attention) {
            self.attention.store(true, Ordering::Relaxed);
        }
        // Sous le même verrou que `stop` : un arrêt demandé avant l'écran compte toujours.
        let _current = lock(&self.current);
        match found {
            Some(_) if run.stopped.load(Ordering::Relaxed) => json!({ "state": "stopped" }),
            None => json!({ "state": "stopped" }),
            Some(Err(refusal)) => refusal.view(),
            Some(Ok(exam)) => {
                let mut view = exam.view.clone();
                view["attention"] = self.attention.load(Ordering::Relaxed).into();
                *lock(&self.exam) = Some(exam);
                view
            }
        }
    }

    fn stop(&self) {
        let current = lock(&self.current);
        current.stopped.store(true, Ordering::Relaxed);
        *lock(&self.exam) = None;
    }

    /// Ce que désignent les règles cochées. Une règle inconnue ou indisponible n'ajoute rien.
    fn total(&self, rules: &[String]) -> Value {
        let exam = lock(&self.exam);
        let checked = exam.iter().flat_map(|exam| &exam.tallies);
        let checked: Vec<_> = checked.filter(|(rule, _)| rules.contains(rule)).collect();
        let mut total = Tally::default();
        for (_, tally) in &checked {
            total += **tally;
        }
        // La part de chacune dans le total, pour la barre.
        let part = |tally: &Tally| tally.space as f64 / total.space.max(1) as f64;
        let parts: BTreeMap<_, _> = checked.iter().map(|(r, t)| (*r, part(t))).collect();
        json!({
            "size": screen_size(total.space),
            "atLeast": total.at_least,
            "count": total.count,
            "files": screen_files(total.count),
            "parts": parts,
        })
    }

    /// Les fichiers que désigne la page, par pages.
    fn files(&self, which: &Which, from: usize) -> Value {
        match which {
            Which::Rules(rules) => {
                let exam = lock(&self.exam);
                let planned = exam.iter().flat_map(|exam| &exam.planned);
                let checked = planned.filter(|finding| rules.contains(&finding.rule_id.0));
                page(checked.map(of_plan), from)
            }
            Which::Plan(id) => {
                let exam = lock(&self.exam);
                let frozen = exam.iter().filter_map(|exam| exam.frozen.as_ref());
                let shown = frozen.filter(|frozen| frozen.id == *id);
                page(
                    shown.flat_map(|frozen| frozen.plan.entries()).map(of_plan),
                    from,
                )
            }
            Which::Reported => page(lock(&self.others).iter().map(Noted::shown), from),
        }
    }

    /// Fige les règles cochées : c'est ce plan, et lui seul, que le bouton approuvera.
    fn freeze(&self, rules: &[String]) -> Value {
        let mut exam = lock(&self.exam);
        let plan = exam.as_ref().and_then(|exam| {
            let checked = |finding: &&Finding| rules.contains(&finding.rule_id.0);
            let checked = exam.planned.iter().filter(checked).cloned().collect();
            Some((CleaningPlan::new(checked).ok()?, exam.at))
        });
        let (Some((plan, scanned_at)), Some(exam)) = (plan, exam.as_mut()) else {
            return Refusal::because("Il n'y a rien à mettre de côté dans cette liste.").view();
        };
        let mut total = Tally::default();
        for finding in plan.entries() {
            add(&mut total, finding);
        }
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let view = json!({
            "state": "confirm",
            "id": id,
            "count": total.count,
            "files": screen_files(total.count),
            "size": screen_size(total.space),
            "atLeast": total.at_least,
            "rows": self.engine.rows(&plan),
        });
        exam.frozen = Some(Frozen {
            id,
            plan,
            scanned_at,
        });
        view
    }

    /// Le plan `id`, retiré : un second appel ne le trouve plus.
    fn take_frozen(&self, id: u64) -> Option<Frozen> {
        let mut exam = lock(&self.exam);
        exam.as_mut()?.frozen.take_if(|frozen| frozen.id == id)
    }

    fn set_aside(&self, id: u64) -> Value {
        self.operate(
            || {
                self.take_frozen(id).ok_or_else(|| {
                    Refusal::because("Cette liste n'est plus celle qui vous a été montrée.")
                })
            },
            |frozen, progress| self.engine.clean(frozen, progress),
        )
    }

    /// Un déplacement à la fois, suivi, que la fermeture de la fenêtre n'interrompt pas.
    /// L'examen affiché ne vaut plus : il est oublié.
    fn operate<T>(
        &self,
        ready: impl FnOnce() -> Result<T, Refusal>,
        work: impl FnOnce(T, Progress) -> Result<Report, Refusal>,
    ) -> Value {
        let _busy = {
            let mut moving = lock(&self.moving);
            if moving.closed {
                return Refusal::because("La fenêtre se ferme.").view();
            }
            if moving.active {
                return Refusal::because("Un déplacement est déjà en cours.").view();
            }
            *moving = Moving {
                active: true,
                ..Moving::default()
            };
            Busy(&self.moving)
        };
        let ready = match ready() {
            Ok(ready) => ready,
            Err(refusal) => return refusal.view(),
        };
        self.stop();
        let _working = lock(&self.working);
        let result = work(ready, &mut |done, total| {
            let mut moving = lock(&self.moving);
            (moving.done, moving.total) = (done, total);
        });
        match result {
            Err(refusal) => refusal.view(),
            Ok(report) => {
                self.attention.fetch_or(report.attention, Ordering::Relaxed);
                *lock(&self.others) = report.others;
                report.view
            }
        }
    }

    /// L'utilisateur ferme la fenêtre : jamais au milieu d'un déplacement.
    pub fn may_close(&self) -> bool {
        let mut moving = lock(&self.moving);
        moving.closing = moving.active;
        moving.closed = !moving.active;
        moving.closed
    }
}

/// Une liste que la page peut demander.
enum Which {
    /// Les fichiers des règles cochées.
    Rules(Vec<String>),
    /// Ceux du plan figé.
    Plan(u64),
    /// Ceux que signale le dernier rapport.
    Reported,
}

fn of_plan(finding: &Finding) -> Shown<'_> {
    Shown {
        path: &finding.path,
        size: finding.identity.size,
        note: None,
    }
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn home(session: State<'_, Session>) -> Value {
    session.home()
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn analyse(session: State<'_, Session>) -> Value {
    session.analyse()
}

#[tauri::command]
pub fn progress(session: State<'_, Session>) -> Value {
    let run = Arc::clone(&lock(&session.current));
    let rule = lock(&run.rule).clone();
    let seen = run.seen.load(Ordering::Relaxed);
    let plural = if seen > 1 { "s" } else { "" };
    json!({ "rule": rule, "seen": format!("{} vu{plural}", screen_files(seen)) })
}

#[tauri::command]
pub fn stop(session: State<'_, Session>) {
    session.stop();
}

#[tauri::command]
pub fn total(session: State<'_, Session>, rules: Vec<String>) -> Value {
    session.total(&rules)
}

#[tauri::command]
pub fn files(
    session: State<'_, Session>,
    rules: Option<Vec<String>>,
    plan: Option<u64>,
    from: usize,
) -> Value {
    let which = match (rules, plan) {
        (Some(rules), _) => Which::Rules(rules),
        (None, Some(id)) => Which::Plan(id),
        (None, None) => Which::Reported,
    };
    session.files(&which, from)
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn freeze(session: State<'_, Session>, rules: Vec<String>) -> Value {
    session.freeze(&rules)
}

#[tauri::command]
pub fn abandon(session: State<'_, Session>, id: u64) {
    session.take_frozen(id);
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn set_aside(session: State<'_, Session>, id: u64) -> Value {
    session.set_aside(id)
}

/// Où en est le déplacement.
#[tauri::command]
pub fn moved(session: State<'_, Session>) -> Value {
    let moving = lock(&session.moving);
    json!({ "done": moving.done, "total": moving.total, "closing": moving.closing })
}
