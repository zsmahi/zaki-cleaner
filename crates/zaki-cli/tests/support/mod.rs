#![allow(dead_code)] // chaque fichier de test n'en utilise qu'une partie

//! Environnement des tests en process : racine, dossier personnel et quarantaine
//! dans le dossier temporaire du test ; le reste vient du vrai système, sauf
//! l'heure, avancée de 30 jours pour vieillir les fichiers sans attendre.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use zaki_application::{Environment, QuarantineRefused, ScanIssue};
use zaki_domain::{InvalidProtectedPath, Platform, ProtectedPaths, RootVar};

pub struct TestEnvironment {
    pub root: PathBuf,
    pub home: PathBuf,
    system: zaki_infra::SystemEnvironment,
}

impl TestEnvironment {
    /// Racine `base/root`, dossier personnel `base/home`, quarantaine dessous.
    pub fn new(base: &Path) -> Self {
        Self {
            root: base.join("root"),
            home: base.join("home"),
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
    fn resolve(&self, _var: RootVar) -> Result<PathBuf, ScanIssue> {
        Ok(self.root.clone())
    }
    fn allowed_roots(&self, _var: RootVar) -> Vec<PathBuf> {
        vec![self.root.clone()]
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
        let mut output = Vec::new();
        let code = zaki_cli::clean::run(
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
