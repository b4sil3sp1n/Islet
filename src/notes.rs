//! Notes rapides : `$XDG_DATA_HOME/islet/notes.json` (dossier 0700, fichier 0600).
//!
//! - écriture atomique (fichier temporaire 0600 + fsync + rename) ;
//! - un fichier illisible ou corrompu n'est jamais écrasé : il est déplacé en `.bak`.

use serde::{Deserialize, Serialize};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAX_NOTES: usize = 200;
pub const MAX_NOTE_CHARS: usize = 2000;
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
const FILE_NAME: &str = "notes.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    pub text: String,
    pub created: u64,
}

#[derive(Serialize, Deserialize)]
struct Disk {
    version: u32,
    notes: Vec<Note>,
}

#[derive(Debug)]
pub enum NotesError {
    Empty,
    Full,
    Io(io::Error),
}

impl From<io::Error> for NotesError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl std::fmt::Display for NotesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "note vide"),
            Self::Full => write!(f, "trop de notes"),
            Self::Io(e) => write!(f, "erreur d'E/S : {}", e.kind()),
        }
    }
}

/// Ce qui s'est passé à l'ouverture.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadOutcome {
    Fresh,
    Loaded,
    /// Le fichier existant était invalide : déplacé vers ce chemin.
    Quarantined(PathBuf),
}

pub struct NoteStore {
    dir: PathBuf,
    notes: Vec<Note>,
    next_id: u64,
}

/// `$XDG_DATA_HOME/islet` (repli `~/.local/share/islet`), uniquement si absolu.
pub fn default_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/share"))
        })?;
    Some(base.join("islet"))
}

/// Retire contrôles, invisibles et caractères bidi (sauf `\n` et `\t`), tronque.
fn clean_note(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !crate::sanitize::is_forbidden(*c))
        .take(MAX_NOTE_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

fn own_uid() -> io::Result<u32> {
    // /proc/self appartient à l'uid effectif du processus : évite `unsafe`/libc.
    Ok(fs::metadata("/proc/self")?.uid())
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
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

fn quarantine(path: &Path) -> io::Result<PathBuf> {
    let base = path.as_os_str().to_owned();
    for n in 0..100u32 {
        let mut name = base.clone();
        name.push(".bak");
        if n > 0 {
            name.push(format!(".{n}"));
        }
        let target = PathBuf::from(name);
        if fs::symlink_metadata(&target).is_err() {
            fs::rename(path, &target)?;
            return Ok(target);
        }
    }
    Err(io::Error::other("trop de sauvegardes .bak"))
}

fn read_notes(path: &Path) -> io::Result<Vec<Note>> {
    let md = fs::symlink_metadata(path)?;
    if !md.file_type().is_file() || md.len() > MAX_FILE_BYTES {
        return Err(io::Error::other("fichier de notes invalide"));
    }
    let mut buf = Vec::new();
    File::open(path)?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_FILE_BYTES {
        return Err(io::Error::other("fichier trop gros"));
    }
    let disk: Disk = serde_json::from_slice(&buf).map_err(io::Error::other)?;
    if disk.version != 1 || disk.notes.len() > MAX_NOTES {
        return Err(io::Error::other("version ou taille inattendue"));
    }
    if disk
        .notes
        .iter()
        .any(|n| n.text.chars().count() > MAX_NOTE_CHARS)
    {
        return Err(io::Error::other("note trop longue"));
    }
    // Le fichier est non fiable : on réassainit chaque note à la lecture.
    Ok(disk
        .notes
        .into_iter()
        .map(|n| Note {
            text: clean_note(&n.text),
            ..n
        })
        .collect())
}

impl NoteStore {
    /// Ouvre (et crée au besoin) le magasin dans `dir`.
    pub fn open(dir: &Path) -> io::Result<(Self, LoadOutcome)> {
        ensure_private_dir(dir)?;
        let path = dir.join(FILE_NAME);
        let (notes, outcome) = match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Vec::new(), LoadOutcome::Fresh),
            _ => match read_notes(&path) {
                Ok(n) => (n, LoadOutcome::Loaded),
                // Jamais d'écrasement : on met de côté ce qu'on ne sait pas lire.
                Err(_) => (Vec::new(), LoadOutcome::Quarantined(quarantine(&path)?)),
            },
        };
        let next_id = notes
            .iter()
            .map(|n| n.id)
            .max()
            .map_or(1, |m| m.saturating_add(1));
        Ok((
            Self {
                dir: dir.to_path_buf(),
                notes,
                next_id,
            },
            outcome,
        ))
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn add(&mut self, text: &str) -> Result<(), NotesError> {
        let text = clean_note(text);
        if text.is_empty() {
            return Err(NotesError::Empty);
        }
        if self.notes.len() >= MAX_NOTES {
            return Err(NotesError::Full);
        }
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.notes.insert(
            0,
            Note {
                id: self.next_id,
                text,
                created,
            },
        );
        self.next_id = self.next_id.saturating_add(1);
        self.save().map_err(NotesError::from)
    }

    pub fn delete(&mut self, id: u64) -> Result<(), NotesError> {
        self.notes.retain(|n| n.id != id);
        self.save().map_err(NotesError::from)
    }

    fn save(&self) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(&Disk {
            version: 1,
            notes: self.notes.clone(),
        })
        .map_err(io::Error::other)?;
        let tmp = self
            .dir
            .join(format!("{FILE_NAME}.tmp.{}", std::process::id()));
        let result = (|| {
            // Reste d'un plantage précédent avec le même PID : on le retire
            // (remove_file ne suit pas les liens symboliques).
            let _ = fs::remove_file(&tmp);
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&json)?;
            f.sync_all()?;
            fs::rename(&tmp, self.dir.join(FILE_NAME))?;
            File::open(&self.dir)?.sync_all()
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn roundtrip_and_permissions() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("a/b/islet");
        let (mut s, o) = NoteStore::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Fresh);
        s.add("bonjour").unwrap();
        s.add("deux").unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("notes.json")), 0o600);
        let (s2, o2) = NoteStore::open(&dir).unwrap();
        assert_eq!(o2, LoadOutcome::Loaded);
        assert_eq!(s2.notes().len(), 2);
        assert_eq!(s2.notes()[0].text, "deux");
        assert_ne!(s2.notes()[0].id, s2.notes()[1].id);
        // aucun fichier temporaire résiduel
        let n = fs::read_dir(&dir).unwrap().count();
        assert_eq!(n, 1);
    }

    #[test]
    fn bidi_stripped_on_add_and_on_load() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let (mut s, _) = NoteStore::open(&dir).unwrap();
        s.add("a\u{202E}b\u{2066}c\u{200F}d\ne").unwrap();
        assert_eq!(s.notes()[0].text, "abcd\ne");
        fs::write(
            dir.join("notes.json"),
            "{\"version\":1,\"notes\":[{\"id\":1,\"text\":\"x\\u202ey\\u0007\",\"created\":0}]}",
        )
        .unwrap();
        let (s2, o) = NoteStore::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Loaded);
        assert_eq!(s2.notes()[0].text, "xy");
    }

    #[test]
    fn stale_tmp_does_not_block_saving() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let (mut s, _) = NoteStore::open(&dir).unwrap();
        let tmp = dir.join(format!("notes.json.tmp.{}", std::process::id()));
        std::os::unix::fs::symlink("/nonexistent/target", &tmp).unwrap();
        s.add("ok").unwrap();
        assert!(!tmp.exists() && fs::symlink_metadata(&tmp).is_err());
    }

    #[test]
    fn fixes_loose_dir_permissions() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        NoteStore::open(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn corrupt_file_is_quarantined_not_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.json"), b"{ pas du json").unwrap();
        let (mut s, o) = NoteStore::open(&dir).unwrap();
        let LoadOutcome::Quarantined(bak) = o else {
            panic!("attendu Quarantined");
        };
        assert_eq!(fs::read(&bak).unwrap(), b"{ pas du json");
        s.add("neuf").unwrap();
        assert_eq!(fs::read(&bak).unwrap(), b"{ pas du json");
        // second incident : un autre .bak, le premier est conservé
        fs::write(dir.join("notes.json"), b"encore casse").unwrap();
        let (_s, o) = NoteStore::open(&dir).unwrap();
        let LoadOutcome::Quarantined(bak2) = o else {
            panic!()
        };
        assert_ne!(bak, bak2);
        assert_eq!(fs::read(&bak).unwrap(), b"{ pas du json");
    }

    #[test]
    fn unreadable_file_is_quarantined() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.json"), b"{\"version\":1,\"notes\":[]}").unwrap();
        fs::set_permissions(dir.join("notes.json"), fs::Permissions::from_mode(0o000)).unwrap();
        let (_s, o) = NoteStore::open(&dir).unwrap();
        // root peut lire malgré 0o000 : on accepte alors Loaded
        assert!(matches!(
            o,
            LoadOutcome::Quarantined(_) | LoadOutcome::Loaded
        ));
    }

    #[test]
    fn symlink_and_oversize_rejected() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        let target = t.path().join("secret");
        fs::write(&target, b"{\"version\":1,\"notes\":[]}").unwrap();
        std::os::unix::fs::symlink(&target, dir.join("notes.json")).unwrap();
        let (_s, o) = NoteStore::open(&dir).unwrap();
        assert!(matches!(o, LoadOutcome::Quarantined(_)));
        assert!(target.exists());

        let big = vec![b' '; (MAX_FILE_BYTES + 1) as usize];
        fs::write(dir.join("notes.json"), big).unwrap();
        let (_s, o) = NoteStore::open(&dir).unwrap();
        assert!(matches!(o, LoadOutcome::Quarantined(_)));
    }

    #[test]
    fn wrong_version_or_limits_rejected() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("notes.json"), br#"{"version":9,"notes":[]}"#).unwrap();
        let (_s, o) = NoteStore::open(&dir).unwrap();
        assert!(matches!(o, LoadOutcome::Quarantined(_)));
    }

    #[test]
    fn add_validation_and_delete() {
        let t = tempfile::tempdir().unwrap();
        let (mut s, _) = NoteStore::open(&t.path().join("islet")).unwrap();
        assert!(matches!(s.add("   \n"), Err(NotesError::Empty)));
        assert!(matches!(s.add("\u{0}\u{7}"), Err(NotesError::Empty)));
        s.add(&"x".repeat(5000)).unwrap();
        assert_eq!(s.notes()[0].text.chars().count(), MAX_NOTE_CHARS);
        let id = s.notes()[0].id;
        s.delete(id).unwrap();
        assert!(s.notes().is_empty());
        for i in 0..MAX_NOTES {
            s.add(&format!("n{i}")).unwrap();
        }
        assert!(matches!(s.add("trop"), Err(NotesError::Full)));
    }

    #[test]
    fn rejects_foreign_symlinked_dir() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = t.path().join("islet");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(NoteStore::open(&link).is_err());
    }
}
