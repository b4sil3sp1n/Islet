//! Lancement automatique via XDG autostart (`~/.config/autostart/islet.desktop`).

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const FILE: &str = "islet.desktop";

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".config"))
        })
}

pub fn path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("autostart").join(FILE))
}

/// Échappe un chemin pour la clé `Exec` (guillemets + échappements de la spec
/// Desktop Entry, puis doublement des antislashs au niveau de la valeur).
pub fn exec_quote(path: &str) -> Option<String> {
    if path.is_empty() || path.chars().any(char::is_control) {
        return None;
    }
    let mut arg = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                arg.push('\\');
                arg.push(c);
            }
            '%' => arg.push_str("%%"),
            c => arg.push(c),
        }
    }
    arg.push('"');
    // Niveau « valeur » : les antislashs sont eux-mêmes échappés.
    Some(arg.replace('\\', "\\\\"))
}

pub fn desktop_entry(exe: &Path) -> Option<String> {
    let exec = exec_quote(exe.to_str()?)?;
    Some(format!(
        "[Desktop Entry]\nType=Application\nName=Islet\nComment=Dynamic Island pour Linux\nExec={exec}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
    ))
}

pub fn is_enabled() -> bool {
    path().is_some_and(|p| p.is_file())
}

pub fn set_enabled(enabled: bool) -> io::Result<()> {
    let target = path().ok_or_else(|| io::Error::other("HOME introuvable"))?;
    if !enabled {
        return match fs::remove_file(&target) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exe = std::env::current_exe()?;
    let entry =
        desktop_entry(&exe).ok_or_else(|| io::Error::other("chemin d'exécutable invalide"))?;
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::other("chemin invalide"))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(dir)?;
    write_atomic(&target, &entry)
}

/// Écriture atomique : fichier temporaire (reste éventuel retiré d'abord,
/// `remove_file` ne suit pas les liens), `create_new`, fsync, rename.
fn write_atomic(target: &Path, entry: &str) -> io::Result<()> {
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::other("chemin invalide"))?;
    let tmp = dir.join(format!("{FILE}.tmp.{}", std::process::id()));
    let res = (|| {
        let _ = fs::remove_file(&tmp);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .open(&tmp)?;
        f.write_all(entry.as_bytes())?;
        f.sync_all()?;
        fs::rename(&tmp, target)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(exec_quote("/usr/bin/islet").unwrap(), "\"/usr/bin/islet\"");
        assert_eq!(exec_quote("/a b/islet").unwrap(), "\"/a b/islet\"");
        assert_eq!(exec_quote("/a\"b").unwrap(), "\"/a\\\\\"b\"");
        assert_eq!(exec_quote("/a$b`c").unwrap(), "\"/a\\\\$b\\\\`c\"");
        assert_eq!(exec_quote("/100%/x").unwrap(), "\"/100%%/x\"");
        assert!(exec_quote("/a\nExec=evil").is_none());
        assert!(exec_quote("").is_none());
    }

    #[test]
    fn entry_is_single_exec_line() {
        let e = desktop_entry(Path::new("/opt/is let/islet")).unwrap();
        assert_eq!(e.lines().filter(|l| l.starts_with("Exec=")).count(), 1);
        assert!(e.starts_with("[Desktop Entry]\n"));
    }

    #[test]
    fn stale_tmp_does_not_block_write() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join(FILE);
        let tmp = d.path().join(format!("{FILE}.tmp.{}", std::process::id()));
        std::os::unix::fs::symlink("/nonexistent/target", &tmp).unwrap();
        write_atomic(&target, "[Desktop Entry]\n").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "[Desktop Entry]\n");
        assert!(fs::symlink_metadata(&tmp).is_err());
        // Fichier ordinaire résiduel + réécriture par-dessus.
        fs::write(&tmp, "junk").unwrap();
        write_atomic(&target, "B\n").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "B\n");
    }
}
