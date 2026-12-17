//! Réglages persistants (`$XDG_CONFIG_HOME/islet/config.json`, 0600), options
//! de ligne de commande / variables d'environnement pour la géométrie de la
//! capsule, et détection (lecture seule, sans processus) de l'épaisseur du
//! panneau Plasma du haut.

use crate::reminders::{Limits, Policy};
use crate::store::{self, LoadOutcome};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

pub const MIN_PANEL: u32 = 16;
pub const MAX_PANEL: u32 = 96;
pub const DEFAULT_PANEL: u32 = 32;
pub const MAX_OFFSET: u32 = 64;
/// Marge verticale entre la capsule et les bords du panneau.
pub const CAPSULE_MARGIN: u32 = 2;
pub const MIN_CAPSULE: u32 = 16;
/// Écart d'un panneau Plasma « flottant » avec le bord de l'écran.
pub const FLOATING_GAP: u32 = 8;
const FILE_NAME: &str = "config.json";
const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_RC_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Épaisseur du panneau du haut en pixels logiques ; 0 = automatique
    /// (détectée sous Plasma, sinon 32).
    pub panel_height: u32,
    /// Décalage supplémentaire depuis le haut de l'écran (panneau flottant).
    pub panel_offset: u32,
    /// Envoie aussi les rappels jaunes et rouges comme notifications de bureau.
    pub desktop_notify: bool,
    pub policy: Policy,
    pub limits: Limits,
    /// Ce que Claude peut faire depuis l'île (lecture seule par défaut).
    pub claude_mode: crate::claude_proc::Mode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            panel_height: 0,
            panel_offset: 0,
            desktop_notify: true,
            policy: Policy::default(),
            limits: Limits::default(),
            claude_mode: crate::claude_proc::Mode::default(),
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        if self.panel_height != 0 {
            self.panel_height = self.panel_height.clamp(MIN_PANEL, MAX_PANEL);
        }
        self.panel_offset = self.panel_offset.min(MAX_OFFSET);
        self.policy = self.policy.sanitized();
        self.limits = self.limits.sanitized();
        self
    }
}

#[derive(Serialize, Deserialize)]
struct Disk {
    version: u32,
    #[serde(default)]
    settings: Settings,
}

pub fn default_dir() -> Option<PathBuf> {
    store::config_dir()
}

/// Charge les réglages ; un fichier illisible est mis de côté (`.bak`).
pub fn load(dir: &Path) -> io::Result<(Settings, LoadOutcome)> {
    store::ensure_private_dir(dir)?;
    let path = dir.join(FILE_NAME);
    if std::fs::symlink_metadata(&path).is_err() {
        return Ok((Settings::default(), LoadOutcome::Fresh));
    }
    let parsed = store::read_limited(&path, MAX_FILE_BYTES)
        .ok()
        .and_then(|b| serde_json::from_slice::<Disk>(&b).ok())
        .filter(|d| d.version == 1);
    match parsed {
        Some(d) => Ok((d.settings.sanitized(), LoadOutcome::Loaded)),
        None => Ok((
            Settings::default(),
            LoadOutcome::Quarantined(store::quarantine(&path)?),
        )),
    }
}

pub fn save(dir: &Path, s: &Settings) -> io::Result<()> {
    store::ensure_private_dir(dir)?;
    let json = serde_json::to_vec_pretty(&Disk {
        version: 1,
        settings: s.clone().sanitized(),
    })
    .map_err(io::Error::other)?;
    store::write_atomic(dir, FILE_NAME, &json)
}

// ------------------------------------------------------- ligne de commande

/// Valeurs imposées par la ligne de commande ou l'environnement (prioritaires
/// sur le fichier de réglages, jamais écrites dedans).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Overrides {
    pub panel_height: Option<u32>,
    pub panel_offset: Option<u32>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub overrides: Overrides,
    pub help: bool,
    pub version: bool,
    /// Arguments non reconnus, transmis à GTK/GApplication (argv[0] inclus).
    pub rest: Vec<String>,
}

pub const HELP: &str = "Islet : Dynamic Island pour Linux (Wayland)\n\
\n\
Options :\n\
  --panel-height <px|auto>  épaisseur du panneau du haut (16-96, défaut : détectée, sinon 32)\n\
  --panel-offset <px>       décalage depuis le haut de l'écran (0-64, panneau flottant)\n\
  --version                 affiche la version\n\
  -h, --help                affiche cette aide\n\
\n\
Variables : ISLET_PANEL_HEIGHT, ISLET_PANEL_OFFSET (même sens ; la ligne de\n\
commande l'emporte). Réglages persistants : page Réglages de l'île.\n";

/// `auto`/`0` -> 0 ; sinon un entier dans `min..=max`.
pub fn parse_dim(s: &str, min: u32, max: u32) -> Result<u32, String> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("auto") {
        return Ok(0);
    }
    if t.is_empty() || t.len() > 4 || !t.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "valeur invalide : « {} »",
            t.chars().take(12).collect::<String>()
        ));
    }
    let n: u32 = t.parse().map_err(|_| "valeur invalide".to_string())?;
    if n == 0 || (min..=max).contains(&n) {
        Ok(n)
    } else {
        Err(format!("hors limites ({min}-{max}) : {n}"))
    }
}

fn parse_panel_height(s: &str) -> Result<u32, String> {
    parse_dim(s, MIN_PANEL, MAX_PANEL)
}

fn parse_panel_offset(s: &str) -> Result<u32, String> {
    parse_dim(s, 0, MAX_OFFSET)
}

pub fn parse_cli(args: Vec<String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut it = args.into_iter();
    if let Some(first) = it.next() {
        cli.rest.push(first);
    }
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        match flag.as_str() {
            "-h" | "--help" => cli.help = true,
            "--version" => cli.version = true,
            "--panel-height" | "--panel-offset" => {
                let v = match inline {
                    Some(v) => v,
                    None => it
                        .next()
                        .ok_or_else(|| format!("{flag} demande une valeur"))?,
                };
                if flag == "--panel-height" {
                    cli.overrides.panel_height =
                        Some(parse_panel_height(&v).map_err(|e| format!("{flag} : {e}"))?);
                } else {
                    cli.overrides.panel_offset =
                        Some(parse_panel_offset(&v).map_err(|e| format!("{flag} : {e}"))?);
                }
            }
            _ => cli.rest.push(a),
        }
    }
    Ok(cli)
}

/// Variables d'environnement (valeurs invalides ignorées avec un avertissement).
pub fn overrides_from_env() -> Overrides {
    let get = |name: &str, f: fn(&str) -> Result<u32, String>| {
        let v = std::env::var(name).ok()?;
        match f(&v) {
            Ok(n) => Some(n),
            Err(e) => {
                eprintln!("islet : {name} ignorée ({e})");
                None
            }
        }
    };
    Overrides {
        panel_height: get("ISLET_PANEL_HEIGHT", parse_panel_height),
        panel_offset: get("ISLET_PANEL_OFFSET", parse_panel_offset),
    }
}

impl Overrides {
    /// `self` (ligne de commande) l'emporte sur `other` (environnement).
    pub fn or(self, other: Overrides) -> Overrides {
        Overrides {
            panel_height: self.panel_height.or(other.panel_height),
            panel_offset: self.panel_offset.or(other.panel_offset),
        }
    }
}

// --------------------------------------------------------------- géométrie

/// Panneau du haut détecté.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanelInfo {
    pub thickness: u32,
    pub floating: bool,
}

/// Dimensions effectives : panneau (épaisseur), décalage, capsule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub panel: u32,
    pub offset: u32,
    pub auto: bool,
}

impl Geometry {
    /// Hauteur de la capsule fermée : panneau moins deux marges.
    pub fn capsule_h(&self) -> u32 {
        self.panel
            .saturating_sub(2 * CAPSULE_MARGIN)
            .clamp(MIN_CAPSULE, MAX_PANEL)
    }

    /// Distance entre le haut de la surface layer-shell (= haut de l'écran
    /// moins la marge de couche) et le haut de la capsule.
    pub fn inset(&self) -> u32 {
        self.offset + self.panel.saturating_sub(self.capsule_h()) / 2
    }

    /// Bas du panneau (la carte ouverte se déploie dessous).
    pub fn panel_bottom(&self) -> u32 {
        self.offset + self.panel
    }
}

/// Priorité : ligne de commande > environnement > réglages > détection > 32.
pub fn resolve(s: &Settings, ov: Overrides, detected: Option<PanelInfo>) -> Geometry {
    let height = ov.panel_height.unwrap_or(s.panel_height);
    let off = ov.panel_offset.unwrap_or(s.panel_offset);
    if height != 0 {
        return Geometry {
            panel: height.clamp(MIN_PANEL, MAX_PANEL),
            offset: off.min(MAX_OFFSET),
            auto: false,
        };
    }
    match detected {
        Some(p) => Geometry {
            panel: p.thickness.clamp(MIN_PANEL, MAX_PANEL),
            offset: (off + if p.floating { FLOATING_GAP } else { 0 }).min(MAX_OFFSET),
            auto: true,
        },
        None => Geometry {
            panel: DEFAULT_PANEL,
            offset: off.min(MAX_OFFSET),
            auto: true,
        },
    }
}

// ------------------------------------------------- détection du panneau KDE

/// Longueur maximale d'une ligne retenue (les autres sont ignorées) et nombre
/// maximal de lignes lues : un fichier hostile ne doit ni gonfler la mémoire
/// ni rendre la détection quadratique.
const MAX_INI_LINE: usize = 256;
const MAX_INI_LINES: usize = 50_000;
const MAX_INI_ENTRIES: usize = 20_000;
const MAX_TOP_PANELS: usize = 16;

/// Lecture d'un INI KDE : `[A][B]` en-tête, `clé=valeur`. Retourne les
/// paires `(section, clé, valeur)` utiles (`location`, `plugin`,
/// `thickness`, `floating`) uniquement.
fn ini_entries(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut section = String::new();
    for line in text.lines().take(MAX_INI_LINES) {
        let line = line.trim();
        if line.len() > MAX_INI_LINE {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line.to_string();
        } else if let Some((k, v)) = line.split_once('=')
            && !line.starts_with('#')
        {
            let k = k.trim();
            if matches!(k, "location" | "plugin" | "thickness" | "floating") {
                out.push((section.clone(), k.to_string(), v.trim().to_string()));
                if out.len() >= MAX_INI_ENTRIES {
                    break;
                }
            }
        }
    }
    out
}

/// Panneau Plasma situé en haut (`location=3`) : épaisseur dans
/// `plasmashellrc` (`Horizontal<largeur>` si présent, sinon `Defaults`).
pub fn parse_top_panel(appletsrc: &str, shellrc: &str, screen_w: Option<u32>) -> Option<PanelInfo> {
    let applets = ini_entries(appletsrc);
    let mut top_ids: Vec<u32> = Vec::new();
    for (sec, k, v) in &applets {
        // Uniquement `[Containments][N]` (pas ses sous-sections).
        let Some(rest) = sec.strip_prefix("[Containments][") else {
            continue;
        };
        let Some(id) = rest.strip_suffix(']') else {
            continue;
        };
        if k == "location"
            && v == "3"
            && let Ok(id) = id.parse::<u32>()
            && applets
                .iter()
                .any(|(s2, k2, v2)| s2 == sec && k2 == "plugin" && v2 == "org.kde.panel")
        {
            top_ids.push(id);
            if top_ids.len() >= MAX_TOP_PANELS {
                break;
            }
        }
    }
    let shell = ini_entries(shellrc);
    for id in top_ids {
        let base = format!("[PlasmaViews][Panel {id}]");
        let find = |section: String| {
            shell
                .iter()
                .find(|(s, k, _)| *s == section && k == "thickness")
                .and_then(|(_, _, v)| v.parse::<u32>().ok())
        };
        let thickness = screen_w
            .and_then(|w| find(format!("{base}[Horizontal{w}]")))
            .or_else(|| find(format!("{base}[Defaults]")));
        if let Some(t) = thickness.filter(|t| (MIN_PANEL..=MAX_PANEL).contains(t)) {
            let floating = shell
                .iter()
                .any(|(s, k, v)| *s == base && k == "floating" && v == "1");
            return Some(PanelInfo {
                thickness: t,
                floating,
            });
        }
    }
    None
}

/// Lit les deux fichiers Plasma (lecture seule, tailles bornées). Aucun
/// processus externe : `kreadconfig6` ne ferait que relire ces fichiers.
pub fn detect_panel(screen_w: Option<u32>) -> Option<PanelInfo> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".config"))
        })?;
    let read = |name: &str| {
        store::read_limited(&base.join(name), MAX_RC_BYTES)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    parse_top_panel(
        &read("plasma-org.kde.plasma.desktop-appletsrc")?,
        &read("plasmashellrc")?,
        screen_w,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const APPLETS: &str = "\
[Containments][1]
location=0
plugin=org.kde.plasma.folder

[Containments][51]
formfactor=2
location=3
plugin=org.kde.panel

[Containments][51][Applets][52]
location=0
plugin=org.kde.plasma.kickoff

[Containments][71]
location=4
plugin=org.kde.panel
";
    const SHELL: &str = "\
[PlasmaViews][Panel 51]
floating=0

[PlasmaViews][Panel 51][Defaults]
thickness=26

[PlasmaViews][Panel 71]
floating=1

[PlasmaViews][Panel 71][Defaults]
thickness=44
";

    #[test]
    fn detects_top_panel_and_ignores_bottom() {
        let p = parse_top_panel(APPLETS, SHELL, Some(1920)).unwrap();
        assert_eq!(
            p,
            PanelInfo {
                thickness: 26,
                floating: false
            }
        );
    }

    #[test]
    fn per_resolution_section_wins_and_floating_is_read() {
        let shell = "[PlasmaViews][Panel 51]\nfloating=1\n[PlasmaViews][Panel 51][Defaults]\nthickness=26\n[PlasmaViews][Panel 51][Horizontal1920]\nthickness=40\n";
        assert_eq!(
            parse_top_panel(APPLETS, shell, Some(1920)).unwrap(),
            PanelInfo {
                thickness: 40,
                floating: true
            }
        );
        assert_eq!(
            parse_top_panel(APPLETS, shell, Some(1366))
                .unwrap()
                .thickness,
            26
        );
        assert_eq!(parse_top_panel(APPLETS, shell, None).unwrap().thickness, 26);
    }

    #[test]
    fn no_top_panel_or_bad_values_give_none() {
        let bottom_only = "[Containments][71]\nlocation=4\nplugin=org.kde.panel\n";
        assert_eq!(parse_top_panel(bottom_only, SHELL, None), None);
        assert_eq!(parse_top_panel("", "", None), None);
        let weird = "[PlasmaViews][Panel 51][Defaults]\nthickness=999999\n";
        assert_eq!(parse_top_panel(APPLETS, weird, None), None);
        let weird = "[PlasmaViews][Panel 51][Defaults]\nthickness=abc\n";
        assert_eq!(parse_top_panel(APPLETS, weird, None), None);
        // location=3 sans plugin panneau (ex. widget) : ignoré
        let nopanel = "[Containments][51]\nlocation=3\nplugin=org.kde.plasma.folder\n";
        assert_eq!(parse_top_panel(nopanel, SHELL, None), None);
    }

    #[test]
    fn huge_ini_is_bounded_in_time_and_memory() {
        // en-tête de 1 Mio + 50 000 lignes `location=3` : ni OOM ni quadratique
        let mut a = format!("[{}]\n", "x".repeat(1 << 20));
        for i in 0..40_000 {
            a.push_str(&format!(
                "[Containments][{i}]\nlocation=3\nplugin=org.kde.panel\n"
            ));
        }
        let t = std::time::Instant::now();
        let _ = parse_top_panel(&a, &a, Some(1920));
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
        assert!(ini_entries(&a).len() <= MAX_INI_ENTRIES);
    }

    #[test]
    fn hostile_ini_is_harmless() {
        let junk =
            "[[[[\n====\n[Containments][51]\nlocation=3\n\u{0}\u{202e}plugin=org.kde.panel\n"
                .repeat(2000);
        assert_eq!(parse_top_panel(&junk, &junk, None), None);
    }

    #[test]
    fn cli_parsing() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let c = parse_cli(a(&[
            "islet",
            "--panel-height",
            "28",
            "--panel-offset=6",
            "--gapplication-service",
        ]))
        .unwrap();
        assert_eq!(
            c.overrides,
            Overrides {
                panel_height: Some(28),
                panel_offset: Some(6)
            }
        );
        assert_eq!(c.rest, a(&["islet", "--gapplication-service"]));
        assert_eq!(
            parse_cli(a(&["islet", "--panel-height=auto"]))
                .unwrap()
                .overrides
                .panel_height,
            Some(0)
        );
        assert!(parse_cli(a(&["islet", "--help"])).unwrap().help);
        assert!(parse_cli(a(&["islet", "-h"])).unwrap().help);
        assert!(parse_cli(a(&["islet", "--version"])).unwrap().version);
        for bad in [
            &["islet", "--panel-height"][..],
            &["islet", "--panel-height", "5"],
            &["islet", "--panel-height", "9999"],
            &["islet", "--panel-height", "-3"],
            &["islet", "--panel-height", "x"],
            &["islet", "--panel-offset", "65"],
        ] {
            assert!(parse_cli(a(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn dim_parsing() {
        assert_eq!(parse_dim("auto", 16, 96), Ok(0));
        assert_eq!(parse_dim("AUTO", 16, 96), Ok(0));
        assert_eq!(parse_dim(" 32 ", 16, 96), Ok(32));
        assert_eq!(parse_dim("0", 16, 96), Ok(0));
        assert!(parse_dim("15", 16, 96).is_err());
        assert!(parse_dim("97", 16, 96).is_err());
        assert!(parse_dim("", 16, 96).is_err());
        assert!(parse_dim("1e2", 16, 96).is_err());
        assert!(parse_dim("+30", 16, 96).is_err());
    }

    #[test]
    fn precedence_and_geometry() {
        let mut s = Settings::default();
        let det = Some(PanelInfo {
            thickness: 26,
            floating: false,
        });
        // auto + détecté
        let g = resolve(&s, Overrides::default(), det);
        assert_eq!((g.panel, g.offset, g.auto), (26, 0, true));
        assert_eq!(g.capsule_h(), 22);
        assert_eq!(g.inset(), 2);
        assert_eq!(g.panel_bottom(), 26);
        // auto sans détection : défaut 32 -> capsule 28
        let g = resolve(&s, Overrides::default(), None);
        assert_eq!((g.panel, g.capsule_h(), g.inset()), (32, 28, 2));
        // réglage > détection
        s.panel_height = 40;
        assert_eq!(resolve(&s, Overrides::default(), det).panel, 40);
        // ligne de commande > réglage ; 0 = auto
        let ov = Overrides {
            panel_height: Some(30),
            panel_offset: Some(5),
        };
        let g = resolve(&s, ov, det);
        assert_eq!((g.panel, g.offset, g.auto), (30, 5, false));
        let ov = Overrides {
            panel_height: Some(0),
            panel_offset: None,
        };
        assert_eq!(resolve(&s, ov, det).panel, 26);
        // panneau flottant : écart ajouté en mode auto seulement
        s.panel_height = 0;
        let fl = Some(PanelInfo {
            thickness: 44,
            floating: true,
        });
        let g = resolve(&s, Overrides::default(), fl);
        assert_eq!(
            (g.panel, g.offset, g.capsule_h(), g.inset()),
            (44, 8, 40, 10)
        );
        // CLI l'emporte sur l'environnement
        let cli = Overrides {
            panel_height: Some(24),
            panel_offset: None,
        };
        let env = Overrides {
            panel_height: Some(50),
            panel_offset: Some(3),
        };
        assert_eq!(
            cli.or(env),
            Overrides {
                panel_height: Some(24),
                panel_offset: Some(3)
            }
        );
    }

    #[test]
    fn capsule_has_floor() {
        let g = Geometry {
            panel: 16,
            offset: 0,
            auto: false,
        };
        assert_eq!(g.capsule_h(), MIN_CAPSULE);
    }

    #[test]
    fn settings_roundtrip_perms_and_sanitising() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("c/islet");
        let (s, o) = load(&dir).unwrap();
        assert_eq!((s.clone(), o), (Settings::default(), LoadOutcome::Fresh));
        let mut s = s;
        s.panel_height = 30;
        s.limits = Limits {
            per_day: 3,
            per_week: 7,
        };
        s.policy.red = vec![60, 5];
        s.desktop_notify = false;
        save(&dir, &s).unwrap();
        let md = std::fs::metadata(dir.join("config.json")).unwrap();
        assert_eq!(md.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let (s2, o) = load(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Loaded);
        assert_eq!(s2, s);
    }

    #[test]
    fn hostile_config_is_clamped_or_quarantined() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("islet");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("config.json"),
            r#"{"version":1,"settings":{"panel_height":99999,"panel_offset":99999,
              "limits":{"per_day":4000000000,"per_week":1},
              "policy":{"red":[1,2,3,4,5,6,7,8,99999999],"green":[]}}}"#,
        )
        .unwrap();
        let (s, o) = load(&dir).unwrap();
        assert_eq!(o, LoadOutcome::Loaded);
        assert_eq!(s.panel_height, MAX_PANEL);
        assert_eq!(s.panel_offset, MAX_OFFSET);
        assert_eq!(s.limits.per_day, crate::reminders::MAX_PER_DAY);
        assert_eq!(s.policy.red.len(), crate::agenda::MAX_LEADS);
        assert!(s.policy.green.is_empty());
        assert_eq!(s.policy.yellow, Policy::default().yellow);
        for bad in [
            &b"{"[..],
            br#"{"version":3}"#,
            br#"{"version":1,"settings":{"panel_height":"x"}}"#,
        ] {
            std::fs::write(dir.join("config.json"), bad).unwrap();
            let (s, o) = load(&dir).unwrap();
            assert!(matches!(o, LoadOutcome::Quarantined(_)));
            assert_eq!(s, Settings::default());
        }
        // trop gros
        std::fs::write(dir.join("config.json"), vec![b' '; 70_000]).unwrap();
        assert!(matches!(load(&dir).unwrap().1, LoadOutcome::Quarantined(_)));
    }
}
