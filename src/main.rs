//! Islet pour Linux : une « Dynamic Island » Wayland (GTK4 + layer-shell).
#![forbid(unsafe_code)]
#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

mod agenda;
mod art;
mod autostart;
mod backend;
mod battery;
mod calendar;
mod config;
mod icons;
mod notes;
mod notifications;
mod reminders;
mod sanitize;
mod store;
mod timer;
mod ui;
mod volume;

use gtk4::prelude::*;

fn main() -> gtk4::glib::ExitCode {
    let app = gtk4::Application::builder()
        .application_id("io.github.islet_linux")
        .build();
    app.connect_activate(ui::build);
    app.run()
}
