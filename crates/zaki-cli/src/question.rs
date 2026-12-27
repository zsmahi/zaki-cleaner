//! La question avant toute action : le plan montré, sa liste complète à la demande,
//! et la seule réponse qui approuve. Partagée par `clean` et `purge`.

use std::io::{BufRead, ErrorKind, Read, Write};

/// Lignes d'une page de la liste.
const PAGE: usize = 100;
const LIST: &str = "liste";

/// Liste complète d'un plan résumé.
pub struct List<'a> {
    /// Règles du plan, chacune acceptée après « liste ».
    pub rules: Vec<&'a str>,
    /// Une ligne par fichier, dans l'ordre d'exécution : tous, ou ceux d'une règle.
    pub lines: &'a dyn Fn(Option<&str>) -> Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Approved,
    /// Refus simple : « non », ligne vide ou fin de l'entrée.
    Abandoned,
    /// Autre chose que le mot attendu : l'utilisateur croit peut-être avoir approuvé.
    NotRecognised,
    /// Le plan n'a pas pu être affiché : rien n'a été lu après.
    NotShown,
}

/// La seule réponse qui approuve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word<'a> {
    /// Au caractère près : ce qui suit est définitif.
    Exact(&'a str),
    /// Majuscules ou minuscules : ce qui suit ne détruit rien (ADR 0001).
    AnyCase(&'a str),
}

impl Word<'_> {
    fn len(self) -> usize {
        let (Self::Exact(word) | Self::AnyCase(word)) = self;
        word.len()
    }

    fn is(self, answer: &str) -> bool {
        match self {
            Self::Exact(word) => answer == word,
            Self::AnyCase(word) => answer.eq_ignore_ascii_case(word),
        }
    }
}

/// Montre `shown`, qui finit par la question, puis lit la réponse. Seul `word`
/// approuve, et seulement ici : jamais depuis une page de la liste.
pub fn ask(
    shown: &dyn Fn() -> String,
    list: Option<&List>,
    word: Word,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Decision {
    let named = list.into_iter().flat_map(|list| &list.rules);
    let longest = named.map(|rule| LIST.len() + 1 + rule.len()).max();
    let longest = longest.unwrap_or(0).max(word.len());
    loop {
        if !show(output, &shown()) {
            return Decision::NotShown;
        }
        let answer = match read_answer(input, longest) {
            Answer::Line(answer) => answer,
            Answer::End => return Decision::Abandoned,
            Answer::Garbled => return Decision::NotRecognised,
        };
        if word.is(&answer) {
            return Decision::Approved;
        }
        let asked = list.and_then(|list| Some((list, listed_rule(&answer, &list.rules)?)));
        let Some((list, rule)) = asked else {
            if answer.is_empty() || answer.eq_ignore_ascii_case("non") {
                return Decision::Abandoned;
            }
            return Decision::NotRecognised;
        };
        if let Some(end) = pages(&(list.lines)(rule), longest, input, output) {
            return end;
        }
    }
}

/// `liste` : `Some(None)` ; `liste <règle>` : `Some(Some(règle))` ; sinon `None`.
fn listed_rule<'a>(answer: &str, rules: &[&'a str]) -> Option<Option<&'a str>> {
    let rest = answer.strip_prefix(LIST)?;
    if rest.is_empty() {
        return Some(None);
    }
    let name = rest.strip_prefix(' ')?;
    rules.iter().find(|rule| **rule == name).copied().map(Some)
}

/// Montre les pages ; `None` : retour à la question. Chaque page, la dernière comprise,
/// attend une réponse : un « oui » tapé ici ne peut pas être lu par la question.
fn pages(
    lines: &[String],
    longest: usize,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Option<Decision> {
    let count = lines.len().div_ceil(PAGE);
    for (index, page) in lines.chunks(PAGE).enumerate() {
        let next = if index + 1 < count {
            "Entrée pour la suite, toute autre réponse pour revenir à la question : "
        } else {
            "Fin de la liste. Entrée pour revenir à la question : "
        };
        let mut text = String::from("\n");
        for line in page {
            text.push_str(&format!("  {line}\n"));
        }
        text.push_str(&format!("Page {} sur {count}. {next}", index + 1));
        if !show(output, &text) {
            return Some(Decision::NotShown);
        }
        match read_answer(input, longest) {
            Answer::End => return Some(Decision::Abandoned),
            Answer::Garbled => return Some(Decision::NotRecognised),
            Answer::Line(answer) if answer.is_empty() => {}
            Answer::Line(_) => break,
        }
    }
    // La question reprend sur sa propre ligne, même si l'entrée n'est pas un clavier.
    show(output, "\n")
        .then_some(())
        .map_or(Some(Decision::NotShown), |()| None)
}

/// Écrit et vidé vers le terminal avant toute lecture.
fn show(output: &mut dyn Write, text: &str) -> bool {
    let written = output.write_all(text.as_bytes());
    written.and_then(|()| output.flush()).is_ok()
}

enum Answer {
    /// Sans sa fin de ligne.
    Line(String),
    /// Fin de l'entrée, ou entrée illisible.
    End,
    /// Trop longue, ou pas du texte. Lue en partie : son reste passerait pour la réponse
    /// suivante, plus rien n'est lu.
    Garbled,
}

fn read_answer(input: &mut dyn BufRead, longest: usize) -> Answer {
    // « \r\n » et un caractère de plus : une longue entrée n'est pas lue en entier.
    let bound = longest + 3;
    let mut line = String::new();
    let read = match input.take(bound as u64).read_line(&mut line) {
        Ok(read) => read,
        // La borne peut couper un caractère accentué en deux.
        Err(error) if error.kind() == ErrorKind::InvalidData => return Answer::Garbled,
        Err(_) => return Answer::End,
    };
    match line.strip_suffix('\n') {
        Some(answer) => Answer::Line(answer.strip_suffix('\r').unwrap_or(answer).to_owned()),
        None if read == 0 => Answer::End,
        None if read == bound => Answer::Garbled,
        None => Answer::Line(line),
    }
}
