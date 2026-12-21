//! `zaki scan [--json]` : simulation en lecture seule, rien n'est modifié.

#![forbid(unsafe_code)]

mod render;

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use zaki_application::{builtin_rules, scan};
use zaki_infra::{StdFileSystem, SystemEnvironment};

const USAGE: &str = "Usage : zaki scan [--json]
  scan     liste ce qu'un nettoyage proposerait, sans rien modifier
  --json   sortie JSON
";

fn main() -> ExitCode {
    // args_os : un argument non Unicode donne l'usage, jamais une panique.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let json = match args.as_slice() {
        [command] if command == "scan" => false,
        [command, option] if command == "scan" && option == "--json" => true,
        _ => {
            complain(USAGE);
            return ExitCode::from(2);
        }
    };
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
