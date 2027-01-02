//! `zaki` : `scan` simule, `clean` met en quarantaine après confirmation,
//! `quarantine` liste, `restore` remet en place, `purge` détruit
//! définitivement des fichiers en quarantaine, après confirmation.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::Write;
use std::process::ExitCode;

use zaki_application::{Environment, Lang, Selector, rules_for, scan, tr};
use zaki_cli::question::{Word, list_word};
use zaki_cli::{clean, purge, render, restore};
use zaki_infra::{FsQuarantine, StdFileSystem, SystemEnvironment, system_language};

/// Les mots annoncés sont ceux que la question attend.
fn usage(lang: Lang) -> String {
    let (yes, delete) = (Word::quarantine(lang), Word::purge(lang));
    let (yes, delete, list) = (yes.text(), delete.text(), list_word(lang));
    tr!(
        lang,
        "Usage : zaki scan [--json]
        zaki clean [<règle>…]
        zaki quarantine [<exécution>]
        zaki restore <exécution> [<élément>…]
        zaki purge <exécution> [<élément>…]
  scan        liste ce qu'un nettoyage proposerait, sans rien modifier
  --json      sortie JSON
  --lang      fr ou en, avant la commande (zaki --lang en scan) ; sans elle, la langue
              du système
  clean       met en quarantaine ce que le scan propose, après la réponse « {yes} »,
              en majuscules ou en minuscules ;
              toutes les règles, navigateurs compris, ou celles nommées (par
              exemple npm.cache) ; les modèles d'IA seulement s'ils sont nommés
              (huggingface.models, whisper.models)
              Au-delà de 50 fichiers, un résumé par règle ; la réponse « {list} » les
              montre tous, sans rien approuver
  quarantine  liste les exécutions, leur durée, leur place sur le disque et leurs
              éléments résumés par règle ; d'une seule exécution, chaque élément
              et son numéro
  restore     remet à leur place les éléments d'une exécution, tous ou ceux nommés
  purge       détruit DÉFINITIVEMENT des fichiers en quarantaine, tous ceux d'une
              exécution ou ceux nommés, après la réponse « {delete} »,
              exactement
Un élément se désigne par son numéro (12), une plage (100-250) ou une règle
(pip.http) ; une plage et une règle ne prennent que ce qui est en quarantaine.
Un cache déplacé par une variable d'environnement est écarté et signalé. Un cache
déplacé par .npmrc, pip.ini ou une option de VS Code n'est pas vu : seul son ancien
dossier par défaut est examiné.
Navigateurs (Chrome, Edge, Brave, Opera, Vivaldi) : tout leur cache est pris, même
récent, si le navigateur est fermé ; sinon il est écarté et signalé. Il se remet en
place par dossier entier, en général avant de rouvrir le navigateur. Un cache déplacé
par un réglage, une option de lancement ou une stratégie d'entreprise n'est pas
cherché, ni les versions Beta, Dev et Canary ; l'une d'elles ouverte fait quand même
écarter le navigateur.
",
        "Usage: zaki scan [--json]
       zaki clean [<rule>…]
       zaki quarantine [<run>]
       zaki restore <run> [<item>…]
       zaki purge <run> [<item>…]
  scan        lists what a cleanup would propose, without changing anything
  --json      JSON output
  --lang      fr or en, before the command (zaki --lang fr scan); without it, the
              language of the system
  clean       quarantines what the scan proposes, after the answer “{yes}”,
              in upper or lower case;
              every rule, browsers included, or those named (for
              example npm.cache); AI models only if they are named
              (huggingface.models, whisper.models)
              Beyond 50 files, a summary per rule; the answer “{list}” shows
              them all, without approving anything
  quarantine  lists the runs, their age, their space on disk and their
              items summed up per rule; for a single run, each item
              and its number
  restore     puts the items of a run back in place, all or those named
  purge       destroys files in quarantine PERMANENTLY, all those of a
              run or those named, after the answer “{delete}”,
              exactly
An item is named by its number (12), a range (100-250) or a rule
(pip.http); a range and a rule only take what is in quarantine.
A cache moved by an environment variable is skipped and reported. A cache
moved by .npmrc, pip.ini or a VS Code option is not seen: only its former
default folder is examined.
Browsers (Chrome, Edge, Brave, Opera, Vivaldi): their whole cache is taken, even
recent files, if the browser is closed; otherwise it is skipped and reported. It is
put back as a whole folder, usually before the browser is opened again. A cache moved
by a setting, a launch option or a company policy is not
looked for, nor are Beta, Dev and Canary versions; one of them being open still
makes Zaki skip the browser.
"
    )
}

enum Command {
    Scan {
        json: bool,
    },
    Clean {
        rules: Vec<String>,
    },
    Quarantine {
        execution: Option<String>,
    },
    Restore {
        execution: String,
        items: Vec<Selector>,
    },
    Purge {
        execution: String,
        items: Vec<Selector>,
    },
}

/// `--lang fr` ou `--lang en`, avant la commande, et le reste ; sans elle, `system`. Toute autre
/// valeur : `None`.
fn language(args: &[OsString], system: Lang) -> Option<(Lang, &[OsString])> {
    match args {
        [option, value, rest @ ..] if option == "--lang" => match value.to_str() {
            Some("fr") => Some((Lang::Fr, rest)),
            Some("en") => Some((Lang::En, rest)),
            _ => None,
        },
        _ => Some((system, args)),
    }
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
        // Un nom de règle contient un point : ni une option, ni un mot de réponse.
        ["clean", rules @ ..] => rules
            .iter()
            .all(|rule| rule.contains('.') && !rule.starts_with('-'))
            .then(|| Command::Clean {
                rules: rules.iter().map(|&rule| rule.into()).collect(),
            }),
        ["quarantine"] => Some(Command::Quarantine { execution: None }),
        ["quarantine", execution] => {
            number(execution)?;
            let execution = Some((*execution).to_owned());
            Some(Command::Quarantine { execution })
        }
        [command @ ("restore" | "purge"), execution, items @ ..] => {
            number(execution)?;
            let execution = (*execution).to_owned();
            // Une règle contient un point ; un numéro et une plage, jamais.
            let selector = |item: &&str| {
                if item.contains('.') && !item.starts_with('-') {
                    Some(Selector::Rule((*item).to_owned()))
                } else if let Some((first, last)) = item.split_once('-') {
                    Some(Selector::Range(number(first)?, number(last)?))
                } else {
                    number(item).map(Selector::Item)
                }
            };
            let items = items.iter().map(selector).collect::<Option<_>>()?;
            Some(match *command {
                "purge" => Command::Purge { execution, items },
                "restore" => Command::Restore { execution, items },
                _ => return None,
            })
        }
        _ => None,
    }
}

fn main() -> ExitCode {
    // args_os : un argument non Unicode donne l'usage, jamais une panique.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let system = system_language();
    let (lang, args) = language(&args, system).unwrap_or((system, &[]));
    let Some(command) = parse(args) else {
        complain(&usage(lang));
        return ExitCode::from(2);
    };
    let env = SystemEnvironment::new();
    let mut stdout = std::io::stdout().lock();
    let code = match command {
        Command::Scan { json } => return scan_command(lang, json),
        Command::Clean { rules } => clean::run(
            lang,
            &rules,
            &env,
            &StdFileSystem,
            &FsQuarantine,
            &mut std::io::stdin().lock(),
            &mut stdout,
        ),
        Command::Quarantine { execution: None } => {
            restore::quarantine(lang, &env, &FsQuarantine, &mut stdout)
        }
        Command::Quarantine {
            execution: Some(execution),
        } => restore::quarantine_execution(lang, &execution, &env, &FsQuarantine, &mut stdout),
        Command::Restore { execution, items } => {
            let items = (!items.is_empty()).then_some(items.as_slice());
            restore::run(lang, &execution, items, &env, &FsQuarantine, &mut stdout)
        }
        Command::Purge { execution, items } => purge::run(
            lang,
            &execution,
            (!items.is_empty()).then_some(items.as_slice()),
            &env,
            &FsQuarantine,
            &mut std::io::stdin().lock(),
            &mut stdout,
        ),
    };
    ExitCode::from(code)
}

fn scan_command(lang: Lang, json: bool) -> ExitCode {
    let env = SystemEnvironment::new();
    let rules = match rules_for(env.platform()) {
        Ok(rules) => rules,
        Err(error) => {
            complain(&format!("{}\n", render::rule_error(lang, &error)));
            return ExitCode::from(1);
        }
    };
    let report = scan(&rules, &env, &StdFileSystem);
    let output = if json {
        match render::json(lang, &report, &rules) {
            Ok(output) => output,
            Err(error) => {
                complain(&tr!(
                    lang,
                    "Sortie JSON impossible : {error}\n",
                    "JSON output failed: {error}\n"
                ));
                return ExitCode::from(1);
            }
        }
    } else {
        render::text(lang, &report, &rules)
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
            Command::Clean { rules } if rules.is_empty() => "clean".into(),
            Command::Clean { rules } => format!("clean {rules:?}"),
            Command::Quarantine { execution: None } => "quarantine".into(),
            Command::Quarantine {
                execution: Some(execution),
            } => format!("quarantine {execution}"),
            Command::Restore { execution, items } => format!("restore {execution} {items:?}"),
            Command::Purge { execution, items } => format!("purge {execution} {items:?}"),
        })
    }

    #[test]
    fn language_comes_before_the_command() {
        let read = |list: &[&str]| {
            let args: Vec<OsString> = list.iter().map(OsString::from).collect();
            language(&args, Lang::En).map(|(lang, rest)| (lang, rest.len()))
        };
        assert_eq!(read(&["scan"]), Some((Lang::En, 1)));
        assert_eq!(read(&["--lang", "fr", "scan"]), Some((Lang::Fr, 1)));
        assert_eq!(read(&["--lang", "en", "purge", "1"]), Some((Lang::En, 2)));
        for value in ["de", "FR", "fr-FR", "", "scan"] {
            assert_eq!(read(&["--lang", value, "scan"]), None, "{value}");
        }
        // Seule, répétée ou après la commande : ce reste n'est pas une commande.
        for list in [
            &["--lang"][..],
            &["--lang", "fr"],
            &["--lang", "fr", "--lang", "en", "scan"],
            &["scan", "--lang", "fr"],
        ] {
            let args: Vec<OsString> = list.iter().map(OsString::from).collect();
            let (_, rest) = language(&args, Lang::En).unwrap();
            assert!(parse(rest).is_none(), "{list:?}");
        }
    }

    #[test]
    fn usage_announces_the_expected_words() {
        let (fr, en) = (usage(Lang::Fr), usage(Lang::En));
        for word in ["« oui »", "« purger »", "« liste »"] {
            assert!(fr.contains(word), "{fr}");
        }
        for word in ["“yes”", "“delete”", "“list”"] {
            assert!(en.contains(word), "{en}");
        }
    }

    /// Les cas que le test du binaire ne lance pas : un analyseur fautif y
    /// toucherait la vraie quarantaine.
    #[test]
    fn arguments_are_exact() {
        assert_eq!(parsed(&["clean"]).as_deref(), Some("clean"));
        assert_eq!(
            parsed(&["clean", "npm.cache", "pip.http"]).as_deref(),
            Some(r#"clean ["npm.cache", "pip.http"]"#)
        );
        assert_eq!(parsed(&["quarantine"]).as_deref(), Some("quarantine"));
        assert_eq!(
            parsed(&["quarantine", "1"]).as_deref(),
            Some("quarantine 1")
        );
        assert_eq!(parsed(&["restore", "1"]).as_deref(), Some("restore 1 []"));
        assert_eq!(
            parsed(&["restore", "12", "0", "3"]).as_deref(),
            Some("restore 12 [Item(0), Item(3)]")
        );
        assert_eq!(parsed(&["purge", "1"]).as_deref(), Some("purge 1 []"));
        assert_eq!(
            parsed(&["purge", "1", "2"]).as_deref(),
            Some("purge 1 [Item(2)]")
        );
        assert_eq!(
            parsed(&["purge", "4", "12", "100-250", "pip.http"]).as_deref(),
            Some(r#"purge 4 [Item(12), Range(100, 250), Rule("pip.http")]"#)
        );
        assert_eq!(
            parsed(&["restore", "4", "0-18446744073709551615"]).as_deref(),
            Some("restore 4 [Range(0, 18446744073709551615)]")
        );
        for list in [
            &["clean", "--yes"][..],
            &["clean", "oui"],
            &["clean", "npm.cache", "--yes"],
            &["clean", "--rule=npm.cache"],
            &["clean", ""],
            &["quarantine", "01"],
            &["quarantine", "x"],
            &["quarantine", "1", "2"],
            &["restore"],
            &["restore", "x"],
            &["restore", "1", "y"],
            &["restore", "1", "-2"],
            &["restore", "+1"],
            &["restore", "01"],
            &["restore", "1", "00"],
            &["restore", ""],
            &["restore", "99999999999999999999999"],
            &["purge"],
            &["purge", "x"],
            &["purge", "01"],
            &["purge", "1", "--yes"],
            &["purge", "1", "purger"],
            &["purge", "--all"],
            &["purge", "1", "1-"],
            &["purge", "1", "-"],
            &["purge", "1", "1-2-3"],
            &["purge", "1", "01-3"],
            &["purge", "1", "1-+3"],
            &["purge", "1", "1-18446744073709551616"],
            &["purge", "1", "--rule=pip.http"],
            &["purge", "1", "pip"],
            &["purge", "1", "*"],
        ] {
            assert_eq!(parsed(list), None, "{list:?}");
        }
    }
}
