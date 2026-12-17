//! Page Agenda (calendrier du mois, liste du jour, formulaire), cartes de
//! rappel, planificateur de rappels et réglages associés. Toute la logique
//! de décision est dans `crate::reminders` / `crate::agenda` (pures et
//! testées) ; ce module ne fait que brancher l'interface.

use super::{App, Flash, dim_label, is_dark, label};
use crate::agenda::{self, AgendaStore, Draft, Level};
use crate::backend::Command;
use crate::calendar;
use crate::config::{self, Settings};
use crate::icons::{self, Icon};
use crate::reminders::{self, Alert, ClockEvent, ClockWatch, Ledger, Reminder, behavior};
use crate::sanitize::escape_markup;
use gtk4::prelude::*;
use gtk4::{glib, pango};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;
use std::time::Duration;

/// Période du planificateur de rappels (l'horloge murale est relue à chaque tour).
pub const TICK_SECS: u32 = 10;
/// Alertes actives au plus (un agenda hostile de 500 événements rouges ne doit
/// ni saturer l'interface ni inonder le serveur de notifications).
const MAX_ALERTS: usize = 30;
/// Rappels présentés (île + notification de bureau) au plus par tour.
const MAX_PRESENT_PER_TICK: usize = 6;

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// « 10 min », « 1 h 05 », « en cours » : version courte pour la pilule.
pub fn short_until(start: i64, now: i64) -> String {
    let t = reminders::until_text(start, now);
    match t.strip_prefix("dans ") {
        Some(rest) => rest.to_string(),
        None if t == "maintenant" => t,
        None => "en cours".into(),
    }
}

fn level_dot_rgb(l: Level, dark: bool) -> (f64, f64, f64) {
    match (l, dark) {
        (Level::Green, true) => (0.19, 0.82, 0.35),
        (Level::Yellow, true) => (1.0, 0.80, 0.04),
        (Level::Red, true) => (1.0, 0.27, 0.23),
        (Level::Green, false) => (0.12, 0.62, 0.27),
        (Level::Yellow, false) => (0.78, 0.55, 0.0),
        (Level::Red, false) => (0.85, 0.18, 0.13),
    }
}

pub struct AgendaState {
    pub store: Option<AgendaStore>,
    pub ledger: Option<Ledger>,
    pub tz: TimeZone,
    pub year: i16,
    pub month: i8,
    pub selected: Date,
    /// `Some(id)` : modification ; `None` : nouvel événement.
    pub editing: Option<u64>,
    pub form_level: Level,
    pub msg: String,
    pub alerts: Vec<Alert>,
    pub clock: ClockWatch,
    pub ticking: bool,
}

impl AgendaState {
    pub fn new(store: Option<AgendaStore>, ledger: Option<Ledger>, msg: String) -> Self {
        let tz = calendar::system_tz();
        let today = calendar::date_of(now_unix(), &tz).unwrap_or(Date::constant(2026, 1, 1));
        Self {
            store,
            ledger,
            tz,
            year: today.year(),
            month: today.month(),
            selected: today,
            editing: None,
            form_level: Level::Yellow,
            msg,
            alerts: Vec::new(),
            clock: ClockWatch::new(Duration::from_secs(u64::from(TICK_SECS))),
            ticking: false,
        }
    }

    pub fn events(&self) -> &[agenda::Event] {
        self.store.as_ref().map_or(&[], |s| s.events())
    }
}

type Callback = Rc<RefCell<Rc<dyn Fn(i32)>>>;

pub struct Stepper {
    pub root: gtk4::Box,
    on: Callback,
}

impl Stepper {
    fn new(
        init: i32,
        inc: fn(i32) -> i32,
        dec: fn(i32) -> i32,
        fmt: Rc<dyn Fn(i32) -> String>,
    ) -> Self {
        let on: Callback = Rc::new(RefCell::new(Rc::new(|_| {})));
        let value = Rc::new(Cell::new(init));
        let text = label(&fmt(init), &["stepper-val"]);
        text.set_xalign(0.5);
        text.set_width_chars(11);
        let minus = gtk4::Button::with_label("−");
        let plus = gtk4::Button::with_label("+");
        for b in [&minus, &plus] {
            b.add_css_class("stepper-btn");
            b.set_focus_on_click(false);
        }
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        root.append(&minus);
        root.append(&text);
        root.append(&plus);
        let make = |step: fn(i32) -> i32| {
            let (v, t, f, o) = (
                Rc::clone(&value),
                text.clone(),
                Rc::clone(&fmt),
                Rc::clone(&on),
            );
            move |_: &gtk4::Button| {
                let n = step(v.get());
                if n != v.get() {
                    v.set(n);
                    t.set_text(&f(n));
                    let f = Rc::clone(&o.borrow());
                    f(n);
                }
            }
        };
        minus.connect_clicked(make(dec));
        plus.connect_clicked(make(inc));
        Self { root, on }
    }

    /// Branche l'action exécutée à chaque changement de valeur par l'utilisateur.
    pub fn connect(&self, f: Rc<dyn Fn(i32)>) {
        *self.on.borrow_mut() = f;
    }
}

pub struct SettingsWidgets {
    pub panel_card: gtk4::Box,
    pub reminder_card: gtk4::Box,
    pub height: Stepper,
    pub offset: Stepper,
    pub info: gtk4::Label,
    pub leads: Vec<(Level, gtk4::Entry)>,
    pub per_day: Stepper,
    pub per_week: Stepper,
    pub notify: gtk4::ToggleButton,
    pub msg: gtk4::Label,
}

pub struct AgendaWidgets {
    pub root: gtk4::Stack,
    pub month_title: gtk4::Label,
    pub prev: gtk4::Button,
    pub next: gtk4::Button,
    pub today: gtk4::Button,
    pub grid: gtk4::Grid,
    pub day_title: gtk4::Label,
    pub add: gtk4::Button,
    pub list: gtk4::Box,
    pub list_msg: gtk4::Label,
    pub f_head: gtk4::Label,
    pub f_title: gtk4::Entry,
    pub f_note: gtk4::Entry,
    pub f_date: gtk4::Entry,
    pub f_start: gtk4::Entry,
    pub f_end: gtk4::Entry,
    pub f_rem: gtk4::Entry,
    pub f_levels: Vec<(Level, gtk4::ToggleButton)>,
    pub f_msg: gtk4::Label,
    pub f_delete: gtk4::Button,
    pub f_save: gtk4::Button,
    pub f_cancel: gtk4::Button,
    pub alert_page: gtk4::Box,
    pub alert_list: gtk4::Box,
    pub settings: SettingsWidgets,
}

fn entry(placeholder: &str, max: usize) -> gtk4::Entry {
    let e = gtk4::Entry::new();
    e.set_placeholder_text(Some(placeholder));
    e.set_max_length(i32::try_from(max).unwrap_or(120));
    e.set_hexpand(true);
    e.add_css_class("form-entry");
    e
}

fn field(caption: &str, w: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
    b.append(&label(caption, &["field-cap"]));
    b.append(w);
    b
}

fn settings_row(caption: &str, hint: Option<&str>, w: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let col = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.set_valign(gtk4::Align::Center);
    col.append(&label(caption, &["card-title"]));
    if let Some(h) = hint {
        let l = label(h, &["dim", "small"]);
        l.set_wrap(true);
        col.append(&l);
    }
    w.set_valign(gtk4::Align::Center);
    row.append(&col);
    row.append(w);
    row
}

fn inc_height(v: i32) -> i32 {
    let (lo, hi) = (config::MIN_PANEL as i32, config::MAX_PANEL as i32);
    if v == 0 { lo } else { (v + 1).min(hi) }
}
fn dec_height(v: i32) -> i32 {
    if v <= config::MIN_PANEL as i32 {
        0
    } else {
        v - 1
    }
}
fn inc_offset(v: i32) -> i32 {
    (v + 1).min(config::MAX_OFFSET as i32)
}
fn dec_offset(v: i32) -> i32 {
    (v - 1).max(0)
}
fn inc_day(v: i32) -> i32 {
    (v + 1).min(reminders::MAX_PER_DAY as i32)
}
fn inc_week(v: i32) -> i32 {
    (v + 1).min(reminders::MAX_PER_WEEK as i32)
}
fn dec_one(v: i32) -> i32 {
    (v - 1).max(0)
}

fn limit_text(v: i32) -> String {
    if v == 0 {
        "illimité".into()
    } else {
        v.to_string()
    }
}

pub fn build_widgets(settings: &Settings, detected: Option<config::PanelInfo>) -> AgendaWidgets {
    // --- liste : calendrier (gauche) + jour (droite)
    let month_title = label("", &["heading", "cal-title"]);
    month_title.set_hexpand(true);
    let (prev, _) = icons::icon_button(Icon::ChevLeft, 16, "mini");
    let (next, _) = icons::icon_button(Icon::ChevRight, 16, "mini");
    prev.set_tooltip_text(Some("Mois précédent"));
    next.set_tooltip_text(Some("Mois suivant"));
    let today = gtk4::Button::with_label("Aujourd'hui");
    today.add_css_class("pill");
    today.add_css_class("tiny");
    let cal_head = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
    cal_head.append(&month_title);
    cal_head.append(&prev);
    cal_head.append(&next);
    let grid = gtk4::Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_row_spacing(1);
    grid.set_column_spacing(1);
    grid.add_css_class("cal-grid");
    let cal = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    cal.set_size_request(236, -1);
    cal.append(&cal_head);
    cal.append(&grid);

    let day_title = label("", &["heading", "day-title"]);
    day_title.set_hexpand(true);
    day_title.set_ellipsize(pango::EllipsizeMode::End);
    let (add, _) = icons::icon_button(Icon::Plus, 16, "accent");
    add.set_tooltip_text(Some("Nouvel événement"));
    let day_head = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    day_head.append(&day_title);
    day_head.append(&today);
    day_head.append(&add);
    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&list));
    scroll.set_vexpand(true);
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let list_msg = label("", &["dim", "small"]);
    list_msg.set_wrap(true);
    list_msg.set_visible(false);
    let day = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    day.set_hexpand(true);
    day.append(&day_head);
    day.append(&scroll);
    day.append(&list_msg);
    let list_view = gtk4::Box::new(gtk4::Orientation::Horizontal, 16);
    list_view.append(&cal);
    list_view.append(&day);

    // --- formulaire
    let f_head = label("", &["heading"]);
    f_head.set_hexpand(true);
    let f_title = entry("Titre de l'événement", agenda::MAX_TITLE_CHARS);
    let f_note = entry("Description (facultatif)", agenda::MAX_NOTE_CHARS);
    let f_date = entry("AAAA-MM-JJ", 10);
    f_date.set_width_chars(10);
    f_date.set_hexpand(false);
    let f_start = entry("HH:MM", 5);
    f_start.set_width_chars(5);
    f_start.set_hexpand(false);
    let f_end = entry("Fin (facultatif)", 18);
    f_end.set_width_chars(10);
    f_end.set_hexpand(false);
    let f_rem = entry("Rappels du niveau", 60);
    let levels = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let mut f_levels: Vec<(Level, gtk4::ToggleButton)> = Vec::new();
    for l in Level::ALL {
        let b = gtk4::ToggleButton::with_label(l.label());
        b.add_css_class("lvl-btn");
        b.add_css_class(l.name());
        b.set_focus_on_click(false);
        if let Some((_, first)) = f_levels.first() {
            b.set_group(Some(first));
        }
        levels.append(&b);
        f_levels.push((l, b));
    }
    let when = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    when.append(&field("Date", &f_date));
    when.append(&field("Début", &f_start));
    when.append(&field("Fin", &f_end));
    when.append(&field("Niveau", &levels));
    let f_msg = label("", &["dim", "small", "form-msg"]);
    f_msg.set_hexpand(true);
    f_msg.set_wrap(true);
    let f_delete = gtk4::Button::with_label("Supprimer");
    f_delete.add_css_class("pill");
    f_delete.add_css_class("dangerpill");
    let f_cancel = gtk4::Button::with_label("Annuler");
    f_cancel.add_css_class("pill");
    let f_save = gtk4::Button::with_label("Enregistrer");
    f_save.add_css_class("pill");
    f_save.add_css_class("primary");
    let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    actions.append(&f_delete);
    actions.append(&f_msg);
    actions.append(&f_cancel);
    actions.append(&f_save);
    let form = gtk4::Box::new(gtk4::Orientation::Vertical, 7);
    form.append(&f_head);
    form.append(&f_title);
    form.append(&f_note);
    form.append(&when);
    form.append(&field(
        "Rappels (avant le début : 1j, 1h, 10min — « aucun » pour désactiver)",
        &f_rem,
    ));
    form.append(&actions);

    let root = gtk4::Stack::new();
    root.set_transition_type(gtk4::StackTransitionType::Crossfade);
    root.set_transition_duration(120);
    root.set_vhomogeneous(false);
    root.add_named(&list_view, Some("list"));
    root.add_named(&form, Some("form"));

    // --- page d'alerte
    let alert_list = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let ascroll = gtk4::ScrolledWindow::new();
    ascroll.set_child(Some(&alert_list));
    ascroll.set_vexpand(true);
    ascroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let alert_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    alert_page.append(&label("Rappel", &["heading"]));
    alert_page.append(&ascroll);

    let settings = build_settings(settings, detected);
    AgendaWidgets {
        root,
        month_title,
        prev,
        next,
        today,
        grid,
        day_title,
        add,
        list,
        list_msg,
        f_head,
        f_title,
        f_note,
        f_date,
        f_start,
        f_end,
        f_rem,
        f_levels,
        f_msg,
        f_delete,
        f_save,
        f_cancel,
        alert_page,
        alert_list,
        settings,
    }
}

fn height_text(detected: Option<config::PanelInfo>) -> Rc<dyn Fn(i32) -> String> {
    Rc::new(move |v| {
        if v == 0 {
            match detected {
                Some(p) => format!("Auto ({} px)", p.thickness),
                None => format!("Auto ({} px)", config::DEFAULT_PANEL),
            }
        } else {
            format!("{v} px")
        }
    })
}

fn build_settings(s: &Settings, detected: Option<config::PanelInfo>) -> SettingsWidgets {
    let height = Stepper::new(
        i32::try_from(s.panel_height).unwrap_or(0),
        inc_height,
        dec_height,
        height_text(detected),
    );
    let offset = Stepper::new(
        i32::try_from(s.panel_offset).unwrap_or(0),
        inc_offset,
        dec_offset,
        Rc::new(|v| format!("{v} px")),
    );
    let info = label("", &["dim", "small"]);
    info.set_wrap(true);
    let panel_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    panel_card.add_css_class("card");
    panel_card.append(&label("Capsule et panneau", &["card-app"]));
    panel_card.append(&settings_row(
        "Épaisseur du panneau du haut",
        Some("La capsule occupe cette hauteur moins 4 px. Auto : lue dans la configuration de Plasma."),
        &height.root,
    ));
    panel_card.append(&settings_row(
        "Décalage depuis le haut de l'écran",
        Some("Pour un panneau flottant."),
        &offset.root,
    ));
    panel_card.append(&info);

    let reminder_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    reminder_card.add_css_class("card");
    reminder_card.append(&label("Rappels de l'agenda", &["card-app"]));
    let mut leads = Vec::new();
    for l in Level::ALL {
        let e = entry("ex. 1j, 1h, 10min", 60);
        e.set_text(&reminders::fmt_leads(s.policy.leads(l)));
        e.set_width_chars(18);
        e.set_hexpand(false);
        e.add_css_class(l.name());
        let cap = match l {
            Level::Green => "Vert (info) : avances",
            Level::Yellow => "Jaune (important) : avances",
            Level::Red => "Rouge (critique) : avances",
        };
        reminder_card.append(&settings_row(cap, None, &e));
        leads.push((l, e));
    }
    let per_day = Stepper::new(
        i32::try_from(s.limits.per_day).unwrap_or(0),
        inc_day,
        dec_one,
        Rc::new(limit_text),
    );
    let per_week = Stepper::new(
        i32::try_from(s.limits.per_week).unwrap_or(0),
        inc_week,
        dec_one,
        Rc::new(limit_text),
    );
    reminder_card.append(&settings_row(
        "Rappels max. par jour",
        Some("Jour local ; 0 = illimité. Les rappels rouges ne sont jamais retenus."),
        &per_day.root,
    ));
    reminder_card.append(&settings_row(
        "Rappels max. par semaine",
        Some("Semaine du lundi au dimanche ; 0 = illimité."),
        &per_week.root,
    ));
    let notify = gtk4::ToggleButton::new();
    notify.add_css_class("sw");
    notify.set_active(s.desktop_notify);
    let knob = gtk4::DrawingArea::new();
    knob.set_content_width(52);
    knob.set_content_height(30);
    {
        let n = notify.clone();
        knob.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let r = h / 2.0 - 3.0;
            let x = if n.is_active() { w - r - 3.0 } else { r + 3.0 };
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            cr.arc(x, h / 2.0, r, 0.0, TAU);
            let _ = cr.fill();
        });
        let k = knob.clone();
        notify.connect_toggled(move |_| k.queue_draw());
    }
    notify.set_child(Some(&knob));
    reminder_card.append(&settings_row(
        "Notification de bureau",
        Some("Pour les rappels jaunes et rouges (le vert reste discret)."),
        &notify,
    ));
    let msg = label("", &["dim", "small"]);
    msg.set_wrap(true);
    msg.set_visible(false);
    reminder_card.append(&msg);
    SettingsWidgets {
        panel_card,
        reminder_card,
        height,
        offset,
        info,
        leads,
        per_day,
        per_week,
        notify,
        msg,
    }
}

// ------------------------------------------------------------------ rendu

fn clear(b: &impl IsA<gtk4::Widget>) {
    let mut c = b.first_child();
    while let Some(w) = c {
        c = w.next_sibling();
        w.unparent();
    }
}

fn dots_area(marks: [u16; 3], dark: bool) -> gtk4::DrawingArea {
    let a = gtk4::DrawingArea::new();
    a.set_content_width(22);
    a.set_content_height(6);
    a.set_halign(gtk4::Align::Center);
    a.set_draw_func(move |_, cr, w, h| {
        let present: Vec<Level> = Level::ALL
            .into_iter()
            .filter(|l| marks.get(usize::from(*l as u8)).copied().unwrap_or(0) > 0)
            .collect();
        let n = present.len() as f64;
        let (w, h) = (f64::from(w), f64::from(h));
        let step = 7.0;
        let x0 = (w - step * (n - 1.0).max(0.0)) / 2.0;
        for (i, l) in present.into_iter().enumerate() {
            let (r, g, b) = level_dot_rgb(l, dark);
            cr.set_source_rgb(r, g, b);
            cr.arc(x0 + step * i as f64, h / 2.0, 2.5, 0.0, TAU);
            let _ = cr.fill();
        }
    });
    a
}

fn level_bar(l: Level) -> gtk4::Box {
    let b = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    b.add_css_class("lvl-bar");
    b.add_css_class(l.name());
    b.set_size_request(5, -1);
    b
}

fn time_range(e: &agenda::Event, tz: &TimeZone) -> String {
    let s = calendar::fmt_hm(e.start, tz);
    match e.end {
        Some(end) => {
            let same = calendar::date_of(e.start, tz) == calendar::date_of(end, tz);
            if same {
                format!("{s} – {}", calendar::fmt_hm(end, tz))
            } else {
                let d = calendar::date_of(end, tz)
                    .map(calendar::fmt_date)
                    .unwrap_or_default();
                format!("{s} → {d} {}", calendar::fmt_hm(end, tz))
            }
        }
        None => s,
    }
}

fn weekday_long(d: Date) -> &'static str {
    const W: [&str; 7] = [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ];
    usize::try_from(d.weekday().to_monday_zero_offset())
        .ok()
        .and_then(|i| W.get(i))
        .copied()
        .unwrap_or("")
}

impl App {
    pub fn today_date(&self) -> Date {
        let st = self.st.borrow();
        calendar::date_of(now_unix(), &st.ag.tz).unwrap_or(st.ag.selected)
    }

    /// Reconstruit calendrier et liste du jour.
    pub fn rebuild_agenda(self: &Rc<Self>) {
        let dark = is_dark();
        let (year, month, selected, tz, events, msg) = {
            let st = self.st.borrow();
            (
                st.ag.year,
                st.ag.month,
                st.ag.selected,
                st.ag.tz.clone(),
                st.ag.events().to_vec(),
                st.ag.msg.clone(),
            )
        };
        let w = &self.w.ag;
        let mname = usize::try_from(month - 1)
            .ok()
            .and_then(|i| calendar::MONTHS_FR.get(i))
            .copied()
            .unwrap_or("");
        w.month_title.set_text(&format!("{mname} {year}"));
        clear(&w.grid);
        for (i, d) in calendar::WEEKDAYS_FR.iter().enumerate() {
            let l = label(&d.chars().take(2).collect::<String>(), &["cal-wd"]);
            l.set_xalign(0.5);
            w.grid.attach(&l, i as i32, 0, 1, 1);
        }
        let marks = agenda::month_marks(&events, year, month, &tz);
        let today = self.today_date();
        for (i, cell) in calendar::month_grid(year, month).into_iter().enumerate() {
            let (col, row) = ((i % 7) as i32, (i / 7) as i32 + 1);
            let Some(date) = cell else {
                continue;
            };
            let b = gtk4::Button::new();
            b.add_css_class("cal-day");
            b.set_focus_on_click(false);
            if date == selected {
                b.add_css_class("sel");
            }
            if date == today {
                b.add_css_class("today");
            }
            let col_box = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
            let num = label(&date.day().to_string(), &["cal-num"]);
            num.set_xalign(0.5);
            col_box.append(&num);
            let m = marks
                .get(&u8::try_from(date.day()).unwrap_or(1))
                .copied()
                .unwrap_or([0; 3]);
            col_box.append(&dots_area(m, dark));
            b.set_child(Some(&col_box));
            let a = Rc::clone(self);
            b.connect_clicked(move |_| {
                a.st.borrow_mut().ag.selected = date;
                a.rebuild_agenda();
            });
            w.grid.attach(&b, col, row, 1, 1);
        }

        w.day_title.set_text(&format!(
            "{} {} {}",
            weekday_long(selected),
            selected.day(),
            usize::try_from(selected.month() - 1)
                .ok()
                .and_then(|i| calendar::MONTHS_FR.get(i))
                .copied()
                .unwrap_or("")
        ));
        w.today.set_visible(selected != today);
        clear(&w.list);
        let day_events = agenda::events_on(&events, selected, &tz);
        if day_events.is_empty() {
            let l = dim_label("Rien de prévu ce jour-là.");
            l.set_margin_top(8);
            w.list.append(&l);
        }
        let now = now_unix();
        for e in day_events {
            let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
            card.add_css_class("card");
            card.add_css_class("ev-card");
            card.add_css_class(e.level.name());
            card.append(&level_bar(e.level));
            let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            col.set_hexpand(true);
            col.set_valign(gtk4::Align::Center);
            let t = label(&e.title, &["card-title"]);
            t.set_ellipsize(pango::EllipsizeMode::End);
            t.set_max_width_chars(30);
            let past = e.end_or_start() < now;
            let sub = format!("{} · {}", time_range(e, &tz), e.level.label());
            let s = label(&sub, &["card-body"]);
            if past {
                card.add_css_class("past");
            }
            col.append(&t);
            col.append(&s);
            if !e.note.is_empty() {
                let n = label(&e.note.replace('\n', " "), &["card-body", "dim", "small"]);
                n.set_ellipsize(pango::EllipsizeMode::End);
                n.set_max_width_chars(34);
                col.append(&n);
            }
            let (edit, _) = icons::icon_button(Icon::Pencil, 14, "mini");
            edit.set_tooltip_text(Some("Modifier"));
            edit.set_valign(gtk4::Align::Center);
            let a = Rc::clone(self);
            let id = e.id;
            edit.connect_clicked(move |_| a.open_form(Some(id)));
            let (del, _) = icons::icon_button(Icon::Close, 14, "mini");
            del.set_tooltip_text(Some("Supprimer"));
            del.set_valign(gtk4::Align::Center);
            let a = Rc::clone(self);
            del.connect_clicked(move |_| a.delete_event(id));
            card.append(&col);
            card.append(&edit);
            card.append(&del);
            w.list.append(&card);
        }
        w.list_msg.set_text(&msg);
        w.list_msg.set_visible(!msg.is_empty());
    }

    pub fn open_form(self: &Rc<Self>, id: Option<u64>) {
        let (ev, selected, tz) = {
            let st = self.st.borrow();
            (
                id.and_then(|i| st.ag.store.as_ref().and_then(|s| s.get(i)).cloned()),
                st.ag.selected,
                st.ag.tz.clone(),
            )
        };
        let w = &self.w.ag;
        let level = ev.as_ref().map_or(Level::Yellow, |e| e.level);
        match &ev {
            Some(e) => {
                w.f_head.set_text("Modifier l'événement");
                w.f_title.set_text(&e.title);
                w.f_note.set_text(&e.note.replace('\n', " "));
                let d = calendar::date_of(e.start, &tz).unwrap_or(selected);
                w.f_date.set_text(&calendar::fmt_date(d));
                w.f_start.set_text(&calendar::fmt_hm(e.start, &tz));
                w.f_end.set_text(&match e.end {
                    Some(end) if calendar::date_of(end, &tz) == Some(d) => {
                        calendar::fmt_hm(end, &tz)
                    }
                    Some(end) => format!(
                        "{} {}",
                        calendar::date_of(end, &tz)
                            .map(calendar::fmt_date)
                            .unwrap_or_default(),
                        calendar::fmt_hm(end, &tz)
                    ),
                    None => String::new(),
                });
                w.f_rem.set_text(&match &e.reminders {
                    Some(v) if v.is_empty() => "aucun".to_string(),
                    Some(v) => reminders::fmt_leads(v),
                    None => String::new(),
                });
            }
            None => {
                w.f_head.set_text("Nouvel événement");
                w.f_title.set_text("");
                w.f_note.set_text("");
                w.f_date.set_text(&calendar::fmt_date(selected));
                w.f_start.set_text("09:00");
                w.f_end.set_text("");
                w.f_rem.set_text("");
            }
        }
        w.f_delete.set_visible(ev.is_some());
        w.f_msg.set_text("");
        {
            let mut st = self.st.borrow_mut();
            st.ag.editing = id;
            st.ag.form_level = level;
        }
        for (l, b) in &w.f_levels {
            b.set_active(*l == level);
        }
        self.update_rem_placeholder(level);
        w.root.set_visible_child_name("form");
        w.f_title.grab_focus();
    }

    fn update_rem_placeholder(&self, level: Level) {
        let st = self.st.borrow();
        let txt = format!(
            "Niveau {} : {}",
            level.label().to_lowercase(),
            reminders::fmt_leads(st.settings.policy.leads(level))
        );
        self.w.ag.f_rem.set_placeholder_text(Some(&txt));
    }

    fn close_form(self: &Rc<Self>) {
        self.w.ag.root.set_visible_child_name("list");
        self.rebuild_agenda();
        self.refresh();
    }

    fn parse_form(&self) -> Result<Draft, String> {
        let w = &self.w.ag;
        let tz = self.st.borrow().ag.tz.clone();
        let date = calendar::parse_date(&w.f_date.text()).ok_or("Date invalide (AAAA-MM-JJ).")?;
        let (h, m) =
            calendar::parse_time(&w.f_start.text()).ok_or("Heure de début invalide (HH:MM).")?;
        let start = calendar::compose(date, h, m, &tz).ok_or("Date ou heure invalide.")?;
        let end_txt = w.f_end.text();
        let end_txt = end_txt.trim();
        let end = if end_txt.is_empty() {
            None
        } else {
            let (d2, t2) = match end_txt.split_once(char::is_whitespace) {
                Some((d, t)) => (
                    calendar::parse_date(d).ok_or("Date de fin invalide.")?,
                    t.trim(),
                ),
                None => (date, end_txt),
            };
            let (h2, m2) = calendar::parse_time(t2).ok_or("Heure de fin invalide (HH:MM).")?;
            Some(calendar::compose(d2, h2, m2, &tz).ok_or("Date de fin invalide.")?)
        };
        let rem_txt = w.f_rem.text();
        let rem_txt = rem_txt.trim();
        let reminders = if rem_txt.is_empty() {
            None
        } else if ["aucun", "aucune", "none", "non"].contains(&rem_txt.to_lowercase().as_str()) {
            Some(Vec::new())
        } else {
            Some(reminders::parse_leads(rem_txt)?)
        };
        let level = self.st.borrow().ag.form_level;
        Ok(Draft {
            title: w.f_title.text().to_string(),
            note: w.f_note.text().to_string(),
            start,
            end,
            level,
            reminders,
        })
    }

    fn save_form(self: &Rc<Self>) {
        let draft = match self.parse_form() {
            Ok(d) => d,
            Err(e) => {
                self.w.ag.f_msg.set_text(&e);
                return;
            }
        };
        let result = {
            let mut st = self.st.borrow_mut();
            let editing = st.ag.editing;
            match st.ag.store.as_mut() {
                None => Err("Agenda indisponible (stockage).".to_string()),
                Some(s) => match editing {
                    Some(id) => s.update(id, &draft),
                    None => s.add(&draft).map(|_| ()),
                }
                .map_err(|e| e.to_string()),
            }
        };
        match result {
            Ok(()) => {
                {
                    let mut st = self.st.borrow_mut();
                    if let Some(d) = calendar::date_of(draft.start, &st.ag.tz) {
                        st.ag.selected = d;
                        st.ag.year = d.year();
                        st.ag.month = d.month();
                    }
                    st.ag.msg.clear();
                }
                self.close_form();
                // un rappel peut déjà être dû (événement proche)
                self.reminder_tick();
            }
            Err(e) => self.w.ag.f_msg.set_text(&e),
        }
    }

    fn delete_event(self: &Rc<Self>, id: u64) {
        let r = {
            let mut st = self.st.borrow_mut();
            st.ag.alerts.retain(|a| a.event_id != id);
            st.ag.store.as_mut().map(|s| s.delete(id))
        };
        let msg = match r {
            Some(Err(e)) => e.to_string(),
            _ => String::new(),
        };
        self.st.borrow_mut().ag.msg = msg;
        self.close_form();
        self.rebuild_alerts();
    }

    fn shift_month(self: &Rc<Self>, delta: i32) {
        {
            let mut st = self.st.borrow_mut();
            if let Some(first) = Date::new(st.ag.year, st.ag.month, 1)
                .ok()
                .and_then(|d| calendar::shift_month(d, delta))
            {
                st.ag.year = first.year();
                st.ag.month = first.month();
            }
        }
        self.rebuild_agenda();
    }

    fn go_today(self: &Rc<Self>) {
        let t = self.today_date();
        {
            let mut st = self.st.borrow_mut();
            st.ag.selected = t;
            st.ag.year = t.year();
            st.ag.month = t.month();
        }
        self.rebuild_agenda();
    }

    // ------------------------------------------------------------ alertes

    pub fn has_visible_red(&self) -> bool {
        self.st
            .borrow()
            .ag
            .alerts
            .iter()
            .any(|a| a.level == Level::Red && !a.snoozed)
    }

    /// Texte et niveau de la pilule pour la première alerte rouge active.
    pub fn red_flash(&self) -> Option<Flash> {
        let st = self.st.borrow();
        let a = st
            .ag
            .alerts
            .iter()
            .find(|a| a.level == Level::Red && !a.snoozed)?;
        Some(Flash::Reminder(
            Level::Red,
            pill_text(&a.title, a.start, now_unix()),
        ))
    }

    pub fn rebuild_alerts(self: &Rc<Self>) {
        let list = &self.w.ag.alert_list;
        clear(list);
        let (alerts, tz) = {
            let st = self.st.borrow();
            let v: Vec<(Alert, Option<agenda::Event>)> = st
                .ag
                .alerts
                .iter()
                .filter(|a| !a.snoozed)
                .map(|a| {
                    (
                        a.clone(),
                        st.ag
                            .store
                            .as_ref()
                            .and_then(|s| s.get(a.event_id))
                            .cloned(),
                    )
                })
                .collect();
            (v, st.ag.tz.clone())
        };
        if alerts.is_empty() {
            list.append(&dim_label("Aucun rappel en cours."));
        }
        let now = now_unix();
        for (a, ev) in alerts.into_iter().take(3) {
            let card = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
            card.add_css_class("card");
            card.add_css_class("ev-card");
            card.add_css_class("alert-card");
            card.add_css_class(a.level.name());
            card.append(&level_bar(a.level));
            let col = gtk4::Box::new(gtk4::Orientation::Vertical, 3);
            col.set_hexpand(true);
            col.set_valign(gtk4::Align::Center);
            let title = label(&a.title, &["alert-title"]);
            title.set_ellipsize(pango::EllipsizeMode::End);
            title.set_max_width_chars(36);
            let hm = calendar::fmt_hm(a.start, &tz);
            let until = label(
                &format!(
                    "{} · {hm} · {}",
                    reminders::until_text(a.start, now),
                    a.level.label()
                ),
                &["alert-sub", a.level.name()],
            );
            col.append(&title);
            col.append(&until);
            if let Some(n) = ev
                .as_ref()
                .map(|e| e.note.replace('\n', " "))
                .filter(|n| !n.is_empty())
            {
                let l = label(&n, &["card-body", "small"]);
                l.set_ellipsize(pango::EllipsizeMode::End);
                l.set_max_width_chars(40);
                col.append(&l);
            }
            card.append(&col);
            let btns = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
            btns.set_valign(gtk4::Align::Center);
            let key = (a.event_id, a.start, a.lead);
            if a.level == Level::Red {
                let snooze = gtk4::Button::with_label("Reporter 5 min");
                snooze.add_css_class("pill");
                let ap = Rc::clone(self);
                snooze.connect_clicked(move |_| ap.snooze_alert(key));
                btns.append(&snooze);
            }
            let done = gtk4::Button::with_label(if a.level == Level::Red {
                "Terminé"
            } else {
                "OK"
            });
            done.add_css_class("pill");
            done.add_css_class("primary");
            let ap = Rc::clone(self);
            done.connect_clicked(move |_| ap.ack_alert(key));
            btns.append(&done);
            card.append(&btns);
            list.append(&card);
        }
        self.apply_geometry();
    }

    fn ack_alert(self: &Rc<Self>, key: (u64, i64, u32)) {
        let save_err = {
            let mut st = self.st.borrow_mut();
            st.ag
                .alerts
                .retain(|a| (a.event_id, a.start, a.lead) != key);
            match st.ag.ledger.as_mut() {
                Some(l) => {
                    if l.ack(key.0, key.1, key.2) {
                        l.save().err().map(|e| e.kind().to_string())
                    } else {
                        None
                    }
                }
                None => None,
            }
        };
        if let Some(e) = save_err {
            self.st.borrow_mut().ag.msg = format!("Journal des rappels non écrit ({e}).");
        }
        self.after_alert_change();
    }

    fn snooze_alert(self: &Rc<Self>, key: (u64, i64, u32)) {
        let boot = crate::timer::boottime();
        {
            let mut st = self.st.borrow_mut();
            for a in &mut st.ag.alerts {
                if (a.event_id, a.start, a.lead) == key {
                    a.snooze(boot);
                }
            }
        }
        self.after_alert_change();
    }

    /// Met à jour carte, pilule et fermeture de l'île après un acquittement.
    fn after_alert_change(self: &Rc<Self>) {
        self.rebuild_alerts();
        let any = self.st.borrow().ag.alerts.iter().any(|a| !a.snoozed);
        if self.has_visible_red() {
            if let Some(f) = self.red_flash() {
                self.set_flash(f, 3600);
            }
        } else {
            let is_rem = matches!(self.st.borrow().flash, Some((Flash::Reminder(..), _)));
            if is_rem {
                self.st.borrow_mut().flash = None;
            }
            if !any && self.st.borrow().page == "alert" {
                self.set_expanded(false);
            }
            self.refresh();
        }
    }

    /// Affiche un rappel : pilule, carte, notification de bureau.
    fn present(self: &Rc<Self>, level: Level, title: &str, start: i64, repeat: bool) {
        let b = behavior(level);
        let now = now_unix();
        let text = pill_text(title, start, now);
        let secs = if b.flash_secs == 0 {
            3600
        } else {
            b.flash_secs
        };
        self.rebuild_alerts();
        self.set_flash(Flash::Reminder(level, text), secs);
        let (notify, demo) = {
            let st = self.st.borrow();
            (st.settings.desktop_notify, st.demo)
        };
        if b.open_island && !self.typing() {
            self.show_page("alert");
            self.set_expanded(true);
            if level != Level::Red {
                let a = Rc::clone(self);
                glib::timeout_add_local_once(Duration::from_secs(b.flash_secs.max(8)), move || {
                    let close = {
                        let st = a.st.borrow();
                        st.page == "alert" && st.expanded && !st.inside
                    };
                    if close && !a.has_visible_red() {
                        a.set_expanded(false);
                    }
                });
            }
        }
        if notify && b.desktop && !demo {
            let tz = self.st.borrow().ag.tz.clone();
            let body = format!(
                "{} · {} · {}",
                escape_markup(&calendar::fmt_hm(start, &tz)),
                reminders::until_text(start, now),
                level.label()
            );
            let summary = if repeat {
                format!("Rappel : {title}")
            } else {
                title.to_string()
            };
            self.backend.send(Command::DesktopNotify {
                summary,
                body,
                icon: "appointment-soon-symbolic",
                urgency: b.urgency,
                timeout_ms: if level == Level::Red { 0 } else { 10_000 },
            });
        }
    }

    /// Un tour du planificateur : horloge, rappels dus, répétitions rouges.
    pub fn reminder_tick(self: &Rc<Self>) {
        if self.st.borrow().demo {
            return;
        }
        let wall = now_unix();
        let boot = crate::timer::boottime();
        let clock = {
            let mut st = self.st.borrow_mut();
            let ev = st.ag.clock.observe(wall, boot);
            if ev != ClockEvent::Steady {
                st.ag.tz = calendar::system_tz();
            }
            ev
        };
        // Fuseau ou heure changés : « aujourd'hui » a pu bouger.
        let rebuild = clock != ClockEvent::Steady;
        let mut to_present: Vec<(Level, String, i64, bool)> = Vec::new();
        let mut err: Option<String> = None;
        {
            let mut guard = self.st.borrow_mut();
            let st = &mut *guard;
            // alertes devenues sans objet
            let events = st
                .ag
                .store
                .as_ref()
                .map(|s| s.events().to_vec())
                .unwrap_or_default();
            st.ag.alerts.retain(|a| {
                !a.expired(boot)
                    && events.iter().any(|e| {
                        e.id == a.event_id && e.start == a.start && !reminders::is_over(e, wall)
                    })
            });
            let changed;
            if let Some(ledger) = st.ag.ledger.as_mut() {
                let plan = reminders::plan(
                    &events,
                    &st.settings.policy,
                    st.settings.limits,
                    ledger,
                    wall,
                    &st.ag.tz,
                );
                let mut c = reminders::apply(&plan, ledger, wall);
                c |= ledger.prune(wall);
                changed = c;
                for r in &plan.deliver {
                    if st.ag.alerts.len() < MAX_ALERTS {
                        st.ag.alerts.push(Alert::new(r, boot));
                    }
                    to_present.push((r.level, r.title.clone(), r.start, false));
                }
                if changed && let Err(e) = ledger.save() {
                    err = Some(format!("Journal des rappels non écrit ({}).", e.kind()));
                }
            }
            // répétitions (rouge) et alertes reportées qui reviennent
            for a in st.ag.alerts.iter_mut() {
                if a.due(boot) {
                    a.on_repeat(boot);
                    to_present.push((a.level, a.title.clone(), a.start, true));
                }
            }
            if let Some(e) = err.take() {
                st.ag.msg = e;
            }
        }
        to_present.truncate(MAX_PRESENT_PER_TICK);
        for (level, title, start, repeat) in to_present {
            self.present(level, &title, start, repeat);
        }
        // texte « dans N min » de la pilule et des cartes
        if self.st.borrow().ag.alerts.iter().any(|a| !a.snoozed) {
            self.rebuild_alerts();
            if let Some(f) = self.red_flash() {
                let current_is_red =
                    matches!(self.live_flash(), Some(Flash::Reminder(Level::Red, _)));
                if current_is_red {
                    self.set_flash(f, 3600);
                }
            }
        }
        if rebuild {
            self.rebuild_agenda();
        }
    }

    /// Relance des alertes rouges non acquittées d'une session précédente.
    pub fn restore_alerts(self: &Rc<Self>) {
        let boot = crate::timer::boottime();
        let wall = now_unix();
        let mut st = self.st.borrow_mut();
        let events = st.ag.events().to_vec();
        let Some(l) = st.ag.ledger.as_ref() else {
            return;
        };
        let pending: Vec<Alert> = l
            .unacked_red(&events, wall)
            .into_iter()
            .map(|(f, e)| {
                let r = Reminder {
                    event_id: e.id,
                    start: e.start,
                    lead: f.lead,
                    level: Level::Red,
                    due_at: f.at,
                    title: e.title.clone(),
                };
                let mut a = Alert::new(&r, boot);
                a.next_at = Some(boot); // présentée au premier tour
                a
            })
            .collect();
        st.ag.alerts.extend(pending);
    }

    // --------------------------------------------------------- réglages

    pub(super) fn save_settings(self: &Rc<Self>) {
        let (s, dir) = {
            let st = self.st.borrow();
            (st.settings.clone(), config::default_dir())
        };
        let msg = match dir.map(|d| config::save(&d, &s)) {
            Some(Err(e)) => format!("Réglages non écrits ({}).", e.kind()),
            None => "Réglages non écrits (dossier introuvable).".into(),
            Some(Ok(())) => String::new(),
        };
        let m = &self.w.ag.settings.msg;
        m.set_text(&msg);
        m.set_visible(!msg.is_empty());
    }

    pub fn refresh_settings_info(&self) {
        let st = self.st.borrow();
        let g = st.geo;
        let ov = st.overrides;
        let mut t = format!(
            "Capsule : {} px de haut, à {} px du bord supérieur ; panneau {} px.",
            g.capsule_h(),
            g.inset(),
            g.panel
        );
        if ov.panel_height.is_some() || ov.panel_offset.is_some() {
            t.push_str(" Valeurs imposées par --panel-*/ISLET_PANEL_* (réglage ignoré tant qu'elles sont présentes).");
        }
        self.w.ag.settings.info.set_text(&t);
    }

    fn apply_panel_settings(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            st.geo = config::resolve(&st.settings, st.overrides, st.detected);
        }
        self.apply_geometry();
        self.refresh_settings_info();
        self.refresh();
        self.save_settings();
    }

    fn commit_leads(self: &Rc<Self>, level: Level, e: &gtk4::Entry) {
        match reminders::parse_leads(&e.text()) {
            Ok(v) => {
                e.remove_css_class("error");
                e.set_text(&reminders::fmt_leads(&v));
                let changed = {
                    let mut st = self.st.borrow_mut();
                    let changed = st.settings.policy.leads(level) != v.as_slice();
                    st.settings.policy.set(level, &v);
                    changed
                };
                if changed {
                    self.save_settings();
                }
                self.w.ag.settings.msg.set_visible(false);
            }
            Err(msg) => {
                e.add_css_class("error");
                self.w.ag.settings.msg.set_text(&msg);
                self.w.ag.settings.msg.set_visible(true);
            }
        }
    }

    /// Branche tous les signaux de la page Agenda et des réglages associés.
    pub fn connect_agenda(self: &Rc<Self>) {
        let w = &self.w.ag;
        let a = Rc::clone(self);
        w.prev.connect_clicked(move |_| a.shift_month(-1));
        let a = Rc::clone(self);
        w.next.connect_clicked(move |_| a.shift_month(1));
        let a = Rc::clone(self);
        w.today.connect_clicked(move |_| a.go_today());
        let a = Rc::clone(self);
        w.add.connect_clicked(move |_| a.open_form(None));
        let a = Rc::clone(self);
        w.f_cancel.connect_clicked(move |_| a.close_form());
        let a = Rc::clone(self);
        w.f_save.connect_clicked(move |_| a.save_form());
        let a = Rc::clone(self);
        w.f_delete.connect_clicked(move |_| {
            let id = a.st.borrow().ag.editing;
            if let Some(id) = id {
                a.delete_event(id);
            }
        });
        for e in [
            &w.f_title, &w.f_note, &w.f_date, &w.f_start, &w.f_end, &w.f_rem,
        ] {
            let a = Rc::clone(self);
            e.connect_activate(move |_| a.save_form());
        }
        for (l, b) in &w.f_levels {
            let (a, l) = (Rc::clone(self), *l);
            b.connect_toggled(move |b| {
                if b.is_active() {
                    a.st.borrow_mut().ag.form_level = l;
                    a.update_rem_placeholder(l);
                }
            });
        }

        // réglages
        let sw = &w.settings;
        let ov = self.st.borrow().overrides;
        sw.height.root.set_sensitive(ov.panel_height.is_none());
        sw.offset.root.set_sensitive(ov.panel_offset.is_none());
        let a = Rc::clone(self);
        sw.height.connect(Rc::new(move |v| {
            a.st.borrow_mut().settings.panel_height = u32::try_from(v).unwrap_or(0);
            a.apply_panel_settings();
        }));
        let a = Rc::clone(self);
        sw.offset.connect(Rc::new(move |v| {
            a.st.borrow_mut().settings.panel_offset = u32::try_from(v).unwrap_or(0);
            a.apply_panel_settings();
        }));
        let a = Rc::clone(self);
        sw.per_day.connect(Rc::new(move |v| {
            a.st.borrow_mut().settings.limits.per_day = u32::try_from(v).unwrap_or(0);
            a.save_settings();
        }));
        let a = Rc::clone(self);
        sw.per_week.connect(Rc::new(move |v| {
            a.st.borrow_mut().settings.limits.per_week = u32::try_from(v).unwrap_or(0);
            a.save_settings();
        }));
        let a = Rc::clone(self);
        sw.notify.connect_toggled(move |b| {
            a.st.borrow_mut().settings.desktop_notify = b.is_active();
            a.save_settings();
        });
        for (l, e) in &sw.leads {
            let (a, l, e2) = (Rc::clone(self), *l, e.clone());
            e.connect_activate(move |_| a.commit_leads(l, &e2));
            let fc = gtk4::EventControllerFocus::new();
            let (a, e2) = (Rc::clone(self), e.clone());
            fc.connect_leave(move |_| a.commit_leads(l, &e2));
            e.add_controller(fc);
        }
        self.refresh_settings_info();
    }
}

fn pill_text(title: &str, start: i64, now: i64) -> String {
    let t: String = if title.chars().count() > 18 {
        format!("{}…", title.chars().take(17).collect::<String>())
    } else {
        title.to_string()
    };
    format!("{t} · {}", short_until(start, now))
}

/// Démarre le planificateur (une seule fois) ; sans effet en démonstration.
pub fn start_scheduler(app: &Rc<App>) {
    {
        let mut st = app.st.borrow_mut();
        if st.ag.ticking || st.demo {
            return;
        }
        st.ag.ticking = true;
    }
    app.restore_alerts();
    let a = Rc::clone(app);
    glib::timeout_add_seconds_local(TICK_SECS, move || {
        a.reminder_tick();
        glib::ControlFlow::Continue
    });
    // premier tour immédiat (rappels dus pendant que l'application était fermée)
    let a = Rc::clone(app);
    glib::idle_add_local_once(move || a.reminder_tick());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_until_forms() {
        let n = 1_800_000_000;
        assert_eq!(short_until(n + 600, n), "10 min");
        assert_eq!(short_until(n + 3900, n), "1 h 05");
        assert_eq!(short_until(n + 86_400, n), "1 j");
        assert_eq!(short_until(n + 20, n), "maintenant");
        assert_eq!(short_until(n - 300, n), "en cours");
    }

    #[test]
    fn pill_text_truncates_long_titles_without_splitting_chars() {
        let n = 1_800_000_000;
        assert_eq!(pill_text("Yoga", n + 600, n), "Yoga · 10 min");
        let long = "é".repeat(60);
        let t = pill_text(&long, n + 600, n);
        assert!(t.starts_with(&"é".repeat(17)));
        assert!(t.contains("… · 10 min"));
        assert!(t.chars().count() < 40);
    }

    #[test]
    fn level_colours_are_distinct_in_both_themes() {
        for dark in [true, false] {
            let c: Vec<_> = Level::ALL.iter().map(|l| level_dot_rgb(*l, dark)).collect();
            assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2]);
        }
    }

    #[test]
    fn steppers_skip_invalid_range() {
        assert_eq!(inc_height(0), config::MIN_PANEL as i32);
        assert_eq!(dec_height(config::MIN_PANEL as i32), 0);
        assert_eq!(
            inc_height(config::MAX_PANEL as i32),
            config::MAX_PANEL as i32
        );
        assert_eq!(dec_height(40), 39);
        assert_eq!(
            inc_offset(config::MAX_OFFSET as i32),
            config::MAX_OFFSET as i32
        );
        assert_eq!(dec_offset(0), 0);
        assert_eq!(dec_one(0), 0);
        assert_eq!(
            inc_day(reminders::MAX_PER_DAY as i32),
            reminders::MAX_PER_DAY as i32
        );
        assert_eq!(limit_text(0), "illimité");
    }
}
