//! Dates locales (fuseau horaire, heure d'été) et grille de mois. Logique
//! pure, testable avec un fuseau POSIX fixe : aucun accès à l'horloge ni à
//! `unsafe` (jiff lit le fuseau du système en Rust sûr).

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

pub const MONTHS_FR: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
pub const WEEKDAYS_FR: [&str; 7] = ["lun", "mar", "mer", "jeu", "ven", "sam", "dim"];

/// Fuseau local du système (variable `TZ` ou `/etc/localtime`, UTC en repli).
pub fn system_tz() -> TimeZone {
    TimeZone::system()
}

pub fn civil_at(ts: i64, tz: &TimeZone) -> Option<DateTime> {
    Timestamp::from_second(ts).ok().map(|t| tz.to_datetime(t))
}

pub fn date_of(ts: i64, tz: &TimeZone) -> Option<Date> {
    civil_at(ts, tz).map(|d| d.date())
}

/// Instant (secondes Unix) d'une date et heure locales. Pendant un « trou »
/// d'heure d'été, l'heure est décalée vers l'avant ; pendant un chevauchement
/// c'est la première occurrence (désambiguïsation « compatible »).
pub fn compose(date: Date, hour: i8, minute: i8, tz: &TimeZone) -> Option<i64> {
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) {
        return None;
    }
    let dt = date.at(hour, minute, 0, 0);
    tz.to_timestamp(dt).ok().map(Timestamp::as_second)
}

/// `[début, fin[` du jour local (un jour fait 23, 24 ou 25 heures).
pub fn day_bounds(date: Date, tz: &TimeZone) -> Option<(i64, i64)> {
    let start = tz
        .to_timestamp(date.at(0, 0, 0, 0))
        .ok()
        .map(Timestamp::as_second)?;
    let next = date.tomorrow().ok()?;
    let end = tz
        .to_timestamp(next.at(0, 0, 0, 0))
        .ok()
        .map(Timestamp::as_second)?;
    Some((start, end))
}

/// Lundi de la semaine (locale, ISO) contenant `date`.
pub fn week_start(date: Date) -> Option<Date> {
    let back = i64::from(date.weekday().to_monday_zero_offset());
    date.checked_sub(Span::new().days(back)).ok()
}

/// `[lundi 00:00, lundi suivant 00:00[` en secondes Unix.
pub fn week_bounds(date: Date, tz: &TimeZone) -> Option<(i64, i64)> {
    let mon = week_start(date)?;
    let next = mon.checked_add(Span::new().days(7)).ok()?;
    let (s, _) = day_bounds(mon, tz)?;
    let (e, _) = day_bounds(next, tz)?;
    Some((s, e))
}

pub fn add_days(date: Date, n: i64) -> Option<Date> {
    date.checked_add(Span::new().days(n)).ok()
}

/// Premier du mois décalé de `delta` mois (peut être négatif).
pub fn shift_month(first: Date, delta: i32) -> Option<Date> {
    let idx = i32::from(first.year()) * 12 + i32::from(first.month()) - 1 + delta;
    let (y, m) = (idx.div_euclid(12), idx.rem_euclid(12) + 1);
    Date::new(i16::try_from(y).ok()?, i8::try_from(m).ok()?, 1).ok()
}

/// Grille de 6 semaines (42 cases, lundi en premier) ; `None` hors du mois.
pub fn month_grid(year: i16, month: i8) -> Vec<Option<Date>> {
    let Ok(first) = Date::new(year, month, 1) else {
        return Vec::new();
    };
    let lead = usize::try_from(first.weekday().to_monday_zero_offset()).unwrap_or(0);
    let days = usize::try_from(first.days_in_month()).unwrap_or(30);
    (0..42usize)
        .map(|i| {
            let d = i.checked_sub(lead)?;
            if d >= days {
                return None;
            }
            Date::new(year, month, i8::try_from(d + 1).ok()?).ok()
        })
        .collect()
}

/// `AAAA-MM-JJ` strict.
pub fn parse_date(s: &str) -> Option<Date> {
    let s = s.trim();
    let mut it = s.split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 || m.len() > 2 || d.len() > 2 {
        return None;
    }
    if ![y, m, d]
        .iter()
        .all(|p| p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Date::new(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?).ok()
}

/// `HH:MM` (ou `HHhMM`, `HH`), 24 h.
pub fn parse_time(s: &str) -> Option<(i8, i8)> {
    let s = s.trim().to_lowercase().replace('h', ":");
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h, if m.is_empty() { "0" } else { m }),
        None => (s.as_str(), "0"),
    };
    if h.is_empty() || h.len() > 2 || m.len() > 2 {
        return None;
    }
    if !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (i8, i8) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

pub fn fmt_date(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
}

pub fn fmt_hm(ts: i64, tz: &TimeZone) -> String {
    civil_at(ts, tz).map_or_else(
        || "--:--".into(),
        |d| format!("{:02}:{:02}", d.hour(), d.minute()),
    )
}

/// « 14 décembre 2026 ».
pub fn fmt_long(d: Date) -> String {
    let m = usize::try_from(d.month() - 1)
        .ok()
        .and_then(|i| MONTHS_FR.get(i))
        .copied()
        .unwrap_or("?");
    format!("{} {} {}", d.day(), m, d.year())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paris : heure d'été du dernier dimanche de mars (02:00 → 03:00) au
    /// dernier dimanche d'octobre (03:00 → 02:00). Sans fichier tzdata.
    fn paris() -> TimeZone {
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn d(y: i16, m: i8, day: i8) -> Date {
        Date::new(y, m, day).unwrap()
    }

    #[test]
    fn compose_and_back() {
        let tz = paris();
        let ts = compose(d(2026, 12, 14), 9, 30, &tz).unwrap();
        // 09:30 CET = 08:30 UTC
        assert_eq!(ts, 1_797_237_000);
        assert_eq!(fmt_hm(ts, &tz), "09:30");
        assert_eq!(date_of(ts, &tz), Some(d(2026, 12, 14)));
        assert!(compose(d(2026, 12, 14), 24, 0, &tz).is_none());
        assert!(compose(d(2026, 12, 14), 0, 60, &tz).is_none());
    }

    #[test]
    fn day_lengths_across_dst() {
        let tz = paris();
        // 29 mars 2026 : passage à l'heure d'été -> 23 h
        let (s, e) = day_bounds(d(2026, 3, 29), &tz).unwrap();
        assert_eq!(e - s, 23 * 3600);
        // 25 octobre 2026 : retour à l'heure d'hiver -> 25 h
        let (s, e) = day_bounds(d(2026, 10, 25), &tz).unwrap();
        assert_eq!(e - s, 25 * 3600);
        let (s, e) = day_bounds(d(2026, 6, 1), &tz).unwrap();
        assert_eq!(e - s, 24 * 3600);
    }

    #[test]
    fn dst_gap_and_overlap_are_resolved() {
        let tz = paris();
        // 02:30 le 29 mars 2026 n'existe pas : décalé vers l'avant (03:30 CEST).
        let ts = compose(d(2026, 3, 29), 2, 30, &tz).unwrap();
        assert_eq!(fmt_hm(ts, &tz), "03:30");
        // 02:30 le 25 octobre 2026 existe deux fois : la première (CEST).
        let ts = compose(d(2026, 10, 25), 2, 30, &tz).unwrap();
        assert_eq!(ts, 1_792_888_200); // 00:30 UTC = 02:30 CEST
        // l'événement de 09:00 le lendemain d'un changement d'heure reste à 09:00
        let a = compose(d(2026, 3, 28), 9, 0, &tz).unwrap();
        let b = compose(d(2026, 3, 29), 9, 0, &tz).unwrap();
        assert_eq!(b - a, 23 * 3600);
    }

    #[test]
    fn week_bounds_monday_start() {
        let tz = paris();
        // 14 décembre 2026 est un lundi
        assert_eq!(week_start(d(2026, 12, 14)), Some(d(2026, 12, 14)));
        assert_eq!(week_start(d(2026, 12, 20)), Some(d(2026, 12, 14)));
        assert_eq!(week_start(d(2026, 12, 21)), Some(d(2026, 12, 21)));
        let (s, e) = week_bounds(d(2026, 12, 17), &tz).unwrap();
        assert_eq!(e - s, 7 * 24 * 3600);
        // semaine du changement d'heure : 167 h
        let (s, e) = week_bounds(d(2026, 3, 27), &tz).unwrap();
        assert_eq!(e - s, (7 * 24 - 1) * 3600);
        // chevauchement d'année
        assert_eq!(week_start(d(2027, 1, 1)), Some(d(2026, 12, 28)));
    }

    #[test]
    fn month_grid_shape() {
        let g = month_grid(2026, 12);
        assert_eq!(g.len(), 42);
        // 1er décembre 2026 : mardi -> une case vide devant
        assert_eq!(g[0], None);
        assert_eq!(g[1], Some(d(2026, 12, 1)));
        assert_eq!(g.iter().flatten().count(), 31);
        assert_eq!(month_grid(2026, 13).len(), 0);
        let feb = month_grid(2028, 2);
        assert_eq!(feb.iter().flatten().count(), 29);
    }

    #[test]
    fn shift_month_wraps() {
        assert_eq!(shift_month(d(2026, 12, 1), 1), Some(d(2027, 1, 1)));
        assert_eq!(shift_month(d(2026, 1, 1), -1), Some(d(2025, 12, 1)));
        assert_eq!(shift_month(d(2026, 6, 1), -18), Some(d(2024, 12, 1)));
        assert_eq!(shift_month(d(2026, 6, 1), 0), Some(d(2026, 6, 1)));
    }

    #[test]
    fn parsing_is_strict() {
        assert_eq!(parse_date("2026-12-14"), Some(d(2026, 12, 14)));
        assert_eq!(parse_date(" 2026-2-3 "), Some(d(2026, 2, 3)));
        assert_eq!(parse_date("2026-02-30"), None);
        assert_eq!(parse_date("26-12-14"), None);
        assert_eq!(parse_date("2026-12-14-1"), None);
        assert_eq!(parse_date("2026/12/14"), None);
        assert_eq!(parse_date("+026-12-14"), None);
        assert_eq!(parse_date(""), None);
        assert_eq!(parse_time("09:30"), Some((9, 30)));
        assert_eq!(parse_time("9h05"), Some((9, 5)));
        assert_eq!(parse_time("17"), Some((17, 0)));
        assert_eq!(parse_time("24:00"), None);
        assert_eq!(parse_time("12:60"), None);
        assert_eq!(parse_time("-1:00"), None);
        assert_eq!(parse_time("1:2:3"), None);
        assert_eq!(parse_time(""), None);
    }

    #[test]
    fn formatting() {
        assert_eq!(fmt_date(d(2026, 3, 5)), "2026-03-05");
        assert_eq!(fmt_long(d(2026, 12, 14)), "14 décembre 2026");
    }
}
