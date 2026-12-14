//! Interface GTK4 : île fermée (compacte) et ouverte, animations, pages.

mod agenda;
mod claude;

use crate::agenda::Level;
use crate::autostart;
use crate::backend::{self, Command, Event, Handle, MediaInfo};
use crate::battery::{Battery, ChargeState};
use crate::config::{self, Geometry};
use crate::icons::{self, Icon, IconView};
use crate::notes::{self, NoteStore};
use crate::notifications::{self, NotifStore};
use crate::sanitize::parse_art_url;
use crate::timer::{Status, Timer};
use crate::volume::VolumeState;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::time::{Duration, Instant};

const OPEN_W: f64 = 620.0;
/// Hauteur de la carte ouverte sous le bas du panneau, selon la page.
fn open_body_h(page: &str, alerts: usize) -> f64 {
    match page {
        "agenda" => 332.0,
        "claude" => 396.0,
        "settings" => 350.0,
        "alert" => 100.0 + 106.0 * alerts.clamp(1, 2) as f64,
        _ => 236.0,
    }
}
/// Marges transparentes autour de l'île : place pour l'ombre portée. La
/// région d'entrée de la fenêtre est réduite à l'île (les clics passent).
const SHADOW_SIDE: i32 = 30;
const SHADOW_BOTTOM: i32 = 40;
const ANIM_OPEN: Duration = Duration::from_millis(560);
const ANIM_CLOSE: Duration = Duration::from_millis(360);
const HOVER_OPEN_MS: u64 = 200;
const HOVER_CLOSE_MS: u64 = 450;
const FLASH_DEBUG_SECS: u64 = 3600;

#[derive(Clone, Debug, PartialEq)]
enum Flash {
    Notification(String),
    Volume,
    Plug,
    TimerDone,
    /// Rappel d'agenda : niveau (couleur) et texte de la pilule.
    Reminder(Level, String),
    /// Une réponse de Claude vient de se terminer (île fermée).
    Claude(String),
}

/// Contenu de la zone droite de la pilule fermée.
#[derive(Clone, Copy, PartialEq)]
enum RightMode {
    None,
    Eq,
    Ring,
    Bar,
    /// Pastille pulsante (rappel d'agenda) dans la couleur du niveau.
    Dot,
}

struct Anim {
    from: (f64, f64),
    to: (f64, f64),
    from_open: f64,
    to_open: f64,
    start: Instant,
    dur: Duration,
}

struct State {
    media: Option<MediaInfo>,
    /// Position connue au dernier sondage (secondes) et instant correspondant.
    media_pos: Option<(f64, Instant)>,
    volume: Option<VolumeState>,
    battery: Option<Battery>,
    notifs: NotifStore,
    notif_server: Option<bool>,
    timer: Timer,
    last_timer_tick: Duration,
    notes: Option<NoteStore>,
    notes_msg: String,
    flash: Option<(Flash, Instant)>,
    art_key: Option<String>,
    expanded: bool,
    hover_gen: u32,
    size: (f64, f64),
    open_t: f64,
    anim: Option<Anim>,
    animating: bool,
    housekeeping: bool,
    vol_pending: Option<u8>,
    vol_scheduled: bool,
    /// Mode de démonstration (variables `ISLET_DEBUG_*`) : données factices.
    demo: bool,
    /// Démonstration d'un état sans lecture (`ISLET_DEBUG_CLOSED=idle`).
    demo_no_media: bool,
    geo: Geometry,
    settings: crate::config::Settings,
    overrides: crate::config::Overrides,
    detected: Option<crate::config::PanelInfo>,
    ag: agenda::AgendaState,
    cl: claude::ClaudeState,
    /// Le pointeur est sur l'île.
    inside: bool,
    /// Page affichée dans l'île ouverte (nom de la pile).
    page: &'static str,
}

struct Widgets {
    window: gtk4::Window,
    island: gtk4::Overlay,
    closed: gtk4::Box,
    open: gtk4::Box,
    left_stack: gtk4::Stack,
    left_icon: IconView,
    left_art: gtk4::Picture,
    idle_dot: gtk4::Box,
    fill: gtk4::Box,
    center: gtk4::Label,
    right: gtk4::DrawingArea,
    big_art: gtk4::Picture,
    art_ph: IconView,
    eq_open: gtk4::DrawingArea,
    title: gtk4::Label,
    artist: gtk4::Label,
    play_icon: IconView,
    vol_scale: gtk4::Scale,
    mute_icon: IconView,
    time_l: gtk4::Label,
    time_r: gtk4::Label,
    progress: gtk4::ProgressBar,
    battery_label: gtk4::Label,
    battery_icon: IconView,
    badge: gtk4::Label,
    tabs: Vec<(&'static str, gtk4::Button)>,
    pages: gtk4::Stack,
    timer_ring: gtk4::DrawingArea,
    timer_label: gtk4::Label,
    timer_sub: gtk4::Label,
    pause_btn: gtk4::Button,
    pause_icon: IconView,
    notes_entry: gtk4::Entry,
    notes_list: gtk4::Box,
    notes_count: gtk4::Label,
    notes_msg: gtk4::Label,
    ag: agenda::AgendaWidgets,
    cl: claude::ClaudeWidgets,
    notif_list: gtk4::Box,
    notif_count: gtk4::Label,
    notif_status: gtk4::Label,
    set_status: gtk4::Label,
    radius_css: gtk4::CssProvider,
    geo_css: gtk4::CssProvider,
    glow_css: gtk4::CssProvider,
}

struct Visual {
    eq_on: Cell<bool>,
    ring_frac: Cell<f64>,
    ring_alert: Cell<bool>,
    /// Pastille de rappel : pulsation active (rouge) ou fixe.
    dot_pulse: Cell<bool>,
    mode: Cell<RightMode>,
    start: Instant,
}

struct App {
    st: RefCell<State>,
    w: Widgets,
    vis: Rc<Visual>,
    backend: Handle,
}

/// Ressort amorti (sous-amorti : léger dépassement) pour l'ouverture.
fn spring_open(p: f64) -> f64 {
    if p >= 1.0 {
        return 1.0;
    }
    let (zeta, w0) = (0.74_f64, 11.0_f64);
    let wd = w0 * (1.0 - zeta * zeta).sqrt();
    let k = zeta / (1.0 - zeta * zeta).sqrt();
    1.0 - (-zeta * w0 * p).exp() * ((wd * p).cos() + k * (wd * p).sin())
}

/// Amortissement critique (sans dépassement) pour la fermeture.
fn settle_close(p: f64) -> f64 {
    if p >= 1.0 {
        return 1.0;
    }
    let w = 10.0;
    1.0 - (1.0 + w * p) * (-w * p).exp()
}

fn ease_out_cubic(p: f64) -> f64 {
    1.0 - (1.0 - p).powi(3)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn idle_size(geo: &Geometry) -> (f64, f64) {
    let h = f64::from(geo.capsule_h());
    ((h * 3.6).max(84.0).round(), h)
}

/// Carte ouverte : démarre à la hauteur de la capsule et se déploie sous le
/// panneau.
fn open_size(geo: &Geometry, page: &str, alerts: usize) -> (f64, f64) {
    let under = geo.panel_bottom().saturating_sub(geo.inset());
    (OPEN_W, f64::from(under) + open_body_h(page, alerts))
}

fn fmt_mmss(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn label(text: &str, classes: &[&str]) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn dim_label(text: &str) -> gtk4::Label {
    label(text, &["dim"])
}

fn spacer() -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    b.set_hexpand(true);
    b
}

fn is_dark() -> bool {
    // Débogage / captures d'écran : force le thème (`light` ou `dark`).
    match std::env::var("ISLET_DEBUG_THEME").as_deref() {
        Ok("light") => return false,
        Ok("dark") => return true,
        _ => {}
    }
    let Some(settings) = gtk4::Settings::default() else {
        return true;
    };
    if settings
        .find_property("gtk-interface-color-scheme")
        .is_some()
    {
        let v = settings.property_value("gtk-interface-color-scheme");
        if let Some(n) = v.transform::<i32>().ok().and_then(|v| v.get::<i32>().ok()) {
            match n {
                2 => return true,
                3 => return false,
                _ => {}
            }
        }
    }
    settings.is_gtk_application_prefer_dark_theme()
        || settings
            .gtk_theme_name()
            .is_some_and(|n| n.to_lowercase().contains("dark"))
}

fn apply_theme(island: &gtk4::Overlay) {
    if is_dark() {
        island.remove_css_class("light");
    } else {
        island.add_css_class("light");
    }
}

fn set_src(cr: &gtk4::cairo::Context, c: &gdk::RGBA, alpha: f64) {
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha()) * alpha,
    );
}

/// Anneau de progression à bouts arrondis, démarrant à midi.
fn draw_ring(cr: &gtk4::cairo::Context, w: i32, h: i32, frac: f64, color: &gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    let s = w.min(h);
    let lw = (s * 0.075).max(2.4);
    let r = (s / 2.0 - lw / 2.0 - 0.5).max(1.0);
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_line_width(lw);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    set_src(cr, color, 0.20);
    cr.arc(cx, cy, r, 0.0, TAU);
    let _ = cr.stroke();
    let f = frac.clamp(0.0, 1.0);
    if f > 0.002 {
        set_src(cr, color, 1.0);
        cr.arc(cx, cy, r, -FRAC_PI_2, -FRAC_PI_2 + TAU * f);
        let _ = cr.stroke();
    }
}

/// Hauteur relative (0..=1) de la barre `i` de l'égaliseur : discrète, avec
/// une faible amplitude (de 0,30 à 0,70 en lecture, 0,30 en pause).
fn eq_level(i: u32, playing: bool, t: f64) -> f64 {
    if !playing {
        return 0.30;
    }
    let phase = f64::from(i) * 1.9;
    0.30 + 0.40 * ((t * (4.2 + f64::from(i) * 0.9) + phase).sin() * 0.5 + 0.5)
}

/// Égaliseur : 3 fines barres arrondies, courtes et centrées (statiques et
/// basses en pause). Les barres ne dépassent jamais 60 % de la hauteur (et
/// 11 px), quelle que soit la taille de la zone.
fn draw_eq(cr: &gtk4::cairo::Context, w: i32, h: i32, playing: bool, t: f64, color: &gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    set_src(cr, color, 0.9);
    let bars = 3_u32;
    let bw = 2.0;
    let gap = 2.0;
    let total = bw * f64::from(bars) + gap * f64::from(bars - 1);
    let x0 = ((w - total) / 2.0).max(0.0) + bw / 2.0;
    let max_h = (h * 0.6).min(11.0).max(bw);
    cr.set_line_width(bw);
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    for i in 0..bars {
        let bh = ((max_h - bw) * eq_level(i, playing, t)).max(0.0) + 0.01;
        let x = x0 + f64::from(i) * (bw + gap);
        cr.move_to(x, h / 2.0 - bh / 2.0);
        cr.line_to(x, h / 2.0 + bh / 2.0);
        let _ = cr.stroke();
    }
}

/// Barre horizontale arrondie (HUD de volume).
fn draw_bar(cr: &gtk4::cairo::Context, w: i32, h: i32, frac: f64, color: &gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    let th = 6.0_f64.min(h);
    let y = (h - th) / 2.0;
    cr.set_line_cap(gtk4::cairo::LineCap::Round);
    cr.set_line_width(th);
    set_src(cr, color, 0.22);
    cr.move_to(th / 2.0, y + th / 2.0);
    cr.line_to(w - th / 2.0, y + th / 2.0);
    let _ = cr.stroke();
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        set_src(cr, color, 1.0);
        cr.move_to(th / 2.0, y + th / 2.0);
        cr.line_to(th / 2.0 + (w - th) * f, y + th / 2.0);
        let _ = cr.stroke();
    }
}

/// Pastille ronde (rappel) ; pulsation douce si `pulse`.
fn draw_dot(cr: &gtk4::cairo::Context, w: i32, h: i32, t: f64, pulse: bool, color: &gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    let r = (w.min(h) / 2.0 - 2.0).max(2.0) * 0.62;
    let k = if pulse {
        0.5 + 0.5 * (t * 5.0).sin()
    } else {
        1.0
    };
    set_src(cr, color, 0.25 + 0.2 * k);
    cr.arc(w / 2.0, h / 2.0, r * (1.0 + 0.35 * k), 0.0, TAU);
    let _ = cr.fill();
    set_src(cr, color, 1.0);
    cr.arc(w / 2.0, h / 2.0, r, 0.0, TAU);
    let _ = cr.fill();
}

fn volume_icon(v: VolumeState) -> Icon {
    if v.muted || v.percent == 0 {
        Icon::Volume(0)
    } else if v.percent < 34 {
        Icon::Volume(1)
    } else if v.percent < 67 {
        Icon::Volume(2)
    } else {
        Icon::Volume(3)
    }
}

/// Couleur moyenne d'une pochette (échantillonnée) pour la lueur derrière elle.
fn average_color(tex: &gdk::Texture) -> Option<(u8, u8, u8)> {
    let (w, h) = (
        usize::try_from(tex.width()).ok()?,
        usize::try_from(tex.height()).ok()?,
    );
    if w == 0 || h == 0 || w.checked_mul(h)? > 2_000_000 {
        return None;
    }
    let stride = w * 4;
    let mut buf = vec![0u8; stride * h];
    tex.download(&mut buf, stride);
    let step = (w * h / 4096).max(1);
    let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
    for px in buf.chunks_exact(4).step_by(step) {
        // Format mémoire par défaut de GDK : B8G8R8A8 prémultiplié.
        if let [pb, pg, pr, pa] = *px
            && pa > 40
        {
            let a = u64::from(pa);
            r += u64::from(pr) * 255 / a;
            g += u64::from(pg) * 255 / a;
            b += u64::from(pb) * 255 / a;
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    let to_u8 = |v: u64| u8::try_from((v / n).min(255)).unwrap_or(255);
    Some((to_u8(r), to_u8(g), to_u8(b)))
}

/// Pochette factice : dégradé rose-violet généré avec Cairo (aucun fichier).
fn demo_art() -> Option<gdk::MemoryTexture> {
    use gtk4::cairo::{Context, Format, ImageSurface, LinearGradient};
    let mut surf = ImageSurface::create(Format::ARgb32, 256, 256).ok()?;
    {
        let cr = Context::new(&surf).ok()?;
        let g = LinearGradient::new(0.0, 0.0, 256.0, 256.0);
        g.add_color_stop_rgb(0.0, 1.0, 0.42, 0.64);
        g.add_color_stop_rgb(0.55, 0.85, 0.25, 0.95);
        g.add_color_stop_rgb(1.0, 0.45, 0.35, 1.0);
        cr.set_source(&g).ok()?;
        cr.paint().ok()?;
    }
    surf.flush();
    let stride = usize::try_from(surf.stride()).ok()?;
    let data = surf.data().ok()?.to_vec();
    Some(gdk::MemoryTexture::new(
        256,
        256,
        gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &glib::Bytes::from_owned(data),
        stride,
    ))
}

impl App {
    fn live_flash(&self) -> Option<Flash> {
        let live = {
            let st = self.st.borrow();
            st.flash
                .as_ref()
                .filter(|(_, until)| *until > Instant::now())
                .map(|(f, _)| f.clone())
        };
        // Une alerte rouge non acquittée garde la pilule allumée.
        live.or_else(|| self.red_flash())
    }

    /// Le focus clavier est dans un champ de saisie d'une fenêtre active.
    fn typing(&self) -> bool {
        self.w.window.is_active()
            && gtk4::prelude::RootExt::focus(&self.w.window)
                .is_some_and(|f| f.dynamic_cast_ref::<gtk4::Editable>().is_some())
    }

    fn set_flash(self: &Rc<Self>, f: Flash, secs: u64) {
        self.st.borrow_mut().flash = Some((f, Instant::now() + Duration::from_secs(secs)));
        self.refresh();
        ensure_housekeeping(self);
    }

    fn show_page(self: &Rc<Self>, name: &str) {
        let name: &'static str = match name {
            "notifs" => "notifs",
            "timer" => "timer",
            "notes" => "notes",
            "agenda" => "agenda",
            "claude" => "claude",
            "alert" => "alert",
            "settings" => "settings",
            _ => "media",
        };
        self.st.borrow_mut().page = name;
        if name == "agenda" {
            self.rebuild_agenda();
        }
        if name == "alert" {
            self.rebuild_alerts();
        }
        if name == "claude" {
            self.claude_page_shown();
        }
        self.apply_geometry();
        self.refresh();
        self.w.pages.set_visible_child_name(name);
        for (n, b) in &self.w.tabs {
            if *n == name {
                b.add_css_class("active");
            } else {
                b.remove_css_class("active");
            }
        }
    }

    /// Position interpolée du morceau en cours : (position, durée) en secondes.
    fn media_progress(&self) -> Option<(f64, f64)> {
        let st = self.st.borrow();
        let m = st.media.as_ref()?;
        let len = f64::from(m.length_secs?);
        let (p0, at) = st.media_pos?;
        let pos = if m.playing {
            p0 + at.elapsed().as_secs_f64()
        } else {
            p0
        };
        if len <= 0.0 {
            return None;
        }
        Some((pos.clamp(0.0, len), len))
    }

    fn update_progress(&self) {
        let w = &self.w;
        match self.media_progress() {
            Some((pos, len)) => {
                w.progress.set_fraction(pos / len);
                w.time_l.set_text(&fmt_mmss(pos as u32));
                w.time_r
                    .set_text(&format!("-{}", fmt_mmss((len - pos).max(0.0) as u32)));
            }
            None => {
                w.progress.set_fraction(0.0);
                w.time_l.set_text("–:––");
                w.time_r.set_text("–:––");
            }
        }
    }

    /// Recalcule l'affichage fermé, les pages et la taille cible.
    fn refresh(self: &Rc<Self>) {
        let flash = self.live_flash();
        let w = &self.w;
        let vis = &self.vis;
        let st = self.st.borrow();
        let timer_active = matches!(st.timer.status(), Status::Running | Status::Paused);
        let playing = st.media.as_ref().is_some_and(|m| m.playing);
        let has_media = st.media.is_some();

        // Contenu fermé : (icône, texte, anneau/barre, ton, alerte)
        let none = (None, String::new(), None, "", false);
        let (icon, text, ring, tone, alert): (Option<Icon>, String, Option<f64>, &str, bool) =
            match &flash {
                Some(Flash::Notification(s)) => (Some(Icon::Bell), s.clone(), None, "notif", false),
                Some(Flash::Reminder(l, s)) => (
                    Some(Icon::Calendar),
                    s.clone(),
                    None,
                    match l {
                        Level::Green => "lvl-green",
                        Level::Yellow => "lvl-yellow",
                        Level::Red => "lvl-red",
                    },
                    false,
                ),
                Some(Flash::Claude(s)) => (Some(Icon::Sparkle), s.clone(), None, "claude", false),
                Some(Flash::TimerDone) => (
                    Some(Icon::Timer),
                    "Terminé".into(),
                    Some(1.0),
                    "alert",
                    true,
                ),
                Some(Flash::Volume) => match st.volume {
                    Some(v) => (
                        Some(volume_icon(v)),
                        if v.muted {
                            "Muet".into()
                        } else {
                            String::new()
                        },
                        Some(if v.muted {
                            0.0
                        } else {
                            f64::from(v.percent.min(100)) / 100.0
                        }),
                        "volume",
                        false,
                    ),
                    None => none,
                },
                Some(Flash::Plug) => match st.battery {
                    Some(b) => (
                        Some(Icon::Battery(b.percent, b.state == ChargeState::Charging)),
                        format!("{} %", b.percent),
                        Some(f64::from(b.percent) / 100.0),
                        if b.is_low() { "alert" } else { "battery" },
                        b.is_low(),
                    ),
                    None => none,
                },
                None if timer_active => (
                    Some(Icon::Timer),
                    st.timer.label(),
                    Some(st.timer.fraction_left()),
                    "timer",
                    false,
                ),
                None => none,
            };
        let show_media = flash.is_none() && !timer_active && has_media;
        let activity = icon.is_some() || show_media;
        let is_volume = matches!(flash, Some(Flash::Volume));
        for t in [
            "timer",
            "notif",
            "claude",
            "battery",
            "alert",
            "volume",
            "lvl-green",
            "lvl-yellow",
            "lvl-red",
        ] {
            let c = format!("tone-{t}");
            if t == tone {
                w.closed.add_css_class(&c);
            } else {
                w.closed.remove_css_class(&c);
            }
        }
        if let Some(i) = icon {
            w.left_icon.set(i);
            w.left_stack.set_visible_child_name("icon");
        } else if show_media {
            if st.art_key.is_some() {
                w.left_stack.set_visible_child_name("art");
            } else {
                w.left_icon.set(Icon::Music);
                w.left_stack.set_visible_child_name("icon");
            }
        }
        w.left_stack.set_visible(activity);
        w.idle_dot.set_visible(!activity);
        w.fill.set_visible(activity);
        w.center.set_text(&text);
        w.center.set_visible(!text.is_empty());
        vis.eq_on.set(show_media && playing);
        vis.ring_frac.set(ring.unwrap_or(0.0));
        vis.ring_alert.set(alert);
        let reminder = match &flash {
            Some(Flash::Reminder(l, _)) => Some(*l),
            _ => None,
        };
        vis.dot_pulse.set(reminder == Some(Level::Red));
        let mode = if reminder.is_some() {
            RightMode::Dot
        } else if ring.is_some() {
            if is_volume {
                RightMode::Bar
            } else {
                RightMode::Ring
            }
        } else if show_media {
            RightMode::Eq
        } else {
            RightMode::None
        };
        vis.mode.set(mode);
        let ico = i32::try_from(st.geo.capsule_h())
            .unwrap_or(28)
            .saturating_sub(6)
            .clamp(12, 24);
        let right_w = match mode {
            RightMode::Bar => 72,
            RightMode::Ring | RightMode::Dot => ico,
            RightMode::Eq => 12,
            RightMode::None => 0,
        };
        w.right.set_content_width(right_w.max(1));
        if mode == RightMode::Eq {
            w.right.add_css_class("eq");
        } else {
            w.right.remove_css_class("eq");
        }
        w.right.set_visible(mode != RightMode::None);
        w.right.queue_draw();
        w.eq_open.queue_draw();
        w.timer_ring.queue_draw();

        // Pages
        match &st.media {
            Some(m) => {
                w.title.set_text(if m.title.is_empty() {
                    "Sans titre"
                } else {
                    &m.title
                });
                w.artist.set_text(&m.artist);
                w.artist.set_visible(!m.artist.is_empty());
                w.play_icon
                    .set(if m.playing { Icon::Pause } else { Icon::Play });
            }
            None => {
                w.title.set_text("Aucune lecture en cours");
                w.artist.set_text("");
                w.artist.set_visible(false);
                w.play_icon.set(Icon::Play);
            }
        }
        match st.volume {
            Some(v) => {
                w.vol_scale.set_sensitive(true);
                w.mute_icon.set(volume_icon(v));
                if (w.vol_scale.value() - f64::from(v.percent.min(100))).abs() > 0.5 {
                    w.vol_scale.set_value(f64::from(v.percent.min(100)));
                }
            }
            None => {
                w.vol_scale.set_sensitive(false);
                w.mute_icon.set(Icon::Volume(0));
            }
        }
        match st.battery {
            Some(b) => {
                w.battery_label.set_text(&format!("{} %", b.percent));
                w.battery_icon
                    .set(Icon::Battery(b.percent, b.state == ChargeState::Charging));
                w.battery_label.set_visible(true);
                w.battery_icon.area.set_visible(true);
            }
            None => {
                w.battery_label.set_visible(false);
                w.battery_icon.area.set_visible(false);
            }
        }
        let tstatus = st.timer.status();
        w.timer_label.set_text(&match tstatus {
            Status::Idle => "00:00".to_string(),
            Status::Finished => "00:00".to_string(),
            _ => st.timer.label(),
        });
        w.timer_sub.set_text(match tstatus {
            Status::Idle => "Choisis une durée",
            Status::Running => "En cours",
            Status::Paused => "En pause",
            Status::Finished => "Terminé",
        });
        w.pause_icon.set(if tstatus == Status::Paused {
            Icon::Play
        } else {
            Icon::Pause
        });
        w.pause_btn
            .set_sensitive(matches!(tstatus, Status::Running | Status::Paused));
        w.notes_msg.set_text(&st.notes_msg);
        w.notes_msg.set_visible(!st.notes_msg.is_empty());
        let notif_n = st.notifs.iter().count();
        w.notif_status.set_text(match st.notif_server {
            Some(false) => {
                "Un autre démon de notifications est actif : les alertes n'arrivent pas ici."
            }
            _ => "",
        });
        w.notif_status
            .set_visible(notif_n == 0 && st.notif_server == Some(false));
        let target = if st.expanded {
            open_size(
                &st.geo,
                st.page,
                st.ag.alerts.iter().filter(|a| !a.snoozed).count(),
            )
        } else if activity {
            let cap = i32::try_from(st.geo.capsule_h()).unwrap_or(28);
            let side = (cap * 4 / 10).clamp(6, 16);
            let sp = (cap / 4).clamp(5, 9);
            let text_w = if text.is_empty() {
                0
            } else {
                w.center
                    .create_pango_layout(Some(&text))
                    .pixel_size()
                    .0
                    .min(190)
                    + sp
            };
            let right = if mode == RightMode::None {
                0
            } else {
                right_w + sp
            };
            let width = 2 * side + ico + sp + text_w + right + 10;
            (
                f64::from((width + 7) / 8 * 8).clamp(96.0, 320.0),
                f64::from(cap),
            )
        } else {
            idle_size(&st.geo)
        };
        let expanded = st.expanded;
        let cur_target = st.anim.as_ref().map_or(st.size, |a| a.to);
        drop(st);
        self.update_progress();
        if (cur_target.0 - target.0).abs() > 0.5 || (cur_target.1 - target.1).abs() > 0.5 {
            self.animate_to(target, if expanded { 1.0 } else { 0.0 });
        }
        if expanded {
            w.island.add_css_class("open");
        } else {
            w.island.remove_css_class("open");
        }
        ensure_housekeeping(self);
    }

    fn animate_to(self: &Rc<Self>, to: (f64, f64), to_open: f64) {
        {
            let mut st = self.st.borrow_mut();
            st.anim = Some(Anim {
                from: st.size,
                to,
                from_open: st.open_t,
                to_open,
                start: Instant::now(),
                dur: if to_open > st.open_t {
                    ANIM_OPEN
                } else {
                    ANIM_CLOSE
                },
            });
            if st.animating {
                return;
            }
            st.animating = true;
        }
        let app = Rc::clone(self);
        self.w.window.add_tick_callback(move |_, _| {
            let mut st = app.st.borrow_mut();
            let Some(a) = st.anim.as_ref() else {
                st.animating = false;
                return glib::ControlFlow::Break;
            };
            let p = (a.start.elapsed().as_secs_f64() / a.dur.as_secs_f64()).clamp(0.0, 1.0);
            let opening = a.to_open > a.from_open || (a.to_open == a.from_open && a.to_open > 0.5);
            let e = if opening || a.to.0 > a.from.0 {
                spring_open(p)
            } else {
                settle_close(p)
            };
            let size = (
                lerp(a.from.0, a.to.0, e).max(40.0),
                lerp(a.from.1, a.to.1, e).max(10.0),
            );
            let open_t = lerp(a.from_open, a.to_open, ease_out_cubic(p)).clamp(0.0, 1.0);
            let done = p >= 1.0;
            if done {
                st.anim = None;
                st.animating = false;
            }
            st.size = size;
            st.open_t = open_t;
            drop(st);
            app.apply_size(size, open_t);
            if done {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Applique la géométrie (hauteur de capsule, décalage, polices, icônes).
    fn apply_geometry(&self) {
        let (geo, page, n_alerts) = {
            let st = self.st.borrow();
            (
                st.geo,
                st.page,
                st.ag.alerts.iter().filter(|a| !a.snoozed).count(),
            )
        };
        let w = &self.w;
        let cap = i32::try_from(geo.capsule_h()).unwrap_or(28);
        let inset = i32::try_from(geo.inset()).unwrap_or(0);
        w.island.set_margin_top(inset);
        let under = i32::try_from(geo.panel_bottom().saturating_sub(geo.inset())).unwrap_or(0);
        w.open.set_margin_top(under + 8);
        w.open.set_size_request(
            OPEN_W as i32 - 48,
            (open_body_h(page, n_alerts) as i32 - 8).max(100),
        );
        let ico = (cap - 6).clamp(12, 24);
        w.left_icon.area.set_content_width(ico);
        w.left_icon.area.set_content_height(ico);
        if let Some(clip) = w.left_art.parent().and_downcast::<gtk4::Overlay>()
            && let Some(sizer) = clip.child()
        {
            sizer.set_size_request(ico, ico);
        }
        w.idle_dot.set_size_request(-1, -1);
        w.right.set_content_height(ico);
        let side = (cap * 4 / 10).clamp(6, 16);
        w.closed.set_margin_start(side);
        w.closed.set_margin_end(side);
        w.closed.set_spacing((cap / 4).clamp(5, 9));
        let font = (f64::from(cap) * 0.47).clamp(10.5, 14.0);
        w.geo_css.load_from_string(&format!(
            ".closed .center {{ font-size: {font:.1}px; }} .art {{ border-radius: {}px; }}",
            (ico / 4).max(3)
        ));
    }

    fn apply_size(&self, size: (f64, f64), open_t: f64) {
        let w = &self.w;
        // Tailles entières ; bornées par construction.
        let (iw, ih) = (size.0.round() as i32, size.1.round() as i32);
        w.island.set_size_request(iw, ih);
        // Rayon : capsule (demi-hauteur) fermée, carte arrondie ouverte.
        let (inset, cap_h) = {
            let st = self.st.borrow();
            (st.geo.inset(), f64::from(st.geo.capsule_h()))
        };
        let r = lerp(cap_h / 2.0, 26.0, open_t).min(size.1 / 2.0);
        w.radius_css
            .load_from_string(&format!(".island {{ border-radius: {r:.1}px; }}"));
        w.closed.set_opacity((1.0 - open_t * 2.0).clamp(0.0, 1.0));
        w.closed.set_visible(open_t < 0.5);
        w.open.set_opacity(((open_t - 0.4) * 2.5).clamp(0.0, 1.0));
        w.open.set_visible(open_t > 0.4);
        // Seule l'île reçoit les événements ; les marges d'ombre sont traversées.
        if let Some(surface) = w.window.surface() {
            let rect = gtk4::cairo::RectangleInt::new(
                SHADOW_SIDE,
                i32::try_from(inset).unwrap_or(0),
                iw,
                ih,
            );
            surface.set_input_region(Some(&gtk4::cairo::Region::create_rectangle(&rect)));
        }
    }

    fn set_expanded(self: &Rc<Self>, v: bool) {
        {
            let mut st = self.st.borrow_mut();
            if st.expanded == v {
                return;
            }
            st.expanded = v;
        }
        if v && self.has_visible_red() {
            self.show_page("alert");
        }
        if v {
            // Acquitte l'alerte de fin de minuteur.
            let done = matches!(self.st.borrow().flash, Some((Flash::TimerDone, _)));
            if done {
                self.st.borrow_mut().flash = None;
            }
        }
        self.refresh();
    }

    fn schedule_hover(self: &Rc<Self>, open: bool) {
        // Mode démonstration : l'état forcé ne doit pas bouger avec le pointeur.
        if self.st.borrow().demo {
            return;
        }
        let gen_now = {
            let mut st = self.st.borrow_mut();
            st.hover_gen = st.hover_gen.wrapping_add(1);
            st.hover_gen
        };
        let app = Rc::clone(self);
        let delay = if open { HOVER_OPEN_MS } else { HOVER_CLOSE_MS };
        glib::timeout_add_local_once(Duration::from_millis(delay), move || {
            if app.st.borrow().hover_gen != gen_now {
                return;
            }
            // Ne ferme pas pendant une saisie.
            if !open && app.typing() {
                return;
            }
            app.set_expanded(open);
        });
    }

    fn set_glow(&self, rgb: Option<(u8, u8, u8)>) {
        let css = match rgb {
            Some((r, g, b)) => {
                format!(".art-big {{ box-shadow: 0 6px 30px rgba({r},{g},{b},0.62); }}")
            }
            None => String::new(),
        };
        self.w.glow_css.load_from_string(&css);
    }

    fn on_event(self: &Rc<Self>, ev: Event) {
        match ev {
            Event::Media(m) => {
                if self.st.borrow().demo {
                    return; // lecture factice en mode démonstration
                }
                let url = m.as_ref().and_then(|m| m.art_url.clone());
                let changed_art = self.st.borrow().art_key != url;
                {
                    let mut st = self.st.borrow_mut();
                    st.media_pos = m
                        .as_ref()
                        .and_then(|m| m.position_secs)
                        .map(|p| (f64::from(p), Instant::now()));
                    st.media = m;
                    if changed_art {
                        st.art_key = None;
                    }
                }
                if changed_art {
                    self.w.left_art.set_paintable(None::<&gdk::Paintable>);
                    self.w.big_art.set_paintable(None::<&gdk::Paintable>);
                    self.w.art_ph.area.set_visible(true);
                    self.set_glow(None);
                    if let Some(u) = url {
                        // L'URL a déjà été validée côté backend ; on revalide par prudence.
                        if let Some(src) = parse_art_url(&u) {
                            let _ = self.backend.art.send((u, src));
                        }
                    }
                }
                self.refresh();
            }
            Event::Art { key, bytes } => {
                let wanted = self
                    .st
                    .borrow()
                    .media
                    .as_ref()
                    .and_then(|m| m.art_url.clone());
                if wanted.as_deref() == Some(key.as_str())
                    && let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))
                {
                    self.w.left_art.set_paintable(Some(&tex));
                    self.w.big_art.set_paintable(Some(&tex));
                    self.w.art_ph.area.set_visible(false);
                    self.set_glow(average_color(&tex));
                    self.st.borrow_mut().art_key = Some(key);
                    self.refresh();
                }
            }
            Event::Volume(v) => {
                if self.st.borrow().demo {
                    return;
                }
                let first = self.st.borrow().volume.is_none();
                self.st.borrow_mut().volume = Some(v);
                if first {
                    self.refresh();
                } else {
                    self.set_flash(Flash::Volume, 2);
                }
            }
            Event::Battery(b) => {
                if self.st.borrow().demo {
                    return;
                }
                let prev = self.st.borrow().battery;
                self.st.borrow_mut().battery = b;
                let notable = match (prev, b) {
                    (Some(p), Some(n)) => {
                        p.is_plugged() != n.is_plugged() || (!p.is_low() && n.is_low())
                    }
                    _ => false,
                };
                if notable {
                    self.set_flash(Flash::Plug, 3);
                } else {
                    self.refresh();
                }
            }
            Event::Notification(n) => {
                let label = if n.summary.is_empty() {
                    n.app.clone()
                } else {
                    n.summary.clone()
                };
                self.st.borrow_mut().notifs.push(n);
                self.rebuild_notifs();
                self.set_flash(Flash::Notification(label), 4);
            }
            Event::NotificationClosed(id) => {
                self.st.borrow_mut().notifs.dismiss(id);
                self.rebuild_notifs();
            }
            Event::NotificationServer(ok) => {
                self.st.borrow_mut().notif_server = Some(ok);
                self.refresh();
            }
        }
    }

    fn rebuild_notifs(self: &Rc<Self>) {
        let list = &self.w.notif_list;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let items: Vec<_> = self.st.borrow().notifs.iter().cloned().collect();
        self.w.notif_count.set_text(&items.len().to_string());
        self.w.notif_count.set_visible(!items.is_empty());
        self.w.badge.set_text(&items.len().min(99).to_string());
        self.w.badge.set_visible(!items.is_empty());
        if items.is_empty() {
            let l = dim_label("Aucune notification");
            l.set_margin_top(8);
            list.append(&l);
        }
        for n in items {
            // Texte brut (jamais de balisage) : le contenu non fiable reste inerte.
            let card = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
            card.add_css_class("card");
            card.set_size_request(236, -1);
            let top = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let app_l = label(&n.app, &["card-app"]);
            app_l.set_hexpand(true);
            app_l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            app_l.set_max_width_chars(22);
            let (x, _) = icons::icon_button(Icon::Close, 14, "mini");
            let app = Rc::clone(self);
            let id = n.id;
            x.connect_clicked(move |_| {
                app.st.borrow_mut().notifs.dismiss(id);
                app.rebuild_notifs();
                app.refresh();
            });
            top.append(&app_l);
            top.append(&x);
            let t = label(&n.summary, &["card-title"]);
            t.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            t.set_max_width_chars(26);
            let b = label(&n.body, &["card-body"]);
            b.set_wrap(true);
            b.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            b.set_lines(3);
            b.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            b.set_max_width_chars(28);
            b.set_valign(gtk4::Align::Start);
            card.append(&top);
            card.append(&t);
            card.append(&b);
            list.append(&card);
        }
    }

    fn rebuild_notes(self: &Rc<Self>) {
        let list = &self.w.notes_list;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let items: Vec<_> = self
            .st
            .borrow()
            .notes
            .as_ref()
            .map(|s| s.notes().to_vec())
            .unwrap_or_default();
        self.w.notes_count.set_text(&items.len().to_string());
        self.w.notes_count.set_visible(!items.is_empty());
        if items.is_empty() {
            let l = dim_label("Aucune note pour l'instant");
            l.set_margin_top(10);
            list.append(&l);
        }
        for n in items {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            row.add_css_class("card");
            let l = gtk4::Label::new(Some(&n.text)); // texte brut, pas de balisage
            l.set_xalign(0.0);
            l.set_hexpand(true);
            l.set_wrap(true);
            l.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            l.set_lines(2);
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            l.set_selectable(false);
            l.set_valign(gtk4::Align::Center);
            let (x, _) = icons::icon_button(Icon::Close, 14, "mini");
            x.set_valign(gtk4::Align::Center);
            let app = Rc::clone(self);
            let id = n.id;
            x.connect_clicked(move |_| {
                let msg = {
                    let mut st = app.st.borrow_mut();
                    st.notes
                        .as_mut()
                        .and_then(|s| s.delete(id).err())
                        .map(|e| e.to_string())
                };
                app.st.borrow_mut().notes_msg = msg.unwrap_or_default();
                app.rebuild_notes();
                app.refresh();
            });
            row.append(&l);
            row.append(&x);
            list.append(&row);
        }
    }

    fn add_note(self: &Rc<Self>) {
        let text = self.w.notes_entry.text().to_string();
        let msg = {
            let mut st = self.st.borrow_mut();
            match st.notes.as_mut() {
                Some(s) => match s.add(&text) {
                    Ok(()) => String::new(),
                    Err(notes::NotesError::Empty) => String::new(),
                    Err(e) => e.to_string(),
                },
                None => "Notes indisponibles.".to_string(),
            }
        };
        if msg.is_empty() {
            self.w.notes_entry.set_text("");
        }
        self.st.borrow_mut().notes_msg = msg;
        self.rebuild_notes();
        self.refresh();
    }

    /// Lecture factice (titre, progression, pochette dégradée générée en mémoire).
    fn demo_media(&self) {
        let tex = demo_art();
        {
            let mut st = self.st.borrow_mut();
            st.media = Some(MediaInfo {
                bus_name: String::new(),
                title: "Midnight City".into(),
                artist: "M83".into(),
                art_url: None,
                playing: true,
                position_secs: Some(96),
                length_secs: Some(242),
            });
            st.media_pos = Some((96.0, Instant::now()));
            st.art_key = Some("demo".into());
        }
        if let Some(t) = tex {
            self.w.left_art.set_paintable(Some(&t));
            self.w.big_art.set_paintable(Some(&t));
            self.w.art_ph.area.set_visible(false);
            self.set_glow(average_color(t.upcast_ref()));
        }
    }

    /// Mode de démonstration, réservé au débogage et aux captures d'écran :
    /// `ISLET_DEBUG_OPEN=<home|notifications|timer|notes|settings>` ouvre l'île
    /// sur cette page, `ISLET_DEBUG_CLOSED=<idle|media|timer|volume|battery|
    /// notification|done>` force un état fermé. Les données (batterie,
    /// volume, notifications, minuteur, notes) sont factices ; les notes de
    /// démonstration vont dans un dossier d'exécution, jamais dans les vraies.
    fn enter_demo(self: &Rc<Self>, open: Option<&str>, closed: Option<&str>) {
        {
            let mut st = self.st.borrow_mut();
            st.demo = true;
            st.demo_no_media = closed == Some("idle") || open == Some("idle");
            st.battery = Battery::from_raw(76.0, 2);
            st.volume = Some(VolumeState {
                percent: 62,
                muted: false,
            });
            if st.notifs.iter().count() == 0 {
                for (i, (a, s, b)) in [
                    (
                        "Messages",
                        "Léa",
                        "On se retrouve à 19 h devant le ciné ? J'ai pris les places.",
                    ),
                    (
                        "Courrier",
                        "Scolarité",
                        "Le planning du semestre est disponible sur le portail.",
                    ),
                    ("Agenda", "Soutenance", "Demain à 10:00 · Salle B204"),
                ]
                .into_iter()
                .enumerate()
                {
                    st.notifs.push(notifications::build(
                        u32::try_from(i + 1).unwrap_or(1),
                        a,
                        s,
                        b,
                    ));
                }
            }
            if open == Some("timer") || closed == Some("timer") {
                st.last_timer_tick = crate::timer::boottime();
                let _ = st.timer.start_minutes(25);
                st.timer.advance(Duration::from_secs(438));
            }
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
                .join(format!("islet-demo-{}", std::process::id()));
            if let Ok((mut store, _)) = NoteStore::open(&dir) {
                if store.notes().is_empty() {
                    for t in [
                        "Soutenance : relire les diapositives",
                        "Courses : pain, lait, café",
                        "Idée d'appli : un petit minuteur flottant",
                    ] {
                        let _ = store.add(t);
                    }
                }
                st.notes = Some(store);
            }
        }
        if !(closed == Some("idle") || open == Some("idle")) {
            self.demo_media();
        }
        self.demo_agenda(open, closed);
        self.rebuild_notes();
        self.rebuild_notifs();
        if let Some(c) = closed {
            let f = match c {
                "reminder-green" => Some(Flash::Reminder(Level::Green, "Yoga · 10 min".into())),
                "reminder-yellow" => Some(Flash::Reminder(
                    Level::Yellow,
                    "Point d'équipe · 10 min".into(),
                )),
                "reminder-red" => Some(Flash::Reminder(Level::Red, "Soutenance · 10 min".into())),
                "volume" => Some(Flash::Volume),
                "battery" => Some(Flash::Plug),
                "notification" => Some(Flash::Notification("Léa : on se retrouve ?".into())),
                "done" => Some(Flash::TimerDone),
                "claude" => Some(Flash::Claude("Claude a répondu".into())),
                _ => None,
            };
            if let Some(f) = f {
                self.set_flash(f, FLASH_DEBUG_SECS);
            }
        }
        if let Some(tab) = open {
            let page = match tab {
                "timer" => "timer",
                "notes" => "notes",
                "notifications" => "notifs",
                "settings" => "settings",
                "agenda" | "agenda-form" => "agenda",
                t if t.starts_with("claude") => "claude",
                "alert" => "alert",
                _ => "media",
            };
            self.show_page(page);
            if tab.starts_with("claude") {
                self.demo_claude(tab);
            }
            if tab == "agenda-form" {
                let first = self
                    .st
                    .borrow()
                    .ag
                    .events()
                    .iter()
                    .find(|e| e.level == Level::Red)
                    .map(|e| e.id);
                self.open_form(first);
            }
            self.st.borrow_mut().expanded = true;
        }
        self.refresh();
    }
}

impl App {
    /// Événements factices autour d'aujourd'hui (démonstration seulement).
    fn demo_agenda(self: &Rc<Self>, open: Option<&str>, closed: Option<&str>) {
        use crate::agenda::{AgendaStore, Draft};
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
            .join(format!("islet-demo-{}", std::process::id()));
        // Dossiers de démonstration laissés par des instances tuées (SIGTERM) :
        // retire ceux dont le processus n'existe plus.
        if let Some(parent) = dir.parent()
            && let Ok(rd) = std::fs::read_dir(parent)
        {
            for ent in rd.flatten() {
                let name = ent.file_name();
                let stale = name
                    .to_str()
                    .and_then(|n| n.strip_prefix("islet-demo-"))
                    .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
                    .is_some_and(|p| !std::path::Path::new("/proc").join(p).exists());
                let is_dir = ent.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink());
                if stale && is_dir {
                    let _ = std::fs::remove_dir_all(ent.path());
                }
            }
        }
        let Ok((mut store, _)) = AgendaStore::open(&dir) else {
            return;
        };
        // Dossier de démonstration jetable : retiré à la fermeture.
        if let Some(app) = self.w.window.application() {
            let d = dir.clone();
            app.connect_shutdown(move |_| {
                let _ = std::fs::remove_dir_all(&d);
            });
        }
        let tz = crate::calendar::system_tz();
        let now = agenda::now_unix();
        let today = crate::calendar::date_of(now, &tz).unwrap_or(self.today_date());
        let at = |days: i64, h: i8, m: i8| {
            crate::calendar::add_days(today, days)
                .and_then(|d| crate::calendar::compose(d, h, m, &tz))
                .unwrap_or(now)
        };
        let mk = |title: &str, note: &str, start: i64, end: Option<i64>, level| Draft {
            title: title.into(),
            note: note.into(),
            start,
            end,
            level,
            reminders: None,
        };
        for d in [
            mk(
                "Soutenance de projet",
                "Salle B204 · apporter les diapositives",
                at(0, 9, 30),
                Some(at(0, 10, 30)),
                Level::Red,
            ),
            mk(
                "Point d'équipe",
                "Revue des tickets de la semaine",
                at(0, 14, 0),
                None,
                Level::Yellow,
            ),
            mk(
                "Cours de yoga",
                "",
                at(0, 18, 30),
                Some(at(0, 19, 30)),
                Level::Green,
            ),
            mk("Déjeuner avec Léa", "", at(1, 12, 15), None, Level::Green),
            mk(
                "Rendez-vous médecin",
                "Carnet de santé",
                at(2, 8, 0),
                None,
                Level::Yellow,
            ),
            mk(
                "Rendu du rapport",
                "Dernier délai",
                at(3, 23, 0),
                None,
                Level::Red,
            ),
            mk("Atelier d'écriture", "", at(3, 10, 0), None, Level::Green),
            mk(
                "Anniversaire de Paul",
                "",
                at(5, 19, 0),
                None,
                Level::Yellow,
            ),
            mk("Facture électricité", "", at(-2, 9, 0), None, Level::Yellow),
            mk("Réunion de service", "", at(7, 11, 0), None, Level::Yellow),
            mk("Dentiste", "", at(9, 16, 30), None, Level::Red),
        ] {
            let _ = store.add(&d);
        }
        let ev_id = store
            .events()
            .iter()
            .find(|e| e.level == Level::Red)
            .map(|e| e.id);
        {
            let mut st = self.st.borrow_mut();
            st.ag.store = Some(store);
            st.ag.msg.clear();
            if open == Some("alert") || closed.is_some_and(|c| c.starts_with("reminder")) {
                let boot = crate::timer::boottime();
                let mk = |level, title: &str, mins: i64| crate::reminders::Reminder {
                    event_id: ev_id.unwrap_or(1),
                    start: now + mins * 60,
                    lead: u32::try_from(mins).unwrap_or(10),
                    level,
                    due_at: now,
                    title: title.into(),
                };
                st.ag.alerts.push(crate::reminders::Alert::new(
                    &mk(Level::Red, "Soutenance de projet", 10),
                    boot,
                ));
                if open == Some("alert") {
                    st.ag.alerts.push(crate::reminders::Alert::new(
                        &mk(Level::Yellow, "Point d'équipe", 60),
                        boot,
                    ));
                }
            }
        }
        self.rebuild_agenda();
        self.rebuild_alerts();
    }
}

/// Minuterie légère (60 ms) active seulement si quelque chose bouge.
fn ensure_housekeeping(app: &Rc<App>) {
    {
        let mut st = app.st.borrow_mut();
        if st.housekeeping {
            return;
        }
        st.housekeeping = true;
    }
    let app = Rc::clone(app);
    glib::timeout_add_local(Duration::from_millis(60), move || {
        let now = Instant::now();
        let boot = crate::timer::boottime();
        let mut finished = false;
        let (need, flash_expired) = {
            let mut st = app.st.borrow_mut();
            let dt = boot.saturating_sub(st.last_timer_tick);
            st.last_timer_tick = boot;
            finished = st.timer.advance(dt) || finished;
            let expired = st.flash.as_ref().is_some_and(|(_, u)| *u <= now);
            if expired {
                st.flash = None;
            }
            let playing = st.media.as_ref().is_some_and(|m| m.playing);
            let need = playing || st.timer.status() == Status::Running || st.flash.is_some();
            (need, expired)
        };
        if finished {
            app.backend.send(Command::DesktopNotify {
                summary: "Minuteur terminé".into(),
                body: "Le temps est écoulé.".into(),
                icon: "alarm-symbolic",
                urgency: 1,
                timeout_ms: 8000,
            });
            app.set_flash(Flash::TimerDone, 10);
        } else if flash_expired {
            app.refresh();
        }
        // Rafraîchit texte du minuteur / animation de l'égaliseur.
        if app.st.borrow().timer.status() == Status::Running {
            app.refresh();
        }
        app.update_progress();
        app.w.right.queue_draw();
        app.w.eq_open.queue_draw();
        app.w.timer_ring.queue_draw();
        if need || app.st.borrow().flash.is_some() {
            glib::ControlFlow::Continue
        } else {
            app.st.borrow_mut().housekeeping = false;
            glib::ControlFlow::Break
        }
    });
}

fn alert_color() -> gdk::RGBA {
    gdk::RGBA::new(1.0, 0.27, 0.23, 1.0)
}

fn build_ring(vis: &Rc<Visual>, size: i32) -> gtk4::DrawingArea {
    let a = gtk4::DrawingArea::new();
    a.add_css_class("ring");
    a.set_content_width(size);
    a.set_content_height(size);
    let v = Rc::clone(vis);
    a.set_draw_func(move |area, cr, w, h| {
        let mut c = area.color();
        if v.ring_alert.get() {
            c = alert_color();
        }
        draw_ring(cr, w, h, v.ring_frac.get(), &c);
    });
    a
}

fn build_eq(vis: &Rc<Visual>, w: i32, h: i32) -> gtk4::DrawingArea {
    let a = gtk4::DrawingArea::new();
    a.add_css_class("eq");
    a.set_content_width(w);
    a.set_content_height(h);
    let v = Rc::clone(vis);
    a.set_draw_func(move |area, cr, w, h| {
        draw_eq(
            cr,
            w,
            h,
            v.eq_on.get(),
            v.start.elapsed().as_secs_f64(),
            &area.color(),
        );
    });
    a
}

fn header_tab(icon: Icon, name: &'static str) -> (gtk4::Button, &'static str) {
    let (b, _) = icons::icon_button(icon, 17, "tab");
    b.set_tooltip_text(Some(match name {
        "media" => "Lecture",
        "notifs" => "Notifications",
        "timer" => "Minuteur",
        "notes" => "Notes",
        "agenda" => "Agenda",
        "claude" => "Claude",
        _ => "Réglages",
    }));
    (b, name)
}

pub fn build(application: &gtk4::Application, overrides: crate::config::Overrides) {
    // Une seconde activation (relance du lanceur) ne doit ni ouvrir une
    // deuxième île ni démarrer un second planificateur de rappels.
    if !application.windows().is_empty() {
        return;
    }
    // Réglages persistants (illisibles : valeurs par défaut, fichier mis de côté).
    let settings = config::default_dir()
        .and_then(|d| config::load(&d).ok())
        .map(|(s, _)| s)
        .unwrap_or_default();
    let screen_w = gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_downcast::<gdk::Monitor>()
        .and_then(|m| u32::try_from(m.geometry().width()).ok());
    let detected = config::detect_panel(screen_w);
    let geo = config::resolve(&settings, overrides, detected);
    let radius_css = gtk4::CssProvider::new();
    let geo_css = gtk4::CssProvider::new();
    let glow_css = gtk4::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        let css = gtk4::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        for p in [&radius_css, &geo_css, &glow_css] {
            gtk4::style_context_add_provider_for_display(
                &display,
                p,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    }
    let vis = Rc::new(Visual {
        eq_on: Cell::new(false),
        ring_frac: Cell::new(0.0),
        ring_alert: Cell::new(false),
        dot_pulse: Cell::new(false),
        mode: Cell::new(RightMode::None),
        start: Instant::now(),
    });

    let window = gtk4::Window::builder()
        .application(application)
        .title("Islet")
        .decorated(false)
        .resizable(false)
        .build();
    window.add_css_class("islet");
    let layer = gtk4_layer_shell::is_supported();
    if layer {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some("islet"));
        window.set_anchor(Edge::Top, true);
        // Débogage / captures : décale la fenêtre de N px depuis la gauche
        // pour ne pas se superposer à une instance réelle déjà lancée.
        if let Some(dx) = std::env::var("ISLET_DEBUG_LEFT")
            .ok()
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|v| (0..=16_000).contains(v))
        {
            window.set_anchor(Edge::Left, true);
            window.set_margin(Edge::Left, dx);
        }
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    // Île : un Overlay dont la taille est animée ; les vues sont superposées.
    let island = gtk4::Overlay::new();
    island.add_css_class("island");
    island.set_overflow(gtk4::Overflow::Hidden);
    island.set_halign(gtk4::Align::Center);
    island.set_valign(gtk4::Align::Start);
    island.set_margin_start(SHADOW_SIDE);
    island.set_margin_end(SHADOW_SIDE);
    island.set_margin_bottom(SHADOW_BOTTOM);
    island.set_child(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));

    // --- vue fermée
    let closed = gtk4::Box::new(gtk4::Orientation::Horizontal, 9);
    closed.add_css_class("closed");
    closed.set_margin_start(13);
    closed.set_margin_end(13);
    let left_stack = gtk4::Stack::new();
    let left_icon = IconView::new(Icon::Music, 22, 18);
    let left_art = gtk4::Picture::new();
    left_art.set_content_fit(gtk4::ContentFit::Cover);
    left_art.set_can_shrink(true);
    left_art.set_hexpand(true);
    left_art.set_vexpand(true);
    // Boîte à taille fixe : la pochette (256 px naturels) ne doit pas gonfler la capsule.
    let art_clip = gtk4::Overlay::new();
    art_clip.add_css_class("art");
    art_clip.set_overflow(gtk4::Overflow::Hidden);
    art_clip.set_halign(gtk4::Align::Center);
    art_clip.set_valign(gtk4::Align::Center);
    art_clip.set_child(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));
    art_clip.add_overlay(&left_art);
    left_stack.add_named(&left_icon.area, Some("icon"));
    left_stack.add_named(&art_clip, Some("art"));
    left_stack.set_valign(gtk4::Align::Center);
    let idle_dot = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    idle_dot.add_css_class("idle-dot");
    idle_dot.set_hexpand(true);
    idle_dot.set_halign(gtk4::Align::Center);
    idle_dot.set_valign(gtk4::Align::Center);
    let center = gtk4::Label::new(None);
    center.add_css_class("center");
    center.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    center.set_max_width_chars(20);
    center.set_xalign(0.0);
    let right = gtk4::DrawingArea::new();
    right.set_content_width(20);
    right.set_content_height(20);
    {
        let v = Rc::clone(&vis);
        right.set_draw_func(move |area, cr, w, h| {
            let mut c = area.color();
            if v.ring_alert.get() {
                c = alert_color();
            }
            match v.mode.get() {
                RightMode::None => {}
                RightMode::Eq => {
                    draw_eq(cr, w, h, v.eq_on.get(), v.start.elapsed().as_secs_f64(), &c)
                }
                RightMode::Ring => draw_ring(cr, w, h, v.ring_frac.get(), &c),
                RightMode::Bar => draw_bar(cr, w, h, v.ring_frac.get(), &c),
                RightMode::Dot => draw_dot(
                    cr,
                    w,
                    h,
                    v.start.elapsed().as_secs_f64(),
                    v.dot_pulse.get(),
                    &c,
                ),
            }
        });
    }
    right.set_valign(gtk4::Align::Center);
    let fill = spacer();
    closed.append(&left_stack);
    closed.append(&center);
    closed.append(&fill);
    closed.append(&idle_dot);
    closed.append(&right);
    closed.set_halign(gtk4::Align::Fill);
    closed.set_valign(gtk4::Align::Center);

    // --- vue ouverte
    let open = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    open.set_size_request(OPEN_W as i32 - 48, 200);
    open.set_halign(gtk4::Align::Center);
    open.set_valign(gtk4::Align::Start);
    open.set_margin_start(24);
    open.set_margin_end(24);
    open.set_visible(false);
    let pages = gtk4::Stack::new();
    pages.set_vexpand(true);
    pages.set_vhomogeneous(false);
    pages.set_hhomogeneous(false);
    pages.set_transition_type(gtk4::StackTransitionType::Crossfade);
    pages.set_transition_duration(170);

    // En-tête : onglets à gauche, batterie + réglages à droite.
    let tabs_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    tabs_box.add_css_class("tabs");
    let (t_home, n_home) = header_tab(Icon::Home, "media");
    let (t_bell, n_bell) = header_tab(Icon::Bell, "notifs");
    let (t_timer, n_timer) = header_tab(Icon::Timer, "timer");
    let (t_notes, n_notes) = header_tab(Icon::Note, "notes");
    let (t_agenda, n_agenda) = header_tab(Icon::Calendar, "agenda");
    let (t_claude, n_claude) = header_tab(Icon::Sparkle, "claude");
    let badge = gtk4::Label::new(None);
    badge.add_css_class("badge");
    badge.set_valign(gtk4::Align::Center);
    badge.set_visible(false);
    tabs_box.append(&t_home);
    tabs_box.append(&t_bell);
    tabs_box.append(&badge);
    tabs_box.append(&t_timer);
    tabs_box.append(&t_notes);
    tabs_box.append(&t_agenda);
    tabs_box.append(&t_claude);
    let battery_label = label("", &["battery-text"]);
    battery_label.set_visible(false);
    let battery_icon = IconView::new(Icon::Battery(100, false), 28, 16);
    battery_icon.area.set_visible(false);
    battery_icon.area.add_css_class("battery-ico");
    let (gear, _) = icons::icon_button(Icon::Gear, 19, "gear");
    gear.set_tooltip_text(Some("Réglages"));
    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    header.append(&tabs_box);
    header.append(&spacer());
    header.append(&battery_label);
    header.append(&battery_icon.area);
    header.append(&gear);

    // Page lecture
    let big_art = gtk4::Picture::new();
    big_art.set_size_request(96, 96);
    big_art.set_content_fit(gtk4::ContentFit::Cover);
    big_art.set_can_shrink(true);
    let art_ph = IconView::new(Icon::Music, 36, 36);
    art_ph.area.add_css_class("art-ph");
    let art_ov = gtk4::Overlay::new();
    art_ov.set_child(Some(&big_art));
    art_ov.add_overlay(&art_ph.area);
    let art_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    art_box.add_css_class("art-big");
    art_box.set_overflow(gtk4::Overflow::Hidden);
    art_box.set_valign(gtk4::Align::Center);
    art_box.append(&art_ov);
    let title = label("", &["track-title"]);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(34);
    let artist = label("", &["track-artist"]);
    artist.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    artist.set_max_width_chars(36);
    let tcol = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    tcol.set_valign(gtk4::Align::Center);
    tcol.set_hexpand(true);
    tcol.append(&title);
    tcol.append(&artist);
    let eq_open = build_eq(&vis, 14, 14);
    eq_open.set_valign(gtk4::Align::Start);
    eq_open.set_margin_top(14);
    let top_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    top_row.append(&art_box);
    top_row.append(&tcol);
    top_row.append(&eq_open);

    let time_l = label("–:––", &["time"]);
    time_l.set_width_chars(5);
    let time_r = label("–:––", &["time"]);
    time_r.set_width_chars(5);
    time_r.set_xalign(1.0);
    let progress = gtk4::ProgressBar::new();
    progress.add_css_class("track");
    progress.set_hexpand(true);
    progress.set_valign(gtk4::Align::Center);
    let prog_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    prog_row.append(&time_l);
    prog_row.append(&progress);
    prog_row.append(&time_r);

    let (prev, _) = icons::icon_button(Icon::Prev, 22, "ctl");
    let (play_btn, play_icon) = icons::icon_button(Icon::Play, 26, "ctl");
    let (next, _) = icons::icon_button(Icon::Next, 22, "ctl");
    prev.set_tooltip_text(Some("Précédent"));
    play_btn.set_tooltip_text(Some("Lecture / pause"));
    next.set_tooltip_text(Some("Suivant"));
    let ctrl = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ctrl.append(&prev);
    ctrl.append(&play_btn);
    ctrl.append(&next);
    let (mute_btn, mute_icon) = icons::icon_button(Icon::Volume(3), 18, "mute");
    mute_btn.set_tooltip_text(Some("Couper le son"));
    let vol_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    vol_scale.set_size_request(150, -1);
    vol_scale.set_valign(gtk4::Align::Center);
    vol_scale.set_draw_value(false);
    let ctl_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    ctl_row.append(&ctrl);
    ctl_row.append(&spacer());
    ctl_row.append(&mute_btn);
    ctl_row.append(&vol_scale);
    let media_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    media_page.append(&top_row);
    media_page.append(&prog_row);
    media_page.append(&ctl_row);
    media_page.set_margin_bottom(18);
    pages.add_named(&media_page, Some("media"));

    // Page minuteur
    let timer_ring = build_ring(&vis, 148);
    let timer_label = label("00:00", &["ring-digits"]);
    timer_label.set_xalign(0.5);
    let timer_sub = label("", &["ring-sub"]);
    timer_sub.set_xalign(0.5);
    let digits = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    digits.set_valign(gtk4::Align::Center);
    digits.set_halign(gtk4::Align::Center);
    digits.append(&timer_label);
    digits.append(&timer_sub);
    let ring_overlay = gtk4::Overlay::new();
    ring_overlay.set_child(Some(&timer_ring));
    ring_overlay.add_overlay(&digits);
    ring_overlay.set_valign(gtk4::Align::Center);
    let presets = gtk4::FlowBox::new();
    presets.set_selection_mode(gtk4::SelectionMode::None);
    presets.set_min_children_per_line(4);
    presets.set_max_children_per_line(4);
    presets.set_homogeneous(true);
    presets.set_column_spacing(8);
    presets.set_row_spacing(8);
    let (pause_btn, pause_icon) = icons::icon_button(Icon::Pause, 20, "round");
    pause_btn.set_tooltip_text(Some("Pause / reprendre"));
    let (cancel_btn, _) = icons::icon_button(Icon::Close, 18, "round");
    cancel_btn.set_tooltip_text(Some("Annuler"));
    let plus_btn = gtk4::Button::with_label("+1 min");
    plus_btn.add_css_class("pill");
    plus_btn.set_valign(gtk4::Align::Center);
    let tctl = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    tctl.append(&pause_btn);
    tctl.append(&cancel_btn);
    tctl.append(&plus_btn);
    let tright = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    tright.set_hexpand(true);
    tright.set_valign(gtk4::Align::Center);
    tright.append(&tctl);
    tright.append(&presets);
    let timer_page = gtk4::Box::new(gtk4::Orientation::Horizontal, 28);
    timer_page.set_margin_start(6);
    timer_page.append(&ring_overlay);
    timer_page.append(&tright);
    timer_page.set_margin_bottom(18);
    pages.add_named(&timer_page, Some("timer"));

    // Page notes
    let notes_entry = gtk4::Entry::new();
    notes_entry.set_max_length(i32::try_from(notes::MAX_NOTE_CHARS).unwrap_or(2000));
    notes_entry.set_placeholder_text(Some("Nouvelle note…"));
    notes_entry.set_hexpand(true);
    let (add_btn, _) = icons::icon_button(Icon::Plus, 18, "accent");
    add_btn.set_tooltip_text(Some("Ajouter la note"));
    let notes_count = label("0", &["count"]);
    notes_count.set_xalign(0.5);
    notes_count.set_valign(gtk4::Align::Center);
    let nhead = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    nhead.append(&label("Notes", &["heading"]));
    nhead.append(&notes_count);
    notes_entry.set_margin_start(14);
    nhead.append(&notes_entry);
    nhead.append(&add_btn);
    let notes_list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let nscroll = gtk4::ScrolledWindow::new();
    nscroll.set_child(Some(&notes_list));
    nscroll.set_vexpand(true);
    nscroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let notes_msg = label("", &["dim", "small"]);
    notes_msg.set_visible(false);
    let notes_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    notes_page.append(&nhead);
    notes_page.append(&nscroll);
    notes_page.append(&notes_msg);
    pages.add_named(&notes_page, Some("notes"));

    // Page notifications
    let notif_count = label("0", &["count"]);
    notif_count.set_xalign(0.5);
    notif_count.set_valign(gtk4::Align::Center);
    let clear_btn = gtk4::Button::with_label("Tout effacer");
    clear_btn.add_css_class("pill");
    let nh = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    nh.append(&label("Notifications", &["heading"]));
    nh.append(&notif_count);
    nh.append(&spacer());
    nh.append(&clear_btn);
    let notif_list = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let nlscroll = gtk4::ScrolledWindow::new();
    nlscroll.set_child(Some(&notif_list));
    nlscroll.set_vexpand(true);
    nlscroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Never);
    let notif_status = label("", &["dim", "small"]);
    notif_status.set_wrap(true);
    notif_status.set_visible(false);
    let notif_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    notif_page.append(&nh);
    notif_page.append(&nlscroll);
    notif_page.append(&notif_status);
    pages.add_named(&notif_page, Some("notifs"));

    // Page réglages
    // Interrupteur dessiné maison (le rendu des GtkSwitch dépend trop du thème).
    let autostart_switch = gtk4::ToggleButton::new();
    autostart_switch.add_css_class("sw");
    autostart_switch.set_valign(gtk4::Align::Center);
    let knob_on = Rc::new(Cell::new(autostart::is_enabled()));
    autostart_switch.set_active(knob_on.get());
    let knob = gtk4::DrawingArea::new();
    knob.set_content_width(52);
    knob.set_content_height(30);
    {
        let on = Rc::clone(&knob_on);
        knob.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let r = h / 2.0 - 3.0;
            let x = if on.get() { w - r - 3.0 } else { r + 3.0 };
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            cr.arc(x, h / 2.0, r, 0.0, TAU);
            let _ = cr.fill();
        });
    }
    autostart_switch.set_child(Some(&knob));
    let arow = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let alabel = label("Lancer Islet à l'ouverture de session", &["card-title"]);
    alabel.set_hexpand(true);
    arow.append(&alabel);
    arow.append(&autostart_switch);
    let set_status = label("", &["dim", "small"]);
    set_status.set_wrap(true);
    let mode = label(
        if layer {
            "Affichage : layer-shell Wayland. Thème : suit le système."
        } else {
            "Affichage : fenêtre simple (layer-shell indisponible). Thème : suit le système."
        },
        &["dim", "small"],
    );
    mode.set_wrap(true);
    let ag_widgets = agenda::build_widgets(&settings, detected);
    let cl_widgets = claude::build_widgets(settings.claude_mode);
    let sgroup = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    sgroup.add_css_class("card");
    sgroup.append(&label("Général", &["card-app"]));
    sgroup.append(&arow);
    sgroup.append(&mode);
    let quit_btn = gtk4::Button::with_label("Quitter Islet");
    quit_btn.add_css_class("pill");
    quit_btn.add_css_class("dangerpill");
    let srow = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    set_status.set_hexpand(true);
    srow.append(&label("Réglages", &["heading"]));
    srow.append(&set_status);
    srow.append(&quit_btn);
    let sbody = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    sbody.append(&sgroup);
    sbody.append(&ag_widgets.settings.panel_card);
    sbody.append(&ag_widgets.settings.reminder_card);
    sbody.append(&cl_widgets.settings_card);
    sbody.set_margin_end(6);
    let sscroll = gtk4::ScrolledWindow::new();
    sscroll.set_child(Some(&sbody));
    sscroll.set_vexpand(true);
    sscroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let set_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    set_page.append(&srow);
    set_page.append(&sscroll);
    set_page.set_margin_bottom(14);
    pages.add_named(&set_page, Some("settings"));
    pages.add_named(&cl_widgets.root, Some("claude"));
    ag_widgets.root.set_margin_bottom(14);
    pages.add_named(&ag_widgets.root, Some("agenda"));
    ag_widgets.alert_page.set_margin_bottom(14);
    pages.add_named(&ag_widgets.alert_page, Some("alert"));

    open.append(&header);
    open.append(&pages);

    island.add_overlay(&closed);
    island.add_overlay(&open);
    island.set_measure_overlay(&closed, false);
    island.set_measure_overlay(&open, false);
    island.set_clip_overlay(&open, true);
    window.set_child(Some(&island));
    apply_theme(&island);

    for i in [1u32, 3, 5, 10, 15, 20, 25, 45] {
        let b = gtk4::Button::with_label(&format!("{i} min"));
        b.add_css_class("preset");
        presets.insert(&b, -1);
    }

    // Stockage des notes
    let (store, notes_msg_text) = match notes::default_dir().map(|d| NoteStore::open(&d)) {
        Some(Ok((s, notes::LoadOutcome::Quarantined(p)))) => (
            Some(s),
            format!("Fichier de notes illisible, sauvegardé : {}", p.display()),
        ),
        Some(Ok((s, _))) => (Some(s), String::new()),
        Some(Err(e)) => (None, format!("Notes indisponibles ({}).", e.kind())),
        None => (
            None,
            "Notes indisponibles (dossier de données introuvable).".into(),
        ),
    };

    // Agenda et journal des rappels
    let (agenda_store, ledger, agenda_msg) = match crate::agenda::default_dir() {
        None => (
            None,
            None,
            "Agenda indisponible (dossier de données introuvable).".to_string(),
        ),
        Some(d) => {
            let (st, m1) = match crate::agenda::AgendaStore::open(&d) {
                Ok((s, crate::store::LoadOutcome::Quarantined(p))) => (
                    Some(s),
                    format!("Agenda illisible, sauvegardé : {}", p.display()),
                ),
                Ok((s, crate::store::LoadOutcome::Repaired(p))) => (
                    Some(s),
                    format!(
                        "Agenda réparé (éléments invalides écartés), original : {}",
                        p.display()
                    ),
                ),
                Ok((s, _)) => (Some(s), String::new()),
                Err(e) => (None, format!("Agenda indisponible ({}).", e.kind())),
            };
            let ledger = crate::reminders::Ledger::open(&d).ok().map(|(l, _)| l);
            (st, ledger, m1)
        }
    };

    let (cl_tx, cl_rx) = async_channel::bounded::<(u64, crate::claude_proc::Event)>(256);
    let (tx, rx) = async_channel::bounded::<Event>(256);
    let handle = backend::spawn(tx);
    {
        // Le process quitte sans détruire les threads : tuer `pactl` ici.
        let pactl = handle.pactl_guard();
        application.connect_shutdown(move |_| pactl.kill());
    }

    let tab_buttons: Vec<(&'static str, gtk4::Button)> = vec![
        (n_home, t_home),
        (n_bell, t_bell),
        (n_timer, t_timer),
        (n_notes, t_notes),
        (n_agenda, t_agenda),
        (n_claude, t_claude),
        ("settings", gear.clone()),
    ];
    let w = Widgets {
        window: window.clone(),
        island: island.clone(),
        closed,
        open,
        left_stack,
        left_icon,
        left_art,
        idle_dot,
        fill: fill.clone(),
        center,
        right,
        big_art,
        art_ph,
        eq_open,
        title,
        artist,
        play_icon,
        vol_scale: vol_scale.clone(),
        mute_icon,
        time_l,
        time_r,
        progress,
        battery_label,
        battery_icon,
        badge,
        tabs: tab_buttons,
        pages,
        timer_ring,
        timer_label,
        timer_sub,
        pause_btn: pause_btn.clone(),
        pause_icon,
        notes_entry: notes_entry.clone(),
        notes_list,
        notes_count,
        notes_msg,
        ag: ag_widgets,
        cl: cl_widgets,
        notif_list,
        notif_count,
        notif_status,
        set_status: set_status.clone(),
        radius_css,
        geo_css,
        glow_css,
    };
    let app = Rc::new(App {
        st: RefCell::new(State {
            media: None,
            media_pos: None,
            volume: None,
            battery: None,
            notifs: NotifStore::default(),
            notif_server: None,
            timer: Timer::new(),
            last_timer_tick: crate::timer::boottime(),
            notes: store,
            notes_msg: notes_msg_text,
            flash: None,
            art_key: None,
            expanded: false,
            hover_gen: 0,
            size: idle_size(&geo),
            open_t: 0.0,
            anim: None,
            animating: false,
            housekeeping: false,
            vol_pending: None,
            vol_scheduled: false,
            demo: false,
            demo_no_media: false,
            geo,
            settings: settings.clone(),
            overrides,
            detected,
            ag: agenda::AgendaState::new(agenda_store, ledger, agenda_msg),
            cl: claude::ClaudeState::new(cl_tx),
            inside: false,
            page: "media",
        }),
        w,
        vis,
        backend: handle,
    });
    app.apply_geometry();
    app.apply_size(idle_size(&geo), 0.0);
    app.show_page("media");
    app.rebuild_notes();
    app.rebuild_notifs();
    app.rebuild_agenda();
    app.rebuild_alerts();
    app.connect_agenda();
    app.connect_claude();
    {
        // Le process quitte sans détruire les threads : tuer `claude` ici.
        let g = app.st.borrow().cl.runner.guard();
        application.connect_shutdown(move |_| g.kill());
    }
    app.refresh();
    {
        // La région d'entrée n'existe qu'une fois la surface créée.
        let a = Rc::clone(&app);
        window.connect_map(move |_| {
            let (size, open_t) = {
                let st = a.st.borrow();
                (st.size, st.open_t)
            };
            a.apply_size(size, open_t);
        });
    }
    // Débogage uniquement : voir `App::enter_demo`. Sans effet si non défini.
    {
        let dbg_open = std::env::var("ISLET_DEBUG_OPEN").ok();
        let dbg_closed = std::env::var("ISLET_DEBUG_CLOSED").ok();
        if dbg_open.is_some() || dbg_closed.is_some() {
            app.enter_demo(dbg_open.as_deref(), dbg_closed.as_deref());
        }
    }

    // --- signaux
    {
        let a = Rc::clone(&app);
        glib::spawn_future_local(async move {
            while let Ok(ev) = rx.recv().await {
                a.on_event(ev);
            }
        });
    }
    {
        let a = Rc::clone(&app);
        glib::spawn_future_local(async move {
            while let Ok((g, ev)) = cl_rx.recv().await {
                a.on_claude_event(g, ev);
            }
        });
    }
    for (name, btn) in app.w.tabs.clone() {
        let a = Rc::clone(&app);
        btn.connect_clicked(move |_| a.show_page(name));
    }
    {
        let motion = gtk4::EventControllerMotion::new();
        let a = Rc::clone(&app);
        motion.connect_enter(move |_, _, _| {
            a.st.borrow_mut().inside = true;
            a.schedule_hover(true);
        });
        let a = Rc::clone(&app);
        motion.connect_leave(move |_| {
            a.st.borrow_mut().inside = false;
            a.schedule_hover(false);
        });
        island.add_controller(motion);
        let click = gtk4::GestureClick::new();
        let a = Rc::clone(&app);
        click.connect_released(move |_, _, _, _| {
            if a.st.borrow().demo {
                return;
            }
            let ex = {
                // Un seul emprunt : `borrow_mut()` + `borrow()` dans la même
                // instruction panique (RefCell déjà emprunté).
                let mut st = a.st.borrow_mut();
                st.hover_gen = st.hover_gen.wrapping_add(1);
                st.expanded
            };
            a.set_expanded(!ex);
        });
        // Phase « bubble » : les boutons enfants gardent la priorité.
        island.add_controller(click);
        let keys = gtk4::EventControllerKey::new();
        let a = Rc::clone(&app);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                a.set_expanded(false);
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        window.add_controller(keys);
    }
    {
        let a = Rc::clone(&app);
        play_btn.connect_clicked(move |_| a.backend.send(Command::PlayPause));
        let a = Rc::clone(&app);
        next.connect_clicked(move |_| a.backend.send(Command::Next));
        let a = Rc::clone(&app);
        prev.connect_clicked(move |_| a.backend.send(Command::Previous));
        let a = Rc::clone(&app);
        mute_btn.connect_clicked(move |_| a.backend.send(Command::ToggleMute));
        let a = Rc::clone(&app);
        vol_scale.connect_change_value(move |_, _, v| {
            // Valeur bornée avant tout usage ; envoi regroupé (anti-rafale).
            let pct = if v.is_finite() {
                v.clamp(0.0, 100.0).round() as u8
            } else {
                0
            };
            let schedule = {
                let mut st = a.st.borrow_mut();
                st.vol_pending = Some(pct);
                !std::mem::replace(&mut st.vol_scheduled, true)
            };
            if schedule {
                let a2 = Rc::clone(&a);
                glib::timeout_add_local_once(Duration::from_millis(80), move || {
                    let p = {
                        let mut st = a2.st.borrow_mut();
                        st.vol_scheduled = false;
                        st.vol_pending.take()
                    };
                    if let Some(p) = p {
                        a2.backend.send(Command::SetVolume(p));
                    }
                });
            }
            glib::Propagation::Proceed
        });
    }
    {
        let mut child = presets.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if let Some(fc) = c.downcast_ref::<gtk4::FlowBoxChild>()
                && let Some(btn) = fc.child().and_downcast::<gtk4::Button>()
                && let Some(min) = btn.label().and_then(|l| {
                    l.split_whitespace()
                        .next()
                        .and_then(|n| n.parse::<u32>().ok())
                })
            {
                let a = Rc::clone(&app);
                btn.connect_clicked(move |_| {
                    {
                        let mut st = a.st.borrow_mut();
                        st.last_timer_tick = crate::timer::boottime();
                        let _ = st.timer.start_minutes(min);
                    }
                    a.refresh();
                });
            }
        }
        let a = Rc::clone(&app);
        plus_btn.connect_clicked(move |_| {
            {
                let mut st = a.st.borrow_mut();
                if matches!(st.timer.status(), Status::Idle | Status::Finished) {
                    st.last_timer_tick = crate::timer::boottime();
                }
                st.timer.add_minute();
            }
            a.refresh();
        });
        let a = Rc::clone(&app);
        pause_btn.connect_clicked(move |_| {
            {
                let mut st = a.st.borrow_mut();
                st.last_timer_tick = crate::timer::boottime();
                st.timer.toggle_pause();
            }
            a.refresh();
        });
        let a = Rc::clone(&app);
        cancel_btn.connect_clicked(move |_| {
            a.st.borrow_mut().timer.reset();
            a.refresh();
        });
    }
    {
        let a = Rc::clone(&app);
        add_btn.connect_clicked(move |_| a.add_note());
        let a = Rc::clone(&app);
        notes_entry.connect_activate(move |_| a.add_note());
        let a = Rc::clone(&app);
        clear_btn.connect_clicked(move |_| {
            a.st.borrow_mut().notifs.clear();
            a.rebuild_notifs();
            a.refresh();
        });
        let a = Rc::clone(&app);
        let busy = Rc::new(Cell::new(false));
        autostart_switch.connect_toggled(move |sw| {
            if busy.replace(true) {
                return;
            }
            let on = sw.is_active();
            match autostart::set_enabled(on) {
                Ok(()) => a.w.set_status.set_text(""),
                Err(e) => {
                    a.w.set_status.set_text(&format!("Échec : {}", e.kind()));
                    sw.set_active(!on);
                }
            }
            knob_on.set(sw.is_active());
            knob.queue_draw();
            busy.set(false);
        });
        let application = application.clone();
        quit_btn.connect_clicked(move |_| application.quit());
    }
    if let Some(settings) = gtk4::Settings::default() {
        for prop in [
            "gtk-interface-color-scheme",
            "gtk-application-prefer-dark-theme",
            "gtk-theme-name",
        ] {
            if settings.find_property(prop).is_some() {
                let isl = island.clone();
                settings.connect_notify_local(Some(prop), move |_, _| apply_theme(&isl));
            }
        }
    }
    window.present();
    agenda::start_scheduler(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_levels_stay_subtle() {
        for i in 0..3 {
            for k in 0..400 {
                let l = eq_level(i, true, f64::from(k) * 0.05);
                assert!((0.29..=0.71).contains(&l), "niveau {l}");
            }
            assert!((eq_level(i, false, 3.0) - 0.30).abs() < 1e-9);
        }
    }

    #[test]
    fn spring_starts_at_zero_ends_at_one_with_small_overshoot() {
        assert!(spring_open(0.0).abs() < 1e-9);
        assert!((spring_open(1.0) - 1.0).abs() < 1e-9);
        assert!((spring_open(0.999) - 1.0).abs() < 0.01);
        let peak = (0..=100)
            .map(|i| spring_open(f64::from(i) / 100.0))
            .fold(0.0_f64, f64::max);
        assert!(peak > 1.0 && peak < 1.06, "dépassement inattendu : {peak}");
    }

    #[test]
    fn settle_is_monotonic_without_overshoot() {
        let mut prev = 0.0;
        for i in 0..=100 {
            let v = settle_close(f64::from(i) / 100.0);
            assert!(v >= prev && v <= 1.0);
            prev = v;
        }
    }

    #[test]
    fn mmss_formats() {
        assert_eq!(fmt_mmss(0), "0:00");
        assert_eq!(fmt_mmss(96), "1:36");
        assert_eq!(fmt_mmss(3600), "60:00");
    }
}
