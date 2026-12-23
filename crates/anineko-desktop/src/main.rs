#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod capsule;
mod cover_loader;
mod design;
mod dialogs;
mod layout;
mod notify;
mod shell;
mod shortcuts;
mod smtc;
mod startup;
mod textures;
mod theme;
mod tray;
mod views;
#[cfg(feature = "visual-capture")]
mod visual_capture;

use anineko_core::AppPaths;
use nana_ui::{WindowDescriptor, WindowSurfacePreference};

pub(crate) const APP_ICON_PNG: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/app-icon.png"));

pub(crate) fn should_start_minimized(args: &[String], setting_start_minimized: bool) -> bool {
    setting_start_minimized || args.iter().any(|arg| arg == "--minimized")
}

fn main() -> Result<(), nana_ui::HostedRunError> {
    let args: Vec<String> = std::env::args().collect();

    #[cfg(feature = "visual-capture")]
    if args.iter().any(|arg| arg == "--visual-capture") {
        if let Err(err) = visual_capture::run() {
            eprintln!("Visual capture failed: {err}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let settings = anineko_app::load_settings(&AppPaths::resolve()).unwrap_or_default();
    let start_minimized = should_start_minimized(&args, settings.start_minimized);

    let mut window = WindowDescriptor::new("Anineko")
        .surface(WindowSurfacePreference::Auto)
        .initial_size(
            settings.window_width.clamp(960.0, 3840.0),
            settings.window_height.clamp(640.0, 2160.0),
        )
        .minimum_size(960.0, 640.0)
        .icon(
            nana_ui::window_icon_from_png(APP_ICON_PNG)
                .expect("built-in application icon is a valid PNG"),
        );
    window.initial_position = match (settings.window_x, settings.window_y) {
        (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((x, y)),
        _ => None,
    };
    window.maximized = settings.window_maximized && !start_minimized;
    window.constrain_to_work_area = true;
    if start_minimized {
        window = window.skip_taskbar(true).focus_on_show(false);
    }

    nana_ui::with_startup(startup::startup_options(), || {
        nana_ui::run_runtime::<shell::AninekoShell>(window)
    })
}
