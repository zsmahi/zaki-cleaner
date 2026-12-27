//! Un cache de navigateur est un tout (ADR 0010) : ce que la mise de côté et la remise en
//! place vérifient en plus, avant chaque fichier. Tous les fichiers d'un dossier sont notés au
//! journal avant que le premier ne bouge : ceux qui sont laissés aussi. Un dossier jamais commencé
//! n'y est pas.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use zaki_domain::{
    ElementState, ElementStatus, Finding, Record, RootVar, Rule, RuleId, Seen, TargetIdentity,
    element_states, is_cache_index, is_within,
};

use crate::command::ListedElement;
use crate::ports::{CacheFolder, Environment, LockedQuarantine, QuarantineStore};
use crate::scan::{BrowserSkip, SkipReason};
use crate::tools::maybe_open;

/// Fichiers traités entre deux lectures des processus : environ une seconde. Une lecture coûte
/// 16 ms, un fichier environ 5 ms (mesures du plan v0.4, tâche 11).
pub(crate) const RECHECK_EVERY: usize = 200;

/// Pourquoi un fichier d'un cache de navigateur est laissé où il est, sans défaut à lui.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheLeft {
    /// Navigateur ouvert ou peut-être ouvert, ou dossier de cache inutilisable.
    Skipped(SkipReason),
    /// Mise de côté : un index de ce dossier n'a pas pu partir.
    IndexBlocked,
    /// Remise en place : un fichier du dossier a déjà été supprimé définitivement.
    PartlyPurged,
    /// Remise en place : un fichier du dossier n'est plus en quarantaine ni, inchangé, à sa
    /// place, ou n'est pas réglé.
    Incomplete,
    /// Remise en place : une exécution plus récente a pris des fichiers de ce dossier. Une mise
    /// de côté interrompue par une version sans la liste écrite d'avance ne dit pas ce qu'elle a
    /// laissé : sans ce refus, un index reviendrait sans les fichiers emportés depuis.
    Newer,
    /// Remise en place : une exécution plus récente ne se lit pas ; peut-être a-t-elle pris ce
    /// dossier.
    NewerUnreadable,
    /// Remise en place : le navigateur a déjà refait l'index ou un autre fichier du dossier.
    Rebuilt,
    /// Remise en place : un fichier précédent du dossier n'est pas revenu ; l'index non plus.
    Stopped,
}

/// Surveille un navigateur pendant une commande. Vu ouvert une fois, il le reste ; de même si un
/// de ses dossiers ne se retrouve plus.
#[derive(Default)]
pub(crate) struct Watch {
    files_left: usize,
    open: Option<SkipReason>,
}

impl Watch {
    /// À appeler avant chaque fichier : lit les processus avant le premier, puis à intervalle.
    pub(crate) fn before_file(&mut self, rule: &Rule, env: &impl Environment) -> Option<CacheLeft> {
        if self.open.is_none() && self.files_left == 0 {
            self.open = maybe_open(rule, env);
            self.files_left = RECHECK_EVERY;
        }
        self.files_left = self.files_left.saturating_sub(1);
        self.open.clone().map(CacheLeft::Skipped)
    }

    /// Les processus seront relus avant le fichier suivant.
    pub(crate) fn recheck(&mut self) {
        self.files_left = 0;
    }
}

/// Dossiers de cache déjà rencontrés : chacun n'est cherché qu'une fois. Son contrôle avant
/// chaque fichier reste fait à part.
#[derive(Default)]
pub(crate) struct Folders(Vec<(RootVar, CacheFolder)>);

impl Folders {
    pub(crate) fn of(
        &mut self,
        var: RootVar,
        path: &Path,
        env: &impl Environment,
    ) -> Option<&CacheFolder> {
        let known = |(v, folder): &(RootVar, CacheFolder)| {
            *v == var && is_within(path, &folder.path) == Some(true)
        };
        // Le dernier d'abord : les fichiers d'un dossier se suivent.
        let at = match self.0.iter().rposition(known) {
            Some(at) => at,
            None => {
                self.0.push((var, env.cache_folder(var, path)?));
                self.0.len() - 1
            }
        };
        Some(&self.0[at].1)
    }
}

/// Ce qu'une mise de côté sait des navigateurs de son plan.
#[derive(Default)]
pub(crate) struct Browsers {
    folders: Folders,
    watches: BTreeMap<RuleId, Watch>,
    /// Dossier du fichier précédent.
    current: Option<PathBuf>,
    /// Dossiers dont un index n'est pas parti.
    blocked: HashSet<PathBuf>,
}

impl Browsers {
    /// Avant un fichier : pourquoi il doit rester. `None` aussi pour une règle sans navigateur.
    pub(crate) fn leave(
        &mut self,
        finding: &Finding,
        rule: Option<&Rule>,
        env: &impl Environment,
    ) -> Option<CacheLeft> {
        let rule = rule.filter(|rule| rule.root.is_browser())?;
        let watch = self.watches.entry(rule.id.clone()).or_default();
        let Some(folder) = self.folders.of(rule.root, &finding.path, env) else {
            // Sans son dossier, rien ne dit quels fichiers noter avec lui. Ce navigateur s'arrête là :
            // les suivants partiraient sans leur index.
            self.current = None;
            let lost = || SkipReason::Unreadable("introuvable".into());
            return Some(CacheLeft::Skipped(
                watch.open.get_or_insert_with(lost).clone(),
            ));
        };
        if self.current.as_ref() != Some(&folder.path) {
            self.current = Some(folder.path.clone());
            watch.recheck();
        }
        if let Some(reason) = &folder.unusable {
            return Some(CacheLeft::Skipped(reason.clone()));
        }
        if self.blocked.contains(&folder.path) {
            return Some(CacheLeft::IndexBlocked);
        }
        watch.before_file(rule, env)
    }

    /// Après `leave` : les rangs, dans `next`, des autres fichiers du même dossier de cache.
    /// Aucun hors d'un cache de navigateur.
    pub(crate) fn rest_of_folder(&self, finding: &Finding, next: &[Finding]) -> Vec<usize> {
        let folder = self
            .current
            .as_ref()
            .filter(|folder| is_within(&finding.path, folder) == Some(true));
        let Some(folder) = folder else {
            return Vec::new();
        };
        let same = |other: &Finding| {
            other.rule_id == finding.rule_id && is_within(&other.path, folder) == Some(true)
        };
        (0..next.len()).filter(|at| same(&next[*at])).collect()
    }

    pub(crate) fn recheck(&mut self, finding: &Finding) {
        if let Some(watch) = self.watches.get_mut(&finding.rule_id) {
            watch.recheck();
        }
    }

    /// Après un fichier traité : tout ce qui n'est pas un simple succès fait relire les
    /// processus, et bloque le dossier si c'était un index.
    pub(crate) fn after(&mut self, finding: &Finding, done: bool) {
        let Some(watch) = self.watches.get_mut(&finding.rule_id).filter(|_| !done) else {
            return;
        };
        watch.recheck();
        if let Some(folder) = &self.current
            && is_cache_index(folder, &finding.path)
        {
            self.blocked.insert(folder.clone());
        }
    }
}

/// Les caches d'une exécution dont une partie est déjà supprimée : chacun ne reviendra jamais.
/// Avec le navigateur, les numéros de ce qui en reste de côté.
pub fn partly_purged(
    elements: &[ListedElement],
    rules: &[Rule],
    env: &impl Environment,
) -> Vec<(RootVar, Vec<u64>)> {
    if !elements.iter().any(|element| purged(&element.state)) {
        return Vec::new();
    }
    let states: Vec<_> = elements.iter().map(|e| e.state.clone()).collect();
    let caches = Caches::group(&states, &[], rules, env).caches;
    let partly = caches.iter().filter(|cache| cache.partly_purged());
    let left = partly.map(|cache| {
        let aside = cache.members.iter().filter(|state| in_quarantine(state));
        (cache.var, aside.map(|state| state.planned.item).collect())
    });
    left.filter(|(_, aside): &(_, Vec<u64>)| !aside.is_empty())
        .collect()
}

/// Un dossier de cache d'une exécution, à remettre entier ou pas du tout.
struct Cache<'a> {
    var: RootVar,
    folder: PathBuf,
    /// Tous ses éléments dans l'exécution, choisis ou non.
    members: Vec<&'a ElementState>,
    checked: bool,
    at_index: bool,
    newer: Option<CacheLeft>,
    watch: Watch,
    left: Option<CacheLeft>,
}

/// Les dossiers de cache de navigateur d'une exécution à remettre en place.
pub(crate) struct Caches<'a> {
    caches: Vec<Cache<'a>>,
    of_item: HashMap<u64, usize>,
    /// Identité de chaque élément lors de sa dernière restauration prévue.
    put_back: HashMap<u64, TargetIdentity>,
}

impl<'a> Caches<'a> {
    /// Le chemin seul dit si un élément est dans un cache : le journal n'est pas fiable.
    pub(crate) fn group(
        states: &'a [ElementState],
        records: &[Record],
        rules: &[Rule],
        env: &impl Environment,
    ) -> Self {
        let (mut folders, mut caches) = (Folders::default(), Vec::<Cache>::new());
        let (mut of_item, mut elsewhere) = (HashMap::new(), Vec::<(RootVar, Vec<PathBuf>)>::new());
        for state in states {
            let origin = &state.planned.origin;
            let noted = rules.iter().find(|rule| rule.id == state.planned.rule_id);
            let noted = noted.map(|rule| rule.root);
            // Sous la racine d'une règle sans navigateur : aucun des cinq n'est à chercher.
            if let Some(var) = noted.filter(|var| !var.is_browser()) {
                let at = elsewhere
                    .iter()
                    .position(|(v, _)| *v == var)
                    .unwrap_or_else(|| {
                        elsewhere.push((var, env.allowed_roots(var)));
                        elsewhere.len() - 1
                    });
                if elsewhere[at]
                    .1
                    .iter()
                    .any(|root| is_within(origin, root) == Some(true))
                {
                    continue;
                }
            }
            let browsers = noted.into_iter().chain(RootVar::ALL);
            let found = browsers.filter(|var| var.is_browser()).find_map(|var| {
                let folder = folders.of(var, origin, env)?;
                Some((var, folder.path.clone()))
            });
            let Some((var, folder)) = found else {
                continue;
            };
            let at = caches.iter().rposition(|cache| cache.folder == folder);
            let at = at.unwrap_or_else(|| {
                caches.push(Cache {
                    var,
                    folder,
                    members: Vec::new(),
                    checked: false,
                    at_index: false,
                    newer: None,
                    watch: Watch::default(),
                    left: None,
                });
                caches.len() - 1
            });
            caches[at].members.push(state);
            of_item.insert(state.planned.item, at);
        }
        let put_back = records.iter().filter_map(|record| match record {
            Record::RestorePlanned { item, identity } if of_item.contains_key(item) => {
                Some((*item, identity.clone()))
            }
            _ => None,
        });
        Self {
            put_back: put_back.collect(),
            caches,
            of_item,
        }
    }

    /// Cherche, dans les exécutions plus récentes, ce qui a été pris dans les mêmes dossiers.
    pub(crate) fn compare_newer(&mut self, execution: &str, locked: &impl LockedQuarantine) {
        let has_aside = |cache: &Cache| cache.members.iter().any(|state| in_quarantine(state));
        if !self.caches.iter().any(has_aside) {
            return;
        }
        let Ok(names) = locked.executions() else {
            for cache in &mut self.caches {
                cache.newer = Some(CacheLeft::NewerUnreadable);
            }
            return;
        };
        for name in names.iter().skip_while(|name| *name != execution).skip(1) {
            let records = locked.open(name).map(|opened| opened.records).ok();
            let states = records.and_then(|records| element_states(&records).ok());
            // Un journal sans élément à côté de fichiers a été tronqué : il ne dit rien.
            let empty = |_: &Vec<_>| locked.contents(name).is_ok_and(|found| found.is_empty());
            let states = states.filter(|states| !states.is_empty() || empty(states));
            for cache in &mut self.caches {
                let taken = |state: &ElementState| {
                    state.status != ElementStatus::NotMoved
                        && is_within(&state.planned.origin, &cache.folder) == Some(true)
                };
                match &states {
                    // Pris pour de bon : cette raison l'emporte sur un simple doute.
                    Some(states) if states.iter().any(taken) => {
                        cache.newer = Some(CacheLeft::Newer);
                    }
                    Some(_) => {}
                    None => {
                        cache.newer.get_or_insert(CacheLeft::NewerUnreadable);
                    }
                }
            }
        }
    }

    pub(crate) fn var(&self, item: u64) -> Option<RootVar> {
        Some(self.caches[*self.of_item.get(&item)?].var)
    }

    /// La règle d'un dossier dont une partie seulement de ce qui est de côté est choisie.
    pub(crate) fn partial(&self, selected: &[&ElementState]) -> Option<RuleId> {
        let chosen: HashSet<u64> = selected.iter().map(|state| state.planned.item).collect();
        self.caches.iter().find_map(|cache| {
            let mut aside = cache.members.iter().filter(|state| in_quarantine(state));
            let first = aside.next()?;
            let is_chosen = |state: &ElementState| chosen.contains(&state.planned.item);
            let mixed = aside.any(|state| is_chosen(state) != is_chosen(first));
            mixed.then(|| first.planned.rule_id.clone())
        })
    }

    /// Purger `purged` condamne-t-il un reste, encore de côté, qui pouvait revenir ? Pas si un
    /// élément du cache est déjà perdu : `gone`, vu absent maintenant, ou d'après le journal.
    /// Limite : absent hors de la sélection, ou exécution plus récente, n'est pas cherché.
    pub(crate) fn condemned(&self, purged: &HashSet<u64>, gone: &HashSet<u64>) -> bool {
        let has = |items: &HashSet<u64>, state: &ElementState| items.contains(&state.planned.item);
        let lost = |state: &ElementState| {
            let there = matches!(
                state.status,
                ElementStatus::InQuarantine { .. }
                    | ElementStatus::NotMoved
                    | ElementStatus::Restored
            );
            !there || has(gone, state)
        };
        self.caches.iter().any(|cache| {
            let mut members = cache.members.iter();
            !members.clone().any(|state| lost(state))
                && members.clone().any(|state| has(purged, state))
                && members.any(|state| in_quarantine(state) && !has(purged, state))
        })
    }

    /// Les éléments d'un dossier se suivent, à la place du premier, ses index en dernier.
    pub(crate) fn sort(&self, selected: &mut Vec<&ElementState>) {
        let mut first = HashMap::new();
        let mut keyed: Vec<_> = std::mem::take(selected)
            .into_iter()
            .enumerate()
            .map(|(rank, state)| {
                let at = self.of_item.get(&state.planned.item);
                let place = at.map_or(rank, |at| *first.entry(*at).or_insert(rank));
                let index = at.is_some_and(|at| {
                    is_cache_index(&self.caches[*at].folder, &state.planned.origin)
                });
                ((place, index, rank), state)
            })
            .collect();
        keyed.sort_by_key(|(key, _)| *key);
        selected.extend(keyed.into_iter().map(|(_, state)| state));
    }

    /// Avant un élément en quarantaine : pourquoi il doit y rester. Avant le premier d'un
    /// dossier, tout le dossier est contrôlé.
    pub(crate) fn leave(
        &mut self,
        state: &ElementState,
        rules: &[Rule],
        env: &impl Environment,
        store: &impl QuarantineStore,
    ) -> Option<CacheLeft> {
        let cache = &mut self.caches[*self.of_item.get(&state.planned.item)?];
        if cache.left.is_none() && !cache.checked {
            cache.checked = true;
            cache.left = cache.refusal(&self.put_back, env, store);
        }
        if !cache.at_index && is_cache_index(&cache.folder, &state.planned.origin) {
            cache.at_index = true;
            cache.watch.recheck();
        }
        if cache.left.is_none() {
            cache.left = match rules.iter().find(|rule| rule.root == cache.var) {
                Some(rule) => cache.watch.before_file(rule, env),
                // Sans sa règle, rien ne dit quels programmes chercher.
                None => Some(CacheLeft::Skipped(SkipReason::Browser(
                    BrowserSkip::ProcessesUnreadable,
                ))),
            };
        }
        cache.left.clone()
    }

    /// Après un élément : s'il n'est pas revenu, plus rien ne revient dans son dossier.
    pub(crate) fn after(&mut self, item: u64, restored: bool) {
        if let Some(at) = self.of_item.get(&item).filter(|_| !restored) {
            self.caches[*at].left.get_or_insert(CacheLeft::Stopped);
        }
    }
}

impl Cache<'_> {
    fn partly_purged(&self) -> bool {
        self.members.iter().any(|state| purged(state))
    }

    /// Pourquoi ce dossier ne peut pas revenir entier. Rien n'est déplacé.
    fn refusal(
        &self,
        put_back: &HashMap<u64, TargetIdentity>,
        env: &impl Environment,
        store: &impl QuarantineStore,
    ) -> Option<CacheLeft> {
        let unreadable = |error: std::io::Error| {
            Some(CacheLeft::Skipped(SkipReason::Unreadable(
                error.to_string(),
            )))
        };
        if self.partly_purged() {
            return Some(CacheLeft::PartlyPurged);
        }
        if self.newer.is_some() {
            return self.newer.clone();
        }
        let origin = &self.members.first()?.planned.origin;
        if let Some(reason) = env.cache_folder(self.var, origin).and_then(|f| f.unusable) {
            return Some(CacheLeft::Skipped(reason));
        }
        for state in &self.members {
            match state.status {
                // Déjà ou encore à sa place : le même fichier doit y être.
                ElementStatus::NotMoved | ElementStatus::Restored => {
                    let item = &state.planned.item;
                    let expected = put_back.get(item).unwrap_or(&state.planned.identity);
                    match store.seen_at(&state.planned.origin) {
                        Ok(Seen::File(seen)) if seen == *expected => continue,
                        Ok(_) => return Some(CacheLeft::Incomplete),
                        Err(error) => return unreadable(error),
                    }
                }
                ElementStatus::InQuarantine { .. } => {}
                _ => return Some(CacheLeft::Incomplete),
            }
            match store.seen_in_quarantine(state.planned.item) {
                Ok(Seen::File(_)) => {}
                Ok(_) => return Some(CacheLeft::Incomplete),
                Err(error) => return unreadable(error),
            }
            match store.seen_at(&state.planned.origin) {
                Ok(Seen::Nothing) => {}
                Ok(_) => return Some(CacheLeft::Rebuilt),
                Err(error) => return unreadable(error),
            }
        }
        None
    }
}

fn purged(state: &ElementState) -> bool {
    matches!(state.status, ElementStatus::Purged { .. })
}

fn in_quarantine(state: &ElementState) -> bool {
    matches!(state.status, ElementStatus::InQuarantine { .. })
}

#[cfg(test)]
pub(crate) mod tests;
