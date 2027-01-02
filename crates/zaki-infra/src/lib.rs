//! Adaptateurs système de Zaki Cleaner : lecture du disque et de l'environnement.
//!
//! `unsafe` n'est permis que dans `sys` et `destroy`, fonction par fonction, avec
//! un commentaire `SAFETY` par bloc.

#![deny(unsafe_code)]
#![warn(clippy::undocumented_unsafe_blocks)]

mod cache_roots;
mod crc32;
mod destroy;
mod env;
mod fs;
mod history_file;
/// Lecture de l'identité, partagée par le scan et l'exécution. Publique pour les canaris.
#[doc(hidden)]
pub mod identity;
mod journal_file;
mod language;
mod profiles;
mod quarantine;
mod store;
/// Couche basse : appels système isolés. Publique pour les preuves de
/// `tests/proofs.rs` et les canaris, cachée de la documentation : les autres
/// crates n'ont pas à s'en servir.
#[doc(hidden)]
pub mod sys;

pub use cache_roots::CacheRoots;
pub use env::SystemEnvironment;
pub use fs::StdFileSystem;
pub use language::system_language;
pub use quarantine::{FsQuarantine, LockedFsQuarantine};
pub use sys::{DiskSpace, disk_space, show_error, system_build};

// Pièces de `FsQuarantine`, publiques pour les tests d'intégration seulement : la
// CLI passe par `FsQuarantine` et les cas d'usage, qui tiennent le verrou et la
// réconciliation. Cachées de la documentation.
#[doc(hidden)]
pub use destroy::{ElementToDestroy, VerifiedFiles, destroy};
#[doc(hidden)]
pub use journal_file::{JournalContent, JournalFile, LockError, QuarantineLock, Unreadable};
#[doc(hidden)]
pub use store::{Destination, FsQuarantineStore, Moved, OpenTarget, prepare_store};
#[cfg(unix)]
#[doc(hidden)]
pub use store::{check_destination_owner, check_store_metadata};
