//! Une liste de fichiers, page par page : la page n'en reçoit que des textes.

use std::path::Path;

use serde_json::{Value, json};
use zaki_application::text::{self, display_path, screen_size, visible};
use zaki_application::{Lang, tr};

/// Raisons ou problèmes détaillés au plus ; les autres sont comptés.
pub const DETAILS: usize = 50;

/// Fichiers par page.
const PAGE: usize = 200;

/// Un fichier à montrer. `note` : ce qui le concerne, lui seul.
pub struct Shown<'a> {
    pub path: &'a Path,
    /// `None` : inconnue, donc pas montrée.
    pub size: Option<u64>,
    pub note: Option<&'a str>,
}

/// La page qui commence au rang `from`, le nombre total et ce qui reste après elle.
pub fn page<'a>(lang: Lang, files: impl Iterator<Item = Shown<'a>>, from: usize) -> Value {
    let (mut shown, mut total) = (Vec::new(), 0);
    for file in files {
        if total >= from && shown.len() < PAGE {
            shown.push(described(lang, &file));
        }
        total += 1;
    }
    let left = total.saturating_sub(from.saturating_add(shown.len()));
    json!({ "files": shown, "total": total, "left": left })
}

pub fn described(lang: Lang, file: &Shown) -> Value {
    let name = file.path.file_name().unwrap_or(file.path.as_os_str());
    json!({
        "name": visible(&name.to_string_lossy()),
        "folder": file.path.parent().map(display_path),
        "size": file.size.map(|size| screen_size(lang, size)),
        "note": file.note,
    })
}

/// « 1 394 fichiers », « 1,394 files », sans coupure de ligne.
pub fn screen_files(lang: Lang, count: usize) -> String {
    text::files(lang, count).replace(' ', "\u{a0}")
}

/// « 1 394 », « 1,394 », sans coupure de ligne.
pub fn screen_count(lang: Lang, count: usize) -> String {
    text::grouped(lang, count).replace(' ', "\u{a0}")
}

/// « 12 Mo », ou « 12 Mo au moins » si une place n'a pas pu être lue.
pub fn size_text(lang: Lang, bytes: u64, at_least: bool) -> String {
    let size = screen_size(lang, bytes);
    if at_least {
        tr!(lang, "{size} au moins", "at least {size}")
    } else {
        size
    }
}
