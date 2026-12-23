//! Windows System Media Transport Controls (SMTC) integration for global media keys,
//! Bluetooth headset controls, lock-screen / volume-flyout media card, and timeline scrubbing.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anineko_app::{AninekoApp, PlaybackState, Route, format_episode_heading};

use crate::textures::TextureStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SmtcPlaybackStatus {
    Closed,
    Stopped,
    Playing,
    Paused,
    Changing,
}

/// Platform-independent snapshot of the media metadata & transport state pushed to SMTC.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SmtcSnapshot {
    pub active: bool,
    pub status: SmtcPlaybackStatus,
    pub subject_id: u64,
    pub title: String,
    pub subtitle: String,
    pub thumbnail_path: Option<PathBuf>,
    pub can_previous: bool,
    pub can_next: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
}

impl Default for SmtcSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            status: SmtcPlaybackStatus::Closed,
            subject_id: 0,
            title: String::new(),
            subtitle: String::new(),
            thumbnail_path: None,
            can_previous: false,
            can_next: false,
            position_secs: 0.0,
            duration_secs: 0.0,
        }
    }
}

/// Captures the current Watch / playback state as an [`SmtcSnapshot`].
#[must_use]
pub(crate) fn build_smtc_snapshot(app: &AninekoApp, textures: &TextureStore) -> SmtcSnapshot {
    let pb = &app.playback;
    let on_watch = matches!(app.route, Route::Watch(_));
    let has_media_activity = on_watch
        || matches!(
            pb.state,
            PlaybackState::Playing | PlaybackState::Paused | PlaybackState::Buffering
        );
    let active = pb.subject_id > 0 && has_media_activity;
    if !active {
        return SmtcSnapshot::default();
    }

    let subject = app
        .subject(pb.subject_id)
        .or_else(|| app.active_watch_subject_opt());
    let title = subject
        .map(|s| s.display_title().to_owned())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| "Anineko".to_owned());
    let subtitle = if pb.episode_number > 0.0 || !pb.episode_title.trim().is_empty() {
        format_episode_heading(pb.episode_number, &pb.episode_title)
    } else {
        pb.source_label.clone()
    };
    let thumbnail_path = subject.and_then(|s| textures.cached_cover_path(s.id, s.cover_url()));

    let status = match pb.state {
        PlaybackState::Playing => SmtcPlaybackStatus::Playing,
        PlaybackState::Paused => SmtcPlaybackStatus::Paused,
        PlaybackState::Buffering => SmtcPlaybackStatus::Changing,
        PlaybackState::Idle | PlaybackState::Ended => SmtcPlaybackStatus::Stopped,
    };

    SmtcSnapshot {
        active: true,
        status,
        subject_id: pb.subject_id,
        title,
        subtitle,
        thumbnail_path,
        can_previous: app.can_step_episode(-1),
        can_next: app.can_step_episode(1),
        position_secs: pb.position_secs.max(0.0),
        duration_secs: pb.duration_secs.max(0.0),
    }
}

/// Returns `true` when `next` differs meaningfully from `prev` (ignoring tiny continuous
/// playback position advances until `TIMELINE_PUSH_INTERVAL` has elapsed or a seek jump occurs).
pub(crate) fn should_push_smtc_update(
    prev: Option<&SmtcSnapshot>,
    next: &SmtcSnapshot,
    last_pushed_at: Option<Instant>,
    now: Instant,
) -> bool {
    const TIMELINE_PUSH_INTERVAL: Duration = Duration::from_secs(1);

    let Some(prev) = prev else {
        return true;
    };
    if prev.active != next.active
        || prev.status != next.status
        || prev.subject_id != next.subject_id
        || prev.title != next.title
        || prev.subtitle != next.subtitle
        || prev.thumbnail_path != next.thumbnail_path
        || prev.can_previous != next.can_previous
        || prev.can_next != next.can_next
        || (prev.duration_secs - next.duration_secs).abs() > 0.5
    {
        return true;
    }
    if !next.active {
        return false;
    }
    if (next.position_secs - prev.position_secs).abs() > 1.5 {
        return true;
    }
    last_pushed_at.is_none_or(|t| now.duration_since(t) >= TIMELINE_PUSH_INTERVAL)
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread::JoinHandle;

    use anineko_app::{AppAction, PlaybackAction};
    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        SystemMediaTransportControls, SystemMediaTransportControlsButton,
        SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsTimelineProperties,
    };
    use windows::Storage::Streams::{
        DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
    };
    use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, MSG,
        PostMessageW, RegisterClassW, TranslateMessage, WM_APP, WNDCLASSW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::{HSTRING, w};

    use super::{SmtcPlaybackStatus, SmtcSnapshot};

    const WM_SMTC_WAKE: u32 = WM_APP + 1;
    const WM_SMTC_SHUTDOWN: u32 = WM_APP + 2;

    enum SmtcCmd {
        Update(SmtcSnapshot),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct DisplayKey {
        subject_id: u64,
        title: String,
        subtitle: String,
        thumbnail_path: Option<std::path::PathBuf>,
    }

    pub(crate) struct SmtcController {
        tx: mpsc::Sender<SmtcCmd>,
        hwnd_raw: Arc<AtomicIsize>,
        shutdown: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl SmtcController {
        pub(crate) fn start(dispatch_action: Arc<dyn Fn(AppAction) + Send + Sync>) -> Option<Self> {
            let (tx, rx) = mpsc::channel::<SmtcCmd>();
            let hwnd_raw = Arc::new(AtomicIsize::new(0));
            let hwnd_clone = Arc::clone(&hwnd_raw);
            let shutdown = Arc::new(AtomicBool::new(false));
            let shutdown_clone = Arc::clone(&shutdown);

            let thread = std::thread::Builder::new()
                .name("anineko-smtc".into())
                .spawn(move || {
                    run_smtc_thread(rx, hwnd_clone, shutdown_clone, dispatch_action);
                })
                .ok()?;

            Some(Self {
                tx,
                hwnd_raw,
                shutdown,
                thread: Some(thread),
            })
        }

        pub(crate) fn update(&self, snapshot: SmtcSnapshot) {
            if self.tx.send(SmtcCmd::Update(snapshot)).is_ok() {
                let raw = self.hwnd_raw.load(Ordering::Acquire);
                if raw != 0 {
                    let hwnd = HWND(raw as *mut core::ffi::c_void);
                    // SAFETY: `hwnd` is alive while `thread` is running; posting WM_SMTC_WAKE wakes GetMessageW.
                    unsafe {
                        let _ = PostMessageW(Some(hwnd), WM_SMTC_WAKE, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
    }

    impl Drop for SmtcController {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            let raw = self.hwnd_raw.swap(0, Ordering::AcqRel);
            if raw != 0 {
                let hwnd = HWND(raw as *mut core::ffi::c_void);
                // SAFETY: `hwnd` belongs to the SMTC thread; WM_SMTC_SHUTDOWN destroys it and ends the loop.
                unsafe {
                    let _ = PostMessageW(Some(hwnd), WM_SMTC_SHUTDOWN, WPARAM(0), LPARAM(0));
                }
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: Paired with successful `CoInitializeEx` on the same thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe extern "system" fn smtc_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: Standard Win32 default window procedure forwarding.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn run_smtc_thread(
        rx: mpsc::Receiver<SmtcCmd>,
        hwnd_slot: Arc<AtomicIsize>,
        shutdown: Arc<AtomicBool>,
        dispatch_action: Arc<dyn Fn(AppAction) + Send + Sync>,
    ) {
        if shutdown.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: Initializing single-threaded COM/WinRT apartment for this dedicated thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() {
            eprintln!("Anineko SMTC disabled: CoInitializeEx failed: {hr:?}");
            return;
        }
        let _com_guard = ComGuard(true);

        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let class_name = w!("AninekoSmtcMessageWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(smtc_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        // SAFETY: `wc` points to valid static class name and function pointer.
        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0 {
            let last_err = windows::core::Error::from_thread();
            if last_err.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                eprintln!("Anineko SMTC disabled: RegisterClassW failed: {last_err}");
                return;
            }
        }

        // SMTC requires a top-level window (NOT HWND_MESSAGE); keep it hidden with toolwindow/noactivate flags.
        // SAFETY: Valid class name and module instance on current thread.
        let hwnd = match unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class_name,
                w!("Anineko Media"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        } {
            Ok(h) if !h.0.is_null() => h,
            Ok(_) => {
                eprintln!("Anineko SMTC disabled: CreateWindowExW returned null HWND");
                return;
            }
            Err(err) => {
                eprintln!("Anineko SMTC disabled: CreateWindowExW failed: {err}");
                return;
            }
        };

        let smtc = match create_smtc_for_window(hwnd, dispatch_action) {
            Ok(s) => s,
            Err(err) => {
                // SAFETY: Clean up created HWND before returning failure.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                eprintln!("Anineko SMTC disabled: {err}");
                return;
            }
        };

        if shutdown.load(Ordering::Acquire) {
            // SAFETY: Clean up created HWND if controller dropped while SMTC was initializing.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }

        let raw = hwnd.0 as isize;
        hwnd_slot.store(raw, Ordering::Release);

        let mut last_display_key: Option<DisplayKey> = None;
        let mut initial_latest = None;
        while let Ok(SmtcCmd::Update(snap)) = rx.try_recv() {
            initial_latest = Some(snap);
        }
        if let Some(snap) = initial_latest {
            apply_smtc_snapshot(&smtc, &snap, &mut last_display_key);
        }

        let mut msg = MSG::default();
        loop {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            // SAFETY: Standard Win32 message loop for the thread-owned `hwnd`.
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            if msg.message == WM_SMTC_SHUTDOWN {
                break;
            }
            if msg.message == WM_SMTC_WAKE {
                let mut latest = None;
                while let Ok(SmtcCmd::Update(snap)) = rx.try_recv() {
                    latest = Some(snap);
                }
                if let Some(snap) = latest {
                    apply_smtc_snapshot(&smtc, &snap, &mut last_display_key);
                }
                continue;
            }
            // SAFETY: Dispatch standard Win32/WinRT apartment messages.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        hwnd_slot.store(0, Ordering::Release);
        // SAFETY: `hwnd` was created on this thread and is destroyed before thread exit.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    fn create_smtc_for_window(
        hwnd: HWND,
        dispatch_action: Arc<dyn Fn(AppAction) + Send + Sync>,
    ) -> Result<SystemMediaTransportControls, String> {
        let interop: ISystemMediaTransportControlsInterop = windows::core::factory::<
            SystemMediaTransportControls,
            ISystemMediaTransportControlsInterop,
        >()
        .map_err(|e| format!("SMTC interop factory failed: {e}"))?;
        // SAFETY: `hwnd` is a live top-level window owned by the calling STA thread.
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd) }
            .map_err(|e| format!("GetForWindow failed: {e}"))?;

        let _ = smtc.SetIsEnabled(false);
        let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);

        let dispatch_btn = Arc::clone(&dispatch_action);
        let btn_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Ok(button) = args.Button()
            {
                let action = match button {
                    SystemMediaTransportControlsButton::Play => Some(AppAction::Playback(
                        PlaybackAction::SetPlaybackPlaying(true),
                    )),
                    SystemMediaTransportControlsButton::Pause => Some(AppAction::Playback(
                        PlaybackAction::SetPlaybackPlaying(false),
                    )),
                    SystemMediaTransportControlsButton::Stop => {
                        Some(AppAction::Playback(PlaybackAction::StopPlayback))
                    }
                    SystemMediaTransportControlsButton::Next => {
                        Some(AppAction::Playback(PlaybackAction::PlayNextEpisode))
                    }
                    SystemMediaTransportControlsButton::Previous => {
                        Some(AppAction::Playback(PlaybackAction::PlayPreviousEpisode))
                    }
                    _ => None,
                };
                if let Some(action) = action {
                    dispatch_btn(action);
                }
            }
            Ok(())
        });
        smtc.ButtonPressed(&btn_handler)
            .map_err(|e| format!("ButtonPressed subscribe failed: {e}"))?;

        let pos_handler = TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Ok(ts) = args.RequestedPlaybackPosition()
            {
                let secs = (ts.Duration as f64 / 10_000_000.0).max(0.0);
                dispatch_action(AppAction::Playback(PlaybackAction::SeekPlayback(secs)));
            }
            Ok(())
        });
        smtc.PlaybackPositionChangeRequested(&pos_handler)
            .map_err(|e| format!("PlaybackPositionChangeRequested subscribe failed: {e}"))?;

        Ok(smtc)
    }

    fn apply_smtc_snapshot(
        smtc: &SystemMediaTransportControls,
        snap: &SmtcSnapshot,
        last_display_key: &mut Option<DisplayKey>,
    ) {
        if !snap.active {
            let _ = smtc.SetIsEnabled(false);
            let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
            *last_display_key = None;
            return;
        }

        let _ = smtc.SetIsEnabled(true);
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsStopEnabled(true);
        let _ = smtc.SetIsPreviousEnabled(snap.can_previous);
        let _ = smtc.SetIsNextEnabled(snap.can_next);

        let status = match snap.status {
            SmtcPlaybackStatus::Closed => MediaPlaybackStatus::Closed,
            SmtcPlaybackStatus::Stopped => MediaPlaybackStatus::Stopped,
            SmtcPlaybackStatus::Playing => MediaPlaybackStatus::Playing,
            SmtcPlaybackStatus::Paused => MediaPlaybackStatus::Paused,
            SmtcPlaybackStatus::Changing => MediaPlaybackStatus::Changing,
        };
        let _ = smtc.SetPlaybackStatus(status);

        let next_key = DisplayKey {
            subject_id: snap.subject_id,
            title: snap.title.clone(),
            subtitle: snap.subtitle.clone(),
            thumbnail_path: snap.thumbnail_path.clone(),
        };
        if last_display_key.as_ref() != Some(&next_key) {
            if let Ok(updater) = smtc.DisplayUpdater() {
                let _ = updater.SetType(MediaPlaybackType::Video);
                if let Ok(video) = updater.VideoProperties() {
                    let _ = video.SetTitle(&HSTRING::from(snap.title.as_str()));
                    let _ = video.SetSubtitle(&HSTRING::from(snap.subtitle.as_str()));
                }
                if let Some(thumb) = load_thumbnail_reference(snap.thumbnail_path.as_ref()) {
                    let _ = updater.SetThumbnail(&thumb);
                }
                let _ = updater.Update();
            }
            *last_display_key = Some(next_key);
        }

        if snap.duration_secs > 0.0
            && let Ok(timeline) = SystemMediaTransportControlsTimelineProperties::new()
        {
            let dur_ticks = secs_to_ticks(snap.duration_secs);
            let pos_ticks = secs_to_ticks(snap.position_secs.min(snap.duration_secs));
            let _ = timeline.SetStartTime(TimeSpan { Duration: 0 });
            let _ = timeline.SetMinSeekTime(TimeSpan { Duration: 0 });
            let _ = timeline.SetEndTime(TimeSpan {
                Duration: dur_ticks,
            });
            let _ = timeline.SetMaxSeekTime(TimeSpan {
                Duration: dur_ticks,
            });
            let _ = timeline.SetPosition(TimeSpan {
                Duration: pos_ticks,
            });
            let _ = smtc.UpdateTimelineProperties(&timeline);
        }
    }

    fn secs_to_ticks(secs: f64) -> i64 {
        (secs.max(0.0) * 10_000_000.0).round() as i64
    }

    fn load_thumbnail_reference(path: Option<&PathBuf>) -> Option<RandomAccessStreamReference> {
        let bytes: Vec<u8> = path
            .and_then(|p| std::fs::read(p).ok())
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| crate::APP_ICON_PNG.to_vec());

        let stream = InMemoryRandomAccessStream::new().ok()?;
        let out_stream = stream.GetOutputStreamAt(0).ok()?;
        let writer = DataWriter::CreateDataWriter(&out_stream).ok()?;
        writer.WriteBytes(&bytes).ok()?;
        let _ = writer.StoreAsync().ok()?.join();
        let _ = writer.FlushAsync().ok()?.join();
        let _ = writer.DetachStream();
        let _ = stream.Seek(0);
        RandomAccessStreamReference::CreateFromStream(&stream).ok()
    }
}

#[cfg(not(windows))]
mod imp {
    use std::sync::Arc;

    use anineko_app::{AppAction, PlaybackAction};

    use super::SmtcSnapshot;

    pub(crate) struct SmtcController;

    impl SmtcController {
        pub(crate) fn start(
            _dispatch_action: Arc<dyn Fn(AppAction) + Send + Sync>,
        ) -> Option<Self> {
            None
        }

        pub(crate) fn update(&self, _snapshot: SmtcSnapshot) {}
    }
}

pub(crate) use imp::SmtcController;
