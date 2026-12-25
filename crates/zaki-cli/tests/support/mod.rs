#![allow(dead_code)] // chaque fichier de test n'en utilise qu'une partie

//! Environnement des tests en process : racine, dossier personnel et quarantaine
//! dans le dossier temporaire du test ; le reste vient du vrai système, sauf
//! l'heure, avancée de 30 jours pour vieillir les fichiers sans attendre.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{CacheFolder, Environment, Processes, QuarantineRefused, ScanIssue};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};

pub struct TestEnvironment {
    pub root: PathBuf,
    pub home: PathBuf,
    /// Caches de l'essai ; vide par défaut : absents. Jamais ceux du système.
    pub caches: zaki_infra::CacheRoots,
    /// Processus de l'essai ; `None` : liste illisible. Jamais ceux du système.
    pub processes: Option<Vec<String>>,
    /// Un programme de plus, ouvert dès que sa cellule est vraie.
    pub opened: Option<(String, std::rc::Rc<std::cell::Cell<bool>>)>,
    system: zaki_infra::SystemEnvironment,
}

impl TestEnvironment {
    /// Racine `base/root`, dossier personnel `base/home`, quarantaine dessous.
    pub fn new(base: &Path) -> Self {
        Self {
            root: base.join("root"),
            home: base.join("home"),
            caches: zaki_infra::CacheRoots::default(),
            processes: Some(Vec::new()),
            opened: None,
            system: zaki_infra::SystemEnvironment::new(),
        }
    }

    pub fn quarantine(&self) -> PathBuf {
        self.home.join("quarantine")
    }
}

impl Environment for TestEnvironment {
    fn platform(&self) -> Platform {
        self.system.platform()
    }
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue> {
        match var {
            RootVar::UserTemp => Ok(self.root.clone()),
            cache => self.caches.resolve(cache),
        }
    }
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf> {
        match var {
            RootVar::UserTemp => vec![self.root.clone()],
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
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath> {
        self.system.protected_paths()
    }
    fn now(&self) -> SystemTime {
        self.system.now() + Duration::from_secs(30 * 24 * 60 * 60)
    }
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.quarantine())
    }
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused> {
        Ok(self.home.clone())
    }
}

impl Processes for TestEnvironment {
    fn names(&self) -> std::io::Result<Vec<String>> {
        let unreadable = || std::io::Error::other("refusé");
        let mut names = self.processes.clone().ok_or_else(unreadable)?;
        if let Some((name, open)) = &self.opened
            && open.get()
        {
            names.push(name.clone());
        }
        Ok(names)
    }
}

/// `a.tmp` (10 octets) et `sub/b.tmp` (20 octets).
pub const TWO: [(&str, &[u8]); 2] = [
    ("a.tmp", b"0123456789"),
    ("sub/b.tmp", b"01234567890123456789"),
];

/// Un dossier `tempfile` avec, sous la racine, les fichiers `(chemin, contenu)`.
pub struct Bench {
    _dir: tempfile::TempDir,
    pub base: PathBuf,
    pub env: TestEnvironment,
}

pub fn bench(files: &[(&str, &[u8])]) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    let env = TestEnvironment::new(&base);
    std::fs::create_dir_all(&env.root).unwrap();
    for (path, content) in files {
        let path = env.root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    Bench {
        _dir: dir,
        base,
        env,
    }
}

impl Bench {
    /// `zaki clean` en process, avec `input` pour réponse : (code, sortie).
    pub fn clean(&self, input: &mut dyn std::io::BufRead) -> (u8, String) {
        self.clean_with(&[], input)
    }

    /// `zaki clean <règle>…` en process.
    pub fn clean_rules(&self, rules: &[&str], answer: &str) -> (u8, String) {
        self.clean_with(rules, &mut answer.as_bytes())
    }

    fn clean_with(&self, rules: &[&str], input: &mut dyn std::io::BufRead) -> (u8, String) {
        let rules: Vec<String> = rules.iter().map(|&rule| rule.into()).collect();
        let mut output = Vec::new();
        let code = zaki_cli::clean::run(
            &rules,
            &self.env,
            &zaki_infra::StdFileSystem,
            &zaki_infra::FsQuarantine,
            input,
            &mut output,
        );
        (code, String::from_utf8(output).unwrap())
    }

    pub fn answer(&self, answer: &str) -> (u8, String) {
        self.clean(&mut answer.as_bytes())
    }

    /// `(chemin, taille, date de modification)` de l'arbre de la racine.
    pub fn snapshot(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        fn walk(dir: &Path, entries: &mut Vec<(PathBuf, u64, SystemTime)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let metadata = std::fs::symlink_metadata(&path).unwrap();
                entries.push((path.clone(), metadata.len(), metadata.modified().unwrap()));
                if metadata.is_dir() {
                    walk(&path, entries);
                }
            }
        }
        let mut entries = Vec::new();
        walk(&self.env.root, &mut entries);
        entries.sort();
        entries
    }
}

/// Chaque chiffre d'octets a son libellé, avant ou après lui, sur sa ligne.
pub fn assert_labelled(output: &str) {
    let units = [" o", " octet", " Kio", " Mio", " Gio", " Tio"];
    let mut figures = 0;
    for line in output.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let mut from = 0;
        let positions: Vec<usize> = (0..words.len().saturating_sub(1))
            .filter(|&at| {
                let next = words[at + 1].trim_end_matches(|c: char| !c.is_alphanumeric());
                words[at].starts_with(|c: char| c.is_ascii_digit())
                    && units.contains(&format!(" {next}").as_str())
            })
            .collect();
        for (n, &at) in positions.iter().enumerate() {
            let end = positions.get(n + 1).copied().unwrap_or(words.len());
            let around = words[from..end].join(" ");
            assert!(
                around.contains("taille") || around.contains("place sur le disque"),
                "chiffre sans libellé : {line}"
            );
            from = at + 1;
            figures += 1;
        }
    }
    assert!(figures > 0, "aucun chiffre :\n{output}");
}

/// Un nom que tous les systèmes acceptent, plein de caractères invisibles : sens
/// d'écriture (U+202E, U+2066 à U+2069), espace sans largeur, trait d'union
/// conditionnel, remplissage coréen, sélecteur de variante et « tag ».
pub const HIDDEN: &str =
    "a\u{202e}b\u{2066}\u{2067}\u{2068}\u{2069}c\u{200b}d\u{ad}e\u{3164}f\u{fe0f}g\u{e0041}.tmp";
/// Le même, tel qu'il doit être affiché.
pub const SHOWN: &str =
    r"a\u{202e}b\u{2066}\u{2067}\u{2068}\u{2069}c\u{200b}d\u{ad}e\u{3164}f\u{fe0f}g\u{e0041}.tmp";

/// Un des caractères invisibles de `HIDDEN`, ou un contrôle autre que la fin de ligne.
pub fn invisible(c: char) -> bool {
    (!c.is_ascii() && HIDDEN.contains(c)) || (c.is_control() && c != '\n')
}

/// Le nom est cité, et la sortie n'a plus aucun caractère invisible.
pub fn assert_all_visible(output: &str) {
    assert!(output.contains(SHOWN), "{output:?}");
    assert!(!output.contains(invisible), "{output:?}");
}
