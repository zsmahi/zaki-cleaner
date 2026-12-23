//! Les commandes de `zaki`, sans le processus : `main` assemble les vrais
//! adaptateurs, les tests en injectent d'autres.

#![forbid(unsafe_code)]

pub mod clean;
pub mod purge;
pub mod question;
pub mod render;
pub mod restore;
pub mod summary;
