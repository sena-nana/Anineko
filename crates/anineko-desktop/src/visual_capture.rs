//! Opt-in headless visual capture host (`--features visual-capture -- --visual-capture <dir>`).
//!
//! Hydrates live Bangumi online calendar, seasonal, genre, top-ranked & trending data and
//! preloads real Bangumi cover artwork (with a bounded timeout and graceful offline fallback),
//! applies Anineko's Clear Azure Blue `ThemeDefinition` in both Dark & Light modes, then renders
//! crisp 1440×900 desktop PNGs through `nana-ui-devtools` `OffscreenSnapshots`:
//! - `tracking-dark.png` (honest unauthenticated onboarding state when no token is saved)
//! - `tracking-light.png`
//! - `bangumi-login-dark.png` (Bangumi Account Login modal dialog: Personal Access Token + OAuth2)
//! - `discover-dark.png` (streaming `精选推荐` curated shelves)
//! - `discover-light.png` (streaming `精选推荐` light theme)
//! - `discover-season-dark.png` (`按季度` Year × Quarter filter strip + 5-column poster grid)
//! - `watch-dark.png` (single-line List mode with status icons + top-right switcher)
//! - `watch-grid-dark.png` (5-state pill Grid mode + top-right switcher)
//! - `watch-page-fullscreen-dark.png` (full-bleed Page Fullscreen cinema stage + overlay transport)
//! - `watch-pip-dark.png` (480×270 floating Picture-in-Picture mini-player)
//! - `cache-dark.png`
//! - `library-dark.png`
//! - `library-light.png`
//! - `settings-dark.png` (DX12 player pipeline with NVIDIA RTX VSR & Auto HDR controls)

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anineko_app::{
    AninekoApp, AppAction, DiscoverTab, EpisodeDisplayMode, LiveRuntimeConfig, LiveServiceHooks,
    NoopServiceHooks, Route, WatchViewportMode,
};
use anineko_core::{AppPaths, AppSettings, ThemePreference};
use nana_ui::NanaTextShaper;
use nana_ui::runtime::LayoutViewport;
use nana_ui_devtools::offscreen::{OffscreenSnapshots, Size, write_png};

use crate::shell::AninekoShell;
use crate::theme::{DARK_PALETTE, LIGHT_PALETTE, rgba};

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

    let default_size = Size {
        width: 1440,
        height: 900,
    };
    let pip_size = Size {
        width: 480,
        height: 270,
    };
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
        allow_simulated_player_fallback: true,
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
    // Prioritize loading real Bangumi cover artwork for all visible Tracking, Discover Featured
    // shelves, Seasonal grid, and Local Library subjects (bounded 15s).
    let mut cover_targets: Vec<_> = Vec::new();
    let mut push_unique = |sub: &anineko_core::BangumiSubject| {
        if !cover_targets
            .iter()
            .any(|s: &anineko_core::BangumiSubject| s.id == sub.id)
        {
            cover_targets.push(sub.clone());
        }
    };
    for sub in shell.app.catalog.subjects.iter().take(15) {
        push_unique(sub);
    }
    for sub in shell
        .app
        .seasonal_subjects(shell.app.discover_season_year, shell.app.discover_quarter)
        .into_iter()
        .take(15)
    {
        push_unique(sub);
    }
    for sub in shell.app.same_type_recommendations().1.into_iter().take(8) {
        push_unique(sub);
    }
    for sub in shell.app.featured_genre_subjects().into_iter().take(8) {
        push_unique(sub);
    }
    for sub in shell.app.top_ranked_subjects().into_iter().take(8) {
        push_unique(sub);
    }
    for item in &shell.app.local_media_items {
        if let Some(sid) = item.subject_id
            && let Some(sub) = shell.app.subject(sid)
        {
            push_unique(sub);
        }
    }
    let loaded_covers = shell.textures.preload_covers_blocking(
        &gpu.gpu,
        &cover_targets,
        cover_targets.len(),
        Duration::from_secs(15),
    );
    println!("Loaded {loaded_covers} real Bangumi cover textures");
    shell.sync_textures(&gpu.gpu);
    let textures = shell.textures.registry();

    let dark_clear = rgba(DARK_PALETTE.background);
    let light_clear = rgba(LIGHT_PALETTE.background);

    struct CaptureScenario {
        filename: &'static str,
        route: Route,
        discover_tab: Option<DiscoverTab>,
        episode_mode: Option<EpisodeDisplayMode>,
        viewport_mode: Option<WatchViewportMode>,
        watch_hovered: bool,
        open_bangumi_dialog: bool,
        size: Size,
        theme_pref: ThemePreference,
        clear: [f32; 4],
    }

    let scenarios = [
        CaptureScenario {
            filename: "tracking-dark.png",
            route: Route::Tracking,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "tracking-light.png",
            route: Route::Tracking,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Light,
            clear: light_clear,
        },
        CaptureScenario {
            filename: "bangumi-login-dark.png",
            route: Route::Tracking,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: true,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: Some(EpisodeDisplayMode::List),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-hover-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: Some(EpisodeDisplayMode::List),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_hovered: true,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-grid-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: Some(EpisodeDisplayMode::Grid),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-page-fullscreen-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: None,
            viewport_mode: Some(WatchViewportMode::PageFullscreen),
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-pip-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: None,
            viewport_mode: Some(WatchViewportMode::Pip),
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: pip_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "watch-pip-hover-dark.png",
            route: Route::Watch(watch_subject_id),
            discover_tab: None,
            episode_mode: None,
            viewport_mode: Some(WatchViewportMode::Pip),
            watch_hovered: true,
            open_bangumi_dialog: false,
            size: pip_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "discover-dark.png",
            route: Route::Discover,
            discover_tab: Some(DiscoverTab::Featured),
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "discover-light.png",
            route: Route::Discover,
            discover_tab: Some(DiscoverTab::Featured),
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Light,
            clear: light_clear,
        },
        CaptureScenario {
            filename: "discover-season-dark.png",
            route: Route::Discover,
            discover_tab: Some(DiscoverTab::Seasonal),
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "cache-dark.png",
            route: Route::Cache,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "library-dark.png",
            route: Route::Library,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
        CaptureScenario {
            filename: "library-light.png",
            route: Route::Library,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Light,
            clear: light_clear,
        },
        CaptureScenario {
            filename: "settings-dark.png",
            route: Route::Settings,
            discover_tab: None,
            episode_mode: None,
            viewport_mode: None,
            watch_hovered: false,
            open_bangumi_dialog: false,
            size: default_size,
            theme_pref: ThemePreference::Dark,
            clear: dark_clear,
        },
    ];

    let mut clock = Duration::ZERO;
    for scenario in scenarios {
        if shell.app.bangumi_dialog_open && !scenario.open_bangumi_dialog {
            shell.apply_action(AppAction::CloseBangumiAccountDialog)?;
        }
        shell.apply_action(AppAction::SetTheme(scenario.theme_pref))?;
        if let Some(tab) = scenario.discover_tab {
            shell.apply_action(AppAction::SetDiscoverTab(tab))?;
        }
        if let Some(mode) = scenario.episode_mode {
            shell.apply_action(AppAction::SetEpisodeDisplayMode(mode))?;
        }
        shell.apply_action(AppAction::Navigate(scenario.route))?;
        if let Some(vp_mode) = scenario.viewport_mode {
            shell.apply_action(AppAction::SetWatchViewportMode(vp_mode))?;
        }
        shell.apply_action(AppAction::SetWatchStageHovered(scenario.watch_hovered))?;
        if scenario.open_bangumi_dialog {
            shell.apply_action(AppAction::OpenBangumiAccountDialog)?;
        }
        shell.install_theme()?;
        shell.sync_textures(&gpu.gpu);

        let scenario_viewport =
            LayoutViewport::new(scenario.size.width as f32, scenario.size.height as f32);
        for _ in 0..3 {
            shell.document.flush(scenario_viewport, &mut shaper)?;
            clock += Duration::from_secs(1);
            shell.document.context_mut().advance_animations(clock);
        }
        shell.document.flush(scenario_viewport, &mut shaper)?;

        let pixels = gpu.paint_layers_scaled(
            &[(shell.document.scene(), true)],
            scenario.size,
            1.0,
            scenario.clear,
            Some(&textures),
            None,
        )?;
        let target_path = out_dir.join(scenario.filename);
        write_png(&target_path, scenario.size, &pixels)?;
        println!("Rendered {}", target_path.display());

        if let Some(dir) = &copy_dir {
            copy_snapshot(&target_path, &dir.join(scenario.filename))?;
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
