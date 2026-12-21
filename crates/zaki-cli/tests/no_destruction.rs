//! Garde de la v0.2 : aucun appel qui supprime, remplace ou tronque un fichier
//! dans les sources (`crates/*/src`), hors des exceptions nommées par un marqueur.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Seule exception autorisée, sur une ligne `set_len` (tâche 7 du plan v0.2).
const MARKER: &str = "// zaki: destruction autorisée (troncature du journal)";
/// Nombre de marqueurs attendus dans l'arbre : 0 avant la tâche 7, 1 ensuite.
const EXPECTED_MARKERS: usize = 1;

/// Interdits partout, même suivis d'autres lettres (`remove_dir_all`, `unlinkat`).
const FORBIDDEN_PREFIXES: &[&str] = &[
    "remove_file",
    "remove_dir",
    "unlink",
    "rmdir",
    "DeleteFile",
    "RemoveDirectory",
    "FileDispositionInfo",
    "DELETE_ON_CLOSE",
    "process::Command",
    "Command::new",
    "MoveFile",
    "renamex_np",
    "SYS_rename",
    "CREATE_ALWAYS",
    "FILE_SUPERSEDE",
    "FILE_OVERWRITE",
    "REPLACE_IF_EXISTS",
    "O_TRUNC",
    "TRUNCATE_EXISTING",
    "ftruncate",
    "EndOfFile",
    "AllocationInfo",
    "RenameInformationEx",
    "RenameInfoEx",
    "SetFileInformationByHandle",
    "#[path",
    "include!",
];
/// Interdits en mot entier : `File::create_new` (création sans écrasement) reste permis.
const FORBIDDEN_WORDS: &[&str] = &[
    "rename",
    "renameat",
    "File::create",
    "fs::write",
    "fs::copy",
    "libc::remove",
    "libc::truncate",
    "libc::creat",
    "set_len",
];
/// Fonctions de `std::fs` qui écrasent, interdites à l'import même sans préfixe.
const FORBIDDEN_FS_IMPORTS: &[&str] = &["write", "copy"];
/// Appels permis seulement avec leur drapeau « sans écrasement » en argument.
const FLAGGED_CALLS: &[(&str, &str)] = &[
    ("renameat2", "RENAME_NOREPLACE"),
    ("renameatx_np", "RENAME_EXCL"),
    // ntdll : seul le renommage est permis (ni suppression, ni fin de fichier, ni classe en littéral).
    ("NtSetInformationFile", "FileRenameInformation"),
    ("ZwSetInformationFile", "FileRenameInformation"),
];

struct Scan {
    /// Une entrée par ligne fautive : « ligne N : règle ».
    violations: Vec<String>,
    markers: usize,
}

fn scan(source: &str) -> Scan {
    let mut found = BTreeMap::new();
    let code = production_code(&code_only(source), &mut found);
    let raw_lines: Vec<&str> = source.lines().collect();
    let mut markers = 0;
    for (index, line) in code.lines().enumerate() {
        let marked = raw_lines.get(index).is_some_and(|raw| raw.contains(MARKER));
        if marked {
            markers += 1;
        }
        if let Some(rule) = line_violation(line, marked) {
            found.entry(index + 1).or_insert(rule);
        }
    }
    for (start, rule) in statement_violations(&code) {
        found.entry(line_of(&code, start)).or_insert(rule);
    }
    Scan {
        violations: found
            .into_iter()
            .map(|(line, rule)| format!("ligne {line} : {rule}"))
            .collect(),
        markers,
    }
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset].matches('\n').count() + 1
}

/// Règle enfreinte par une ligne de code (commentaires et chaînes déjà effacés).
/// Une ligne marquée peut contenir `set_len`, et seulement lui.
fn line_violation(line: &str, marked: bool) -> Option<String> {
    if marked && !contains_word(line, "set_len") {
        return Some("marqueur hors d'un set_len".to_owned());
    }
    if let Some(prefix) = FORBIDDEN_PREFIXES.iter().find(|p| line.contains(**p)) {
        return Some((*prefix).to_owned());
    }
    let words = FORBIDDEN_WORDS
        .iter()
        .filter(|w| !(marked && **w == "set_len"));
    if let Some(word) = words.into_iter().find(|w| contains_word(line, w)) {
        return Some((*word).to_owned());
    }
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains(".truncate(true)") {
        return Some(".truncate(true)".to_owned());
    }
    if compact.contains("Anonymous.Flags") {
        return Some("Flags de l'union de renommage".to_owned());
    }
    // L'union de renommage ne s'initialise que par `ReplaceIfExists` : `Flags` peut remplacer.
    for union in ["FILE_RENAME_INFO_0", "FILE_RENAME_INFORMATION_0"] {
        for (start, _) in line.match_indices(union) {
            let Some(body) = line[start + union.len()..].trim_start().strip_prefix('{') else {
                continue; // import ou type, pas une initialisation
            };
            let field: String = body
                .trim_start()
                .chars()
                .take_while(|c| is_ident(*c))
                .collect();
            if field != "ReplaceIfExists" {
                return Some(format!("{union} initialisée par {field}"));
            }
        }
    }
    for (start, _) in line.match_indices("ReplaceIfExists") {
        let value: String = line[start + "ReplaceIfExists".len()..]
            .trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '=')
            .chars()
            .take_while(|c| is_ident(*c))
            .collect();
        if value != "false" && value != "0" {
            return Some(format!("ReplaceIfExists vaut {value}"));
        }
    }
    None
}

/// Règles qui portent sur une instruction entière, éventuellement sur plusieurs lignes :
/// appels à drapeau et imports. Renvoie la position de chaque faute.
fn statement_violations(code: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for &(call, flag) in FLAGGED_CALLS {
        for (start, _) in code.match_indices(call) {
            if !is_word_at(code, start, call.len()) {
                continue;
            }
            match call_arguments(&code[start + call.len()..]) {
                Some(args) if contains_word(args, flag) => {}
                Some(_) => found.push((start, format!("{call} sans {flag}"))),
                None => found.push((start, format!("{call} hors d'un appel direct"))),
            }
        }
    }
    for (start, _) in code.match_indices("use ") {
        if !is_word_at(code, start, "use".len()) {
            continue;
        }
        let end = code[start..].find(';').map_or(code.len(), |e| start + e);
        let statement = &code[start..end];
        if contains_word(statement, "as") {
            found.push((start, "import renommé (as)".to_owned()));
        } else if statement.contains("fs::")
            && let Some(name) = FORBIDDEN_FS_IMPORTS
                .iter()
                .find(|name| contains_word(statement, name))
        {
            found.push((start, format!("import de fs::{name}")));
        }
    }
    found
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn is_word_at(text: &str, start: usize, len: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[start + len..].chars().next();
    !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word)
        .any(|(start, _)| is_word_at(text, start, word.len()))
}

/// Arguments d'un appel : le texte entre la parenthèse ouvrante qui suit le nom et sa
/// fermante. `None` si le nom n'est pas immédiatement appelé (pointeur, import).
fn call_arguments(after_name: &str) -> Option<&str> {
    let open = after_name.len() - after_name.trim_start().len();
    if !after_name[open..].starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (i, c) in after_name[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&after_name[open + 1..open + i]);
                }
            }
            _ => {}
        }
    }
    Some(&after_name[open + 1..])
}

/// Efface (par des espaces) les éléments précédés de `#[cfg(test)]` : `mod x;`,
/// `const A: [u8; 4] = …;` ou `mod tests { … }`. Travaille sur du code sans
/// commentaires ni chaînes : un `#[cfg(test)]` cité ne cache rien.
fn production_code(code: &str, found: &mut BTreeMap<usize, String>) -> String {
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

fn blanked(text: &str) -> String {
    text.chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

/// Le source avec commentaires, chaînes et caractères remplacés par des espaces
/// (fins de ligne gardées) : les règles ne voient que du code.
fn code_only(source: &str) -> String {
    let mut code = String::with_capacity(source.len());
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
            code.push_str(&blanked(&rest[..skipped]));
            i += skipped;
        } else {
            let c = rest.chars().next().unwrap_or(' ');
            code.push(c);
            i += c.len_utf8();
        }
    }
    code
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

#[test]
fn detector_catches_each_forbidden_call() {
    let samples = [
        "std::fs::remove_file(p)?;",
        "fs::remove_dir_all(p)?;",
        "libc::unlinkat(fd, name, 0);",
        "libc::rmdir(path);",
        "libc::remove(path);",
        "DeleteFileW(path);",
        "RemoveDirectoryW(path);",
        "info.class = FileDispositionInfo;",
        "flags |= FILE_FLAG_DELETE_ON_CLOSE;",
        "options |= FILE_DELETE_ON_CLOSE;",
        "std::process::Command::new(\"rm\").arg(p).status()?;",
        "fs::rename(a, b)?;",
        "use std::fs::rename;",
        "libc::renameat(a, b, c, d);",
        "libc::renamex_np(a, b, 0);",
        "libc::syscall(libc::SYS_renameat2, a, b, c, d, 0);",
        "MoveFileExW(a, b, MOVEFILE_REPLACE_EXISTING);",
        "fs::copy(a, b)?;",
        "CreateFileW(p, 0, 0, null(), CREATE_ALWAYS, 0, 0);",
        "disposition = FILE_SUPERSEDE;",
        "disposition = FILE_OVERWRITE_IF;",
        "info.Anonymous.Flags = FILE_RENAME_FLAG_REPLACE_IF_EXISTS;",
        "file.set_len(0)?;",
        "OpenOptions::new().write(true).truncate(true).open(p)?;",
        "OpenOptions::new().write(true).truncate( true ).open(p)?;",
        "let f = File::create(p)?;",
        "fs::write(p, b\"x\")?;",
        "libc::open(p, libc::O_WRONLY | libc::O_TRUNC);",
        "libc::ftruncate(fd, 0);",
        "libc::truncate(p, 0);",
        "libc::creat(p, 0o600);",
        "CreateFileW(p, 0, 0, null(), TRUNCATE_EXISTING, 0, 0);",
        "libc::renameat2(a, b, c, d, 0);",
        "libc::renameatx_np(a, b, c, d, 0);",
        "let mv = libc::renameat2;",
        "Anonymous: FILE_RENAME_INFO_0 { ReplaceIfExists: true },",
        "Anonymous: FILE_RENAME_INFO_0 { ReplaceIfExists: 0x1 },",
        "use std::fs::{read_dir, write};",
        "use std::fs::File as F;",
        "use libc::unlinkat as forget;",
        "#[path = \"../elsewhere.rs\"] mod elsewhere;",
        "include!(\"../elsewhere.rs\");",
        "NtDeleteFile(&attributes);",
        "class = FileDispositionInformation;",
        "class = FileDispositionInformationEx;",
        "class = FileEndOfFileInformation;",
        "class = FileEndOfFileInfo;",
        "SetEndOfFile(handle);",
        "class = FileAllocationInformation;",
        "class = FileRenameInformationEx;",
        "class = FileRenameInfoEx;",
        "flags = FILE_RENAME_REPLACE_IF_EXISTS;",
        "Anonymous: FILE_RENAME_INFORMATION_0 { Flags: 1 },",
        "Anonymous: FILE_RENAME_INFO_0 { Flags: 1 },",
        "NtSetInformationFile(h, &mut io, info, size, 65);",
        "ZwSetInformationFile(h, &mut io, info, size, FileBasicInformation);",
        "let set = NtSetInformationFile;",
        "SetFileInformationByHandle(h, FileRenameInfo, info, size);",
        "(*info).Anonymous.Flags = 1;",
        "(*info).Anonymous.ReplaceIfExists = 1;",
    ];
    for sample in samples {
        let found = scan(sample).violations;
        assert_eq!(found.len(), 1, "{sample} : {found:?}");
    }
}

#[test]
fn detector_accepts_safe_forms() {
    let source = r#"
//! Never call std::fs::rename here: it would unlink the destination.
use std::fs::{self, File, OpenOptions};

/// remove_file is forbidden; see `no_destruction.rs`.
fn rename_noreplace() {
    let rc = unsafe {
        libc::renameat2(
            from_dir,
            from.as_ptr(),
            to_dir,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    unsafe { libc::renameatx_np(a, b, c, d, libc::RENAME_EXCL) };
    let info = FILE_RENAME_INFO { Anonymous: FILE_RENAME_INFO_0 { ReplaceIfExists: 0 } };
    let other = FILE_RENAME_INFO_0 { ReplaceIfExists: false };
    (*info).Anonymous = FILE_RENAME_INFORMATION_0 { ReplaceIfExists: 0 };
    let status = NtSetInformationFile(h, &mut io, info.cast(), size, FileRenameInformation);
    let status = windows_sys::Wdk::Storage::FileSystem::NtSetInformationFile(
        h,
        &raw mut io,
        info.cast(),
        size,
        FileRenameInformation,
    );
    let journal = File::create_new(path)?;
    let message = "remove_file, fs::rename et set_len sont interdits";
    let template = include_str!("../rules/temp-user.toml");
    buffer.truncate(end);
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
const SIZE: [u8; 4] = [0; 4];

fn after_declared_items() {}

#[cfg(test)]
mod tests {
    // Une accolade dans un commentaire : {
    fn setup() {
        std::fs::write(p, b"{").unwrap();
        let brace = '}';
        std::fs::remove_file(p).unwrap();
    }
}
"#;
    let found = scan(source).violations;
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn test_module_does_not_hide_later_code() {
    let source = "#[cfg(test)]\nmod test_support;\nfn f() { std::fs::remove_file(p); }\n";
    assert_eq!(scan(source).violations.len(), 1);
}

#[test]
fn test_attribute_in_comment_or_string_hides_nothing() {
    let commented = "// #[cfg(test)]\nfn f() { std::fs::remove_file(p); }\n";
    assert_eq!(scan(commented).violations.len(), 1);
    let quoted = "const A: &str = \"#[cfg(test)]\";\nfn f() { std::fs::remove_file(p); }\n";
    assert_eq!(scan(quoted).violations.len(), 1);
}

#[test]
fn test_item_with_array_type_hides_only_itself() {
    let source = "#[cfg(test)]\nconst A: [u8; 4] = [0; 4];\nfn f() { std::fs::remove_file(p); }\n";
    assert_eq!(scan(source).violations.len(), 1);
}

#[test]
fn violation_reports_its_line() {
    let source = "fn f() {}\nrenameat2(a, b, c, d, 0);\n";
    let found = scan(source).violations;
    assert!(found[0].starts_with("ligne 2 "), "{found:?}");
}

#[test]
fn marker_exempts_only_set_len() {
    let allowed = format!("file.set_len(len)?; {MARKER}\nfile.set_len(0)?;\n");
    let result = scan(&allowed);
    assert_eq!(result.markers, 1);
    assert_eq!(result.violations.len(), 1, "{:?}", result.violations);
    let smuggled = format!("file.set_len(len)?; std::fs::remove_file(p)?; {MARKER}\n");
    assert_eq!(scan(&smuggled).violations.len(), 1);
}

#[test]
fn marker_outside_set_len_is_a_violation() {
    let source = format!("let x = 1; {MARKER}\n");
    assert_eq!(scan(&source).violations.len(), 1);
}

#[test]
fn no_destructive_call_in_sources() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("racine du workspace");
    let mut files = Vec::new();
    for krate in fs::read_dir(workspace.join("crates")).unwrap() {
        let krate = krate.unwrap().path();
        collect_rs(&krate.join("src"), &mut files);
        // Un script de build s'exécute à la compilation : il est lu aussi.
        if krate.join("build.rs").is_file() {
            files.push(krate.join("build.rs"));
        }
    }
    assert!(files.len() > 10, "sources introuvables : {files:?}");
    let mut violations = Vec::new();
    let mut markers = 0;
    for file in &files {
        let scan = scan(&fs::read_to_string(file).unwrap());
        markers += scan.markers;
        violations.extend(
            scan.violations
                .into_iter()
                .map(|v| format!("{} : {v}", file.display())),
        );
    }
    assert!(violations.is_empty(), "{violations:#?}");
    assert_eq!(markers, EXPECTED_MARKERS);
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
