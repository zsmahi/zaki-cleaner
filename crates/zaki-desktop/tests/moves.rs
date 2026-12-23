//! Liste complète, plan figé, mise de côté, rapport et remise en place, par les commandes
//! de la page (plan v0.3, tâches 5 à 9).

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};
use zaki_application::{FileSystem, Visitor};
use zaki_desktop::Desk;
use zaki_domain::Candidate;
use zaki_infra::StdFileSystem;

mod support;
use support::{Bench, world};

/// Toutes les pages d'une liste, chaque fichier par son chemin affiché.
fn every(bench: &Bench, mut list: Value) -> Vec<String> {
    let mut all = Vec::new();
    loop {
        list["from"] = all.len().into();
        let page = bench.call("files", list.clone()).unwrap();
        let files = page["files"].as_array().unwrap();
        assert!(files.len() <= 200, "page trop longue");
        for file in files {
            let (folder, name) = (file["folder"].as_str(), file["name"].as_str());
            all.push(
                Path::new(folder.unwrap())
                    .join(name.unwrap())
                    .display()
                    .to_string(),
            );
        }
        assert_eq!(
            page["left"],
            page["total"].as_u64().unwrap() - all.len() as u64
        );
        if page["left"] == 0 || files.is_empty() {
            return all;
        }
    }
}

/// Un parcours inventé : `n` fichiers au nom piégé dans le dossier temporaire.
struct Many(usize, Candidate);

impl FileSystem for Many {
    fn visit(&self, root: &Path, visitor: Visitor) {
        for n in 0..if root.ends_with("Temp") { self.0 } else { 0 } {
            let candidate = Candidate {
                path: root.join(format!("{n:05}<b>\u{202e}.tmp")),
                ..self.1.clone()
            };
            if visitor(Some(Ok(candidate))).is_break() {
                return;
            }
        }
    }
}

#[test]
fn eleven_thousand_files_are_all_listed_once() {
    let data = tempfile::tempdir().unwrap();
    let env = world::create(data.path(), 1024).unwrap();
    let mut model = None;
    StdFileSystem.visit(&env.temp, &mut |entry| {
        // Un fichier assez vieux pour être proposé.
        let old = |c: &Candidate| c.path.ends_with("mise-a-jour.log");
        model = model.take().or(entry.and_then(Result::ok).filter(old));
        std::ops::ControlFlow::Continue(())
    });
    let bench = support::open_with(data, Desk(env, Many(11_000, model.unwrap())), None);
    bench.call("analyse", json!({})).unwrap();
    let all = every(&bench, json!({ "rules": ["temp.user"] }));
    assert_eq!(all.len(), 11_000);
    assert_eq!(all.iter().collect::<BTreeSet<_>>().len(), 11_000);
    // Le nom arrive tel quel ; la page l'écrit comme du texte.
    assert!(all[7].ends_with(r"00007<b>\u{202e}.tmp"), "{}", all[7]);
    assert!(every(&bench, json!({ "rules": [] })).is_empty());
}
