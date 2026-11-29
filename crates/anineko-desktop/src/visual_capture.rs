//! Opt-in headless visual capture host (`--features visual-capture -- --visual-capture <dir>`).
//!
//! Hydrates live Bangumi online calendar & trending data and preloads real Bangumi cover
//! artwork (with a bounded timeout and graceful offline fallback), then renders 5 crisp
//! 1440×900 production desktop PNGs through `nana-ui-devtools` `OffscreenSnapshots`:
//! - `tracking-dark.png`
//! - `tracking-light.png`
//! - `discover-dark.png`
//! - `watch-dark.png`
//! - `cache-dark.png`

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anineko_app::{
    AninekoApp, AppAction, LiveRuntimeConfig, LiveServiceHooks, NoopServiceHooks, Route,
};
use anineko_core::{AppPaths, AppSettings, ThemePreference};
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

    // Start lightweight live Bangumi tracker hooks (no librqbit DHT sockets in headless capture)
    // so `--visual-capture` renders REAL Bangumi online subjects and REAL Japanese anime posters.
    let paths = AppPaths::resolve();
    let settings = AppSettings::default();
    let live_cfg = LiveRuntimeConfig {
        paths: paths.clone(),
        settings,
        offline_mode: false,
        enable_librqbit: false,
        force_simulated_player: true,
    };
    let live_hooks = LiveServiceHooks::start(live_cfg).ok();
    let services: Arc<dyn anineko_app::AppServiceHooks> = match &live_hooks {
        Some(live) => live.clone(),
        None => Arc::new(NoopServiceHooks),
    };

    let mut app = AninekoApp::new(paths, services);
    let hydrated = app.hydrate_from_live_bangumi();
    println!(
        "Bangumi live hydration: {} ({} subjects in catalog)",
        if hydrated {
            "ONLINE"
        } else {
            "OFFLINE FALLBACK"
        },
        app.catalog.subjects.len()
    );

    let watch_subject_id = app
        .subject(400_602)
        .map(|s| s.id)
        .or_else(|| app.catalog.subjects.first().map(|s| s.id))
        .unwrap_or(400_602);

    let mut shell = AninekoShell::mount(app)?;
    // Prioritize loading real Bangumi cover artwork for visible tracking + trending subjects (bounded 10s).
    let loaded_covers = shell.textures.preload_covers_blocking(
        &gpu.gpu,
        &shell.app.catalog.subjects,
        24,
        Duration::from_secs(10),
    );
    println!("Loaded {loaded_covers} real Bangumi cover textures");
    shell.sync_textures(&gpu.gpu);
    let textures = shell.textures.registry();

    let scenarios: [(&str, Route, ThemePreference, [f32; 4]); 5] = [
        (
            "tracking-dark.png",
            Route::Tracking,
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "tracking-light.png",
            Route::Tracking,
            ThemePreference::Light,
            [0.97, 0.97, 0.98, 1.0],
        ),
        (
            "discover-dark.png",
            Route::Discover,
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "watch-dark.png",
            Route::Watch(watch_subject_id),
            ThemePreference::Dark,
            [0.08, 0.09, 0.11, 1.0],
        ),
        (
            "cache-dark.png",
            Route::Cache,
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

    if let Some(live) = live_hooks {
        live.shutdown();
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
