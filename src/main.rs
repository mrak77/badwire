mod commands;
mod config;
mod error;
mod fsutil;
mod helpers;
mod i18n;
mod logging;
mod parameter_entries;
mod presets;
mod state;
mod tc;
mod tray;
mod ui;
mod updates;

use gtk::prelude::*;
use nix::sys::signal::Signal;
use state::{cleanup_stale_qdisc, AppState};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn main() {
    logging::init();
    tracing::info!("starting BadWire");

    let _instance_lock = match fsutil::acquire_instance_lock() {
        Ok(lock) => lock,
        Err(error) => {
            eprintln!("Failed to lock BadWire state (another instance may be running): {error}");
            process::exit(1);
        }
    };

    if gtk::init().is_err() {
        tracing::error!("failed to initialize GTK");
        eprintln!("Failed to initialize GTK.");
        process::exit(1);
    }

    let app = gtk::Application::new(
        Some("org.mrak77.badwire"),
        gtk::gio::ApplicationFlags::empty(),
    );

    let state = AppState::new();

    let shutdown_flag = Arc::new(AtomicBool::new(false));

    {
        let flag = shutdown_flag.clone();
        if let Err(e) =
            signal_hook::flag::register(nix::sys::signal::Signal::SIGTERM as i32, flag.clone())
        {
            tracing::error!(error = %e, "failed to register SIGTERM handler");
        }
        if let Err(e) = signal_hook::flag::register(Signal::SIGINT as i32, flag) {
            tracing::error!(error = %e, "failed to register SIGINT handler");
        }
    }

    let ui_built = std::rc::Rc::new(std::cell::Cell::new(false));
    app.connect_activate(move |app| {
        if ui_built.get() {
            let windows = app.windows();
            if let Some(window) = windows.first() {
                window.present();
            }
            return;
        }
        ui_built.set(true);

        cleanup_stale_qdisc();
        ui::build_ui(app, state.clone());

        let flag = shutdown_flag.clone();
        let state_quit = state.clone();
        let app_quit = app.clone();
        gtk::glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
            if flag.swap(false, Ordering::Relaxed) {
                tracing::info!("signal received, cleaning up");
                if state_quit.is_active() {
                    if let Some(iface) = state_quit.selected_iface() {
                        let _ = commands::stop_netem(&state_quit, &iface);
                    }
                }
                state_quit.shutdown_tray();
                app_quit.quit();
                return gtk::glib::ControlFlow::Break;
            }
            gtk::glib::ControlFlow::Continue
        });
    });

    app.run();
}
