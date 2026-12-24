//! Parcours du disque en lecture seule : aucun lien ni point d'analyse n'est traversé.
//!
//! Quelques fils lisent les dossiers et écartent les fichiers trop récents ; le fil appelant
//! reçoit les entrées une à une. L'ordre d'arrivée varie d'un parcours à l'autre : le scan trie son rapport.

use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Condvar, Mutex};
use std::thread;

use zaki_application::{FileSystem, IssueKind, ScanIssue, TooRecent, Visited, Visitor};
use zaki_domain::Candidate;

use crate::identity;

/// Mesuré le 24 décembre 2026 : au-delà, le processeur travaille plus pour peu de temps gagné.
const THREADS: usize = 4;
/// Entrées lues d'avance, à une près par fil : ce qu'un arrêt laisse perdre.
const AHEAD: usize = 64;

pub struct StdFileSystem;

impl FileSystem for StdFileSystem {
    fn visit(&self, root: &Path, too_recent: TooRecent, visitor: Visitor) {
        // Une racine qui est un lien n'est pas même ouverte.
        if fs::symlink_metadata(root).is_ok_and(|metadata| is_link(&metadata)) {
            return;
        }
        let folders = &Folders::starting_at(root);
        thread::scope(|scope| {
            let (sender, entries) = sync_channel(AHEAD);
            for _ in 0..THREADS {
                let sender = sender.clone();
                scope.spawn(move || {
                    while let Some(folder) = folders.next() {
                        let _reading = Reading(folders);
                        // Un envoi refusé : le parcours est arrêté, `next` le dira.
                        let _ = list(&folder, folders, too_recent, &sender);
                    }
                });
            }
            // Il ne reste que les envois des fils : `entries` finit avec eux.
            drop(sender);
            for entry in entries {
                if visitor(entry).is_break() {
                    folders.stop();
                    break;
                }
            }
        });
    }
}

/// Dossiers trouvés et pas encore lus, partagés entre les fils.
struct Folders {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    waiting: Vec<PathBuf>,
    /// Dossiers en cours de lecture : ils peuvent encore en donner d'autres.
    reading: usize,
    stopped: bool,
}

impl Folders {
    fn starting_at(root: &Path) -> Self {
        Self {
            state: Mutex::new(State {
                waiting: vec![root.to_path_buf()],
                reading: 0,
                stopped: false,
            }),
            changed: Condvar::new(),
        }
    }

    /// Le prochain dossier à lire, attendu s'il le faut ; `None` : le parcours est fini.
    fn next(&self) -> Option<PathBuf> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.stopped {
                return None;
            }
            if let Some(folder) = state.waiting.pop() {
                state.reading += 1;
                return Some(folder);
            }
            if state.reading == 0 {
                return None;
            }
            state = self.changed.wait(state).unwrap();
        }
    }

    fn stopped(&self) -> bool {
        self.state.lock().unwrap().stopped
    }

    fn add(&self, folder: PathBuf) {
        self.state.lock().unwrap().waiting.push(folder);
        self.changed.notify_one();
    }

    fn stop(&self) {
        self.state.lock().unwrap().stopped = true;
        self.changed.notify_all();
    }
}

/// Une lecture en cours. Finie même par une panique, sans quoi les autres fils attendraient
/// sans fin.
struct Reading<'a>(&'a Folders);

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().reading -= 1;
        self.0.changed.notify_all();
    }
}

/// Donne le dossier et chacune de ses entrées, et met ses sous-dossiers en attente. `Break` : plus
/// personne ne reçoit.
fn list(
    folder: &Path,
    folders: &Folders,
    too_recent: TooRecent,
    sender: &SyncSender<Visited>,
) -> ControlFlow<()> {
    let give = |entry| match sender.send(entry) {
        Ok(()) => ControlFlow::Continue(()),
        Err(_) => ControlFlow::Break(()),
    };
    let fail = |path: &Path, error: &io::Error| give(Visited::Read(Err(issue(path, error))));
    // Le dossier lui-même, même vide : un arbre de dossiers vides s'arrête donc aussi.
    give(Visited::Other)?;
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return fail(folder, &error),
    };
    for (n, entry) in entries.enumerate() {
        // Ni un sous-dossier ni un lien ne passe par `give`, qui dirait l'arrêt.
        if folders.stopped() {
            return ControlFlow::Break(());
        }
        // Avant la première entrée : le dossier a pu devenir un lien pendant l'attente. Aucun
        // fichier de derrière n'est alors donné ni ouvert. Un dossier vide ne coûte rien.
        if n == 0 {
            match fs::symlink_metadata(folder) {
                Ok(metadata) if is_link(&metadata) => break,
                Ok(_) => {}
                Err(error) => return fail(folder, &error),
            }
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                fail(folder, &error)?;
                continue;
            }
        };
        if is_reparse_point(&entry) {
            continue;
        }
        let path = entry.path();
        // Le type de l'entrée elle-même : un lien n'est ni un dossier ni un fichier.
        let visited = match entry.file_type() {
            Ok(kind) if kind.is_dir() => {
                folders.add(path);
                continue;
            }
            Ok(kind) if kind.is_file() && listed_recent(&entry, &path, too_recent) => {
                Visited::Recent
            }
            Ok(kind) if kind.is_file() => {
                Visited::Read(candidate(&path).map_err(|error| issue(&path, &error)))
            }
            Ok(_) => Visited::Other,
            Err(error) => Visited::Read(Err(issue(&path, &error))),
        };
        give(visited)?;
    }
    ControlFlow::Continue(())
}

/// Trop récent d'après les dates que donne déjà le dossier, sans ouvrir le fichier ? Elles
/// peuvent être en retard sur les vraies (lien physique) : elles écartent un fichier, mais
/// seule sa lecture le propose. Un fichier écarté ici et illisible n'est pas signalé.
#[cfg(windows)]
fn listed_recent(entry: &DirEntry, path: &Path, too_recent: TooRecent) -> bool {
    let dates = entry.metadata().ok().map(|m| (m.modified(), m.created()));
    matches!(dates, Some((Ok(modified), Ok(created))) if too_recent(path, modified.max(created)))
}

/// Unix : le dossier ne donne pas les dates, et lire un fichier ne l'ouvre pas.
#[cfg(unix)]
fn listed_recent(_entry: &DirEntry, _path: &Path, _too_recent: TooRecent) -> bool {
    false
}

/// Candidat lu par la même conversion que l'exécution (`identity`) : jamais
/// `fs::metadata`, qui suivrait les liens.
fn candidate(path: &Path) -> io::Result<Candidate> {
    #[cfg(unix)]
    {
        let metadata = fs::symlink_metadata(path)?;
        identity::candidate(path, &identity::RawStat::from_metadata(&metadata))
    }
    #[cfg(windows)]
    {
        // Appelé après le filtre des points d'analyse ; le handle s'ouvre de toute
        // façon sur l'entrée elle-même, jamais sur la cible d'un lien.
        let file = crate::sys::open_for_identity(path)?;
        identity::read_handle(&file, path)
    }
}

fn issue(path: &Path, error: &io::Error) -> ScanIssue {
    ScanIssue {
        path: Some(path.to_path_buf()),
        kind: match error.kind() {
            io::ErrorKind::PermissionDenied => IssueKind::PermissionDenied,
            io::ErrorKind::NotFound => IssueKind::Vanished,
            _ => IssueKind::Other(error.to_string()),
        },
    }
}

/// Un lien : son type le dit sous Unix, et il n'est jamais traversé.
#[cfg(unix)]
fn is_reparse_point(_entry: &DirEntry) -> bool {
    false
}

/// Un point d'analyse (jonction, lien) n'est ni donné ni traversé. Sous Windows, la liste du
/// dossier porte déjà ses attributs : rien n'est relu, et rien ne peut échouer.
#[cfg(windows)]
fn is_reparse_point(entry: &DirEntry) -> bool {
    entry.metadata().is_ok_and(|metadata| is_link(&metadata))
}

#[cfg(unix)]
fn is_link(metadata: &Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(windows)]
fn is_link(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un fil arrêté au milieu d'un dossier de sous-dossiers, qui n'envoie rien pour eux, ne
    /// l'énumère pas jusqu'au bout.
    #[test]
    fn a_stopped_thread_leaves_a_folder_of_folders() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..20 {
            fs::create_dir(dir.path().join(n.to_string())).unwrap();
        }
        let folders = Folders::starting_at(dir.path());
        let folder = folders.next().unwrap();
        folders.stop();
        let (sender, _entries) = sync_channel(AHEAD);
        let _ = list(&folder, &folders, &|_, _| false, &sender);
        assert_eq!(folders.state.lock().unwrap().waiting.len(), 0);
    }
}
