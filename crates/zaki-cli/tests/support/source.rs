#![allow(dead_code)] // chaque garde n'en utilise qu'une partie

//! Lecture des sources du projet par les gardes : du code sans commentaires, chaînes ni tests,
//! et les chaînes à part.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub fn workspace() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("racine du workspace")
}

/// Chaque source de `crates/*/src`, et les scripts de build, qui s'exécutent à la compilation.
pub fn sources() -> Vec<PathBuf> {
    let mut files = Vec::new();
    for krate in fs::read_dir(workspace().join("crates")).unwrap() {
        let krate = krate.unwrap().path();
        collect_rs(&krate.join("src"), &mut files);
        if krate.join("build.rs").is_file() {
            files.push(krate.join("build.rs"));
        }
    }
    files.sort();
    assert!(files.len() > 10, "sources introuvables : {files:?}");
    files
}

fn collect_rs(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect_rs(&path, files);
        } else if path.extension().is_some_and(|e| e == "rs") {
            files.push(path);
        }
    }
}

pub fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

/// Efface (par des espaces) les éléments précédés de `#[cfg(test)]` : `mod x;`,
/// `const A: [u8; 4] = …;` ou `mod tests { … }`. Travaille sur du code sans
/// commentaires ni chaînes : un `#[cfg(test)]` cité ne cache rien.
pub fn production_code(code: &str, found: &mut BTreeMap<usize, String>) -> String {
    let mut kept = code.to_owned();
    let mut from = 0;
    while let Some(offset) = kept[from..].find("#[cfg(test)]") {
        let start = from + offset;
        let end = item_end(&kept, start + "#[cfg(test)]".len()).unwrap_or_else(|| {
            found.insert(
                line_of(&kept, start),
                "bloc #[cfg(test)] non fermé".to_owned(),
            );
            kept.len()
        });
        let blank = blanked(&kept[start..end]);
        kept.replace_range(start..end, &blank);
        from = start + blank.len();
    }
    kept
}

/// Fin (exclue) de l'élément qui commence à `from` : son `;` hors de tout crochet ou
/// parenthèse, ou l'accolade qui ferme son premier bloc.
fn item_end(code: &str, from: usize) -> Option<usize> {
    let mut nesting = 0usize;
    let mut braces = 0usize;
    for (i, c) in code[from..].char_indices() {
        match c {
            '(' | '[' => nesting += 1,
            ')' | ']' => nesting = nesting.saturating_sub(1),
            ';' if nesting == 0 && braces == 0 => return Some(from + i + 1),
            '{' => braces += 1,
            '}' => {
                braces = braces.checked_sub(1)?;
                if braces == 0 {
                    return Some(from + i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn blanked(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

/// Le source avec commentaires, chaînes et caractères remplacés par des espaces
/// (fins de ligne gardées) : les règles ne voient que du code.
pub fn code_only(source: &str) -> String {
    code_and_strings(source).0
}

/// Le même code, et chaque chaîne avec sa place dans ce code, guillemets compris.
pub fn code_and_strings(source: &str) -> (String, Vec<(usize, &str)>) {
    let mut code = String::with_capacity(source.len());
    let mut strings = Vec::new();
    let mut i = 0;
    while i < source.len() {
        let rest = &source[i..];
        let skipped = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |e| e + 2)
        } else if let Some(len) = raw_string_len(rest) {
            len
        } else if rest.starts_with('"') {
            string_len(rest)
        } else if rest.starts_with('\'') {
            char_literal_len(rest).unwrap_or(0)
        } else {
            0
        };
        if skipped > 0 {
            if rest.starts_with(['"', 'r', 'b']) {
                strings.push((code.len(), &rest[..skipped]));
            }
            code.push_str(&blanked(&rest[..skipped]));
            i += skipped;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            code.push(c);
            i += c.len_utf8();
        }
    }
    (code, strings)
}

/// Longueur d'une chaîne `"…"`, échappements compris.
fn string_len(rest: &str) -> usize {
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return i + 1,
            _ => {}
        }
    }
    rest.len()
}

/// Longueur d'une chaîne brute `r"…"`, `r#"…"#`, `br"…"`, si `rest` en commence une.
fn raw_string_len(rest: &str) -> Option<usize> {
    let after_prefix = rest.strip_prefix("br").or_else(|| rest.strip_prefix('r'))?;
    let hashes = after_prefix.len() - after_prefix.trim_start_matches('#').len();
    let body = after_prefix[hashes..].strip_prefix('"')?;
    let terminator = format!("\"{}", "#".repeat(hashes));
    let end = body.find(&terminator)?;
    Some(rest.len() - body.len() + end + terminator.len())
}

/// Longueur d'un caractère `'x'` ou `'\n'` ; `None` pour une durée de vie `'a`.
fn char_literal_len(rest: &str) -> Option<usize> {
    let mut chars = rest.char_indices().skip(1);
    let (_, first) = chars.next()?;
    if first == '\\' {
        return rest[2..].find('\'').map(|e| e + 3);
    }
    let (i, second) = chars.next()?;
    (second == '\'').then_some(i + 1)
}
