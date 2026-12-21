//! Seuls appels `unsafe` de Zaki Cleaner : des fonctions libc isolées et sûres.

/// UID effectif du processus.
#[allow(unsafe_code)]
pub fn effective_uid() -> u32 {
    // SAFETY: geteuid ne prend aucun argument, ne touche aucune mémoire de
    // l'appelant et réussit toujours (POSIX : « shall always be successful »).
    unsafe { libc::geteuid() }
}

/// Dossier temporaire de l'utilisateur sous macOS (`_CS_DARWIN_USER_TEMP_DIR`).
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn darwin_user_temp_dir() -> std::io::Result<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::io::{Error, ErrorKind};

    use std::os::unix::ffi::OsStringExt;

    let name = libc::_CS_DARWIN_USER_TEMP_DIR;
    // confstr renvoie 0 aussi quand la valeur n'existe pas, sans toucher
    // errno : `last_os_error` pourrait alors rapporter une erreur périmée.
    let absent = || Error::new(ErrorKind::NotFound, "confstr : aucune valeur");
    // SAFETY: tampon nul et longueur 0 : confstr n'écrit rien et renvoie
    // seulement la taille nécessaire, octet NUL compris (0 en cas d'erreur).
    let needed = unsafe { libc::confstr(name, std::ptr::null_mut(), 0) };
    if needed == 0 {
        return Err(absent());
    }
    let mut buffer = vec![0u8; needed];
    // SAFETY: `buffer` est un tampon inscriptible de `buffer.len()` octets, et
    // confstr n'écrit jamais plus de `len` octets, NUL final compris.
    let written = unsafe { libc::confstr(name, buffer.as_mut_ptr().cast(), buffer.len()) };
    if written == 0 {
        return Err(absent());
    }
    // La valeur a grandi entre les deux appels : le tampon est tronqué, on refuse.
    if written > buffer.len() {
        return Err(Error::other(
            "confstr : la taille a changé entre les deux appels",
        ));
    }
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    buffer.truncate(end);
    if buffer.is_empty() {
        return Err(Error::new(ErrorKind::NotFound, "confstr : chemin vide"));
    }
    Ok(OsString::from_vec(buffer).into())
}
