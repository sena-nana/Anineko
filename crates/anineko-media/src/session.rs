//! Safe `libmpv` playback session wrapper supporting both SW RGBA rendering and
//! OpenGL/ANGLE zero-copy FBO rendering.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_int, c_void};

use crate::enhancement::{
    DisplayCapabilities, EnhancementStatus, HdrMode, MpvEnhancementPlan, SuperResolutionMode,
    VideoEnhancementConfig, build_enhancement_plan, probe_display_capabilities,
    push_sdr_tonemap_options,
};
use crate::ffi::{
    self, MpvEventEndFile, MpvNode, MpvNodeList, MpvNodeValue, MpvOpenGlFbo, MpvOpenGlInitParams,
    MpvRenderFrameInfo, MpvRenderParam, end_file_reason, event_id, format, render_param,
};
use crate::{MediaChapter, MediaError, MediaTrack, TrackKind};

const BUFFER_ALIGN: usize = 64;

/// Optional HTTP headers (`Referer`, `User-Agent`, custom headers, proxy) passed to `libmpv`
/// when opening remote HTTP/HLS streaming URLs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaPlaybackHeaders {
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub http_headers: Vec<(String, String)>,
    pub http_proxy: Option<String>,
}

/// Low-level lifecycle events drained from `libmpv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MpvSessionEvent {
    FileLoaded,
    PlaybackRestart,
    Ended,
    Stopped,
    Error(String),
    Shutdown,
}

/// Configuration for creating a live [`MpvSession`].
#[derive(Debug, Clone, Default)]
pub struct MpvSessionOptions {
    pub audio_output: Option<String>,
    pub render_pacing: bool,
    /// Video super-resolution and HDR / SDR tone-mapping configuration applied at init time.
    pub enhancement: VideoEnhancementConfig,
    /// Optional pre-probed GPU/display capabilities; probed automatically on Windows when `None`.
    pub display_capabilities: Option<DisplayCapabilities>,
}

/// Owns a `mpv_handle` and `mpv_render_context`.
///
/// `Send` but not `Sync`: intended to be driven serially by the player owner / worker thread.
pub struct MpvSession {
    mpv: *mut c_void,
    render: *mut c_void,
    sw_format: &'static CStr,
    fix_alpha: bool,
    dead: bool,
    opengl: bool,
    rendered_frame: bool,
    options: MpvSessionOptions,
    display_capabilities: DisplayCapabilities,
    enhancement_config: VideoEnhancementConfig,
    enhancement_status: EnhancementStatus,
    pending: VecDeque<MpvSessionEvent>,
}

// SAFETY: libmpv handles can be moved across threads as long as all calls are serialized (`!Sync`).
unsafe impl Send for MpvSession {}

impl MpvSession {
    /// Creates a software-rendered `libmpv` session (`hwdec=auto-copy`, `API_TYPE="sw"`).
    pub fn try_new_software(options: MpvSessionOptions) -> Result<Self, MediaError> {
        Self::create(options, None)
    }

    /// Creates an OpenGL/ANGLE zero-copy `libmpv` session (`hwdec=auto`, `API_TYPE="opengl"`).
    ///
    /// # Safety
    /// The caller must guarantee the GL/ANGLE context stays alive and current on the
    /// calling thread for creation, rendering, and destruction.
    pub unsafe fn try_new_opengl(
        options: MpvSessionOptions,
        get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
        context: *mut c_void,
    ) -> Result<Self, MediaError> {
        Self::create(
            options,
            Some(MpvOpenGlInitParams {
                get_proc_address,
                get_proc_address_ctx: context,
            }),
        )
    }

    fn create(
        options: MpvSessionOptions,
        opengl: Option<MpvOpenGlInitParams>,
    ) -> Result<Self, MediaError> {
        let api = ffi::libmpv().map_err(MediaError::BackendUnavailable)?;
        unsafe {
            let mpv = (api.create)();
            if mpv.is_null() {
                return Err(MediaError::BackendUnavailable(
                    "mpv_create returned null".to_string(),
                ));
            }
            match Self::initialize(api, mpv, &options, opengl) {
                Ok(session) => Ok(session),
                Err(err) => {
                    (api.terminate_destroy)(mpv);
                    Err(err)
                }
            }
        }
    }

    unsafe fn initialize(
        api: &'static ffi::MpvApi,
        mpv: *mut c_void,
        options: &MpvSessionOptions,
        mut opengl: Option<MpvOpenGlInitParams>,
    ) -> Result<Self, MediaError> {
        let set_option = |name: &CStr, value: &CStr| -> Result<(), MediaError> {
            let code = unsafe { (api.set_option_string)(mpv, name.as_ptr(), value.as_ptr()) };
            if code == 0 {
                Ok(())
            } else {
                Err(MediaError::CommandFailed(format!(
                    "mpv_set_option_string({}) failed: {} ({code})",
                    name.to_string_lossy(),
                    ffi::error_message(code)
                )))
            }
        };

        let set_option_str = |name: &str, value: &str| -> Result<(), String> {
            let cname =
                CString::new(name).map_err(|_| format!("option name contains NUL: {name}"))?;
            let cval =
                CString::new(value).map_err(|_| format!("option value contains NUL: {value}"))?;
            let code = unsafe { (api.set_option_string)(mpv, cname.as_ptr(), cval.as_ptr()) };
            if code == 0 {
                Ok(())
            } else {
                Err(format!("{} ({code})", ffi::error_message(code)))
            }
        };

        let is_opengl = opengl.is_some();
        let display_capabilities = options
            .display_capabilities
            .clone()
            .unwrap_or_else(probe_display_capabilities);
        let plan = build_enhancement_plan(options.enhancement, &display_capabilities, is_opengl);

        set_option(c"vo", c"libmpv")?;
        set_option(c"idle", c"yes")?;
        let _ = set_option(c"audio-display", c"no");
        let _ = set_option(c"osc", c"no");
        let _ = set_option(c"load-scripts", c"no");
        let _ = set_option(c"ytdl", c"no");
        let _ = set_option(c"autoload-files", c"no");

        let enhancement_status = apply_plan_with_setter(&plan, is_opengl, set_option_str);

        if let Some(ao) = &options.audio_output {
            let value = CString::new(ao.as_str())
                .map_err(|_| MediaError::CommandFailed("audio_output contains NUL".into()))?;
            set_option(c"ao", &value)?;
        }

        let init_code = unsafe { (api.initialize)(mpv) };
        if init_code != 0 {
            return Err(MediaError::CommandFailed(format!(
                "mpv_initialize failed: {} ({init_code})",
                ffi::error_message(init_code)
            )));
        }

        let mut params = [
            MpvRenderParam::of_str(
                render_param::API_TYPE,
                if is_opengl {
                    ffi::API_TYPE_OPENGL
                } else {
                    ffi::API_TYPE_SW
                },
            ),
            match &mut opengl {
                Some(init) => MpvRenderParam::of(render_param::OPENGL_INIT_PARAMS, init),
                None => MpvRenderParam::terminator(),
            },
            MpvRenderParam::terminator(),
        ];
        let mut render: *mut c_void = std::ptr::null_mut();
        let rc_code = unsafe { (api.render_context_create)(&mut render, mpv, params.as_mut_ptr()) };
        if rc_code != 0 {
            return Err(MediaError::CommandFailed(format!(
                "mpv_render_context_create failed: {} ({rc_code})",
                ffi::error_message(rc_code)
            )));
        }

        Ok(Self {
            mpv,
            render,
            sw_format: ffi::SW_FORMAT_RGBA,
            fix_alpha: false,
            dead: false,
            opengl: is_opengl,
            rendered_frame: false,
            options: options.clone(),
            display_capabilities,
            enhancement_config: options.enhancement,
            enhancement_status,
            pending: VecDeque::new(),
        })
    }

    /// Returns the hardware GPU & display HDR capabilities associated with this session.
    #[must_use]
    pub fn display_capabilities(&self) -> &DisplayCapabilities {
        &self.display_capabilities
    }

    /// Returns the currently requested [`VideoEnhancementConfig`].
    #[must_use]
    pub const fn enhancement_config(&self) -> VideoEnhancementConfig {
        self.enhancement_config
    }

    /// Returns the latest resolved [`EnhancementStatus`], including any runtime fallback reason.
    #[must_use]
    pub fn enhancement_status(&self) -> &EnhancementStatus {
        &self.enhancement_status
    }

    /// Applies updated super-resolution and HDR / tone-mapping settings live to the running
    /// `libmpv` session with graceful fallback if a filter or property is rejected.
    pub fn apply_enhancement(&mut self, config: VideoEnhancementConfig) -> EnhancementStatus {
        self.enhancement_config = config;
        let plan = build_enhancement_plan(config, &self.display_capabilities, self.opengl);

        if self.dead {
            let mut status = plan.status;
            append_fallback(&mut status.fallback_reason, "mpv session closed");
            self.enhancement_status = status.clone();
            return status;
        }
        let Some(api) = self.api() else {
            let mut status = plan.status;
            append_fallback(&mut status.fallback_reason, "libmpv unavailable");
            self.enhancement_status = status.clone();
            return status;
        };

        let mpv = self.mpv;
        let status = apply_plan_with_setter(&plan, self.opengl, |name, value| {
            set_mpv_property_string(api, mpv, name, value)
        });
        self.enhancement_status = status.clone();
        status
    }

    /// Updates cached [`DisplayCapabilities`] (e.g. after a display HDR change) and re-applies
    /// the current enhancement configuration.
    pub fn set_display_capabilities(
        &mut self,
        capabilities: DisplayCapabilities,
    ) -> EnhancementStatus {
        self.display_capabilities = capabilities;
        self.apply_enhancement(self.enhancement_config)
    }

    pub fn load(&mut self, uri: &str) -> Result<(), MediaError> {
        self.load_with_headers(uri, &MediaPlaybackHeaders::default())
    }

    /// Loads `uri` into `libmpv` after applying (or clearing) HTTP `referrer`, `user-agent`,
    /// and `http-header-fields` so stale headers from a previous stream never leak across opens.
    pub fn load_with_headers(
        &mut self,
        uri: &str,
        headers: &MediaPlaybackHeaders,
    ) -> Result<(), MediaError> {
        if uri.trim().is_empty() {
            return Err(MediaError::OpenFailed {
                uri: uri.to_string(),
                reason: "empty source URI".into(),
            });
        }
        if let Some(api) = self.api()
            && !self.dead
        {
            let sanitize =
                |s: &str| -> String { s.replace(['\r', '\n', '\0'], " ").trim().to_owned() };
            let referer = headers.referer.as_deref().map(sanitize).unwrap_or_default();
            let user_agent = headers
                .user_agent
                .as_deref()
                .map(sanitize)
                .unwrap_or_default();
            let header_fields = headers
                .http_headers
                .iter()
                .filter_map(|(k, v)| {
                    let key = sanitize(k);
                    let val = sanitize(v);
                    if key.is_empty() || val.is_empty() {
                        None
                    } else {
                        Some(format!("{key}: {val}"))
                    }
                })
                .collect::<Vec<_>>()
                .join(",");

            let _ = set_mpv_property_string(api, self.mpv, "referrer", &referer);
            let _ = set_mpv_property_string(api, self.mpv, "user-agent", &user_agent);
            let _ = set_mpv_property_string(api, self.mpv, "http-header-fields", &header_fields);
            let effective_proxy = if anineko_core::is_loopback_or_local_uri(uri) {
                String::new()
            } else {
                headers
                    .http_proxy
                    .as_deref()
                    .map(sanitize)
                    .unwrap_or_default()
            };
            let _ = set_mpv_property_string(api, self.mpv, "http-proxy", &effective_proxy);
        }
        self.rendered_frame = false;
        self.command(&["loadfile", uri, "replace"])
            .map_err(|err| MediaError::OpenFailed {
                uri: uri.to_string(),
                reason: err.to_string(),
            })
    }

    pub fn play(&mut self) -> Result<(), MediaError> {
        self.set_flag("pause", false)
    }

    pub fn pause(&mut self) -> Result<(), MediaError> {
        self.set_flag("pause", true)
    }

    pub fn stop(&mut self) -> Result<(), MediaError> {
        self.rendered_frame = false;
        self.command(&["stop"])
    }

    pub fn seek(&mut self, position_secs: f64) -> Result<(), MediaError> {
        if !position_secs.is_finite() || position_secs < 0.0 {
            return Err(MediaError::CommandFailed(
                "seek position must be a non-negative finite number".into(),
            ));
        }
        let target = format!("{position_secs:.3}");
        self.command(&["seek", &target, "absolute"])
    }

    pub fn set_volume_percent(&mut self, volume_percent: f64) -> Result<(), MediaError> {
        if !volume_percent.is_finite() {
            return Err(MediaError::CommandFailed("volume must be finite".into()));
        }
        self.set_double("volume", volume_percent.clamp(0.0, 100.0))
    }

    pub fn set_muted(&mut self, muted: bool) -> Result<(), MediaError> {
        self.set_flag("mute", muted)
    }

    pub fn set_speed(&mut self, speed: f64) -> Result<(), MediaError> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err(MediaError::CommandFailed(
                "playback speed must be a positive finite number".into(),
            ));
        }
        self.set_double("speed", speed.clamp(0.25, 4.0))
    }

    pub fn set_subtitle_track(&mut self, track_id: Option<i64>) -> Result<(), MediaError> {
        match track_id {
            Some(id) if id > 0 => {
                let id_str = id.to_string();
                self.command(&["set", "sid", &id_str])
            }
            _ => self.command(&["set", "sid", "no"]),
        }
    }

    pub fn set_audio_track(&mut self, track_id: Option<i64>) -> Result<(), MediaError> {
        match track_id {
            Some(id) if id > 0 => {
                let id_str = id.to_string();
                self.command(&["set", "aid", &id_str])
            }
            _ => self.command(&["set", "aid", "no"]),
        }
    }

    pub fn set_http_proxy(&mut self, proxy_url: Option<&str>) -> Result<(), MediaError> {
        if self.dead {
            return Ok(());
        }
        let Some(api) = self.api() else {
            return Ok(());
        };
        let sanitized = proxy_url
            .map(|s| s.replace(['\r', '\n', '\0'], " ").trim().to_owned())
            .unwrap_or_default();
        set_mpv_property_string(api, self.mpv, "http-proxy", &sanitized)
            .map_err(MediaError::CommandFailed)
    }

    pub fn set_subtitle_delay(&mut self, secs: f64) -> Result<(), MediaError> {
        if !secs.is_finite() {
            return Err(MediaError::CommandFailed(
                "subtitle delay must be finite".into(),
            ));
        }
        self.set_double("sub-delay", secs.clamp(-60.0, 60.0))
    }

    pub fn set_subtitle_scale(&mut self, scale: f64) -> Result<(), MediaError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(MediaError::CommandFailed(
                "subtitle scale must be positive".into(),
            ));
        }
        self.set_double("sub-scale", scale.clamp(0.3, 3.0))
    }

    pub fn set_aspect_ratio(
        &mut self,
        aspect_override: &str,
        keepaspect: bool,
    ) -> Result<(), MediaError> {
        if let Some(api) = self.api()
            && !self.dead
        {
            set_mpv_property_string(api, self.mpv, "video-aspect-override", aspect_override)
                .map_err(MediaError::CommandFailed)?;
        }
        self.set_flag("keepaspect", keepaspect)
    }

    pub fn take_screenshot(&mut self, output_path: &std::path::Path) -> Result<(), MediaError> {
        if let Some(parent) = output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let path_str = output_path.to_string_lossy();
        self.command(&["screenshot-to-file", path_str.as_ref(), "subtitles"])
    }

    pub fn set_ass_overlay(
        &mut self,
        id: i64,
        res_x: i64,
        res_y: i64,
        ass_events: &str,
    ) -> Result<(), MediaError> {
        self.send_osd_overlay(id, "ass-events", ass_events, Some((res_x, res_y)))
    }

    pub fn clear_ass_overlay(&mut self, id: i64) -> Result<(), MediaError> {
        self.send_osd_overlay(id, "none", "", None)
    }

    fn send_osd_overlay(
        &mut self,
        id: i64,
        fmt_name: &str,
        data: &str,
        res: Option<(i64, i64)>,
    ) -> Result<(), MediaError> {
        if self.dead {
            return Ok(());
        }
        let Some(api) = self.api() else {
            return Err(MediaError::BackendUnavailable("libmpv unavailable".into()));
        };
        let sanitized_data = data.replace('\0', " ");
        let c_fmt_val = CString::new(fmt_name)
            .map_err(|_| MediaError::CommandFailed("format contains NUL".into()))?;
        let c_data_val = CString::new(sanitized_data)
            .map_err(|_| MediaError::CommandFailed("overlay data contains NUL".into()))?;

        let mut key_ptrs: Vec<*mut c_char> = vec![
            c"name".as_ptr().cast_mut(),
            c"id".as_ptr().cast_mut(),
            c"format".as_ptr().cast_mut(),
            c"data".as_ptr().cast_mut(),
        ];
        let mut values: Vec<MpvNode> = vec![
            MpvNode {
                u: MpvNodeValue {
                    string: c"osd-overlay".as_ptr().cast_mut(),
                },
                format: format::STRING,
            },
            MpvNode {
                u: MpvNodeValue { int64: id },
                format: format::INT64,
            },
            MpvNode {
                u: MpvNodeValue {
                    string: c_fmt_val.as_ptr().cast_mut(),
                },
                format: format::STRING,
            },
            MpvNode {
                u: MpvNodeValue {
                    string: c_data_val.as_ptr().cast_mut(),
                },
                format: format::STRING,
            },
        ];
        if let Some((rx, ry)) = res {
            key_ptrs.push(c"res_x".as_ptr().cast_mut());
            values.push(MpvNode {
                u: MpvNodeValue { int64: rx.max(320) },
                format: format::INT64,
            });
            key_ptrs.push(c"res_y".as_ptr().cast_mut());
            values.push(MpvNode {
                u: MpvNodeValue { int64: ry.max(180) },
                format: format::INT64,
            });
        }

        let mut map_list = MpvNodeList {
            num: values.len() as c_int,
            values: values.as_mut_ptr(),
            keys: key_ptrs.as_mut_ptr(),
        };
        let mut args = MpvNode {
            u: MpvNodeValue {
                list: &mut map_list as *mut MpvNodeList,
            },
            format: format::NODE_MAP,
        };
        let mut result = OwnedMpvNode::new(api);
        // SAFETY: all keys, values, CStrings, and `map_list` outlive the synchronous FFI call.
        let code = unsafe { (api.command_node)(self.mpv, &mut args, &mut result.node) };
        if code == 0 {
            Ok(())
        } else {
            Err(MediaError::CommandFailed(format!(
                "osd-overlay failed: {}",
                ffi::error_message(code)
            )))
        }
    }

    pub fn add_external_subtitle(&mut self, path_or_url: &str) -> Result<i64, MediaError> {
        if path_or_url.trim().is_empty() {
            return Err(MediaError::CommandFailed(
                "subtitle path must not be empty".into(),
            ));
        }
        self.command(&["sub-add", path_or_url, "select"])?;
        Ok(self.get_int64("sid").unwrap_or(1))
    }

    #[must_use]
    pub fn time_pos(&self) -> Option<f64> {
        self.get_double("time-pos")
    }

    #[must_use]
    pub fn duration(&self) -> Option<f64> {
        self.get_double("duration")
    }

    #[must_use]
    pub fn buffered_until_secs(&self) -> Option<f64> {
        self.get_double("demuxer-cache-time")
    }

    #[must_use]
    pub fn paused(&self) -> bool {
        self.get_flag("pause").unwrap_or(true)
    }

    #[must_use]
    pub fn muted(&self) -> bool {
        self.get_flag("mute").unwrap_or(false)
    }

    #[must_use]
    pub fn volume_percent(&self) -> Option<f64> {
        self.get_double("volume")
    }

    #[must_use]
    pub fn speed(&self) -> Option<f64> {
        self.get_double("speed")
    }

    #[must_use]
    pub fn hwdec_current(&self) -> Option<String> {
        self.get_string("hwdec-current")
    }

    #[must_use]
    pub fn video_dimensions(&self) -> Option<(u32, u32)> {
        let w = self
            .get_int64("dwidth")
            .or_else(|| self.get_int64("width"))?;
        let h = self
            .get_int64("dheight")
            .or_else(|| self.get_int64("height"))?;
        Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
    }

    /// Queries `track-list` from `libmpv` and decodes video, audio, and subtitle tracks.
    #[must_use]
    pub fn tracks(&self) -> Vec<MediaTrack> {
        if self.dead {
            return Vec::new();
        }
        let Some(api) = self.api() else {
            return Vec::new();
        };
        let mut owned = OwnedMpvNode::new(api);
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                c"track-list".as_ptr(),
                format::NODE,
                (&mut owned.node as *mut MpvNode).cast::<c_void>(),
            )
        };
        if code != 0 || owned.node.format != format::NODE_ARRAY {
            return Vec::new();
        }
        parse_track_list_node(&owned.node)
    }

    /// Queries `chapter-list` from `libmpv` and decodes chapters with inferred end timestamps.
    #[must_use]
    pub fn chapters(&self) -> Vec<MediaChapter> {
        if self.dead {
            return Vec::new();
        }
        let Some(api) = self.api() else {
            return Vec::new();
        };
        let mut owned = OwnedMpvNode::new(api);
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                c"chapter-list".as_ptr(),
                format::NODE,
                (&mut owned.node as *mut MpvNode).cast::<c_void>(),
            )
        };
        if code != 0 || owned.node.format != format::NODE_ARRAY {
            return Vec::new();
        }
        parse_chapter_list_node(&owned.node, self.duration())
    }

    pub fn poll_event(&mut self) -> Option<MpvSessionEvent> {
        self.drain();
        self.pending.pop_front()
    }

    /// Renders the current frame into tightly-aligned RGBA8 bytes (`(pixels, stride, pts)`).
    pub fn render_software_rgba(
        &mut self,
        width: u32,
        height: u32,
    ) -> Option<(Vec<u8>, usize, f64)> {
        let (mut out, offset, stride, pts) =
            self.render_software_rgba_with_buffer(width, height, |needed| vec![0u8; needed])?;
        let used = stride.checked_mul(height as usize)?;
        if offset > 0 {
            out.copy_within(offset..offset + used, 0);
        }
        out.truncate(used);
        Some((out, stride, pts))
    }

    /// Renders directly into a caller-provided RGBA8 buffer (e.g. recycled from
    /// [`crate::VideoFrameSlot::take_reusable_buffer`]), eliminating intermediate full-frame
    /// CPU copies. Returns `(buffer, aligned_offset, stride, pts)`.
    pub fn render_software_rgba_with_buffer(
        &mut self,
        width: u32,
        height: u32,
        take_buf: impl FnOnce(usize) -> Vec<u8>,
    ) -> Option<(Vec<u8>, usize, usize, f64)> {
        if self.dead || self.opengl || width == 0 || height == 0 {
            return None;
        }
        self.drain();
        if self.dead {
            return None;
        }
        let api = self.api()?;
        if !self.frame_ready(api) {
            return None;
        }
        let stride = align_up((width as usize).checked_mul(4)?);
        let needed = stride.checked_mul(height as usize)?;
        let required = needed.checked_add(BUFFER_ALIGN)?;
        let mut out = take_buf(required);
        if out.len() < required {
            out.resize(required, 0);
        }
        let addr = out.as_ptr() as usize;
        let rem = addr % BUFFER_ALIGN;
        let offset = if rem == 0 { 0 } else { BUFFER_ALIGN - rem };

        let mut block = c_int::from(self.options.render_pacing);
        let mut fmt = self.sw_format;
        loop {
            let ptr = unsafe { out.as_mut_ptr().add(offset).cast::<c_void>() };
            let mut size = [width as c_int, height as c_int];
            let mut stride_val = stride;
            let mut params = [
                MpvRenderParam::of(render_param::SW_SIZE, &mut size),
                MpvRenderParam::of_str(render_param::SW_FORMAT, fmt),
                MpvRenderParam::of(render_param::SW_STRIDE, &mut stride_val),
                MpvRenderParam {
                    kind: render_param::SW_POINTER,
                    data: ptr,
                },
                MpvRenderParam::of(render_param::BLOCK_FOR_TARGET_TIME, &mut block),
                MpvRenderParam::terminator(),
            ];
            let code = unsafe { (api.render_context_render)(self.render, params.as_mut_ptr()) };
            if code == 0 {
                break;
            }
            if fmt == ffi::SW_FORMAT_RGBA {
                fmt = ffi::SW_FORMAT_RGB0;
                self.sw_format = ffi::SW_FORMAT_RGB0;
                self.fix_alpha = true;
                continue;
            }
            return None;
        }
        self.rendered_frame = true;
        if self.fix_alpha {
            fix_alpha(&mut out, offset, stride, width, height);
        }
        let pts = self.time_pos().unwrap_or(0.0);
        Some((out, offset, stride, pts))
    }

    /// Renders directly into the currently bound OpenGL/ANGLE FBO without CPU readback.
    ///
    /// # Safety
    /// The ANGLE/GL context bound at session creation must be current on the calling thread,
    /// and `fbo` must be a complete color-renderable framebuffer matching `(width, height)`.
    pub unsafe fn render_opengl_frame(
        &mut self,
        fbo: i32,
        width: u32,
        height: u32,
    ) -> Result<Option<f64>, MediaError> {
        if self.dead {
            return Err(MediaError::CommandFailed("mpv session closed".into()));
        }
        if !self.opengl
            || width == 0
            || height == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
        {
            return Err(MediaError::CommandFailed(
                "invalid OpenGL render target".into(),
            ));
        }
        self.drain();
        if self.dead {
            return Err(MediaError::CommandFailed("mpv session closed".into()));
        }
        let api = self
            .api()
            .ok_or_else(|| MediaError::CommandFailed("libmpv unavailable".into()))?;
        if !self.frame_ready(api) {
            return Ok(None);
        }
        let mut target = MpvOpenGlFbo {
            fbo,
            width: width as i32,
            height: height as i32,
            internal_format: 0,
        };
        let mut flip = 0i32;
        let mut pacing = c_int::from(self.options.render_pacing);
        let mut params = [
            MpvRenderParam::of(render_param::OPENGL_FBO, &mut target),
            MpvRenderParam::of(render_param::FLIP_Y, &mut flip),
            MpvRenderParam::of(render_param::BLOCK_FOR_TARGET_TIME, &mut pacing),
            MpvRenderParam::terminator(),
        ];
        let code = unsafe { (api.render_context_render)(self.render, params.as_mut_ptr()) };
        if code != 0 {
            return Err(MediaError::CommandFailed(format!(
                "mpv_render_context_render(opengl) failed: {} ({code})",
                ffi::error_message(code)
            )));
        }
        self.rendered_frame = true;
        Ok(self.time_pos())
    }

    fn frame_ready(&self, api: &ffi::MpvApi) -> bool {
        let update_flags = unsafe { (api.render_context_update)(self.render) };
        if update_flags & 1 != 0 {
            return true;
        }
        let mut info = MpvRenderFrameInfo::default();
        let code = unsafe {
            (api.render_context_get_info)(
                self.render,
                MpvRenderParam::of(render_param::NEXT_FRAME_INFO, &mut info),
            )
        };
        if code < 0 {
            return self.rendered_frame;
        }
        if self.rendered_frame {
            return true;
        }
        if info.flags & 2 != 0 {
            let mut skip = 1i32;
            let mut pacing = 0i32;
            let mut params = [
                MpvRenderParam::of(render_param::SKIP_RENDERING, &mut skip),
                MpvRenderParam::of(render_param::BLOCK_FOR_TARGET_TIME, &mut pacing),
                MpvRenderParam::terminator(),
            ];
            unsafe {
                (api.render_context_render)(self.render, params.as_mut_ptr());
            }
            return false;
        }
        info.flags & 1 != 0
    }

    fn drain(&mut self) {
        if self.dead {
            return;
        }
        let Some(api) = self.api() else {
            return;
        };
        loop {
            let event = unsafe { (api.wait_event)(self.mpv, 0.0) };
            if event.is_null() {
                break;
            }
            let event = unsafe { &*event };
            match event.event_id {
                event_id::NONE => break,
                event_id::FILE_LOADED => self.pending.push_back(MpvSessionEvent::FileLoaded),
                event_id::PLAYBACK_RESTART => {
                    self.pending.push_back(MpvSessionEvent::PlaybackRestart);
                }
                event_id::END_FILE => {
                    self.rendered_frame = false;
                    let (reason, error) = if event.data.is_null() {
                        (end_file_reason::ERROR, event.error)
                    } else {
                        let ef = unsafe { &*(event.data.cast::<MpvEventEndFile>()) };
                        (ef.reason, ef.error)
                    };
                    let mapped = match reason {
                        end_file_reason::EOF => MpvSessionEvent::Ended,
                        end_file_reason::STOP | end_file_reason::QUIT => MpvSessionEvent::Stopped,
                        _ => MpvSessionEvent::Error(ffi::error_message(error)),
                    };
                    self.pending.push_back(mapped);
                }
                event_id::SHUTDOWN => {
                    self.dead = true;
                    self.pending.push_back(MpvSessionEvent::Shutdown);
                }
                event_id::QUEUE_OVERFLOW => {
                    self.pending.push_back(MpvSessionEvent::Error(
                        "mpv event queue overflow".to_string(),
                    ));
                }
                _ => {}
            }
            if self.dead {
                break;
            }
        }
    }

    fn api(&self) -> Option<&'static ffi::MpvApi> {
        ffi::libmpv().ok()
    }

    fn command(&mut self, args: &[&str]) -> Result<(), MediaError> {
        if self.dead {
            return Err(MediaError::CommandFailed("mpv session closed".into()));
        }
        let api = self
            .api()
            .ok_or_else(|| MediaError::CommandFailed("libmpv unavailable".into()))?;
        let mut owned = Vec::with_capacity(args.len());
        let mut ptrs: Vec<*const c_char> = Vec::with_capacity(args.len() + 1);
        for arg in args {
            let cstr = CString::new(*arg)
                .map_err(|_| MediaError::CommandFailed("command argument contains NUL".into()))?;
            ptrs.push(cstr.as_ptr());
            owned.push(cstr);
        }
        ptrs.push(std::ptr::null());
        let code = unsafe { (api.command)(self.mpv, ptrs.as_ptr()) };
        if code == 0 {
            Ok(())
        } else {
            Err(MediaError::CommandFailed(format!(
                "mpv_command({}) failed: {} ({code})",
                args.first().copied().unwrap_or_default(),
                ffi::error_message(code)
            )))
        }
    }

    fn set_flag(&mut self, name: &str, value: bool) -> Result<(), MediaError> {
        if self.dead {
            return Err(MediaError::CommandFailed("mpv session closed".into()));
        }
        let api = self
            .api()
            .ok_or_else(|| MediaError::CommandFailed("libmpv unavailable".into()))?;
        let cname = CString::new(name)
            .map_err(|_| MediaError::CommandFailed("property name contains NUL".into()))?;
        let mut flag = c_int::from(value);
        let code = unsafe {
            (api.set_property)(
                self.mpv,
                cname.as_ptr(),
                format::FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(MediaError::CommandFailed(format!(
                "set_property({name}) failed: {} ({code})",
                ffi::error_message(code)
            )))
        }
    }

    fn set_double(&mut self, name: &str, value: f64) -> Result<(), MediaError> {
        if self.dead {
            return Err(MediaError::CommandFailed("mpv session closed".into()));
        }
        let api = self
            .api()
            .ok_or_else(|| MediaError::CommandFailed("libmpv unavailable".into()))?;
        let cname = CString::new(name)
            .map_err(|_| MediaError::CommandFailed("property name contains NUL".into()))?;
        let mut num = value;
        let code = unsafe {
            (api.set_property)(
                self.mpv,
                cname.as_ptr(),
                format::DOUBLE,
                (&mut num as *mut f64).cast::<c_void>(),
            )
        };
        if code == 0 {
            Ok(())
        } else {
            Err(MediaError::CommandFailed(format!(
                "set_property({name}) failed: {} ({code})",
                ffi::error_message(code)
            )))
        }
    }

    fn get_double(&self, name: &str) -> Option<f64> {
        if self.dead {
            return None;
        }
        let api = self.api()?;
        let cname = CString::new(name).ok()?;
        let mut num = 0.0_f64;
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                cname.as_ptr(),
                format::DOUBLE,
                (&mut num as *mut f64).cast::<c_void>(),
            )
        };
        (code == 0).then_some(num)
    }

    fn get_int64(&self, name: &str) -> Option<i64> {
        if self.dead {
            return None;
        }
        let api = self.api()?;
        let cname = CString::new(name).ok()?;
        let mut num = 0_i64;
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                cname.as_ptr(),
                format::INT64,
                (&mut num as *mut i64).cast::<c_void>(),
            )
        };
        (code == 0).then_some(num)
    }

    fn get_flag(&self, name: &str) -> Option<bool> {
        if self.dead {
            return None;
        }
        let api = self.api()?;
        let cname = CString::new(name).ok()?;
        let mut flag = 0_i32;
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                cname.as_ptr(),
                format::FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        (code == 0).then_some(flag != 0)
    }

    fn get_string(&self, name: &str) -> Option<String> {
        if self.dead {
            return None;
        }
        let api = self.api()?;
        let cname = CString::new(name).ok()?;
        let mut owned = OwnedMpvNode::new(api);
        let code = unsafe {
            (api.get_property)(
                self.mpv,
                cname.as_ptr(),
                format::NODE,
                (&mut owned.node as *mut MpvNode).cast::<c_void>(),
            )
        };
        if code != 0 || owned.node.format != format::STRING {
            return None;
        }
        let ptr = unsafe { owned.node.u.string };
        if ptr.is_null() {
            return None;
        }
        Some(
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned(),
        )
    }
}

impl Drop for MpvSession {
    fn drop(&mut self) {
        if let Some(api) = self.api() {
            unsafe {
                if !self.render.is_null() {
                    (api.render_context_free)(self.render);
                    self.render = std::ptr::null_mut();
                }
                if !self.mpv.is_null() {
                    (api.terminate_destroy)(self.mpv);
                    self.mpv = std::ptr::null_mut();
                }
            }
        }
    }
}

struct OwnedMpvNode {
    api: &'static ffi::MpvApi,
    node: MpvNode,
}

impl OwnedMpvNode {
    fn new(api: &'static ffi::MpvApi) -> Self {
        Self {
            api,
            node: MpvNode::none(),
        }
    }
}

impl Drop for OwnedMpvNode {
    fn drop(&mut self) {
        unsafe {
            (self.api.free_node_contents)(&mut self.node);
        }
    }
}

fn parse_track_list_node(node: &MpvNode) -> Vec<MediaTrack> {
    if node.format != format::NODE_ARRAY {
        return Vec::new();
    }
    let Some(list) = (unsafe { node.u.list.as_ref() }) else {
        return Vec::new();
    };
    if list.values.is_null() || list.num <= 0 {
        return Vec::new();
    }
    let mut tracks = Vec::with_capacity(list.num as usize);
    for idx in 0..list.num as usize {
        let item = unsafe { &*list.values.add(idx) };
        if item.format != format::NODE_MAP {
            continue;
        }
        let Some(kind_str) = node_map_string(item, "type") else {
            continue;
        };
        let kind = match kind_str.as_str() {
            "video" => TrackKind::Video,
            "audio" => TrackKind::Audio,
            "sub" => TrackKind::Subtitle,
            _ => continue,
        };
        let Some(id) = node_map_int(item, "id") else {
            continue;
        };
        tracks.push(MediaTrack {
            id,
            kind,
            title: node_map_string(item, "title"),
            lang: node_map_string(item, "lang"),
            codec: node_map_string(item, "codec"),
            selected: node_map_flag(item, "selected").unwrap_or(false),
            external: node_map_flag(item, "external").unwrap_or(false),
        });
    }
    tracks
}

fn parse_chapter_list_node(node: &MpvNode, total_duration: Option<f64>) -> Vec<MediaChapter> {
    if node.format != format::NODE_ARRAY {
        return Vec::new();
    }
    let Some(list) = (unsafe { node.u.list.as_ref() }) else {
        return Vec::new();
    };
    if list.values.is_null() || list.num <= 0 {
        return Vec::new();
    }
    let mut chapters = Vec::with_capacity(list.num as usize);
    for idx in 0..list.num as usize {
        let item = unsafe { &*list.values.add(idx) };
        if item.format != format::NODE_MAP {
            continue;
        }
        let Some(start) = node_map_double(item, "time") else {
            continue;
        };
        if !start.is_finite() || start < 0.0 {
            continue;
        }
        let title = node_map_string(item, "title").unwrap_or_default();
        chapters.push(MediaChapter {
            title,
            start_secs: start,
            end_secs: None,
        });
    }
    for i in 0..chapters.len() {
        let end = if i + 1 < chapters.len() {
            Some(chapters[i + 1].start_secs)
        } else {
            total_duration.filter(|d| d.is_finite() && *d > chapters[i].start_secs)
        };
        chapters[i].end_secs = end;
    }
    chapters
}

fn node_map_field<'a>(node: &'a MpvNode, key: &str) -> Option<&'a MpvNode> {
    if node.format != format::NODE_MAP {
        return None;
    }
    let list = unsafe { node.u.list.as_ref() }?;
    if list.keys.is_null() || list.values.is_null() || list.num <= 0 {
        return None;
    }
    for i in 0..list.num as usize {
        let kptr = unsafe { *list.keys.add(i) };
        if kptr.is_null() {
            continue;
        }
        if unsafe { CStr::from_ptr(kptr) }.to_bytes() == key.as_bytes() {
            return Some(unsafe { &*list.values.add(i) });
        }
    }
    None
}

fn node_map_string(node: &MpvNode, key: &str) -> Option<String> {
    let field = node_map_field(node, key)?;
    if field.format != format::STRING {
        return None;
    }
    let ptr = unsafe { field.u.string };
    if ptr.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn node_map_int(node: &MpvNode, key: &str) -> Option<i64> {
    let field = node_map_field(node, key)?;
    match field.format {
        format::INT64 => Some(unsafe { field.u.int64 }),
        format::DOUBLE => Some(unsafe { field.u.double } as i64),
        _ => None,
    }
}

fn node_map_double(node: &MpvNode, key: &str) -> Option<f64> {
    let field = node_map_field(node, key)?;
    match field.format {
        format::DOUBLE => Some(unsafe { field.u.double }),
        format::INT64 => Some(unsafe { field.u.int64 } as f64),
        _ => None,
    }
}

fn node_map_flag(node: &MpvNode, key: &str) -> Option<bool> {
    let field = node_map_field(node, key)?;
    match field.format {
        format::FLAG => Some(unsafe { field.u.flag } != 0),
        format::INT64 => Some(unsafe { field.u.int64 } != 0),
        _ => None,
    }
}

const fn align_up(bytes: usize) -> usize {
    let rem = bytes % BUFFER_ALIGN;
    if rem == 0 {
        bytes
    } else {
        bytes + (BUFFER_ALIGN - rem)
    }
}

fn fix_alpha(buf: &mut [u8], offset: usize, stride: usize, width: u32, height: u32) {
    let row_bytes = width as usize * 4;
    for y in 0..height as usize {
        let row_start = offset + y * stride;
        let row = &mut buf[row_start..row_start + row_bytes];
        for px in row.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
    }
}

fn set_mpv_property_string(
    api: &'static ffi::MpvApi,
    mpv: *mut c_void,
    name: &str,
    value: &str,
) -> Result<(), String> {
    let cname = CString::new(name).map_err(|_| format!("property name contains NUL: {name}"))?;
    let cval = CString::new(value).map_err(|_| format!("property value contains NUL: {value}"))?;
    let mut ptr: *const c_char = cval.as_ptr();
    let code = unsafe {
        (api.set_property)(
            mpv,
            cname.as_ptr(),
            format::STRING,
            (&mut ptr as *mut *const c_char).cast::<c_void>(),
        )
    };
    if code == 0 {
        Ok(())
    } else {
        Err(format!("{} ({code})", ffi::error_message(code)))
    }
}

fn append_fallback(slot: &mut Option<String>, message: impl Into<String>) {
    let msg = message.into();
    match slot {
        Some(existing) if !existing.is_empty() => {
            existing.push_str("; ");
            existing.push_str(&msg);
        }
        _ => *slot = Some(msg),
    }
}

/// Applies an [`MpvEnhancementPlan`] through `setter` (either `mpv_set_option_string` at init
/// or `mpv_set_property` at runtime), degrading gracefully if `libmpv` rejects any filter or
/// color-management property.
pub(crate) fn apply_plan_with_setter<F>(
    plan: &MpvEnhancementPlan,
    opengl: bool,
    mut setter: F,
) -> EnhancementStatus
where
    F: FnMut(&str, &str) -> Result<(), String>,
{
    let mut status = plan.status.clone();

    // 1. Hardware decoder selection (fall back to auto / auto-copy if d3d11va is rejected).
    if setter("hwdec", plan.hwdec).is_err() {
        let fallback_hwdec = if opengl { "auto" } else { "auto-copy" };
        if fallback_hwdec != plan.hwdec {
            let _ = setter("hwdec", fallback_hwdec);
        }
    }

    // 2. Apply video filter chain (`d3d11vpp` for NVIDIA RTX VSR, or empty string to clear).
    if !plan.vf.is_empty() {
        if let Err(err) = setter("vf", &plan.vf) {
            let _ = setter("vf", "");
            let fallback_hwdec = if opengl { "auto" } else { "auto-copy" };
            let _ = setter("hwdec", fallback_hwdec);
            status.active_super_resolution = SuperResolutionMode::QualityScaler;
            status.active_filter_summary =
                "QualityScaler (ewa_lanczossharp, VSR runtime fallback)".to_string();
            append_fallback(
                &mut status.fallback_reason,
                format!("libmpv rejected {} ({err}); using QualityScaler", plan.vf),
            );
        }
    } else {
        let _ = setter("vf", "");
    }

    // 3. Apply scaler and HDR / color-management options with graceful property fallbacks.
    let mut hdr_passthrough_failed: Option<String> = None;
    for (name, value) in &plan.options {
        if let Err(err) = setter(name, value) {
            match (*name, value.as_str()) {
                ("tone-mapping", "bt.2446a") => {
                    if setter("tone-mapping", "spline").is_ok()
                        && status.active_hdr_mode == HdrMode::SdrToneMap
                    {
                        status.active_hdr_summary =
                            status.active_hdr_summary.replace("bt.2446a", "spline");
                    }
                }
                ("target-colorspace-hint", "yes")
                | ("target-trc", "pq")
                | ("target-prim", "bt.2020")
                    if status.active_hdr_mode == HdrMode::Passthrough
                        && hdr_passthrough_failed.is_none() =>
                {
                    hdr_passthrough_failed = Some(format!("{name}={value}: {err}"));
                }
                ("glsl-shaders", val) if !val.is_empty() => {
                    let _ = setter("glsl-shaders", "");
                    status.active_super_resolution = SuperResolutionMode::QualityScaler;
                    status.active_filter_summary =
                        "QualityScaler (Anime4K GLSL runtime fallback)".to_string();
                    append_fallback(
                        &mut status.fallback_reason,
                        format!("libmpv rejected glsl-shaders ({err}); using QualityScaler"),
                    );
                }
                _ => {
                    // Non-fatal optional scaler/color hint rejected by this libmpv build.
                }
            }
        }
    }

    if let Some(reason) = hdr_passthrough_failed {
        let mut sdr_opts = Vec::new();
        push_sdr_tonemap_options(&mut sdr_opts);
        for (name, value) in &sdr_opts {
            if setter(name, value).is_err() && *name == "tone-mapping" {
                let _ = setter("tone-mapping", "spline");
            }
        }
        status.active_hdr_mode = HdrMode::SdrToneMap;
        status.active_hdr_summary = "SDR Tone-Map (bt.2446a, HDR runtime fallback)".to_string();
        append_fallback(
            &mut status.fallback_reason,
            format!("libmpv rejected HDR passthrough ({reason}); using SDR tone mapping"),
        );
    }

    status
}
