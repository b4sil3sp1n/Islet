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
mod claude_proc;
mod claude_proto;
mod claude_sessions;
mod config;
mod icons;
mod markdown;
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
    let cli = match config::parse_cli(std::env::args().collect()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("islet : {e}\n\n{}", config::HELP);
            return gtk4::glib::ExitCode::from(2);
        }
    };
    if cli.help {
        print!("{}", config::HELP);
        return gtk4::glib::ExitCode::SUCCESS;
    }
    if cli.version {
        println!("islet {}", env!("CARGO_PKG_VERSION"));
        return gtk4::glib::ExitCode::SUCCESS;
    }
    // Ligne de commande > variables d'environnement > fichier de réglages.
    let overrides = cli.overrides.or(config::overrides_from_env());
    // Les instances de démonstration (ISLET_DEBUG_*) ne prennent pas le nom
    // D-Bus de l'instance réelle : elles ne la réveillent pas et coexistent.
    let debug =
        std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(|k| k.starts_with("ISLET_DEBUG_")));
    let flags = if debug {
        gtk4::gio::ApplicationFlags::NON_UNIQUE
    } else {
        gtk4::gio::ApplicationFlags::empty()
    };
    let app = gtk4::Application::builder()
        .application_id("io.github.islet_linux")
        .flags(flags)
        .build();
    app.connect_activate(move |a| ui::build(a, overrides));
    app.run_with_args(&cli.rest)
}
