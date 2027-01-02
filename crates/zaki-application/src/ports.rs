//! Ports : ce que les cas d'usage attendent du système, sans le connaître.

use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use zaki_domain::{
    Candidate, Detail, Failure, HistoryNote, IgnoreReason, InvalidProtectedPath, Platform,
    ProtectedPaths, Record, RootVar, Seen, Shown, TargetIdentity,
};

use crate::quarantine::QuarantineRefused;
use crate::scan::{ScanIssue, SkipReason};

/// Une entrée d'un parcours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Visited {
    /// Un fichier lu, ou un problème du parcours ou de la lecture.
    Read(Result<Candidate, ScanIssue>),
    /// Un fichier que son dossier dit trop récent, ou que sa règle ne prend pas, laissé sans l'ouvrir.
    Recent,
    /// Toute autre entrée.
    Other,
}

/// Appelé à chaque entrée d'un parcours ; `Break` l'arrête.
pub type Visitor<'a> = &'a mut dyn FnMut(Visited) -> ControlFlow<()>;

/// Ce fichier est-il trop récent, ou d'une forme que sa règle ne prend pas, d'après son chemin et la plus récente des dates de
/// modification et de création que donne son dossier ? Appelé de plusieurs fils à la fois.
pub type TooRecent<'a> = &'a (dyn Fn(&Path, SystemTime) -> bool + Sync);

/// Parcours en lecture seule d'une racine.
pub trait FileSystem {
    /// Donne à `visitor` chaque entrée, au fil du parcours et sans ordre promis, et s'arrête
    /// dès qu'il le demande.
    /// Un fichier que `too_recent` écarte peut être laissé sans l'ouvrir ; les autres sont lus.
    fn visit(&self, root: &Path, too_recent: TooRecent, visitor: Visitor);
    /// Tous les fichiers et problèmes du parcours d'un coup, sans rien écarter.
    fn walk(&self, root: &Path) -> Vec<Result<Candidate, ScanIssue>> {
        let mut entries = Vec::new();
        self.visit(root, &|_, _| false, &mut |entry| {
            if let Visited::Read(read) = entry {
                entries.push(read);
            }
            ControlFlow::Continue(())
        });
        entries
    }
}

/// Dossier de cache d'un profil de navigateur, contrôlé maintenant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheFolder {
    pub path: PathBuf,
    /// Absent, illisible, ou un lien à un niveau de son chemin : rien n'y est pris ni remis.
    pub unusable: Option<SkipReason>,
}

/// Les processus en font partie : l'analyse écarte un navigateur ouvert avant de rien y lire.
pub trait Environment: Processes {
    fn platform(&self) -> Platform;
    /// Chemin canonique de la racine.
    fn resolve(&self, var: RootVar) -> Result<PathBuf, ScanIssue>;
    /// Liste blanche des racines, en chemins canoniques.
    fn allowed_roots(&self, var: RootVar) -> Vec<PathBuf>;
    /// Racines à parcourir : une seule, sauf pour un navigateur, qui en a par profil.
    fn roots(&self, var: RootVar) -> Vec<Result<PathBuf, ScanIssue>> {
        vec![self.resolve(var)]
    }
    /// Second contrôle d'une racine rendue par `roots`. Égalité des chaînes : `Path ==`
    /// confondrait `C:` et `c:`, ou `/tmp/` et `/tmp`.
    fn accepts(&self, var: RootVar, root: &Path) -> bool {
        let same = |allowed: &PathBuf| allowed.as_os_str() == root.as_os_str();
        self.allowed_roots(var).iter().any(same)
    }
    /// Dossier de cache qui contient `path`, pour un navigateur : même forme et mêmes contrôles
    /// que `accepts`. `None` : `path` n'est dans aucun. Par défaut, rien d'un navigateur ne
    /// peut donc être déplacé ni remis.
    fn cache_folder(&self, _var: RootVar, _path: &Path) -> Option<CacheFolder> {
        None
    }
    /// Dossiers que la quarantaine ne doit pas recouvrir. Pour un navigateur, tout son
    /// emplacement : ses profils ne sont pas lus pour cela. Sans valeur par défaut : une
    /// enveloppe qui l'oublierait perdrait ce contrôle en silence.
    fn reserved(&self, var: RootVar) -> Vec<PathBuf>;
    fn protected_paths(&self) -> Result<ProtectedPaths, InvalidProtectedPath>;
    fn now(&self) -> SystemTime;
    /// Dossier de la quarantaine, canonique même s'il n'existe pas encore
    /// (ancêtre existant canonisé, suivi des noms manquants). Rien n'est créé.
    fn quarantine_dir(&self) -> Result<PathBuf, QuarantineRefused>;
    /// Dossier personnel, canonique.
    fn home_dir(&self) -> Result<PathBuf, QuarantineRefused>;
}

/// Programmes lancés sur la machine : leurs noms, rien d'autre. Aucun n'est ouvert.
pub trait Processes {
    /// Un nom de fichier par processus. Une erreur : la liste n'a pas pu être lue.
    fn names(&self) -> io::Result<Vec<String>>;
}

/// Issue d'un élément qui ne finit pas en quarantaine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// La cible a changé, a disparu ou est désormais protégée : pas un échec.
    Ignored(IgnoreReason),
    Failed(Failure),
}

/// Ce que la cible doit respecter à l'exécution : être sous la racine recontrôlée
/// et hors des chemins protégés, sur son chemin réel.
pub struct RootCheck {
    pub root: PathBuf,
    pub protected: ProtectedPaths,
}

/// Quarantaine d'une exécution, découpée en étapes pour qu'un test agisse entre
/// deux d'entre elles. Rien n'est jamais remplacé.
pub trait QuarantineStore {
    /// Cible ouverte sans suivre de lien et contrôlée sur son chemin réel.
    type Target;
    /// Élément déplacé dans la quarantaine.
    type Moved;

    /// Volume de la quarantaine.
    fn volume(&self) -> u64;
    fn open_target(&self, path: &Path, check: &RootCheck) -> Result<Self::Target, Outcome>;
    /// Relit la cible ouverte, par la même fonction que le scan.
    fn reread(&self, target: &Self::Target) -> Result<Candidate, Outcome>;
    /// Déplace la cible sous le numéro `item`, sans écrasement.
    fn move_in(&self, target: Self::Target, item: u64) -> Result<Self::Moved, Outcome>;
    /// Ce qui porte le numéro `item`, sans suivre de lien. Une erreur : le disque
    /// n'a pas pu être lu.
    fn seen_in_quarantine(&self, item: u64) -> io::Result<Seen>;
    /// Ce qui se trouve à `path`, sans suivre de lien. Une erreur : le disque n'a
    /// pas pu être lu.
    fn seen_at(&self, path: &Path) -> io::Result<Seen>;
    /// Chemin complet de l'élément numéro `item`, pour le rapport.
    fn path_in_quarantine(&self, item: u64) -> PathBuf;
    /// Remet l'élément à sa place, sans écrasement.
    fn move_back(&self, moved: Self::Moved) -> Result<(), Outcome>;
    /// Unix : rend durables les deux entrées de dossier touchées.
    fn sync_dirs(&self, moved: &Self::Moved) -> io::Result<()>;

    /// Dossier où restaurer : le parent de `origin`.
    type Destination;
    /// Ouvre le parent de `origin` depuis la racine contrôlée, composant par
    /// composant, sans suivre de lien ; Unix : chaque dossier existant sous la
    /// racine appartient à l'utilisateur. Un dossier manquant est créé sous la
    /// racine (Unix : 0700). Rend les dossiers créés, même en cas d'échec.
    fn open_destination(
        &self,
        origin: &Path,
        check: &RootCheck,
    ) -> (Vec<PathBuf>, Result<Self::Destination, Failure>);
    /// Déplace l'élément `item` dans le dossier ouvert, sous son nom d'origine,
    /// sans écrasement : un fichier ordinaire seulement. Rend son identité lue
    /// avant le déplacement, et la synchronisation des dossiers (Unix), dont un
    /// échec arrête tout.
    fn move_out(
        &self,
        item: u64,
        destination: Self::Destination,
    ) -> Result<(TargetIdentity, io::Result<()>), Failure>;

    /// Ce qui porte le numéro `item`, avec ce qu'une purge affiche. Une erreur : le
    /// disque n'a pas pu être lu.
    fn inspect(&self, item: u64) -> io::Result<Inspected>;
    /// Élément ouvert pour être détruit.
    type Element<'a>
    where
        Self: 'a;
    /// Vérifie les dossiers, ouvre l'élément et le relit : le moindre écart avec ce qui
    /// a été affiché est « changé ».
    fn open_for_purge(&self, shown: &Shown) -> Result<Self::Element<'_>, Outcome>;
    /// Place sur le disque de l'élément ouvert, lue maintenant.
    fn allocated(&self, element: &Self::Element<'_>) -> Option<u64>;
    /// Détruit l'élément ouvert, et lui seul.
    fn purge_element(&self, element: Self::Element<'_>) -> Result<(), Failure>;
    /// Unix : rend durable l'entrée retirée du dossier des fichiers.
    fn sync_files(&self) -> io::Result<()>;
    /// Une erreur : un dossier de la quarantaine a été déplacé ou remplacé.
    fn still_in_place(&self) -> io::Result<()>;
}

/// Ce que montre un numéro du dossier des fichiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inspected {
    Nothing,
    File {
        identity: TargetIdentity,
        links: u64,
        /// `None` : la place sur le disque n'a pas pu être lue.
        allocated: Option<u64>,
    },
    /// Dossier, lien, jonction ou autre.
    NotAFile,
}

/// Type d'une entrée du disque, sans suivre de lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Nothing,
    File,
    Directory,
    /// Windows : lien symbolique vers un dossier, ou jonction.
    DirectoryLink,
    /// Tout autre lien ; sous Unix, tout lien.
    FileLink,
    Other,
    Unreadable,
}

/// Une entrée du dossier des fichiers d'une exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundEntry {
    pub path: PathBuf,
    /// Son numéro, si son nom en est un.
    pub item: Option<u64>,
    pub kind: EntryKind,
    /// Pour un fichier ; `None` : illisible.
    pub links: Option<u64>,
    pub allocated: Option<u64>,
}

/// Journal d'une exécution, en ajout seul : chaque ajout est synchronisé avant de
/// rendre la main. Une erreur arrête tout.
pub trait Journal {
    fn append(&mut self, record: &Record) -> io::Result<()>;
    /// Une erreur : le journal sur le disque n'est plus celui qui est ouvert (effacé,
    /// déplacé, remplacé), ou n'a plus la longueur écrite. Un ajout n'y laisserait
    /// aucune trace.
    fn still_on_disk(&self) -> io::Result<()>;
}

/// Pourquoi une commande ne peut pas toucher la quarantaine : code 1, rien n'est fait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuarantineUnavailable {
    Refused(QuarantineRefused),
    /// Une autre commande la tient.
    Locked,
    Io(Detail),
}

/// La quarantaine sur disque. Le cas d'usage valide son dossier avant tout appel.
pub trait Quarantine {
    type Locked: LockedQuarantine;
    /// Volume du dossier validé `dir`, sans rien créer : celui de son plus proche
    /// ancêtre existant, où il sera créé.
    fn volume(&self, dir: &Path) -> io::Result<u64>;
    /// Crée `dir` s'il manque (privé) et le vérifie, puis prend son verrou
    /// exclusif, libéré quand la valeur rendue est abandonnée.
    fn lock(&self, dir: &Path) -> Result<Self::Locked, QuarantineUnavailable>;
    /// Ce que montre `path` maintenant, sans suivre de lien : pour l'affichage seul.
    fn kind_of(&self, path: &Path) -> EntryKind;
}

/// Quarantaine verrouillée : le seul accès à ses exécutions.
pub trait LockedQuarantine {
    type Store: QuarantineStore;
    type Journal: Journal;
    /// Noms des exécutions, de la plus ancienne à la plus récente.
    fn executions(&self) -> io::Result<Vec<String>>;
    /// Tout ce que contient le dossier des fichiers, attendu ou non, même si le journal
    /// est illisible. Une erreur : le dossier n'a pas pu être vérifié ou lu.
    fn contents(&self, name: &str) -> io::Result<Vec<FoundEntry>>;
    /// Exécution existante : journal ouvert en ajout (sa queue invalide sera
    /// tronquée avant tout ajout), ses enregistrements, son dossier des fichiers.
    /// Erreur : l'exécution est illisible.
    fn open(&self, name: &str) -> Result<Execution<Self::Journal, Self::Store>, Detail>;
    /// Nouvelle exécution au nom inédit, journal vide et synchronisé.
    fn create(&self) -> io::Result<Execution<Self::Journal, Self::Store>>;
    /// Ajoute une ligne à l'historique de l'exécution `name`, synchronisée (ADR 0011). Une erreur
    /// ne change jamais ce que fait l'opération.
    fn note_history(&self, name: &str, note: &HistoryNote) -> io::Result<()>;
    /// Les lignes de son historique, `None` pour une ligne abîmée ; aucune s'il est absent ou
    /// illisible. Pour l'écran de l'historique seul.
    fn past_notes(&self, name: &str) -> Vec<Option<HistoryNote>>;
}

/// Où en est une commande, avec le nombre d'éléments déjà traités.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// La liste d'un dossier de cache s'écrit au journal : rien de ce dossier ne bouge encore.
    Preparing(usize),
    /// Un élément de plus est traité.
    Done(usize),
}

impl Step {
    pub fn done(self) -> usize {
        match self {
            Self::Preparing(done) | Self::Done(done) => done,
        }
    }
}

/// Appelé à chaque étape, avec le total. Il ne rend rien : un avancement qui ne s'affiche pas
/// n'arrête aucune commande.
pub type Progress<'a> = &'a mut dyn FnMut(Step, usize);

/// Une exécution ouverte.
pub struct Execution<J, S> {
    pub name: String,
    pub journal: J,
    pub records: Vec<Record>,
    pub store: S,
}
