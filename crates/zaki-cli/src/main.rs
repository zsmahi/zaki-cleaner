//! `zaki` : `scan` simule, `clean` met en quarantaine après confirmation,
//! `quarantine` liste, `restore` remet en place. Rien n'est jamais supprimé.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use zaki_application::{builtin_rules, scan};
use zaki_cli::{clean, render, restore};
use zaki_infra::{FsQuarantine, StdFileSystem, SystemEnvironment};

const USAGE: &str = "Usage : zaki scan [--json]
        zaki clean
        zaki quarantine
        zaki restore <exécution> [<élément>…]
  scan        liste ce qu'un nettoyage proposerait, sans rien modifier
  --json      sortie JSON
  clean       met en quarantaine ce que le scan propose, après la réponse « oui »
  quarantine  liste les exécutions et l'état de leurs éléments
  restore     remet à leur place les éléments d'une exécution, tous ou ceux nommés
";

enum Command {
    Scan { json: bool },
    Clean,
    Quarantine,
    Restore { execution: String, items: Vec<u64> },
}

/// Tout argument inattendu, non Unicode ou non numérique donne l'usage. Un
/// nombre s'écrit en chiffres seuls, sans zéro en tête : comme les noms des
/// exécutions et des éléments.
fn parse(args: &[OsString]) -> Option<Command> {
    let args: Vec<&str> = args.iter().map(|arg| arg.to_str()).collect::<Option<_>>()?;
    let number = |arg: &str| -> Option<u64> {
        let canonical = !arg.is_empty()
            && arg.bytes().all(|b| b.is_ascii_digit())
            && (arg == "0" || !arg.starts_with('0'));
        canonical.then(|| arg.parse().ok())?
    };
    match args.as_slice() {
        ["scan"] => Some(Command::Scan { json: false }),
        ["scan", "--json"] => Some(Command::Scan { json: true }),
        ["clean"] => Some(Command::Clean),
        ["quarantine"] => Some(Command::Quarantine),
        ["restore", execution, items @ ..] => {
            number(execution)?;
            Some(Command::Restore {
                execution: (*execution).to_owned(),
                items: items
                    .iter()
                    .map(|item| number(item))
                    .collect::<Option<_>>()?,
            })
        }
        _ => None,
    }
}

fn main() -> ExitCode {
    // args_os : un argument non Unicode donne l'usage, jamais une panique.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(command) = parse(&args) else {
        complain(USAGE);
        return ExitCode::from(2);
    };
    let env = SystemEnvironment::new();
    let mut stdout = std::io::stdout().lock();
    let code = match command {
        Command::Scan { json } => return scan_command(json),
        Command::Clean => clean::run(
            &env,
            &StdFileSystem,
            &FsQuarantine,
            &mut std::io::stdin().lock(),
            &mut stdout,
        ),
        Command::Quarantine => restore::quarantine(&env, &FsQuarantine, &mut stdout),
        Command::Restore { execution, items } => {
            let items = (!items.is_empty()).then_some(items.as_slice());
            restore::run(&execution, items, &env, &FsQuarantine, &mut stdout)
        }
    };
    ExitCode::from(code)
}

fn scan_command(json: bool) -> ExitCode {
    let rules = match builtin_rules() {
        Ok(rules) => rules,
        Err(error) => {
            complain(&format!("{}\n", render::rule_error(&error)));
            return ExitCode::from(1);
        }
    };
    let report = scan(&rules, &SystemEnvironment::new(), &StdFileSystem);
    let output = if json {
        match render::json(&report, &rules) {
            Ok(output) => output,
            Err(error) => {
                complain(&format!("Sortie JSON impossible : {error}\n"));
                return ExitCode::from(1);
            }
        }
    } else {
        render::text(&report, &rules)
    };
    // Pas de `print!` : une sortie fermée (`| head`) donne une erreur, pas une panique.
    if std::io::stdout()
        .lock()
        .write_all(output.as_bytes())
        .is_err()
    {
        return ExitCode::from(1);
    }
    ExitCode::from(render::exit_code(&report))
}

/// Sortie d'erreur sans `eprint!` : fermée, elle est ignorée au lieu de paniquer.
fn complain(message: &str) {
    let _ = std::io::stderr().lock().write_all(message.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(list: &[&str]) -> Option<String> {
        let args: Vec<OsString> = list.iter().map(OsString::from).collect();
        parse(&args).map(|command| match command {
            Command::Scan { json } => format!("scan {json}"),
            Command::Clean => "clean".into(),
            Command::Quarantine => "quarantine".into(),
            Command::Restore { execution, items } => format!("restore {execution} {items:?}"),
        })
    }

    /// Les cas que le test du binaire ne lance pas : un analyseur fautif y
    /// toucherait la vraie quarantaine.
    #[test]
    fn arguments_are_exact() {
        assert_eq!(parsed(&["clean"]).as_deref(), Some("clean"));
        assert_eq!(parsed(&["quarantine"]).as_deref(), Some("quarantine"));
        assert_eq!(parsed(&["restore", "1"]).as_deref(), Some("restore 1 []"));
        assert_eq!(
            parsed(&["restore", "12", "0", "3"]).as_deref(),
            Some("restore 12 [0, 3]")
        );
        for list in [
            &["clean", "--yes"][..],
            &["clean", "oui"],
            &["quarantine", "1"],
            &["restore"],
            &["restore", "x"],
            &["restore", "1", "y"],
            &["restore", "1", "-2"],
            &["restore", "+1"],
            &["restore", "01"],
            &["restore", "1", "00"],
            &["restore", ""],
            &["restore", "99999999999999999999999"],
        ] {
            assert_eq!(parsed(list), None, "{list:?}");
        }
    }
}
