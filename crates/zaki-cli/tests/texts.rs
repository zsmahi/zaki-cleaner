//! Garde des textes : chaque phrase montrée est écrite en français et en anglais, ensemble
//! (plan v0.5). Une phrase ailleurs est refusée, et une paire ne mélange pas les deux langues.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

#[path = "support/source.rs"]
mod source;
use source::{code_and_strings, line_of, production_code, sources, workspace};

/// Une phrase et sa traduction, et l'endroit où elles sont écrites.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Pair {
    place: String,
    fr: String,
    en: String,
}

/// Ce qu'une source contient : ses paires, et les phrases écrites hors d'une paire.
#[derive(Default)]
struct Found {
    pairs: Vec<Pair>,
    strays: Vec<(usize, String)>,
    /// Langue choisie en dur : le reste du texte ne suivrait plus celle de l'utilisateur.
    fixed: Vec<usize>,
}

/// Ce qui n'est pas montré : message d'un arrêt que Zaki ne prévoit pas, raison d'un `#[expect]`.
const NOT_SHOWN: [&str; 6] = [
    "expect(",
    "expect_err(",
    "panic!(",
    "assert!(",
    "assert_eq!(",
    "unreachable!(",
];

/// Une phrase : une lettre accentuée ou un guillemet français, ou deux mots séparés.
fn is_sentence(text: &str) -> bool {
    let letters = |word: &&str| word.chars().filter(|c| c.is_alphabetic()).count() > 1;
    text.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
        || text.contains(['«', '“', '’', '…'])
        || without_values(text)
            .split_whitespace()
            .filter(letters)
            .count()
            > 1
}

/// Sans les valeurs (`{size}`) ni les échappements (`\n`).
fn without_values(text: &str) -> String {
    let mut kept = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ if depth == 0 => kept.push(c),
            _ => {}
        }
    }
    kept
}

/// Le texte écrit entre guillemets, comme il se lira. Une valeur garde ses accolades.
fn read(literal: &str) -> String {
    let inner = literal
        .trim_start_matches(['b', 'r', '#'])
        .trim_end_matches('#');
    let inner = &inner[1..inner.len() - 1];
    let mut text = String::new();
    let mut rest = inner;
    while let Some(at) = rest.find('\\') {
        text.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(next) = rest.strip_prefix('\n') {
            rest = next.trim_start(); // suite à la ligne
        } else if let Some(next) = rest.strip_prefix('n') {
            text.push(' ');
            rest = next;
        } else if let Some(next) = rest.strip_prefix("u{") {
            let (code, next) = next.split_once('}').unwrap();
            text.extend(u32::from_str_radix(code, 16).ok().and_then(char::from_u32));
            rest = next;
        } else {
            let mut chars = rest.chars();
            text.extend(chars.next());
            rest = chars.as_str();
        }
    }
    text + rest
}

/// Une parenthèse, un crochet ou une accolade encore ouverts, et les chaînes vues dedans.
struct Group {
    at: usize,
    strings: Vec<usize>,
}

fn examine(source: &str) -> Found {
    let (mut code, strings) = code_and_strings(source);
    // Chaque chaîne laisse un guillemet à sa place : celles des tests s'effacent avec eux.
    for (at, _) in &strings {
        code.replace_range(*at..at + 1, "\"");
    }
    let code = production_code(&code, &mut BTreeMap::new());
    let strings: BTreeMap<usize, &str> = strings.into_iter().collect();
    let mut found = Found::default();
    let mut open = vec![Group {
        at: 0,
        strings: Vec::new(),
    }];
    for (at, c) in code.char_indices() {
        match c {
            '"' => open.last_mut().unwrap().strings.push(at),
            '(' | '[' | '{' => open.push(Group {
                at,
                strings: Vec::new(),
            }),
            ')' | ']' | '}' => {
                let group = open.pop().unwrap();
                let hidden = NOT_SHOWN.iter().any(|call| {
                    (open.iter().chain([&group])).any(|g| code[..=g.at].ends_with(call))
                });
                close(&code, &strings, &group, at, hidden, &mut found);
            }
            _ => {}
        }
    }
    let end = code.len();
    close(&code, &strings, &open[0], end, false, &mut found);
    found.fixed = ["Lang::Fr", "Lang::En"]
        .into_iter()
        .flat_map(|fixed| code.match_indices(fixed).map(|(at, _)| line_of(&code, at)))
        .collect();
    found
}

/// Range les chaînes d'un groupe qui se ferme : des paires, ou des phrases égarées.
fn close(
    code: &str,
    strings: &BTreeMap<usize, &str>,
    group: &Group,
    end: usize,
    hidden: bool,
    found: &mut Found,
) {
    let text = |at: &usize| read(strings[at]);
    let before = code[..group.at].trim_end();
    let inside = code.get(group.at + 1..end).unwrap_or_default();
    let only_strings = inside
        .chars()
        .all(|c| c == '"' || c == ',' || c.is_whitespace());
    let mut pair = |fr: &usize, en: &usize| {
        found.pairs.push(Pair {
            place: line_of(code, *fr).to_string(),
            fr: text(fr),
            en: text(en),
        });
    };
    let rest = match group.strings.as_slice() {
        [fr, en, rest @ ..] if before.ends_with("tr!") => {
            pair(fr, en);
            rest
        }
        // `[français, anglais]` : deux chaînes, rien d'autre.
        [fr, en] if code[group.at..].starts_with('[') && only_strings => {
            pair(fr, en);
            &[]
        }
        all if before.ends_with("texts!") => {
            for text in all.chunks(3) {
                pair(&text[1], &text[2]);
            }
            &[]
        }
        all => all,
    };
    for at in rest {
        let reason = code[..*at].trim_end().ends_with("reason =");
        if !hidden && !reason && is_sentence(&text(at)) {
            found.strays.push((line_of(code, *at), text(at)));
        }
    }
}

/// Le chemin depuis la racine du projet, comme dans un message d'erreur.
fn shown(file: &Path) -> String {
    let file = file.strip_prefix(workspace()).unwrap();
    file.to_string_lossy().replace('\\', "/")
}

/// Phrases hors d'une paire, nommées une à une : noms propres, chemins, format du journal.
const ALLOWED: [(&str, &str); 24] = [
    ("crates/zaki-cli/build.rs", "Zakaria Smahi"),
    ("crates/zaki-cli/build.rs", "Zaki Cleaner"),
    // Propriétés du fichier sous Windows : une seule langue possible par fichier.
    (
        "crates/zaki-cli/build.rs",
        "Zaki Cleaner, ligne de commande",
    ),
    ("crates/zaki-cli/src/render.rs", ", …"),
    ("crates/zaki-desktop/src/lib.rs", "Zaki Cleaner"),
    // Jamais montré : la fenêtre dit alors quoi installer.
    ("crates/zaki-desktop/src/lib.rs", "WebView2 absent"),
    ("crates/zaki-desktop/src/words.rs", "VS Code"),
    // Un numéro d'erreur, écrit par Rust de la même façon dans toutes les langues.
    ("crates/zaki-domain/src/detail.rs", " (os error {code})"),
    ("crates/zaki-domain/src/detail.rs", " (os error "),
    // Jamais montré : chaque appelant le remplace par une phrase traduite.
    (
        "crates/zaki-domain/src/protected.rs",
        "chemin protégé invalide : {}",
    ),
    ("crates/zaki-infra/src/cache_roots.rs", "User Data"),
    ("crates/zaki-infra/src/cache_roots.rs", "Code Cache"),
    ("crates/zaki-infra/src/env.rs", "Program Files"),
    ("crates/zaki-infra/src/env.rs", "Program Files (x86)"),
    (
        "crates/zaki-infra/src/journal_file.rs",
        "renommage impossible ({reason:?})",
    ),
    (
        "crates/zaki-infra/src/journal_file.rs",
        "NTSTATUS inattendu : 0x",
    ),
    ("crates/zaki-infra/src/profiles.rs", "Local State"),
    // Écrits dans les deux langues, pour être trouvés même par erreur.
    ("crates/zaki-desktop/ui/index.html", "Zaki Cleaner"),
    ("crates/zaki-desktop/ui/index.html", "Français"),
    ("crates/zaki-desktop/ui/index.html", "English"),
    ("crates/zaki-desktop/ui/index.html", "Langue / Language"),
    ("crates/zaki-desktop/ui/app.js", "use strict"),
    ("crates/zaki-desktop/ui/app.js", "nav button"),
    (
        "crates/zaki-desktop/ui/app.js",
        "size-{data.rule} about-{data.rule}",
    ),
];

/// Seuls endroits où une langue est nommée : son choix, ses règles d'écriture, et le journal,
/// toujours en français.
const NAMES_A_LANGUAGE: [(&str, usize); 6] = [
    ("crates/zaki-application/src/lang.rs", 2),
    ("crates/zaki-application/src/text.rs", 6),
    ("crates/zaki-cli/src/main.rs", 2),
    ("crates/zaki-desktop/src/page.rs", 2),
    ("crates/zaki-infra/src/journal_file.rs", 2),
    ("crates/zaki-infra/src/language.rs", 4),
];

/// Les sources, sans les fichiers de tests.
fn production() -> impl Iterator<Item = (String, Found)> {
    let test = |file: &Path| file.ends_with("tests.rs") || file.ends_with("test_support.rs");
    let files = sources().into_iter().filter(move |file| !test(file));
    files.map(|file| (shown(&file), examine(&fs::read_to_string(&file).unwrap())))
}

/// Deux chaînes côte à côte y sont deux noms de dossiers, pas une traduction.
const FOLDER_NAMES: [&str; 2] = [
    "crates/zaki-infra/src/cache_roots.rs",
    "crates/zaki-infra/src/profiles.rs",
];

/// Chaque phrase et sa traduction : code, et explications des règles.
fn pairs() -> Vec<Pair> {
    let mut pairs = Vec::new();
    for (file, found) in production() {
        if FOLDER_NAMES.contains(&file.as_str()) {
            continue;
        }
        pairs.extend(found.pairs.into_iter().map(|pair| Pair {
            place: format!("{file}:{}", pair.place),
            ..pair
        }));
    }
    for rule in zaki_application::builtin_rules().unwrap() {
        let [fr, en] = rule.explanation;
        let place = format!("règle {}", rule.id.0);
        pairs.push(Pair { place, fr, en });
    }
    pairs
}

#[test]
fn every_sentence_is_written_in_both_languages() {
    let mut strays = BTreeSet::new();
    let mut allowed = BTreeSet::new();
    let mut stray = |file: &str, line: usize, text: &str| match ALLOWED
        .iter()
        .find(|known| **known == (file, text))
    {
        Some(known) => drop(allowed.insert(known)),
        None => drop(strays.insert(format!("{file}:{line} : {text}"))),
    };
    for (file, found) in production() {
        for (line, text) in found.strays {
            stray(&file, line, &text);
        }
    }
    let page = "crates/zaki-desktop/ui/index.html";
    for (line, text) in html_texts(&fs::read_to_string(workspace().join(page)).unwrap()) {
        stray(page, line, &text);
    }
    let script = "crates/zaki-desktop/ui/app.js";
    for (line, text) in script_texts(&fs::read_to_string(workspace().join(script)).unwrap()) {
        stray(script, line, &text);
    }
    assert!(strays.is_empty(), "{strays:#?}");
    assert_eq!(
        allowed.len(),
        ALLOWED.len(),
        "exception inutile : {allowed:#?}"
    );
}

/// Un texte demandé en français par une ligne oubliée resterait en français pour tous.
#[test]
fn only_the_chosen_language_is_used() {
    let named: Vec<(String, usize)> = production()
        .map(|(file, found)| (file, found.fixed.len()))
        .filter(|(_, count)| *count > 0)
        .collect();
    let expected = NAMES_A_LANGUAGE.map(|(file, count)| (file.to_owned(), count));
    assert_eq!(named, expected);
}

/// Les textes et les noms lus d'une page : tout ce qui n'est ni balise, ni icône.
fn html_texts(html: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(open) = html[at..].find('<') {
        let text = html[at..at + open].trim();
        let start = at + open;
        if text.chars().any(char::is_alphabetic) && !text.starts_with("&#x") {
            found.push((line_of(html, start), text.to_owned()));
        }
        let comment = html[start..].starts_with("<!--");
        let end = html[start..]
            .find(if comment { "-->" } else { ">" })
            .unwrap();
        for name in ["aria-label=\"", "title=\"", "alt=\"", "placeholder=\""] {
            let tag = &html[start..start + end];
            if let Some((_, value)) = tag.split_once(&format!(" {name}")) {
                let value = value.split('"').next().unwrap();
                found.push((line_of(html, start), value.to_owned()));
            }
        }
        at = start + end + 1;
    }
    found
}

/// Les phrases d'un script, hors des commentaires, des sélecteurs et des noms techniques.
fn script_texts(script: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < script.len() {
        let rest = &script[at..];
        let quote = rest.chars().next().unwrap();
        let length = match quote {
            '/' if rest.starts_with("//") => rest.find('\n').unwrap(),
            '/' if rest.starts_with("/*") => rest.find("*/").unwrap() + 2,
            '"' | '\'' | '`' => {
                let end = rest[1..].find(quote).unwrap();
                let text = &rest[1..=end];
                let text = text.replace("${", "{");
                let accented = text.chars().any(|c| c.is_alphabetic() && !c.is_ascii());
                let words = without_values(&text);
                // Un sélecteur a un de ces signes ; le point d'une phrase est à la fin d'un mot.
                let class = |(at, _): (usize, _)| words[at + 1..].starts_with(char::is_alphabetic);
                let technical =
                    words.contains(['#', '[', '=']) || words.match_indices('.').any(class);
                if accented || (!technical && is_sentence(&text)) {
                    found.push((line_of(script, at), text));
                }
                end + 2
            }
            c => c.len_utf8(),
        };
        at += length;
    }
    found
}

/// Mots écrits de la même façon dans les deux langues. Un autre mot commun est sans doute resté
/// dans une seule.
const SAME_WORDS: &str = "
    action age beta cache canary code copies date dev extensions format images index ini
    installation internet journal long message min navigation option page pages place plan
    profile purge quarantine question simulation site sites tmp transcription total type usage variable version
    versions visible volume
    brave chrome cleaner edge face hugging huggingface microsoft npm npmrc ntstatus nuget opera pip powershell runtime vivaldi whisper
    platforms scripts true vs webview windows zaki
    clean ctrl fr en http json lang models open propose restore scan schema skip temp toml
";

fn words(text: &str) -> BTreeSet<String> {
    without_values(text)
        .split(|c: char| !c.is_alphabetic() && c != '_')
        // Une clé de règle (`min_age_days`) s'écrit partout de la même façon.
        .filter(|word| word.chars().count() > 1 && !word.contains('_'))
        .map(str::to_lowercase)
        .collect()
}

#[test]
fn no_pair_mixes_the_languages() {
    let same: BTreeSet<&str> = SAME_WORDS.split_whitespace().collect();
    let mut mixed: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let pairs = pairs();
    assert!(pairs.len() > 300, "{}", pairs.len());
    for pair in pairs {
        // Écrites dans l'ordre : le français d'abord.
        let french = pair.en.chars().any(|c| c.is_alphabetic() && !c.is_ascii());
        let swapped = french || pair.en.contains('«') || pair.fr.contains('“');
        assert!(!swapped, "{} : {}", pair.place, pair.en);
        for word in words(&pair.fr).intersection(&words(&pair.en)) {
            if !same.contains(word.as_str()) {
                let place = mixed.entry(word.clone()).or_default();
                place.push(format!("{} : {}", pair.place, pair.en));
            }
        }
    }
    assert!(mixed.is_empty(), "{mixed:#?}");
}

/// Un même texte français, écrit à deux endroits, garde une seule traduction.
#[test]
fn a_repeated_text_keeps_one_translation() {
    let mut seen: BTreeMap<String, Pair> = BTreeMap::new();
    for pair in pairs() {
        let first = seen.entry(pair.fr.clone()).or_insert_with(|| pair.clone());
        assert_eq!(first.en, pair.en, "{} et {}", first.place, pair.place);
    }
}

/// Ce que les gardes voient, et ce qu'elles laissent passer.
#[test]
fn the_guard_sees_what_it_should() {
    let source = r#"
        /// « Un commentaire » ne compte pas.
        fn shown(lang: Lang) {
            tr!(lang, "{n} fichiers", "{n} files");
            tr!(lang, "a {} b", "c {} d", format!("laissé là"));
            lang.pick(["Disque", "Disk"]);
            let key = "temp.user";
            let forgotten = "Aucun fichier touché";
            let other = format!("no file {x}");
            value.expect("jamais montré");
            put(Lang::Fr);
        }
        #[cfg(test)]
        mod tests { const X: &str = "pas montré non plus"; }
    "#;
    let found = examine(source);
    let fr: Vec<&str> = found.pairs.iter().map(|pair| pair.fr.as_str()).collect();
    assert_eq!(fr, ["{n} fichiers", "a {} b", "Disque"]);
    let strays: Vec<&str> = found.strays.iter().map(|(_, text)| text.as_str()).collect();
    assert_eq!(strays, ["laissé là", "no file {x}", "Aucun fichier touché"]);
    assert_eq!(found.fixed.len(), 1);
    let html = "<b aria-label=\"Fermer\">Oui</b><!-- non --><i>&#xe81c;</i>";
    let seen = html_texts(html).into_iter().map(|(_, text)| text);
    assert_eq!(seen.collect::<Vec<_>>(), ["Fermer", "Oui"]);
    let script =
        "// un mot\nconst a = t(\"list.more\"), b = \"Voir la liste.\", c = `déjà ${n}`;\n";
    let seen = script_texts(script).into_iter().map(|(_, text)| text);
    assert_eq!(seen.collect::<Vec<_>>(), ["Voir la liste.", "déjà {n}"]);
}

/// Les paires à relire (preuve 4) : `cargo test -p zaki-cli --test texts -- --ignored --nocapture`.
#[test]
#[ignore = "à lancer pour relire les textes"]
fn pairs_to_review() {
    for Pair { place, fr, en } in pairs() {
        println!("PAIRE\t{}", [place, fr, en].join("\t").replace('\n', "⏎"));
    }
}
