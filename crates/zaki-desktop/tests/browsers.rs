//! Les caches de navigateur dans l'interface (plan v0.4, tâches 13 et 14), sur les faux
//! navigateurs de la démonstration. Aucun vrai profil n'est lu.

#![cfg(windows)]

use std::path::Path;

use serde_json::{Value, json};
use zaki_application::{Selector, list, prepare_purge, purge};
use zaki_desktop::Desk;
use zaki_infra::{FsQuarantine, StdFileSystem};

mod support;
use support::{Bench, world};
use world::DemoEnvironment;

const NOTHING_ELSE: &str = "Une partie du cache d'Opera a déjà été supprimée. Le reste ne peut \
    plus être remis en place ; vous pouvez le supprimer.";

fn bench() -> (Bench, DemoEnvironment) {
    let data = tempfile::tempdir().unwrap();
    let mut env = world::create(data.path(), 1024).unwrap();
    world::add_browsers(&mut env, 1024).unwrap();
    let bench = support::open_with(data, Desk(env.clone(), StdFileSystem), None);
    (bench, env)
}

fn analyse(bench: &Bench) -> Value {
    let exam = bench.call("analyse", json!({})).unwrap();
    assert_eq!(exam["state"], "exam", "{exam}");
    exam
}

fn row<'a>(view: &'a Value, rule: &str) -> &'a Value {
    let mut rows = view["rows"].as_array().unwrap().iter();
    rows.find(|row| row["rule"] == rule)
        .unwrap_or_else(|| panic!("{rule} absente : {view}"))
}

/// Met de côté `rules`, et rend l'écran de confirmation puis le rapport.
fn set_aside(bench: &Bench, rules: &[&str]) -> (Value, Value) {
    let plan = bench.call("freeze", json!({ "rules": rules })).unwrap();
    assert_eq!(plan["state"], "confirm", "{plan}");
    let id = json!({ "id": plan["id"] });
    let report = bench.call("set_aside", id).unwrap();
    (plan, report)
}

/// La plus récente d'abord.
fn aside(bench: &Bench) -> Vec<Value> {
    let home = bench.call("home", json!({})).unwrap();
    home["aside"]["rows"].as_array().unwrap().clone()
}

fn restore(bench: &Bench, row: &Value) -> Value {
    bench.call("restore", json!({ "id": row["id"] })).unwrap()
}

fn reasons(report: &Value) -> Vec<&str> {
    let reasons = report["reasons"].as_array().unwrap().iter();
    reasons.map(|one| one["text"].as_str().unwrap()).collect()
}

/// Une carte par navigateur, avec le nombre de profils s'il y en a plusieurs, jamais leur nom.
#[test]
fn one_card_per_browser_with_its_profiles_counted() {
    let (bench, _) = bench();
    let exam = analyse(&bench);
    let phrase = |rule| row(&exam, rule)["phrase"].as_str().unwrap();
    assert!(phrase("edge.cache").starts_with("2\u{a0}profils. Copies de pages"));
    assert!(phrase("vivaldi.cache").starts_with("Copies de pages"));
    for browser in ["edge.cache", "vivaldi.cache", "brave.cache"] {
        let row = row(&exam, browser);
        assert_eq!(
            (&row["available"], &row["browser"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(row["alert"], Value::Null);
    }
    assert_eq!(row(&exam, "temp.user")["browser"], false);
    assert!(!exam.to_string().contains("Profile 1"), "{exam}");
    // Opera n'a plus de cache en place : aucune carte.
    let rows = exam["rows"].as_array().unwrap();
    assert!(rows.iter().all(|row| row["rule"] != "opera.cache"));
}

/// Ouvert, un navigateur ne se coche pas ; fermé, « Analyser à nouveau » le propose.
#[test]
fn a_closed_browser_is_offered_by_the_next_analysis() {
    let (bench, _) = bench();
    let exam = analyse(&bench);
    let chrome = row(&exam, "chrome.cache");
    assert_eq!(chrome["available"], false);
    assert_eq!(
        chrome["alert"],
        "Chrome est ouvert, peut-être sans fenêtre visible. Quittez-le, en confirmant s'il vous \
         le demande, puis cliquez sur « Analyser à nouveau »."
    );
    assert_eq!(row(&analyse(&bench), "chrome.cache")["available"], true);
}

/// Ouvert entre l'analyse et la confirmation : l'écran dit que son cache sera laissé.
#[test]
fn confirmation_says_that_an_open_browser_will_be_left() {
    let (bench, env) = bench();
    analyse(&bench);
    let index = r"BraveSoftware\Brave-Browser\User Data\Default\Cache\Cache_Data\index";
    std::fs::remove_file(env.caches.local.unwrap().join(index)).unwrap();
    let rules = json!({ "rules": ["brave.cache", "edge.cache"] });
    let plan = bench.call("freeze", rules).unwrap();
    assert_eq!(
        row(&plan, "brave.cache")["alert"],
        "Brave est ouvert, peut-être sans fenêtre visible : son cache sera laissé. Quittez-le \
         avant de continuer."
    );
    let edge = row(&plan, "edge.cache");
    assert_eq!(
        (&edge["alert"], &edge["browser"]),
        (&Value::Null, &json!(true))
    );
    assert!(
        edge["phrase"]
            .as_str()
            .unwrap()
            .starts_with("2\u{a0}profils.")
    );
}

/// Un navigateur ouvert pendant le déplacement : la suite de son cache reste, le reste part.
#[test]
fn a_browser_opened_during_the_move_is_reported() {
    let (bench, _) = bench();
    analyse(&bench);
    let (_, report) = set_aside(&bench, &["edge.cache", "brave.cache"]);
    assert_eq!(report["title"], "Mise de côté incomplète");
    // Tout Edge (2 profils de 25), et le dossier `Cache` de Brave.
    assert_eq!(report["done"], "63\u{a0}fichiers mis de côté");
    assert_eq!(
        reasons(&report),
        [
            "12\u{a0}fichiers : le navigateur Brave a été ouvert entre-temps. Ils restent à leur place."
        ]
    );
    // Encore ouvert : rien ne revient chez lui, et le rapport dit quoi faire.
    let newest = &aside(&bench)[0];
    assert_eq!(
        (&newest["browser"], &newest["restorable"]),
        (&json!(true), &json!(true))
    );
    let report = restore(&bench, newest);
    assert_eq!(report["done"], "50\u{a0}fichiers remis en place");
    assert_eq!(
        reasons(&report),
        [
            "13\u{a0}fichiers : le navigateur Brave est ouvert, peut-être sans fenêtre visible. \
          Quittez-le, puis réessayez. Ils restent de côté."
        ]
    );
    // Fermé à l'analyse suivante : le reste revient.
    analyse(&bench);
    let report = restore(&bench, &aside(&bench)[0]);
    assert_eq!(report["title"], "13\u{a0}fichiers remis en place");
}

/// Le cache refait depuis n'est jamais écrasé, et la raison est dite.
#[test]
fn a_rebuilt_cache_is_never_replaced() {
    let (bench, env) = bench();
    let index = r"Vivaldi\User Data\Default\Cache\Cache_Data\index";
    let index = env.caches.local.unwrap().join(index);
    std::fs::write(&index, "refait").unwrap();
    let rows = aside(&bench);
    assert_eq!(
        (&rows[1]["files"], &rows[1]["restorable"]),
        (&json!("25\u{a0}fichiers"), &json!(true))
    );
    let report = restore(&bench, &rows[1]);
    assert_eq!(report["title"], "Aucun fichier remis en place");
    let said = reasons(&report);
    let expected = "le navigateur Vivaldi a déjà refait ce cache : l'ancien n'est pas remis en \
                    place. Ils restent de côté.";
    // Deux dossiers de cache, une seule raison.
    assert_eq!(said, [format!("25\u{a0}fichiers : {expected}")]);
    assert_eq!(std::fs::read(&index).unwrap(), b"refait");
}

/// Une partie supprimée : la phrase remplace le bouton, et le reste peut être supprimé.
#[test]
fn a_partly_deleted_cache_has_no_restore_button() {
    let (bench, _) = bench();
    let opera = &aside(&bench)[0];
    assert_eq!(opera["files"], "20\u{a0}fichiers");
    assert_eq!(
        (&opera["restorable"], &opera["deletable"], &opera["problem"]),
        (&json!(false), &json!(true), &json!(NOTHING_ELSE))
    );
    // Demandée quand même, la remise est refusée et dit pourquoi.
    let report = restore(&bench, opera);
    assert_eq!(
        reasons(&report),
        [
            "20\u{a0}fichiers : une partie du cache d'Opera a déjà été supprimée. Le reste ne peut \
          plus être remis en place. Ils restent de côté."
        ]
    );
}

/// Un seul des deux dossiers de cache est touché : l'autre peut revenir, et la phrase ne
/// propose pas de supprimer toute la ligne.
#[test]
fn a_row_with_something_left_to_restore_keeps_its_button() {
    let (bench, env) = bench();
    let one = [Selector::Item(0)];
    let mut prepared = prepare_purge("2", Some(&one), &env, &FsQuarantine).unwrap();
    let plan = prepared.plan.take().unwrap();
    assert!(!purge(prepared, plan.approve(), &mut |_, _| {}).has_failure());
    let vivaldi = &aside(&bench)[1];
    assert_eq!(vivaldi["files"], "24\u{a0}fichiers");
    assert_eq!(vivaldi["restorable"], true);
    assert_eq!(
        vivaldi["problem"],
        "Une partie du cache de Vivaldi a déjà été supprimée. 12\u{a0}fichiers ne peuvent plus \
         être remis en place."
    );
}

/// Retire de la quarantaine d'exemple ce que `gone` choisit par son origine.
fn lose(env: &DemoEnvironment, execution: usize, gone: &str) {
    let listing = list(env, &FsQuarantine).unwrap();
    let elements = listing.executions[execution].elements.as_ref().unwrap();
    for element in elements {
        let origin = element.state.planned.origin.to_string_lossy();
        if origin.contains(gone) && element.in_quarantine.exists() {
            std::fs::remove_file(&element.in_quarantine).unwrap();
        }
    }
}

/// Rien à supprimer : la phrase ne le propose pas.
#[test]
fn a_lost_rest_is_never_offered_for_deletion() {
    let (bench, env) = bench();
    lose(&env, 2, "Opera");
    let opera = &aside(&bench)[0];
    assert_eq!(
        (&opera["restorable"], &opera["deletable"], &opera["problem"]),
        (
            &json!(false),
            &json!(false),
            &json!(
                "Une partie du cache d'Opera a déjà été supprimée. 20\u{a0}fichiers à vérifier : \
                 voir la liste."
            )
        )
    );
}

/// Le dossier touché a disparu : le bouton reste pour l'autre, qui est intact.
#[test]
fn a_lost_folder_does_not_hide_the_button_of_the_other() {
    let (bench, env) = bench();
    let one = [Selector::Item(0)];
    let mut prepared = prepare_purge("2", Some(&one), &env, &FsQuarantine).unwrap();
    let plan = prepared.plan.take().unwrap();
    assert!(!purge(prepared, plan.approve(), &mut |_, _| {}).has_failure());
    lose(&env, 1, "Cache_Data");
    let vivaldi = &aside(&bench)[1];
    assert_eq!(vivaldi["restorable"], true);
    assert_eq!(
        vivaldi["problem"],
        "Une partie du cache de Vivaldi a déjà été supprimée. 12\u{a0}fichiers à vérifier : voir \
         la liste."
    );
}

/// Un fichier remplacé reste de côté : la boîte dit que son cache ne reviendra plus.
#[test]
fn a_file_left_from_a_whole_cache_is_said_in_the_box() {
    let (bench, env) = bench();
    let vivaldi = aside(&bench)[1].clone();
    // Avant la boîte, qui tient le verrou.
    let listing = list(&env, &FsQuarantine).unwrap();
    let boxed = || {
        let id = json!({ "id": vivaldi["id"] });
        bench.call("prepare_deletion", id).unwrap()
    };
    assert_eq!(boxed()["excluded"], Value::Null);
    let page = &listing.executions[1].elements.as_ref().unwrap()[0].in_quarantine;
    let other = env.temp.join("autre");
    std::fs::write(&other, "un autre fichier").unwrap();
    std::fs::remove_file(page).unwrap();
    std::fs::rename(&other, page).unwrap();
    assert_eq!(
        boxed()["excluded"],
        "1\u{a0}fichier introuvable, illisible ou remplacé ne sera pas supprimé. Ce qui reste \
         d'un cache de navigateur ne pourra plus être remis en place."
    );
}

/// Opera range un même profil à deux endroits : c'en est un seul.
#[test]
fn an_opera_profile_in_two_places_is_counted_once() {
    let (bench, env) = bench();
    let opera = r"Opera Software\Opera Stable";
    let (local, roaming) = (env.caches.local.unwrap(), env.caches.roaming.unwrap());
    world::fake_browser(&local.join(opera), &roaming.join(opera), &["Default"], 1024).unwrap();
    let exam = analyse(&bench);
    let phrase = row(&exam, "opera.cache")["phrase"].as_str().unwrap();
    assert!(phrase.starts_with("Copies de pages"), "{phrase}");
}

#[test]
fn every_fake_browser_is_inside_the_demo_folder() {
    let (_bench, env) = bench();
    use zaki_application::Environment;
    let base = env.home.parent().unwrap();
    for var in zaki_domain::RootVar::ALL {
        let mut roots = env.reserved(var);
        roots.extend(env.roots(var).into_iter().flatten());
        for root in roots {
            assert!(Path::starts_with(&root, base), "{}", root.display());
        }
    }
}
