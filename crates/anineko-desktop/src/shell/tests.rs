//! Shell integration tests: actions in, mounted document state out.

use super::visible_textures::collect_visible_subjects;
use super::*;
use crate::views::PickPurpose;
use anineko_app::impl_noop_services;
use anineko_app::services::BangumiHooks;
use anineko_app::{
    AccountAction, BangumiAuthMethod, DiscoverTab, DownloadAction, LibraryAction, ModalKind,
    RssAction, ScheduleViewMode, SourceAction, TrackingAction,
};
use anineko_core::{CloseBehavior, CollectionStatus, HomeSectionKind};
use nana_ui::runtime::RadiusTier;
use nana_ui_platform::host::WindowCommand;
use nana_ui_platform::{InputPayload, KeyState, PointerPhase};

fn local_group_key(app: &AninekoApp) -> String {
    app.local_library_groups_for_filter(anineko_core::LocalLibraryFilter::All)
        .iter()
        .find_map(|group| group.subject_id)
        .map(|subject_id| format!("sid:{subject_id}"))
        .expect("seeded local library")
}

fn active_overlay(shell: &AninekoShell) -> Option<StableNodeId> {
    shell
        .document
        .context()
        .world()
        .overlay_host(shell.overlay_host.stable_id())
        .and_then(|state| state.active)
}

#[test]
fn primary_close_requested_exits_runtime() {
    let mut app = AninekoApp::default();
    app.catalog.downloads.clear();
    app.playback.state = PlaybackState::Idle;
    let mut shell = AninekoShell::mount(app).expect("mount shell");
    let update = shell.handle_window_event(WindowEvent::CloseRequested {
        id: WindowId::PRIMARY,
    });
    assert_eq!(update, RuntimeProgramUpdate::exit());
}

#[test]
fn secondary_close_requested_closes_that_window() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let secondary = WindowId(2);
    let update = shell.handle_window_event(WindowEvent::CloseRequested { id: secondary });
    assert!(!update.exit);
    assert_eq!(
        update.window_commands,
        vec![WindowCommand::Close(secondary)]
    );
}

#[test]
fn every_modal_opens_and_closes_through_its_own_actions() {
    let app = AninekoApp::default();
    let subject_id = app.catalog.subjects[0].id;
    let download_id = app.catalog.downloads[0].id.clone();
    let group_key = local_group_key(&app);
    let airing_id = airing_subject(&app);
    let mut shell = AninekoShell::mount(app).expect("mount shell");
    for (kind, open) in [
        (
            ModalKind::NewDownload,
            AppAction::Download(DownloadAction::OpenNewDownloadDialog(None)),
        ),
        (
            ModalKind::AddLibrary,
            AppAction::Library(LibraryAction::OpenAddLibraryDialog),
        ),
        (
            ModalKind::BangumiAccount,
            AppAction::Account(AccountAction::OpenBangumiAccountDialog),
        ),
        (
            ModalKind::DeleteConfirm,
            AppAction::Download(DownloadAction::OpenDeleteDownloadDialog(download_id)),
        ),
        (
            ModalKind::Source,
            AppAction::Source(SourceAction::OpenSourceDialog(
                anineko_app::SourceDialogTab::CustomServer,
            )),
        ),
        (
            ModalKind::RssRule,
            AppAction::Rss(RssAction::OpenRssRuleDialog(None)),
        ),
        (
            ModalKind::HomeLayout,
            AppAction::Shell(ShellAction::OpenHomeLayoutDialog),
        ),
        (
            ModalKind::LocalEpisodes,
            AppAction::Library(LibraryAction::OpenLocalEpisodesDrawer(group_key.clone())),
        ),
        (
            ModalKind::BangumiBind,
            AppAction::Library(LibraryAction::OpenBangumiBindDialog {
                group_key,
                initial_query: String::new(),
            }),
        ),
        (
            ModalKind::CloseConfirm,
            AppAction::Shell(ShellAction::OpenCloseConfirmDialog),
        ),
        (
            ModalKind::Follow,
            AppAction::Tracking(TrackingAction::SetSubjectCollection {
                subject_id: airing_id,
                status: CollectionStatus::Watching,
            }),
        ),
    ] {
        shell.apply_action(open).expect("open modal");
        assert_eq!(shell.app.active_modal(), Some(kind));
        assert!(shell.modals.is_shown(shell.document.context(), kind));
        assert_eq!(active_overlay(&shell), Some(shell.modals.node(kind)));

        shell.apply_action(kind.close_action()).expect("close");
        assert_eq!(shell.app.active_modal(), None, "{kind:?}");
        assert!(!shell.modals.is_shown(shell.document.context(), kind));
    }
    assert!(shell.app.subject(subject_id).is_some());
}

/// A show still being broadcast that nobody follows yet.
fn airing_subject(app: &AninekoApp) -> u64 {
    app.catalog
        .subjects
        .iter()
        .find(|s| app.is_airing(s) && app.follow_rule(s.id).is_none())
        .expect("the demo catalog has an airing show")
        .id
}

#[test]
fn closing_a_stacked_modal_returns_to_the_one_below() {
    let app = AninekoApp::default();
    let group_key = local_group_key(&app);
    let mut shell = AninekoShell::mount(app).expect("mount shell");
    shell
        .apply_action(LibraryAction::OpenLocalEpisodesDrawer(group_key))
        .expect("open episodes");
    shell
        .apply_action(ShellAction::OpenCloseConfirmDialog)
        .expect("open close confirmation on top");
    assert_eq!(
        active_overlay(&shell),
        Some(shell.modals.node(ModalKind::CloseConfirm))
    );

    shell
        .apply_action(ShellAction::CloseCloseConfirmDialog)
        .expect("cancel closing");
    assert_eq!(
        active_overlay(&shell),
        Some(shell.modals.node(ModalKind::LocalEpisodes))
    );
}

#[test]
fn typing_in_a_dialog_does_not_rebuild_it_but_state_changes_do() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    shell
        .apply_action(AccountAction::OpenBangumiAccountDialog)
        .expect("open bangumi dialog");

    shell.app.dispatch(AccountAction::SetBangumiTokenInput(
        "typing-in-progress".into(),
    ));
    assert!(!shell.sync_overlays().expect("sync"));

    shell.app.dispatch(AccountAction::SetBangumiAuthMethod(
        BangumiAuthMethod::OAuth2,
    ));
    assert!(shell.sync_overlays().expect("sync"));
    assert!(!shell.sync_overlays().expect("sync is idempotent"));

    // Closing clears in-memory secrets and dismisses overlay.
    shell
        .apply_action(AccountAction::CloseBangumiAccountDialog)
        .expect("close bangumi dialog");
    assert!(!shell.app.account.dialog_open);
    assert!(shell.app.account.token_input.is_empty());
    assert!(shell.app.account.oauth_client_secret.is_empty());
}

#[test]
fn watch_playback_updates_in_place_without_remounting_page() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");

    let bar_entity = shell
        .watch_playback_handle
        .expect("WatchPlaybackHandle in Normal watch mode")
        .transport;
    let remounts_before = shell.page_remount_count;

    // Seeking, volume, mute, and in-place playback ticks must NOT remount the Watch page.
    shell
        .apply_action(PlaybackAction::SeekPlayback(125.5))
        .expect("seek playback");
    shell
        .apply_action(PlaybackAction::SetVolume(0.45))
        .expect("set volume");
    shell
        .apply_action(PlaybackAction::ToggleMute)
        .expect("toggle mute");
    shell.app.playback.position_secs = 142.0;
    shell.app.playback.duration_secs = 1440.0;
    shell.app.playback.state = PlaybackState::Playing;
    assert!(shell.sync_watch_playback_in_place().expect("in-place sync"));

    assert_eq!(
        shell.page_remount_count, remounts_before,
        "playback time/seek/volume updates must NEVER remount the Watch page"
    );
    let mut observed = None;
    shell
        .document
        .context_mut()
        .update_component(bar_entity, |bar, _| {
            observed = Some((
                bar.playing,
                bar.position,
                bar.duration,
                bar.volume,
                bar.muted,
            ));
        })
        .expect("read mounted MediaTransportBar");
    let (playing, pos, dur, vol, muted) = observed.expect("bar state");
    assert!(playing);
    assert!((pos - 142.0).abs() < 1e-6);
    assert!((dur - 1440.0).abs() < 1e-6);
    assert!((vol - 45.0).abs() < 1e-4);
    assert!(muted);
}

#[test]
fn watch_pip_unhovered_updates_edge_progress_in_place_without_remounting() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    shell
        .apply_action(PlaybackAction::SetWatchViewportMode(WatchViewportMode::Pip))
        .expect("enter PiP");
    if shell.app.playback.state != PlaybackState::Playing {
        shell
            .apply_action(PlaybackAction::TogglePlayback)
            .expect("start playing");
    }
    shell
        .apply_action(PlaybackAction::SetWatchStageHovered(false))
        .expect("unhover PiP");

    let handle = shell
        .watch_playback_handle
        .expect("WatchPlaybackHandle in PiP watch mode");
    let fill_entity = handle
        .pip_edge_progress
        .expect("pip_edge_progress handle in PiP mode");
    let remounts_before = shell.page_remount_count;

    shell.app.playback.duration_secs = 200.0;
    shell.app.playback.position_secs = 50.0;
    assert!(
        shell
            .sync_watch_playback_in_place()
            .expect("in-place PiP edge sync")
    );
    // Hovering and unhovering in PiP must also update in-place without remounting!
    shell
        .apply_action(PlaybackAction::SetWatchStageHovered(true))
        .expect("hover PiP");
    shell
        .apply_action(PlaybackAction::SetWatchStageHovered(false))
        .expect("unhover PiP");
    assert_eq!(shell.page_remount_count, remounts_before);

    let mut width = None;
    shell
        .document
        .context_mut()
        .update_component(fill_entity, |stack, _| {
            width = stack.layout_mut().width;
        })
        .expect("read PiP edge progress Stack");
    assert_eq!(width, Some(LengthSpec::Percent(25.0)));
}

#[test]
fn adaptive_wake_cadence_scales_between_playing_active_and_idle() {
    let mut app = AninekoApp::default();
    app.catalog.downloads.clear();
    let mut shell = AninekoShell::mount(app).expect("mount shell");

    // Idle on Tracking with no downloads / pending queries -> 1500ms.
    assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_IDLE);

    // Watch + Playing -> 33ms (~30 FPS).
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    shell.app.playback.state = PlaybackState::Playing;
    assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_WATCH_PLAYING);

    // Watch + Paused with no background work -> 1500ms.
    shell.app.playback.state = PlaybackState::Paused;
    assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_IDLE);

    // Active background work (e.g. Bangumi sync busy) -> 250ms.
    shell.app.account.sync_busy = true;
    assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_ACTIVE_WORK);
}

#[test]
fn visible_subjects_is_viewport_scoped_per_route() {
    let mut app = AninekoApp::default();
    app.settings.bangumi.connected = false;
    app.nav.route = Route::Tracking;
    // When TrackingGrid is disconnected and no items have local/collection status, 0 posters are pulled.
    app.settings.home_sections = vec![anineko_core::HomeSectionConfig::new(
        HomeSectionKind::TrackingGrid,
        true,
    )];
    let saved_cols: Vec<_> = app
        .catalog
        .subjects
        .iter()
        .map(|s| (s.id, s.collection))
        .collect();
    for s in &mut app.catalog.subjects {
        s.collection = None;
    }
    assert!(
        collect_visible_subjects(&app).is_empty(),
        "empty TrackingGrid renders 0 posters"
    );
    for (sid, col) in saved_cols {
        if let Some(s) = app.catalog.subjects.iter_mut().find(|x| x.id == sid) {
            s.collection = col;
        }
    }

    // Even with all home sections enabled, Tracking stays viewport-scoped.
    app.settings.home_sections = anineko_core::default_home_sections();
    assert!(collect_visible_subjects(&app).len() <= 24);

    app.nav.route = Route::Cache;
    assert!(collect_visible_subjects(&app).is_empty());

    app.nav.route = Route::Settings;
    assert!(collect_visible_subjects(&app).is_empty());

    let first_sid = app.catalog.subjects[0].id;
    app.dispatch(ShellAction::OpenAnimeDetail(first_sid));
    let detail_vis = collect_visible_subjects(&app);
    assert_eq!(detail_vis.len(), 1);
    assert_eq!(detail_vis[0].id, first_sid);

    app.dispatch(ShellAction::Navigate(Route::Watch(first_sid)));
    let watch_vis = collect_visible_subjects(&app);
    assert_eq!(watch_vis.len(), 1);
    assert_eq!(watch_vis[0].id, first_sid);

    app.dispatch(ShellAction::Navigate(Route::Discover));
    app.discover.tab = DiscoverTab::Featured;
    let feat_vis = collect_visible_subjects(&app);
    assert!(feat_vis.len() <= 30);
}

#[test]
fn overlay_hit_buttons_do_not_cover_covers_or_active_sidebar_with_opaque_hover() {
    let mut app = AninekoApp::default();
    app.settings.bangumi.connected = true;
    // Expand sidebar first to verify official NanaUI SidebarRow nodes in labeled mode.
    app.settings.sidebar_expanded = true;
    let mut shell = AninekoShell::mount(app).expect("mount shell");

    let is_button_kind = |kind: &nana_ui::runtime::NodeKind| matches!(kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "button");

    // 1. Sidebar uses official NanaUI SidebarRow (no overlay hit button covering active rows).
    {
        let world = shell.document.context().world();
        let nodes = world.extract_document(shell.document.document());
        let mut sidebar_rows = 0usize;
        for node in &nodes {
            if matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "sidebar-row")
            {
                sidebar_rows += 1;
            } else if is_button_kind(&node.kind)
                && let Some(style) = world.node_style(node.id)
                && style.layout.position == PositionSpec::Absolute
                && let Some(pid) = node.parent
                && matches!(
                    world.node(pid).map(|n| n.kind),
                    Some(nana_ui::runtime::NodeKind::Element { tag }) if tag == "sidebar-row"
                )
            {
                panic!("SidebarRow must not mount an absolute overlay hit button");
            }
        }
        assert!(
            sidebar_rows >= 5,
            "expected 5 SidebarRow nodes in left navigation, got {sidebar_rows}"
        );
    }

    // 2. Poster cover & title hit buttons (Tracking when populated, and Discover).
    let check_posters = |shell: &AninekoShell, label: &str| {
        let world = shell.document.context().world();
        let nodes = world.extract_document(shell.document.document());
        let mut poster_hits = 0usize;
        let mut title_hits = 0usize;
        for node in &nodes {
            if !is_button_kind(&node.kind) {
                continue;
            }
            let Some(style) = world.node_style(node.id) else {
                continue;
            };
            if style.layout.position != PositionSpec::Absolute {
                continue;
            }
            match style.radius {
                Some(RadiusTier::Lg) => {
                    poster_hits += 1;
                    assert!(
                        style.interaction.hovered.background.is_none(),
                        "{label}: poster_hit must not paint solid hovered.background"
                    );
                    assert!(
                        style.interaction.hovered.background_mix.is_none(),
                        "{label}: poster_hit must not paint blue hover mask"
                    );
                    assert!(style.interaction.pressed.background.is_none());
                    assert!(style.interaction.pressed.background_mix.is_none());
                    assert!(style.interaction.focused.background.is_none());
                    assert!(
                        style.interaction.hovered.border_mix.is_some(),
                        "{label}: poster_hit must show Fluent rim border on hover"
                    );
                }
                Some(RadiusTier::Sm) => {
                    // Exclude sidebar rows (height 36px on parent)
                    if let Some(pid) = node.parent
                        && let Some(pstyle) = world.node_style(pid)
                        && pstyle.layout.height == Some(LengthSpec::Px(36.0))
                    {
                        continue;
                    }
                    title_hits += 1;
                    assert!(
                        style.interaction.hovered.background.is_none(),
                        "{label}: title_hit must not paint solid hovered.background"
                    );
                    assert!(style.interaction.hovered.background_mix.is_none());
                    assert!(style.interaction.pressed.background.is_none());
                    assert!(style.interaction.pressed.background_mix.is_none());
                    assert!(style.interaction.focused.background.is_none());
                }
                _ => {}
            }
        }
        assert!(poster_hits > 0, "{label}: expected at least one poster_hit");
        assert!(title_hits > 0, "{label}: expected at least one title_hit");
    };

    if !collect_visible_subjects(&shell.app).is_empty() {
        check_posters(&shell, "Tracking");
    }
    shell
        .apply_action(ShellAction::Navigate(Route::Discover))
        .expect("navigate to discover");
    check_posters(&shell, "Discover");

    // 3. Episode rows in Detail list view and Watch Episodes overlay use NanaUI `ListItem`.
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::OpenAnimeDetail(first_sid))
        .expect("open anime detail");
    shell
        .apply_action(PlaybackAction::SetDetailEpisodeMode(
            anineko_app::DetailEpisodeMode::List,
        ))
        .expect("switch detail episode mode to list");
    let detail_list_items = {
        let world = shell.document.context().world();
        world
            .extract_document(shell.document.document())
            .into_iter()
            .filter(|node| {
                matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "list-item")
            })
            .count()
    };
    assert!(
        detail_list_items > 0,
        "Detail list view: expected NanaUI ListItem episode rows"
    );

    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    shell
        .apply_action(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Episodes),
        ))
        .expect("open Watch Episodes overlay");
    let world = shell.document.context().world();
    let nodes = world.extract_document(shell.document.document());
    let episode_list_items = nodes
        .iter()
        .filter(|node| {
            matches!(&*node.kind, nana_ui::runtime::NodeKind::Element { tag } if tag == "list-item")
        })
        .count();
    assert!(
        episode_list_items > 0,
        "Watch Episodes overlay: expected NanaUI ListItem episode rows"
    );
}

#[test]
fn window_presentation_policy_wires_mica_acrylic_and_solid_materials() {
    assert_eq!(
        AninekoShell::gpu_backend_policy(),
        GpuBackendPolicy::CompositionCapable
    );
    assert_eq!(
        AninekoShell::startup_window_material_mode(),
        MaterialEffect::Mica
    );

    let mut mica_app = AninekoApp::default();
    mica_app.settings.window_material = anineko_core::WindowMaterialPreference::Mica;
    let mica_shell = AninekoShell::mount(mica_app).expect("mount shell with mica pref");
    assert_eq!(mica_shell.window_material_mode(), MaterialEffect::Mica);
    assert_eq!(
        mica_shell.startup_takeover(),
        nana_ui::StartupTakeover::Immediate
    );
    assert!(mica_shell.continuous_presentation(WindowId::PRIMARY));
    assert!(!mica_shell.continuous_presentation(WindowId(2)));

    let mut acrylic_app = AninekoApp::default();
    acrylic_app.settings.window_material = anineko_core::WindowMaterialPreference::Acrylic;
    let mut acrylic_shell =
        AninekoShell::mount(acrylic_app).expect("mount shell with acrylic pref");
    assert_eq!(
        acrylic_shell.window_material_mode(),
        MaterialEffect::Acrylic
    );

    let mut solid_app = AninekoApp::default();
    solid_app.settings.window_material = anineko_core::WindowMaterialPreference::Solid;
    let solid_shell = AninekoShell::mount(solid_app).expect("mount shell with solid pref");
    assert_eq!(solid_shell.window_material_mode(), MaterialEffect::Solid);

    let moved = acrylic_shell.handle_window_event(WindowEvent::Moved {
        id: WindowId::PRIMARY,
        geometry: WindowGeometry::default(),
    });
    assert_eq!(moved, RuntimeProgramUpdate::default());
}

#[test]
fn startup_session_check_renders_placeholder_then_opens_login_dialog_on_missing_session() {
    use anineko_app::{BangumiAsyncEvent, TrackingViewMode};
    use std::sync::Mutex;

    struct StartupRestoreStub {
        events: Mutex<Vec<BangumiAsyncEvent>>,
    }

    impl BangumiHooks for StartupRestoreStub {
        fn is_live_bangumi_service(&self) -> bool {
            true
        }

        fn request_restore_bangumi_session(&self) -> bool {
            true
        }

        fn poll_bangumi_events(&self) -> Vec<BangumiAsyncEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    impl_noop_services!(StartupRestoreStub: SourceHooks, DownloadHooks, LibraryHooks, PlaybackHooks, DanmakuHooks, NetworkHooks);

    let stub = Arc::new(StartupRestoreStub {
        events: Mutex::new(Vec::new()),
    });
    let temp_root =
        std::env::temp_dir().join(format!("anineko-shell-restore-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp_root);
    let paths = AppPaths::from_root(temp_root);
    let mut app = AninekoApp::new(paths, stub.clone());
    assert!(app.request_bangumi_session_restore());

    let mut shell = AninekoShell::mount(app).expect("mount shell");
    assert_eq!(shell.compute_wake_cadence(), WAKE_CADENCE_SESSION_CHECK);

    let collect_texts = |shell: &AninekoShell| -> Vec<String> {
        let world = shell.document.context().world();
        world
            .extract_document(shell.document.document())
            .into_iter()
            .filter_map(|node| node.text.as_ref().map(|t| t.value.as_str().to_owned()))
            .collect()
    };

    let texts = collect_texts(&shell);
    assert!(
        texts.iter().any(|t| t == "正在同步 Bangumi 追番列表…"),
        "startup placeholder should render checking status: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t == "验证凭据…" || t == "Bangumi 验证凭据中…" || t == "Bangumi · 同步中…"),
        "sidebar account control should assume logged-in sync during startup check: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t == "去找番"),
        "must NOT show empty state before startup session check settles"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t == "登录 Bangumi 账号，开启真实追番同步"),
        "permanent top banner must never be mounted"
    );
    assert!(
        !texts.iter().any(|t| t == "登录 Bangumi"),
        "must NOT show disconnected pill during startup check"
    );

    let active_overlay = |shell: &AninekoShell| {
        shell
            .document
            .context()
            .world()
            .overlay_host(shell.overlay_host.stable_id())
            .and_then(|state| state.active)
    };
    assert_eq!(active_overlay(&shell), None);

    // TrackingRows view mode also renders cleanly during startup checking.
    shell
        .apply_action(TrackingAction::SetTrackingViewMode(
            TrackingViewMode::TrackingRows,
        ))
        .expect("switch to TrackingRows while checking");
    assert!(
        collect_texts(&shell)
            .iter()
            .any(|t| t == "正在同步 Bangumi 追番列表…")
    );

    // Once SessionMissing arrives for a fresh logged-out user, background tick ends checking quietly.
    stub.events
        .lock()
        .unwrap()
        .push(BangumiAsyncEvent::SessionMissing);
    assert!(shell.tick_background_work());
    assert!(!shell.app.account.session_checking);
    assert!(!shell.app.account.dialog_open);
    assert_ne!(
        active_overlay(&shell),
        Some(shell.modals.node(ModalKind::BangumiAccount))
    );

    let after_texts = collect_texts(&shell);
    assert!(
        !after_texts
            .iter()
            .any(|t| t == "正在同步 Bangumi 追番列表…"),
        "startup placeholder should disappear after SessionMissing"
    );
    assert!(
        !after_texts
            .iter()
            .any(|t| t == "登录 Bangumi 账号，开启真实追番同步"),
        "permanent top banner must stay removed after SessionMissing"
    );
    if shell
        .app
        .subjects_in_collection(shell.app.tracking.collection_tab)
        .is_empty()
    {
        assert!(
            after_texts.iter().any(|t| t == "去找番"),
            "empty state action should appear once SessionMissing ends startup check: {after_texts:?}"
        );
    }
    assert!(
        after_texts.iter().any(|t| t == "登录 Bangumi"),
        "disconnected pill and empty-state login button should appear after SessionMissing"
    );
}

#[test]
fn cache_task_selection_delete_dialog_and_file_dialog_purpose_routing() {
    let root = std::env::temp_dir().join(format!(
        "anineko-shell-cache-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let paths = AppPaths::from_root(root.clone());
    paths.ensure_dirs().expect("ensure dirs");

    let app = AninekoApp::new(paths.clone(), Arc::new(anineko_app::NoopServiceHooks));
    let mut shell = AninekoShell::mount(app).expect("mount shell");
    shell
        .apply_action(ShellAction::Navigate(Route::Cache))
        .expect("navigate to Cache");

    let first_id = shell.app.catalog.downloads[0].id.clone();
    let second_id = shell.app.catalog.downloads[1].id.clone();
    shell
        .apply_action(DownloadAction::SelectDownload(second_id.clone()))
        .expect("select second download");
    assert_eq!(shell.app.downloads.selected_id.as_ref(), Some(&second_id));

    let active_overlay = |shell: &AninekoShell| {
        shell
            .document
            .context()
            .world()
            .overlay_host(shell.overlay_host.stable_id())
            .and_then(|state| state.active)
    };

    // Open delete confirm dialog -> activates delete_dialog overlay, defaults to keeping files.
    shell
        .apply_action(AppAction::Download(
            DownloadAction::OpenDeleteDownloadDialog(first_id.clone()),
        ))
        .expect("open delete dialog");
    assert_eq!(
        active_overlay(&shell),
        Some(shell.modals.node(ModalKind::DeleteConfirm))
    );
    assert!(!shell.app.downloads.delete_confirm_remove_files);

    shell
        .apply_action(AppAction::Download(
            DownloadAction::SetDeleteConfirmRemoveFiles(true),
        ))
        .expect("toggle delete local files");
    assert!(shell.app.downloads.delete_confirm_remove_files);

    shell
        .apply_action(DownloadAction::ConfirmDeleteDialog)
        .expect("confirm delete dialog");
    assert!(shell.app.downloads.delete_confirm_target.is_none());
    let dialog_open = shell
        .modals
        .is_shown(shell.document.context(), ModalKind::DeleteConfirm);
    assert!(!dialog_open);
    assert!(!shell.app.catalog.downloads.iter().any(|t| t.id == first_id));

    // Multi-purpose FileDialogCompleted routing updates cache/library dirs without polluting user_library_dirs.
    let picked_cache = root.join("picked_cache");
    let picked_perm = root.join("picked_perm");
    let _ = shell.handle_ui_msg(UiMsg::PickFile(PickPurpose::StreamCacheDir));
    let cache_req_id = shell.file_dialogs.last_id();
    let _ = shell.handle_window_event(WindowEvent::FileDialogCompleted {
        id: WindowId::PRIMARY,
        result: nana_ui::FileDialogResult::selected(cache_req_id, vec![picked_cache.clone()]),
    });
    assert_eq!(
        shell.app.settings.download.stream_cache_dir,
        picked_cache.to_string_lossy().as_ref()
    );
    assert!(shell.app.settings.user_library_dirs.is_empty());

    let _ = shell.handle_ui_msg(UiMsg::PickFile(PickPurpose::PermanentLibraryDir));
    let perm_req_id = shell.file_dialogs.last_id();
    let _ = shell.handle_window_event(WindowEvent::FileDialogCompleted {
        id: WindowId::PRIMARY,
        result: nana_ui::FileDialogResult::selected(perm_req_id, vec![picked_perm.clone()]),
    });
    assert_eq!(
        shell.app.settings.download.permanent_library_dir,
        picked_perm.to_string_lossy().as_ref()
    );
    assert!(shell.app.settings.user_library_dirs.is_empty());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn pip_stage_is_hittable_and_supports_drag_double_click_and_overlay_timers() {
    use nana_ui::runtime::{LayoutViewport, OVERLAY_IDLE};
    use nana_ui_platform::{
        CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
        InputSequence, InputSourceId, InputTimestamp, PointerInput,
    };

    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    shell
        .apply_action(PlaybackAction::SetWatchViewportMode(WatchViewportMode::Pip))
        .expect("enter PiP");
    if shell.app.playback.state != PlaybackState::Playing {
        shell
            .apply_action(PlaybackAction::TogglePlayback)
            .expect("start playing");
    }

    let handle = shell.watch_playback_handle.expect("PiP watch handle");
    assert!(!shell.watch_overlay_visible());

    // Layout + hit-test the PiP document: stage_node must be hittable even when unhovered.
    let doc_id = shell.document.document();
    let _ = shell
        .document
        .context_mut()
        .layout_document(doc_id, LayoutViewport::new(480.0, 270.0));
    shell.document.context_mut().rebuild_hit_test(doc_id);
    let hit = shell
        .document
        .context()
        .world()
        .hit_test(doc_id, 240.0, 135.0);
    assert_eq!(
        hit,
        Some(handle.stage_node),
        "PiP stage center must hit stage_node so hover & click gestures work"
    );

    let meta = || InputMetadata {
        source: InputSourceId(1),
        device: DeviceId(1),
        generation: EndpointGeneration(1),
        sequence: InputSequence(1),
        timestamp: InputTimestamp(0),
    };
    let make_ptr = |phase: PointerPhase, x: f32, y: f32| {
        let mut ptr = PointerInput::mouse(phase, x, y);
        if phase == PointerPhase::Move {
            ptr.buttons = 1;
        }
        CanonicalInputEvent {
            metadata: meta(),
            payload: InputPayload::Pointer(ptr),
        }
    };
    fn routed_with_hit<'a>(
        ev: &'a CanonicalInputEvent,
        pointer_hit: Option<StableNodeId>,
    ) -> RoutedInput<'a> {
        RoutedInput {
            event: ev,
            pointer_hit,
            disposition: InputDisposition::default(),
        }
    }

    let t0 = Instant::now();

    // 1. Moving pointer reveals overlay and schedules 3s idle hide.
    let mv = make_ptr(PointerPhase::Move, 200.0, 120.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&mv, Some(handle.stage_node)),
            t0,
        )
        .expect("move");
    assert!(shell.watch_overlay_visible());
    assert!(handle.overlay_visible.get_untracked());

    // 2. Single click on PiP stage does NOT pause playback or trigger Drag.
    let down1 = make_ptr(PointerPhase::Down, 200.0, 120.0);
    let res_down = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&down1, Some(handle.stage_node)),
            t0 + Duration::from_millis(10),
        )
        .expect("down1");
    assert!(res_down.window_commands.is_empty());

    let up1 = make_ptr(PointerPhase::Up, 201.0, 120.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&up1, Some(handle.stage_node)),
            t0 + Duration::from_millis(40),
        )
        .expect("up1");
    assert_eq!(shell.app.playback.state, PlaybackState::Playing);

    // 3. Second click within 400ms & 6px toggles playback (double-click pause).
    let down2 = make_ptr(PointerPhase::Down, 201.0, 121.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&down2, Some(handle.stage_node)),
            t0 + Duration::from_millis(120),
        )
        .expect("down2");
    let up2 = make_ptr(PointerPhase::Up, 201.0, 121.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&up2, Some(handle.stage_node)),
            t0 + Duration::from_millis(160),
        )
        .expect("up2");
    assert_eq!(shell.app.playback.state, PlaybackState::Paused);
    assert!(shell.watch_overlay_visible());

    // While paused, idle timer does NOT hide the overlay.
    assert!(!shell.tick_watch_overlay_timers(t0 + Duration::from_secs(10)));
    assert!(shell.watch_overlay_visible());

    // Resume playing, move pointer, then verify 3s idle hide works.
    shell
        .apply_action(PlaybackAction::SetPlaybackPlaying(true))
        .expect("resume playing");
    let t_play = t0 + Duration::from_secs(11);
    let mv2 = make_ptr(PointerPhase::Move, 220.0, 140.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&mv2, Some(handle.stage_node)),
            t_play,
        )
        .expect("move while playing");
    assert!(shell.watch_overlay_visible());
    assert!(!shell.tick_watch_overlay_timers(t_play + Duration::from_secs(2)));
    assert!(shell.watch_overlay_visible());
    assert!(shell.tick_watch_overlay_timers(t_play + OVERLAY_IDLE));
    assert!(!shell.watch_overlay_visible());
    assert!(!handle.overlay_visible.get_untracked());

    // 4. Holding a non-stage control locks overlay visible across the 3s idle timer until release.
    let t_ctrl = t_play + Duration::from_secs(5);
    let ctrl_down = make_ptr(PointerPhase::Down, 220.0, 240.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&ctrl_down, Some(handle.transport.stable_id())),
            t_ctrl,
        )
        .expect("ctrl down");
    assert!(shell.watch_overlay_visible());
    assert!(!shell.tick_watch_overlay_timers(t_ctrl + Duration::from_secs(5)));
    assert!(shell.watch_overlay_visible());
    let ctrl_up = make_ptr(PointerPhase::Up, 220.0, 240.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&ctrl_up, Some(handle.transport.stable_id())),
            t_ctrl + Duration::from_secs(6),
        )
        .expect("ctrl up");
    assert!(shell.tick_watch_overlay_timers(t_ctrl + Duration::from_secs(6) + OVERLAY_IDLE));
    assert!(!shell.watch_overlay_visible());

    // 5. Leaving the PiP window immediately conceals the overlay; re-entering reveals it.
    let t_leave = t_ctrl + Duration::from_secs(10);
    let mv3 = make_ptr(PointerPhase::Move, 230.0, 150.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&mv3, Some(handle.stage_node)),
            t_leave,
        )
        .expect("re-reveal");
    assert!(shell.watch_overlay_visible());
    let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
        id: WindowId::PRIMARY,
        inside: false,
    });
    assert!(!shell.watch_overlay_visible());
    // Re-enter immediately reveals again.
    let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
        id: WindowId::PRIMARY,
        inside: true,
    });
    assert!(shell.watch_overlay_visible());
    // Leaving again conceals immediately.
    let _ = shell.handle_window_event(WindowEvent::PointerPresenceChanged {
        id: WindowId::PRIMARY,
        inside: false,
    });
    assert!(!shell.watch_overlay_visible());

    // 6. Dragging >= 5px in PiP emits WindowCommand::Drag and does NOT toggle playback.
    let drag_down = make_ptr(PointerPhase::Down, 100.0, 100.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&drag_down, Some(handle.stage_node)),
            t_leave + Duration::from_secs(1),
        )
        .expect("drag down");
    let drag_move = make_ptr(PointerPhase::Move, 110.0, 104.0);
    let res_drag = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            routed_with_hit(&drag_move, Some(handle.stage_node)),
            t_leave + Duration::from_secs(1) + Duration::from_millis(20),
        )
        .expect("drag move");
    assert_eq!(
        res_drag.window_commands,
        vec![WindowCommand::Drag(WindowId::PRIMARY)]
    );
    assert_eq!(shell.app.playback.state, PlaybackState::Playing);
}

#[test]
fn normal_watch_single_click_pauses_and_double_click_toggles_fullscreen_preserving_state() {
    use nana_ui_platform::{
        CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
        InputSequence, InputSourceId, InputTimestamp, PointerInput,
    };

    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    if shell.app.playback.state != PlaybackState::Playing {
        shell
            .apply_action(PlaybackAction::TogglePlayback)
            .expect("start playing");
    }
    let handle = shell.watch_playback_handle.expect("Normal watch handle");

    let meta = || InputMetadata {
        source: InputSourceId(1),
        device: DeviceId(1),
        generation: EndpointGeneration(1),
        sequence: InputSequence(1),
        timestamp: InputTimestamp(0),
    };
    let make_ptr = |phase: PointerPhase, x: f32, y: f32| CanonicalInputEvent {
        metadata: meta(),
        payload: InputPayload::Pointer(PointerInput::mouse(phase, x, y)),
    };
    fn stage_routed<'a>(ev: &'a CanonicalInputEvent, stage: StableNodeId) -> RoutedInput<'a> {
        RoutedInput {
            event: ev,
            pointer_hit: Some(stage),
            disposition: InputDisposition::default(),
        }
    }

    let t0 = Instant::now();
    // Single click pauses.
    let d1 = make_ptr(PointerPhase::Down, 300.0, 200.0);
    let u1 = make_ptr(PointerPhase::Up, 300.0, 200.0);
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, stage_routed(&d1, handle.stage_node), t0)
        .unwrap();
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            stage_routed(&u1, handle.stage_node),
            t0 + Duration::from_millis(30),
        )
        .unwrap();
    assert_eq!(shell.app.playback.state, PlaybackState::Paused);

    // Second click completes double-click: enters MonitorFullscreen AND restores Playing state.
    let d2 = make_ptr(PointerPhase::Down, 300.0, 200.0);
    let u2 = make_ptr(PointerPhase::Up, 300.0, 200.0);
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            stage_routed(&d2, handle.stage_node),
            t0 + Duration::from_millis(120),
        )
        .unwrap();
    let _ = shell
        .handle_routed_input(
            WindowId::PRIMARY,
            stage_routed(&u2, handle.stage_node),
            t0 + Duration::from_millis(150),
        )
        .unwrap();
    assert_eq!(
        shell.app.watch.viewport_mode,
        WatchViewportMode::MonitorFullscreen
    );
    assert_eq!(shell.app.playback.state, PlaybackState::Playing);
}

#[test]
fn pip_bounds_memory_and_watch_keyboard_shortcuts_work() {
    use nana_ui_platform::{
        CanonicalInputEvent, DeviceId, EndpointGeneration, InputDisposition, InputMetadata,
        InputSequence, InputSourceId, InputTimestamp, KeyInput, LogicalKey, PhysicalKey,
    };

    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");

    // Enter PiP -> default bounds.
    shell
        .apply_action(PlaybackAction::SetWatchViewportMode(WatchViewportMode::Pip))
        .expect("enter PiP");
    let _ = shell.take_viewport_window_commands();

    // Simulate user moving & resizing the PiP window.
    let custom_geom = WindowGeometry {
        logical_position: Some((64.0, 96.0)),
        logical_size: (640.0, 360.0),
        ..WindowGeometry::default()
    };
    let _ = shell.handle_window_event(WindowEvent::Moved {
        id: WindowId::PRIMARY,
        geometry: custom_geom,
    });
    let _ = shell.handle_window_event(WindowEvent::Resized {
        id: WindowId::PRIMARY,
        geometry: custom_geom,
    });
    assert_eq!(
        shell.saved_pip_bounds,
        Some(SavedPipBounds {
            position: (64.0, 96.0),
            size: (640.0, 360.0),
        })
    );

    // Exit and re-enter PiP -> restores saved bounds.
    shell
        .apply_action(PlaybackAction::ExitSpecialViewportMode)
        .expect("exit PiP");
    let _ = shell.take_viewport_window_commands();
    shell
        .apply_action(PlaybackAction::SetWatchViewportMode(WatchViewportMode::Pip))
        .expect("re-enter PiP");
    let reenter_cmds = shell.take_viewport_window_commands();
    assert!(reenter_cmds.contains(&WindowCommand::SetBounds {
        id: WindowId::PRIMARY,
        position: (64.0, 96.0),
        size: (640.0, 360.0),
    }));

    // Keyboard shortcuts in PiP: ArrowRight, ArrowLeft, ArrowUp, ArrowDown, M.
    let make_key = |name: &'static str| CanonicalInputEvent {
        metadata: InputMetadata {
            source: InputSourceId(1),
            device: DeviceId(1),
            generation: EndpointGeneration(1),
            sequence: InputSequence(1),
            timestamp: InputTimestamp(0),
        },
        payload: InputPayload::Key(KeyInput {
            logical: LogicalKey(name.into()),
            physical: PhysicalKey(name.into()),
            state: KeyState::Pressed,
            repeat: false,
            modifiers: Default::default(),
        }),
    };
    fn routed_key(ev: &CanonicalInputEvent) -> RoutedInput<'_> {
        RoutedInput {
            event: ev,
            pointer_hit: None,
            disposition: InputDisposition::default(),
        }
    }

    shell
        .apply_action(PlaybackAction::SeekPlayback(20.0))
        .expect("seek 20");
    let k_right = make_key("ArrowRight");
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, routed_key(&k_right), Instant::now())
        .unwrap();
    assert!((shell.app.playback.position_secs - 25.0).abs() < 1e-6);

    let k_left = make_key("ArrowLeft");
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, routed_key(&k_left), Instant::now())
        .unwrap();
    assert!((shell.app.playback.position_secs - 20.0).abs() < 1e-6);

    shell
        .apply_action(PlaybackAction::SetVolume(0.5))
        .expect("set volume");
    let k_up = make_key("ArrowUp");
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, routed_key(&k_up), Instant::now())
        .unwrap();
    assert!((shell.app.playback.volume - 0.55).abs() < 1e-5);

    let k_down = make_key("ArrowDown");
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, routed_key(&k_down), Instant::now())
        .unwrap();
    assert!((shell.app.playback.volume - 0.50).abs() < 1e-5);

    let k_mute = make_key("m");
    let _ = shell
        .handle_routed_input(WindowId::PRIMARY, routed_key(&k_mute), Instant::now())
        .unwrap();
    assert!(shell.app.playback.muted);
}

#[test]
fn smtc_snapshot_reflects_playback_state_and_episode_navigation() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    shell.app.playback.subject_id = 0;
    shell.app.playback.state = PlaybackState::Idle;
    let inactive = build_smtc_snapshot(&shell.app, &shell.textures);
    assert!(!inactive.active);

    let subject_id = shell
        .app
        .catalog
        .subjects
        .iter()
        .find(|s| s.episodes.len() >= 2)
        .expect("subject with >=2 episodes")
        .id;
    let ep1 = shell.app.subject(subject_id).unwrap().episodes[0].id;
    shell
        .apply_action(PlaybackAction::PlayEpisode {
            subject_id,
            episode_id: Some(ep1),
            source_id: None,
        })
        .expect("play ep1");
    let snap = build_smtc_snapshot(&shell.app, &shell.textures);
    assert!(snap.active);
    assert_eq!(snap.subject_id, subject_id);
    assert!(!snap.can_previous);
    assert!(snap.can_next);
    assert_eq!(snap.status, crate::smtc::SmtcPlaybackStatus::Playing);
}

#[test]
fn watch_normal_stage_maintains_16_by_9_aspect_ratio_across_viewports() {
    use nana_ui::runtime::{ContentFit, LayoutViewport};

    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let first_sid = shell.app.catalog.subjects[0].id;
    shell
        .apply_action(ShellAction::Navigate(Route::Watch(first_sid)))
        .expect("navigate to watch");
    assert_eq!(shell.app.watch.viewport_mode, WatchViewportMode::Normal);

    let handle = shell.watch_playback_handle.expect("normal watch handle");
    let doc_id = shell.document.document();

    let video_child = shell
        .document
        .context()
        .world()
        .node(handle.stage_node)
        .expect("stage node snapshot")
        .children
        .into_iter()
        .find_map(|child_id| {
            shell
                .document
                .context()
                .world()
                .custom_render(child_id)
                .map(|cr| (child_id, cr.fit))
        })
        .expect("stage must contain GpuTextureView child");
    assert_eq!(
        video_child.1,
        ContentFit::Contain,
        "video texture must preserve aspect ratio via ContentFit::Contain"
    );

    for (w, h) in [
        (960.0, 640.0),
        (1280.0, 820.0),
        (1440.0, 900.0),
        (1920.0, 1080.0),
    ] {
        let _ = shell
            .document
            .context_mut()
            .layout_document(doc_id, LayoutViewport::new(w, h))
            .expect("layout watch document");
        shell.document.context_mut().rebuild_hit_test(doc_id);

        let stage = shell
            .document
            .context()
            .world()
            .layout_box(handle.stage_node)
            .expect("stage layout box");
        assert!(
            stage.width > 200.0 && stage.height > 100.0,
            "stage bounds must be non-trivial at {w}x{h}: {stage:?}"
        );
        let ratio = stage.width / stage.height;
        assert!(
            (ratio - (16.0 / 9.0)).abs() < 0.02,
            "normal watch stage at {w}x{h} must be 16:9, got {}x{} (ratio {ratio:.4})",
            stage.width,
            stage.height
        );

        let hit = shell.document.context().world().hit_test(
            doc_id,
            stage.x + stage.width * 0.5,
            stage.y + stage.height * 0.5,
        );
        assert_eq!(
            hit,
            Some(handle.stage_node),
            "stage center must hit stage_node at {w}x{h}"
        );
    }
}

#[test]
fn local_bangumi_merge_prompt_opens_modal_dialog_and_dismisses_cleanly() {
    let mut app = AninekoApp::default();
    app.account.pending_local_merge = Some(anineko_app::LocalBangumiMergeSummary {
        collection_count: 3,
        watched_episode_count: 14,
    });
    let mut shell = AninekoShell::mount(app).expect("mount shell with pending merge");
    assert!(
        shell
            .modals
            .is_shown(shell.document.context(), ModalKind::MergeLocal),
        "pending_local_bangumi_merge should open the modal merge dialog on mount"
    );
    assert_eq!(
        shell
            .document
            .context()
            .world()
            .overlay_host(shell.overlay_host.stable_id())
            .and_then(|state| state.active),
        Some(shell.modals.node(ModalKind::MergeLocal))
    );

    let before_remounts = shell.page_remount_count;
    shell
        .apply_action(AppAction::Tracking(
            TrackingAction::DismissLocalBangumiMerge,
        ))
        .expect("dismiss merge dialog");
    assert!(shell.app.account.pending_local_merge.is_none());
    assert!(
        !shell
            .modals
            .is_shown(shell.document.context(), ModalKind::MergeLocal),
        "dismissing merge prompt must close the modal merge dialog"
    );
    assert_eq!(
        shell.page_remount_count, before_remounts,
        "dismissing merge dialog must not remount the active tracking page"
    );
}

#[test]
fn toggle_sidebar_expanded_resizes_sidebar_slot_between_rail_and_full() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    assert!(shell.app.settings.sidebar_expanded);
    let initial_w = shell
        .document
        .context()
        .read(shell.sidebar_slot, |s| s.node_style().layout.width)
        .expect("read expanded sidebar width");
    assert_eq!(
        initial_w,
        Some(LengthSpec::Px(crate::capsule::SIDEBAR_EXPANDED_WIDTH))
    );

    shell
        .apply_action(ShellAction::ToggleSidebarExpanded)
        .expect("collapse sidebar");
    assert!(!shell.app.settings.sidebar_expanded);
    let collapsed_w = shell
        .document
        .context()
        .read(shell.sidebar_slot, |s| s.node_style().layout.width)
        .expect("read collapsed sidebar width");
    assert_eq!(
        collapsed_w,
        Some(LengthSpec::Px(crate::capsule::SIDEBAR_COLLAPSED_WIDTH))
    );

    shell
        .apply_action(ShellAction::ToggleSidebarExpanded)
        .expect("expand sidebar again");
    assert!(shell.app.settings.sidebar_expanded);
    let expanded_w = shell
        .document
        .context()
        .read(shell.sidebar_slot, |s| s.node_style().layout.width)
        .expect("read expanded sidebar width again");
    assert_eq!(
        expanded_w,
        Some(LengthSpec::Px(crate::capsule::SIDEBAR_EXPANDED_WIDTH))
    );
}

#[test]
fn home_layout_dialog_opens_toggles_and_dismisses_on_escape_without_page_remount() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    let before_remounts = shell.page_remount_count;

    shell
        .apply_action(ShellAction::OpenHomeLayoutDialog)
        .expect("open home layout dialog");
    assert!(shell.app.tracking.home_layout_dialog_open);
    assert!(
        shell
            .modals
            .is_shown(shell.document.context(), ModalKind::HomeLayout),
    );
    assert_eq!(
        shell.page_remount_count, before_remounts,
        "opening home layout dialog must not remount active page"
    );

    shell
        .apply_action(ShellAction::ToggleHomeSection(
            HomeSectionKind::LocalLibraryQuick,
        ))
        .expect("toggle local library section");
    assert!(
        shell
            .app
            .settings
            .home_sections
            .iter()
            .find(|s| s.kind == HomeSectionKind::LocalLibraryQuick)
            .is_some_and(|s| s.visible)
    );

    shell
        .apply_action(ShellAction::CloseHomeLayoutDialog)
        .expect("close home layout dialog");
    assert!(!shell.app.tracking.home_layout_dialog_open);
    assert!(
        !shell
            .modals
            .is_shown(shell.document.context(), ModalKind::HomeLayout),
    );
}

#[test]
fn watch_overlay_panel_episodes_and_sources_keep_stage_overlay_visible() {
    let mut app = AninekoApp::default();
    let sid = app.catalog.subjects[0].id;
    app.dispatch(ShellAction::Navigate(Route::Watch(sid)));
    app.playback.state = PlaybackState::Playing;
    app.watch.stage_hovered = false;
    let mut shell = AninekoShell::mount(app).expect("mount shell on watch");

    assert!(!shell.watch_overlay_visible());

    shell
        .apply_action(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Episodes),
        ))
        .expect("open episodes popover");
    assert_eq!(shell.app.watch.overlay_panel, WatchOverlayPanel::Episodes);
    assert!(shell.watch_overlay_visible());

    shell
        .apply_action(AppAction::Playback(
            PlaybackAction::ToggleWatchOverlayPanel(WatchOverlayPanel::Sources),
        ))
        .expect("switch to sources popover");
    assert_eq!(shell.app.watch.overlay_panel, WatchOverlayPanel::Sources);
    assert!(shell.watch_overlay_visible());

    shell
        .apply_action(PlaybackAction::CloseWatchOverlayPanel)
        .expect("close watch overlay panel");
    assert_eq!(shell.app.watch.overlay_panel, WatchOverlayPanel::None);
    assert!(!shell.watch_overlay_visible());
}

#[test]
fn switching_between_cached_top_level_routes_reuses_mounted_pages_without_remounting() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    assert_eq!(shell.page_remount_count, 1, "initial Tracking mount");

    // Re-navigating to the already-active top-level route is a complete no-op.
    shell
        .apply_action(ShellAction::Navigate(Route::Tracking))
        .expect("noop navigate to Tracking");
    assert_eq!(shell.page_remount_count, 1);

    // First visit to Discover, Schedule, and Settings mounts each slot once.
    shell
        .apply_action(ShellAction::Navigate(Route::Discover))
        .expect("visit Discover");
    assert_eq!(shell.page_remount_count, 2);
    shell
        .apply_action(ShellAction::Navigate(Route::Schedule))
        .expect("visit Schedule");
    assert_eq!(shell.page_remount_count, 3);
    shell
        .apply_action(ShellAction::Navigate(Route::Settings))
        .expect("visit Settings");
    assert_eq!(shell.page_remount_count, 4);

    // Revisiting already-mounted cached routes must reuse them with zero remounts.
    for route in [
        Route::Tracking,
        Route::Discover,
        Route::Schedule,
        Route::Settings,
        Route::Tracking,
    ] {
        shell
            .apply_action(ShellAction::Navigate(route))
            .expect("revisit cached route");
        assert_eq!(
            shell.page_remount_count, 4,
            "revisiting {route:?} must not unmount or remount the page"
        );
    }
}

#[test]
fn cached_route_rebuilds_lazily_when_invalidated_by_data_change() {
    let mut shell = AninekoShell::mount(AninekoApp::default()).expect("mount shell");
    shell
        .apply_action(ShellAction::Navigate(Route::Discover))
        .expect("visit Discover");
    let remounts_after_discover = shell.page_remount_count;

    // Mutating Tracking state while on Discover marks Tracking dirty without remounting Discover.
    shell
        .apply_action(TrackingAction::SetCollectionTab(CollectionStatus::Done))
        .expect("update collection tab");
    assert_eq!(
        shell.page_remount_count, remounts_after_discover,
        "mutating Tracking state must not remount the active Discover page"
    );

    // Switching back to Tracking lazily rebuilds it once, then stays cached on subsequent visits.
    shell
        .apply_action(ShellAction::Navigate(Route::Tracking))
        .expect("return to invalidated Tracking");
    assert_eq!(shell.page_remount_count, remounts_after_discover + 1);

    shell
        .apply_action(ShellAction::Navigate(Route::Discover))
        .expect("return to clean Discover");
    assert_eq!(
        shell.page_remount_count,
        remounts_after_discover + 1,
        "clean Discover must still be reused without remounting"
    );
}

#[test]
fn visible_texture_plan_limits_schedule_to_day_headers_and_skips_poster_backdrops() {
    let mut app = AninekoApp::default();
    app.settings.bangumi.connected = true;

    // Default Schedule DailyGrid renders selected-day 2:3 posters and skips backdrop synthesis.
    app.nav.route = Route::Schedule;
    app.tracking.schedule_view_mode = ScheduleViewMode::DailyGrid;
    let daily_plan = collect_visible_texture_plan(&app);
    assert!(
        daily_plan.backdrops.is_empty(),
        "Schedule DailyGrid should not trigger backdrop synthesis"
    );
    assert!(
        !daily_plan.posters.is_empty(),
        "Schedule DailyGrid should request 2:3 posters for the active weekday"
    );

    // WeeklyCompact renders a theme-adaptive 7-column text board with zero backdrops/posters.
    app.tracking.schedule_view_mode = ScheduleViewMode::WeeklyCompact;
    let weekly_plan = collect_visible_texture_plan(&app);
    assert!(weekly_plan.posters.is_empty());
    assert!(weekly_plan.backdrops.is_empty());

    // TrackingGrid posters must populate `posters` only, never triggering backdrop synthesis.
    app.nav.route = Route::Tracking;
    app.settings.home_sections = vec![anineko_core::HomeSectionConfig::new(
        HomeSectionKind::TrackingGrid,
        true,
    )];
    let grid_plan = collect_visible_texture_plan(&app);
    assert!(
        !grid_plan.posters.is_empty(),
        "connected TrackingGrid should request visible posters"
    );
    assert!(
        grid_plan.backdrops.is_empty(),
        "TrackingGrid poster wall must not trigger backdrop synthesis or AniList lookups"
    );
}

#[test]
fn phase4_close_behavior_and_minimized_cli_flags() {
    assert!(!crate::should_start_minimized(&[], false));
    assert!(crate::should_start_minimized(&[], true));
    assert!(crate::should_start_minimized(
        &["anineko-desktop.exe".into(), "--minimized".into()],
        false
    ));

    // AskWhenActive with active playback opens close_confirm_dialog instead of exiting
    let mut active_app = AninekoApp::default();
    active_app.playback.state = PlaybackState::Playing;
    let mut shell = AninekoShell::mount(active_app).expect("mount shell");
    let close_update = shell.handle_window_event(WindowEvent::CloseRequested {
        id: WindowId::PRIMARY,
    });
    assert!(!close_update.exit);
    assert!(shell.app.system.close_confirm_dialog_open);

    // MinimizeToTray hides and skips taskbar without exiting
    let mut tray_app = AninekoApp::default();
    tray_app.settings.close_behavior = CloseBehavior::MinimizeToTray;
    let mut tray_shell = AninekoShell::mount(tray_app).expect("mount shell");
    let min_update = tray_shell.handle_window_event(WindowEvent::CloseRequested {
        id: WindowId::PRIMARY,
    });
    assert!(!min_update.exit);
    assert!(tray_shell.hidden_to_tray);
    assert_eq!(
        min_update.window_commands,
        vec![
            WindowCommand::SetMinimized {
                id: WindowId::PRIMARY,
                minimized: true,
            },
            WindowCommand::SetSkipTaskbar {
                id: WindowId::PRIMARY,
                skip_taskbar: true,
            },
        ]
    );
}
