//! Le guide des testeurs (`docs/testeur.txt`) : une page, et des boutons qui existent.

const GUIDE: &str = include_str!("../../../docs/testeur.txt");
const TEXTS: &str = include_str!("../src/page.rs");

#[test]
fn guide_names_real_buttons() {
    // « Supprimer\ndéfinitivement… » : une coupure de ligne n'est qu'une espace.
    let guide = GUIDE.split_whitespace().collect::<Vec<_>>().join(" ");
    let named: Vec<&str> = guide
        .split("« ")
        .skip(1)
        .map(|rest| rest.split(" »").next().unwrap())
        .filter(|name| *name != "Démarrage rapide") // un réglage d'Edge
        .collect();
    assert!(named.len() >= 6, "{named:?}");
    for name in named {
        assert!(TEXTS.contains(&format!(": \"{name}\", \"")), "{name}");
    }
}

#[test]
fn guide_fits_on_one_page() {
    assert!(GUIDE.lines().count() <= 60);
    let longest = GUIDE.lines().map(|line| line.chars().count()).max();
    assert!(longest <= Some(80), "{longest:?}");
}

/// La version du guide est celle du programme.
#[test]
fn guide_is_about_this_version() {
    let version = env!("CARGO_PKG_VERSION");
    assert!(GUIDE.starts_with(&format!("ZAKI CLEANER {version},")));
    assert!(GUIDE.contains(&format!("zaki-cleaner-{version}-preversion.zip")));
    assert!(GUIDE.contains(&format!("version de Zaki ({version})")));
}
