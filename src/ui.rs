//! Interface GTK4 : île fermée (compacte) et ouverte, animations, pages.

use crate::autostart;
use crate::backend::{self, Command, Event, Handle, MediaInfo};
use crate::battery::{Battery, ChargeState};
use crate::notes::{self, NoteStore};
use crate::notifications::NotifStore;
use crate::sanitize::{escape_markup, parse_art_url};
use crate::timer::{Status, Timer};
use crate::volume::VolumeState;
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const CLOSED_H: f64 = 34.0;
const IDLE_W: f64 = 130.0;
const IDLE_H: f64 = 26.0;
const ACTIVE_W: f64 = 250.0;
const OPEN_W: f64 = 500.0;
const OPEN_H: f64 = 230.0;
const ANIM: Duration = Duration::from_millis(260);
const HOVER_OPEN_MS: u64 = 140;
const HOVER_CLOSE_MS: u64 = 450;

#[derive(Clone, Debug, PartialEq)]
enum Flash {
    Notification(String),
    Volume,
    Plug,
    TimerDone,
}

struct Anim {
    from: (f64, f64),
    to: (f64, f64),
    from_open: f64,
    to_open: f64,
    start: Instant,
}

struct State {
    media: Option<MediaInfo>,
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
}

struct Widgets {
    window: gtk4::Window,
    island: gtk4::Overlay,
    closed: gtk4::Box,
    open: gtk4::Box,
    left_stack: gtk4::Stack,
    left_icon: gtk4::Image,
    left_art: gtk4::Picture,
    center: gtk4::Label,
    right: gtk4::DrawingArea,
    big_art: gtk4::Picture,
    title: gtk4::Label,
    artist: gtk4::Label,
    play_btn: gtk4::Button,
    vol_scale: gtk4::Scale,
    vol_label: gtk4::Label,
    mute_btn: gtk4::Button,
    battery_label: gtk4::Label,
    timer_ring: gtk4::DrawingArea,
    timer_label: gtk4::Label,
    pause_btn: gtk4::Button,
    notes_entry: gtk4::Entry,
    notes_list: gtk4::ListBox,
    notes_msg: gtk4::Label,
    notif_list: gtk4::ListBox,
    notif_status: gtk4::Label,
    set_status: gtk4::Label,
}

struct Visual {
    eq_on: Cell<bool>,
    ring_frac: Cell<f64>,
    ring_alert: Cell<bool>,
    ring_visible: Cell<bool>,
    start: Instant,
}

struct App {
    st: RefCell<State>,
    w: Widgets,
    vis: Rc<Visual>,
    backend: Handle,
    layer: bool,
}

fn ease_out_cubic(p: f64) -> f64 {
    1.0 - (1.0 - p).powi(3)
}

fn ease_out_back(p: f64) -> f64 {
    let c1 = 1.2;
    let c3 = c1 + 1.0;
    1.0 + c3 * (p - 1.0).powi(3) + c1 * (p - 1.0).powi(2)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn icon_btn(icon: &str) -> gtk4::Button {
    let b = gtk4::Button::from_icon_name(icon);
    b.add_css_class("flat");
    b
}

fn dim_label(text: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.add_css_class("dim");
    l.set_xalign(0.0);
    l
}

fn is_dark() -> bool {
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

fn draw_ring(cr: &gtk4::cairo::Context, w: i32, h: i32, frac: f64, color: gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    let r = (w.min(h) / 2.0 - 2.0).max(1.0);
    let (cx, cy) = (w / 2.0, h / 2.0);
    cr.set_line_width(3.0);
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        0.25,
    );
    cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
    let _ = cr.stroke();
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
    let a0 = -std::f64::consts::FRAC_PI_2;
    cr.arc(
        cx,
        cy,
        r,
        a0,
        a0 + std::f64::consts::TAU * frac.clamp(0.0, 1.0),
    );
    let _ = cr.stroke();
}

fn draw_eq(cr: &gtk4::cairo::Context, w: i32, h: i32, playing: bool, t: f64, color: gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    cr.set_source_rgba(
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
    let bars = 4;
    let gap = 2.0;
    let bw = ((w - gap * f64::from(bars - 1)) / f64::from(bars)).max(1.0);
    for i in 0..bars {
        let phase = f64::from(i) * 1.7;
        let level = if playing {
            0.25 + 0.75 * ((t * (5.0 + f64::from(i)) + phase).sin() * 0.5 + 0.5)
        } else {
            0.2
        };
        let bh = (h * level).max(2.0);
        let x = f64::from(i) * (bw + gap);
        cr.rectangle(x, h - bh, bw, bh);
        let _ = cr.fill();
    }
}

fn volume_icon(v: VolumeState) -> &'static str {
    if v.muted || v.percent == 0 {
        "audio-volume-muted-symbolic"
    } else if v.percent < 34 {
        "audio-volume-low-symbolic"
    } else if v.percent < 67 {
        "audio-volume-medium-symbolic"
    } else {
        "audio-volume-high-symbolic"
    }
}

fn battery_icon(b: Battery) -> &'static str {
    match b.state {
        ChargeState::Charging => "battery-full-charging-symbolic",
        ChargeState::Full => "battery-full-charged-symbolic",
        _ if b.percent <= 15 => "battery-caution-symbolic",
        _ if b.percent <= 40 => "battery-low-symbolic",
        _ => "battery-good-symbolic",
    }
}

impl App {
    fn live_flash(&self) -> Option<Flash> {
        let st = self.st.borrow();
        st.flash
            .as_ref()
            .filter(|(_, until)| *until > Instant::now())
            .map(|(f, _)| f.clone())
    }

    fn set_flash(self: &Rc<Self>, f: Flash, secs: u64) {
        self.st.borrow_mut().flash = Some((f, Instant::now() + Duration::from_secs(secs)));
        self.refresh();
        ensure_housekeeping(self);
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

        // Contenu fermé
        let (icon, text, ring, alert): (Option<String>, String, Option<f64>, bool) = match &flash {
            Some(Flash::Notification(s)) => (
                Some("preferences-system-notifications-symbolic".into()),
                s.clone(),
                None,
                false,
            ),
            Some(Flash::TimerDone) => (
                Some("alarm-symbolic".into()),
                "Terminé".into(),
                Some(0.0),
                true,
            ),
            Some(Flash::Volume) => match st.volume {
                Some(v) => (
                    Some(volume_icon(v).into()),
                    if v.muted {
                        "Muet".into()
                    } else {
                        format!("{} %", v.percent)
                    },
                    Some(f64::from(v.percent.min(100)) / 100.0),
                    false,
                ),
                None => (None, String::new(), None, false),
            },
            Some(Flash::Plug) => match st.battery {
                Some(b) => (
                    Some(battery_icon(b).into()),
                    format!("{} %", b.percent),
                    Some(f64::from(b.percent) / 100.0),
                    b.is_low(),
                ),
                None => (None, String::new(), None, false),
            },
            None if timer_active => (
                Some("alarm-symbolic".into()),
                st.timer.label(),
                Some(st.timer.fraction_left()),
                false,
            ),
            None => (None, String::new(), None, false),
        };
        let show_media = flash.is_none() && !timer_active && has_media;
        let activity = icon.is_some() || show_media;
        if let Some(i) = &icon {
            w.left_icon.set_icon_name(Some(i));
            w.left_stack.set_visible_child_name("icon");
        } else if show_media {
            w.left_stack
                .set_visible_child_name(if st.art_key.is_some() { "art" } else { "icon" });
            if st.art_key.is_none() {
                w.left_icon.set_icon_name(Some("audio-x-generic-symbolic"));
            }
        }
        w.left_stack.set_visible(activity);
        w.center.set_text(&text);
        w.center.set_visible(!text.is_empty());
        vis.eq_on.set(show_media && playing);
        vis.ring_frac.set(ring.unwrap_or(0.0));
        vis.ring_alert.set(alert);
        vis.ring_visible.set(ring.is_some() || show_media);
        w.right.set_visible(ring.is_some() || show_media);
        w.right.queue_draw();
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
                w.play_btn.set_icon_name(if m.playing {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                });
            }
            None => {
                w.title.set_text("Aucune lecture en cours");
                w.artist.set_text("");
                w.play_btn.set_icon_name("media-playback-start-symbolic");
            }
        }
        match st.volume {
            Some(v) => {
                w.vol_scale.set_sensitive(true);
                w.mute_btn.set_icon_name(volume_icon(v));
                w.vol_label.set_text(&if v.muted {
                    "Muet".to_string()
                } else {
                    format!("{} %", v.percent)
                });
                if (w.vol_scale.value() - f64::from(v.percent.min(100))).abs() > 0.5 {
                    w.vol_scale.set_value(f64::from(v.percent.min(100)));
                }
            }
            None => {
                w.vol_scale.set_sensitive(false);
                w.vol_label.set_text("Volume indisponible");
            }
        }
        match st.battery {
            Some(b) => w.battery_label.set_text(&format!(
                "Batterie {} %{}",
                b.percent,
                if b.state == ChargeState::Charging {
                    " (en charge)"
                } else {
                    ""
                }
            )),
            None => w.battery_label.set_text(""),
        }
        w.timer_label.set_text(&match st.timer.status() {
            Status::Idle => "—".to_string(),
            Status::Finished => "Terminé".to_string(),
            _ => st.timer.label(),
        });
        w.pause_btn
            .set_label(if st.timer.status() == Status::Paused {
                "Reprendre"
            } else {
                "Pause"
            });
        w.pause_btn.set_sensitive(matches!(
            st.timer.status(),
            Status::Running | Status::Paused
        ));
        w.notes_msg.set_text(&st.notes_msg);
        w.notif_status.set_text(match st.notif_server {
            Some(true) => "Serveur de notifications actif.",
            Some(false) => {
                "Serveur inactif : un autre démon de notifications est en cours d'exécution."
            }
            None => "",
        });
        let target = if st.expanded {
            (OPEN_W, OPEN_H)
        } else if activity {
            (ACTIVE_W, CLOSED_H)
        } else {
            (IDLE_W, IDLE_H)
        };
        let expanded = st.expanded;
        let cur_target = st.anim.as_ref().map_or(st.size, |a| a.to);
        drop(st);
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
            let p = (a.start.elapsed().as_secs_f64() / ANIM.as_secs_f64()).clamp(0.0, 1.0);
            let e = if a.to_open > a.from_open {
                ease_out_back(p)
            } else {
                ease_out_cubic(p)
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

    fn apply_size(&self, size: (f64, f64), open_t: f64) {
        let w = &self.w;
        // Tailles entières ; bornées par construction.
        w.island
            .set_size_request(size.0.round() as i32, size.1.round() as i32);
        w.closed.set_opacity((1.0 - open_t * 2.0).clamp(0.0, 1.0));
        w.closed.set_visible(open_t < 0.5);
        w.open.set_opacity(((open_t - 0.4) * 2.5).clamp(0.0, 1.0));
        w.open.set_visible(open_t > 0.4);
    }

    fn set_expanded(self: &Rc<Self>, v: bool) {
        {
            let mut st = self.st.borrow_mut();
            if st.expanded == v {
                return;
            }
            st.expanded = v;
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
            if !open && app.w.notes_entry.has_focus() {
                return;
            }
            app.set_expanded(open);
        });
    }

    fn on_event(self: &Rc<Self>, ev: Event) {
        match ev {
            Event::Media(m) => {
                let url = m.as_ref().and_then(|m| m.art_url.clone());
                let changed_art = self.st.borrow().art_key != url;
                {
                    let mut st = self.st.borrow_mut();
                    st.media = m;
                    if changed_art {
                        st.art_key = None;
                    }
                }
                if changed_art {
                    self.w.left_art.set_paintable(None::<&gdk::Paintable>);
                    self.w.big_art.set_paintable(None::<&gdk::Paintable>);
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
                    self.st.borrow_mut().art_key = Some(key);
                    self.refresh();
                }
            }
            Event::Volume(v) => {
                let first = self.st.borrow().volume.is_none();
                self.st.borrow_mut().volume = Some(v);
                if first {
                    self.refresh();
                } else {
                    self.set_flash(Flash::Volume, 2);
                }
            }
            Event::Battery(b) => {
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
        for n in items {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let l = gtk4::Label::new(None);
            // Le contenu non fiable est échappé avant d'entrer dans le balisage Pango.
            l.set_markup(&format!(
                "<b>{}</b>  <small>{}</small>\n{}",
                escape_markup(&n.summary),
                escape_markup(&n.app),
                escape_markup(&n.body)
            ));
            l.set_xalign(0.0);
            l.set_hexpand(true);
            l.set_wrap(true);
            l.set_lines(3);
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            let x = icon_btn("window-close-symbolic");
            let app = Rc::clone(self);
            let id = n.id;
            x.connect_clicked(move |_| {
                app.st.borrow_mut().notifs.dismiss(id);
                app.rebuild_notifs();
            });
            row.append(&l);
            row.append(&x);
            list.append(&row);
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
        for n in items {
            let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let l = gtk4::Label::new(Some(&n.text)); // texte brut, pas de balisage
            l.set_xalign(0.0);
            l.set_hexpand(true);
            l.set_wrap(true);
            l.set_lines(2);
            l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            l.set_selectable(false);
            let x = icon_btn("edit-delete-symbolic");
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
            });
            app.set_flash(Flash::TimerDone, 10);
        } else if flash_expired {
            app.refresh();
        }
        // Rafraîchit texte du minuteur / animation de l'égaliseur.
        if app.st.borrow().timer.status() == Status::Running {
            app.refresh();
        }
        app.w.right.queue_draw();
        app.w.timer_ring.queue_draw();
        if need || app.st.borrow().flash.is_some() {
            glib::ControlFlow::Continue
        } else {
            app.st.borrow_mut().housekeeping = false;
            glib::ControlFlow::Break
        }
    });
}

fn build_ring(vis: &Rc<Visual>, size: i32, only_if_visible: bool) -> gtk4::DrawingArea {
    let a = gtk4::DrawingArea::new();
    a.set_content_width(size);
    a.set_content_height(size);
    let v = Rc::clone(vis);
    a.set_draw_func(move |area, cr, w, h| {
        let mut c = area.color();
        if v.ring_alert.get() {
            c = gdk::RGBA::new(1.0, 0.27, 0.23, 1.0);
        }
        if !only_if_visible || v.ring_visible.get() {
            draw_ring(cr, w, h, v.ring_frac.get(), c);
        }
    });
    a
}

pub fn build(application: &gtk4::Application) {
    if let Some(display) = gdk::Display::default() {
        let css = gtk4::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk4::style_context_add_provider_for_display(
            &display,
            &css,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    let vis = Rc::new(Visual {
        eq_on: Cell::new(false),
        ring_frac: Cell::new(0.0),
        ring_alert: Cell::new(false),
        ring_visible: Cell::new(false),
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
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::OnDemand);
    }

    // Île : un Overlay dont la taille est animée ; les vues sont superposées.
    let island = gtk4::Overlay::new();
    island.add_css_class("island");
    island.set_overflow(gtk4::Overflow::Hidden);
    island.set_halign(gtk4::Align::Center);
    island.set_valign(gtk4::Align::Start);
    island.set_child(Some(&gtk4::Box::new(gtk4::Orientation::Horizontal, 0)));

    // --- vue fermée
    let closed = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    closed.set_margin_start(14);
    closed.set_margin_end(14);
    closed.set_valign(gtk4::Align::Center);
    let left_stack = gtk4::Stack::new();
    let left_icon = gtk4::Image::from_icon_name("audio-x-generic-symbolic");
    left_icon.set_pixel_size(16);
    let left_art = gtk4::Picture::new();
    left_art.set_content_fit(gtk4::ContentFit::Cover);
    left_art.set_size_request(22, 22);
    left_art.set_can_shrink(true);
    left_art.add_css_class("art");
    left_art.set_overflow(gtk4::Overflow::Hidden);
    left_stack.add_named(&left_icon, Some("icon"));
    left_stack.add_named(&left_art, Some("art"));
    let center = gtk4::Label::new(None);
    center.set_hexpand(true);
    center.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    center.set_max_width_chars(18);
    let right = gtk4::DrawingArea::new();
    right.set_content_width(18);
    right.set_content_height(18);
    {
        let v = Rc::clone(&vis);
        right.set_draw_func(move |area, cr, w, h| {
            let mut c = area.color();
            if v.ring_alert.get() {
                c = gdk::RGBA::new(1.0, 0.27, 0.23, 1.0);
            }
            if !v.ring_visible.get() {
                return;
            }
            if v.eq_on.get() || v.ring_frac.get() == 0.0 && !v.ring_alert.get() {
                draw_eq(cr, w, h, v.eq_on.get(), v.start.elapsed().as_secs_f64(), c);
            } else {
                draw_ring(cr, w, h, v.ring_frac.get(), c);
            }
        });
    }
    let spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    left_stack.set_valign(gtk4::Align::Center);
    right.set_valign(gtk4::Align::Center);
    closed.append(&left_stack);
    closed.append(&center);
    closed.append(&spacer);
    closed.append(&right);
    closed.set_halign(gtk4::Align::Fill);
    closed.set_valign(gtk4::Align::Center);

    // --- vue ouverte
    let open = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    open.set_size_request(OPEN_W as i32, OPEN_H as i32);
    open.set_halign(gtk4::Align::Center);
    open.set_valign(gtk4::Align::Start);
    open.set_margin_top(14);
    open.set_margin_bottom(14);
    open.set_margin_start(20);
    open.set_margin_end(20);
    open.set_visible(false);
    let pages = gtk4::Stack::new();
    pages.set_vexpand(true);
    let switcher = gtk4::StackSwitcher::new();
    switcher.set_stack(Some(&pages));
    switcher.set_halign(gtk4::Align::Center);

    // Page lecture
    let big_art = gtk4::Picture::new();
    big_art.set_size_request(96, 96);
    big_art.set_content_fit(gtk4::ContentFit::Cover);
    big_art.set_can_shrink(true);
    big_art.set_overflow(gtk4::Overflow::Hidden);
    big_art.add_css_class("art-big");
    big_art.set_valign(gtk4::Align::Start);
    let title = gtk4::Label::new(None);
    title.add_css_class("title");
    title.set_xalign(0.0);
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(30);
    let artist = dim_label("");
    artist.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    artist.set_max_width_chars(30);
    let prev = icon_btn("media-seek-backward-symbolic");
    let play_btn = icon_btn("media-playback-start-symbolic");
    let next = icon_btn("media-seek-forward-symbolic");
    let ctrl = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    ctrl.append(&prev);
    ctrl.append(&play_btn);
    ctrl.append(&next);
    let mute_btn = icon_btn("audio-volume-high-symbolic");
    let vol_scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 100.0, 1.0);
    vol_scale.set_hexpand(true);
    vol_scale.set_draw_value(false);
    let vol_label = dim_label("");
    let vol_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    vol_row.append(&mute_btn);
    vol_row.append(&vol_scale);
    vol_row.append(&vol_label);
    let battery_label = dim_label("");
    let info = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    info.set_hexpand(true);
    info.append(&title);
    info.append(&artist);
    info.append(&ctrl);
    info.append(&vol_row);
    info.append(&battery_label);
    let media_page = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);
    media_page.append(&big_art);
    media_page.append(&info);
    pages.add_titled(&media_page, Some("media"), "Lecture");

    // Page minuteur
    let timer_ring = build_ring(&vis, 84, false);
    let timer_label = gtk4::Label::new(Some("—"));
    timer_label.add_css_class("title");
    let ring_overlay = gtk4::Overlay::new();
    ring_overlay.set_child(Some(&timer_ring));
    ring_overlay.add_overlay(&timer_label);
    let presets = gtk4::FlowBox::new();
    presets.set_selection_mode(gtk4::SelectionMode::None);
    presets.set_max_children_per_line(7);
    presets.set_homogeneous(true);
    let pause_btn = gtk4::Button::with_label("Pause");
    let plus_btn = gtk4::Button::with_label("+1 min");
    let cancel_btn = gtk4::Button::with_label("Annuler");
    let tctl = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    tctl.append(&plus_btn);
    tctl.append(&pause_btn);
    tctl.append(&cancel_btn);
    let tright = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    tright.set_hexpand(true);
    tright.set_valign(gtk4::Align::Center);
    tright.append(&presets);
    tright.append(&tctl);
    let timer_page = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);
    ring_overlay.set_valign(gtk4::Align::Center);
    timer_page.append(&ring_overlay);
    timer_page.append(&tright);
    pages.add_titled(&timer_page, Some("timer"), "Minuteur");

    // Page notes
    let notes_entry = gtk4::Entry::new();
    notes_entry.set_max_length(i32::try_from(notes::MAX_NOTE_CHARS).unwrap_or(2000));
    notes_entry.set_placeholder_text(Some("Nouvelle note…"));
    notes_entry.set_hexpand(true);
    let add_btn = gtk4::Button::with_label("Ajouter");
    let nrow = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    nrow.append(&notes_entry);
    nrow.append(&add_btn);
    let notes_list = gtk4::ListBox::new();
    notes_list.set_selection_mode(gtk4::SelectionMode::None);
    let nscroll = gtk4::ScrolledWindow::new();
    nscroll.set_child(Some(&notes_list));
    nscroll.set_vexpand(true);
    let notes_msg = dim_label("");
    let notes_page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    notes_page.append(&nrow);
    notes_page.append(&nscroll);
    notes_page.append(&notes_msg);
    pages.add_titled(&notes_page, Some("notes"), "Notes");

    // Page notifications
    let notif_list = gtk4::ListBox::new();
    notif_list.set_selection_mode(gtk4::SelectionMode::None);
    let nlscroll = gtk4::ScrolledWindow::new();
    nlscroll.set_child(Some(&notif_list));
    nlscroll.set_vexpand(true);
    let notif_status = dim_label("");
    notif_status.set_wrap(true);
    let clear_btn = gtk4::Button::with_label("Tout effacer");
    clear_btn.set_halign(gtk4::Align::End);
    let notif_page = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    notif_page.append(&nlscroll);
    notif_page.append(&notif_status);
    notif_page.append(&clear_btn);
    pages.add_titled(&notif_page, Some("notifs"), "Notifications");

    // Page réglages
    let autostart_switch = gtk4::Switch::new();
    autostart_switch.set_active(autostart::is_enabled());
    autostart_switch.set_valign(gtk4::Align::Center);
    let arow = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let alabel = gtk4::Label::new(Some("Lancer Islet à l'ouverture de session"));
    alabel.set_hexpand(true);
    alabel.set_xalign(0.0);
    arow.append(&alabel);
    arow.append(&autostart_switch);
    let set_status = dim_label("");
    set_status.set_wrap(true);
    let mode = dim_label(if layer {
        "Affichage : layer-shell Wayland. Thème : suit le système."
    } else {
        "Affichage : fenêtre simple (layer-shell indisponible). Thème : suit le système."
    });
    mode.set_wrap(true);
    let quit_btn = gtk4::Button::with_label("Quitter Islet");
    quit_btn.set_halign(gtk4::Align::End);
    let set_page = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    set_page.append(&arow);
    set_page.append(&mode);
    set_page.append(&set_status);
    set_page.append(&quit_btn);
    pages.add_titled(&set_page, Some("settings"), "Réglages");

    open.append(&switcher);
    open.append(&pages);

    island.add_overlay(&closed);
    island.add_overlay(&open);
    island.set_measure_overlay(&closed, false);
    island.set_measure_overlay(&open, false);
    island.set_clip_overlay(&open, true);
    window.set_child(Some(&island));
    apply_theme(&island);

    for i in 1..=25u32 {
        if matches!(i, 1 | 2 | 3 | 5 | 10 | 15 | 20 | 25) {
            let b = gtk4::Button::with_label(&format!("{i}"));
            b.add_css_class("preset");
            presets.insert(&b, -1);
            let _ = i;
        }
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

    let (tx, rx) = async_channel::bounded::<Event>(256);
    let handle = backend::spawn(tx);
    {
        // Le process quitte sans détruire les threads : tuer `pactl` ici.
        let pactl = handle.pactl_guard();
        application.connect_shutdown(move |_| pactl.kill());
    }

    let w = Widgets {
        window: window.clone(),
        island: island.clone(),
        closed,
        open,
        left_stack,
        left_icon,
        left_art,
        center,
        right,
        big_art,
        title,
        artist,
        play_btn: play_btn.clone(),
        vol_scale: vol_scale.clone(),
        vol_label,
        mute_btn: mute_btn.clone(),
        battery_label,
        timer_ring,
        timer_label,
        pause_btn: pause_btn.clone(),
        notes_entry: notes_entry.clone(),
        notes_list,
        notes_msg,
        notif_list,
        notif_status,
        set_status: set_status.clone(),
    };
    let app = Rc::new(App {
        st: RefCell::new(State {
            media: None,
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
            size: (IDLE_W, IDLE_H),
            open_t: 0.0,
            anim: None,
            animating: false,
            housekeeping: false,
            vol_pending: None,
            vol_scheduled: false,
        }),
        w,
        vis,
        backend: handle,
        layer,
    });
    app.apply_size((IDLE_W, IDLE_H), 0.0);
    app.rebuild_notes();
    app.refresh();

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
        let motion = gtk4::EventControllerMotion::new();
        let a = Rc::clone(&app);
        motion.connect_enter(move |_, _, _| a.schedule_hover(true));
        let a = Rc::clone(&app);
        motion.connect_leave(move |_| a.schedule_hover(false));
        island.add_controller(motion);
        let click = gtk4::GestureClick::new();
        let a = Rc::clone(&app);
        click.connect_released(move |_, _, _, _| {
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
                && let Some(min) = btn.label().and_then(|l| l.parse::<u32>().ok())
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
        });
        let a = Rc::clone(&app);
        autostart_switch.connect_state_set(move |sw, on| {
            match autostart::set_enabled(on) {
                Ok(()) => a.w.set_status.set_text(""),
                Err(e) => {
                    a.w.set_status.set_text(&format!("Échec : {}", e.kind()));
                    sw.set_active(!on);
                    return glib::Propagation::Stop;
                }
            }
            sw.set_state(on);
            glib::Propagation::Stop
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
    let _ = app.layer;
    window.present();
}
