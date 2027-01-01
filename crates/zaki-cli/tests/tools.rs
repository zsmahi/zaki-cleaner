//! Outils en cours d'utilisation : dits avant la question, avec des processus injectés.

#![forbid(unsafe_code)]

use zaki_application::{Environment, prepare, quarantine_volume, rules_for, scan};
use zaki_cli::clean::confirm_and_clean;
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, TWO, bench};

const HELD: &str = "un fichier tenu en écriture restera à sa place.";

/// `zaki clean` avec la règle `temp.user`, comme si elle nommait ces programmes.
fn clean(bench: &Bench, used_by: &[&str], answer: &str) -> (u8, String) {
    let env = &bench.env;
    let mut rules = rules_for(env.platform()).unwrap();
    rules.retain(|rule| rule.id.0 == "temp.user");
    rules[0].used_by = used_by.iter().map(|&name| name.into()).collect();
    let volume = quarantine_volume(env, &FsQuarantine).unwrap();
    let prepared = prepare(&scan(&rules, env, &StdFileSystem), volume).unwrap();
    let mut output = Vec::new();
    let (now, mut answer) = (env.now(), answer.as_bytes());
    let code = confirm_and_clean(
        zaki_application::Lang::Fr,
        prepared,
        &rules,
        env,
        &FsQuarantine,
        now,
        &mut answer,
        &mut output,
    );
    (code, String::from_utf8(output).unwrap())
}

fn running(names: &[&str]) -> Bench {
    let mut bench = bench(&TWO);
    bench.env.processes = Some(names.iter().map(|&name| name.into()).collect());
    bench
}

#[test]
fn running_tool_is_announced_before_question() {
    let bench = running(&["explorer.exe", "node.exe"]);
    let (code, output) = clean(&bench, &["node.exe"], "non\n");
    assert_eq!(code, 4, "{output}");
    let warning = "temp.user : Peut-être en cours d'utilisation : node.exe (1). \
                   Fermez ce qui utilise temp avant de continuer, ou laissez : ";
    let at = output
        .find(&format!("{warning}{HELD}"))
        .unwrap_or_else(|| panic!("{output}"));
    assert!(at < output.find("Tapez").unwrap(), "{output}");
    assert!(!output.contains("explorer"), "{output}");

    // Aucun des programmes nommés, ou une règle qui n'en nomme pas : rien à dire.
    let (_, output) = clean(&bench, &["pip.exe"], "non\n");
    assert!(!output.contains("utilisation"), "{output}");
    let (_, output) = clean(&bench, &[], "non\n");
    assert!(!output.contains("utilisation"), "{output}");
}

/// Au-delà de 50 fichiers, le résumé le dit aussi.
#[test]
fn running_tool_is_announced_in_the_summary() {
    let names: Vec<String> = (0..51).map(|n| format!("{n}.tmp")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let mut bench = bench(&files);
    bench.env.processes = Some(vec!["node.exe".into()]);
    let (code, output) = clean(&bench, &["node.exe"], "non\n");
    assert_eq!(code, 4, "{output}");
    let warning = output.find("      Peut-être en cours d'utilisation : node.exe (1). ");
    assert!(output.contains("  temp.user  51 fichiers"), "{output}");
    assert!(
        warning.is_some() && warning < output.find("Tapez"),
        "{output}"
    );
    bench.env.processes = None;
    let (_, output) = clean(&bench, &["node.exe"], "non\n");
    assert!(output.contains("vérification impossible"), "{output}");
}

#[test]
fn count_per_name() {
    let bench = running(&["node.exe", "dotnet.exe", "node.exe", "xnode.exe"]);
    let (_, output) = clean(&bench, &["dotnet.exe", "node.exe", "nuget.exe"], "non\n");
    assert!(
        output.contains(" : dotnet.exe (1), node.exe (2). "),
        "{output}"
    );
}

#[test]
fn name_ignores_case() {
    let bench = running(&["msbuild.EXE", "MSBUILD.exe"]);
    let (_, output) = clean(&bench, &["MSBuild.exe"], "non\n");
    assert!(output.contains(" : MSBuild.exe (2). "), "{output}");
}

#[test]
fn unreadable_process_list_is_said() {
    let mut bench = bench(&TWO);
    bench.env.processes = None;
    let (_, output) = clean(&bench, &["node.exe"], "non\n");
    let said = "temp.user : Programmes en cours d'utilisation : vérification impossible.";
    assert!(output.contains(said) && output.contains(HELD), "{output}");
    // Inutile pour une règle qui ne nomme aucun programme : rien n'est lu ni dit.
    let (_, output) = clean(&bench, &[], "non\n");
    assert!(!output.contains("impossible"), "{output}");
}

#[test]
fn warning_does_not_refuse() {
    let mut bench = running(&["node.exe"]);
    for unreadable in [false, true] {
        std::fs::write(bench.env.root.join("a.tmp"), b"x").unwrap();
        if unreadable {
            bench.env.processes = None;
        }
        let (code, output) = clean(&bench, &["node.exe"], "oui\n");
        assert_eq!(code, 0, "{output}");
        assert!(!bench.env.root.join("a.tmp").exists());
    }
}

/// Chaque règle du plan a ses programmes ; une règle sans fichier au plan n'en a pas.
#[cfg(windows)]
#[test]
fn only_planned_rules_are_warned_about() {
    let mut bench = running(&["node.exe", "Code.exe", "dotnet.exe"]);
    for file in [
        r"Local\npm-cache\_cacache\a",
        r"Local\NuGet\v3-cache\b",
        // VS Code n'a rien à nettoyer : son dossier est vide.
        r"Roaming\Code\CachedExtensionVSIXs\vide\.",
    ] {
        let path = bench.base.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !file.ends_with('.') {
            std::fs::write(path, b"cache").unwrap();
        }
    }
    bench.env.caches.local = Some(bench.base.join("Local"));
    bench.env.caches.roaming = Some(bench.base.join("Roaming"));
    let (code, output) = bench.answer("non\n");
    assert_eq!(code, 4, "{output}");
    for (rule, tool) in [("npm.cache", "node.exe"), ("nuget.http", "dotnet.exe")] {
        let line = format!("{rule} : Peut-être en cours d'utilisation : {tool} (1). ");
        assert_eq!(output.matches(&line).count(), 1, "{line} : {output}");
    }
    assert_eq!(output.matches("Peut-être").count(), 2, "{output}");
}

/// Un fichier tenu en écriture reste, échec dit, code 3 ; les autres passent.
#[cfg(windows)]
#[test]
fn written_file_stays_in_place() {
    let bench = bench(&TWO);
    let held = bench.env.root.join("a.tmp");
    let _writer = std::fs::File::options().append(true).open(&held).unwrap();
    let (code, output) = clean(&bench, &["node.exe"], "oui\n");
    assert_eq!(code, 3, "{output}");
    assert_eq!(std::fs::read(&held).unwrap(), b"0123456789");
    assert!(output.contains("a.tmp : ÉCHEC, "), "{output}");
    assert!(!bench.env.root.join("sub/b.tmp").exists(), "{output}");
}

/// Un lecteur qui partage tout, comme node, n'empêche pas le déplacement et finit sa
/// lecture ; un lecteur qui ne partage pas l'effacement garde le fichier en place.
#[cfg(windows)]
#[test]
fn file_read_by_sharing_reader() {
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ: u32 = 1;
    let bench = bench(&TWO);
    let (shared, kept) = (
        bench.env.root.join("a.tmp"),
        bench.env.root.join("sub/b.tmp"),
    );
    let mut reader = std::fs::File::open(&shared).unwrap();
    let mut start = [0; 4];
    reader.read_exact(&mut start).unwrap();
    let _strict = std::fs::File::options()
        .read(true)
        .share_mode(SHARE_READ)
        .open(&kept)
        .unwrap();
    let (code, output) = clean(&bench, &[], "oui\n");
    assert_eq!(code, 3, "{output}");
    assert!(!shared.exists() && kept.exists(), "{output}");
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert_eq!((&start, rest.as_str()), (b"0123", "456789"));
}
