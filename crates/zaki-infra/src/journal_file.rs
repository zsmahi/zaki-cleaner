//! Journal d'une exécution sur disque, en ajout seul, et verrou de la quarantaine.
//!
//! Une ligne par enregistrement : `<crc32 en hex> <champs séparés par des tabulations>\n`,
//! la somme portant sur les champs. Chemins en hexadécimal, sans perte : octets sous
//! Unix, unités UTF-16 sous Windows. Textes en hexadécimal de leur UTF-8. Nombres en
//! chiffres seulement ; dates en nanosecondes signées depuis l'époque Unix.
//!
//! Le journal est une entrée non fiable : une dernière ligne incomplète ou invalide
//! est écartée (et tronquée avant le prochain ajout) ; une ligne invalide ailleurs
//! rend l'exécution illisible. Une dernière ligne complète, à la somme juste mais au
//! contenu inconnu, n'est pas une écriture interrompue : illisible aussi (ADR 0005).

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use zaki_application::{Lang, text};
use zaki_domain::{
    Cause, Detail, Failure, Header, IgnoreReason, PURGE_SCHEMA, Planned, Record, RuleId,
    TargetIdentity,
};

use crate::crc32::crc32;
use crate::store::dir_id;

/// Nom du journal dans le dossier d'une exécution.
pub const JOURNAL: &str = "journal";
/// Dossier des fichiers numérotés d'une exécution.
pub const FILES: &str = "files";
/// Fichier du verrou, dans la quarantaine.
pub const LOCK: &str = "lock";

/// Exécution illisible : ni réconciliée ni restaurable.
#[derive(Debug)]
pub enum Unreadable {
    Io(io::Error),
    /// Ligne invalide (numérotée à partir de 1) ailleurs qu'en dernière position.
    Line(usize),
    /// Dernière ligne à la somme juste, au contenu inconnu : écrite par une version
    /// plus récente, jamais écartée.
    Unknown(usize),
    /// Le journal n'est pas un fichier ordinaire à un seul lien : il pourrait
    /// désigner un autre fichier, que la troncature abîmerait.
    NotRegular,
}

/// Contenu lu d'un journal.
#[derive(Debug, PartialEq, Eq)]
pub struct JournalContent {
    pub records: Vec<Record>,
    /// Une dernière ligne incomplète ou invalide a été écartée : à signaler.
    pub dropped_tail: bool,
}

/// Journal ouvert pour l'ajout.
#[derive(Debug)]
pub struct JournalFile {
    file: File,
    path: PathBuf,
    /// Longueur de la partie valide : tout ce qui suit est tronqué avant un ajout.
    valid_len: u64,
    /// Longueur du fichier à l'ouverture, puis après chaque ajout. Une autre longueur
    /// vient d'un autre programme : rien n'est tronqué ni ajouté.
    disk_len: u64,
    /// Une écriture ou une synchronisation a échoué : plus aucun ajout, car la
    /// longueur valide n'est plus sûre.
    broken: bool,
}

impl JournalFile {
    /// Crée le dossier de l'exécution (qui ne doit pas exister), son dossier des
    /// fichiers et un journal vide. Unix : dossiers en 0700, puis synchronisés.
    pub fn create(execution_dir: &Path) -> io::Result<Self> {
        create_private_dir(execution_dir)?;
        create_private_dir(&execution_dir.join(FILES))?;
        let path = execution_dir.join(JOURNAL);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        file.sync_all()?;
        sync_dir(execution_dir)?;
        if let Some(parent) = execution_dir.parent() {
            sync_dir(parent)?;
        }
        Ok(Self {
            file,
            path,
            valid_len: 0,
            disk_len: 0,
            broken: false,
        })
    }

    /// Ouvre un journal existant pour y ajouter (réconciliation, restauration).
    pub fn open(execution_dir: &Path) -> Result<(Self, JournalContent), Unreadable> {
        let path = execution_dir.join(JOURNAL);
        let mut file = open_journal(&path, true)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(Unreadable::Io)?;
        let (content, valid_len) = parse(&bytes)?;
        let journal = Self {
            file,
            path,
            valid_len,
            disk_len: bytes.len() as u64,
            broken: false,
        };
        Ok((journal, content))
    }

    /// Lecture seule.
    pub fn read(execution_dir: &Path) -> Result<JournalContent, Unreadable> {
        let mut file = open_journal(&execution_dir.join(JOURNAL), false)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(Unreadable::Io)?;
        parse(&bytes).map(|(content, _)| content)
    }

    /// Ajoute un enregistrement et synchronise. Une fin invalide laissée par un
    /// arrêt est d'abord tronquée : c'est la seule troncature permise.
    /// Après un échec, tout ajout est refusé.
    pub fn append(&mut self, record: &Record) -> io::Result<()> {
        if self.broken {
            return Err(Cause::JournalBroken.into());
        }
        let line = encode_line(record);
        let written = self.write_line(&line);
        match written {
            Ok(()) => {
                self.valid_len += line.len() as u64;
                self.disk_len = self.valid_len;
            }
            Err(_) => self.broken = true,
        }
        written
    }

    fn write_line(&mut self, line: &str) -> io::Result<()> {
        if self.file.metadata()?.len() != self.disk_len {
            return Err(Cause::JournalTouched.into());
        }
        if self.disk_len != self.valid_len {
            self.file.set_len(self.valid_len)?; // zaki: destruction autorisée (troncature du journal)
        }
        self.file.seek(SeekFrom::Start(self.valid_len))?;
        self.file.write_all(line.as_bytes())?;
        self.file.sync_all()
    }
}

impl zaki_application::Journal for JournalFile {
    fn append(&mut self, record: &Record) -> io::Result<()> {
        JournalFile::append(self, record)
    }

    fn still_on_disk(&self) -> io::Result<()> {
        let named = open_for_check(&self.path).map_err(|error| match error {
            Unreadable::Io(error) => Cause::JournalLost(Box::new(error.into())),
            _ => Cause::JournalReplaced,
        })?;
        if dir_id(&named)? != dir_id(&self.file)? {
            return Err(Cause::JournalReplaced.into());
        }
        if self.file.metadata()?.len() != self.disk_len {
            return Err(Cause::JournalModified.into());
        }
        Ok(())
    }
}

/// Verrou exclusif de la quarantaine, libéré à sa destruction ou à la mort du
/// processus. Une seule commande à la fois touche la quarantaine.
#[derive(Debug)]
pub struct QuarantineLock {
    _file: File,
}

#[derive(Debug)]
pub enum LockError {
    /// Une autre commande tient le verrou : pas d'attente.
    Locked,
    Io(io::Error),
}

impl QuarantineLock {
    pub fn acquire(store: &Path) -> Result<Self, LockError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(store.join(LOCK))
            .map_err(LockError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Locked),
            Err(std::fs::TryLockError::Error(error)) => Err(LockError::Io(error)),
        }
    }
}

/// Ouvre le journal lui-même, jamais la cible d'un lien, et le refuse s'il n'est
/// pas un fichier ordinaire à un seul lien.
fn open_journal(path: &Path, write: bool) -> Result<File, Unreadable> {
    let mut options = OpenOptions::new();
    refuse_links(options.read(true).write(write));
    // Unix : `O_NOFOLLOW` sur un lien donne `ELOOP`.
    #[cfg(unix)]
    let link = |error: &io::Error| error.raw_os_error() == Some(libc::ELOOP);
    #[cfg(windows)]
    let link = |_: &io::Error| false;
    let file = options.open(path).map_err(|error| {
        if link(&error) {
            Unreadable::NotRegular
        } else {
            Unreadable::Io(error)
        }
    })?;
    single_regular_file(file)
}

/// Ouvre ce qui porte le nom, jamais la cible d'un lien.
pub(crate) fn refuse_links(options: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `O_NONBLOCK` : un tube nommé mis à sa place est refusé, sans attendre.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
    }
}

fn single_regular_file(file: File) -> Result<File, Unreadable> {
    if is_single_regular_file(&file).map_err(Unreadable::Io)? {
        Ok(file)
    } else {
        Err(Unreadable::NotRegular)
    }
}

/// Le fichier qui porte le nom du journal, pour le comparer à celui qui est ouvert : les
/// contrôles de `open_journal`, sans droit de lire. Windows : ouvrir pour lire juste
/// après une écriture coûte environ 20 ms, deux fois par fichier purgé (plan v0.2.2,
/// levier 4). Un journal en suppression est refusé de même.
#[cfg(windows)]
fn open_for_check(path: &Path) -> Result<File, Unreadable> {
    single_regular_file(crate::sys::open_for_identity(path).map_err(Unreadable::Io)?)
}

#[cfg(unix)]
fn open_for_check(path: &Path) -> Result<File, Unreadable> {
    open_journal(path, false)
}

#[cfg(unix)]
pub(crate) fn is_single_regular_file(file: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    Ok(metadata.is_file() && metadata.nlink() == 1)
}

#[cfg(windows)]
pub(crate) fn is_single_regular_file(file: &File) -> io::Result<bool> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let metadata = file.metadata()?;
    let reparse = metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
    Ok(metadata.is_file() && !reparse && crate::sys::link_count(file)? == 1)
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(windows)]
fn create_private_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

/// Unix : rend durable l'entrée d'un dossier (création, renommage).
#[cfg(unix)]
pub(crate) fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Windows : les métadonnées des dossiers sont journalisées par NTFS.
#[cfg(windows)]
pub(crate) fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Lignes valides, puis longueur de la partie valide.
fn parse(bytes: &[u8]) -> Result<(JournalContent, u64), Unreadable> {
    let mut records = Vec::new();
    let mut valid_len = 0usize;
    let mut rest = bytes;
    let mut number = 0;
    while !rest.is_empty() {
        number += 1;
        let (line, complete) = match rest.iter().position(|&b| b == b'\n') {
            Some(end) => (&rest[..end], true),
            None => (rest, false),
        };
        let consumed = line.len() + usize::from(complete);
        let last = consumed == rest.len();
        match complete.then(|| decode_line(line)).flatten() {
            Some(record) => {
                records.push(record);
                valid_len += consumed;
            }
            None if last && complete && has_valid_checksum(line) => {
                return Err(Unreadable::Unknown(number));
            }
            None if last => {
                return Ok((
                    JournalContent {
                        records,
                        dropped_tail: true,
                    },
                    valid_len as u64,
                ));
            }
            None => return Err(Unreadable::Line(number)),
        }
        rest = &rest[consumed..];
    }
    Ok((
        JournalContent {
            records,
            dropped_tail: false,
        },
        valid_len as u64,
    ))
}

fn encode_line(record: &Record) -> String {
    let fields = encode_fields(record).join("\t");
    format!("{:08x} {fields}\n", crc32(fields.as_bytes()))
}

/// La somme en tête de la ligne est celle de ses champs, compris ou non.
pub(crate) fn has_valid_checksum(line: &[u8]) -> bool {
    line.split_at_checked(9)
        .is_some_and(|(sum, fields)| sum == format!("{:08x} ", crc32(fields)).as_bytes())
}

/// Une ligne n'est acceptée que sous sa seule écriture : réencodée, elle doit
/// redonner les mêmes octets (somme en minuscules, nombres sans zéro de tête,
/// hexadécimal en minuscules, dates exactes sur cet OS).
fn decode_line(line: &[u8]) -> Option<Record> {
    let line = std::str::from_utf8(line).ok()?;
    let (_, fields) = line.split_once(' ')?;
    let record = decode_fields(&fields.split('\t').collect::<Vec<_>>())?;
    (encode_line(&record).trim_end_matches('\n') == line).then_some(record)
}

fn encode_fields(record: &Record) -> Vec<String> {
    let item = |tag: &str, item: &u64| vec![tag.to_owned(), item.to_string()];
    match record {
        Record::Header(h) => vec![
            "H".into(),
            hex_text(&h.execution),
            time(h.scanned_at),
            time(h.approved_at),
            h.schema.to_string(),
        ],
        Record::Planned(p) => {
            let mut fields = vec!["P".into(), p.item.to_string(), hex_path(&p.origin)];
            fields.extend(identity(&p.identity));
            fields.extend([hex_text(&p.rule_id.0), p.rule_version.to_string()]);
            fields
        }
        Record::Done { item: n } => item("D", n),
        Record::PutBack { item: n } => item("B", n),
        Record::KeptModified {
            item: n,
            identity: id,
        } => {
            let mut fields = item("K", n);
            fields.extend(identity(id));
            fields
        }
        Record::Ignored { item: n, reason } => {
            let mut fields = item("I", n);
            fields.push(ignore_code(*reason).into());
            fields
        }
        Record::Failed { item: n, reason } => {
            let mut fields = item("F", n);
            fields.extend(failure(reason));
            fields
        }
        Record::NotExecuted { item: n } => item("N", n),
        Record::Missing { item: n } => item("M", n),
        Record::KeptSubstitute { item: n } => item("KS", n),
        Record::RestorePlanned {
            item: n,
            identity: id,
        } => {
            let mut fields = item("RP", n);
            fields.extend(identity(id));
            fields
        }
        Record::DirCreated { path } => vec!["DC".into(), hex_path(path)],
        Record::Restored { item: n } => item("R", n),
        Record::RestoreFailed { item: n, reason } => {
            let mut fields = item("RF", n);
            fields.extend(failure(reason));
            fields
        }
        Record::RestoreNotExecuted { item: n } => item("RN", n),
        Record::RestoreMissing { item: n } => item("RM", n),
        Record::Finished => vec!["E".into()],
        Record::SchemaRaised => vec!["S".into(), PURGE_SCHEMA.to_string()],
        Record::PurgePlanned {
            item: n,
            identity: id,
        } => {
            let mut fields = item("PP", n);
            fields.extend(identity(id));
            fields
        }
        Record::Purged { item: n } => item("PD", n),
        Record::PurgeIgnored { item: n } => item("PI", n),
        Record::PurgeFailed { item: n, reason } => {
            let mut fields = item("PF", n);
            fields.extend(failure(reason));
            fields
        }
        Record::PurgeNotExecuted { item: n } => item("PN", n),
        Record::PurgeFoundGone { item: n } => item("PG", n),
    }
}

fn decode_fields(fields: &[&str]) -> Option<Record> {
    let item = || number(fields.get(1)?);
    let record = match (fields[0], fields.len()) {
        ("H", 5) => Record::Header(Header {
            execution: utf8(fields[1])?,
            scanned_at: parse_time(fields[2])?,
            approved_at: parse_time(fields[3])?,
            schema: u32::try_from(number(fields[4])?).ok()?,
        }),
        ("P", 9) => Record::Planned(Planned {
            item: item()?,
            origin: path(fields[2])?,
            identity: parse_identity(&fields[3..7])?,
            rule_id: RuleId(utf8(fields[7])?),
            rule_version: u32::try_from(number(fields[8])?).ok()?,
        }),
        ("D", 2) => Record::Done { item: item()? },
        ("B", 2) => Record::PutBack { item: item()? },
        ("K", 6) => Record::KeptModified {
            item: item()?,
            identity: parse_identity(&fields[2..6])?,
        },
        ("I", 3) => Record::Ignored {
            item: item()?,
            reason: parse_ignore(fields[2])?,
        },
        ("F", 4) => Record::Failed {
            item: item()?,
            reason: parse_failure(fields[2], fields[3])?,
        },
        ("N", 2) => Record::NotExecuted { item: item()? },
        ("M", 2) => Record::Missing { item: item()? },
        ("KS", 2) => Record::KeptSubstitute { item: item()? },
        ("RP", 6) => Record::RestorePlanned {
            item: item()?,
            identity: parse_identity(&fields[2..6])?,
        },
        ("DC", 2) => Record::DirCreated {
            path: path(fields[1])?,
        },
        ("R", 2) => Record::Restored { item: item()? },
        ("RF", 4) => Record::RestoreFailed {
            item: item()?,
            reason: parse_failure(fields[2], fields[3])?,
        },
        ("RN", 2) => Record::RestoreNotExecuted { item: item()? },
        ("RM", 2) => Record::RestoreMissing { item: item()? },
        ("E", 1) => Record::Finished,
        ("S", 2) if number(fields[1])? == u64::from(PURGE_SCHEMA) => Record::SchemaRaised,
        ("PP", 6) => Record::PurgePlanned {
            item: item()?,
            identity: parse_identity(&fields[2..6])?,
        },
        ("PD", 2) => Record::Purged { item: item()? },
        ("PI", 2) => Record::PurgeIgnored { item: item()? },
        ("PF", 4) => Record::PurgeFailed {
            item: item()?,
            reason: parse_failure(fields[2], fields[3])?,
        },
        ("PN", 2) => Record::PurgeNotExecuted { item: item()? },
        ("PG", 2) => Record::PurgeFoundGone { item: item()? },
        _ => return None,
    };
    Some(record)
}

/// Chiffres seulement : ni signe, ni espace, ni séparateur. C'est aussi le nom de
/// l'élément dans le dossier des fichiers, qui ne peut donc rien désigner d'autre.
pub(crate) fn number(field: &str) -> Option<u64> {
    digits(field)?.parse().ok()
}

/// Le champ s'il n'est fait que de chiffres ASCII (`parse` accepterait un `+`).
fn digits(field: &str) -> Option<&str> {
    (!field.is_empty() && field.bytes().all(|b| b.is_ascii_digit())).then_some(field)
}

fn identity(id: &TargetIdentity) -> [String; 4] {
    [
        id.volume.to_string(),
        id.file.to_string(),
        id.size.to_string(),
        time(id.modified),
    ]
}

fn parse_identity(fields: &[&str]) -> Option<TargetIdentity> {
    Some(TargetIdentity {
        volume: number(fields[0])?,
        file: digits(fields[1])?.parse().ok()?,
        size: number(fields[2])?,
        modified: parse_time(fields[3])?,
    })
}

pub(crate) fn time(t: SystemTime) -> String {
    match t.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_nanos().to_string(),
        Err(before) => format!("-{}", before.duration().as_nanos()),
    }
}

pub(crate) fn parse_time(field: &str) -> Option<SystemTime> {
    let (negative, magnitude) = match field.strip_prefix('-') {
        Some(magnitude) => (true, magnitude),
        None => (false, field),
    };
    let nanos: u128 = digits(magnitude)?.parse().ok()?;
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    let span = Duration::new(secs, u32::try_from(nanos % 1_000_000_000).ok()?);
    if negative {
        UNIX_EPOCH.checked_sub(span)
    } else {
        UNIX_EPOCH.checked_add(span)
    }
}

fn ignore_code(reason: IgnoreReason) -> &'static str {
    match reason {
        IgnoreReason::Changed => "changed",
        IgnoreReason::Vanished => "vanished",
        IgnoreReason::Protected => "protected",
        IgnoreReason::NoLongerSelected => "unselected",
    }
}

fn parse_ignore(code: &str) -> Option<IgnoreReason> {
    Some(match code {
        "changed" => IgnoreReason::Changed,
        "vanished" => IgnoreReason::Vanished,
        "protected" => IgnoreReason::Protected,
        "unselected" => IgnoreReason::NoLongerSelected,
        _ => return None,
    })
}

fn failure(reason: &Failure) -> [String; 2] {
    let (code, message) = match reason {
        Failure::Locked => ("locked", String::new()),
        Failure::PermissionDenied => ("denied", String::new()),
        Failure::OtherVolume => ("volume", String::new()),
        Failure::Occupied => ("occupied", String::new()),
        Failure::Unsupported => ("unsupported", String::new()),
        Failure::Io(detail) => ("io", noted(detail)),
    };
    [code.into(), hex_text(&message)]
}

fn parse_failure(code: &str, message: &str) -> Option<Failure> {
    let message = utf8(message)?;
    let simple = |failure| message.is_empty().then_some(failure);
    match code {
        "locked" => simple(Failure::Locked),
        "denied" => simple(Failure::PermissionDenied),
        "volume" => simple(Failure::OtherVolume),
        "occupied" => simple(Failure::Occupied),
        "unsupported" => simple(Failure::Unsupported),
        "io" => Some(Failure::Io(parse_noted(message))),
        _ => None,
    }
}

/// Le texte d'un problème au journal : toujours en français, comme depuis la v0.2. Le changer
/// changerait le format.
fn noted(detail: &Detail) -> String {
    match detail {
        // Sa raison y est en anglais depuis la v0.2.
        Detail::Zaki(Cause::RenameRefused(reason)) => {
            format!("renommage impossible ({reason:?})")
        }
        _ => text::raw_detail(Lang::Fr, detail),
    }
}

/// Reconnaît ce que `noted` écrit, et ce qu'écrivaient les versions d'avant : il peut alors être
/// traduit. Tout autre texte est gardé.
fn parse_noted(message: String) -> Detail {
    let reasons = [
        IgnoreReason::Changed,
        IgnoreReason::Vanished,
        IgnoreReason::Protected,
        IgnoreReason::NoLongerSelected,
    ];
    let mut known = vec![
        Cause::DateOutOfRange,
        Cause::FutureDate,
        Cause::NoImmediateDeletion,
        Cause::OutsideRoot,
        Cause::RealPathOutsideRoot,
        Cause::RealPathChanged,
        Cause::FolderReplaced,
        Cause::NotFound,
        Cause::NotAFileInQuarantine,
        Cause::AbsentFromQuarantine,
        Cause::MissingFromQuarantine,
        Cause::ReplacedInQuarantine,
    ];
    known.extend(reasons.map(Cause::RenameRefused));
    if let Some(cause) = known
        .into_iter()
        .find(|cause| noted(&cause.clone().into()) == message)
    {
        return cause.into();
    }
    for folder in [
        Cause::FolderOnOtherVolume,
        Cause::FolderMoved,
        Cause::FolderNotLocked,
        Cause::FolderOfOther,
    ] {
        // Le chemin est au début ou à la fin : ce qui l'entoure est lu sur un chemin vide.
        let around = text::cause(Lang::Fr, &folder(PathBuf::new()));
        let path = (message.strip_suffix(&around)).or_else(|| message.strip_prefix(&around));
        if let Some(path) = path {
            return folder(path.into()).into();
        }
    }
    let status = message.strip_prefix("NTSTATUS inattendu : 0x");
    if let Some(status) = status.and_then(|hex| u32::from_str_radix(hex, 16).ok()) {
        return Cause::UnexpectedStatus(status.cast_signed()).into();
    }
    Detail::split(&message).unwrap_or(Detail::Noted(message))
}

fn hex_text(text: &str) -> String {
    hex_bytes(text.as_bytes())
}

fn utf8(field: &str) -> Option<String> {
    String::from_utf8(unhex_bytes(field)?).ok()
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hexadécimal en minuscules seulement : une seule écriture par valeur.
fn unhex_bytes(field: &str) -> Option<Vec<u8>> {
    if !field.len().is_multiple_of(2)
        || !field
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    (0..field.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&field[i..i + 2], 16).ok())
        .collect()
}

#[cfg(unix)]
fn hex_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    hex_bytes(path.as_os_str().as_bytes())
}

#[cfg(unix)]
fn path(field: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(unhex_bytes(
        field,
    )?)))
}

#[cfg(windows)]
fn hex_path(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .map(|unit| format!("{unit:04x}"))
        .collect()
}

#[cfg(windows)]
fn path(field: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let bytes = unhex_bytes(field)?;
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&units)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn id(file: u128) -> TargetIdentity {
        TargetIdentity {
            volume: 3,
            file,
            size: 42,
            modified: UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789),
        }
    }

    fn planned(item: u64, origin: PathBuf) -> Record {
        Record::Planned(Planned {
            item,
            origin,
            identity: id(u128::MAX - 1),
            rule_id: RuleId("temp.user".into()),
            rule_version: 2,
        })
    }

    fn every_record() -> Vec<Record> {
        let origin = std::env::temp_dir().join("a b\tc.tmp");
        vec![
            Record::Header(Header {
                execution: "20261222-1".into(),
                scanned_at: UNIX_EPOCH - Duration::new(5, 7),
                approved_at: UNIX_EPOCH + Duration::new(9, 1),
                schema: 1,
            }),
            planned(0, origin.clone()),
            Record::Done { item: 0 },
            Record::PutBack { item: 1 },
            Record::KeptModified {
                item: 2,
                identity: id(5),
            },
            Record::Ignored {
                item: 3,
                reason: IgnoreReason::NoLongerSelected,
            },
            Record::Failed {
                item: 4,
                reason: Failure::Locked,
            },
            Record::Failed {
                item: 5,
                reason: Failure::Io(Detail::Noted("disque plein\tou presque\n".into())),
            },
            Record::NotExecuted { item: 6 },
            Record::Missing { item: 7 },
            Record::KeptSubstitute { item: 8 },
            Record::RestorePlanned {
                item: 0,
                identity: id(5),
            },
            Record::DirCreated { path: origin },
            Record::Restored { item: 0 },
            Record::RestoreFailed {
                item: 2,
                reason: Failure::Occupied,
            },
            Record::RestoreNotExecuted { item: 2 },
            Record::RestoreMissing { item: 9 },
            Record::Finished,
            Record::SchemaRaised,
            Record::PurgePlanned {
                item: 0,
                identity: id(5),
            },
            Record::Purged { item: 0 },
            Record::PurgeIgnored { item: 1 },
            Record::PurgeFailed {
                item: 2,
                reason: Failure::PermissionDenied,
            },
            Record::PurgeNotExecuted { item: 3 },
            Record::PurgeFoundGone { item: 4 },
        ]
    }

    /// Chaque problème qui peut entrer au journal, et le texte exact que la v0.4.2 y écrivait.
    /// Ce texte fait partie du format : il ne change jamais, même si l'écran change.
    fn noted_causes() -> Vec<(Cause, &'static str)> {
        let folder = || PathBuf::from("/q/1");
        vec![
            (Cause::DateOutOfRange, "date hors limites"),
            (Cause::FutureDate, "date de modification dans le futur"),
            (
                Cause::NoImmediateDeletion,
                "suppression immédiate non prise en charge par ce système de fichiers",
            ),
            (Cause::OutsideRoot, "hors de la racine acceptée"),
            (Cause::RealPathOutsideRoot, "chemin réel hors de la racine"),
            (Cause::RealPathChanged, "le chemin réel du dossier a changé"),
            (
                Cause::FolderReplaced,
                "un lien ou un fichier à la place d'un dossier",
            ),
            (Cause::NotFound, "introuvable"),
            (
                Cause::RenameRefused(IgnoreReason::Changed),
                "renommage impossible (Changed)",
            ),
            (
                Cause::NotAFileInQuarantine,
                "pas un fichier ordinaire en quarantaine",
            ),
            (Cause::AbsentFromQuarantine, "absent de la quarantaine"),
            (Cause::MissingFromQuarantine, "introuvable en quarantaine"),
            (
                Cause::ReplacedInQuarantine,
                "un dossier ou un lien a pris sa place en quarantaine",
            ),
            (
                Cause::FolderOnOtherVolume(folder()),
                "/q/1 est sur un autre volume",
            ),
            (
                Cause::FolderMoved(folder()),
                "/q/1 a été déplacé ou remplacé",
            ),
            (
                Cause::FolderNotLocked(folder()),
                "/q/1 n'est plus le dossier verrouillé",
            ),
            (
                Cause::FolderOfOther(folder()),
                "dossier d'un autre utilisateur : /q/1",
            ),
            // Un caractère invisible reste tel quel : il n'est écrit `\u{…}` qu'à l'écran.
            (
                Cause::FolderMoved("/q/a\u{200d}b".into()),
                "/q/a\u{200d}b a été déplacé ou remplacé",
            ),
            (Cause::UnexpectedStatus(0x103), "NTSTATUS inattendu : 0x103"),
            (
                Cause::UnexpectedStatus(-1),
                "NTSTATUS inattendu : 0xffffffff",
            ),
        ]
    }

    #[test]
    fn noted_texts_never_change() {
        for (cause, text) in noted_causes() {
            assert_eq!(noted(&cause.clone().into()), text);
            assert_eq!(parse_noted(text.into()), cause.into());
        }
        // Une erreur du système : le message et le numéro, comme les écrit Rust.
        let error = io::Error::from_raw_os_error(5);
        assert_eq!(noted(&Detail::from(&error)), error.to_string());
        assert_eq!(parse_noted(error.to_string()), Detail::from(&error));
        // Un texte inconnu n'est ni perdu ni deviné.
        let unknown = Detail::Noted("disque plein".into());
        assert_eq!(parse_noted("disque plein".into()), unknown);
    }

    #[test]
    fn every_reason_round_trips() {
        let reasons = [
            IgnoreReason::Changed,
            IgnoreReason::Vanished,
            IgnoreReason::Protected,
            IgnoreReason::NoLongerSelected,
        ];
        let failures = [
            Failure::Locked,
            Failure::PermissionDenied,
            Failure::OtherVolume,
            Failure::Occupied,
            Failure::Unsupported,
            Failure::Io(Detail::Noted(String::new())),
            Failure::Io(Cause::FolderMoved("/q".into()).into()),
        ];
        let records = reasons
            .into_iter()
            .map(|reason| Record::Ignored { item: 1, reason })
            .chain(
                failures
                    .into_iter()
                    .map(|reason| Record::RestoreFailed { item: 1, reason }),
            );
        for record in records {
            let line = encode_line(&record);
            assert_eq!(
                decode_line(line.trim_end_matches('\n').as_bytes()),
                Some(record)
            );
        }
    }

    /// Ligne à la somme juste pour des champs donnés tels quels.
    fn signed(fields: &str) -> Vec<u8> {
        format!("{:08x} {fields}", crc32(fields.as_bytes())).into_bytes()
    }

    #[test]
    fn only_canonical_lines_are_accepted() {
        assert_eq!(decode_line(&signed("D\t7")), Some(Record::Done { item: 7 }));
        for fields in [
            "D\t07",
            "D\t1\textra",
            "DC\t2F",
            "RF\t1\tlocked\t41",
            "K\t1\t3\t05\t42\t0",
            "K\t1\t3\t5\t42\t-0",
            "E\t",
        ] {
            assert_eq!(decode_line(&signed(fields)), None, "{fields:?}");
        }
        // Somme en majuscules : même valeur, autre écriture.
        let fields = "D\t10";
        let upper = format!("{:08X} {fields}", crc32(fields.as_bytes()));
        assert!(upper.bytes().any(|b| b.is_ascii_uppercase()), "{upper}");
        assert_eq!(decode_line(upper.as_bytes()), None);
    }

    #[test]
    fn broken_journal_refuses_appends() {
        let dir = tempfile::tempdir().unwrap();
        let mut journal = JournalFile::create(&dir.path().join("1")).unwrap();
        journal.broken = true;
        assert!(journal.append(&Record::Finished).is_err());
        assert!(
            JournalFile::read(&dir.path().join("1"))
                .unwrap()
                .records
                .is_empty()
        );
    }

    /// Un journal qui est un lien physique vers un autre fichier : refusé, et
    /// l'autre fichier n'est pas touché.
    #[test]
    fn hard_linked_journal_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &[]);
        let outside = dir.path().join("precious.txt");
        fs::write(&outside, b"contenu sans fin de ligne").unwrap();
        let journal = execution.join(JOURNAL);
        fs::remove_file(&journal).unwrap();
        fs::hard_link(&outside, &journal).unwrap();
        assert!(matches!(
            JournalFile::open(&execution),
            Err(Unreadable::NotRegular)
        ));
        assert!(matches!(
            JournalFile::read(&execution),
            Err(Unreadable::NotRegular)
        ));
        assert_eq!(fs::read(&outside).unwrap(), b"contenu sans fin de ligne");
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_journal_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &[]);
        let outside = dir.path().join("precious.txt");
        fs::write(&outside, b"contenu sans fin de ligne").unwrap();
        let journal = execution.join(JOURNAL);
        fs::remove_file(&journal).unwrap();
        std::os::unix::fs::symlink(&outside, &journal).unwrap();
        assert!(matches!(
            JournalFile::open(&execution),
            Err(Unreadable::NotRegular)
        ));
        assert_eq!(fs::read(&outside).unwrap(), b"contenu sans fin de ligne");
    }

    #[test]
    fn every_record_round_trips() {
        for record in every_record() {
            let line = encode_line(&record);
            assert_eq!(line.matches('\n').count(), 1, "{line:?}");
            assert_eq!(
                decode_line(line.trim_end_matches('\n').as_bytes()),
                Some(record)
            );
        }
    }

    fn write_journal(dir: &Path, records: &[Record]) -> PathBuf {
        let execution = dir.join("1");
        let mut journal = JournalFile::create(&execution).unwrap();
        for record in records {
            journal.append(record).unwrap();
        }
        execution
    }

    #[test]
    fn journal_round_trips_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let records = every_record();
        let execution = write_journal(dir.path(), &records);
        let content = JournalFile::read(&execution).unwrap();
        assert_eq!(content.records, records);
        assert!(!content.dropped_tail);
        assert!(execution.join(FILES).is_dir());
    }

    #[test]
    fn create_refuses_existing_execution() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &[Record::Finished]);
        assert!(JournalFile::create(&execution).is_err());
        assert_eq!(
            JournalFile::read(&execution).unwrap().records,
            vec![Record::Finished]
        );
    }

    #[test]
    fn truncated_last_line_then_reconcile_then_reread() {
        let dir = tempfile::tempdir().unwrap();
        let records = &every_record()[..2];
        let execution = write_journal(dir.path(), records);
        // Arrêt en pleine écriture : une ligne coupée, plus longue que la suivante,
        // pour qu'un ajout sans troncature laisse des restes.
        let long = encode_line(&records[1]);
        let cut = &long[..long.len() - 1];
        OpenOptions::new()
            .append(true)
            .open(execution.join(JOURNAL))
            .unwrap()
            .write_all(cut.as_bytes())
            .unwrap();
        let (mut journal, content) = JournalFile::open(&execution).unwrap();
        assert_eq!(content.records, records);
        assert!(content.dropped_tail);
        journal.append(&Record::Done { item: 0 }).unwrap();
        let reread = JournalFile::read(&execution).unwrap();
        assert!(!reread.dropped_tail);
        assert_eq!(reread.records.len(), 3);
        assert_eq!(reread.records[2], Record::Done { item: 0 });
    }

    #[test]
    fn complete_but_invalid_last_line_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &every_record()[..2]);
        OpenOptions::new()
            .append(true)
            .open(execution.join(JOURNAL))
            .unwrap()
            .write_all(b"00000000 D\t0\n")
            .unwrap();
        let content = JournalFile::read(&execution).unwrap();
        assert_eq!(content.records.len(), 2);
        assert!(content.dropped_tail);
    }

    /// Une dernière ligne à la somme juste n'est pas une écriture interrompue : elle
    /// vient d'une version plus récente. L'écarter effacerait sa trace.
    #[test]
    fn known_checksum_unknown_content_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &every_record()[..2]);
        let path = execution.join(JOURNAL);
        let known = fs::read(&path).unwrap();
        for fields in ["ZZ\t0", "S\t3", "D\t07"] {
            let mut bytes = known.clone();
            bytes.extend(signed(fields));
            bytes.push(b'\n');
            fs::write(&path, &bytes).unwrap();
            for result in [
                JournalFile::open(&execution).map(|(_, content)| content),
                JournalFile::read(&execution),
            ] {
                assert!(
                    matches!(result, Err(Unreadable::Unknown(3))),
                    "{fields} : {result:?}"
                );
            }
            assert_eq!(fs::read(&path).unwrap(), bytes, "le fichier ne change pas");
        }
    }

    #[test]
    fn invalid_middle_line_makes_execution_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let execution = write_journal(dir.path(), &every_record()[..3]);
        let path = execution.join(JOURNAL);
        let mut bytes = fs::read(&path).unwrap();
        // Un octet changé dans la deuxième ligne : sa somme ne correspond plus.
        let second = bytes.iter().position(|&b| b == b'\n').unwrap() + 12;
        bytes[second] ^= 1;
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            JournalFile::open(&execution),
            Err(Unreadable::Line(2))
        ));
        assert!(matches!(
            JournalFile::read(&execution),
            Err(Unreadable::Line(2))
        ));
        assert_eq!(fs::read(&path).unwrap(), bytes, "le fichier ne change pas");
    }

    /// Ligne à la somme juste, avec un numéro d'élément donné tel quel.
    fn line_with_item(item: &str) -> Vec<u8> {
        let fields = format!("D\t{item}");
        format!("{:08x} {fields}", crc32(fields.as_bytes())).into_bytes()
    }

    #[test]
    fn quarantine_name_must_be_plain_number() {
        assert_eq!(
            decode_line(&line_with_item("12")),
            Some(Record::Done { item: 12 })
        );
        for name in [
            "../x", "a/b", "1\\2", "", "-1", "+1", " 1", "1 ", "0x1", "１",
        ] {
            assert_eq!(decode_line(&line_with_item(name)), None, "{name:?}");
        }
        // Au milieu du journal : l'exécution est illisible.
        let mut bytes = encode_line(&every_record()[0]).into_bytes();
        bytes.extend(line_with_item("../x"));
        bytes.push(b'\n');
        bytes.extend(encode_line(&Record::Finished).into_bytes());
        assert!(matches!(parse(&bytes), Err(Unreadable::Line(2))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn non_utf8_path_round_trip() {
        use std::os::unix::ffi::OsStrExt;
        let origin = PathBuf::from(std::ffi::OsStr::from_bytes(b"/tmp/\xff\xfe.tmp"));
        let record = planned(1, origin);
        let line = encode_line(&record);
        assert_eq!(
            decode_line(line.trim_end_matches('\n').as_bytes()),
            Some(record)
        );
    }

    #[cfg(windows)]
    #[test]
    fn unpaired_surrogate_round_trip() {
        use std::os::windows::ffi::OsStringExt;
        let units = [
            u16::from(b'C'),
            u16::from(b':'),
            u16::from(b'\\'),
            0xD800,
            u16::from(b'x'),
        ];
        let origin = PathBuf::from(std::ffi::OsString::from_wide(&units));
        let record = planned(1, origin);
        let line = encode_line(&record);
        assert_eq!(
            decode_line(line.trim_end_matches('\n').as_bytes()),
            Some(record)
        );
    }
}
