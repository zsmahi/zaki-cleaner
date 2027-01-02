//! Garde des sources (`crates/*/src`) : Zaki n'ouvre aucune connexion et ne lance aucun
//! programme qui le ferait à sa place (ADR 0012).

use std::collections::BTreeMap;
use std::fs;

#[path = "support/source.rs"]
mod source;
use source::{code_only, line_of, production_code, sources, workspace};

/// Modules du réseau et programmes lancés, en Rust et sous Windows.
const FORBIDDEN: [&str; 14] = [
    "std::net",
    "net::",
    "TcpStream",
    "UdpSocket",
    "ToSocketAddrs",
    "UnixStream",
    "WinSock",
    "WinHttp",
    "WinInet",
    "Networking",
    "ShellExecute",
    "Command::new",
    "process::Command",
    "CreateProcess",
];

fn found(code: &str) -> Option<(usize, &'static str)> {
    let at = |call| Some((line_of(code, code.find(call)?), call));
    FORBIDDEN.into_iter().find_map(at)
}

#[test]
fn no_source_opens_a_connection() {
    let files = sources();
    assert!(files.len() > 30, "{}", files.len());
    for file in files {
        // Les tests, eux, lancent `mklink`.
        let code = code_only(&fs::read_to_string(&file).unwrap());
        let code = production_code(&code, &mut BTreeMap::new());
        assert_eq!(found(&code), None, "{}", file.display());
    }
    let mut read = 0;
    for entry in fs::read_dir(workspace().join("crates")).unwrap() {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        assert_eq!(found(&text), None, "{}", manifest.display());
        read += 1;
    }
    assert_eq!(read, 5);
}

#[test]
fn the_guard_sees_a_connection() {
    for code in [
        "use std::net::TcpStream;",
        "use std::{fs, net::IpAddr};",
        "Command::new(name)",
    ] {
        assert!(found(code).is_some(), "{code}");
    }
}
