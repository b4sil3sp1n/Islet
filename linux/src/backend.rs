//! Thread d'arrière-plan : MPRIS, UPower, volume (`wpctl`), serveur de
//! notifications et chargement des pochettes. Parle à l'UI par canaux.

use crate::battery::Battery;
use crate::notifications::{self, Notif};
use crate::sanitize::{ArtSource, MAX_TITLE_CHARS, clean_text, parse_art_url};
use crate::volume::{self, VolumeState};
use async_channel::Sender;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command as Proc, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::blocking::Connection;
use zbus::fdo::RequestNameFlags;
use zbus::zvariant::{OwnedValue, Value};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const MAX_PLAYERS: usize = 16;
const CALL_TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaInfo {
    pub bus_name: String,
    pub title: String,
    pub artist: String,
    pub art_url: Option<String>,
    pub playing: bool,
    /// Position de lecture (secondes), si le lecteur l'expose.
    pub position_secs: Option<u32>,
    /// Durée du morceau (secondes), si connue.
    pub length_secs: Option<u32>,
}

#[derive(Debug)]
pub enum Event {
    Media(Option<MediaInfo>),
    Volume(VolumeState),
    Battery(Option<Battery>),
    Notification(Notif),
    NotificationClosed(u32),
    NotificationServer(bool),
    Art { key: String, bytes: Vec<u8> },
}

#[derive(Debug)]
pub enum Command {
    PlayPause,
    Next,
    Previous,
    SetVolume(u8),
    ToggleMute,
    /// Interne : réveil par le thread `pactl subscribe`.
    Wake,
    DesktopNotify {
        summary: String,
        body: String,
        /// Icône du thème (nom fixe choisi par Islet, jamais une donnée externe).
        icon: &'static str,
        /// Urgence freedesktop : 0 basse, 1 normale, 2 critique.
        urgency: u8,
        /// Durée d'affichage en ms (0 = jusqu'à fermeture, -1 = défaut du serveur).
        timeout_ms: i32,
    },
}

pub struct Handle {
    pub commands: mpsc::Sender<Command>,
    pub art: mpsc::Sender<(String, ArtSource)>,
    pactl: ChildGuard,
}

/// Processus fils partagé, tué et collecté (kill + wait) à la demande, à la
/// fin de la lecture, ou à la destruction du dernier propriétaire.
#[derive(Clone, Default)]
pub struct ChildGuard(Arc<Mutex<Option<std::process::Child>>>, Arc<AtomicBool>);

impl ChildGuard {
    pub fn set(&self, child: std::process::Child) {
        if let Ok(mut g) = self.0.lock() {
            *g = Some(child);
        }
    }

    /// Comme [`set`](Self::set) pour un fils lancé comme chef de son propre
    /// groupe de processus (`process_group(0)`) : [`kill`](Self::kill) tue
    /// alors tout le groupe (les processus lancés par le fils aussi).
    pub fn set_group_leader(&self, child: std::process::Child) {
        self.1.store(true, Ordering::SeqCst);
        self.set(child);
    }

    /// Attend la fin du fils au plus `grace` (sans retenir le verrou : `kill`
    /// reste possible), puis le tue. Retourne son code de sortie s'il s'est
    /// terminé de lui-même.
    pub fn reap(&self, grace: Duration) -> Option<std::process::ExitStatus> {
        let start = Instant::now();
        loop {
            let polled = {
                let mut g = self.0.lock().ok()?;
                g.as_mut()?.try_wait()
            };
            match polled {
                Ok(Some(st)) => {
                    let _ = self.0.lock().ok().and_then(|mut g| g.take());
                    return Some(st);
                }
                Ok(None) if start.elapsed() < grace => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    self.kill();
                    return None;
                }
            }
        }
    }

    /// Tue puis attend le fils (idempotent).
    pub fn kill(&self) {
        let child = self.0.lock().ok().and_then(|mut g| g.take());
        if let Some(mut c) = child {
            if self.1.load(Ordering::SeqCst) {
                // Le fils n'est pas encore collecté : son pid (donc l'id du
                // groupe) ne peut pas avoir été réutilisé.
                let _ = rustix::process::kill_process_group(
                    rustix::process::Pid::from_child(&c),
                    rustix::process::Signal::KILL,
                );
            }
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.pactl.kill();
    }
}

impl Handle {
    /// À appeler à l'arrêt de l'application : le process se termine sans
    /// détruire les threads proprement, il faut donc tuer `pactl` ici.
    pub fn pactl_guard(&self) -> ChildGuard {
        self.pactl.clone()
    }

    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }
}

/// Répertoires système fiables où chercher `wpctl` (jamais `$PATH`, qui peut
/// contenir des dossiers inscriptibles par l'utilisateur ou un autre programme).
const WPCTL_DIRS: [&str; 5] = [
    "/usr/bin",
    "/usr/local/bin",
    "/bin",
    "/run/current-system/sw/bin", // NixOS
    "/var/lib/flatpak/exports/bin",
];

/// Chemin absolu de `wpctl` (résolu une fois), ou `None` s'il est absent.
fn wpctl_path() -> Option<&'static std::path::Path> {
    static P: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        WPCTL_DIRS
            .iter()
            .map(|d| std::path::Path::new(d).join("wpctl"))
            .find(|p| p.is_file())
    })
    .as_deref()
}

/// Exécute `wpctl` (chemin absolu, argv fixe, pas de shell) avec un délai maximal.
fn run_wpctl<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Option<String> {
    let mut child = Proc::new(wpctl_path()?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) if st.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if start.elapsed() > CALL_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
        }
    }
    let mut out = String::new();
    child
        .stdout
        .take()?
        .take(512)
        .read_to_string(&mut out)
        .ok()?;
    Some(out)
}

fn poll_volume() -> Option<VolumeState> {
    volume::parse_wpctl(&run_wpctl(&volume::get_volume_args())?)
}

fn get_all(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
) -> Option<HashMap<String, OwnedValue>> {
    let msg = conn
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(iface,),
        )
        .ok()?;
    msg.body().deserialize().ok()
}

fn str_of(v: &OwnedValue) -> Option<String> {
    <&str>::try_from(&**v).ok().map(str::to_owned)
}

fn read_player(conn: &Connection, bus_name: &str) -> Option<MediaInfo> {
    let props = get_all(conn, bus_name, MPRIS_PATH, PLAYER_IFACE)?;
    let playing = props
        .get("PlaybackStatus")
        .and_then(str_of)
        .is_some_and(|s| s == "Playing");
    let md: HashMap<String, OwnedValue> = props
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| v.try_into().ok())
        .unwrap_or_default();
    let title = md
        .get("xesam:title")
        .and_then(str_of)
        .map(|s| clean_text(&s, MAX_TITLE_CHARS))
        .unwrap_or_default();
    let artist = md
        .get("xesam:artist")
        .and_then(|v| Value::try_clone(v).ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .map(|a| {
            clean_text(
                &a.into_iter().take(3).collect::<Vec<_>>().join(", "),
                MAX_TITLE_CHARS,
            )
        })
        .unwrap_or_default();
    // L'URL est validée ici ; l'UI ne reçoit que des URLs déjà acceptables.
    let art_url = md
        .get("mpris:artUrl")
        .and_then(str_of)
        .filter(|u| parse_art_url(u).is_some());
    let length_secs = md.get("mpris:length").and_then(micros_to_secs);
    let position_secs = props.get("Position").and_then(micros_to_secs);
    Some(MediaInfo {
        bus_name: bus_name.to_string(),
        title,
        artist,
        art_url,
        playing,
        position_secs,
        length_secs,
    })
}

/// Microsecondes MPRIS (`i64` ou `u64` selon le lecteur) vers secondes,
/// bornées à 24 h ; les valeurs négatives ou absurdes sont ignorées.
fn micros_to_secs(v: &OwnedValue) -> Option<u32> {
    let us = i64::try_from(&**v)
        .ok()
        .or_else(|| u64::try_from(&**v).ok().and_then(|u| i64::try_from(u).ok()))?;
    if !(0..=86_400_000_000).contains(&us) {
        return None;
    }
    u32::try_from(us / 1_000_000).ok()
}

/// Budget total d'un cycle de sondage MPRIS : au-delà, on n'interroge plus
/// d'autres lecteurs (un lecteur bloqué coûte au plus `CALL_TIMEOUT`, donc un
/// cycle dure au plus `POLL_BUDGET + CALL_TIMEOUT`, au lieu de 16 × 2 s).
const POLL_BUDGET: Duration = Duration::from_millis(1000);

/// Choisit le lecteur à afficher : le premier en lecture, sinon le premier
/// avec un titre. S'arrête dès que `budget` est épuisé selon `clock`.
fn pick_player<'a>(
    names: impl Iterator<Item = &'a str>,
    mut read: impl FnMut(&str) -> Option<MediaInfo>,
    clock: impl Fn() -> Instant,
    budget: Duration,
) -> Option<MediaInfo> {
    let start = clock();
    let mut best: Option<MediaInfo> = None;
    for n in names.take(MAX_PLAYERS) {
        if clock().saturating_duration_since(start) >= budget {
            break;
        }
        if let Some(info) = read(n) {
            if info.playing {
                return Some(info);
            }
            if best.is_none() && !info.title.is_empty() {
                best = Some(info);
            }
        }
    }
    best
}

fn poll_media(conn: &Connection) -> Option<MediaInfo> {
    let dbus = zbus::blocking::fdo::DBusProxy::new(conn).ok()?;
    let names = dbus.list_names().ok()?;
    pick_player(
        names
            .iter()
            .map(|n| n.as_str())
            .filter(|n| n.starts_with(MPRIS_PREFIX)),
        |n| read_player(conn, n),
        Instant::now,
        POLL_BUDGET,
    )
}

fn poll_battery(conn: &Connection) -> Option<Battery> {
    let props = get_all(
        conn,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
    )?;
    let present = props
        .get("IsPresent")
        .and_then(|v| bool::try_from(&**v).ok())
        .unwrap_or(false);
    if !present {
        return None;
    }
    let pct = props
        .get("Percentage")
        .and_then(|v| f64::try_from(&**v).ok())?;
    let state = props.get("State").and_then(|v| u32::try_from(&**v).ok())?;
    Battery::from_raw(pct, state)
}

fn player_call(conn: &Connection, bus_name: &str, method: &str) {
    if !bus_name.starts_with(MPRIS_PREFIX) {
        return;
    }
    let _ = conn.call_method(Some(bus_name), MPRIS_PATH, Some(PLAYER_IFACE), method, &());
}

fn desktop_notify(
    conn: &Connection,
    summary: &str,
    body: &str,
    icon: &str,
    urgency: u8,
    timeout_ms: i32,
) {
    let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
    hints.insert("urgency", Value::U8(urgency));
    let actions: Vec<&str> = Vec::new();
    let _ = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Islet", 0u32, icon, summary, body, actions, hints, timeout_ms,
        ),
    );
}

/// Serveur `org.freedesktop.Notifications` minimal : texte seul, pas d'actions,
/// pas d'icônes ni d'images, pas de sons.
struct NotificationServer {
    tx: Sender<Event>,
    next_id: AtomicU32,
    limiter: std::sync::Mutex<notifications::RateLimiter>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationServer {
    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".to_string()]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            // Jamais 0 (réservé par la spec).
            let n = self.next_id.fetch_add(1, Ordering::Relaxed);
            if n == 0 {
                self.next_id.fetch_add(1, Ordering::Relaxed)
            } else {
                n
            }
        };
        let allowed = self
            .limiter
            .lock()
            .map(|mut l| l.allow(Instant::now()))
            .unwrap_or(false);
        if !allowed {
            return id;
        }
        let notif = notifications::build(id, &app_name, &summary, &body);
        // Canal borné : en cas de saturation, la notification est abandonnée.
        let _ = self.tx.try_send(Event::Notification(notif));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.tx.try_send(Event::NotificationClosed(id));
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "Islet".to_string(),
            "islet-linux".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
            "1.2".to_string(),
        )
    }
}

fn start_notification_server(conn: &Connection, tx: &Sender<Event>) -> bool {
    let srv = NotificationServer {
        tx: tx.clone(),
        next_id: AtomicU32::new(1),
        limiter: std::sync::Mutex::new(notifications::RateLimiter::new(Instant::now())),
    };
    if conn
        .object_server()
        .at("/org/freedesktop/Notifications", srv)
        .is_err()
    {
        return false;
    }
    // DoNotQueue + pas de remplacement : on ne vole jamais le nom d'un démon existant.
    matches!(
        conn.request_name_with_flags(
            "org.freedesktop.Notifications",
            RequestNameFlags::DoNotQueue.into()
        ),
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
    )
}

fn run(tx: &Sender<Event>, rx: &mpsc::Receiver<Command>, watcher: Option<VolumeWatcher>) {
    let conn = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.method_timeout(CALL_TIMEOUT).build())
        .ok();
    if let Some(c) = &conn {
        let ok = start_notification_server(c, tx);
        let _ = tx.try_send(Event::NotificationServer(ok));
    }
    let mut last_media: Option<Option<MediaInfo>> = None;
    let mut last_vol: Option<VolumeState> = None;
    let mut last_bat: Option<Option<Battery>> = None;
    let mut tick = 0u32;
    let mut current_player = String::new();
    let start = Instant::now();
    let mut next_media = start;
    let mut next_vol = start;
    let mut last_vol_poll = start;
    loop {
        // Volume : piloté par les événements du serveur audio quand `pactl
        // subscribe` est disponible (sondage de sécurité toutes les 30 s),
        // sinon sondage `wpctl` chaque seconde.
        let event_driven = watcher
            .as_ref()
            .is_some_and(|w| w.alive.load(Ordering::Relaxed));
        let dirty = event_driven
            && watcher
                .as_ref()
                .is_some_and(|w| w.dirty.load(Ordering::Relaxed));
        let mut deadline = next_media.min(next_vol);
        if dirty {
            deadline = deadline.min(last_vol_poll + VOLUME_DEBOUNCE);
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(wait) {
            Ok(cmd) => match cmd {
                Command::Wake => {}
                Command::SetVolume(p) => {
                    let _ = run_wpctl(&volume::set_volume_args(p));
                    next_vol = Instant::now();
                }
                Command::ToggleMute => {
                    let _ = run_wpctl(&volume::toggle_mute_args());
                    next_vol = Instant::now();
                }
                Command::PlayPause | Command::Next | Command::Previous => {
                    if let Some(c) = &conn {
                        let m = match cmd {
                            Command::PlayPause => "PlayPause",
                            Command::Next => "Next",
                            _ => "Previous",
                        };
                        player_call(c, &current_player, m);
                    }
                }
                Command::DesktopNotify {
                    summary,
                    body,
                    icon,
                    urgency,
                    timeout_ms,
                } => {
                    if let Some(c) = &conn {
                        desktop_notify(c, &summary, &body, icon, urgency.min(2), timeout_ms);
                    }
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        let now = Instant::now();
        if now >= next_media {
            next_media = now + Duration::from_secs(1);
            if let Some(c) = &conn {
                let media = poll_media(c);
                current_player = media
                    .as_ref()
                    .map(|m| m.bus_name.clone())
                    .unwrap_or_default();
                if last_media.as_ref() != Some(&media)
                    && tx.try_send(Event::Media(media.clone())).is_ok()
                {
                    last_media = Some(media);
                }
                if tick % 5 == 0 {
                    let bat = poll_battery(c);
                    if last_bat.as_ref() != Some(&bat) && tx.try_send(Event::Battery(bat)).is_ok() {
                        last_bat = Some(bat);
                    }
                }
            }
            tick = tick.wrapping_add(1);
        }
        let event_driven = watcher
            .as_ref()
            .is_some_and(|w| w.alive.load(Ordering::Relaxed));
        let dirty = event_driven
            && watcher
                .as_ref()
                .is_some_and(|w| w.dirty.load(Ordering::Relaxed));
        let vol_due = now >= next_vol
            || (dirty && now.saturating_duration_since(last_vol_poll) >= VOLUME_DEBOUNCE);
        if vol_due {
            if let Some(w) = &watcher {
                w.dirty.store(false, Ordering::Relaxed);
            }
            last_vol_poll = now;
            next_vol = now
                + if event_driven {
                    VOLUME_SAFETY_POLL
                } else {
                    Duration::from_secs(1)
                };
            if let Some(v) = poll_volume()
                && last_vol != Some(v)
                && tx.try_send(Event::Volume(v)).is_ok()
            {
                last_vol = Some(v);
            }
        }
    }
}

const VOLUME_DEBOUNCE: Duration = Duration::from_millis(100);
const VOLUME_SAFETY_POLL: Duration = Duration::from_secs(30);

struct VolumeWatcher {
    /// Vrai tant que `pactl subscribe` tourne.
    alive: Arc<AtomicBool>,
    /// Un changement de sink a été signalé depuis le dernier sondage.
    dirty: Arc<AtomicBool>,
}

/// Vrai si une ligne de `pactl subscribe` concerne le sink lui-même
/// (pas les flux : `sink-input` est très bavard pendant la lecture).
pub fn is_sink_event(line: &str) -> bool {
    line.len() < 200 && (line.contains(" on sink #") || line.contains(" on server"))
}

fn pactl_path() -> Option<std::path::PathBuf> {
    WPCTL_DIRS
        .iter()
        .map(|d| std::path::Path::new(d).join("pactl"))
        .find(|p| p.is_file())
}

/// Lance `pactl subscribe` (PipeWire-Pulse/PulseAudio) et réveille le thread
/// principal à chaque changement du sink ; `None` si indisponible (repli : sondage).
fn spawn_volume_watcher(wake: mpsc::Sender<Command>, guard: &ChildGuard) -> Option<VolumeWatcher> {
    use std::io::BufRead;
    let mut child = Proc::new(pactl_path()?)
        .arg("subscribe")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let Some(out) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    guard.set(child);
    let guard = guard.clone();
    let alive = Arc::new(AtomicBool::new(true));
    let dirty = Arc::new(AtomicBool::new(false));
    let (a, d) = (Arc::clone(&alive), Arc::clone(&dirty));
    std::thread::Builder::new()
        .name("islet-pactl".into())
        .spawn(move || {
            let mut reader = std::io::BufReader::new(out.take(1 << 40));
            let mut line = String::new();
            // Lecture bornée par ligne : on ignore tout ce qui dépasse.
            while let Ok(n) = reader.by_ref().take(256).read_line(&mut line) {
                if n == 0 {
                    break;
                }
                if is_sink_event(&line) && !d.swap(true, Ordering::Relaxed) {
                    let _ = wake.send(Command::Wake);
                }
                line.clear();
            }
            a.store(false, Ordering::Relaxed);
            guard.kill();
            let _ = wake.send(Command::Wake);
        })
        .ok()?;
    Some(VolumeWatcher { alive, dirty })
}

fn art_worker(tx: Sender<Event>, rx: mpsc::Receiver<(String, ArtSource)>) {
    while let Ok(mut job) = rx.recv() {
        // Seule la dernière demande compte.
        while let Ok(newer) = rx.try_recv() {
            job = newer;
        }
        if let Some(bytes) = crate::art::load(&job.1) {
            let _ = tx.try_send(Event::Art { key: job.0, bytes });
        }
    }
}

/// Démarre les threads d'arrière-plan.
pub fn spawn(tx: Sender<Event>) -> Handle {
    let (ctx, crx) = mpsc::channel();
    let (atx, arx) = mpsc::channel();
    let t1 = tx.clone();
    let pactl = ChildGuard::default();
    let watcher = spawn_volume_watcher(ctx.clone(), &pactl);
    let _ = std::thread::Builder::new()
        .name("islet-backend".into())
        .spawn(move || run(&t1, &crx, watcher));
    let _ = std::thread::Builder::new()
        .name("islet-art".into())
        .spawn(move || art_worker(tx, arx));
    Handle {
        commands: ctx,
        art: atx,
        pactl,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_guard_kills_and_reaps() {
        let child = Proc::new("/bin/sleep")
            .arg("60")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let g = ChildGuard::default();
        g.set(child);
        assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());
        g.kill();
        // Tué ET collecté : plus de zombie dans /proc.
        assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
        g.kill(); // idempotent
    }

    #[test]
    fn sink_events_only() {
        assert!(is_sink_event("Event 'change' on sink #52"));
        assert!(is_sink_event("Event 'change' on server #0"));
        assert!(!is_sink_event("Event 'change' on sink-input #7"));
        assert!(!is_sink_event("Event 'new' on source #3"));
        assert!(!is_sink_event(&format!(
            "Event 'change' on sink #{}",
            "9".repeat(300)
        )));
    }

    #[test]
    fn wpctl_path_is_absolute_or_absent() {
        if let Some(p) = wpctl_path() {
            assert!(p.is_absolute());
        }
    }

    fn info(name: &str, playing: bool, title: &str) -> MediaInfo {
        MediaInfo {
            bus_name: name.into(),
            title: title.into(),
            artist: String::new(),
            art_url: None,
            playing,
            position_secs: None,
            length_secs: None,
        }
    }

    #[test]
    fn pick_prefers_playing_then_titled() {
        let names = ["a", "b", "c"];
        let r = pick_player(
            names.into_iter(),
            |n| Some(info(n, n == "c", "t")),
            Instant::now,
            Duration::from_secs(5),
        );
        assert_eq!(r.map(|m| m.bus_name).as_deref(), Some("c"));
        let r = pick_player(
            names.into_iter(),
            |n| Some(info(n, false, if n == "a" { "" } else { "t" })),
            Instant::now,
            Duration::from_secs(5),
        );
        assert_eq!(r.map(|m| m.bus_name).as_deref(), Some("b"));
    }

    #[test]
    fn pick_stops_when_budget_exhausted() {
        // Chaque lecture « coûte » 400 ms d'horloge simulée : budget 1 s => 3 lectures.
        let base = Instant::now();
        let ticks = std::cell::Cell::new(0u32);
        let calls = std::cell::Cell::new(0u32);
        let clock = || base + Duration::from_millis(400) * ticks.get();
        let names: Vec<String> = (0..16).map(|i| format!("p{i}")).collect();
        let r = pick_player(
            names.iter().map(String::as_str),
            |_| {
                calls.set(calls.get() + 1);
                ticks.set(ticks.get() + 1);
                None
            },
            clock,
            Duration::from_secs(1),
        );
        assert!(r.is_none());
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn pick_caps_player_count() {
        let names: Vec<String> = (0..100).map(|i| format!("p{i}")).collect();
        let n = std::cell::Cell::new(0usize);
        pick_player(
            names.iter().map(String::as_str),
            |_| {
                n.set(n.get() + 1);
                None
            },
            Instant::now,
            Duration::from_secs(60),
        );
        assert_eq!(n.get(), MAX_PLAYERS);
    }
}
