//! Agenda local : événements avec niveau d'alerte (vert / jaune / rouge),
//! stockés dans `$XDG_DATA_HOME/islet/events.json` (dossier 0700, fichier
//! 0600, écriture atomique). Le fichier est non fiable : taille, nombre et
//! longueurs plafonnés, texte assaini (contrôles/bidi), valeurs bornées ;
//! un fichier illisible est mis de côté en `.bak`, jamais écrasé.

use crate::calendar;
use crate::store::{self, LoadOutcome};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

pub const MAX_EVENTS: usize = 500;
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_NOTE_CHARS: usize = 1000;
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// 2000-01-01 et 2100-01-01 (UTC) : bornes des dates acceptées.
pub const MIN_TS: i64 = 946_684_800;
pub const MAX_TS: i64 = 4_102_444_800;
/// Durée maximale d'un événement (un an).
pub const MAX_SPAN_SECS: i64 = 366 * 86_400;
/// Nombre maximal de rappels par événement ou par niveau.
pub const MAX_LEADS: usize = 5;
/// Avance maximale d'un rappel : 30 jours (en minutes).
pub const MAX_LEAD_MIN: u32 = 30 * 24 * 60;
const FILE_NAME: &str = "events.json";

/// Niveau d'alerte : vert = information, jaune = important, rouge = critique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Green,
    Yellow,
    Red,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Green, Level::Yellow, Level::Red];

    pub fn name(self) -> &'static str {
        match self {
            Level::Green => "green",
            Level::Yellow => "yellow",
            Level::Red => "red",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Level::Green => "Info",
            Level::Yellow => "Important",
            Level::Red => "Critique",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    pub title: String,
    #[serde(rename = "description", default)]
    pub note: String,
    /// Début, secondes Unix (UTC) : un instant absolu.
    pub start: i64,
    #[serde(default)]
    pub end: Option<i64>,
    pub level: Level,
    /// Avances de rappel propres à l'événement (minutes avant le début) ;
    /// `None` = suit la politique du niveau, `Some([])` = aucun rappel.
    #[serde(default)]
    pub reminders: Option<Vec<u32>>,
}

/// Données saisies pour créer ou modifier un événement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub note: String,
    pub start: i64,
    pub end: Option<i64>,
    pub level: Level,
    pub reminders: Option<Vec<u32>>,
}

#[derive(Debug)]
pub enum AgendaError {
    EmptyTitle,
    BadTime,
    BadEnd,
    Full,
    NotFound,
    Io(io::Error),
}

impl From<io::Error> for AgendaError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl std::fmt::Display for AgendaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyTitle => write!(f, "titre vide"),
            Self::BadTime => write!(f, "date ou heure hors limites (2000–2100)"),
            Self::BadEnd => write!(f, "la fin doit suivre le début (1 an max)"),
            Self::Full => write!(f, "trop d'événements ({MAX_EVENTS} max)"),
            Self::NotFound => write!(f, "événement introuvable"),
            Self::Io(e) => write!(f, "erreur d'E/S : {}", e.kind()),
        }
    }
}

/// Normalise une liste d'avances : bornée, sans doublon, de la plus lointaine
/// à la plus proche, au plus [`MAX_LEADS`] entrées.
pub fn normalize_leads(v: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = v.iter().copied().filter(|m| *m <= MAX_LEAD_MIN).collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out.dedup();
    out.truncate(MAX_LEADS);
    out
}

/// Valide et assainit un brouillon (utilisé à la saisie ET à la lecture).
pub fn clean_draft(d: &Draft) -> Result<Draft, AgendaError> {
    let title = store::clean_multiline(&d.title, MAX_TITLE_CHARS, false);
    if title.is_empty() {
        return Err(AgendaError::EmptyTitle);
    }
    if !(MIN_TS..MAX_TS).contains(&d.start) {
        return Err(AgendaError::BadTime);
    }
    let end = match d.end {
        None => None,
        Some(e) if e > d.start && e - d.start <= MAX_SPAN_SECS && e < MAX_TS => Some(e),
        Some(_) => return Err(AgendaError::BadEnd),
    };
    Ok(Draft {
        title,
        note: store::clean_multiline(&d.note, MAX_NOTE_CHARS, true),
        start: d.start,
        end,
        level: d.level,
        reminders: d.reminders.as_deref().map(normalize_leads),
    })
}

impl Event {
    /// Fin effective : `end` ou, pour un événement ponctuel, le début.
    pub fn end_or_start(&self) -> i64 {
        self.end.unwrap_or(self.start)
    }

    fn from_draft(id: u64, d: Draft) -> Self {
        Self {
            id,
            title: d.title,
            note: d.note,
            start: d.start,
            end: d.end,
            level: d.level,
            reminders: d.reminders,
        }
    }

    fn as_draft(&self) -> Draft {
        Draft {
            title: self.title.clone(),
            note: self.note.clone(),
            start: self.start,
            end: self.end,
            level: self.level,
            reminders: self.reminders.clone(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Disk {
    version: u32,
    #[serde(default)]
    next_id: u64,
    events: Vec<Event>,
}

/// Assainit les événements lus : écarte les invalides et les doublons d'id,
/// retire les fins incohérentes. Retourne aussi si quelque chose a changé.
fn sanitize_loaded(events: Vec<Event>) -> (Vec<Event>, bool) {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(events.len());
    let mut changed = false;
    for e in events {
        let fixed = match clean_draft(&e.as_draft()) {
            Ok(d) => Event::from_draft(e.id, d),
            Err(AgendaError::BadEnd) => {
                // Début valide, fin absurde : on garde l'événement sans fin.
                let mut d = e.as_draft();
                d.end = None;
                match clean_draft(&d) {
                    Ok(d) => Event::from_draft(e.id, d),
                    Err(_) => {
                        changed = true;
                        continue;
                    }
                }
            }
            Err(_) => {
                changed = true;
                continue;
            }
        };
        if !seen.insert(fixed.id) {
            changed = true;
            continue;
        }
        if fixed != e {
            changed = true;
        }
        out.push(fixed);
    }
    (out, changed)
}

pub struct AgendaStore {
    dir: PathBuf,
    events: Vec<Event>,
    next_id: u64,
}

pub fn default_dir() -> Option<PathBuf> {
    store::data_dir()
}

fn sort_events(v: &mut [Event]) {
    v.sort_by_key(|e| (e.start, e.id));
}

impl AgendaStore {
    pub fn open(dir: &Path) -> io::Result<(Self, LoadOutcome)> {
        store::ensure_private_dir(dir)?;
        let path = dir.join(FILE_NAME);
        let mut outcome = LoadOutcome::Fresh;
        let mut disk_next = 0u64;
        let mut events = Vec::new();
        if std::fs::symlink_metadata(&path).is_ok() {
            let raw = store::read_limited(&path, MAX_FILE_BYTES);
            let parsed = raw.as_ref().ok().and_then(|b| {
                serde_json::from_slice::<Disk>(b)
                    .ok()
                    .filter(|d| d.version == 1 && d.events.len() <= MAX_EVENTS)
            });
            match (parsed, raw) {
                (Some(d), Ok(bytes)) => {
                    let (clean, changed) = sanitize_loaded(d.events);
                    disk_next = d.next_id;
                    events = clean;
                    outcome = if changed {
                        LoadOutcome::Repaired(store::backup_copy(&path, &bytes)?)
                    } else {
                        LoadOutcome::Loaded
                    };
                }
                _ => outcome = LoadOutcome::Quarantined(store::quarantine(&path)?),
            }
        }
        sort_events(&mut events);
        let next_id = events
            .iter()
            .map(|e| e.id)
            .max()
            .map_or(1, |m| m.saturating_add(1))
            .max(disk_next)
            .max(1);
        let s = Self {
            dir: dir.to_path_buf(),
            events,
            next_id,
        };
        if matches!(outcome, LoadOutcome::Repaired(_)) {
            s.save()?;
        }
        Ok((s, outcome))
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn get(&self, id: u64) -> Option<&Event> {
        self.events.iter().find(|e| e.id == id)
    }

    pub fn add(&mut self, d: &Draft) -> Result<u64, AgendaError> {
        let d = clean_draft(d)?;
        // `next_id` saturé (fichier hostile) : jamais d'identifiant dupliqué.
        if self.events.len() >= MAX_EVENTS || self.next_id == u64::MAX {
            return Err(AgendaError::Full);
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.events.push(Event::from_draft(id, d));
        sort_events(&mut self.events);
        self.save()?;
        Ok(id)
    }

    pub fn update(&mut self, id: u64, d: &Draft) -> Result<(), AgendaError> {
        let d = clean_draft(d)?;
        let slot = self
            .events
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or(AgendaError::NotFound)?;
        *slot = Event::from_draft(id, d);
        sort_events(&mut self.events);
        self.save()?;
        Ok(())
    }

    pub fn delete(&mut self, id: u64) -> Result<(), AgendaError> {
        let before = self.events.len();
        self.events.retain(|e| e.id != id);
        if self.events.len() == before {
            return Err(AgendaError::NotFound);
        }
        self.save()?;
        Ok(())
    }

    fn save(&self) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(&Disk {
            version: 1,
            next_id: self.next_id,
            events: self.events.clone(),
        })
        .map_err(io::Error::other)?;
        store::write_atomic(&self.dir, FILE_NAME, &json)
    }
}

/// Événements qui touchent le jour local `date` (un événement de plusieurs
/// jours apparaît chaque jour), triés par heure.
pub fn events_on<'a>(events: &'a [Event], date: Date, tz: &TimeZone) -> Vec<&'a Event> {
    let Some((ds, de)) = calendar::day_bounds(date, tz) else {
        return Vec::new();
    };
    let mut v: Vec<&Event> = events
        .iter()
        .filter(|e| e.start < de && e.end_or_start() >= ds && (e.end.is_some() || e.start >= ds))
        .collect();
    v.sort_by_key(|e| (e.start, e.id));
    v
}

/// Pastilles du mois : pour chaque jour (1-31), nombre d'événements par
/// niveau `[vert, jaune, rouge]`.
pub fn month_marks(
    events: &[Event],
    year: i16,
    month: i8,
    tz: &TimeZone,
) -> BTreeMap<u8, [u16; 3]> {
    let mut out: BTreeMap<u8, [u16; 3]> = BTreeMap::new();
    let Ok(first) = Date::new(year, month, 1) else {
        return out;
    };
    let days = first.days_in_month();
    for day in 1..=days {
        let Ok(date) = Date::new(year, month, day) else {
            continue;
        };
        for e in events_on(events, date, tz) {
            let slot = out.entry(u8::try_from(day).unwrap_or(1)).or_default();
            let i = usize::from(e.level as u8);
            if let Some(c) = slot.get_mut(i) {
                *c = c.saturating_add(1);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn tz() -> TimeZone {
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn at(y: i16, m: i8, d: i8, h: i8, mi: i8) -> i64 {
        calendar::compose(Date::new(y, m, d).unwrap(), h, mi, &tz()).unwrap()
    }

    fn draft(title: &str, start: i64, level: Level) -> Draft {
        Draft {
            title: title.into(),
            note: String::new(),
            start,
            end: None,
            level,
            reminders: None,
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn roundtrip_permissions_and_order() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("a/islet");
        let (mut s, o) = AgendaStore::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Fresh);
        let b = s
            .add(&draft("Deuxième", at(2026, 12, 15, 10, 0), Level::Yellow))
            .unwrap();
        let a = s
            .add(&draft("Premier", at(2026, 12, 14, 9, 0), Level::Red))
            .unwrap();
        assert_ne!(a, b);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("events.json")), 0o600);
        let (s2, o2) = AgendaStore::open(&dir).unwrap();
        assert_eq!(o2, LoadOutcome::Loaded);
        assert_eq!(s2.events().len(), 2);
        assert_eq!(s2.events()[0].title, "Premier");
        assert_eq!(s2.events()[0].level, Level::Red);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[test]
    fn ids_are_never_reused_after_delete_and_reopen() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let (mut s, _) = AgendaStore::open(&dir).unwrap();
        let a = s
            .add(&draft("a", at(2026, 12, 14, 9, 0), Level::Green))
            .unwrap();
        s.delete(a).unwrap();
        drop(s);
        let (mut s, _) = AgendaStore::open(&dir).unwrap();
        let b = s
            .add(&draft("b", at(2026, 12, 14, 9, 0), Level::Green))
            .unwrap();
        assert!(b > a);
        assert!(matches!(s.delete(a), Err(AgendaError::NotFound)));
    }

    #[test]
    fn saturated_next_id_never_duplicates() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("events.json"),
            format!("{{\"version\":1,\"next_id\":{},\"events\":[]}}", u64::MAX),
        )
        .unwrap();
        let (mut s, _) = AgendaStore::open(&dir).unwrap();
        let d = draft("x", at(2026, 12, 14, 9, 0), Level::Green);
        assert!(matches!(s.add(&d), Err(AgendaError::Full)));
    }

    #[test]
    fn validation_rules() {
        let t = tempfile::tempdir().unwrap();
        let (mut s, _) = AgendaStore::open(&t.path().join("islet")).unwrap();
        let ok = at(2026, 12, 14, 9, 0);
        assert!(matches!(
            s.add(&draft("  \u{202E}\u{7} ", ok, Level::Green)),
            Err(AgendaError::EmptyTitle)
        ));
        assert!(matches!(
            s.add(&draft("x", MIN_TS - 1, Level::Green)),
            Err(AgendaError::BadTime)
        ));
        assert!(matches!(
            s.add(&draft("x", MAX_TS, Level::Green)),
            Err(AgendaError::BadTime)
        ));
        let mut d = draft("x", ok, Level::Green);
        d.end = Some(ok);
        assert!(matches!(s.add(&d), Err(AgendaError::BadEnd)));
        d.end = Some(ok - 1);
        assert!(matches!(s.add(&d), Err(AgendaError::BadEnd)));
        d.end = Some(ok + MAX_SPAN_SECS + 1);
        assert!(matches!(s.add(&d), Err(AgendaError::BadEnd)));
        d.end = Some(ok + 3600);
        s.add(&d).unwrap();
        assert!(s.events().len() == 1);
    }

    #[test]
    fn text_is_sanitised_and_capped() {
        let t = tempfile::tempdir().unwrap();
        let (mut s, _) = AgendaStore::open(&t.path().join("islet")).unwrap();
        let mut d = draft(
            &format!("a\u{202E}b\nc{}", "x".repeat(500)),
            at(2026, 12, 14, 9, 0),
            Level::Green,
        );
        d.note = format!("l1\nl2\u{2066}\u{0}{}", "y".repeat(5000));
        d.reminders = Some(vec![10, 10, 60, 999_999_999, 5, 1, 2, 3, 4]);
        let id = s.add(&d).unwrap();
        let e = s.get(id).unwrap();
        assert!(e.title.starts_with("ab c"));
        assert_eq!(e.title.chars().count(), MAX_TITLE_CHARS);
        assert!(e.note.starts_with("l1\nl2y"));
        assert_eq!(e.note.chars().count(), MAX_NOTE_CHARS);
        assert_eq!(e.reminders, Some(vec![60, 10, 5, 4, 3]));
    }

    #[test]
    fn count_cap_enforced() {
        let t = tempfile::tempdir().unwrap();
        let (mut s, _) = AgendaStore::open(&t.path().join("islet")).unwrap();
        // remplit sans écrire 500 fois sur disque
        for i in 0..MAX_EVENTS {
            let d =
                clean_draft(&draft("e", at(2026, 12, 14, 9, 0) + i as i64, Level::Green)).unwrap();
            s.events.push(Event::from_draft(i as u64 + 1, d));
        }
        assert!(matches!(
            s.add(&draft("trop", at(2026, 12, 14, 9, 0), Level::Green)),
            Err(AgendaError::Full)
        ));
    }

    #[test]
    fn corrupt_file_is_quarantined_not_overwritten() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("events.json"), b"{ pas du json").unwrap();
        let (mut s, o) = AgendaStore::open(&dir).unwrap();
        let LoadOutcome::Quarantined(bak) = o else {
            panic!("attendu Quarantined");
        };
        assert_eq!(fs::read(&bak).unwrap(), b"{ pas du json");
        s.add(&draft("n", at(2026, 12, 14, 9, 0), Level::Green))
            .unwrap();
        assert_eq!(fs::read(&bak).unwrap(), b"{ pas du json");
        fs::write(dir.join("events.json"), b"encore").unwrap();
        let (_s, o) = AgendaStore::open(&dir).unwrap();
        let LoadOutcome::Quarantined(bak2) = o else {
            panic!()
        };
        assert_ne!(bak, bak2);
    }

    #[test]
    fn wrong_version_symlink_oversize_and_too_many_are_quarantined() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        let p = dir.join("events.json");
        fs::write(&p, br#"{"version":9,"events":[]}"#).unwrap();
        assert!(matches!(
            AgendaStore::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
        let target = t.path().join("secret");
        fs::write(&target, br#"{"version":1,"events":[]}"#).unwrap();
        std::os::unix::fs::symlink(&target, &p).unwrap();
        assert!(matches!(
            AgendaStore::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
        assert!(target.exists());
        fs::write(&p, vec![b' '; (MAX_FILE_BYTES + 1) as usize]).unwrap();
        assert!(matches!(
            AgendaStore::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
        let many: Vec<String> = (1..=MAX_EVENTS + 1)
            .map(|i| format!(r#"{{"id":{i},"title":"t","start":1800000000,"level":"red"}}"#))
            .collect();
        fs::write(
            &p,
            format!(r#"{{"version":1,"events":[{}]}}"#, many.join(",")),
        )
        .unwrap();
        assert!(matches!(
            AgendaStore::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
    }

    #[test]
    fn hostile_content_is_repaired_and_original_kept() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        let hostile = r#"{"version":1,"next_id":3,"events":[
          {"id":1,"title":"ok\u202e\u0007","description":"d","start":1800000000,"end":1799999999,"level":"red","reminders":[5,5,99999999,60]},
          {"id":2,"title":"","start":1800000000,"level":"green"},
          {"id":3,"title":"hors bornes","start":9999999999999,"level":"green"},
          {"id":1,"title":"doublon","start":1800000000,"level":"green"},
          {"id":4,"title":"titre","start":1800000100,"level":"yellow"}
        ]}"#;
        fs::write(dir.join("events.json"), hostile).unwrap();
        let (s, o) = AgendaStore::open(&dir).unwrap();
        let LoadOutcome::Repaired(bak) = o else {
            panic!("attendu Repaired");
        };
        assert_eq!(fs::read(&bak).unwrap(), hostile.as_bytes());
        assert_eq!(mode(&bak), 0o600);
        let ids: Vec<u64> = s.events().iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![1, 4]);
        assert_eq!(s.events()[0].title, "ok");
        assert_eq!(s.events()[0].end, None);
        assert_eq!(s.events()[0].reminders, Some(vec![60, 5]));
        // le fichier réécrit est propre : rouvrir ne répare plus rien
        assert_eq!(AgendaStore::open(&dir).unwrap().1, LoadOutcome::Loaded);
        // et next_id respecte la valeur du disque
        let (mut s, _) = AgendaStore::open(&dir).unwrap();
        let id = s
            .add(&draft("n", at(2026, 12, 14, 9, 0), Level::Green))
            .unwrap();
        assert!(id >= 5);
    }

    #[test]
    fn unknown_level_is_rejected_as_corrupt() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("events.json"),
            br#"{"version":1,"events":[{"id":1,"title":"x","start":1800000000,"level":"purple"}]}"#,
        )
        .unwrap();
        assert!(matches!(
            AgendaStore::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
    }

    #[test]
    fn update_and_delete() {
        let t = tempfile::tempdir().unwrap();
        let (mut s, _) = AgendaStore::open(&t.path().join("islet")).unwrap();
        let id = s
            .add(&draft("a", at(2026, 12, 14, 9, 0), Level::Green))
            .unwrap();
        let mut d = draft("b", at(2026, 12, 13, 9, 0), Level::Red);
        d.reminders = Some(vec![]);
        s.update(id, &d).unwrap();
        assert_eq!(s.get(id).unwrap().title, "b");
        assert_eq!(s.get(id).unwrap().reminders, Some(vec![]));
        assert!(matches!(s.update(999, &d), Err(AgendaError::NotFound)));
        s.delete(id).unwrap();
        assert!(s.events().is_empty());
    }

    #[test]
    fn day_queries_and_marks() {
        let tz = tz();
        let mut evs = Vec::new();
        let mut push = |id, start, end: Option<i64>, level| {
            evs.push(Event {
                id,
                title: "t".into(),
                note: String::new(),
                start,
                end,
                level,
                reminders: None,
            })
        };
        push(1, at(2026, 12, 14, 9, 0), None, Level::Green);
        push(2, at(2026, 12, 14, 23, 59), None, Level::Red);
        push(3, at(2026, 12, 15, 0, 0), None, Level::Yellow);
        // multi-jours : du 13 au 15 matin
        push(
            4,
            at(2026, 12, 13, 20, 0),
            Some(at(2026, 12, 15, 8, 0)),
            Level::Yellow,
        );
        let d = |day| Date::new(2026, 12, day).unwrap();
        let ids = |day| {
            events_on(&evs, d(day), &tz)
                .iter()
                .map(|e| e.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(13), vec![4]);
        assert_eq!(ids(14), vec![4, 1, 2]);
        assert_eq!(ids(15), vec![4, 3]);
        assert!(ids(16).is_empty());
        let marks = month_marks(&evs, 2026, 12, &tz);
        assert_eq!(marks.get(&14), Some(&[1, 1, 1]));
        assert_eq!(marks.get(&15), Some(&[0, 2, 0]));
        assert_eq!(marks.get(&16), None);
        assert!(month_marks(&evs, 2026, 13, &tz).is_empty());
    }

    #[test]
    fn leads_normalisation() {
        assert_eq!(normalize_leads(&[]), Vec::<u32>::new());
        assert_eq!(normalize_leads(&[10, 1440, 10, 60]), vec![1440, 60, 10]);
        assert_eq!(
            normalize_leads(&[0, MAX_LEAD_MIN, MAX_LEAD_MIN + 1]),
            vec![MAX_LEAD_MIN, 0]
        );
        assert_eq!(normalize_leads(&[1, 2, 3, 4, 5, 6, 7]).len(), MAX_LEADS);
    }
}
