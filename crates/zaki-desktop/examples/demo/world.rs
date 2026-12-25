//! Le monde de la démonstration : tout tient dans le dossier donné, créé par l'appelant.
//! Partagé avec les tests, qui y mettent des fichiers plus petits.

use std::fs::{self, File, FileTimes};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{
    CacheFolder, Environment, FileSystem, Processes, QuarantineRefused, ScanIssue, TooRecent,
    Visitor, clean, list, prepare, quarantine_volume, rules_for, scan,
};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};
use zaki_infra::{CacheRoots, FsQuarantine, StdFileSystem, SystemEnvironment};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Âge des fichiers d'exemple.
const AGE: u32 = 120;
/// Ancienneté de la mise de côté déjà faite.
const SET_ASIDE: u32 = 41;

/// Racines, dossier personnel et quarantaine sous un même dossier ; programmes inventés.
#[derive(Clone)]
pub struct DemoEnvironment {
    pub temp: PathBuf,
    pub home: PathBuf,
    pub caches: CacheRoots,
    /// Programmes que la démonstration dit ouverts. Jamais ceux du système.
    pub processes: Vec<String>,
    /// Attente à chaque fichier déplacé, le temps de voir l'avancement.
    pub pause: Duration,
    /// Écart avec l'heure du système, en jours.
    clock: i64,
}

impl Processes for DemoEnvironment {
    fn names(&self) -> io::Result<Vec<String>> {
        Ok(self.processes.clone())
    }
}

impl Environment for DemoEnvironment {
    fn platform(&self) -> Platform {
        SystemEnvironment::new().platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        match var {
            RootVar::UserTemp => Ok(self.temp.clone()),
            cache => self.caches.resolve(cache),
        }
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        match var {
            RootVar::UserTemp => vec![self.temp.clone()],
            cache => self.caches.allowed(cache).into_iter().collect(),
        }
    }
    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        if var.is_browser() {
            return self.caches.browser_roots(var);
        }
        vec![self.resolve(var)]
    }
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        if var.is_browser() {
            return self.caches.accepts(var, root);
        }
        self.allowed_roots(var)
            .iter()
            .any(|allowed| allowed.as_os_str() == root.as_os_str())
    }
    fn cache_folder(&self, var: RootVar, path: &Path) -> Option<CacheFolder> {
        self.caches.cache_folder(var, path)
    }
    fn reserved(&self, var: RootVar) -> Vec<PathBuf> {
        if var.is_browser() {
            return self.caches.reserved(var);
        }
        self.allowed_roots(var)
    }
    /// Les vrais dossiers protégés, en plus : la démonstration n'y touche pas non plus.
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        std::thread::sleep(self.pause);
        SystemEnvironment::new().protected_paths()
    }
    fn now(&self) -> SystemTime {
        let days = DAY * u32::try_from(self.clock.unsigned_abs()).unwrap_or(0);
        if self.clock < 0 {
            SystemTime::now() - days
        } else {
            SystemTime::now() + days
        }
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.home.join("ZakiCleaner").join("quarantine"))
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.home.clone())
    }
}

/// Le vrai parcours, ralenti pour laisser voir l'analyse et le bouton « Arrêter ».
pub struct SlowFileSystem(pub Duration);

impl FileSystem for SlowFileSystem {
    fn visit(&self, root: &Path, too_recent: TooRecent, visitor: Visitor) {
        StdFileSystem.visit(root, too_recent, &mut |entry| {
            std::thread::sleep(self.0);
            visitor(entry)
        });
    }
}

/// Crée les fichiers d'exemple sous `base`, chacun d'au plus 40 fois `unit` octets :
/// une ancienne mise de côté dont deux fichiers sont modifiés, des fichiers temporaires,
/// et sous Windows deux caches et un troisième déplacé.
pub fn create(base: &Path, unit: usize) -> io::Result<DemoEnvironment> {
    let base = fs::canonicalize(base)?;
    let (temp, home) = (base.join("Temp"), base.join("Utilisateur"));
    let (local, roaming) = (home.join("Local"), home.join("Roaming"));
    for dir in [&temp, &local, &roaming] {
        fs::create_dir_all(dir)?;
    }
    // Unix ne laisse pas vieillir un fichier : c'est l'horloge qui avance.
    let today = if cfg!(windows) { 0 } else { i64::from(AGE) };
    let mut env = DemoEnvironment {
        temp,
        home,
        caches: CacheRoots::default(),
        processes: vec!["explorer.exe".into(), "Code.exe".into()],
        pause: Duration::ZERO,
        clock: today - i64::from(SET_ASIDE),
    };
    for index in 0..18 {
        let name = format!("ancien-{index:02}.tmp");
        old_file(&env.temp.join("Installation").join(name), unit * 2)?;
    }
    set_aside(&env)?;
    env.clock = today;
    // Une place reprise depuis : sa remise en place est refusée, rien n'est écrasé.
    let taken = env.temp.join("Installation").join("ancien-17.tmp");
    fs::write(&taken, "nouveau fichier du même nom")?;
    let taken = File::options().write(true).open(taken)?;
    taken.set_modified(env.now())?;

    for index in 0..60 {
        let name = format!("~DF{:04X}.tmp", 0x3A10 + index * 7);
        old_file(&env.temp.join(name), unit / 2)?;
    }
    old_file(&env.temp.join("mise-a-jour.log"), unit * 10)?;
    // Trop récent pour l'horloge de la démonstration : jamais proposé.
    let recent = env.temp.join("document en cours.tmp");
    fs::write(&recent, vec![b'z'; unit])?;
    let recent = File::options().write(true).open(recent)?;
    recent.set_modified(env.now())?;
    if cfg!(windows) {
        let npm = local.join("npm-cache").join("_cacache").join("content-v2");
        for index in 0..90 {
            let name = format!("{:08x}", 0x9E37_79B9_u32.wrapping_mul(index + 1));
            old_file(&npm.join(name), unit / 5)?;
        }
        let vsix = roaming.join("Code").join("CachedExtensionVSIXs");
        for name in ["rust-analyzer-0.4.2681", "french-language-pack-1.118.0"] {
            old_file(&vsix.join(name), unit * 6)?;
        }
        let pip = base.join("Autre dossier").join("pip");
        fs::create_dir_all(&pip)?;
        env.caches = CacheRoots {
            local: Some(local),
            roaming: Some(roaming),
            variables: vec![("PIP_CACHE_DIR".into(), pip.into())],
        };
    }
    Ok(env)
}

/// Un fichier plein (jamais creux : il occupe sa place), daté d'il y a `AGE` jours.
fn old_file(path: &Path, size: usize) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, vec![b'z'; size])?;
    let then = SystemTime::now() - DAY * AGE;
    let times = FileTimes::new().set_modified(then);
    #[cfg(windows)]
    let times = std::os::windows::fs::FileTimesExt::set_created(times, then);
    File::options().write(true).open(path)?.set_times(times)
}

/// Met de côté tout ce que contient le dossier temporaire d'exemple, puis modifie deux
/// des fichiers mis de côté.
fn set_aside(env: &DemoEnvironment) -> io::Result<()> {
    let rules = rules_for(env.platform()).map_err(|error| failed(&error))?;
    let report = scan(&rules, env, &StdFileSystem);
    let volume = quarantine_volume(env, &FsQuarantine).map_err(|error| failed(&error))?;
    let prepared = prepare(&report, volume).map_err(|error| failed(&error))?;
    let plan = prepared.plan.map_err(|error| failed(&error))?;
    let cleaned = clean(
        plan.approve(),
        &rules,
        env,
        &FsQuarantine,
        env.now(),
        &mut |_, _| {},
    )
    .map_err(|error| failed(&error))?;
    if cleaned.has_failure() {
        return Err(failed(&cleaned));
    }
    let listing = list(env, &FsQuarantine).map_err(|error| failed(&error))?;
    let elements = listing.executions[0].elements.as_ref().map_err(failed)?;
    for element in elements.iter().take(2) {
        fs::write(&element.in_quarantine, "modifié depuis")?;
    }
    Ok(())
}

fn failed(error: &impl std::fmt::Debug) -> io::Error {
    io::Error::other(format!("{error:?}"))
}
