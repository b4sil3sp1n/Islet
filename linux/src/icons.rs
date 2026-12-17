//! Icônes vectorielles dessinées avec Cairo (aucune dépendance au thème
//! d'icônes ni à des fichiers externes). Chaque icône est tracée dans un
//! carré unité puis mise à l'échelle ; la couleur est celle du CSS (`color`).

use gtk4::cairo::{Context, FillRule, LineCap, LineJoin};
use gtk4::prelude::*;
use gtk4::{DrawingArea, gdk};
use std::cell::Cell;
use std::f64::consts::{PI, TAU};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Icon {
    Home,
    Bell,
    Timer,
    Note,
    Calendar,
    ChevLeft,
    ChevRight,
    Pencil,
    Gear,
    Prev,
    Next,
    Play,
    Pause,
    Close,
    Plus,
    Music,
    /// Étincelle (Claude).
    Sparkle,
    Stop,
    Send,
    Copy,
    /// Liste de conversations.
    List,
    /// Haut-parleur ; niveau 0 = muet, 1 à 3 = nombre d'ondes.
    Volume(u8),
    /// Batterie (pourcentage 0-100, en charge).
    Battery(u8, bool),
}

fn rgba(cr: &Context, c: &gdk::RGBA, alpha_mul: f64) {
    cr.set_source_rgba(
        f64::from(c.red()),
        f64::from(c.green()),
        f64::from(c.blue()),
        f64::from(c.alpha()) * alpha_mul,
    );
}

fn rounded_rect(cr: &Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

/// Triangle « lecture » aux coins arrondis (pointe vers la droite).
fn triangle_right(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    cr.move_to(x, y);
    cr.line_to(x + w, y + h / 2.0);
    cr.line_to(x, y + h);
    cr.close_path();
}

fn rounded_fill(cr: &Context, lw: f64) {
    cr.set_line_join(LineJoin::Round);
    cr.set_line_width(lw);
    let _ = cr.fill_preserve();
    let _ = cr.stroke();
}

/// Étoile à quatre branches concaves centrée en (cx, cy), de rayon r.
fn star4(cr: &Context, cx: f64, cy: f64, r: f64) {
    let k = r * 0.14;
    cr.move_to(cx, cy - r);
    cr.curve_to(cx + k, cy - k, cx + k, cy - k, cx + r, cy);
    cr.curve_to(cx + k, cy + k, cx + k, cy + k, cx, cy + r);
    cr.curve_to(cx - k, cy + k, cx - k, cy + k, cx - r, cy);
    cr.curve_to(cx - k, cy - k, cx - k, cy - k, cx, cy - r);
    cr.close_path();
}

fn speaker(cr: &Context) {
    cr.move_to(0.12, 0.40);
    cr.line_to(0.30, 0.40);
    cr.line_to(0.50, 0.22);
    cr.line_to(0.50, 0.78);
    cr.line_to(0.30, 0.60);
    cr.line_to(0.12, 0.60);
    cr.close_path();
    rounded_fill(cr, 0.06);
}

fn gear(cr: &Context) {
    let (cx, cy) = (0.5, 0.5);
    let teeth = 8;
    let (r_out, r_in) = (0.44, 0.33);
    cr.new_path();
    for i in 0..teeth {
        let a = f64::from(i) * TAU / f64::from(teeth);
        let half = TAU / f64::from(teeth) * 0.22;
        let half_base = TAU / f64::from(teeth) * 0.34;
        let pts = [
            (a - half_base, r_in),
            (a - half, r_out),
            (a + half, r_out),
            (a + half_base, r_in),
        ];
        for (j, (ang, r)) in pts.into_iter().enumerate() {
            let (x, y) = (cx + r * ang.cos(), cy + r * ang.sin());
            if i == 0 && j == 0 {
                cr.move_to(x, y);
            } else {
                cr.line_to(x, y);
            }
        }
    }
    cr.close_path();
    cr.new_sub_path();
    cr.arc(cx, cy, 0.16, 0.0, TAU);
    cr.set_fill_rule(FillRule::EvenOdd);
    rounded_fill(cr, 0.04);
    cr.set_fill_rule(FillRule::Winding);
}

/// Dessine `icon` dans la zone `w` x `h` avec la couleur `c`.
pub fn draw(cr: &Context, icon: Icon, w: i32, h: i32, c: &gdk::RGBA) {
    let (w, h) = (f64::from(w), f64::from(h));
    if let Icon::Battery(pct, charging) = icon {
        draw_battery(cr, w, h, pct, charging, c);
        return;
    }
    let s = w.min(h);
    cr.save().ok();
    cr.translate((w - s) / 2.0, (h - s) / 2.0);
    cr.scale(s, s);
    rgba(cr, c, 1.0);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    match icon {
        Icon::Home => {
            cr.move_to(0.50, 0.14);
            cr.line_to(0.88, 0.48);
            cr.line_to(0.80, 0.48);
            cr.line_to(0.80, 0.82);
            cr.line_to(0.60, 0.82);
            cr.line_to(0.60, 0.60);
            cr.line_to(0.40, 0.60);
            cr.line_to(0.40, 0.82);
            cr.line_to(0.20, 0.82);
            cr.line_to(0.20, 0.48);
            cr.line_to(0.12, 0.48);
            cr.close_path();
            rounded_fill(cr, 0.06);
        }
        Icon::Bell => {
            cr.new_path();
            cr.arc(0.5, 0.42, 0.26, PI, TAU);
            cr.line_to(0.76, 0.62);
            cr.line_to(0.86, 0.72);
            cr.line_to(0.14, 0.72);
            cr.line_to(0.24, 0.62);
            cr.close_path();
            rounded_fill(cr, 0.05);
            cr.new_path();
            cr.arc(0.5, 0.80, 0.08, 0.0, PI);
            let _ = cr.fill();
            cr.new_path();
            cr.arc(0.5, 0.15, 0.04, 0.0, TAU);
            let _ = cr.fill();
        }
        Icon::Timer => {
            cr.set_line_width(0.085);
            cr.new_path();
            cr.arc(0.5, 0.56, 0.31, 0.0, TAU);
            let _ = cr.stroke();
            cr.move_to(0.40, 0.12);
            cr.line_to(0.60, 0.12);
            let _ = cr.stroke();
            cr.move_to(0.5, 0.56);
            cr.line_to(0.5, 0.36);
            let _ = cr.stroke();
        }
        Icon::Note => {
            cr.set_line_width(0.08);
            rounded_rect(cr, 0.18, 0.14, 0.64, 0.72, 0.12);
            let _ = cr.stroke();
            for y in [0.38, 0.54] {
                cr.move_to(0.32, y);
                cr.line_to(0.68, y);
                let _ = cr.stroke();
            }
            cr.move_to(0.32, 0.70);
            cr.line_to(0.50, 0.70);
            let _ = cr.stroke();
        }
        Icon::Calendar => {
            cr.set_line_width(0.08);
            rounded_rect(cr, 0.16, 0.22, 0.68, 0.62, 0.12);
            let _ = cr.stroke();
            cr.move_to(0.16, 0.42);
            cr.line_to(0.84, 0.42);
            let _ = cr.stroke();
            for x in [0.34, 0.66] {
                cr.move_to(x, 0.12);
                cr.line_to(x, 0.28);
                let _ = cr.stroke();
            }
            for (x, y) in [(0.34, 0.58), (0.50, 0.58), (0.66, 0.58), (0.34, 0.72)] {
                cr.new_path();
                cr.arc(x, y, 0.045, 0.0, TAU);
                let _ = cr.fill();
            }
        }
        Icon::ChevLeft | Icon::ChevRight => {
            cr.set_line_width(0.11);
            let (a, b) = if icon == Icon::ChevLeft {
                (0.60, 0.38)
            } else {
                (0.40, 0.62)
            };
            cr.move_to(a, 0.26);
            cr.line_to(b, 0.50);
            cr.line_to(a, 0.74);
            let _ = cr.stroke();
        }
        Icon::Pencil => {
            cr.set_line_width(0.07);
            cr.move_to(0.22, 0.78);
            cr.line_to(0.26, 0.60);
            cr.line_to(0.64, 0.22);
            cr.line_to(0.78, 0.36);
            cr.line_to(0.40, 0.74);
            cr.close_path();
            let _ = cr.stroke();
            cr.move_to(0.56, 0.30);
            cr.line_to(0.70, 0.44);
            let _ = cr.stroke();
        }
        Icon::Gear => gear(cr),
        Icon::Prev => {
            // Deux triangles pointant vers la gauche.
            cr.save().ok();
            cr.translate(1.0, 0.0);
            cr.scale(-1.0, 1.0);
            triangle_right(cr, 0.46, 0.26, 0.42, 0.48);
            rounded_fill(cr, 0.07);
            triangle_right(cr, 0.10, 0.26, 0.42, 0.48);
            rounded_fill(cr, 0.07);
            cr.restore().ok();
        }
        Icon::Next => {
            triangle_right(cr, 0.46, 0.26, 0.42, 0.48);
            rounded_fill(cr, 0.07);
            triangle_right(cr, 0.10, 0.26, 0.42, 0.48);
            rounded_fill(cr, 0.07);
        }
        Icon::Play => {
            triangle_right(cr, 0.28, 0.16, 0.54, 0.68);
            rounded_fill(cr, 0.08);
        }
        Icon::Pause => {
            rounded_rect(cr, 0.24, 0.18, 0.18, 0.64, 0.06);
            let _ = cr.fill();
            rounded_rect(cr, 0.58, 0.18, 0.18, 0.64, 0.06);
            let _ = cr.fill();
        }
        Icon::Close => {
            cr.set_line_width(0.10);
            cr.move_to(0.28, 0.28);
            cr.line_to(0.72, 0.72);
            cr.move_to(0.72, 0.28);
            cr.line_to(0.28, 0.72);
            let _ = cr.stroke();
        }
        Icon::Plus => {
            cr.set_line_width(0.10);
            cr.move_to(0.50, 0.24);
            cr.line_to(0.50, 0.76);
            cr.move_to(0.24, 0.50);
            cr.line_to(0.76, 0.50);
            let _ = cr.stroke();
        }
        Icon::Music => {
            cr.set_line_width(0.07);
            cr.new_path();
            cr.arc(0.36, 0.74, 0.12, 0.0, TAU);
            let _ = cr.fill();
            cr.new_path();
            cr.arc(0.72, 0.66, 0.12, 0.0, TAU);
            let _ = cr.fill();
            cr.move_to(0.46, 0.74);
            cr.line_to(0.46, 0.24);
            cr.line_to(0.82, 0.16);
            cr.line_to(0.82, 0.66);
            let _ = cr.stroke();
        }
        Icon::Sparkle => {
            star4(cr, 0.44, 0.58, 0.36);
            rounded_fill(cr, 0.04);
            star4(cr, 0.78, 0.22, 0.15);
            rounded_fill(cr, 0.03);
        }
        Icon::Stop => {
            rounded_rect(cr, 0.26, 0.26, 0.48, 0.48, 0.10);
            let _ = cr.fill();
        }
        Icon::Send => {
            cr.set_line_width(0.11);
            cr.move_to(0.50, 0.80);
            cr.line_to(0.50, 0.24);
            cr.move_to(0.26, 0.46);
            cr.line_to(0.50, 0.22);
            cr.line_to(0.74, 0.46);
            let _ = cr.stroke();
        }
        Icon::Copy => {
            cr.set_line_width(0.08);
            rounded_rect(cr, 0.34, 0.34, 0.46, 0.50, 0.10);
            let _ = cr.stroke();
            cr.move_to(0.22, 0.62);
            cr.line_to(0.22, 0.26);
            cr.curve_to(0.22, 0.20, 0.26, 0.16, 0.32, 0.16);
            cr.line_to(0.60, 0.16);
            let _ = cr.stroke();
        }
        Icon::List => {
            cr.set_line_width(0.09);
            for y in [0.28, 0.50, 0.72] {
                cr.move_to(0.24, y);
                cr.line_to(0.76, y);
                let _ = cr.stroke();
            }
        }
        Icon::Volume(level) => {
            speaker(cr);
            cr.set_line_width(0.07);
            if level == 0 {
                cr.move_to(0.64, 0.38);
                cr.line_to(0.88, 0.62);
                cr.move_to(0.88, 0.38);
                cr.line_to(0.64, 0.62);
                let _ = cr.stroke();
            } else {
                for i in 0..level.min(3) {
                    let r = 0.14 + 0.12 * f64::from(i);
                    cr.new_path();
                    cr.arc(0.50, 0.5, r + 0.06, -0.62, 0.62);
                    let _ = cr.stroke();
                }
            }
        }
        Icon::Battery(..) => {}
    }
    cr.restore().ok();
}

fn draw_battery(cr: &Context, w: f64, h: f64, pct: u8, charging: bool, c: &gdk::RGBA) {
    // Corps 85 % de la largeur, ergot à droite, remplissage proportionnel.
    let bh = (h * 0.62).min(w * 0.5);
    let bw = w - 3.0;
    let y = (h - bh) / 2.0;
    let lw = 1.4;
    rgba(cr, c, 0.55);
    cr.set_line_width(lw);
    rounded_rect(cr, lw / 2.0, y + lw / 2.0, bw - lw, bh - lw, bh * 0.3);
    let _ = cr.stroke();
    rgba(cr, c, 0.5);
    rounded_rect(cr, bw + 0.6, y + bh * 0.33, 1.6, bh * 0.34, 0.8);
    let _ = cr.fill();
    let inner = bw - lw * 2.0 - 2.0;
    let frac = f64::from(pct.min(100)) / 100.0;
    let fw = (inner * frac).max(if pct > 0 { 2.0 } else { 0.0 });
    rgba(cr, c, 1.0);
    rounded_rect(
        cr,
        lw + 1.0,
        y + lw + 1.0,
        fw,
        bh - 2.0 * (lw + 1.0),
        bh * 0.18,
    );
    let _ = cr.fill();
    if charging {
        // Éclair en négatif, lisible sur le remplissage comme sur le fond.
        let (cx, cy) = (bw / 2.0, h / 2.0);
        let k = bh * 0.34;
        cr.set_operator(gtk4::cairo::Operator::Clear);
        cr.move_to(cx + k * 0.1, cy - k * 1.1);
        cr.line_to(cx - k * 0.6, cy + k * 0.15);
        cr.line_to(cx - k * 0.05, cy + k * 0.15);
        cr.line_to(cx - k * 0.1, cy + k * 1.1);
        cr.line_to(cx + k * 0.6, cy - k * 0.15);
        cr.line_to(cx + k * 0.05, cy - k * 0.15);
        cr.close_path();
        let _ = cr.fill();
        cr.set_operator(gtk4::cairo::Operator::Over);
    }
}

/// Zone de dessin d'icône dont l'icône peut changer à l'exécution.
#[derive(Clone)]
pub struct IconView {
    pub area: DrawingArea,
    icon: Rc<Cell<Icon>>,
}

impl IconView {
    pub fn new(icon: Icon, w: i32, h: i32) -> Self {
        let area = DrawingArea::new();
        area.set_content_width(w);
        area.set_content_height(h);
        area.set_halign(gtk4::Align::Center);
        area.set_valign(gtk4::Align::Center);
        let cell = Rc::new(Cell::new(icon));
        let c2 = Rc::clone(&cell);
        area.set_draw_func(move |a, cr, w, h| draw(cr, c2.get(), w, h, &a.color()));
        Self { area, icon: cell }
    }

    pub fn set(&self, icon: Icon) {
        if self.icon.get() != icon {
            self.icon.set(icon);
            self.area.queue_draw();
        }
    }
}

/// Bouton rond ou pilule contenant une icône.
pub fn icon_button(icon: Icon, size: i32, class: &str) -> (gtk4::Button, IconView) {
    let view = IconView::new(icon, size, size);
    let b = gtk4::Button::new();
    b.set_child(Some(&view.area));
    b.add_css_class(class);
    b.set_focus_on_click(false);
    (b, view)
}
