//! La session de la fenêtre : une analyse à la fois, suivie, arrêtable ; un plan figé, puis
//! approuvé une seule fois ; une opération à la fois. Tout est gardé ici : la page n'en
//! reçoit que des textes et des nombres.

use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};
use tauri::State;
use zaki_application::text::{Tally, screen_size};
use zaki_application::{ExecutionRefused, Lang, Progress, Step, tr};
use zaki_domain::{CleaningPlan, Finding};

use crate::aside::{Alert, Aside, Kept};
use crate::deletion::Deletion;
use crate::desk::{Engine, Exam, Frozen, Refusal, add};
use crate::files::{Shown, page, screen_files};
use crate::problem::{Act, Code, End, Facts, Line};
use crate::report::{Noted, Report};

/// Une analyse en cours : son arrêt et son avancement.
#[derive(Default)]
struct Run {
    stopped: AtomicBool,
    rule: Mutex<String>,
    seen: AtomicUsize,
}

/// Une opération en cours, et la fermeture demandée pendant ce temps.
#[derive(Default)]
struct Moving {
    active: bool,
    done: usize,
    total: usize,
    /// La liste s'écrit au journal : le nombre ne change pas encore.
    preparing: bool,
    /// L'utilisateur a voulu fermer la fenêtre pendant l'opération.
    closing: bool,
    /// La fenêtre se ferme : plus rien ne commence.
    closed: bool,
}

impl Moving {
    fn step(&mut self, step: Step, total: usize) {
        self.preparing = matches!(step, Step::Preparing(_));
        (self.done, self.total) = (step.done(), total);
    }
}

/// Rend la main à la fin de l'opération, même interrompue par une panique.
struct Busy<'a>(&'a Mutex<Moving>);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        lock(self.0).active = false;
    }
}

pub struct Session {
    lang: Mutex<Lang>,
    engine: Box<dyn Engine>,
    /// Dernier identifiant donné à un plan ; jamais deux fois le même.
    last_id: AtomicU64,
    moving: Mutex<Moving>,
    /// Les fichiers à signaler du dernier rapport.
    others: Mutex<Vec<Noted>>,
    /// La boîte de suppression ouverte, et son identifiant. Tient le verrou.
    deletion: Mutex<Option<(u64, Deletion)>>,
    /// Tenu pendant toute une analyse : deux ne tournent jamais ensemble.
    working: Mutex<()>,
    /// La dernière analyse demandée.
    current: Mutex<Arc<Run>>,
    /// Le résultat de la dernière, si elle est allée au bout.
    exam: Mutex<Option<Exam>>,
    /// Par mise de côté montrée, ses fichiers.
    kept: Mutex<BTreeMap<String, Vec<Kept>>>,
    /// Restent jusqu'à la fermeture : la réconciliation ne signale un problème qu'une
    /// fois, même si l'analyse qui l'a vu est arrêtée ou refaite.
    alerts: Mutex<Vec<Alert>>,
    /// Pour le rapport de problème.
    facts: Mutex<Facts>,
}

/// Un fil interrompu par une panique ne bloque pas la fenêtre.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub fn new(engine: impl Engine + 'static, lang: Lang) -> Self {
        Self {
            lang: Mutex::new(lang),
            engine: Box::new(engine),
            last_id: AtomicU64::default(),
            moving: Mutex::default(),
            others: Mutex::default(),
            deletion: Mutex::default(),
            working: Mutex::default(),
            current: Mutex::default(),
            exam: Mutex::default(),
            kept: Mutex::default(),
            alerts: Mutex::default(),
            facts: Mutex::default(),
        }
    }

    pub fn lang(&self) -> Lang {
        *lock(&self.lang)
    }

    /// La page change de langue avant de revenir à l'accueil. Refusé pendant une opération, dont
    /// le rapport mêlerait deux langues.
    pub fn speak(&self, lang: Lang) {
        let moving = lock(&self.moving);
        if !moving.active {
            *lock(&self.lang) = lang;
        }
    }

    /// L'accueil. Attend la fin d'une analyse arrêtée, qui tient peut-être la quarantaine.
    fn home(&self) -> Value {
        // Hors du verrou : un disque réseau qui tarde ne retient pas l'analyse.
        let disk = self.engine.disk(self.lang());
        let _working = lock(&self.working);
        let mut view = json!({ "message": null, "disk": disk });
        match self.engine.aside(self.lang()) {
            Ok(aside) => self.show_aside(aside, &mut view),
            // Ce que la page montre déjà reste connu : la quarantaine est peut-être tenue
            // par notre propre boîte.
            Err(refusal) => {
                self.unread(&refusal);
                view["message"] = refusal.text().into();
                self.show_alerts(&mut view);
            }
        }
        view
    }

    /// L'historique. Attend la fin d'une analyse, qui tient peut-être la quarantaine.
    fn history(&self) -> Value {
        let _working = lock(&self.working);
        let mut view = match self.engine.history(self.lang()) {
            Ok((view, alerts)) => {
                self.warn(alerts);
                view
            }
            Err(refusal) => {
                self.unread(&refusal);
                json!({ "message": refusal.text(), "runs": [] })
            }
        };
        self.show_alerts(&mut view);
        view
    }

    /// Ajoute à `view` ce qui est de côté, et le retient pour « Voir les fichiers ».
    fn show_aside(&self, aside: Aside, view: &mut Value) {
        self.warn(aside.alerts);
        *lock(&self.kept) = aside.kept;
        {
            let mut facts = lock(&self.facts);
            (facts.aside, facts.unread) = (aside.facts, None);
        }
        view["aside"] = aside.view;
        self.show_alerts(view);
    }

    fn show_alerts(&self, view: &mut Value) {
        let alerts = lock(&self.alerts);
        view["attention"] = (!alerts.is_empty()).into();
        let lang = self.lang();
        let texts: Vec<String> = alerts.iter().map(|alert| alert.text(lang)).collect();
        view["alerts"] = json!(texts);
    }

    fn warn(&self, found: Vec<Alert>) {
        let mut alerts = lock(&self.alerts);
        for alert in found {
            if !alerts.contains(&alert) {
                alerts.push(alert);
            }
        }
    }

    /// Arrête la précédente, en oublie le résultat, puis analyse.
    fn analyse(&self) -> Value {
        let run = Arc::new(Run::default());
        {
            let mut current = lock(&self.current);
            current.stopped.store(true, Ordering::Relaxed);
            *current = Arc::clone(&run);
            *lock(&self.exam) = None;
            *lock(&self.deletion) = None;
        }
        let _working = lock(&self.working);
        self.scanned(End::Unfinished, Vec::new());
        let mut found = self.engine.analyse(self.lang(), &mut |rule, seen| {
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
        // Même arrêtée : un problème n'est signalé qu'une fois.
        if let Some(Ok(exam)) = &mut found {
            self.warn(std::mem::take(&mut exam.aside.alerts));
        }
        // Sous le même verrou que `stop` : un arrêt demandé avant l'écran compte toujours.
        let _current = lock(&self.current);
        match found {
            Some(_) if run.stopped.load(Ordering::Relaxed) => self.stopped(),
            None => self.stopped(),
            Some(Err(mut refusal)) => {
                let facts = std::mem::take(&mut refusal.facts);
                self.unread(&refusal);
                self.scanned(End::Refused(refusal.why), facts);
                refusal.view()
            }
            Some(Ok(mut exam)) => {
                let mut view = exam.view.take();
                self.scanned(End::Complete, std::mem::take(&mut exam.facts));
                self.show_aside(std::mem::take(&mut exam.aside), &mut view);
                *lock(&self.exam) = Some(exam);
                view
            }
        }
    }

    fn stopped(&self) -> Value {
        self.scanned(End::Stopped, Vec::new());
        json!({ "state": "stopped" })
    }

    fn scanned(&self, end: End, mut facts: Vec<Line>) {
        facts.insert(0, Line::Scan(end));
        lock(&self.facts).scan = facts;
    }

    /// Ce qui est de côté n'a pas pu être lu : ce que l'on en sait est périmé. Tenu par notre
    /// propre boîte, ce n'est pas un refus.
    fn unread(&self, refusal: &Refusal) {
        if refusal.unread && lock(&self.deletion).is_none() {
            lock(&self.facts).unread = Some(refusal.why);
        }
    }

    /// Un refus, gardé pour le rapport de problème.
    fn refused(&self, act: Act, mut refusal: Refusal) -> Value {
        self.unread(&refusal);
        let mut facts = vec![Line::Operation(act, End::Refused(refusal.why))];
        facts.append(&mut refusal.facts);
        lock(&self.facts).operation = facts;
        refusal.view()
    }

    /// Le rapport de problème : ce que la fenêtre sait déjà. Ne lit rien, n'attend rien.
    fn problem(&self) -> String {
        let alerts = lock(&self.alerts);
        lock(&self.facts).text(self.lang(), &alerts)
    }

    fn stop(&self) {
        let current = lock(&self.current);
        current.stopped.store(true, Ordering::Relaxed);
        *lock(&self.exam) = None;
        *lock(&self.deletion) = None;
    }

    /// Ce que désignent les règles cochées. Une règle inconnue ou indisponible n'ajoute rien.
    fn total(&self, rules: &[String]) -> Value {
        let lang = self.lang();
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
            "size": screen_size(lang, total.space),
            "atLeast": total.at_least,
            "count": total.count,
            "files": screen_files(lang, total.count),
            "parts": parts,
        })
    }

    /// Les fichiers que désigne la page, par pages.
    fn files(&self, which: &Which, from: usize) -> Value {
        let lang = self.lang();
        match which {
            Which::Rules(rules) => {
                let exam = lock(&self.exam);
                let planned = exam.iter().flat_map(|exam| &exam.planned);
                let checked = planned.filter(|finding| rules.contains(&finding.rule_id.0));
                page(lang, checked.map(of_plan), from)
            }
            Which::Plan(id) => {
                if let Some((_, open)) = lock(&self.deletion).as_ref().filter(|(d, _)| d == id) {
                    return page(lang, open.files.iter().map(Kept::shown), from);
                }
                let exam = lock(&self.exam);
                let frozen = exam.iter().filter_map(|exam| exam.frozen.as_ref());
                let shown = frozen.filter(|frozen| frozen.id == *id);
                page(
                    lang,
                    shown.flat_map(|frozen| frozen.plan.entries()).map(of_plan),
                    from,
                )
            }
            Which::Kept(id) => {
                let kept = lock(&self.kept);
                page(
                    lang,
                    kept.get(id).into_iter().flatten().map(Kept::shown),
                    from,
                )
            }
            Which::Reported => page(lang, lock(&self.others).iter().map(Noted::shown), from),
        }
    }

    /// Fige les règles cochées : c'est ce plan, et lui seul, que le bouton approuvera.
    fn freeze(&self, rules: &[String]) -> Value {
        let lang = self.lang();
        let mut exam = lock(&self.exam);
        let plan = exam.as_ref().and_then(|exam| {
            let checked = |finding: &&Finding| rules.contains(&finding.rule_id.0);
            let checked = exam.planned.iter().filter(checked).cloned().collect();
            Some((CleaningPlan::new(checked).ok()?, exam.at))
        });
        let (Some((plan, scanned_at)), Some(exam)) = (plan, exam.as_mut()) else {
            return self.refused(
                Act::SetAside,
                Refusal::because(
                    lang,
                    Code::NothingToMove,
                    tr!(
                        lang,
                        "Il n'y a rien à mettre de côté dans cette liste.",
                        "There is nothing to set aside in this list."
                    ),
                ),
            );
        };
        let mut total = Tally::default();
        for finding in plan.entries() {
            add(&mut total, finding);
        }
        let id = self.next_id();
        let view = json!({
            "state": "confirm",
            "id": id,
            "count": total.count,
            "files": screen_files(lang, total.count),
            "size": screen_size(lang, total.space),
            "atLeast": total.at_least,
            "rows": self.engine.rows(lang, &plan),
        });
        exam.frozen = Some(Frozen {
            id,
            plan,
            scanned_at,
        });
        view
    }

    fn next_id(&self) -> u64 {
        self.last_id.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Fige ce que contient la mise de côté `execution` et ouvre la boîte. La quarantaine
    /// est tenue jusqu'à l'abandon ou la fin de la suppression.
    fn prepare_deletion(&self, execution: &str) -> Value {
        let lang = self.lang();
        // La précédente tient encore le verrou.
        *lock(&self.deletion) = None;
        // Une analyse en cours aurait besoin de la quarantaine ; terminée, elle reste valable.
        lock(&self.current).stopped.store(true, Ordering::Relaxed);
        let _working = lock(&self.working);
        let mut found = Vec::new();
        let prepared = self
            .known(execution)
            .and_then(|id| self.engine.prepare_deletion(lang, id, &mut found));
        self.warn(found);
        let mut deletion = match prepared {
            Ok(deletion) => deletion,
            Err(refusal) => {
                let mut view = self.refused(Act::Delete, refusal);
                self.show_alerts(&mut view);
                return view;
            }
        };
        // Sous ce verrou : une fenêtre qui se ferme ne laisse aucune boîte derrière elle.
        let moving = lock(&self.moving);
        if moving.closed {
            return self.refused(Act::Delete, closing(lang));
        }
        let id = self.next_id();
        let mut view = deletion.view.take();
        view["id"] = id.into();
        self.show_alerts(&mut view);
        *lock(&self.deletion) = Some((id, deletion));
        view
    }

    /// Le bouton de la boîte `id`, et rien d'autre, approuve ce qu'elle montrait.
    fn delete(&self, id: u64) -> Value {
        self.operate(
            Act::Delete,
            || self.take_deletion(id).ok_or_else(|| outdated(self.lang())),
            |deletion, progress| Ok((deletion.approve)(progress)),
        )
    }

    fn take_deletion(&self, id: u64) -> Option<Deletion> {
        let taken = lock(&self.deletion).take_if(|(open, _)| *open == id);
        taken.map(|(_, deletion)| deletion)
    }

    /// Le plan `id`, retiré : un second appel ne le trouve plus.
    fn take_frozen(&self, id: u64) -> Option<Frozen> {
        let mut exam = lock(&self.exam);
        exam.as_mut()?.frozen.take_if(|frozen| frozen.id == id)
    }

    /// La page ne désigne qu'une mise de côté qui lui a été montrée.
    fn known<'a>(&self, id: &'a str) -> Result<&'a str, Refusal> {
        match lock(&self.kept).contains_key(id) {
            true => Ok(id),
            false => Err(Refusal::refused(
                self.lang(),
                &ExecutionRefused::UnknownExecution(id.into()),
            )),
        }
    }

    /// `id` : une mise de côté montrée.
    fn restore(&self, id: &str) -> Value {
        let mut found = Vec::new();
        let view = self.operate(
            Act::PutBack,
            || self.known(id),
            |id, progress| self.engine.restore(self.lang(), id, &mut found, progress),
        );
        self.warn(found);
        view
    }

    fn set_aside(&self, id: u64) -> Value {
        self.operate(
            Act::SetAside,
            || self.take_frozen(id).ok_or_else(|| outdated(self.lang())),
            |frozen, progress| self.engine.clean(self.lang(), frozen, progress),
        )
    }

    /// Une opération à la fois, suivie, que la fermeture de la fenêtre n'interrompt pas.
    /// L'examen affiché ne vaut plus : il est oublié.
    fn operate<T>(
        &self,
        act: Act,
        ready: impl FnOnce() -> Result<T, Refusal>,
        work: impl FnOnce(T, Progress) -> Result<Report, Refusal>,
    ) -> Value {
        let lang = self.lang();
        let _busy = {
            let mut moving = lock(&self.moving);
            if moving.closed {
                return self.refused(act, closing(lang));
            }
            if moving.active {
                return self.refused(
                    act,
                    Refusal::because(
                        lang,
                        Code::Busy,
                        tr!(
                            lang,
                            "Une opération est déjà en cours.",
                            "An operation is already running."
                        ),
                    ),
                );
            }
            *moving = Moving {
                active: true,
                ..Moving::default()
            };
            Busy(&self.moving)
        };
        let ready = match ready() {
            Ok(ready) => ready,
            Err(refusal) => return self.refused(act, refusal),
        };
        self.stop();
        let _working = lock(&self.working);
        lock(&self.facts).operation = vec![Line::Operation(act, End::Unfinished)];
        let result = work(ready, &mut |step, total| {
            lock(&self.moving).step(step, total);
        });
        match result {
            Err(refusal) => self.refused(act, refusal),
            Ok(report) => {
                lock(&self.facts).operation = report.facts;
                self.warn(report.alerts);
                *lock(&self.others) = report.others;
                report.view
            }
        }
    }

    /// L'utilisateur ferme la fenêtre : jamais au milieu d'une opération.
    pub fn may_close(&self) -> bool {
        let mut moving = lock(&self.moving);
        moving.closing = moving.active;
        moving.closed = !moving.active;
        if moving.closed {
            *lock(&self.deletion) = None;
        }
        moving.closed
    }
}

fn closing(lang: Lang) -> Refusal {
    Refusal::because(
        lang,
        Code::Closing,
        tr!(lang, "La fenêtre se ferme.", "The window is closing."),
    )
}

fn outdated(lang: Lang) -> Refusal {
    Refusal::because(
        lang,
        Code::Outdated,
        tr!(
            lang,
            "Cette liste n'est plus celle qui vous a été montrée.",
            "This list is no longer the one you were shown."
        ),
    )
}

/// Une liste que la page peut demander.
enum Which {
    /// Les fichiers des règles cochées.
    Rules(Vec<String>),
    /// Ceux du plan figé, ou de la boîte de suppression.
    Plan(u64),
    /// Ceux d'une mise de côté.
    Kept(String),
    /// Ceux que signale le dernier rapport.
    Reported,
}

fn of_plan(finding: &Finding) -> Shown<'_> {
    Shown {
        path: &finding.path,
        size: Some(finding.identity.size),
        note: None,
    }
}

/// Une panique ne répondrait rien, et la page attendrait sans fin : elle est dite.
fn answered(session: &Session, work: impl FnOnce() -> Value) -> Result<Value, &'static str> {
    // Les verrous survivent à une panique (`lock`), et l'opération rend la main (`Busy`).
    catch_unwind(AssertUnwindSafe(work)).map_err(|_| {
        lock(&session.facts).crashes += 1;
        "interrompu"
    })
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn home(session: State<'_, Session>) -> Result<Value, &'static str> {
    answered(&session, || session.home())
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn history(session: State<'_, Session>) -> Result<Value, &'static str> {
    answered(&session, || session.history())
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn analyse(session: State<'_, Session>) -> Result<Value, &'static str> {
    answered(&session, || session.analyse())
}

#[tauri::command]
pub fn progress(session: State<'_, Session>) -> Value {
    let run = Arc::clone(&lock(&session.current));
    let rule = lock(&run.rule).clone();
    let seen = run.seen.load(Ordering::Relaxed);
    let lang = session.lang();
    let files = screen_files(lang, seen);
    let seen = if seen > 1 {
        tr!(lang, "{files} vus", "{files} seen")
    } else {
        tr!(lang, "{files} vu", "{files} seen")
    };
    json!({ "rule": rule, "seen": seen })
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
    kept: Option<String>,
    from: usize,
) -> Value {
    let which = match (rules, plan, kept) {
        (Some(rules), ..) => Which::Rules(rules),
        (_, Some(id), _) => Which::Plan(id),
        (.., Some(id)) => Which::Kept(id),
        (None, None, None) => Which::Reported,
    };
    session.files(&which, from)
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn freeze(session: State<'_, Session>, rules: Vec<String>) -> Result<Value, &'static str> {
    answered(&session, || session.freeze(&rules))
}

#[tauri::command]
pub fn abandon(session: State<'_, Session>, id: u64) {
    session.take_frozen(id);
    session.take_deletion(id);
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn set_aside(session: State<'_, Session>, id: u64) -> Result<Value, &'static str> {
    answered(&session, || session.set_aside(id))
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn restore(session: State<'_, Session>, id: String) -> Result<Value, &'static str> {
    answered(&session, || session.restore(&id))
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn prepare_deletion(session: State<'_, Session>, id: String) -> Result<Value, &'static str> {
    answered(&session, || session.prepare_deletion(&id))
}

/// Hors du fil de la fenêtre.
#[tauri::command(async)]
pub fn delete(session: State<'_, Session>, id: u64) -> Result<Value, &'static str> {
    answered(&session, || session.delete(id))
}

/// Le texte du rapport de problème.
#[tauri::command]
pub fn problem(session: State<'_, Session>) -> String {
    session.problem()
}

/// Où en est l'opération.
#[tauri::command]
pub fn moved(session: State<'_, Session>) -> Value {
    let moving = lock(&session.moving);
    json!({
        "done": moving.done,
        "total": moving.total,
        "preparing": moving.preparing,
        "closing": moving.closing,
    })
}

#[cfg(test)]
mod tests {
    use super::{Moving, Step};

    #[test]
    fn preparing_is_what_the_engine_says() {
        let mut moving = Moving::default();
        let mut seen = |step| {
            moving.step(step, 3);
            (moving.done, moving.preparing)
        };
        assert_eq!(seen(Step::Preparing(0)), (0, true));
        assert_eq!(seen(Step::Done(1)), (1, false));
        // Un nombre répété ne suffit pas.
        assert_eq!(seen(Step::Done(1)), (1, false));
        assert_eq!(seen(Step::Preparing(1)), (1, true));
    }
}
