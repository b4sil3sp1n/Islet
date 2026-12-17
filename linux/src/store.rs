//! Briques communes des magasins de fichiers durcis (notes, agenda, réglages,
//! journal des rappels) : dossier 0700 appartenant à l'utilisateur, fichier
//! 0600, lecture bornée sans suivre les liens, écriture atomique, mise en
//! quarantaine des fichiers illisibles (jamais écrasés).

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Ce qui s'est passé à l'ouverture d'un magasin.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    Fresh,
    Loaded,
    /// Le fichier existant était invalide : déplacé vers ce chemin.
    Quarantined(PathBuf),
    /// Le fichier était lisible mais contenait des éléments invalides : ils
    /// ont été écartés ; l'original est conservé à ce chemin.
    Repaired(PathBuf),
}

fn absolute_env(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

/// `$XDG_DATA_HOME/islet` (repli `~/.local/share/islet`), uniquement si absolu.
pub fn data_dir() -> Option<PathBuf> {
    let base = absolute_env("XDG_DATA_HOME")
        .or_else(|| absolute_env("HOME").map(|h| h.join(".local/share")))?;
    Some(base.join("islet"))
}

/// `$XDG_CONFIG_HOME/islet` (repli `~/.config/islet`), uniquement si absolu.
pub fn config_dir() -> Option<PathBuf> {
    let base = absolute_env("XDG_CONFIG_HOME")
        .or_else(|| absolute_env("HOME").map(|h| h.join(".config")))?;
    Some(base.join("islet"))
}

pub fn own_uid() -> io::Result<u32> {
    // /proc/self appartient à l'uid effectif du processus : évite `unsafe`/libc.
    Ok(fs::metadata("/proc/self")?.uid())
}

/// Crée le dossier (0700) au besoin ; refuse un lien symbolique ou un dossier
/// d'un autre utilisateur ; resserre les droits s'ils sont trop larges.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let md = fs::symlink_metadata(dir)?;
    if md.file_type().is_symlink() || !md.is_dir() {
        return Err(io::Error::other("dossier de données invalide"));
    }
    if md.uid() != own_uid()? {
        return Err(io::Error::other(
            "dossier de données appartenant à un autre utilisateur",
        ));
    }
    if md.permissions().mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Déplace `path` vers `path.bak` (puis `.bak.1`…) sans jamais écraser.
pub fn quarantine(path: &Path) -> io::Result<PathBuf> {
    let target = free_backup_name(path)?;
    fs::rename(path, &target)?;
    Ok(target)
}

/// Comme [`quarantine`] mais conserve l'original en place (copie 0600).
pub fn backup_copy(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let target = free_backup_name(path)?;
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&target)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(target)
}

fn free_backup_name(path: &Path) -> io::Result<PathBuf> {
    let base = path.as_os_str().to_owned();
    for n in 0..100u32 {
        let mut name = base.clone();
        name.push(".bak");
        if n > 0 {
            name.push(format!(".{n}"));
        }
        let target = PathBuf::from(name);
        if fs::symlink_metadata(&target).is_err() {
            return Ok(target);
        }
    }
    Err(io::Error::other("trop de sauvegardes .bak"))
}

/// Lit un fichier régulier d'au plus `max` octets (les liens symboliques et
/// autres types sont refusés).
pub fn read_limited(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let md = fs::symlink_metadata(path)?;
    if !md.file_type().is_file() || md.len() > max {
        return Err(io::Error::other("fichier invalide ou trop gros"));
    }
    let mut buf = Vec::new();
    File::open(path)?.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(io::Error::other("fichier trop gros"));
    }
    Ok(buf)
}

/// Écriture atomique : tmp 0600 (`create_new`) + fsync + rename + fsync du dossier.
pub fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp.{}", std::process::id()));
    let result = (|| {
        // Reste d'un plantage précédent avec le même PID : on le retire
        // (remove_file ne suit pas les liens symboliques).
        let _ = fs::remove_file(&tmp);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, dir.join(name))?;
        File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Retire contrôles, invisibles et caractères bidi ; conserve `\n` si
/// `keep_newlines` ; tronque à `max` caractères ; supprime les blancs de bord.
pub fn clean_multiline(text: &str, max: usize, keep_newlines: bool) -> String {
    text.chars()
        .filter(|c| {
            (keep_newlines && matches!(c, '\n' | '\t'))
                || (!keep_newlines && matches!(c, '\n' | '\r' | '\t'))
                || !crate::sanitize::is_forbidden(*c)
        })
        .map(|c| {
            if !keep_newlines && matches!(c, '\n' | '\r' | '\t') {
                ' '
            } else {
                c
            }
        })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_multiline_rules() {
        assert_eq!(clean_multiline(" a\u{202E}b\nc ", 10, true), "ab\nc");
        assert_eq!(clean_multiline(" a\u{202E}b\nc ", 10, false), "ab c");
        assert_eq!(clean_multiline("abcdef", 3, true), "abc");
        assert_eq!(clean_multiline("\u{7}\u{0}", 3, true), "");
    }

    #[test]
    fn backup_copy_never_overwrites() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("x.json");
        let a = backup_copy(&p, b"1").unwrap();
        let b = backup_copy(&p, b"2").unwrap();
        assert_ne!(a, b);
        assert_eq!(fs::read(&a).unwrap(), b"1");
        assert_eq!(
            fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn read_limited_rejects_big_and_symlink() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f");
        fs::write(&p, vec![0u8; 11]).unwrap();
        assert!(read_limited(&p, 10).is_err());
        assert_eq!(read_limited(&p, 11).unwrap().len(), 11);
        let l = t.path().join("l");
        std::os::unix::fs::symlink(&p, &l).unwrap();
        assert!(read_limited(&l, 100).is_err());
    }
}
