//! Batterie via UPower (valeurs brutes validées).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeState {
    Charging,
    Discharging,
    Empty,
    Full,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub state: ChargeState,
}

impl ChargeState {
    /// Codes de `org.freedesktop.UPower.Device.State`.
    pub fn from_upower(code: u32) -> Self {
        match code {
            1 | 5 => Self::Charging,
            2 | 6 => Self::Discharging,
            3 => Self::Empty,
            4 => Self::Full,
            _ => Self::Unknown,
        }
    }
}

impl Battery {
    pub fn from_raw(percentage: f64, state: u32) -> Option<Self> {
        if !percentage.is_finite() || !(0.0..=100.0).contains(&percentage) {
            return None;
        }
        Some(Self {
            // percentage est dans [0, 100] : conversion sans perte.
            percent: percentage.round() as u8,
            state: ChargeState::from_upower(state),
        })
    }

    pub fn is_plugged(&self) -> bool {
        matches!(self.state, ChargeState::Charging | ChargeState::Full)
    }

    pub fn is_low(&self) -> bool {
        self.state == ChargeState::Discharging && self.percent <= 20
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_codes() {
        assert_eq!(ChargeState::from_upower(1), ChargeState::Charging);
        assert_eq!(ChargeState::from_upower(2), ChargeState::Discharging);
        assert_eq!(ChargeState::from_upower(4), ChargeState::Full);
        assert_eq!(ChargeState::from_upower(0), ChargeState::Unknown);
        assert_eq!(ChargeState::from_upower(999), ChargeState::Unknown);
    }

    #[test]
    fn raw_validation() {
        let b = Battery::from_raw(57.6, 1).unwrap();
        assert_eq!(b.percent, 58);
        assert!(b.is_plugged());
        assert!(Battery::from_raw(f64::NAN, 1).is_none());
        assert!(Battery::from_raw(-1.0, 1).is_none());
        assert!(Battery::from_raw(101.0, 1).is_none());
        assert!(Battery::from_raw(15.0, 2).unwrap().is_low());
        assert!(!Battery::from_raw(15.0, 1).unwrap().is_low());
    }
}
