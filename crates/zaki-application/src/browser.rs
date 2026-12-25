//! Un cache de navigateur est un tout (ADR 0010) : ce que la mise de côté et la remise en
//! place vérifient en plus, avant chaque fichier. Rien n'est écrit au journal pour un fichier
//! laissé : il n'était pas encore prévu.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use zaki_domain::{Finding, RootVar, Rule, RuleId, is_cache_index, is_within};

use crate::ports::{CacheFolder, Environment};
use crate::scan::SkipReason;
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
}

/// Surveille un navigateur pendant une commande. Vu ouvert une fois, il le reste.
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
            // Hors de tout dossier de cache : le contrôle de la cible le refusera.
            self.current = None;
            return None;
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

#[cfg(test)]
pub(crate) mod tests;
