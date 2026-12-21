//! Adaptateurs système de Zaki Cleaner : lecture du disque et de l'environnement.
//!
//! `unsafe` n'est permis que dans `sys`, fonction par fonction, avec un
//! commentaire `SAFETY` par bloc.

#![deny(unsafe_code)]
#![warn(clippy::undocumented_unsafe_blocks)]

mod env;
mod fs;
#[cfg(unix)]
mod sys;

pub use env::SystemEnvironment;
pub use fs::StdFileSystem;
