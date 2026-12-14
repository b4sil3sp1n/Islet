//! Rappels de l'agenda : politique par niveau, limites par jour/semaine,
//! planification pure (testable sans horloge ni interface), journal des
//! rappels déjà émis (anti-doublon après redémarrage) et surveillance des
//! sauts d'horloge / reprises de veille.
//!
//! Règles (voir aussi le README) :
//! - un rappel est identifié par `(événement, début, avance)` : modifier la
//!   date d'un événement réarme ses rappels, un redémarrage n'en répète aucun ;
//! - si plusieurs rappels d'un même événement sont dus en même temps (reprise
//!   de veille, application fermée), seul le plus proche du début est émis,
//!   les autres sont marqués « remplacés » ;
//! - un événement terminé (fin + 10 min) ne déclenche plus rien ;
//! - limites « par jour » et « par semaine » : jour local, semaine locale du
//!   lundi 00:00 au lundi suivant ; 0 = illimité. Les rappels **rouges** ne
//!   sont jamais retenus par les limites (mais ils comptent) ; les autres
//!   sont écartés (et non reportés) une fois la limite atteinte, les plus
//!   critiques d'abord.

use crate::agenda::{Event, Level, MAX_LEAD_MIN, MAX_LEADS, normalize_leads};
use crate::calendar;
use crate::store::{self, LoadOutcome};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const MAX_PER_DAY: u32 = 99;
pub const MAX_PER_WEEK: u32 = 999;
/// Un événement est « terminé » 10 min après sa fin (ou son début).
pub const LATE_GRACE_SECS: i64 = 600;
pub const SNOOZE_SECS: u64 = 300;
const LEDGER_FILE: &str = "reminders.json";
const MAX_FIRED: usize = 4000;
const RETENTION_SECS: i64 = 14 * 86_400;
const LEDGER_MAX_BYTES: u64 = 1024 * 1024;

// ---------------------------------------------------------------- politique

/// Avances de rappel (minutes avant le début) par niveau.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub green: Vec<u32>,
    pub yellow: Vec<u32>,
    pub red: Vec<u32>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            green: vec![10],
            yellow: vec![60, 10],
            red: vec![1440, 60, 10],
        }
    }
}

impl Policy {
    pub fn leads(&self, l: Level) -> &[u32] {
        match l {
            Level::Green => &self.green,
            Level::Yellow => &self.yellow,
            Level::Red => &self.red,
        }
    }

    pub fn set(&mut self, l: Level, v: &[u32]) {
        let v = normalize_leads(v);
        match l {
            Level::Green => self.green = v,
            Level::Yellow => self.yellow = v,
            Level::Red => self.red = v,
        }
    }

    pub fn sanitized(mut self) -> Self {
        for l in Level::ALL {
            let v = self.leads(l).to_vec();
            self.set(l, &v);
        }
        self
    }

    /// Avances effectives d'un événement : les siennes, sinon celles du niveau.
    pub fn effective(&self, e: &Event) -> Vec<u32> {
        match &e.reminders {
            Some(v) => normalize_leads(v),
            None => normalize_leads(self.leads(e.level)),
        }
    }
}

/// Limites de rappels émis ; 0 = illimité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub per_day: u32,
    pub per_week: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_day: 10,
            per_week: 40,
        }
    }
}

impl Limits {
    pub fn sanitized(self) -> Self {
        Self {
            per_day: self.per_day.min(MAX_PER_DAY),
            per_week: self.per_week.min(MAX_PER_WEEK),
        }
    }
}

/// Comportement d'un rappel selon le niveau : vert discret, jaune visible,
/// rouge insistant (répété jusqu'à acquittement ou report).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Behavior {
    /// Ouvre l'île avec la carte du rappel.
    pub open_island: bool,
    /// Envoie aussi une notification de bureau (si activée dans les réglages).
    pub desktop: bool,
    /// Urgence freedesktop : 0 basse, 1 normale, 2 critique.
    pub urgency: u8,
    /// Durée de clignotement de la pilule (0 = jusqu'à acquittement).
    pub flash_secs: u64,
    pub repeat_secs: Option<u64>,
    pub max_repeats: u32,
}

pub fn behavior(l: Level) -> Behavior {
    match l {
        Level::Green => Behavior {
            open_island: false,
            desktop: false,
            urgency: 0,
            flash_secs: 8,
            repeat_secs: None,
            max_repeats: 0,
        },
        Level::Yellow => Behavior {
            open_island: true,
            desktop: true,
            urgency: 1,
            flash_secs: 15,
            repeat_secs: None,
            max_repeats: 0,
        },
        Level::Red => Behavior {
            open_island: true,
            desktop: true,
            urgency: 2,
            flash_secs: 0,
            repeat_secs: Some(120),
            max_repeats: 10,
        },
    }
}

// ------------------------------------------------------- saisie / affichage

/// Lit une liste d'avances : `1j, 1h, 10min`, `90`, `1h30`, `1440 60 10`
/// (minutes par défaut ; unités `m`/`min`, `h`, `j`/`d`).
pub fn parse_leads(input: &str) -> Result<Vec<u32>, String> {
    let mut out = Vec::new();
    for piece in input.split([',', ';']) {
        let words: Vec<&str> = piece.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let tokens: Vec<String> =
            if words.len() > 1 && words.iter().all(|w| w.bytes().all(|b| b.is_ascii_digit())) {
                words.iter().map(|w| (*w).to_string()).collect()
            } else {
                vec![words.concat()]
            };
        for t in tokens {
            out.push(parse_one_lead(&t)?);
        }
    }
    if out.len() > MAX_LEADS {
        return Err(format!("{MAX_LEADS} rappels au plus"));
    }
    Ok(normalize_leads(&out))
}

fn parse_one_lead(t: &str) -> Result<u32, String> {
    let bad = || {
        format!(
            "avance invalide : « {} »",
            t.chars().take(20).collect::<String>()
        )
    };
    let lower = t.to_lowercase();
    let mut total: u64 = 0;
    let mut rest = lower.as_str();
    let mut seen_any = false;
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 7 {
            return Err(bad());
        }
        let (num, tail) = rest.split_at(digits);
        let n: u64 = num.parse().map_err(|_| bad())?;
        let (mult, tail) = if let Some(r) = tail.strip_prefix("min") {
            (1, r)
        } else if let Some(r) = tail.strip_prefix('m') {
            (1, r)
        } else if let Some(r) = tail.strip_prefix('h') {
            (60, r)
        } else if let Some(r) = tail.strip_prefix('j').or_else(|| tail.strip_prefix('d')) {
            (1440, r)
        } else {
            (1, tail)
        };
        total = total.saturating_add(n.saturating_mul(mult));
        rest = tail;
        seen_any = true;
    }
    if !seen_any || total > u64::from(MAX_LEAD_MIN) {
        return Err(format!("avance trop grande (30 j max) : « {t} »"));
    }
    u32::try_from(total).map_err(|_| bad())
}

/// Forme compacte relisible par [`parse_leads`] : `1j`, `2h`, `1h30`, `10min`.
pub fn fmt_lead(min: u32) -> String {
    if min == 0 {
        "0min".into()
    } else if min % 1440 == 0 {
        format!("{}j", min / 1440)
    } else if min % 60 == 0 {
        format!("{}h", min / 60)
    } else if min > 60 && min < 1440 {
        format!("{}h{:02}", min / 60, min % 60)
    } else {
        format!("{min}min")
    }
}

pub fn fmt_leads(v: &[u32]) -> String {
    v.iter()
        .map(|m| fmt_lead(*m))
        .collect::<Vec<_>>()
        .join(", ")
}

/// « dans 10 min », « dans 1 h 05 », « maintenant », « commencé il y a 3 min ».
pub fn until_text(start: i64, now: i64) -> String {
    let d = start.saturating_sub(now);
    if d.saturating_abs() < 60 {
        return "maintenant".into();
    }
    if d < 0 {
        return format!("commencé il y a {}", span_text(d.saturating_neg()));
    }
    format!("dans {}", span_text(d))
}

fn span_text(secs: i64) -> String {
    let mins = secs.saturating_add(59) / 60;
    if mins < 60 {
        format!("{mins} min")
    } else if mins < 24 * 60 {
        let (h, m) = (mins / 60, mins % 60);
        if m == 0 {
            format!("{h} h")
        } else {
            format!("{h} h {m:02}")
        }
    } else {
        let (d, h) = (mins / 1440, (mins % 1440) / 60);
        if h == 0 {
            format!("{d} j")
        } else {
            format!("{d} j {h} h")
        }
    }
}

// ------------------------------------------------------------------ journal

/// Un rappel traité (émis ou écarté).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fired {
    pub event_id: u64,
    pub start: i64,
    pub lead: u32,
    /// Instant (secondes Unix) du traitement.
    pub at: i64,
    /// Compte dans les limites (vrai seulement s'il a été réellement émis).
    pub counted: bool,
    /// Acquitté ; seuls les rappels rouges restent à `false` jusqu'au clic.
    pub acked: bool,
}

#[derive(Serialize, Deserialize)]
struct LedgerDisk {
    version: u32,
    fired: Vec<Fired>,
}

pub struct Ledger {
    dir: PathBuf,
    fired: Vec<Fired>,
}

impl Ledger {
    pub fn in_memory_for_tests(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            fired: Vec::new(),
        }
    }

    pub fn open(dir: &Path) -> io::Result<(Self, LoadOutcome)> {
        store::ensure_private_dir(dir)?;
        let path = dir.join(LEDGER_FILE);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok((Self::in_memory_for_tests(dir), LoadOutcome::Fresh));
        }
        let parsed = store::read_limited(&path, LEDGER_MAX_BYTES)
            .ok()
            .and_then(|b| serde_json::from_slice::<LedgerDisk>(&b).ok())
            .filter(|d| d.version == 1 && d.fired.len() <= MAX_FIRED);
        match parsed {
            Some(d) => {
                // Valeurs hors bornes (fichier non fiable) : ignorées.
                let fired = d
                    .fired
                    .into_iter()
                    .filter(|f| {
                        (crate::agenda::MIN_TS..crate::agenda::MAX_TS).contains(&f.start)
                            && f.at >= 0
                            && f.lead <= MAX_LEAD_MIN
                    })
                    .collect();
                Ok((
                    Self {
                        dir: dir.to_path_buf(),
                        fired,
                    },
                    LoadOutcome::Loaded,
                ))
            }
            None => {
                let bak = store::quarantine(&path)?;
                Ok((
                    Self::in_memory_for_tests(dir),
                    LoadOutcome::Quarantined(bak),
                ))
            }
        }
    }

    pub fn has(&self, id: u64, start: i64, lead: u32) -> bool {
        self.fired
            .iter()
            .any(|f| f.event_id == id && f.start == start && f.lead == lead)
    }

    pub fn record(&mut self, f: Fired) {
        if !self.has(f.event_id, f.start, f.lead) {
            self.fired.push(f);
        }
        if self.fired.len() > MAX_FIRED {
            self.fired.sort_by_key(|f| f.at);
            let extra = self.fired.len() - MAX_FIRED;
            self.fired.drain(..extra);
        }
    }

    pub fn ack(&mut self, id: u64, start: i64, lead: u32) -> bool {
        let mut any = false;
        for f in &mut self.fired {
            if f.event_id == id && f.start == start && f.lead == lead && !f.acked {
                f.acked = true;
                any = true;
            }
        }
        any
    }

    /// Nombre de rappels émis dans `[from, to[`.
    pub fn count_between(&self, from: i64, to: i64) -> u32 {
        let n = self
            .fired
            .iter()
            .filter(|f| f.counted && f.at >= from && f.at < to)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Retire les traces anciennes dont l'événement est passé (elles ne
    /// servent plus ni d'anti-doublon ni de compteur).
    pub fn prune(&mut self, now: i64) -> bool {
        let before = self.fired.len();
        self.fired.retain(|f| {
            !(f.at < now.saturating_sub(RETENTION_SECS) && f.start < now.saturating_sub(86_400))
        });
        self.fired.len() != before
    }

    /// Rappels rouges émis mais pas acquittés, dont l'événement est encore là.
    pub fn unacked_red<'a>(&self, events: &'a [Event], now: i64) -> Vec<(Fired, &'a Event)> {
        self.fired
            .iter()
            .filter(|f| f.counted && !f.acked)
            .filter_map(|f| {
                let e = events.iter().find(|e| e.id == f.event_id)?;
                (e.start == f.start && e.level == Level::Red && !is_over(e, now))
                    .then(|| (f.clone(), e))
            })
            .collect()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.fired.len()
    }

    pub fn save(&self) -> io::Result<()> {
        let json = serde_json::to_vec(&LedgerDisk {
            version: 1,
            fired: self.fired.clone(),
        })
        .map_err(io::Error::other)?;
        store::write_atomic(&self.dir, LEDGER_FILE, &json)
    }
}

// ------------------------------------------------------------ planification

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub event_id: u64,
    pub start: i64,
    pub lead: u32,
    pub level: Level,
    pub due_at: i64,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// Un rappel plus proche du début du même événement est dû en même temps.
    Superseded,
    DayLimit,
    WeekLimit,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub deliver: Vec<Reminder>,
    pub skipped: Vec<(Reminder, Skip)>,
}

pub fn is_over(e: &Event, now: i64) -> bool {
    now > e.end_or_start().saturating_add(LATE_GRACE_SECS)
}

/// Calcule ce qu'il faut émettre maintenant. Pure : n'écrit ni ne lit rien.
pub fn plan(
    events: &[Event],
    policy: &Policy,
    limits: Limits,
    ledger: &Ledger,
    now: i64,
    tz: &TimeZone,
) -> Plan {
    let mut plan = Plan::default();
    let mut candidates: Vec<Reminder> = Vec::new();
    for e in events {
        if is_over(e, now) {
            continue;
        }
        let mut due: Vec<Reminder> = policy
            .effective(e)
            .into_iter()
            .filter(|lead| !ledger.has(e.id, e.start, *lead))
            .map(|lead| Reminder {
                event_id: e.id,
                start: e.start,
                lead,
                level: e.level,
                due_at: e.start.saturating_sub(i64::from(lead) * 60),
                title: e.title.clone(),
            })
            .filter(|r| r.due_at <= now)
            .collect();
        // Le plus proche du début d'abord (avance la plus petite).
        due.sort_by_key(|r| r.lead);
        let mut it = due.into_iter();
        if let Some(best) = it.next() {
            candidates.push(best);
        }
        plan.skipped.extend(it.map(|r| (r, Skip::Superseded)));
    }
    // Les plus critiques d'abord, puis les plus anciens dus.
    candidates.sort_by(|a, b| {
        b.level
            .cmp(&a.level)
            .then(a.due_at.cmp(&b.due_at))
            .then(a.event_id.cmp(&b.event_id))
    });
    let (day, week) = windows(now, tz);
    let mut day_n = ledger.count_between(day.0, day.1);
    let mut week_n = ledger.count_between(week.0, week.1);
    for r in candidates {
        if r.level == Level::Red {
            day_n = day_n.saturating_add(1);
            week_n = week_n.saturating_add(1);
            plan.deliver.push(r);
        } else if limits.per_day != 0 && day_n >= limits.per_day {
            plan.skipped.push((r, Skip::DayLimit));
        } else if limits.per_week != 0 && week_n >= limits.per_week {
            plan.skipped.push((r, Skip::WeekLimit));
        } else {
            day_n = day_n.saturating_add(1);
            week_n = week_n.saturating_add(1);
            plan.deliver.push(r);
        }
    }
    plan
}

/// Fenêtres `[jour local)` et `[semaine locale)` contenant `now`.
fn windows(now: i64, tz: &TimeZone) -> ((i64, i64), (i64, i64)) {
    let day0 = now.saturating_sub(now.rem_euclid(86_400));
    let fallback_day = (day0, day0.saturating_add(86_400));
    let fallback_week = (fallback_day.0.saturating_sub(6 * 86_400), fallback_day.1);
    let Some(date) = calendar::date_of(now, tz) else {
        return (fallback_day, fallback_week);
    };
    (
        calendar::day_bounds(date, tz).unwrap_or(fallback_day),
        calendar::week_bounds(date, tz).unwrap_or(fallback_week),
    )
}

/// Applique un plan au journal (marque émis / écartés) à l'instant `now`.
/// Retourne `true` si le journal a changé (à sauvegarder).
pub fn apply(plan: &Plan, ledger: &mut Ledger, now: i64) -> bool {
    for r in &plan.deliver {
        ledger.record(Fired {
            event_id: r.event_id,
            start: r.start,
            lead: r.lead,
            at: now,
            counted: true,
            acked: r.level != Level::Red,
        });
    }
    for (r, _) in &plan.skipped {
        ledger.record(Fired {
            event_id: r.event_id,
            start: r.start,
            lead: r.lead,
            at: now,
            counted: false,
            acked: true,
        });
    }
    !plan.deliver.is_empty() || !plan.skipped.is_empty()
}

// ------------------------------------------------------------------ alertes

/// Alerte active affichée par l'île (le rouge se répète jusqu'à acquittement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub event_id: u64,
    pub start: i64,
    pub lead: u32,
    pub level: Level,
    pub title: String,
    pub repeats: u32,
    /// Prochain rappel répété, en `CLOCK_BOOTTIME` (insensible aux sauts
    /// d'horloge, veille comprise).
    pub next_at: Option<Duration>,
    /// Reportée : masquée jusqu'à la prochaine répétition.
    pub snoozed: bool,
    /// Fin d'affichage des alertes non rouges (`CLOCK_BOOTTIME`) ; le rouge
    /// reste jusqu'à acquittement.
    pub expires: Option<Duration>,
}

/// Durée pendant laquelle une alerte verte/jaune reste dans la liste.
pub const CARD_LIFETIME_SECS: u64 = 120;

impl Alert {
    pub fn new(r: &Reminder, boot: Duration) -> Self {
        let b = behavior(r.level);
        Self {
            event_id: r.event_id,
            start: r.start,
            lead: r.lead,
            level: r.level,
            title: r.title.clone(),
            repeats: 0,
            next_at: b.repeat_secs.map(|s| boot + Duration::from_secs(s)),
            snoozed: false,
            expires: (r.level != Level::Red)
                .then(|| boot + Duration::from_secs(CARD_LIFETIME_SECS)),
        }
    }

    pub fn expired(&self, boot: Duration) -> bool {
        self.expires.is_some_and(|t| boot >= t)
    }

    pub fn due(&self, boot: Duration) -> bool {
        self.next_at.is_some_and(|t| boot >= t)
    }

    /// Enregistre une répétition et programme la suivante (ou s'arrête).
    pub fn on_repeat(&mut self, boot: Duration) {
        let b = behavior(self.level);
        self.repeats = self.repeats.saturating_add(1);
        self.snoozed = false;
        self.next_at = match b.repeat_secs {
            Some(s) if self.repeats < b.max_repeats => Some(boot + Duration::from_secs(s)),
            _ => None,
        };
    }

    pub fn snooze(&mut self, boot: Duration) {
        self.next_at = Some(boot + Duration::from_secs(SNOOZE_SECS));
        self.snoozed = true;
        self.repeats = 0;
    }
}

// ---------------------------------------------------------------- horloge

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockEvent {
    Steady,
    /// Le temps a avancé de beaucoup plus que l'intervalle attendu (veille).
    Resumed {
        slept_secs: u64,
    },
    /// L'horloge murale a sauté par rapport à `CLOCK_BOOTTIME` (réglage
    /// manuel, NTP, fuseau) : écart en secondes (positif = vers l'avenir).
    Stepped {
        delta_secs: i64,
    },
}

/// Compare l'horloge murale et `CLOCK_BOOTTIME` entre deux observations.
pub struct ClockWatch {
    last: Option<(i64, Duration)>,
    expected: Duration,
}

impl ClockWatch {
    pub fn new(expected_interval: Duration) -> Self {
        Self {
            last: None,
            expected: expected_interval,
        }
    }

    pub fn observe(&mut self, wall: i64, boot: Duration) -> ClockEvent {
        let prev = self.last.replace((wall, boot));
        let Some((w0, b0)) = prev else {
            return ClockEvent::Steady;
        };
        let boot_delta = i64::try_from(boot.saturating_sub(b0).as_secs()).unwrap_or(i64::MAX);
        let wall_delta = wall.saturating_sub(w0);
        let skew = wall_delta.saturating_sub(boot_delta);
        if skew.saturating_abs() > 5 {
            return ClockEvent::Stepped { delta_secs: skew };
        }
        let slack = self.expected.as_secs().saturating_mul(3).max(30);
        if boot_delta.unsigned_abs() > slack {
            return ClockEvent::Resumed {
                slept_secs: boot_delta.unsigned_abs(),
            };
        }
        ClockEvent::Steady
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agenda::Event;
    use jiff::civil::Date;
    use std::fs;

    fn tz() -> TimeZone {
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn at(y: i16, m: i8, d: i8, h: i8, mi: i8) -> i64 {
        calendar::compose(Date::new(y, m, d).unwrap(), h, mi, &tz()).unwrap()
    }

    fn ev(id: u64, start: i64, level: Level) -> Event {
        Event {
            id,
            title: format!("e{id}"),
            note: String::new(),
            start,
            end: None,
            level,
            reminders: None,
        }
    }

    fn ledger() -> (tempfile::TempDir, Ledger) {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let (l, _) = Ledger::open(&dir).unwrap();
        (t, l)
    }

    fn run(events: &[Event], pol: &Policy, lim: Limits, l: &mut Ledger, now: i64) -> Plan {
        let p = plan(events, pol, lim, l, now, &tz());
        apply(&p, l, now);
        p
    }

    const NOLIM: Limits = Limits {
        per_day: 0,
        per_week: 0,
    };

    // ---- saisie / affichage

    #[test]
    fn parse_leads_forms() {
        assert_eq!(parse_leads("1j, 1h, 10min").unwrap(), vec![1440, 60, 10]);
        assert_eq!(parse_leads("10, 60 ,1d").unwrap(), vec![1440, 60, 10]);
        assert_eq!(parse_leads("1440 60 10").unwrap(), vec![1440, 60, 10]);
        assert_eq!(parse_leads("1h30").unwrap(), vec![90]);
        assert_eq!(parse_leads("1 h 30").unwrap(), vec![90]);
        assert_eq!(parse_leads("2h; 15m").unwrap(), vec![120, 15]);
        assert_eq!(parse_leads("1j2h").unwrap(), vec![1560]);
        assert_eq!(parse_leads("0").unwrap(), vec![0]);
        assert_eq!(parse_leads("  ").unwrap(), Vec::<u32>::new());
        assert_eq!(parse_leads("10,10,10").unwrap(), vec![10]);
        assert_eq!(parse_leads("30j").unwrap(), vec![43_200]);
    }

    #[test]
    fn parse_leads_errors() {
        for bad in [
            "abc",
            "31j",
            "-5",
            "1x",
            "h",
            "99999999999",
            "1,2,3,4,5,6",
            "1.5h",
            "10 min 5 x",
        ] {
            assert!(parse_leads(bad).is_err(), "{bad} devrait échouer");
        }
    }

    #[test]
    fn lead_format_roundtrips() {
        for m in [
            0u32, 1, 5, 10, 59, 60, 61, 90, 120, 1439, 1440, 1500, 2880, 43_200,
        ] {
            assert_eq!(parse_leads(&fmt_lead(m)).unwrap(), vec![m], "{m}");
        }
        assert_eq!(fmt_leads(&[1440, 60, 10]), "1j, 1h, 10min");
    }

    #[test]
    fn until_texts() {
        let s = 1_800_000_000;
        assert_eq!(until_text(s, s), "maintenant");
        assert_eq!(until_text(s + 30, s), "maintenant");
        assert_eq!(until_text(s + 600, s), "dans 10 min");
        assert_eq!(until_text(s + 599, s), "dans 10 min");
        assert_eq!(
            until_text(s + 3600, s),
            "dans 60 min".replace("60 min", "1 h")
        );
        assert_eq!(until_text(s + 3900, s), "dans 1 h 05");
        assert_eq!(until_text(s + 86_400, s), "dans 1 j");
        assert_eq!(until_text(s + 90_000, s), "dans 1 j 1 h");
        assert_eq!(until_text(s - 180, s), "commencé il y a 3 min");
    }

    // ---- planification

    #[test]
    fn default_policy_per_level() {
        let p = Policy::default();
        assert_eq!(p.red.len(), 3);
        assert_eq!(p.yellow.len(), 2);
        assert_eq!(p.green.len(), 1);
        let mut e = ev(1, 1_800_000_000, Level::Green);
        assert_eq!(p.effective(&e), vec![10]);
        e.reminders = Some(vec![5, 120]);
        assert_eq!(p.effective(&e), vec![120, 5]);
        e.reminders = Some(vec![]);
        assert!(p.effective(&e).is_empty());
    }

    #[test]
    fn fires_each_lead_once_in_order() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        let pol = Policy::default();
        assert!(
            run(&evs, &pol, NOLIM, &mut l, start - 2 * 86_400)
                .deliver
                .is_empty()
        );
        let p = run(&evs, &pol, NOLIM, &mut l, start - 86_400);
        assert_eq!(p.deliver.len(), 1);
        assert_eq!(p.deliver[0].lead, 1440);
        // même instant : plus rien (anti-doublon)
        assert!(
            run(&evs, &pol, NOLIM, &mut l, start - 86_400 + 5)
                .deliver
                .is_empty()
        );
        let p = run(&evs, &pol, NOLIM, &mut l, start - 3600);
        assert_eq!(
            p.deliver.iter().map(|r| r.lead).collect::<Vec<_>>(),
            vec![60]
        );
        let p = run(&evs, &pol, NOLIM, &mut l, start - 600);
        assert_eq!(
            p.deliver.iter().map(|r| r.lead).collect::<Vec<_>>(),
            vec![10]
        );
        assert!(run(&evs, &pol, NOLIM, &mut l, start).deliver.is_empty());
        assert!(
            run(&evs, &pol, NOLIM, &mut l, start + 100)
                .skipped
                .is_empty()
        );
    }

    #[test]
    fn counts_per_level_policy() {
        // tout est dû d'un coup mais un rappel par événement : on compte
        // les rappels réellement distincts émis sur toute la vie de l'événement
        let start = at(2026, 12, 20, 10, 0);
        for (level, expected) in [(Level::Green, 1), (Level::Yellow, 2), (Level::Red, 3)] {
            let (_t, mut l) = ledger();
            let evs = [ev(1, start, level)];
            let pol = Policy::default();
            let mut total = 0;
            let mut t = start - 3 * 86_400;
            while t < start + 60 {
                total += run(&evs, &pol, NOLIM, &mut l, t).deliver.len();
                t += 30;
            }
            assert_eq!(total, expected, "{level:?}");
        }
    }

    #[test]
    fn resume_collapses_burst_to_closest() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        // la machine dort jusqu'à 5 min avant : 3 rappels sont dus
        let p = run(&evs, &Policy::default(), NOLIM, &mut l, start - 300);
        assert_eq!(p.deliver.len(), 1);
        assert_eq!(p.deliver[0].lead, 10);
        assert_eq!(p.skipped.len(), 2);
        assert!(p.skipped.iter().all(|(_, s)| *s == Skip::Superseded));
        // les écartés ne comptent pas et ne reviennent pas
        assert_eq!(l.count_between(0, i64::MAX), 1);
        assert!(
            run(&evs, &Policy::default(), NOLIM, &mut l, start - 200)
                .deliver
                .is_empty()
        );
    }

    #[test]
    fn past_and_ended_events_stay_silent() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        let p = run(
            &evs,
            &Policy::default(),
            NOLIM,
            &mut l,
            start + LATE_GRACE_SECS + 1,
        );
        assert!(p.deliver.is_empty() && p.skipped.is_empty());
        // juste après le début : encore émis (reprise tardive de veille)
        let p = run(&evs, &Policy::default(), NOLIM, &mut l, start + 120);
        assert_eq!(p.deliver.len(), 1);
        // événement avec fin : actif jusqu'à la fin
        let mut long = ev(2, start, Level::Yellow);
        long.end = Some(start + 7200);
        let pol = Policy {
            green: vec![],
            yellow: vec![0],
            red: vec![],
        };
        let p = run(&[long], &pol, NOLIM, &mut l, start + 3600);
        assert_eq!(p.deliver.len(), 1);
    }

    #[test]
    fn editing_the_start_rearms_reminders() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let pol = Policy::default();
        assert_eq!(
            run(
                &[ev(1, start, Level::Green)],
                &pol,
                NOLIM,
                &mut l,
                start - 600
            )
            .deliver
            .len(),
            1
        );
        // déplacé d'une heure : le rappel redevient dû
        let moved = [ev(1, start + 3600, Level::Green)];
        assert_eq!(
            run(&moved, &pol, NOLIM, &mut l, start + 3000).deliver.len(),
            1
        );
    }

    #[test]
    fn per_day_limit_drops_lower_levels_first() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [
            ev(1, start, Level::Green),
            ev(2, start, Level::Yellow),
            ev(3, start, Level::Green),
            ev(4, start, Level::Red),
        ];
        let pol = Policy {
            green: vec![10],
            yellow: vec![10],
            red: vec![10],
        };
        let lim = Limits {
            per_day: 2,
            per_week: 0,
        };
        let p = run(&evs, &pol, lim, &mut l, start - 600);
        let delivered: Vec<u64> = p.deliver.iter().map(|r| r.event_id).collect();
        assert_eq!(delivered, vec![4, 2], "rouge puis jaune d'abord");
        assert_eq!(p.skipped.len(), 2);
        assert!(p.skipped.iter().all(|(_, s)| *s == Skip::DayLimit));
        // les écartés ne sont pas reportés
        assert!(run(&evs, &pol, lim, &mut l, start - 300).deliver.is_empty());
    }

    #[test]
    fn red_ignores_limits_but_counts() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let pol = Policy {
            green: vec![10],
            yellow: vec![],
            red: vec![10],
        };
        let evs = [
            ev(1, start, Level::Red),
            ev(2, start, Level::Red),
            ev(3, start, Level::Green),
        ];
        let lim = Limits {
            per_day: 1,
            per_week: 1,
        };
        let p = run(&evs, &pol, lim, &mut l, start - 600);
        assert_eq!(p.deliver.len(), 2);
        assert!(p.deliver.iter().all(|r| r.level == Level::Red));
        assert_eq!(p.skipped.len(), 1);
        assert_eq!(l.count_between(0, i64::MAX), 2);
    }

    #[test]
    fn day_limit_resets_at_local_midnight_with_dst() {
        let (_t, mut l) = ledger();
        let pol = Policy {
            green: vec![0],
            yellow: vec![],
            red: vec![],
        };
        let lim = Limits {
            per_day: 1,
            per_week: 0,
        };
        // 28 mars 2026 : veille du passage à l'heure d'été
        let a = at(2026, 3, 28, 23, 0);
        let b = at(2026, 3, 28, 23, 30);
        let c = at(2026, 3, 29, 0, 10); // jour suivant (23 h de long)
        let d = at(2026, 3, 29, 23, 30);
        let evs = [
            ev(1, a, Level::Green),
            ev(2, b, Level::Green),
            ev(3, c, Level::Green),
            ev(4, d, Level::Green),
        ];
        assert_eq!(run(&evs, &pol, lim, &mut l, a).deliver.len(), 1);
        // même jour local : limite atteinte
        let p = run(&evs, &pol, lim, &mut l, b);
        assert!(p.deliver.is_empty());
        assert_eq!(p.skipped[0].1, Skip::DayLimit);
        // minuit local passé : compteur remis à zéro
        assert_eq!(run(&evs, &pol, lim, &mut l, c).deliver.len(), 1);
        assert_eq!(run(&evs, &pol, lim, &mut l, d).skipped.len(), 1);
    }

    #[test]
    fn week_limit_spans_days_and_resets_on_monday() {
        let (_t, mut l) = ledger();
        let pol = Policy {
            green: vec![0],
            yellow: vec![],
            red: vec![],
        };
        let lim = Limits {
            per_day: 0,
            per_week: 3,
        };
        // semaine du lundi 14 au dimanche 20 décembre 2026
        let days = [14, 15, 16, 17, 18];
        let evs: Vec<Event> = days
            .iter()
            .enumerate()
            .map(|(i, d)| ev(i as u64 + 1, at(2026, 12, *d, 9, 0), Level::Green))
            .collect();
        let mut delivered = 0;
        let mut skipped = 0;
        for d in days {
            let p = run(&evs, &pol, lim, &mut l, at(2026, 12, d, 9, 0));
            delivered += p.deliver.len();
            skipped += p.skipped.len();
        }
        assert_eq!((delivered, skipped), (3, 2));
        assert!(
            run(&evs, &pol, lim, &mut l, at(2026, 12, 20, 23, 59))
                .skipped
                .is_empty()
        );
        // lundi 21 : nouvelle semaine
        let mon = [ev(9, at(2026, 12, 21, 0, 5), Level::Green)];
        assert_eq!(
            run(&mon, &pol, lim, &mut l, at(2026, 12, 21, 0, 5))
                .deliver
                .len(),
            1
        );
    }

    #[test]
    fn day_and_week_limits_combine() {
        let (_t, mut l) = ledger();
        let pol = Policy {
            green: vec![],
            yellow: vec![0],
            red: vec![],
        };
        let lim = Limits {
            per_day: 2,
            per_week: 3,
        };
        let evs: Vec<Event> = (0..6)
            .map(|i| {
                ev(
                    i + 1,
                    at(2026, 12, 14 + (i / 3) as i8, 9, (i % 3) as i8),
                    Level::Yellow,
                )
            })
            .collect();
        let mut got = Vec::new();
        for e in &evs {
            let p = run(&evs, &pol, lim, &mut l, e.start);
            got.push((
                p.deliver.len(),
                p.skipped.iter().map(|s| s.1).collect::<Vec<_>>(),
            ));
        }
        // jour 1 : 2 émis puis limite jour ; jour 2 : 1 émis (semaine = 3) puis limites
        assert_eq!(got[0].0 + got[1].0 + got[2].0, 2);
        assert_eq!(got[2].1, vec![Skip::DayLimit]);
        assert_eq!(got[3].0, 1);
        assert_eq!(got[4].1, vec![Skip::WeekLimit]);
    }

    #[test]
    fn zero_means_unlimited_and_sanitised_caps() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let pol = Policy {
            green: vec![10],
            yellow: vec![],
            red: vec![],
        };
        let evs: Vec<Event> = (1..=30).map(|i| ev(i, start, Level::Green)).collect();
        assert_eq!(
            run(&evs, &pol, NOLIM, &mut l, start - 600).deliver.len(),
            30
        );
        assert_eq!(
            Limits {
                per_day: 5000,
                per_week: 99_999
            }
            .sanitized(),
            Limits {
                per_day: MAX_PER_DAY,
                per_week: MAX_PER_WEEK
            }
        );
    }

    #[test]
    fn clock_going_backwards_does_not_refire() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Yellow)];
        let pol = Policy::default();
        assert_eq!(
            run(&evs, &pol, NOLIM, &mut l, start - 3600).deliver.len(),
            1
        );
        // l'horloge recule de 2 h puis repasse : rien de nouveau pour 60 min
        assert!(
            run(&evs, &pol, NOLIM, &mut l, start - 7200)
                .deliver
                .is_empty()
        );
        assert!(
            run(&evs, &pol, NOLIM, &mut l, start - 3590)
                .deliver
                .is_empty()
        );
        assert_eq!(run(&evs, &pol, NOLIM, &mut l, start - 600).deliver.len(), 1);
    }

    #[test]
    fn plan_is_pure() {
        let (_t, l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        let a = plan(&evs, &Policy::default(), NOLIM, &l, start - 300, &tz());
        let b = plan(&evs, &Policy::default(), NOLIM, &l, start - 300, &tz());
        assert_eq!(a, b);
        assert_eq!(l.len(), 0);
    }

    // ---- journal

    #[test]
    fn ledger_persists_and_prevents_duplicates_after_restart() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        let (mut l, o) = Ledger::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Fresh);
        let p = run(&evs, &Policy::default(), NOLIM, &mut l, start - 3600);
        assert_eq!(p.deliver.len(), 1);
        l.save().unwrap();
        let md = fs::metadata(dir.join("reminders.json")).unwrap();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&md.permissions()) & 0o777,
            0o600
        );
        // « redémarrage »
        let (mut l2, o) = Ledger::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Loaded);
        assert!(
            run(&evs, &Policy::default(), NOLIM, &mut l2, start - 3590)
                .deliver
                .is_empty()
        );
        // les compteurs survivent aussi
        assert_eq!(l2.count_between(0, i64::MAX), 1);
    }

    #[test]
    fn red_stays_unacked_until_ack_and_survives_restart() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red), ev(2, start, Level::Yellow)];
        let (mut l, _) = Ledger::open(&dir).unwrap();
        run(&evs, &Policy::default(), NOLIM, &mut l, start - 600);
        l.save().unwrap();
        let (mut l, _) = Ledger::open(&dir).unwrap();
        let un = l.unacked_red(&evs, start - 500);
        assert_eq!(un.len(), 1);
        assert_eq!(un[0].1.id, 1);
        assert!(l.ack(1, start, 10));
        assert!(!l.ack(1, start, 10));
        assert!(l.unacked_red(&evs, start - 500).is_empty());
    }

    #[test]
    fn unacked_red_ignores_finished_or_edited_events() {
        let (_t, mut l) = ledger();
        let start = at(2026, 12, 20, 10, 0);
        let evs = [ev(1, start, Level::Red)];
        run(&evs, &Policy::default(), NOLIM, &mut l, start - 600);
        assert_eq!(l.unacked_red(&evs, start - 100).len(), 1);
        assert!(l.unacked_red(&evs, start + LATE_GRACE_SECS + 1).is_empty());
        assert!(
            l.unacked_red(&[ev(1, start + 60, Level::Red)], start - 100)
                .is_empty()
        );
        assert!(
            l.unacked_red(&[ev(1, start, Level::Green)], start - 100)
                .is_empty()
        );
        assert!(l.unacked_red(&[], start - 100).is_empty());
    }

    #[test]
    fn corrupt_ledger_is_quarantined() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        for bad in [&b"nope"[..], br#"{"version":2,"fired":[]}"#] {
            fs::write(dir.join("reminders.json"), bad).unwrap();
            let (l, o) = Ledger::open(&dir).unwrap();
            let LoadOutcome::Quarantined(p) = o else {
                panic!()
            };
            assert_eq!(fs::read(p).unwrap(), bad);
            assert_eq!(l.len(), 0);
        }
    }

    #[test]
    fn hostile_ledger_entries_dropped_and_caps() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("reminders.json"),
            br#"{"version":1,"fired":[
              {"event_id":1,"start":1800000000,"lead":10,"at":1800000000,"counted":true,"acked":true},
              {"event_id":2,"start":-5,"lead":10,"at":1,"counted":true,"acked":true},
              {"event_id":3,"start":1800000000,"lead":99999999,"at":1,"counted":true,"acked":true},
              {"event_id":4,"start":1800000000,"lead":1,"at":-9,"counted":true,"acked":true}]}"#,
        )
        .unwrap();
        let (l, o) = Ledger::open(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Loaded);
        assert_eq!(l.len(), 1);
        // trop d'entrées -> quarantaine
        let many: Vec<String> = (0..=MAX_FIRED)
            .map(|i| format!(r#"{{"event_id":{i},"start":1800000000,"lead":1,"at":1,"counted":false,"acked":true}}"#))
            .collect();
        fs::write(
            dir.join("reminders.json"),
            format!(r#"{{"version":1,"fired":[{}]}}"#, many.join(",")),
        )
        .unwrap();
        assert!(matches!(
            Ledger::open(&dir).unwrap().1,
            LoadOutcome::Quarantined(_)
        ));
    }

    #[test]
    fn prune_keeps_dedup_keys_for_future_events() {
        let (_t, mut l) = ledger();
        let now = at(2026, 12, 20, 10, 0);
        // rappel émis il y a 20 jours pour un événement dans 10 jours : à garder
        l.record(Fired {
            event_id: 1,
            start: now + 10 * 86_400,
            lead: 43_200,
            at: now - 20 * 86_400,
            counted: true,
            acked: true,
        });
        // ancien et passé : à retirer
        l.record(Fired {
            event_id: 2,
            start: now - 20 * 86_400,
            lead: 10,
            at: now - 20 * 86_400,
            counted: true,
            acked: true,
        });
        // récent : à garder
        l.record(Fired {
            event_id: 3,
            start: now - 2 * 86_400,
            lead: 10,
            at: now - 2 * 86_400,
            counted: true,
            acked: true,
        });
        assert!(l.prune(now));
        assert!(l.has(1, now + 10 * 86_400, 43_200));
        assert!(!l.has(2, now - 20 * 86_400, 10));
        assert!(l.has(3, now - 2 * 86_400, 10));
        assert!(!l.prune(now));
    }

    #[test]
    fn ledger_size_is_capped() {
        let (_t, mut l) = ledger();
        for i in 0..(MAX_FIRED as u64 + 50) {
            l.record(Fired {
                event_id: i,
                start: 1_800_000_000,
                lead: 1,
                at: i as i64,
                counted: false,
                acked: true,
            });
        }
        assert_eq!(l.len(), MAX_FIRED);
        assert!(!l.has(0, 1_800_000_000, 1));
        assert!(l.has(MAX_FIRED as u64 + 49, 1_800_000_000, 1));
    }

    // ---- alertes et horloge

    #[test]
    fn red_alert_repeats_until_cap_and_snoozes() {
        let r = Reminder {
            event_id: 1,
            start: 1_800_000_000,
            lead: 10,
            level: Level::Red,
            due_at: 0,
            title: "t".into(),
        };
        let b = Duration::from_secs(1000);
        let mut a = Alert::new(&r, b);
        assert!(!a.due(b));
        assert!(!a.due(b + Duration::from_secs(119)));
        assert!(a.due(b + Duration::from_secs(120)));
        let mut now = b;
        for i in 1..=10 {
            now += Duration::from_secs(120);
            assert!(a.due(now));
            a.on_repeat(now);
            assert_eq!(a.repeats, i);
        }
        assert_eq!(a.next_at, None, "plafond de répétitions atteint");
        assert!(!a.due(now + Duration::from_secs(10_000)));
        a.snooze(now);
        assert!(!a.due(now + Duration::from_secs(SNOOZE_SECS - 1)));
        assert!(a.due(now + Duration::from_secs(SNOOZE_SECS)));
        // une longue veille : l'alerte est due d'un coup, une seule fois
        let mut a = Alert::new(&r, b);
        let later = b + Duration::from_secs(5 * 3600);
        assert!(a.due(later));
        a.on_repeat(later);
        assert!(!a.due(later));
    }

    #[test]
    fn snooze_hides_until_next_repeat_and_cards_expire() {
        let r = Reminder {
            event_id: 1,
            start: 1,
            lead: 1,
            level: Level::Red,
            due_at: 0,
            title: "t".into(),
        };
        let b = Duration::from_secs(10);
        let mut a = Alert::new(&r, b);
        assert!(!a.snoozed && !a.expired(b + Duration::from_secs(99_999)));
        a.snooze(b);
        assert!(a.snoozed);
        a.on_repeat(b + Duration::from_secs(SNOOZE_SECS));
        assert!(!a.snoozed);
        let g = Reminder {
            level: Level::Green,
            ..r
        };
        let a = Alert::new(&g, b);
        assert!(!a.expired(b));
        assert!(a.expired(b + Duration::from_secs(CARD_LIFETIME_SECS)));
    }

    #[test]
    fn green_and_yellow_do_not_repeat() {
        for lvl in [Level::Green, Level::Yellow] {
            let r = Reminder {
                event_id: 1,
                start: 1,
                lead: 1,
                level: lvl,
                due_at: 0,
                title: "t".into(),
            };
            let a = Alert::new(&r, Duration::from_secs(5));
            assert_eq!(a.next_at, None);
            assert!(!a.due(Duration::from_secs(999_999)));
        }
        assert!(!behavior(Level::Green).open_island);
        assert!(!behavior(Level::Green).desktop);
        assert!(behavior(Level::Red).flash_secs == 0 && behavior(Level::Red).urgency == 2);
    }

    #[test]
    fn extreme_clocks_and_dates_never_panic() {
        use crate::agenda::{MAX_TS, MIN_TS};
        let (_t, mut l) = ledger();
        let evs = [
            ev(1, MIN_TS, Level::Red),
            ev(2, MAX_TS - 1, Level::Yellow),
            ev(3, MIN_TS, Level::Green),
        ];
        for now in [
            i64::MIN,
            i64::MIN + 1,
            -1,
            0,
            MIN_TS,
            MAX_TS,
            i64::MAX - 1,
            i64::MAX,
        ] {
            let p = plan(&evs, &Policy::default(), Limits::default(), &l, now, &tz());
            apply(&p, &mut l, now);
            let _ = until_text(MAX_TS, now);
            let _ = until_text(MIN_TS, now);
            let _ = l.prune(now);
            let _ = l.unacked_red(&evs, now);
            let _ = is_over(&evs[0], now);
        }
        let mut cw = ClockWatch::new(Duration::from_secs(10));
        for (w, b) in [(i64::MAX, 5u64), (i64::MIN, 6), (0, u64::MAX / 2), (7, 0)] {
            let _ = cw.observe(w, Duration::from_secs(b));
        }
    }

    #[test]
    fn clock_watch_detects_steps_and_resume() {
        let mut w = ClockWatch::new(Duration::from_secs(10));
        let s = Duration::from_secs;
        assert_eq!(w.observe(1000, s(500)), ClockEvent::Steady);
        assert_eq!(w.observe(1010, s(510)), ClockEvent::Steady);
        assert_eq!(w.observe(1021, s(520)), ClockEvent::Steady); // 1 s de dérive
        // veille de 2 h : murale et boottime avancent ensemble
        assert_eq!(
            w.observe(1021 + 7200, s(520 + 7200)),
            ClockEvent::Resumed { slept_secs: 7200 }
        );
        // saut manuel de +1 h
        assert_eq!(
            w.observe(1021 + 7210 + 3600, s(520 + 7210)),
            ClockEvent::Stepped { delta_secs: 3600 }
        );
        // recul de 10 min
        assert_eq!(
            w.observe(1021 + 7220 + 3600 - 600, s(520 + 7220)),
            ClockEvent::Stepped { delta_secs: -600 }
        );
    }
}
