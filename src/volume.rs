//! Volume via `wpctl` (PipeWire/WirePlumber). Arguments fixes, jamais de shell.

/// Cible fixe passée à `wpctl`.
pub const SINK: &str = "@DEFAULT_AUDIO_SINK@";
pub const MAX_PERCENT: u8 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeState {
    pub percent: u8,
    pub muted: bool,
}

/// Analyse la sortie de `wpctl get-volume`, ex. `Volume: 0.45 [MUTED]`.
pub fn parse_wpctl(output: &str) -> Option<VolumeState> {
    let line = output.lines().next()?.trim();
    let rest = line.strip_prefix("Volume:")?.trim();
    let mut parts = rest.split_whitespace();
    let value: f64 = parts.next()?.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let muted = match parts.next() {
        None => false,
        Some("[MUTED]") => true,
        Some(_) => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    let pct = (value * 100.0).round().min(f64::from(u8::MAX));
    // `pct` est dans [0, 255] : la conversion est sans perte.
    Some(VolumeState {
        percent: pct as u8,
        muted,
    })
}

/// Arguments de `wpctl set-volume` pour un pourcentage (borné à 0..=100).
pub fn set_volume_args(percent: u8) -> [String; 3] {
    [
        "set-volume".to_string(),
        SINK.to_string(),
        format!("{}%", percent.min(MAX_PERCENT)),
    ]
}

/// Arguments de `wpctl set-mute` (bascule).
pub fn toggle_mute_args() -> [String; 3] {
    [
        "set-mute".to_string(),
        SINK.to_string(),
        "toggle".to_string(),
    ]
}

pub fn get_volume_args() -> [&'static str; 2] {
    ["get-volume", SINK]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_normal_and_muted() {
        assert_eq!(
            parse_wpctl("Volume: 0.45\n"),
            Some(VolumeState {
                percent: 45,
                muted: false
            })
        );
        assert_eq!(
            parse_wpctl("Volume: 1.00 [MUTED]"),
            Some(VolumeState {
                percent: 100,
                muted: true
            })
        );
        assert_eq!(parse_wpctl("Volume: 0.00").map(|v| v.percent), Some(0));
        assert_eq!(parse_wpctl("Volume: 1.50").map(|v| v.percent), Some(150));
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "",
            "Volume:",
            "Volume: abc",
            "Volume: -1",
            "Volume: NaN",
            "Volume: inf",
            "Volume: 0.5 [FOO]",
            "Volume: 0.5 [MUTED] extra",
            "Vol: 0.5",
            "Volume: 1e999",
        ] {
            assert_eq!(parse_wpctl(bad), None, "{bad}");
        }
    }

    #[test]
    fn huge_values_saturate() {
        assert_eq!(parse_wpctl("Volume: 99999").map(|v| v.percent), Some(255));
    }

    #[test]
    fn args_are_fixed_and_clamped() {
        assert_eq!(set_volume_args(42), ["set-volume", SINK, "42%"]);
        assert_eq!(set_volume_args(250)[2], "100%");
        assert_eq!(toggle_mute_args()[2], "toggle");
    }
}
