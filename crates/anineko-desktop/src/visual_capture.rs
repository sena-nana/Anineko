//! Opt-in headless visual capture host (`--features visual-capture -- --visual-capture`).
//!
//! Renders full 1440×900 production desktop windows through `nana-ui-devtools`
//! `OffscreenSnapshots` with procedural `HostTexture` anime artwork and BT Piece Map:
//! - `home-dark.png`
//! - `home-light.png`
//! - `detail-dark.png`
//! - `downloads-dark.png`
//! - `player-dark.png`

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anineko_app::{AninekoApp, AppAction, Route};
use anineko_core::ThemePreference;
use nana_ui::runtime::LayoutViewport;
use nana_ui::{NanaTextShaper, ThemeAppearance};
use nana_ui_devtools::offscreen::{OffscreenSnapshots, Size, write_png};

use crate::shell::AninekoShell;

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out_dir = option_value(&args, "--output-dir")
        .or_else(|| option_value(&args, "--visual-capture"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("visual-captures"));
    let copy_dir = option_value(&args, "--copy-to").map(PathBuf::from);

    std::fs::create_dir_all(&out_dir)?;
    if let Some(dir) = &copy_dir {
        std::fs::create_dir_all(dir)?;
    }

    let size = Size {
        width: 1440,
        height: 900,
    };
    let viewport = LayoutViewport::new(size.width as f32, size.height as f32);
    let mut shaper = NanaTextShaper::default();
    let mut gpu = OffscreenSnapshots::new()?;

    let mut shell = AninekoShell::mount(AninekoApp::default())?;
    shell.sync_textures(&gpu.gpu);
    let textures = shell.textures.registry();

    let scenarios: [(&str, Route, ThemePreference, [f32; 4]); 5] = [
        (
            "home-dark.png",
            Route::Home,
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "home-light.png",
            Route::Home,
            ThemePreference::Light,
            [0.97, 0.97, 0.98, 1.0],
        ),
        (
            "detail-dark.png",
            Route::Detail(400_602),
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "downloads-dark.png",
            Route::Downloads,
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "player-dark.png",
            Route::Player,
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
    ];

    let mut clock = Duration::ZERO;
    for (filename, route, theme_pref, clear) in scenarios {
        shell.apply_action(AppAction::SetTheme(theme_pref))?;
        shell.apply_action(AppAction::Navigate(route))?;
        shell.sync_textures(&gpu.gpu);

        let appearance = match theme_pref {
            ThemePreference::Light => ThemeAppearance::Light,
            ThemePreference::Dark | ThemePreference::System => ThemeAppearance::Dark,
        };
        shell.document.context_mut().set_preset_theme(appearance)?;

        // Two settle passes ensure scroll geometry, charts, and theme tokens finish layout cleanly.
        for _ in 0..3 {
            shell.document.flush(viewport, &mut shaper)?;
            clock += Duration::from_secs(1);
            shell.document.context_mut().advance_animations(clock);
        }
        shell.document.flush(viewport, &mut shaper)?;

        let pixels = gpu.paint_layers_scaled(
            &[(shell.document.scene(), true)],
            size,
            1.0,
            clear,
            Some(&textures),
            None,
        )?;
        let target_path = out_dir.join(filename);
        write_png(&target_path, size, &pixels)?;
        println!("Rendered {}", target_path.display());

        if let Some(dir) = &copy_dir {
            copy_snapshot(&target_path, &dir.join(filename))?;
        }
    }

    Ok(())
}

fn option_value(args: &[String], flag: &str) -> Option<String> {
    let idx = args.iter().position(|a| a == flag)?;
    args.get(idx + 1).filter(|v| !v.starts_with("--")).cloned()
}

fn copy_snapshot(src: &Path, dst: &Path) -> Result<(), Box<dyn Error>> {
    std::fs::copy(src, dst)?;
    println!("Copied   {}", dst.display());
    Ok(())
}
