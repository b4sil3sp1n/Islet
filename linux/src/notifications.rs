//! Modèle des notifications (en mémoire uniquement, jamais écrites sur disque).

use crate::sanitize::{MAX_BODY_CHARS, clean_text};
use std::collections::VecDeque;

pub const MAX_STORED: usize = 40;
const MAX_SUMMARY_CHARS: usize = 80;
const MAX_APP_CHARS: usize = 40;
/// Taille maximale d'entrée examinée avant nettoyage (borne le coût CPU).
const MAX_RAW_BYTES: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notif {
    pub id: u32,
    pub app: String,
    pub summary: String,
    pub body: String,
}

/// Retire les balises (`<b>`, `<a href=…>`, …) et décode les entités de base.
/// Le résultat est du texte brut : à afficher sans balisage.
pub fn strip_markup(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for c in input.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or("")
}

/// Construit une notification assainie à partir des champs D-Bus bruts.
pub fn build(id: u32, app: &str, summary: &str, body: &str) -> Notif {
    Notif {
        id,
        app: clean_text(truncate_bytes(app, MAX_RAW_BYTES), MAX_APP_CHARS),
        summary: clean_text(truncate_bytes(summary, MAX_RAW_BYTES), MAX_SUMMARY_CHARS),
        body: clean_text(
            &strip_markup(truncate_bytes(body, MAX_RAW_BYTES)),
            MAX_BODY_CHARS,
        ),
    }
}

/// Seau à jetons : borne le débit des notifications acceptées (anti-inondation).
/// Chaque notification coûte une reconstruction de la liste côté UI.
#[derive(Debug)]
pub struct RateLimiter {
    tokens: f64,
    last: std::time::Instant,
}

impl RateLimiter {
    pub const BURST: f64 = 20.0;
    pub const PER_SEC: f64 = 5.0;

    pub fn new(now: std::time::Instant) -> Self {
        Self {
            tokens: Self::BURST,
            last: now,
        }
    }

    pub fn allow(&mut self, now: std::time::Instant) -> bool {
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * Self::PER_SEC).min(Self::BURST);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Default)]
pub struct NotifStore {
    items: VecDeque<Notif>,
}

impl NotifStore {
    /// Ajoute (ou remplace, si même id) ; les plus récentes en tête, 40 au plus.
    pub fn push(&mut self, n: Notif) {
        self.items.retain(|x| x.id != n.id);
        self.items.push_front(n);
        self.items.truncate(MAX_STORED);
    }

    pub fn dismiss(&mut self, id: u32) {
        self.items.retain(|x| x.id != id);
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = &Notif> {
        self.items.iter()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_tags_and_entities() {
        assert_eq!(
            strip_markup("<b>Salut</b> &amp; <a href=\"x\">lien</a>"),
            "Salut & lien"
        );
        assert_eq!(strip_markup("a &lt;script&gt; b"), "a <script> b");
        assert_eq!(strip_markup("<<b>>x"), ">x");
    }

    #[test]
    fn build_is_bounded_and_clean() {
        let huge = "é".repeat(100_000);
        let n = build(1, &huge, &huge, &huge);
        assert!(n.app.chars().count() <= MAX_APP_CHARS + 1);
        assert!(n.summary.chars().count() <= MAX_SUMMARY_CHARS + 1);
        assert!(n.body.chars().count() <= MAX_BODY_CHARS + 1);
        let n = build(2, "a\u{202E}pp", "x\ny", "<img src=x onerror=1>ok");
        assert_eq!(n.app, "app");
        assert_eq!(n.summary, "x y");
        assert_eq!(n.body, "ok");
    }

    #[test]
    fn rate_limiter_bounds_floods_and_recovers() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut r = RateLimiter::new(t0);
        let ok = (0..1000).filter(|_| r.allow(t0)).count();
        assert_eq!(ok, 20);
        // 1 s plus tard : 5 jetons de plus.
        let t1 = t0 + Duration::from_secs(1);
        assert_eq!((0..100).filter(|_| r.allow(t1)).count(), 5);
        // Longue pause : plafonné à la rafale.
        let t2 = t1 + Duration::from_secs(3600);
        assert_eq!((0..100).filter(|_| r.allow(t2)).count(), 20);
    }

    #[test]
    fn store_capped_and_replacing() {
        let mut s = NotifStore::default();
        for i in 0..100 {
            s.push(build(i, "a", "s", "b"));
        }
        assert_eq!(s.len(), MAX_STORED);
        assert_eq!(s.iter().next().map(|n| n.id), Some(99));
        s.push(build(80, "a", "remplacée", "b"));
        assert_eq!(s.len(), MAX_STORED);
        assert_eq!(
            s.iter().next().map(|n| n.summary.as_str()),
            Some("remplacée")
        );
        s.dismiss(80);
        assert_eq!(s.len(), MAX_STORED - 1);
        s.clear();
        assert_eq!(s.len(), 0);
    }
}
