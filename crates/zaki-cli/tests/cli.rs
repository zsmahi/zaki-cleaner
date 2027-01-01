//! Tests du binaire `zaki`. Chaque test n'écrit que dans son dossier `tempfile`.
//!
//! Sous Windows, le vrai binaire parcourt les vrais caches de développement : ces
//! tests y sont ignorés, et la CI les lance sur son runner jetable (`--include-ignored`).

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Le vrai binaire. Sous Windows, refuse de se lancer hors du runner jetable, même
/// avec `--include-ignored`.
fn zaki() -> Command {
    let is = |name: &str, expected: &str| std::env::var(name).is_ok_and(|value| value == expected);
    let runner = is("GITHUB_ACTIONS", "true") && is("RUNNER_ENVIRONMENT", "github-hosted");
    assert!(
        cfg!(not(windows)) || runner,
        "refusé : lirait les vrais caches de cette machine"
    );
    let mut zaki = Command::new(env!("CARGO_BIN_EXE_zaki"));
    zaki.args(["--lang", "fr"]);
    zaki
}

/// `zaki` avec `TMP`, `TEMP` et `TMPDIR` redirigés vers `temp`.
fn zaki_in(temp: &Path, args: &[OsString]) -> Output {
    zaki()
        .args(args)
        .env("TMP", temp)
        .env("TEMP", temp)
        .env("TMPDIR", temp)
        .output()
        .unwrap()
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn assert_usage(output: &Output) {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Usage : zaki scan [--json]"), "{stderr}");
}

/// Sans scan : rien sur la sortie standard, pas même le refus de la racine. Un
/// usage invalide de `clean` ou `restore` ne va pas plus loin que la lecture
/// des arguments ; les cas plus proches d'une vraie commande sont éprouvés sur
/// l'analyseur seul (`arguments_are_exact`), jamais sur le vrai système.
#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn unknown_command_prints_usage() {
    let dir = tempfile::tempdir().unwrap();
    for list in [
        &[][..],
        &["frobnicate"],
        &["scan", "--jsno"],
        &["scan", "--json", "x"],
        &["clean", "--yes"],
        &["restore"],
        &["restore", "x", "y"],
        &["purge"],
        &["purge", "x", "y"],
    ] {
        assert_usage(&zaki_in(dir.path(), &args(list)));
    }
}

#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn non_unicode_argument_prints_usage() {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let bad = {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::OsStr::from_bytes(b"--\xff").to_owned()
    };
    #[cfg(windows)]
    let bad = {
        use std::os::windows::ffi::OsStringExt;
        // Demi-paire de substitution seule : UTF-16 invalide.
        OsString::from_wide(&[0x2D, 0x2D, 0xD800])
    };
    assert!(bad.to_str().is_none());
    assert_usage(&zaki_in(dir.path(), &[OsString::from("scan"), bad.clone()]));
    assert_usage(&zaki_in(dir.path(), &[bad]));
}

/// `(chemin, taille, date de modification)` de tout l'arbre, sans suivre de lien.
fn snapshot(dir: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let metadata = fs::symlink_metadata(&path).unwrap();
        entries.push((path.clone(), metadata.len(), metadata.modified().unwrap()));
        if metadata.is_dir() {
            entries.extend(snapshot(&path));
        }
    }
    entries.sort();
    entries
}

/// Arbre du test : deux fichiers datés de 30 jours, dont un dans un sous-dossier.
/// Sous Windows, la date de création recule aussi : ce sont alors de vrais constats.
/// Sous Unix, la date de changement (`ctime`) ne se recule pas : aucun constat.
fn old_tree(dir: &Path) {
    let month_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    fs::create_dir(dir.join("sub")).unwrap();
    for path in [dir.join("old.tmp"), dir.join("sub").join("old.log")] {
        fs::write(&path, b"zaki").unwrap();
        let times = fs::FileTimes::new().set_modified(month_ago);
        #[cfg(windows)]
        let times = std::os::windows::fs::FileTimesExt::set_created(times, month_ago);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(times)
            .unwrap();
    }
}

#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn refuses_unlisted_temp() {
    let dir = tempfile::tempdir().unwrap();
    old_tree(dir.path());
    let before = snapshot(dir.path());
    for list in [&["scan"][..], &["scan", "--json"]] {
        let output = zaki_in(dir.path(), &args(list));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let expected = if list.len() == 1 {
            "racine non autorisée"
        } else {
            "root_not_allowed"
        };
        assert!(stdout.contains(expected), "{stdout}");
    }
    assert_eq!(snapshot(dir.path()), before);
}

/// Chemins de l'arbre du test parmi les constats JSON.
fn findings_under(stdout: &[u8], dir: &Path) -> Vec<String> {
    let canonical = fs::canonicalize(dir).unwrap();
    let text = canonical.to_string_lossy();
    let prefix = text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned();
    let value: serde_json::Value = serde_json::from_slice(stdout).unwrap();
    value["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["path"].as_str())
        .filter(|path| path.starts_with(&prefix))
        .map(str::to_owned)
        .collect()
}

/// Vrai scan du dossier temporaire, non redirigé ; seul l'arbre du test, créé dedans,
/// est examiné : chemins, tailles et dates inchangés. Sous Windows, ses deux fichiers
/// sont de vrais constats, listés à l'identique par deux exécutions.
/// Échoue si `TMP`, `TEMP` ou `TMPDIR` sont redirigés (session Bureau à distance comprise).
#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn scan_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    old_tree(dir.path());
    let before = snapshot(dir.path());
    let mut listed = Vec::new();
    for list in [&["scan"][..], &["scan", "--json"], &["scan", "--json"]] {
        let output = zaki().args(list).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert_eq!(snapshot(dir.path()), before);
        if list.len() == 2 {
            listed.push(findings_under(&output.stdout, dir.path()));
        }
    }
    assert_eq!(listed[0], listed[1]);
    let expected = if cfg!(windows) { 2 } else { 0 };
    assert_eq!(listed[0].len(), expected, "{listed:?}");
}

/// Une seule variable redirigée, celle que lit le système : `TMP` sous Windows,
/// `TMPDIR` sous Unix. Refus et code 1, sans parcours.
#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn refuses_single_redirected_variable() {
    let dir = tempfile::tempdir().unwrap();
    old_tree(dir.path());
    let before = snapshot(dir.path());
    let variable = if cfg!(windows) { "TMP" } else { "TMPDIR" };
    let output = zaki()
        .arg("scan")
        .env(variable, dir.path())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("racine non autorisée"));
    assert_eq!(snapshot(dir.path()), before);
}

/// Dossier redirigé : le vrai dossier temporaire change entre deux exécutions
/// (tests en parallèle), celui du test non.
#[test]
#[cfg_attr(windows, ignore = "lit les vrais caches : runner de la CI seulement")]
fn same_output_twice() {
    let dir = tempfile::tempdir().unwrap();
    old_tree(dir.path());
    for list in [&["scan"][..], &["scan", "--json"]] {
        let first = zaki_in(dir.path(), &args(list));
        let second = zaki_in(dir.path(), &args(list));
        assert!(!first.stdout.is_empty());
        assert_eq!(first.stdout, second.stdout);
        assert_eq!(first.status.code(), second.status.code());
    }
}
