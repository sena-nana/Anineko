#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capsule;
mod cover_loader;
mod design;
mod notify;
mod shell;
mod smtc;
mod startup;
mod textures;
mod theme;
mod views;
#[cfg(feature = "visual-capture")]
mod visual_capture;

use anineko_core::AppPaths;
use nana_ui::{WindowDescriptor, WindowSurfacePreference};

pub(crate) const APP_ICON_PNG: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/app-icon.png"));

fn main() -> Result<(), nana_ui::HostedRunError> {
    #[cfg(feature = "visual-capture")]
    if std::env::args().any(|arg| arg == "--visual-capture") {
        if let Err(err) = visual_capture::run() {
            eprintln!("Visual capture failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let settings = anineko_app::load_settings(&AppPaths::resolve()).unwrap_or_default();
    let window = WindowDescriptor::new("Anineko")
        .surface(WindowSurfacePreference::NativeWindow)
        .initial_size(
            settings.window_width.max(1280.0),
            settings.window_height.max(820.0),
        )
        .minimum_size(960.0, 640.0)
        .icon(
            nana_ui::window_icon_from_png(APP_ICON_PNG)
                .expect("built-in application icon is a valid PNG"),
        );

    nana_ui::with_startup(startup::startup_options(), || {
        nana_ui::run_runtime::<shell::AninekoShell>(window)
    })
}
