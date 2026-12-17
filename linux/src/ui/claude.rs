//! Page Claude : discussion avec le programme `claude` (Claude Code) installé
//! sur la machine, liste des conversations Claude Code et historique d'une
//! session. Toute la logique (protocole, transcriptions, processus, markdown)
//! est dans des modules purs et testés ; ce module ne fait que l'interface.
//!
//! Rien d'Islet n'accède au réseau ici : c'est `claude`, avec la connexion de
//! l'utilisateur, qui parle à Anthropic.

use super::{App, Flash, dim_label, label};
use crate::claude_proc::{self, Event, Limits, Mode, Request, Runner, StartError};
use crate::claude_proto;
use crate::claude_sessions::{self, HistMsg, Role, SessionInfo};
use crate::icons::{self, Icon, IconView};
use crate::markdown::{self, Block, Span};
use crate::sanitize::escape_markup;
use gtk4::prelude::*;
use gtk4::{gdk, glib, pango};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

/// Messages affichés au plus (les plus anciens sont retirés).
const MAX_SHOWN: usize = 120;
/// Délai entre deux rafraîchissements de la bulle en cours de flux.
const FLUSH_MS: u64 = 90;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMsg {
    pub role: Role,
    pub text: String,
    pub error: bool,
}

pub struct ClaudeState {
    pub runner: Runner,
    /// Numéro de la requête courante : les événements des autres sont ignorés.
    pub gen_id: u64,
    pub msgs: Vec<ChatMsg>,
    pub session: Option<String>,
    pub session_title: String,
    pub session_cwd: Option<PathBuf>,
    pub sessions: Vec<SessionInfo>,
    pub list_gen: u64,
    pub list_open: bool,
    pub status: String,
    pub dirty: bool,
    pub flush_scheduled: bool,
    pub tx: async_channel::Sender<(u64, Event)>,
    /// Démonstration : dossier des sessions et binaire factices (voir `App::demo_claude`).
    pub demo_root: Option<PathBuf>,
    pub demo_bin: Option<PathBuf>,
    /// Démonstration : affiche l'état « en cours » sans processus.
    pub demo_busy: bool,
}

impl ClaudeState {
    pub fn new(tx: async_channel::Sender<(u64, Event)>) -> Self {
        Self {
            runner: Runner::default(),
            gen_id: 0,
            msgs: Vec::new(),
            session: None,
            session_title: String::new(),
            session_cwd: None,
            sessions: Vec::new(),
            list_gen: 0,
            list_open: false,
            status: String::new(),
            dirty: false,
            flush_scheduled: false,
            tx,
            demo_root: None,
            demo_bin: None,
            demo_busy: false,
        }
    }

    pub fn busy(&self) -> bool {
        self.runner.is_busy() || self.demo_busy
    }
}

pub struct ClaudeWidgets {
    pub root: gtk4::Box,
    stack: gtk4::Stack,
    msgs: gtk4::Box,
    scroll: gtk4::ScrolledWindow,
    entry: gtk4::Entry,
    send_btn: gtk4::Button,
    send_icon: IconView,
    status: gtk4::Label,
    title: gtk4::Label,
    mode_btn: gtk4::Button,
    list_btn: gtk4::Button,
    new_btn: gtk4::Button,
    list_box: gtk4::Box,
    list_msg: gtk4::Label,
    pub settings_card: gtk4::Box,
    edits_switch: gtk4::ToggleButton,
    edits_guard: Rc<Cell<bool>>,
}

// ------------------------------------------------------------ rendu markdown

/// Balisage Pango de segments en ligne. **Tout texte est échappé** ; seuls
/// les éléments `<b>`, `<i>` et `<span>` fixes ci-dessous sont produits.
pub fn spans_markup(spans: &[Span]) -> String {
    let mut s = String::new();
    for sp in spans {
        match sp {
            Span::Text(t) => s.push_str(&escape_markup(t)),
            Span::Bold(t) => {
                s.push_str("<b>");
                s.push_str(&escape_markup(t));
                s.push_str("</b>");
            }
            Span::Italic(t) => {
                s.push_str("<i>");
                s.push_str(&escape_markup(t));
                s.push_str("</i>");
            }
            Span::Code(t) => {
                s.push_str("<span font_family=\"monospace\" bgcolor=\"#808080\" bgalpha=\"24%\">");
                s.push_str(&escape_markup(t));
                s.push_str("</span>");
            }
        }
    }
    s
}

fn block_markup(b: &Block) -> Option<String> {
    Some(match b {
        Block::Para(s) => spans_markup(s),
        Block::Heading(n, s) => {
            let size = match n {
                1 => "x-large",
                2 => "large",
                _ => "medium",
            };
            format!(
                "<span size=\"{size}\" weight=\"bold\">{}</span>",
                spans_markup(s)
            )
        }
        Block::Bullet(s) => format!("•  {}", spans_markup(s)),
        Block::Numbered(n, s) => format!("{n}.  {}", spans_markup(s)),
        Block::Quote(s) => format!("<i>▎ {}</i>", spans_markup(s)),
        Block::Code { .. } => return None,
    })
}

fn rich_label(markup: &str, classes: &[&str]) -> gtk4::Label {
    let l = gtk4::Label::new(None);
    l.set_markup(markup);
    l.set_xalign(0.0);
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_max_width_chars(58);
    l.set_selectable(true);
    l.set_focusable(false);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

fn copy_to_clipboard(text: &str) {
    if let Some(d) = gdk::Display::default() {
        d.clipboard().set_text(text);
    }
}

fn code_block(lang: &str, text: &str, app: &Rc<App>) -> gtk4::Box {
    let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let l = label(
        if lang.is_empty() { "code" } else { lang },
        &["dim", "small"],
    );
    l.set_hexpand(true);
    head.append(&l);
    let (copy, _) = icons::icon_button(Icon::Copy, 13, "mini");
    copy.set_tooltip_text(Some("Copier le code"));
    let (a, t) = (Rc::clone(app), text.to_string());
    copy.connect_clicked(move |_| {
        copy_to_clipboard(&t);
        a.claude_set_status("Code copié.");
    });
    head.append(&copy);
    let code = gtk4::Label::new(Some(text)); // texte brut
    code.set_xalign(0.0);
    code.set_selectable(true);
    code.set_focusable(false);
    code.add_css_class("claude-code-text");
    let sc = gtk4::ScrolledWindow::new();
    sc.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Never);
    sc.set_propagate_natural_height(true);
    sc.set_min_content_width(380);
    sc.set_child(Some(&code));
    let b = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    b.add_css_class("claude-code");
    b.append(&head);
    b.append(&sc);
    b
}

/// Bulle d'un message (utilisateur : texte brut ; Claude : markdown léger).
fn bubble(m: &ChatMsg, streaming: bool, app: &Rc<App>) -> gtk4::Box {
    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    outer.set_halign(match m.role {
        Role::User => gtk4::Align::End,
        Role::Assistant => gtk4::Align::Start,
    });
    if m.error {
        outer.add_css_class("claude-err");
        let l = gtk4::Label::new(Some(&m.text));
        l.set_xalign(0.0);
        l.set_wrap(true);
        l.set_wrap_mode(pango::WrapMode::WordChar);
        l.set_max_width_chars(58);
        outer.append(&l);
        return outer;
    }
    match m.role {
        Role::User => {
            outer.add_css_class("claude-user");
            let l = gtk4::Label::new(Some(&m.text));
            l.set_xalign(0.0);
            l.set_wrap(true);
            l.set_wrap_mode(pango::WrapMode::WordChar);
            l.set_max_width_chars(52);
            l.set_selectable(true);
            l.set_focusable(false);
            outer.append(&l);
        }
        Role::Assistant => {
            outer.add_css_class("claude-asst");
            if m.text.is_empty() {
                outer.append(&dim_label(if streaming {
                    "Claude réfléchit…"
                } else {
                    "…"
                }));
                return outer;
            }
            let clean = claude_proto::scrub(&m.text, usize::MAX);
            for b in markdown::parse(&clean) {
                match &b {
                    Block::Code { lang, text } => outer.append(&code_block(lang, text, app)),
                    other => {
                        if let Some(mk) = block_markup(other) {
                            let cls: &[&str] = if matches!(other, Block::Quote(_)) {
                                &["dim"]
                            } else {
                                &[]
                            };
                            outer.append(&rich_label(&mk, cls));
                        }
                    }
                }
            }
            if !streaming {
                let (copy, _) = icons::icon_button(Icon::Copy, 13, "mini");
                copy.set_tooltip_text(Some("Copier la réponse"));
                copy.set_halign(gtk4::Align::End);
                let (a, t) = (Rc::clone(app), m.text.clone());
                copy.connect_clicked(move |_| {
                    copy_to_clipboard(&t);
                    a.claude_set_status("Réponse copiée.");
                });
                outer.append(&copy);
            }
        }
    }
    outer
}

// ---------------------------------------------------------------- construction

fn switch(active: bool) -> (gtk4::ToggleButton, Rc<Cell<bool>>) {
    let sw = gtk4::ToggleButton::new();
    sw.add_css_class("sw");
    sw.set_valign(gtk4::Align::Center);
    sw.set_active(active);
    let on = Rc::new(Cell::new(active));
    let knob = gtk4::DrawingArea::new();
    knob.set_content_width(52);
    knob.set_content_height(30);
    {
        let on = Rc::clone(&on);
        knob.set_draw_func(move |_, cr, w, h| {
            let (w, h) = (f64::from(w), f64::from(h));
            let r = h / 2.0 - 3.0;
            let x = if on.get() { w - r - 3.0 } else { r + 3.0 };
            cr.set_source_rgba(1.0, 1.0, 1.0, 1.0);
            cr.arc(x, h / 2.0, r, 0.0, std::f64::consts::TAU);
            let _ = cr.fill();
        });
    }
    sw.set_child(Some(&knob));
    {
        let (on, knob) = (Rc::clone(&on), knob.clone());
        sw.connect_toggled(move |s| {
            on.set(s.is_active());
            knob.queue_draw();
        });
    }
    (sw, on)
}

pub fn build_widgets(mode: Mode) -> ClaudeWidgets {
    // --- en-tête
    let spark = IconView::new(Icon::Sparkle, 18, 18);
    spark.area.add_css_class("claude-spark");
    let title = label("Nouvelle conversation", &["heading"]);
    title.set_ellipsize(pango::EllipsizeMode::End);
    title.set_max_width_chars(26);
    let mode_btn = gtk4::Button::with_label(mode.label());
    mode_btn.add_css_class("chip");
    mode_btn.set_valign(gtk4::Align::Center);
    mode_btn.set_tooltip_text(Some(
        "Ce que Claude peut faire : modifiable dans les réglages",
    ));
    let (list_btn, _) = icons::icon_button(Icon::List, 18, "round-sm");
    list_btn.set_tooltip_text(Some("Conversations Claude Code"));
    let (new_btn, _) = icons::icon_button(Icon::Plus, 18, "round-sm");
    new_btn.set_tooltip_text(Some("Nouvelle conversation"));
    let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    head.append(&spark.area);
    head.append(&title);
    head.append(&mode_btn);
    let sp = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    sp.set_hexpand(true);
    head.append(&sp);
    head.append(&list_btn);
    head.append(&new_btn);

    // --- discussion
    let msgs = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    msgs.set_margin_end(8);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&msgs));
    scroll.set_vexpand(true);
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let entry = gtk4::Entry::new();
    entry.set_hexpand(true);
    entry.set_placeholder_text(Some("Demandez quelque chose à Claude…"));
    entry.set_max_length(i32::try_from(claude_proc::MAX_PROMPT_CHARS).unwrap_or(8000));
    let (send_btn, send_icon) = icons::icon_button(Icon::Send, 18, "accent");
    send_btn.set_tooltip_text(Some("Envoyer"));
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.append(&entry);
    row.append(&send_btn);
    let status = label("", &["dim", "small"]);
    status.set_wrap(true);
    status.set_ellipsize(pango::EllipsizeMode::End);
    let chat = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    chat.append(&scroll);
    chat.append(&row);
    chat.append(&status);

    // --- liste des conversations
    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    list_box.set_margin_end(8);
    let list_scroll = gtk4::ScrolledWindow::new();
    list_scroll.set_child(Some(&list_box));
    list_scroll.set_vexpand(true);
    list_scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    let list_msg = label("", &["dim", "small"]);
    list_msg.set_wrap(true);
    let list_page = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    list_page.append(&list_msg);
    list_page.append(&list_scroll);

    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);
    stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
    stack.set_transition_duration(120);
    stack.add_named(&chat, Some("chat"));
    stack.add_named(&list_page, Some("list"));

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    root.set_margin_bottom(14);
    root.append(&head);
    root.append(&stack);
    // Un clic dans la page ne doit pas refermer l'île (clic sur la pilule).
    let claim = gtk4::GestureClick::new();
    claim.connect_pressed(|g, _, _, _| {
        g.set_state(gtk4::EventSequenceState::Claimed);
    });
    root.add_controller(claim);

    // --- carte des réglages
    let (edits_switch, edits_guard) = switch(mode == Mode::Edits);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    let t = label("Autoriser Claude à modifier des fichiers", &["card-title"]);
    t.set_hexpand(true);
    row.append(&t);
    row.append(&edits_switch);
    let note = label(
        "Par défaut Claude ne peut que lire (outils Read, Grep, Glob) : aucune commande, aucun \
         accès au web, aucune modification. Activé, il peut aussi créer et modifier des fichiers \
         dans le dossier de travail de la conversation, jamais exécuter de commande. Aucune \
         demande d'autorisation n'est affichée : ce qui en demanderait une est refusé.",
        &["dim", "small"],
    );
    note.set_wrap(true);
    note.set_max_width_chars(70);
    let settings_card = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    settings_card.add_css_class("card");
    settings_card.append(&label("Claude", &["card-app"]));
    settings_card.append(&row);
    settings_card.append(&note);

    ClaudeWidgets {
        root,
        stack,
        msgs,
        scroll,
        entry,
        send_btn,
        send_icon,
        status,
        title,
        mode_btn,
        list_btn,
        new_btn,
        list_box,
        list_msg,
        settings_card,
        edits_switch,
        edits_guard,
    }
}

// ------------------------------------------------------------------ logique

fn trust_uid() -> u32 {
    crate::store::own_uid().unwrap_or(u32::MAX)
}

impl App {
    pub(super) fn connect_claude(self: &Rc<Self>) {
        let w = &self.w.cl;
        let a = Rc::clone(self);
        w.entry.connect_activate(move |_| a.claude_send());
        let a = Rc::clone(self);
        w.send_btn.connect_clicked(move |_| {
            if a.st.borrow().cl.busy() {
                a.claude_stop();
            } else {
                a.claude_send();
            }
        });
        let a = Rc::clone(self);
        w.new_btn.connect_clicked(move |_| a.claude_new());
        let a = Rc::clone(self);
        w.list_btn.connect_clicked(move |_| {
            let open = a.st.borrow().cl.list_open;
            if open {
                a.claude_show_chat();
            } else {
                a.claude_show_list();
            }
        });
        let a = Rc::clone(self);
        w.mode_btn.connect_clicked(move |_| a.show_page("settings"));
        let a = Rc::clone(self);
        w.edits_switch.connect_toggled(move |sw| {
            if a.w.cl.edits_guard.get() {
                return;
            }
            let mode = if sw.is_active() {
                Mode::Edits
            } else {
                Mode::ReadOnly
            };
            a.st.borrow_mut().settings.claude_mode = mode;
            a.save_settings();
            a.claude_sync();
        });
        self.claude_sync();
    }

    fn claude_mode(&self) -> Mode {
        self.st.borrow().settings.claude_mode
    }

    pub(super) fn claude_set_status(self: &Rc<Self>, s: &str) {
        self.st.borrow_mut().cl.status = s.to_string();
        self.w.cl.status.set_text(s);
    }

    /// Met à jour les éléments dépendant de l'état (mode, bouton, titre).
    pub(super) fn claude_sync(self: &Rc<Self>) {
        let (mode, busy, title, list_open, status) = {
            let st = self.st.borrow();
            (
                st.settings.claude_mode,
                st.cl.busy(),
                st.cl.session_title.clone(),
                st.cl.list_open,
                st.cl.status.clone(),
            )
        };
        let w = &self.w.cl;
        w.mode_btn.set_label(mode.label());
        if mode == Mode::Edits {
            w.mode_btn.add_css_class("warn");
        } else {
            w.mode_btn.remove_css_class("warn");
        }
        w.edits_guard.set(true);
        w.edits_switch.set_active(mode == Mode::Edits);
        w.edits_guard.set(false);
        w.send_icon.set(if busy { Icon::Stop } else { Icon::Send });
        w.send_btn
            .set_tooltip_text(Some(if busy { "Arrêter" } else { "Envoyer" }));
        w.title.set_text(if title.is_empty() {
            "Nouvelle conversation"
        } else {
            &title
        });
        w.stack
            .set_visible_child_name(if list_open { "list" } else { "chat" });
        if list_open {
            w.list_btn.add_css_class("on");
        } else {
            w.list_btn.remove_css_class("on");
        }
        w.status.set_text(&status);
    }

    fn claude_scroll_to_end(self: &Rc<Self>, only_if_stuck: bool) {
        let sc = self.w.cl.scroll.clone();
        let adj = sc.vadjustment();
        let stuck = adj.value() + adj.page_size() >= adj.upper() - 80.0;
        if only_if_stuck && !stuck {
            return;
        }
        // Après la mise en page des nouvelles bulles.
        glib::timeout_add_local_once(Duration::from_millis(60), move || {
            let adj = sc.vadjustment();
            adj.set_value((adj.upper() - adj.page_size()).max(0.0));
        });
    }

    /// Reconstruit toute la discussion.
    pub(super) fn claude_rebuild_chat(self: &Rc<Self>) {
        let list = &self.w.cl.msgs;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let (msgs, busy) = {
            let st = self.st.borrow();
            (st.cl.msgs.clone(), st.cl.busy())
        };
        if msgs.is_empty() {
            let l = dim_label(
                "Posez une question à Claude, ou reprenez une conversation Claude Code avec \
                 le bouton liste. Claude utilise votre connexion `claude` : Islet ne voit \
                 aucune clé.",
            );
            l.set_wrap(true);
            l.set_max_width_chars(60);
            l.set_margin_top(14);
            list.append(&l);
        }
        let n = msgs.len();
        for (i, m) in msgs.iter().enumerate() {
            let streaming = busy && i + 1 == n && m.role == Role::Assistant;
            list.append(&bubble(m, streaming, self));
        }
        self.claude_scroll_to_end(false);
    }

    /// Met à jour la dernière bulle (flux en cours) sans tout reconstruire.
    fn claude_flush(self: &Rc<Self>) {
        let (last, busy, n) = {
            let mut st = self.st.borrow_mut();
            st.cl.flush_scheduled = false;
            if !st.cl.dirty {
                return;
            }
            st.cl.dirty = false;
            (st.cl.msgs.last().cloned(), st.cl.busy(), st.cl.msgs.len())
        };
        let Some(last) = last else { return };
        let list = &self.w.cl.msgs;
        if n == 0 {
            return;
        }
        let stuck = {
            let adj = self.w.cl.scroll.vadjustment();
            adj.value() + adj.page_size() >= adj.upper() - 80.0
        };
        if let Some(old) = list.last_child() {
            list.remove(&old);
        }
        list.append(&bubble(&last, busy, self));
        if stuck {
            self.claude_scroll_to_end(false);
        }
    }

    fn claude_schedule_flush(self: &Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            st.cl.dirty = true;
            if st.cl.flush_scheduled {
                return;
            }
            st.cl.flush_scheduled = true;
        }
        let a = Rc::clone(self);
        glib::timeout_add_local_once(Duration::from_millis(FLUSH_MS), move || a.claude_flush());
    }

    fn claude_push(self: &Rc<Self>, m: ChatMsg) {
        let overflow = {
            let mut st = self.st.borrow_mut();
            st.cl.msgs.push(m);
            let over = st.cl.msgs.len().saturating_sub(MAX_SHOWN);
            if over > 0 {
                st.cl.msgs.drain(..over);
            }
            over > 0
        };
        if overflow {
            self.claude_rebuild_chat();
        } else {
            let (last, busy) = {
                let st = self.st.borrow();
                (st.cl.msgs.last().cloned(), st.cl.busy())
            };
            if let Some(last) = last {
                // Premier message : retire le texte d'accueil.
                if self.st.borrow().cl.msgs.len() == 1 {
                    while let Some(c) = self.w.cl.msgs.first_child() {
                        self.w.cl.msgs.remove(&c);
                    }
                }
                self.w.cl.msgs.append(&bubble(&last, busy, self));
                self.claude_scroll_to_end(false);
            }
        }
    }

    fn claude_binary(&self) -> Option<PathBuf> {
        let st = self.st.borrow();
        if st.demo {
            // Démonstration : jamais le vrai `claude` ; seulement un faux
            // binaire fourni explicitement (ISLET_CLAUDE_BIN, voir SECURITY.md).
            return st.cl.demo_bin.clone();
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        claude_proc::resolve_binary(
            &claude_proc::binary_candidates(home.as_deref()),
            trust_uid(),
        )
    }

    pub(super) fn claude_send(self: &Rc<Self>) {
        let text = self.w.cl.entry.text().to_string();
        let prompt = crate::store::clean_multiline(&text, claude_proc::MAX_PROMPT_CHARS, true);
        if prompt.is_empty() {
            return;
        }
        if self.st.borrow().cl.busy() {
            self.claude_set_status("Claude répond encore : attendez ou arrêtez-le.");
            return;
        }
        let Some(bin) = self.claude_binary() else {
            let demo = self.st.borrow().demo;
            self.claude_push(ChatMsg {
                role: Role::Assistant,
                text: if demo {
                    "Démonstration : Claude n'est pas lancé.".into()
                } else {
                    "Claude Code est introuvable. Installez-le (https://claude.com/code), \
                     connectez-vous une fois avec la commande `claude`, puis réessayez."
                        .into()
                },
                error: true,
            });
            return;
        };
        let (resume, cwd) = {
            let st = self.st.borrow();
            let cwd = st
                .cl
                .session_cwd
                .as_deref()
                .and_then(|c| claude_sessions::usable_cwd(c, trust_uid()));
            (st.cl.session.clone(), cwd)
        };
        let cwd = match cwd.or_else(claude_proc::private_cwd) {
            Some(c) => c,
            None => {
                self.claude_set_status("Dossier de travail privé indisponible.");
                return;
            }
        };
        let mode = self.claude_mode();
        let req = Request {
            prompt: prompt.clone(),
            resume,
            mode,
            cwd,
        };
        let env = claude_proc::scrubbed_env(
            bin.parent()
                .unwrap_or_else(|| std::path::Path::new("/usr/bin")),
            &|k| std::env::var_os(k),
        );
        let (gen_id, tx, runner) = {
            let mut st = self.st.borrow_mut();
            st.cl.gen_id = st.cl.gen_id.wrapping_add(1);
            (st.cl.gen_id, st.cl.tx.clone(), st.cl.runner.clone())
        };
        match runner.start(&req, &bin, env, Limits::default(), gen_id, tx) {
            Ok(()) => {
                self.w.cl.entry.set_text("");
                {
                    let mut st = self.st.borrow_mut();
                    if st.cl.session_title.is_empty() {
                        st.cl.session_title = crate::sanitize::clean_text(&prompt, 40);
                    }
                }
                self.claude_push(ChatMsg {
                    role: Role::User,
                    text: prompt,
                    error: false,
                });
                self.claude_push(ChatMsg {
                    role: Role::Assistant,
                    text: String::new(),
                    error: false,
                });
                self.claude_set_status("Claude réfléchit…");
                self.claude_sync();
            }
            Err(StartError::Busy) => {
                self.claude_set_status("Claude termine la requête précédente, réessayez.");
            }
            Err(StartError::Invalid(m)) => {
                self.claude_set_status(&format!("Demande refusée : {m}."))
            }
            Err(StartError::Spawn(k)) => self.claude_push(ChatMsg {
                role: Role::Assistant,
                text: format!("Impossible de lancer Claude ({k})."),
                error: true,
            }),
        }
    }

    pub(super) fn claude_stop(self: &Rc<Self>) {
        let runner = {
            let mut st = self.st.borrow_mut();
            // Les derniers événements de cette requête seront ignorés.
            st.cl.gen_id = st.cl.gen_id.wrapping_add(1);
            st.cl.runner.clone()
        };
        runner.stop();
        {
            let mut st = self.st.borrow_mut();
            st.cl.status = "Interrompu.".into();
            if st
                .cl
                .msgs
                .last()
                .is_some_and(|m| m.role == Role::Assistant && m.text.is_empty())
            {
                st.cl.msgs.pop();
            }
        }
        self.claude_rebuild_chat();
        self.claude_sync();
    }

    pub(super) fn claude_new(self: &Rc<Self>) {
        if self.st.borrow().cl.busy() {
            self.claude_stop();
        }
        {
            let mut st = self.st.borrow_mut();
            st.cl.gen_id = st.cl.gen_id.wrapping_add(1);
            st.cl.msgs.clear();
            st.cl.session = None;
            st.cl.session_cwd = None;
            st.cl.session_title.clear();
            st.cl.status.clear();
            st.cl.list_open = false;
        }
        self.claude_rebuild_chat();
        self.claude_sync();
    }

    pub(super) fn claude_show_chat(self: &Rc<Self>) {
        self.st.borrow_mut().cl.list_open = false;
        self.claude_sync();
    }

    /// Affiche la liste des sessions (lecture des transcriptions hors du fil
    /// principal).
    pub(super) fn claude_show_list(self: &Rc<Self>) {
        let (gen_id, root) = {
            let mut st = self.st.borrow_mut();
            st.cl.list_open = true;
            st.cl.list_gen = st.cl.list_gen.wrapping_add(1);
            let root = if st.demo {
                st.cl.demo_root.clone()
            } else {
                claude_sessions::default_root()
            };
            (st.cl.list_gen, root)
        };
        self.w.cl.list_msg.set_text("Chargement des conversations…");
        self.claude_sync();
        let Some(root) = root else {
            self.w
                .cl
                .list_msg
                .set_text("Dossier ~/.claude introuvable.");
            return;
        };
        let a = Rc::clone(self);
        glib::spawn_future_local(async move {
            let res = gtk4::gio::spawn_blocking(move || {
                claude_sessions::list_sessions(&root, claude_sessions::MAX_SESSIONS)
            })
            .await
            .unwrap_or_default();
            if a.st.borrow().cl.list_gen != gen_id {
                return;
            }
            a.st.borrow_mut().cl.sessions = res;
            a.claude_rebuild_list();
            // Débogage (démonstration seulement) : ouvre la n-ième session.
            let dbg =
                a.st.borrow()
                    .demo
                    .then(|| std::env::var("ISLET_DEBUG_CLAUDE_OPEN").ok())
                    .flatten()
                    .and_then(|v| v.parse::<usize>().ok());
            if let Some(i) = dbg {
                a.claude_open_session(i);
            }
        });
    }

    pub(super) fn claude_rebuild_list(self: &Rc<Self>) {
        let list = &self.w.cl.list_box;
        while let Some(c) = list.first_child() {
            list.remove(&c);
        }
        let (sessions, current) = {
            let st = self.st.borrow();
            (st.cl.sessions.clone(), st.cl.session.clone())
        };
        self.w.cl.list_msg.set_text(if sessions.is_empty() {
            "Aucune conversation Claude Code trouvée dans ~/.claude/projects."
        } else {
            "Conversations Claude Code de cette machine (lecture locale). En reprendre une la \
             poursuit avec votre compte."
        });
        let now = super::agenda::now_unix();
        for (i, s) in sessions.iter().enumerate() {
            let t = label(&s.title, &["sess-title"]);
            t.set_ellipsize(pango::EllipsizeMode::End);
            t.set_max_width_chars(60);
            let sub = dim_label(&format!(
                "{} · {}",
                s.project,
                claude_sessions::ago(now, s.modified)
            ));
            sub.add_css_class("small");
            let col = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
            col.append(&t);
            col.append(&sub);
            let b = gtk4::Button::new();
            b.set_child(Some(&col));
            b.add_css_class("sess");
            if current.as_deref() == Some(s.id.as_str()) {
                b.add_css_class("on");
            }
            b.set_focus_on_click(false);
            let a = Rc::clone(self);
            b.connect_clicked(move |_| a.claude_open_session(i));
            list.append(&b);
        }
    }

    fn claude_open_session(self: &Rc<Self>, idx: usize) {
        let Some(info) = self.st.borrow().cl.sessions.get(idx).cloned() else {
            return;
        };
        if !claude_proto::is_uuid(&info.id) {
            return;
        }
        if self.st.borrow().cl.busy() {
            self.claude_stop();
        }
        {
            let mut st = self.st.borrow_mut();
            st.cl.gen_id = st.cl.gen_id.wrapping_add(1);
            st.cl.msgs.clear();
            st.cl.session = Some(info.id.clone());
            st.cl.session_cwd = info.cwd.clone();
            st.cl.session_title = info.title.clone();
            st.cl.list_open = false;
            st.cl.status = "Chargement de l'historique…".into();
        }
        self.claude_rebuild_chat();
        self.claude_sync();
        let (a, gen_id, path) = (
            Rc::clone(self),
            self.st.borrow().cl.gen_id,
            info.path.clone(),
        );
        let id = info.id.clone();
        glib::spawn_future_local(async move {
            let hist = gtk4::gio::spawn_blocking(move || claude_sessions::load_history(&path))
                .await
                .unwrap_or_default();
            {
                let st = a.st.borrow();
                // L'utilisateur a changé de conversation entre-temps.
                if st.cl.gen_id != gen_id || st.cl.session.as_deref() != Some(id.as_str()) {
                    return;
                }
            }
            a.claude_load_history(hist);
        });
    }

    pub(super) fn claude_load_history(self: &Rc<Self>, hist: Vec<HistMsg>) {
        {
            let mut st = self.st.borrow_mut();
            st.cl.msgs = hist
                .into_iter()
                .map(|h| ChatMsg {
                    role: h.role,
                    text: h.text,
                    error: false,
                })
                .collect();
            st.cl.status = if st.cl.msgs.is_empty() {
                "Historique vide ou illisible : vous pouvez tout de même continuer.".into()
            } else {
                String::new()
            };
        }
        self.claude_rebuild_chat();
        self.claude_sync();
    }

    pub(super) fn on_claude_event(self: &Rc<Self>, gen_id: u64, ev: Event) {
        if self.st.borrow().cl.gen_id != gen_id {
            return;
        }
        match ev {
            Event::Session(id) => {
                if claude_proto::is_uuid(&id) {
                    let mut st = self.st.borrow_mut();
                    if st.cl.session.is_none() {
                        st.cl.session_cwd = None;
                    }
                    st.cl.session = Some(id);
                }
            }
            Event::Delta(t) => {
                {
                    let mut st = self.st.borrow_mut();
                    let new = match st.cl.msgs.last_mut() {
                        Some(m) if m.role == Role::Assistant && !m.error => {
                            m.text.push_str(&t);
                            false
                        }
                        _ => true,
                    };
                    if new {
                        st.cl.msgs.push(ChatMsg {
                            role: Role::Assistant,
                            text: t,
                            error: false,
                        });
                    }
                    st.cl.status = "Claude écrit…".into();
                }
                self.w.cl.status.set_text("Claude écrit…");
                self.claude_schedule_flush();
            }
            Event::Tool(name) => {
                let s = format!("Claude utilise l'outil {name}…");
                self.claude_set_status(&s);
            }
            Event::Finished { denials } => {
                self.claude_end(None, denials);
            }
            Event::Failed(m) => self.claude_end(Some(m), 0),
        }
    }

    fn claude_end(self: &Rc<Self>, error: Option<String>, denials: usize) {
        let mode = self.claude_mode();
        let failed = error.is_some();
        {
            let mut st = self.st.borrow_mut();
            // Une bulle vide (aucun texte reçu) est retirée.
            if st
                .cl
                .msgs
                .last()
                .is_some_and(|m| m.role == Role::Assistant && m.text.is_empty())
            {
                st.cl.msgs.pop();
            }
            if let Some(e) = &error {
                st.cl.msgs.push(ChatMsg {
                    role: Role::Assistant,
                    text: e.clone(),
                    error: true,
                });
            }
            st.cl.status = if denials > 0 {
                match mode {
                    Mode::ReadOnly => format!(
                        "{denials} action(s) refusée(s) : Claude est en lecture seule (réglages)."
                    ),
                    Mode::Edits => format!(
                        "{denials} action(s) refusée(s) : seules les modifications de fichiers sont permises."
                    ),
                }
            } else {
                String::new()
            };
            st.cl.dirty = false;
        }
        self.claude_rebuild_chat();
        self.claude_sync();
        let (expanded, page) = {
            let st = self.st.borrow();
            (st.expanded, st.page)
        };
        if !expanded {
            let t = if failed {
                "Claude : échec"
            } else {
                "Claude a répondu"
            };
            self.set_flash(Flash::Claude(t.into()), 8);
        } else if page != "claude" {
            for (n, b) in &self.w.tabs {
                if *n == "claude" {
                    b.add_css_class("unread");
                }
            }
        }
    }

    pub(super) fn claude_page_shown(self: &Rc<Self>) {
        for (n, b) in &self.w.tabs {
            if *n == "claude" {
                b.remove_css_class("unread");
            }
        }
        self.claude_sync();
    }

    /// Démonstration : conversation factice et sessions factices.
    pub(super) fn demo_claude(self: &Rc<Self>, which: &str) {
        let fake = vec![
            ChatMsg {
                role: Role::User,
                text: "Peux-tu m'expliquer la différence entre `Vec` et un slice en Rust ?".into(),
                error: false,
            },
            ChatMsg {
                role: Role::Assistant,
                text: "Un **`Vec<T>`** possède ses éléments sur le tas et peut grandir ; une \
                       *slice* `&[T]` n'est qu'une **vue** (pointeur + longueur) sur des \
                       éléments contigus.\n\n- `Vec` : propriétaire, redimensionnable\n- \
                       `&[T]` : emprunt, taille fixe\n\n```rust\nlet v = vec![1, 2, 3];\nlet s: \
                       &[i32] = &v[1..];\nassert_eq!(s.len(), 2);\n```\nPréférez une slice en \
                       paramètre de fonction."
                    .into(),
                error: false,
            },
        ];
        let sessions = vec![
            SessionInfo {
                id: "9070fb74-0ab5-49ee-bec4-f14900b5ba64".into(),
                title: "Refonte de l'agenda : rappels par niveau".into(),
                project: "islet-linux".into(),
                cwd: None,
                modified: super::agenda::now_unix() - 600,
                path: PathBuf::from("/nonexistent"),
            },
            SessionInfo {
                id: "11111111-1111-4111-8111-111111111111".into(),
                title: "Pourquoi mon build release est-il si lent ?".into(),
                project: "~".into(),
                cwd: None,
                modified: super::agenda::now_unix() - 3 * 3600,
                path: PathBuf::from("/nonexistent"),
            },
            SessionInfo {
                id: "22222222-2222-4222-8222-222222222222".into(),
                title: "Écrire un script de sauvegarde rsync".into(),
                project: "scripts".into(),
                cwd: None,
                modified: super::agenda::now_unix() - 2 * 86_400,
                path: PathBuf::from("/nonexistent"),
            },
            SessionInfo {
                id: "33333333-3333-4333-8333-333333333333".into(),
                title: "Relire mon rapport de stage".into(),
                project: "rapport".into(),
                cwd: None,
                modified: super::agenda::now_unix() - 9 * 86_400,
                path: PathBuf::from("/nonexistent"),
            },
        ];
        {
            let mut st = self.st.borrow_mut();
            // Ces deux variables n'existent que dans une version de
            // développement (`debug_assertions`) ou compilée avec
            // `--features demo-claude` : la version publiée les ignore, même
            // avec `ISLET_DEBUG_*`, donc un environnement détourné ne peut
            // pas la faire exécuter un autre programme.
            if cfg!(any(debug_assertions, feature = "demo-claude")) {
                st.cl.demo_bin = std::env::var_os("ISLET_CLAUDE_BIN")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_file());
                st.cl.demo_root = std::env::var_os("ISLET_CLAUDE_PROJECTS")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute());
            }
        }
        match which {
            "claude-list" => {
                {
                    let mut st = self.st.borrow_mut();
                    st.cl.sessions = sessions;
                    st.cl.list_open = true;
                    st.cl.session = Some("9070fb74-0ab5-49ee-bec4-f14900b5ba64".into());
                    st.cl.session_title = "Refonte de l'agenda".into();
                }
                self.claude_rebuild_list();
            }
            "claude-edits" => {
                let mut st = self.st.borrow_mut();
                st.settings.claude_mode = Mode::Edits;
                st.cl.msgs = fake;
            }
            "claude-busy" => {
                let mut m = fake;
                m.push(ChatMsg {
                    role: Role::User,
                    text: "Et pour un `String` ?".into(),
                    error: false,
                });
                m.push(ChatMsg {
                    role: Role::Assistant,
                    text: "Même idée : `String` est propriétaire, `&str` est une".into(),
                    error: false,
                });
                let mut st = self.st.borrow_mut();
                st.cl.msgs = m;
                st.cl.status = "Claude écrit…".into();
            }
            "claude-error" => {
                let mut m = fake;
                m.push(ChatMsg {
                    role: Role::Assistant,
                    text: "Not logged in · Please run /login".into(),
                    error: true,
                });
                self.st.borrow_mut().cl.msgs = m;
            }
            "claude-empty" => {}
            "claude-reallist" => {
                self.claude_show_list();
            }
            _ => {
                self.st.borrow_mut().cl.msgs = fake;
            }
        }
        if which == "claude-busy" {
            self.st.borrow_mut().cl.demo_busy = true;
        }
        self.claude_rebuild_chat();
        self.claude_sync();
        // Débogage : envoie une demande après l'ouverture (faux binaire).
        if let Ok(p) = std::env::var("ISLET_DEBUG_CLAUDE_SEND") {
            let a = Rc::clone(self);
            glib::timeout_add_local_once(Duration::from_millis(800), move || {
                a.w.cl.entry.set_text(&p);
                a.claude_send();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_escapes_everything() {
        let spans = markdown::parse_inline("<b>x</b> & **<i>y</i>** `a<b`");
        let m = spans_markup(&spans);
        assert!(!m.contains("<b>x"), "{m}");
        assert!(m.contains("&lt;b&gt;x&lt;/b&gt; &amp; "));
        assert!(m.contains("<b>&lt;i&gt;y&lt;/i&gt;</b>"));
        assert!(m.contains("a&lt;b"));
    }

    #[test]
    fn markup_is_valid_pango_for_hostile_input() {
        for s in [
            "</span><span foreground=\"red\">x",
            "&#0; &bogus; \u{0}\u{1}",
            "**a** *b* `c` [d](e) <>\"'",
            "# <b>t</b>\n- &amp;\n> <i>",
        ] {
            for b in markdown::parse(&claude_proto::scrub(s, usize::MAX)) {
                if let Some(m) = block_markup(&b) {
                    assert!(
                        pango::parse_markup(&m, '\0').is_ok(),
                        "balisage invalide pour {s:?} : {m}"
                    );
                }
            }
        }
    }

    #[test]
    fn code_blocks_have_no_markup() {
        let b = &markdown::parse("```\n<b>&</b>\n```")[0];
        assert!(block_markup(b).is_none());
    }
}
