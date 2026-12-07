//! Collision-free danmaku lane/track allocator producing normalized screen coordinates
//! ready for NanaUI overlay rendering.

use anineko_core::{DanmakuComment, DanmakuMode};

use crate::filter::DanmakuFilter;
use crate::parser::sort_comments_by_time;

/// Layout and visual density parameters for [`DanmakuLayoutEngine`].
#[derive(Debug, Clone, PartialEq)]
pub struct DanmakuLayoutConfig {
    /// Seconds required for a scrolling comment's leading edge to traverse the full viewport width (`1.0`).
    /// All scrolling comments share this uniform normalized velocity `1.0 / scroll_duration_secs`,
    /// guaranteeing a trailing comment can never overtake a leading comment in the same lane.
    pub scroll_duration_secs: f64,
    /// Display duration in seconds for stationary `Top` and `Bottom` comments.
    pub fixed_duration_secs: f64,
    /// Render opacity in `0.0..=1.0`.
    pub opacity: f32,
    /// Density factor in `0.05..=1.0` controlling active vertical lane count.
    pub density: f32,
    /// Maximum number of vertical lanes at `density = 1.0`.
    pub max_lanes: usize,
    /// Normalized vertical height of a single lane (`0.0..=1.0`).
    pub lane_height_norm: f32,
    /// Top margin offset in normalized coordinates (`0.0..=1.0`).
    pub top_margin_norm: f32,
    /// Minimum normalized horizontal gap between adjacent comments on the same scroll lane.
    pub horizontal_gap_norm: f32,
    /// Reference viewport width in logical pixels used to estimate normalized text width.
    pub reference_viewport_width_px: f32,
}

impl Default for DanmakuLayoutConfig {
    fn default() -> Self {
        Self {
            scroll_duration_secs: 8.0,
            fixed_duration_secs: 4.5,
            opacity: 0.85,
            density: 0.75,
            max_lanes: 12,
            lane_height_norm: 0.058,
            top_margin_norm: 0.025,
            horizontal_gap_norm: 0.035,
            reference_viewport_width_px: 1280.0,
        }
    }
}

impl DanmakuLayoutConfig {
    #[must_use]
    pub fn effective_lanes(&self) -> usize {
        let max_lanes = self.max_lanes.max(1);
        let density = self.density.clamp(0.05, 1.0);
        ((max_lanes as f32 * density).round() as usize).clamp(1, max_lanes)
    }

    #[must_use]
    pub fn scroll_speed_norm_per_sec(&self) -> f64 {
        1.0 / self.scroll_duration_secs.max(0.5)
    }

    #[must_use]
    pub fn clamped_opacity(&self) -> f32 {
        self.opacity.clamp(0.0, 1.0)
    }
}

/// Positioned danmaku item emitted by [`DanmakuLayoutEngine::layout_at`] for UI rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionedDanmaku {
    pub id: String,
    pub text: String,
    /// Left edge in normalized viewport coordinates (`1.0` = right edge, `< 0.0` = partially exited left).
    pub x_norm: f32,
    /// Top edge in normalized viewport coordinates (`0.0` = top, `1.0` = bottom).
    pub y_norm: f32,
    /// Estimated normalized text width.
    pub width_norm: f32,
    /// Assigned collision-free lane index.
    pub lane: usize,
    /// Packed `[R, G, B, A]` color with alpha scaled by `opacity`.
    pub color_rgba: [u8; 4],
    pub font_size: u16,
    pub mode: DanmakuMode,
    pub opacity: f32,
    /// `true` for user-sent comments injected via [`DanmakuLayoutEngine::push_live_comment`].
    pub is_live: bool,
}

#[derive(Debug, Clone)]
struct ScrollLaneTail {
    enter_secs: f64,
    width_norm: f64,
}

#[derive(Debug, Clone)]
struct ActiveComment {
    comment: DanmakuComment,
    enter_secs: f64,
    width_norm: f64,
    lane: usize,
    is_live: bool,
}

/// Collision-free danmaku layout engine supporting seeking, live comment injection,
/// filtering, and runtime opacity/density controls.
#[derive(Debug, Clone)]
pub struct DanmakuLayoutEngine {
    config: DanmakuLayoutConfig,
    filter: DanmakuFilter,
    comments: Vec<DanmakuComment>,
    next_index: usize,
    active: Vec<ActiveComment>,
    scroll_lanes: Vec<Option<ScrollLaneTail>>,
    top_lanes: Vec<Option<f64>>,
    bottom_lanes: Vec<Option<f64>>,
    last_time_secs: Option<f64>,
    live_seq: u64,
}

impl Default for DanmakuLayoutEngine {
    fn default() -> Self {
        Self::new(DanmakuLayoutConfig::default())
    }
}

impl DanmakuLayoutEngine {
    #[must_use]
    pub fn new(config: DanmakuLayoutConfig) -> Self {
        let lanes = config.effective_lanes();
        Self {
            config,
            filter: DanmakuFilter::new(),
            comments: Vec::new(),
            next_index: 0,
            active: Vec::new(),
            scroll_lanes: vec![None; lanes],
            top_lanes: vec![None; lanes],
            bottom_lanes: vec![None; lanes],
            last_time_secs: None,
            live_seq: 0,
        }
    }

    #[must_use]
    pub fn config(&self) -> &DanmakuLayoutConfig {
        &self.config
    }

    #[must_use]
    pub fn filter(&self) -> &DanmakuFilter {
        &self.filter
    }

    pub fn filter_mut(&mut self) -> &mut DanmakuFilter {
        &mut self.filter
    }

    pub fn set_filter(&mut self, filter: DanmakuFilter) {
        self.filter = filter;
        // Re-prune currently active items against the updated filter immediately.
        self.active
            .retain(|item| item.is_live || !self.filter.is_blocked(&item.comment));
    }

    pub fn set_opacity(&mut self, opacity: f32) {
        self.config.opacity = opacity.clamp(0.0, 1.0);
    }

    pub fn set_density(&mut self, density: f32) {
        self.config.density = density.clamp(0.05, 1.0);
        self.sync_lane_capacity();
    }

    pub fn set_config(&mut self, config: DanmakuLayoutConfig) {
        self.config = config;
        self.sync_lane_capacity();
    }

    /// Total number of comments loaded in the pool (including live comments).
    #[must_use]
    pub fn comment_count(&self) -> usize {
        self.comments.len()
    }

    /// Replaces the entire comment pool, sorts by timestamp, and resets lane state.
    pub fn load_comments(&mut self, mut comments: Vec<DanmakuComment>) {
        sort_comments_by_time(&mut comments);
        self.comments = comments;
        self.next_index = 0;
        self.last_time_secs = None;
        self.clear_active_lanes();
    }

    /// Resets active comments and lane occupancy for a playback seek to `target_secs`.
    ///
    /// Comments before `target_secs` are cleared so stale pre-seek comments do not linger;
    /// comments with `time_secs >= target_secs` will enter cleanly as playback resumes.
    pub fn seek(&mut self, target_secs: f64) {
        let t = sanitize_time(target_secs);
        self.clear_active_lanes();
        self.next_index = self.comments.partition_point(|c| c.time_secs < t);
        self.last_time_secs = Some(t);
    }

    /// Injects a user-sent live comment at `current_time_secs`, immediately activating it on a
    /// collision-free lane and persisting it into the timeline pool.
    pub fn push_live_comment(
        &mut self,
        text: impl Into<String>,
        mode: DanmakuMode,
        color_rgb: u32,
        current_time_secs: f64,
    ) -> Option<DanmakuComment> {
        let text = text.into();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let t = sanitize_time(current_time_secs);
        self.live_seq += 1;
        let comment = DanmakuComment {
            id: format!("live-{}", self.live_seq),
            time_secs: t,
            mode,
            color_rgb: color_rgb & 0x00FF_FFFF,
            font_size: 25,
            text: trimmed.to_string(),
            sender_hash: Some("local-user".to_string()),
            source: "Local".to_string(),
        };

        // Insert into sorted pool so seeking back later replays the user's comment too.
        let insert_pos = self.comments.partition_point(|c| c.time_secs <= t);
        self.comments.insert(insert_pos, comment.clone());
        if insert_pos <= self.next_index {
            self.next_index += 1;
        }

        // Activate immediately (even if density is tight, fall back to lane 0 if completely full).
        self.sync_lane_capacity();
        let width_norm = self.estimate_width_norm(&comment);
        let lane = self.allocate_lane(comment.mode, t, width_norm).unwrap_or(0);
        self.occupy_lane(comment.mode, lane, t, width_norm);
        self.active.push(ActiveComment {
            comment: comment.clone(),
            enter_secs: t,
            width_norm,
            lane,
            is_live: true,
        });
        if self.last_time_secs.is_none() {
            self.last_time_secs = Some(t);
        }

        Some(comment)
    }

    /// Computes all visible, collision-free positioned comments at playback timestamp `t_secs`.
    ///
    /// Automatically detects backward seeks or large forward jumps and re-anchors the lane
    /// state cleanly without bursting expired comments.
    pub fn layout_at(&mut self, t_secs: f64) -> Vec<PositionedDanmaku> {
        let t = sanitize_time(t_secs);
        self.sync_lane_capacity();

        let max_window = self.max_comment_lifetime_secs();
        if let Some(prev) = self.last_time_secs {
            if t + 1e-6 < prev || (t - prev) > max_window {
                // Automatic seek / jump recovery: reset lanes and backfill only the live window.
                self.clear_active_lanes();
                let window_start = (t - max_window).max(0.0);
                self.next_index = self
                    .comments
                    .partition_point(|c| c.time_secs < window_start);
            }
        } else {
            // First query after `load_comments`: skip comments already expired before `t`.
            let window_start = (t - max_window).max(0.0);
            self.next_index = self
                .comments
                .partition_point(|c| c.time_secs < window_start);
        }
        self.last_time_secs = Some(t);

        // Activate due comments chronologically up to `t`.
        while self.next_index < self.comments.len() {
            let comment = self.comments[self.next_index].clone();
            if comment.time_secs > t {
                break;
            }
            self.next_index += 1;
            if self.filter.is_blocked(&comment) {
                continue;
            }
            let width_norm = self.estimate_width_norm(&comment);
            if self.is_expired(&comment, comment.time_secs, width_norm, t) {
                continue;
            }
            if let Some(lane) = self.allocate_lane(comment.mode, comment.time_secs, width_norm) {
                self.occupy_lane(comment.mode, lane, comment.time_secs, width_norm);
                self.active.push(ActiveComment {
                    enter_secs: comment.time_secs,
                    comment,
                    width_norm,
                    lane,
                    is_live: false,
                });
            }
        }

        // Retire expired / off-screen comments and out-of-range lanes.
        let lane_limit = self.config.effective_lanes();
        let speed = self.config.scroll_speed_norm_per_sec();
        let fixed_dur = self.config.fixed_duration_secs.max(0.5);
        self.active.retain(|item| {
            if item.lane >= lane_limit {
                return false;
            }
            if !item.is_live && self.filter.is_blocked(&item.comment) {
                return false;
            }
            let elapsed = t - item.enter_secs;
            if elapsed < -1e-6 {
                return false;
            }
            match item.comment.mode {
                DanmakuMode::Scroll => {
                    let x = 1.0 - elapsed * speed;
                    x + item.width_norm > 0.0
                }
                DanmakuMode::Top | DanmakuMode::Bottom => elapsed < fixed_dur,
            }
        });

        let opacity = self.config.clamped_opacity();
        let alpha = (opacity * 255.0).round().clamp(0.0, 255.0) as u8;
        let lane_h = self.config.lane_height_norm.clamp(0.02, 0.25);
        let top_margin = self.config.top_margin_norm.clamp(0.0, 0.25);

        self.active
            .iter()
            .map(|item| {
                let elapsed = (t - item.enter_secs).max(0.0);
                let (x_norm, y_norm) = match item.comment.mode {
                    DanmakuMode::Scroll => {
                        let x = (1.0 - elapsed * speed) as f32;
                        let y = top_margin + item.lane as f32 * lane_h;
                        (x, y)
                    }
                    DanmakuMode::Top => {
                        let x = ((1.0 - item.width_norm) * 0.5).max(0.0) as f32;
                        let y = top_margin + item.lane as f32 * lane_h;
                        (x, y)
                    }
                    DanmakuMode::Bottom => {
                        let x = ((1.0 - item.width_norm) * 0.5).max(0.0) as f32;
                        let y = (1.0 - top_margin - (item.lane + 1) as f32 * lane_h).max(0.0);
                        (x, y)
                    }
                };
                let rgb = item.comment.color_rgb;
                let color_rgba = [
                    ((rgb >> 16) & 0xFF) as u8,
                    ((rgb >> 8) & 0xFF) as u8,
                    (rgb & 0xFF) as u8,
                    alpha,
                ];
                PositionedDanmaku {
                    id: item.comment.id.clone(),
                    text: item.comment.text.clone(),
                    x_norm,
                    y_norm,
                    width_norm: item.width_norm as f32,
                    lane: item.lane,
                    color_rgba,
                    font_size: item.comment.font_size,
                    mode: item.comment.mode,
                    opacity,
                    is_live: item.is_live,
                }
            })
            .collect()
    }

    fn max_comment_lifetime_secs(&self) -> f64 {
        // Conservative upper bound for a long scrolling comment (width up to 1.0 viewport).
        let max_scroll = self.config.scroll_duration_secs.max(0.5) * 2.0;
        max_scroll.max(self.config.fixed_duration_secs.max(0.5))
    }

    fn is_expired(
        &self,
        comment: &DanmakuComment,
        enter_secs: f64,
        width_norm: f64,
        t: f64,
    ) -> bool {
        let elapsed = t - enter_secs;
        if elapsed < 0.0 {
            return true;
        }
        match comment.mode {
            DanmakuMode::Scroll => {
                let x = 1.0 - elapsed * self.config.scroll_speed_norm_per_sec();
                x + width_norm <= 0.0
            }
            DanmakuMode::Top | DanmakuMode::Bottom => {
                elapsed >= self.config.fixed_duration_secs.max(0.5)
            }
        }
    }

    fn allocate_lane(&self, mode: DanmakuMode, enter_secs: f64, _width_norm: f64) -> Option<usize> {
        match mode {
            DanmakuMode::Scroll => {
                let speed = self.config.scroll_speed_norm_per_sec();
                let gap = f64::from(self.config.horizontal_gap_norm.max(0.0));
                for (idx, tail) in self.scroll_lanes.iter().enumerate() {
                    let free = tail.as_ref().is_none_or(|prev| {
                        let dt = enter_secs - prev.enter_secs;
                        dt >= 0.0 && (dt * speed) >= (prev.width_norm + gap)
                    });
                    if free {
                        return Some(idx);
                    }
                }
                None
            }
            DanmakuMode::Top => self
                .top_lanes
                .iter()
                .position(|expire| expire.is_none_or(|end| end <= enter_secs)),
            DanmakuMode::Bottom => self
                .bottom_lanes
                .iter()
                .position(|expire| expire.is_none_or(|end| end <= enter_secs)),
        }
    }

    fn occupy_lane(&mut self, mode: DanmakuMode, lane: usize, enter_secs: f64, width_norm: f64) {
        let fixed_expire = enter_secs + self.config.fixed_duration_secs.max(0.5);
        match mode {
            DanmakuMode::Scroll => {
                if let Some(slot) = self.scroll_lanes.get_mut(lane) {
                    *slot = Some(ScrollLaneTail {
                        enter_secs,
                        width_norm,
                    });
                }
            }
            DanmakuMode::Top => {
                if let Some(slot) = self.top_lanes.get_mut(lane) {
                    *slot = Some(fixed_expire);
                }
            }
            DanmakuMode::Bottom => {
                if let Some(slot) = self.bottom_lanes.get_mut(lane) {
                    *slot = Some(fixed_expire);
                }
            }
        }
    }

    fn estimate_width_norm(&self, comment: &DanmakuComment) -> f64 {
        let vp_w = f64::from(self.config.reference_viewport_width_px.max(320.0));
        let font_px = f64::from(comment.font_size.clamp(12, 64));
        let width_px: f64 = comment
            .text
            .chars()
            .map(|ch| {
                if ch.is_ascii() {
                    font_px * 0.56
                } else {
                    font_px
                }
            })
            .sum();
        (width_px / vp_w).clamp(0.03, 0.95)
    }

    fn sync_lane_capacity(&mut self) {
        let target = self.config.effective_lanes();
        resize_preserve(&mut self.scroll_lanes, target);
        resize_preserve(&mut self.top_lanes, target);
        resize_preserve(&mut self.bottom_lanes, target);
    }

    fn clear_active_lanes(&mut self) {
        self.active.clear();
        self.scroll_lanes.fill(None);
        self.top_lanes.fill(None);
        self.bottom_lanes.fill(None);
    }
}

fn sanitize_time(t: f64) -> f64 {
    if t.is_finite() && t > 0.0 { t } else { 0.0 }
}

fn resize_preserve<T: Default>(vec: &mut Vec<T>, len: usize) {
    if vec.len() >= len {
        vec.truncate(len);
    } else {
        vec.resize_with(len, T::default);
    }
}

/// Formats active [`PositionedDanmaku`] items as `libmpv` `osd-overlay` `ass-events` lines.
///
/// The coordinate system matches `res_x × res_y` (typically `1280 × 720` or `1920 × 1080`).
/// Each comment uses `\an7\pos(x,y)` and explicit BGR hex color + ASS alpha (`00` opaque, `FF` transparent),
/// leaving native video subtitle tracks (`sid`) completely untouched.
#[must_use]
pub fn format_positioned_danmaku_as_ass(
    items: &[PositionedDanmaku],
    res_x: u32,
    res_y: u32,
    font_size_base: u16,
) -> String {
    let w = f32::from(res_x.max(320) as u16);
    let h = f32::from(res_y.max(180) as u16);
    let scale = (h / 720.0).max(0.5);
    let default_fs = f32::from(font_size_base.clamp(14, 48));

    let mut out = String::with_capacity(items.len() * 96);
    for (idx, item) in items.iter().enumerate() {
        if item.text.trim().is_empty() {
            continue;
        }
        let x = (item.x_norm * w).round();
        let y = (item.y_norm * h).clamp(4.0, (h - 24.0).max(4.0)).round();
        let fs = (default_fs * scale * (f32::from(item.font_size.clamp(16, 40)) / 25.0))
            .round()
            .clamp(12.0, 96.0) as u32;
        let [r, g, b, a] = item.color_rgba;
        // ASS alpha is inverted: 00 = fully opaque, FF = fully transparent.
        let ass_alpha = 255u8.saturating_sub(a);
        let escaped = escape_ass_text(&item.text);
        if idx > 0 {
            out.push('\n');
        }
        use std::fmt::Write;
        let _ = write!(
            out,
            "{{\\an7\\pos({x:.0},{y:.0})\\fnNoto Sans SC\\fs{fs}\\b1\\1c&H{b:02X}{g:02X}{r:02X}&\\1a&H{ass_alpha:02X}&\\3c&H000000&\\3a&H{ass_alpha:02X}&\\bord1.8\\shad0.8}}{escaped}"
        );
    }
    out
}

fn escape_ass_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '{' => out.push('（'),
            '}' => out.push('）'),
            '\\' => out.push('＼'),
            '\r' | '\n' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}
