//! Machine à états du minuteur (pure, sans horloge : le temps écoulé est injecté).

use std::time::Duration;

/// Temps depuis le démarrage de la machine, **suspension incluse**
/// (`CLOCK_BOOTTIME`). `Instant` (CLOCK_MONOTONIC) ne compte pas la veille :
/// un minuteur de 5 min suspendu 10 min ne se terminerait pas à la reprise.
pub fn boottime() -> Duration {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Duration::new(
        u64::try_from(ts.tv_sec).unwrap_or(0),
        u32::try_from(ts.tv_nsec).unwrap_or(0),
    )
}

/// Durées présélectionnées autorisées (minutes).
pub const PRESET_RANGE: std::ops::RangeInclusive<u32> = 1..=25;
/// Durée totale maximale (secondes) après des appels répétés à « +1 ».
pub const MAX_TOTAL_SECS: u64 = 3 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Idle,
    Running,
    Paused,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimerError {
    OutOfRange,
}

#[derive(Debug, Clone)]
pub struct Timer {
    status: Status,
    total: Duration,
    remaining: Duration,
}

impl Default for Timer {
    fn default() -> Self {
        Self::new()
    }
}

impl Timer {
    pub fn new() -> Self {
        Self {
            status: Status::Idle,
            total: Duration::ZERO,
            remaining: Duration::ZERO,
        }
    }

    pub fn status(&self) -> Status {
        self.status
    }

    #[cfg(test)]
    pub fn remaining(&self) -> Duration {
        self.remaining
    }

    /// Démarre un minuteur de `minutes` (1 à 25), remplaçant l'éventuel précédent.
    pub fn start_minutes(&mut self, minutes: u32) -> Result<(), TimerError> {
        if !PRESET_RANGE.contains(&minutes) {
            return Err(TimerError::OutOfRange);
        }
        self.total = Duration::from_secs(u64::from(minutes) * 60);
        self.remaining = self.total;
        self.status = Status::Running;
        Ok(())
    }

    /// Ajoute une minute (démarre un minuteur d'une minute si inactif/terminé).
    pub fn add_minute(&mut self) {
        match self.status {
            Status::Idle | Status::Finished => {
                self.total = Duration::from_secs(60);
                self.remaining = self.total;
                self.status = Status::Running;
            }
            Status::Running | Status::Paused => {
                let cap = Duration::from_secs(MAX_TOTAL_SECS);
                let add = Duration::from_secs(60);
                self.remaining = (self.remaining + add).min(cap);
                self.total = (self.total + add).min(cap).max(self.remaining);
            }
        }
    }

    /// Pause/reprise. Sans effet hors des états Running/Paused.
    pub fn toggle_pause(&mut self) {
        self.status = match self.status {
            Status::Running => Status::Paused,
            Status::Paused => Status::Running,
            s => s,
        };
    }

    /// Annule (ou acquitte la fin) et revient à l'état inactif.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Fait avancer le temps. Renvoie `true` exactement une fois, au passage à Finished.
    pub fn advance(&mut self, elapsed: Duration) -> bool {
        if self.status != Status::Running {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(elapsed);
        if self.remaining.is_zero() {
            self.status = Status::Finished;
            return true;
        }
        false
    }

    /// Fraction restante, entre 0.0 et 1.0.
    pub fn fraction_left(&self) -> f64 {
        if self.total.is_zero() {
            return 0.0;
        }
        (self.remaining.as_secs_f64() / self.total.as_secs_f64()).clamp(0.0, 1.0)
    }

    /// Affichage `mm:ss` (arrondi à la seconde supérieure).
    pub fn label(&self) -> String {
        let secs = self.remaining.as_millis().div_ceil(1000);
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn preset_bounds() {
        let mut t = Timer::new();
        assert_eq!(t.start_minutes(0), Err(TimerError::OutOfRange));
        assert_eq!(t.start_minutes(26), Err(TimerError::OutOfRange));
        assert_eq!(t.status(), Status::Idle);
        assert!(t.start_minutes(1).is_ok());
        assert!(t.start_minutes(25).is_ok());
        assert_eq!(t.label(), "25:00");
    }

    #[test]
    fn runs_and_finishes_once() {
        let mut t = Timer::new();
        t.start_minutes(1).unwrap();
        assert!(!t.advance(secs(59)));
        assert_eq!(t.label(), "00:01");
        assert!(t.advance(secs(5)));
        assert_eq!(t.status(), Status::Finished);
        assert!(!t.advance(secs(5)));
        assert_eq!(t.fraction_left(), 0.0);
        t.reset();
        assert_eq!(t.status(), Status::Idle);
    }

    #[test]
    fn pause_freezes_time() {
        let mut t = Timer::new();
        t.start_minutes(2).unwrap();
        t.advance(secs(30));
        t.toggle_pause();
        assert_eq!(t.status(), Status::Paused);
        assert!(!t.advance(secs(1000)));
        assert_eq!(t.label(), "01:30");
        t.toggle_pause();
        assert_eq!(t.status(), Status::Running);
        t.advance(secs(30));
        assert_eq!(t.label(), "01:00");
        assert!((t.fraction_left() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn pause_noop_when_idle_or_finished() {
        let mut t = Timer::new();
        t.toggle_pause();
        assert_eq!(t.status(), Status::Idle);
    }

    #[test]
    fn add_minute_behaviour() {
        let mut t = Timer::new();
        t.add_minute();
        assert_eq!(t.status(), Status::Running);
        assert_eq!(t.label(), "01:00");
        t.add_minute();
        assert_eq!(t.label(), "02:00");
        t.toggle_pause();
        t.add_minute();
        assert_eq!(t.status(), Status::Paused);
        assert_eq!(t.label(), "03:00");
        for _ in 0..500 {
            t.add_minute();
        }
        assert_eq!(t.remaining(), secs(MAX_TOTAL_SECS));
        assert!(t.fraction_left() <= 1.0);
    }

    #[test]
    fn add_minute_after_finish_restarts() {
        let mut t = Timer::new();
        t.start_minutes(1).unwrap();
        t.advance(secs(61));
        t.add_minute();
        assert_eq!(t.status(), Status::Running);
        assert_eq!(t.label(), "01:00");
    }

    #[test]
    fn boottime_is_monotonic_and_nonzero() {
        let a = boottime();
        let b = boottime();
        assert!(a > Duration::ZERO);
        assert!(b >= a);
    }

    #[test]
    fn boottime_covers_monotonic() {
        // BOOTTIME >= MONOTONIC (écart = temps passé en veille).
        let i = std::time::Instant::now();
        let b0 = boottime();
        std::thread::sleep(Duration::from_millis(20));
        let b1 = boottime();
        assert!(b1 - b0 >= i.elapsed().saturating_sub(Duration::from_millis(5)));
    }

    #[test]
    fn long_suspend_gap_finishes_once() {
        // Un saut d'horloge (veille) injecté d'un coup termine le minuteur.
        let mut t = Timer::new();
        t.start_minutes(5).unwrap();
        assert!(t.advance(secs(3600)));
        assert!(!t.advance(secs(3600)));
        assert_eq!(t.status(), Status::Finished);
    }

    #[test]
    fn label_rounds_up() {
        let mut t = Timer::new();
        t.start_minutes(1).unwrap();
        t.advance(Duration::from_millis(59_100));
        assert_eq!(t.label(), "00:01");
    }
}
