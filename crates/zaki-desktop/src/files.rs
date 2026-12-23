//! Une liste de fichiers, page par page : la page n'en reçoit que des textes.

use std::path::Path;

use serde_json::{Value, json};
use zaki_application::text::{display_path, screen_size, visible};

/// Fichiers par page.
const PAGE: usize = 200;

/// Un fichier à montrer. `note` : ce qui le concerne, lui seul.
pub struct Shown<'a> {
    pub path: &'a Path,
    pub size: u64,
    pub note: Option<&'a str>,
}

/// La page qui commence au rang `from`, le nombre total et ce qui reste après elle.
pub fn page<'a>(files: impl Iterator<Item = Shown<'a>>, from: usize) -> Value {
    let (mut shown, mut total) = (Vec::new(), 0);
    for file in files {
        if total >= from && shown.len() < PAGE {
            shown.push(described(&file));
        }
        total += 1;
    }
    let left = total.saturating_sub(from.saturating_add(shown.len()));
    json!({ "files": shown, "total": total, "left": left })
}

fn described(file: &Shown) -> Value {
    let name = file.path.file_name().unwrap_or(file.path.as_os_str());
    json!({
        "name": visible(&name.to_string_lossy()),
        "folder": file.path.parent().map(display_path),
        "size": screen_size(file.size),
        "note": file.note,
    })
}
