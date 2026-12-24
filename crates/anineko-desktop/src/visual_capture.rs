//! Opt-in headless visual capture & offscreen regression suite
//! (`--features visual-capture -- --visual-capture <dir>`).
//!
//! Design & isolation guarantees:
//! - Uses an isolated temporary `AppPaths::from_root(...)` workspace by default so host
//!   `%LOCALAPPDATA%\Anineko` credentials, download queues, and folders never leak into captures
//!   (pass `--use-live-profile` to inspect live host state, or `--offline` to skip Bingumi HTTP).
//! - Exports PNGs via `OffscreenSnapshots::paint_layers_scaled_image(...).into_png_srgb()` +
//!   `write_png_with_metadata` (linear-premultiplied sRGB -> straight-alpha sRGB PNG contract).
//! - Covers empty onboarding + populated Tracking, Discover (Featured/Seasonal/Schedule/Index),
//!   Watch (Playing frame via `SimulatedFrameGenerator`, unhovered vs hovered overlay, Grid, Sources,
//!   Speed overlay card, PageFullscreen, PiP edge-progress vs hovered), Cache + RSS, Library +
//!   dismissible directory chips, Settings Dark/Light/HiDPI 1.5x/Narrow 1024x720, and Bangumi
//!   login modals.
//! - Runs automated Accessibility tree invariants, layout geometry assertions (Toolbar <= 64px,
//!   StatusBar <= 44px, 16:9 stage ratio, finite bounds), non-degenerate pixel checks, and
//!   real `pixel_diff` hover state checks on every run.

use anineko_app::impl_noop_services;
use anineko_app::services::PlaybackHooks;
use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anineko_app::{
    AccountAction, AninekoApp, AppAction, AppServiceHooks, DanmakuAction, DiscoverAction,
    DiscoverQuarter, DiscoverSeasonYear, DiscoverTab, DownloadAction, DownloadFilter,
    EpisodeDisplayMode, FollowTarget, LibraryAction, LiveRuntimeConfig, LiveServiceHooks,
    LocalBangumiMergeSummary, LocalLibraryFilter, LocalLibraryOrigin, LocalMediaItem,
    PlaybackAction, Route, RssAction, ScheduleViewMode, SettingsAction, SettingsSection,
    ShellAction, SourceAction, SourceDialogTab, TrackingAction, TrackingViewMode,
    WatchOverlayPanel, WatchSideTab, WatchViewportMode, rich_demo_catalog,
};
use anineko_core::{
    AirDay, AppPaths, AppSettings, CollectionStatus, EpisodeStatus, RssRuleAction, RssRuleKind,
    RssSubscriptionRule, ScheduleDay, ScheduleEntry, SpeedLimitMode, ThemePreference,
    WatchHistoryEntry,
};
use anineko_media::{RenderPipelineMode, SimulatedFrameGenerator, VideoFrameSlot};
use nana_ui::NanaTextShaper;
use nana_ui::runtime::{LayoutViewport, NodeKind};
use nana_ui_devtools::offscreen::{OffscreenSnapshots, Size, write_png_with_metadata};

use crate::shell::AninekoShell;
use crate::theme::{DARK_PALETTE, LIGHT_PALETTE, rgba};

struct OfflineCaptureServiceHooks {
    frame_slot: Arc<VideoFrameSlot>,
}

impl OfflineCaptureServiceHooks {
    fn new() -> Self {
        Self {
            frame_slot: Arc::new(VideoFrameSlot::new()),
        }
    }
}

impl PlaybackHooks for OfflineCaptureServiceHooks {
    fn video_frame_slot(&self) -> Option<Arc<VideoFrameSlot>> {
        Some(Arc::clone(&self.frame_slot))
    }
}

impl_noop_services!(OfflineCaptureServiceHooks: BangumiHooks, SourceHooks, DownloadHooks, LibraryHooks, DanmakuHooks, NetworkHooks);

struct TempWorkspaceGuard {
    root: Option<PathBuf>,
}

impl TempWorkspaceGuard {
    fn new(root: PathBuf) -> Self {
        Self { root: Some(root) }
    }
}

impl Drop for TempWorkspaceGuard {
    fn drop(&mut self) {
        if let Some(dir) = self.root.take() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FixtureStage {
    UnauthenticatedEmpty,
    Populated,
}

/// A dialog in the state a scenario shows it in.
#[derive(Clone, Copy)]
enum DialogCase {
    BangumiAccount,
    HomeLayout,
    NewDownload,
    AddLibrary,
    DeleteDownload,
    SourceSubscription,
    SourceJson,
    SourceServer,
    RssRule,
    MergeLocal,
    LocalEpisodes,
    BangumiBind,
    CloseConfirm,
    Follow,
}

impl DialogCase {
    fn open(self, shell: &mut AninekoShell) -> Result<(), Box<dyn Error>> {
        let group = shell
            .app
            .local_library_groups_for_filter(LocalLibraryFilter::All)
            .into_iter()
            .max_by_key(|group| group.episode_count)
            .and_then(|group| group.subject_id)
            .map(|subject_id| format!("sid:{subject_id}"))
            .unwrap_or_default();
        let action: AppAction = match self {
            Self::BangumiAccount => AccountAction::OpenBangumiAccountDialog.into(),
            Self::HomeLayout => ShellAction::OpenHomeLayoutDialog.into(),
            Self::NewDownload => DownloadAction::OpenNewDownloadDialog(None).into(),
            Self::AddLibrary => LibraryAction::OpenAddLibraryDialog.into(),
            Self::DeleteDownload => {
                let task = shell.app.catalog.downloads.first();
                let id = task.ok_or("no download fixture")?.id.clone();
                DownloadAction::OpenDeleteDownloadDialog(id).into()
            }
            Self::SourceSubscription => {
                SourceAction::OpenSourceDialog(SourceDialogTab::AnimekoSubscription).into()
            }
            Self::SourceJson => SourceAction::OpenSourceDialog(SourceDialogTab::RuleJson).into(),
            Self::SourceServer => {
                SourceAction::OpenSourceDialog(SourceDialogTab::CustomServer).into()
            }
            Self::RssRule => RssAction::OpenRssRuleDialog(None).into(),
            Self::MergeLocal => {
                shell.app.account.pending_local_merge = Some(LocalBangumiMergeSummary {
                    collection_count: 4,
                    watched_episode_count: 27,
                });
                // Any action brings the dialogs in line with the state above.
                TrackingAction::SetTrackingViewMode(shell.app.tracking.view_mode).into()
            }
            Self::LocalEpisodes => LibraryAction::OpenLocalEpisodesDrawer(group).into(),
            Self::BangumiBind => LibraryAction::OpenBangumiBindDialog {
                group_key: group,
                initial_query: String::new(),
            }
            .into(),
            Self::CloseConfirm => ShellAction::OpenCloseConfirmDialog.into(),
            Self::Follow => {
                shell.app.tracking.follow_prompt = Some(FollowTarget::AllAiring);
                TrackingAction::SetTrackingViewMode(shell.app.tracking.view_mode).into()
            }
        };
        shell.apply_action(action)?;
        Ok(())
    }
}

#[derive(Clone)]
struct CaptureScenario {
    filename: &'static str,
    stage: FixtureStage,
    route: Route,
    discover_tab: Option<DiscoverTab>,
    schedule_view_mode: Option<ScheduleViewMode>,
    tracking_view_mode: Option<TrackingViewMode>,
    download_filter: Option<DownloadFilter>,
    watch_side_tab: Option<WatchSideTab>,
    watch_overlay: Option<WatchOverlayPanel>,
    episode_mode: Option<EpisodeDisplayMode>,
    viewport_mode: Option<WatchViewportMode>,
    watch_playing: bool,
    watch_hovered: bool,
    /// Dialog to open over the route.
    dialog: Option<DialogCase>,
    sidebar_expanded: bool,
    /// Selects the first download so the inspector is open.
    inspect_download: bool,
    /// Selects the first two downloads for a batch operation.
    select_downloads: bool,
    settings_section: Option<SettingsSection>,
    logical_size: Size,
    scale_factor: f32,
    theme_pref: ThemePreference,
    clear: [f32; 4],
}

pub(crate) fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out_dir = option_value(&args, "--output-dir")
        .or_else(|| option_value(&args, "--visual-capture"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("visual-captures"));
    let copy_dir = option_value(&args, "--copy-to").map(PathBuf::from);
    let use_live_profile = has_flag(&args, "--use-live-profile");
    let offline = has_flag(&args, "--offline");

    std::fs::create_dir_all(&out_dir)?;
    if let Some(dir) = &copy_dir {
        std::fs::create_dir_all(dir)?;
    }

    let temp_root =
        std::env::temp_dir().join(format!("anineko-visual-capture-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_root);
    let paths = AppPaths::from_root(temp_root.clone());
    paths.ensure_dirs()?;
    let _temp_guard = TempWorkspaceGuard::new(temp_root);

    let settings = if use_live_profile {
        let live_paths = AppPaths::resolve();
        let live_tracker_cache = live_paths.cache_dir.join("tracker_cache.json");
        if live_tracker_cache.is_file() {
            let _ = std::fs::copy(
                &live_tracker_cache,
                paths.cache_dir.join("tracker_cache.json"),
            );
        }
        anineko_app::load_settings(&live_paths).unwrap_or_default()
    } else {
        AppSettings::default()
    };

    let default_size = Size {
        width: 1440,
        height: 900,
    };
    let narrow_size = Size {
        width: 1024,
        height: 720,
    };
    let hd_16x9_size = Size {
        width: 1280,
        height: 720,
    };
    let pip_size = Size {
        width: 480,
        height: 270,
    };

    let mut shaper = NanaTextShaper::default();
    let mut gpu = OffscreenSnapshots::new()?;

    let live_hooks = if offline {
        None
    } else {
        LiveServiceHooks::start(LiveRuntimeConfig {
            paths: paths.clone(),
            settings: settings.clone(),
            offline_mode: false,
            enable_librqbit: false,
            force_simulated_player: true,
            allow_simulated_player_fallback: true,
        })
        .ok()
    };
    let services: Arc<dyn AppServiceHooks> = match &live_hooks {
        Some(live) => live.clone(),
        None => Arc::new(OfflineCaptureServiceHooks::new()),
    };

    let mut app = AninekoApp::new(paths, services);
    app.settings = settings;
    if !offline {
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
    } else {
        println!(
            "Bangumi offline capture mode ({} demo subjects)",
            app.catalog.subjects.len()
        );
    }

    let watch_subject_id = app
        .subject(400_602)
        .map(|s| s.id)
        .or_else(|| app.catalog.subjects.first().map(|s| s.id))
        .unwrap_or(400_602);

    let mut shell = AninekoShell::mount(app)?;
    shell.textures.set_offline_mode(offline);

    // Gather subjects whose Bangumi covers should be preloaded onto the offscreen GPU.
    let mut cover_targets: Vec<_> = Vec::new();
    let mut push_unique = |sub: &anineko_core::BangumiSubject| {
        if !cover_targets
            .iter()
            .any(|s: &anineko_core::BangumiSubject| s.id == sub.id)
        {
            cover_targets.push(sub.clone());
        }
    };
    for sub in shell.app.catalog.subjects.iter().take(18) {
        push_unique(sub);
    }
    for sub in shell
        .app
        .seasonal_subjects(shell.app.discover.season_year, shell.app.discover.quarter)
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
    let loaded_covers = shell.textures.preload_covers_blocking(
        &gpu.gpu,
        &cover_targets,
        cover_targets.len(),
        Duration::from_secs(15),
    );
    println!("Loaded {loaded_covers} real Bangumi cover textures");
    shell.sync_textures(&gpu.gpu);
    let textures = shell.textures.registry();

    let dark_clear = rgba(DARK_PALETTE.header);
    let light_clear = rgba(LIGHT_PALETTE.header);

    let make =
        |filename: &'static str, stage: FixtureStage, route: Route, theme_pref: ThemePreference| {
            CaptureScenario {
                filename,
                stage,
                route,
                discover_tab: None,
                schedule_view_mode: None,
                tracking_view_mode: None,
                download_filter: None,
                watch_side_tab: None,
                watch_overlay: None,
                episode_mode: None,
                viewport_mode: None,
                watch_playing: false,
                watch_hovered: false,
                dialog: None,
                sidebar_expanded: false,
                inspect_download: false,
                select_downloads: false,
                settings_section: None,
                logical_size: default_size,
                scale_factor: 1.0,
                theme_pref,
                clear: match theme_pref {
                    ThemePreference::Dark => dark_clear,
                    _ => light_clear,
                },
            }
        };

    let scenarios = vec![
        // 1. Unauthenticated onboarding empty state + login dialogs
        make(
            "tracking-empty-dark.png",
            FixtureStage::UnauthenticatedEmpty,
            Route::Tracking,
            ThemePreference::Dark,
        ),
        CaptureScenario {
            dialog: Some(DialogCase::BangumiAccount),
            ..make(
                "bangumi-login-dark.png",
                FixtureStage::UnauthenticatedEmpty,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::BangumiAccount),
            ..make(
                "bangumi-login-light.png",
                FixtureStage::UnauthenticatedEmpty,
                Route::Tracking,
                ThemePreference::Light,
            )
        },
        // 2. Populated Tracking views (poster grid + TrackingRows + Dark/Light)
        make(
            "tracking-dark.png",
            FixtureStage::Populated,
            Route::Tracking,
            ThemePreference::Dark,
        ),
        make(
            "tracking-light.png",
            FixtureStage::Populated,
            Route::Tracking,
            ThemePreference::Light,
        ),
        CaptureScenario {
            tracking_view_mode: Some(TrackingViewMode::TrackingRows),
            ..make(
                "tracking-rows-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            logical_size: narrow_size,
            ..make(
                "tracking-narrow-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            sidebar_expanded: true,
            ..make(
                "sidebar-expanded-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::HomeLayout),
            ..make(
                "home-layout-dialog-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        // 3. Weekly Schedule & Discover views (Featured Spotlight / Seasonal / Index)
        make(
            "schedule-dark.png",
            FixtureStage::Populated,
            Route::Schedule,
            ThemePreference::Dark,
        ),
        make(
            "schedule-light.png",
            FixtureStage::Populated,
            Route::Schedule,
            ThemePreference::Light,
        ),
        CaptureScenario {
            schedule_view_mode: Some(ScheduleViewMode::WeeklyCompact),
            ..make(
                "schedule-weekly-dark.png",
                FixtureStage::Populated,
                Route::Schedule,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            schedule_view_mode: Some(ScheduleViewMode::WeeklyCompact),
            ..make(
                "schedule-weekly-light.png",
                FixtureStage::Populated,
                Route::Schedule,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            discover_tab: Some(DiscoverTab::Featured),
            ..make(
                "discover-dark.png",
                FixtureStage::Populated,
                Route::Discover,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            discover_tab: Some(DiscoverTab::Featured),
            ..make(
                "discover-light.png",
                FixtureStage::Populated,
                Route::Discover,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            discover_tab: Some(DiscoverTab::Seasonal),
            ..make(
                "discover-season-dark.png",
                FixtureStage::Populated,
                Route::Discover,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            discover_tab: Some(DiscoverTab::Index),
            ..make(
                "discover-index-dark.png",
                FixtureStage::Populated,
                Route::Discover,
                ThemePreference::Dark,
            )
        },
        // 3b. Standalone Anime Detail views (Dark / Light)
        make(
            "detail-dark.png",
            FixtureStage::Populated,
            Route::Detail(watch_subject_id),
            ThemePreference::Dark,
        ),
        make(
            "detail-light.png",
            FixtureStage::Populated,
            Route::Detail(watch_subject_id),
            ThemePreference::Light,
        ),
        CaptureScenario {
            watch_side_tab: Some(WatchSideTab::Info),
            ..make(
                "detail-info-dark.png",
                FixtureStage::Populated,
                Route::Detail(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        // 4. Watch views (Playing simulated video frame, hover delta, Grid, Sources, Overlay, PiP)
        CaptureScenario {
            episode_mode: Some(EpisodeDisplayMode::List),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_side_tab: Some(WatchSideTab::Episodes),
            watch_playing: true,
            watch_hovered: false,
            ..make(
                "watch-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            episode_mode: Some(EpisodeDisplayMode::List),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_side_tab: Some(WatchSideTab::Episodes),
            watch_playing: true,
            watch_hovered: false,
            ..make(
                "watch-light.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            episode_mode: Some(EpisodeDisplayMode::List),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_side_tab: Some(WatchSideTab::Episodes),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-hover-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            episode_mode: Some(EpisodeDisplayMode::Grid),
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_side_tab: Some(WatchSideTab::Episodes),
            watch_playing: true,
            watch_hovered: false,
            ..make(
                "watch-grid-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_overlay: Some(WatchOverlayPanel::Sources),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-sources-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_overlay: Some(WatchOverlayPanel::Episodes),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-overlay-episodes-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_side_tab: Some(WatchSideTab::Episodes),
            watch_overlay: Some(WatchOverlayPanel::Speed),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-overlay-speed-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_overlay: Some(WatchOverlayPanel::Enhancement),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-settings-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Normal),
            watch_playing: true,
            watch_hovered: true,
            logical_size: hd_16x9_size,
            ..make(
                "watch-16x9-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::PageFullscreen),
            watch_playing: true,
            watch_hovered: true,
            ..make(
                "watch-page-fullscreen-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Pip),
            watch_playing: true,
            watch_hovered: false,
            logical_size: pip_size,
            ..make(
                "watch-pip-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            viewport_mode: Some(WatchViewportMode::Pip),
            watch_playing: true,
            watch_hovered: true,
            logical_size: pip_size,
            ..make(
                "watch-pip-hover-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        // 5. Cache (Active tasks + Inspector + RSS tab)
        CaptureScenario {
            download_filter: Some(DownloadFilter::All),
            ..make(
                "cache-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            download_filter: Some(DownloadFilter::All),
            select_downloads: true,
            ..make(
                "cache-select-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            download_filter: Some(DownloadFilter::All),
            ..make(
                "cache-light.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            download_filter: Some(DownloadFilter::All),
            logical_size: narrow_size,
            ..make(
                "cache-narrow-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            download_filter: Some(DownloadFilter::All),
            inspect_download: true,
            ..make(
                "cache-inspector-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            download_filter: Some(DownloadFilter::RssSubscriptions),
            ..make(
                "cache-rss-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        // 6. Populated Local Library (poster wall + dismissible dir chips)
        make(
            "library-dark.png",
            FixtureStage::Populated,
            Route::Library,
            ThemePreference::Dark,
        ),
        make(
            "library-light.png",
            FixtureStage::Populated,
            Route::Library,
            ThemePreference::Light,
        ),
        // 7. Settings (Dark, Light, HiDPI 1.5x, Narrow 1024x720)
        make(
            "settings-dark.png",
            FixtureStage::Populated,
            Route::Settings,
            ThemePreference::Dark,
        ),
        make(
            "settings-light.png",
            FixtureStage::Populated,
            Route::Settings,
            ThemePreference::Light,
        ),
        CaptureScenario {
            settings_section: Some(SettingsSection::Download),
            ..make(
                "settings-download-dark.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            settings_section: Some(SettingsSection::Shortcuts),
            ..make(
                "settings-shortcuts-light.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            settings_section: Some(SettingsSection::Advanced),
            ..make(
                "settings-advanced-light.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            settings_section: Some(SettingsSection::Playback),
            // Tall enough to show the danmaku rules below the player options.
            logical_size: Size {
                width: 1440,
                height: 1500,
            },
            ..make(
                "settings-playback-dark.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            scale_factor: 1.5,
            ..make(
                "settings-hidpi-150-dark.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            logical_size: narrow_size,
            ..make(
                "settings-narrow-light.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Light,
            )
        },
        // Remaining dialogs, one theme each
        CaptureScenario {
            dialog: Some(DialogCase::NewDownload),
            ..make(
                "dialog-new-download-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::AddLibrary),
            ..make(
                "dialog-add-library-dark.png",
                FixtureStage::Populated,
                Route::Library,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::DeleteDownload),
            ..make(
                "dialog-delete-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::SourceSubscription),
            ..make(
                "dialog-source-subscription-dark.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::SourceJson),
            ..make(
                "dialog-source-json-dark.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::SourceServer),
            ..make(
                "dialog-source-server-light.png",
                FixtureStage::Populated,
                Route::Settings,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::RssRule),
            ..make(
                "dialog-rss-rule-dark.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::RssRule),
            ..make(
                "dialog-rss-rule-light.png",
                FixtureStage::Populated,
                Route::Cache,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::MergeLocal),
            ..make(
                "dialog-merge-local-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::Follow),
            ..make(
                "dialog-follow-dark.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::LocalEpisodes),
            ..make(
                "dialog-local-episodes-dark.png",
                FixtureStage::Populated,
                Route::Library,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::BangumiBind),
            ..make(
                "dialog-bangumi-bind-dark.png",
                FixtureStage::Populated,
                Route::Library,
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            dialog: Some(DialogCase::CloseConfirm),
            ..make(
                "dialog-close-confirm-light.png",
                FixtureStage::Populated,
                Route::Tracking,
                ThemePreference::Light,
            )
        },
        CaptureScenario {
            watch_overlay: Some(WatchOverlayPanel::Tracks),
            watch_hovered: true,
            watch_playing: true,
            ..make(
                "watch-panel-settings-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            watch_overlay: Some(WatchOverlayPanel::Danmaku),
            watch_hovered: true,
            watch_playing: true,
            ..make(
                "watch-panel-danmaku-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            watch_overlay: Some(WatchOverlayPanel::Episodes),
            watch_hovered: true,
            watch_playing: true,
            ..make(
                "watch-panel-episodes-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
        CaptureScenario {
            watch_overlay: Some(WatchOverlayPanel::Sources),
            watch_hovered: true,
            watch_playing: true,
            ..make(
                "watch-panel-sources-dark.png",
                FixtureStage::Populated,
                Route::Watch(watch_subject_id),
                ThemePreference::Dark,
            )
        },
    ];

    let mut saved_collections: Option<Vec<(u64, Option<CollectionStatus>, u32)>> = None;
    let mut saved_history: Option<Vec<WatchHistoryEntry>> = None;
    if !use_live_profile {
        saved_collections = Some(
            shell
                .app
                .catalog
                .subjects
                .iter()
                .map(|s| (s.id, s.collection, s.watched_episodes))
                .collect(),
        );
        saved_history = Some(shell.app.watch_history.clone());
        for s in &mut shell.app.catalog.subjects {
            s.collection = None;
            s.watched_episodes = 0;
        }
        shell.app.watch_history.clear();
    }

    let mut seeded_populated = false;
    let mut clock = Duration::ZERO;
    let mut watch_unhovered_pixels: Option<(Size<u32>, Vec<u8>)> = None;
    let mut watch_hovered_pixels: Option<(Size<u32>, Vec<u8>)> = None;
    let mut pip_unhovered_pixels: Option<(Size<u32>, Vec<u8>)> = None;
    let mut pip_hovered_pixels: Option<(Size<u32>, Vec<u8>)> = None;

    for scenario in scenarios {
        if scenario.stage == FixtureStage::Populated && !seeded_populated {
            if !use_live_profile {
                if let Some(cols) = saved_collections.take() {
                    for (sid, col, ep) in cols {
                        if let Some(s) = shell.app.catalog.subjects.iter_mut().find(|x| x.id == sid)
                        {
                            s.collection = col;
                            s.watched_episodes = ep;
                        }
                    }
                }
                if let Some(hist) = saved_history.take() {
                    shell.app.watch_history = hist;
                }
                seed_populated_fixtures(&mut shell, watch_subject_id);
            }
            publish_simulated_playback_frame(&mut shell);
            seeded_populated = true;
        }

        while let Some(open) = shell.app.active_modal() {
            shell.apply_action(open.close_action())?;
        }
        if shell.app.settings.sidebar_expanded != scenario.sidebar_expanded {
            shell.apply_action(ShellAction::ToggleSidebarExpanded)?;
        }
        shell.apply_action(SettingsAction::SetTheme(scenario.theme_pref))?;
        if let Some(tab) = scenario.discover_tab {
            shell.apply_action(DiscoverAction::SetDiscoverTab(tab))?;
            if tab == DiscoverTab::Seasonal
                && shell
                    .app
                    .seasonal_subjects(shell.app.discover.season_year, shell.app.discover.quarter)
                    .is_empty()
            {
                shell.apply_action(DiscoverAction::SelectFeaturedSeason {
                    year: DiscoverSeasonYear::Y2024,
                    quarter: DiscoverQuarter::All,
                })?;
            }
        }
        if matches!(scenario.route, Route::Schedule) {
            shell.apply_action(DiscoverAction::SetScheduleViewMode(
                scenario
                    .schedule_view_mode
                    .unwrap_or(ScheduleViewMode::DailyGrid),
            ))?;
        }
        if let Some(mode) = scenario.tracking_view_mode {
            shell.apply_action(TrackingAction::SetTrackingViewMode(mode))?;
        }
        if let Some(filter) = scenario.download_filter {
            shell.apply_action(DownloadAction::SetDownloadFilter(filter))?;
        }
        if shell.app.downloads.inspector_open != scenario.inspect_download {
            match shell.app.catalog.downloads.first().map(|t| t.id.clone()) {
                Some(id) if scenario.inspect_download => {
                    shell.apply_action(DownloadAction::SelectDownload(id))?;
                }
                _ => shell.apply_action(DownloadAction::ToggleCacheInspector)?,
            }
        }
        if shell.app.downloads.selection.is_some() != scenario.select_downloads {
            shell.apply_action(DownloadAction::SetDownloadSelecting(
                scenario.select_downloads,
            ))?;
            if scenario.select_downloads {
                let ids: Vec<_> = shell.app.catalog.downloads.iter().take(2).collect();
                let ids: Vec<_> = ids.into_iter().map(|task| task.id.clone()).collect();
                for id in ids {
                    shell.apply_action(DownloadAction::ToggleDownloadSelected(id))?;
                }
            }
        }
        if matches!(scenario.route, Route::Settings) {
            shell.apply_action(ShellAction::SetSettingsSection(
                scenario.settings_section.unwrap_or_default(),
            ))?;
            shell.app.settings.download.speed_limit_mode =
                if scenario.settings_section == Some(SettingsSection::Download) {
                    SpeedLimitMode::Scheduled
                } else {
                    SpeedLimitMode::Unlimited
                };
            shell.apply_action(ShellAction::SetSettingsSection(
                scenario.settings_section.unwrap_or_default(),
            ))?;
        }
        if let Some(mode) = scenario.episode_mode {
            shell.apply_action(PlaybackAction::SetEpisodeDisplayMode(mode))?;
        }
        shell.set_viewport_size((
            scenario.logical_size.width as f32,
            scenario.logical_size.height as f32,
        ));
        shell.apply_action(ShellAction::Navigate(scenario.route))?;
        if matches!(scenario.route, Route::Detail(_)) && scenario.watch_side_tab.is_none() {
            shell.apply_action(PlaybackAction::SelectWatchSideTab(WatchSideTab::Episodes))?;
        }
        if let Some(side_tab) = scenario.watch_side_tab {
            shell.apply_action(PlaybackAction::SelectWatchSideTab(side_tab))?;
            if side_tab == WatchSideTab::Sources {
                let active_sid = shell.app.active_watch_subject().id;
                let active_ep = shell.app.playback.episode_number;
                if shell
                    .app
                    .sources_for_episode(active_sid, Some(active_ep))
                    .is_empty()
                {
                    let mut demo_sources = rich_demo_catalog().sources;
                    for src in &mut demo_sources {
                        src.episode = Some(active_ep);
                    }
                    shell.app.catalog.sources = demo_sources;
                    shell.app.sources.subject_id = Some(active_sid);
                    shell.app.sources.episode = Some(active_ep);
                }
            }
        }
        let scenario_viewport = LayoutViewport::new(
            scenario.logical_size.width as f32,
            scenario.logical_size.height as f32,
        );
        if let Some(vp_mode) = scenario.viewport_mode {
            shell.apply_action(PlaybackAction::SetWatchViewportMode(vp_mode))?;
        }
        if scenario.watch_playing {
            shell.app.playback.duration_secs = 1440.0;
            shell.app.playback.position_secs = 342.0;
            shell.app.playback.buffered_until_secs = 520.0;
            shell.app.playback.source_label = "LoliHouse · 1080p HEVC · 直连秒播".into();
            shell.apply_action(PlaybackAction::SetPlaybackPlaying(true))?;
            shell.apply_action(PlaybackAction::SeekPlayback(342.0))?;
            publish_simulated_playback_frame(&mut shell);
        }
        shell.install_theme()?;
        shell.document.flush(scenario_viewport, &mut shaper)?;
        if let Some(panel) = scenario.watch_overlay {
            if panel == WatchOverlayPanel::Sources {
                let active_sid = shell.app.active_watch_subject().id;
                let active_ep = shell.app.playback.episode_number;
                if shell
                    .app
                    .sources_for_episode(active_sid, Some(active_ep))
                    .is_empty()
                {
                    let mut demo_sources = rich_demo_catalog().sources;
                    for src in &mut demo_sources {
                        src.episode = Some(active_ep);
                    }
                    shell.app.catalog.sources = demo_sources;
                    shell.app.sources.subject_id = Some(active_sid);
                    shell.app.sources.episode = Some(active_ep);
                }
            }
            if shell.app.watch.overlay_panel != panel {
                shell.apply_action(AppAction::Playback(
                    PlaybackAction::ToggleWatchOverlayPanel(panel),
                ))?;
            }
        } else if shell.app.watch.overlay_panel != WatchOverlayPanel::None {
            shell.apply_action(PlaybackAction::CloseWatchOverlayPanel)?;
        }
        shell.apply_action(PlaybackAction::SetWatchStageHovered(scenario.watch_hovered))?;
        if let Some(dialog) = scenario.dialog {
            dialog.open(&mut shell)?;
        }
        shell.sync_textures(&gpu.gpu);

        for _ in 0..3 {
            shell.document.flush(scenario_viewport, &mut shaper)?;
            clock += Duration::from_secs(1);
            shell.document.context_mut().advance_animations(clock);
        }
        shell.document.flush(scenario_viewport, &mut shaper)?;

        assert_scenario_invariants(&shell, &scenario)?;

        let physical_size = Size {
            width: ((scenario.logical_size.width as f32) * scenario.scale_factor).round() as u32,
            height: ((scenario.logical_size.height as f32) * scenario.scale_factor).round() as u32,
        };
        let snapshot = gpu.paint_layers_scaled_image(
            &[(shell.document.scene(), true)],
            physical_size,
            scenario.scale_factor,
            scenario.clear,
            Some(&textures),
            None,
        )?;
        let png_image = snapshot.into_png_srgb()?;
        assert_non_degenerate_pixels(scenario.filename, png_image.pixels())?;

        match scenario.filename {
            "watch-dark.png" => {
                watch_unhovered_pixels = Some((physical_size, png_image.pixels().to_vec()));
            }
            "watch-hover-dark.png" => {
                watch_hovered_pixels = Some((physical_size, png_image.pixels().to_vec()));
            }
            "watch-pip-dark.png" => {
                pip_unhovered_pixels = Some((physical_size, png_image.pixels().to_vec()));
            }
            "watch-pip-hover-dark.png" => {
                pip_hovered_pixels = Some((physical_size, png_image.pixels().to_vec()));
            }
            _ => {}
        }

        let target_path = out_dir.join(scenario.filename);
        write_png_with_metadata(&target_path, &png_image)?;
        println!(
            "Rendered {} ({}x{}, scale {:.2}x)",
            target_path.display(),
            physical_size.width,
            physical_size.height,
            scenario.scale_factor
        );

        if let Some(dir) = &copy_dir {
            copy_snapshot(&target_path, &dir.join(scenario.filename))?;
        }
    }

    if let (Some((s1, a)), Some((s2, b))) = (watch_unhovered_pixels, watch_hovered_pixels) {
        assert_eq!(s1, s2);
        let changed = count_changed_pixels(&a, &b);
        if changed == 0 {
            return Err("watch-dark vs watch-hover-dark rendered identical pixels; overlay visibility broken".into());
        }
        println!("Verified Watch hover overlay diff: {changed} changed pixels");
    }
    if let (Some((s1, a)), Some((s2, b))) = (pip_unhovered_pixels, pip_hovered_pixels) {
        assert_eq!(s1, s2);
        let changed = count_changed_pixels(&a, &b);
        if changed == 0 {
            return Err("watch-pip-dark vs watch-pip-hover-dark rendered identical pixels; PiP hover/edge-progress broken".into());
        }
        println!("Verified PiP hover/edge-progress diff: {changed} changed pixels");
    }

    if let Some(live) = live_hooks {
        live.shutdown();
    }

    Ok(())
}

/// Seeds deterministic populated fixtures (never touching host `%LOCALAPPDATA%` when isolated).
fn seed_populated_fixtures(shell: &mut AninekoShell, watch_subject_id: u64) {
    let demo = rich_demo_catalog();
    let app = &mut shell.app;

    // 1. Ensure Tracking has Watching items (preferring hydrated online subjects so covers match).
    let mut watching_count = 0usize;
    for sub in &mut app.catalog.subjects {
        if sub.collection == Some(CollectionStatus::Watching) {
            watching_count += 1;
        }
    }
    if watching_count < 5 {
        for (idx, sub) in app.catalog.subjects.iter_mut().enumerate() {
            if sub.collection.is_none() {
                sub.collection = Some(CollectionStatus::Watching);
                sub.watched_episodes = ((idx as u32) % 8)
                    .saturating_add(1)
                    .min(sub.total_episodes.max(1));
                watching_count += 1;
                if watching_count >= 5 {
                    break;
                }
            }
        }
    }
    if app.watch_history.is_empty() {
        for (idx, sub) in app.catalog.subjects.iter().take(3).enumerate() {
            // Resume at the first episode that is not finished, as real history would.
            let next = sub
                .episodes
                .iter()
                .find(|e| !matches!(e.status, EpisodeStatus::Watched | EpisodeStatus::Unaired));
            app.watch_history.push(WatchHistoryEntry {
                id: format!("fixture-hist-{idx}"),
                subject_id: Some(sub.id),
                title: sub.display_title().to_owned(),
                poster_url: sub.cover_url().to_owned(),
                episode_id: next.map(|e| e.id),
                episode_number: next.map_or((idx as f32) + 1.0, |e| e.number),
                episode_title: next.map_or_else(String::new, |e| e.display_title().to_owned()),
                position_secs: 425.0,
                duration_secs: 1440.0,
                source_label: "LoliHouse · 1080p".into(),
                local_path: None,
                last_watched_unix: 1_735_000_000 - (idx as u64) * 3600,
            });
        }
    }

    // 1a. Specials and a sequel for the detail page.
    let related: Vec<_> = app
        .catalog
        .subjects
        .iter()
        .filter(|s| s.id != watch_subject_id)
        .take(2)
        .zip(["前传", "续集"])
        .map(|(s, relation)| anineko_core::RelatedSubject {
            id: s.id,
            name: s.name.clone(),
            name_cn: s.name_cn.clone(),
            relation: relation.into(),
            images: s.images.clone(),
        })
        .collect();
    if let Some(sub) = app
        .catalog
        .subjects
        .iter_mut()
        .find(|s| s.id == watch_subject_id)
    {
        if sub.related.is_empty() {
            sub.related = related;
        }
        if sub.specials.is_empty() {
            sub.specials = sub.episodes.iter().take(2).cloned().collect();
            for (i, ep) in sub.specials.iter_mut().enumerate() {
                ep.id = 90_000_000 + i as u64;
                ep.number = anineko_core::special_episode_number((i + 1) as f32);
                ep.status = EpisodeStatus::Unwatched;
            }
        }
    }

    // 1b. Ensure Weekly Schedule has populated entries built from hydrated subjects if empty.
    if app.catalog.schedule.is_empty() && !app.catalog.subjects.is_empty() {
        let times = ["21:30", "22:00", "23:00", "23:30", "00:00", "01:05"];
        let mut cursor = 0usize;
        app.catalog.schedule = AirDay::all()
            .into_iter()
            .enumerate()
            .map(|(day_idx, day)| {
                let per_day = if day_idx == 0 { 4 } else { 2 };
                let mut items = Vec::with_capacity(per_day);
                for slot in 0..per_day {
                    let sub = &app.catalog.subjects[cursor % app.catalog.subjects.len()];
                    cursor += 1;
                    items.push(ScheduleEntry {
                        subject_id: sub.id,
                        title: sub.name.clone(),
                        title_cn: sub.display_title().to_owned(),
                        poster_url: sub.cover_url().to_owned(),
                        air_time: times[(day_idx + slot) % times.len()].to_owned(),
                        latest_episode: (sub.watched_episodes + 1).max(1),
                        score: sub.score,
                        has_source: true,
                        best_fansub: Some("LoliHouse".to_owned()),
                    });
                }
                ScheduleDay { day, items }
            })
            .collect();
    }

    // 2. Populate Cache download tasks + 1 RSS auto-follow rule.
    if app.catalog.downloads.is_empty() {
        app.catalog.downloads = demo.downloads;
        app.downloads.selected_id = app.catalog.downloads.first().map(|d| d.id.clone());
    }
    if app.rss.store.rules.is_empty() {
        app.rss.store.rules.push(RssSubscriptionRule {
            id: "fixture-rss-frieren".into(),
            name: "葬送的芙莉莲 · LoliHouse 1080p".into(),
            enabled: true,
            kind: RssRuleKind::SingleAnime {
                subject_id: watch_subject_id,
                title: "葬送的芙莉莲".into(),
                min_episode: 1.0,
            },
            rss_url: Some("https://mikanani.me/RSS/Bangumi?bangumiId=3141".into()),
            include_regex: r"(?i)LoliHouse.*1080p".into(),
            exclude_regex: r"(?i)HEVC-Mini|720p".into(),
            preferred_fansub: Some("LoliHouse".into()),
            preferred_resolution: Some("1080p".into()),
            action: RssRuleAction::AutoDownload,
            created_at_unix: 1_735_000_000,
            last_checked_unix: Some(1_735_000_600),
            paused_by_collection: false,
            season: Default::default(),
        });
    }

    // 3. Populate Watch sources for the active watch subject.
    if app.catalog.sources.is_empty() {
        let mut demo_sources = demo.sources;
        for src in &mut demo_sources {
            src.episode = Some(1.0);
        }
        app.catalog.sources = demo_sources;
    }
    app.sources.subject_id = Some(watch_subject_id);
    app.sources.episode = Some(1.0);

    // 4. Populate Local Library with dismissible directory chips + 2 poster groups.
    if app.settings.danmaku.filter_rules.is_empty() {
        for (kind, pattern) in [
            (anineko_core::DanmakuFilterKind::Keyword, "剧透"),
            (anineko_core::DanmakuFilterKind::Regex, r"^第?\d+$"),
        ] {
            app.dispatch(DanmakuAction::SetDanmakuRuleDraftKind(kind));
            app.dispatch(DanmakuAction::SetDanmakuRuleDraftPattern(pattern.into()));
            app.dispatch(DanmakuAction::AddDanmakuRule);
        }
    }
    if app.settings.user_library_dirs.is_empty() {
        app.settings.user_library_dirs = vec![
            r"D:\Anime\Season2026".into(),
            r"E:\Media\Archive\BDMV".into(),
        ];
    }
    if app.library.items.is_empty() {
        let second_sub = app.catalog.subjects.get(1).cloned();
        let primary_sub = app
            .subject(watch_subject_id)
            .cloned()
            .or_else(|| app.catalog.subjects.first().cloned());
        if let Some(sub) = primary_sub {
            app.library.items.push(LocalMediaItem {
                id: "fixture-lib-1".into(),
                subject_id: Some(sub.id),
                title: sub.display_title().to_owned(),
                origin: LocalLibraryOrigin::Cached,
                path: r"D:\Anime\Cache\Frieren\01.mkv".into(),
                directory: r"D:\Anime\Cache\Frieren".into(),
                episode_number: 1.0,
                resolution: Some("1080p".into()),
                codec: Some("HEVC".into()),
                fansub_group: Some("LoliHouse".into()),
                size_bytes: 640 * 1024 * 1024,
            });
        }
        if let Some(sub) = second_sub {
            app.library.items.push(LocalMediaItem {
                id: "fixture-lib-2".into(),
                subject_id: Some(sub.id),
                title: sub.display_title().to_owned(),
                origin: LocalLibraryOrigin::UserAdded,
                path: r"D:\Anime\Season2026\Sub\01.mkv".into(),
                directory: r"D:\Anime\Season2026".into(),
                episode_number: 1.0,
                resolution: Some("2160p".into()),
                codec: Some("AV1".into()),
                fansub_group: Some("Nekomoe kissaten".into()),
                size_bytes: 1_450 * 1024 * 1024,
            });
        }
    }
}

/// Publishes a live simulated 16:9 RGBA frame into the app's `VideoFrameSlot` so headless
/// Watch & PiP captures render real video content through `sync_video_frame` -> `GpuTextureView`.
fn publish_simulated_playback_frame(shell: &mut AninekoShell) {
    let Some(slot) = shell.app.video_frame_slot() else {
        return;
    };
    let (w, h) = (960u32, 540u32);
    let needed = (w as usize) * (h as usize) * 4;
    let mut pixels = slot.take_reusable_buffer(needed);
    let frame_gen = SimulatedFrameGenerator::from_source("frieren-ep01.mkv");
    frame_gen.generate_rgba_into(w, h, 342.0, &mut pixels);
    slot.publish_rgba(
        w,
        h,
        (w as usize) * 4,
        342.0,
        pixels,
        RenderPipelineMode::SimulatedPreview,
    );
}

fn assert_scenario_invariants(
    shell: &AninekoShell,
    scenario: &CaptureScenario,
) -> Result<(), Box<dyn Error>> {
    let doc_id = shell.document.document();
    let world = shell.document.context().world();
    let a11y_nodes = world.project_accessibility_in_viewport(doc_id);
    if a11y_nodes.is_empty() {
        return Err(format!("{}: accessibility tree is empty", scenario.filename).into());
    }
    let mut by_id = BTreeMap::new();
    let mut roots = 0usize;
    for node in &a11y_nodes {
        let id = node.id.get();
        if by_id.insert(id, node).is_some() {
            return Err(format!("{}: duplicate a11y node id {id}", scenario.filename).into());
        }
        if node.parent.is_none() {
            roots += 1;
        }
    }
    if roots != 1 {
        return Err(format!("{}: expected 1 a11y root, found {roots}", scenario.filename).into());
    }
    for node in &a11y_nodes {
        if let Some(pid) = node.parent {
            let parent = by_id.get(&pid.get()).ok_or_else(|| {
                format!(
                    "{}: a11y node {} references missing parent {}",
                    scenario.filename,
                    node.id.get(),
                    pid.get()
                )
            })?;
            if !parent.children.contains(&node.id) {
                return Err(format!(
                    "{}: a11y parent {} missing child {}",
                    scenario.filename,
                    pid.get(),
                    node.id.get()
                )
                .into());
            }
        }
    }

    let viewport_w = scenario.logical_size.width as f32;
    let viewport_h = scenario.logical_size.height as f32;
    let nodes = world.extract_document(doc_id);
    for node in &nodes {
        let Some(lb) = world.layout_box(node.id) else {
            continue;
        };
        if !lb.width.is_finite() || !lb.height.is_finite() || lb.width < -0.5 || lb.height < -0.5 {
            return Err(format!(
                "{}: invalid layout bounds on node {:?}: {lb:?}",
                scenario.filename, node.kind
            )
            .into());
        }
        if let NodeKind::Element { tag } = &*node.kind {
            if matches!(tag.as_str(), "button" | "icon-button" | "text-input")
                && lb.width > 0.0
                && lb.height > 0.0
                && lb.x >= 0.0
                && lb.x < viewport_w
                && lb.y >= 0.0
                && lb.y < viewport_h
                && lb.x + lb.width > viewport_w + 2.0
            {
                return Err(format!(
                    "{}: interactive <{tag}> clipped beyond viewport right edge ({:.1} + {:.1} > {:.1})",
                    scenario.filename, lb.x, lb.width, viewport_w
                )
                .into());
            }
            if matches!(scenario.route, Route::Cache) {
                if tag == "toolbar" && lb.height > 64.0 {
                    return Err(format!(
                        "{}: Toolbar stretched vertically ({:.1}px > 64px)",
                        scenario.filename, lb.height
                    )
                    .into());
                }
                if tag == "status-bar" && lb.height > 44.0 {
                    return Err(format!(
                        "{}: StatusBar stretched vertically ({:.1}px > 44px)",
                        scenario.filename, lb.height
                    )
                    .into());
                }
            }
        }
    }

    if matches!(scenario.route, Route::Watch(_))
        && scenario.viewport_mode == Some(WatchViewportMode::Normal)
        && let Some(stage_node) = shell.watch_stage_node()
        && let Some(stage) = world.layout_box(stage_node)
    {
        if stage.width <= 200.0 || stage.height <= 100.0 {
            return Err(format!("{}: watch stage collapsed: {stage:?}", scenario.filename).into());
        }
        if stage.y < 34.0 {
            return Err(format!(
                "{}: watch stage overlaps top titlebar (y = {:.1} < 34.0)",
                scenario.filename, stage.y
            )
            .into());
        }
        let ratio = stage.width / stage.height;
        if (ratio - (16.0 / 9.0)).abs() >= 0.02 {
            return Err(format!(
                "{}: watch stage aspect ratio {:.4} deviated from 16:9",
                scenario.filename, ratio
            )
            .into());
        }
    }

    Ok(())
}

fn count_changed_pixels(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .filter(|(pa, pb)| pa != pb)
        .count()
}

fn assert_non_degenerate_pixels(filename: &str, pixels: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut colors = HashSet::new();
    for px in pixels.as_chunks::<4>().0.iter().step_by(97) {
        colors.insert((px[0], px[1], px[2]));
        if colors.len() > 8 {
            return Ok(());
        }
    }
    Err(format!(
        "{filename}: rendered output appears blank/uniform (only {} unique sampled colors)",
        colors.len()
    )
    .into())
}

fn has_flag(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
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
