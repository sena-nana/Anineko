use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anineko_core::{
    BangumiSubject, DownloadBackendKind, DownloadFileEntry, DownloadTaskSnapshot, EpisodeInfo,
    EpisodeStatus, MediaSourceItem, special_episode_index,
};
use anineko_media::{MediaPlaybackHeaders, MediaTrack, TrackKind};

use crate::types::*;

pub(crate) fn parse_comma_list(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', '，']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub(crate) fn build_subject_index(subjects: &[BangumiSubject]) -> HashMap<SubjectId, usize> {
    let mut map = HashMap::with_capacity(subjects.len());
    for (idx, sub) in subjects.iter().enumerate() {
        map.insert(sub.id, idx);
    }
    map
}

pub(crate) fn headers_from_source(src: &MediaSourceItem) -> MediaPlaybackHeaders {
    MediaPlaybackHeaders {
        referer: src.referer.clone(),
        user_agent: src.user_agent.clone(),
        http_headers: src.http_headers.clone(),
        http_proxy: None,
    }
}

pub(crate) fn default_demo_tracks() -> Vec<MediaTrack> {
    vec![
        MediaTrack {
            id: 1,
            kind: TrackKind::Audio,
            title: Some("日语原声 (AAC 2.0)".into()),
            lang: Some("jpn".into()),
            codec: Some("aac".into()),
            selected: true,
            external: false,
        },
        MediaTrack {
            id: 1,
            kind: TrackKind::Subtitle,
            title: Some("简日双语 (ASS)".into()),
            lang: Some("chs".into()),
            codec: Some("ass".into()),
            selected: true,
            external: false,
        },
        MediaTrack {
            id: 2,
            kind: TrackKind::Subtitle,
            title: Some("繁日雙語 (ASS)".into()),
            lang: Some("cht".into()),
            codec: Some("ass".into()),
            selected: false,
            external: false,
        },
    ]
}

/// Formats seconds as `MM:SS` for resume playback toasts and history rows.
#[must_use]
pub fn format_mm_ss(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

pub(crate) fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(crate) fn is_curated_genre_tag(tag: &str) -> bool {
    matches!(
        tag.trim(),
        "奇幻"
            | "冒险"
            | "治愈"
            | "日常"
            | "校园"
            | "恋爱"
            | "搞笑"
            | "喜剧"
            | "科幻"
            | "悬疑"
            | "推理"
            | "音乐"
            | "战斗"
            | "剧情"
            | "催泪"
            | "青春"
            | "热血"
            | "历史"
            | "古风"
            | "美食"
            | "异世界"
            | "魔法"
            | "机战"
            | "运动"
            | "百合"
            | "职场"
            | "致郁"
            | "励志"
            | "温馨"
            | "旅行"
            | "动作"
            | "智斗"
            | "硬核"
    )
}

pub(crate) fn preferred_video_file_index(
    files: &[DownloadFileEntry],
    target_episode: Option<f32>,
) -> usize {
    const VIDEO_EXTS: &[&str] = &[
        ".mkv", ".mp4", ".webm", ".avi", ".mov", ".m4v", ".ts", ".flv",
    ];
    let video_files: Vec<&DownloadFileEntry> = files
        .iter()
        .filter(|f| {
            let lower = f.relative_path.to_ascii_lowercase();
            f.is_video || VIDEO_EXTS.iter().any(|ext| lower.ends_with(ext))
        })
        .collect();

    if let Some(target_ep) = target_episode {
        let mut best_match: Option<(u64, usize)> = None;
        for f in &video_files {
            let parsed = anineko_core::parse_anime_title(&f.relative_path);
            if parsed
                .episode
                .is_some_and(|ep| (ep - target_ep).abs() < 0.05)
                && best_match.is_none_or(|(sz, _)| f.size_bytes > sz)
            {
                best_match = Some((f.size_bytes, f.index));
            }
        }
        if let Some((_, idx)) = best_match {
            return idx;
        }
    }

    video_files
        .into_iter()
        .max_by_key(|f| f.size_bytes)
        .map_or(0, |f| f.index)
}

/// Resolves an existing local video file path for a download task (preferring hardlink target).
#[must_use]
pub fn resolve_task_local_video_path(task: &DownloadTaskSnapshot) -> Option<String> {
    if let Some(hl) = task.hardlink_target.as_deref()
        && Path::new(hl).is_file()
    {
        return Some(hl.to_owned());
    }
    let save_dir = Path::new(&task.save_dir);
    for file in task.files.iter().filter(|f| f.is_video) {
        let candidate = save_dir.join(&file.relative_path);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    for file in &task.files {
        let candidate = save_dir.join(&file.relative_path);
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }
    None
}

pub(crate) fn is_meaningful_genre_tag(tag: &str) -> bool {
    let t = tag.trim();
    if t.is_empty() || t.chars().count() > 12 {
        return false;
    }
    if t.starts_with("20") || t.starts_with("19") {
        return false;
    }
    // Skip pure ASCII studio / franchise / format tags unless curated.
    if t.is_ascii() {
        return false;
    }
    !matches!(
        t,
        "日本"
            | "日本动画"
            | "漫改"
            | "漫画改"
            | "轻改"
            | "轻小说改"
            | "小说改"
            | "游戏改"
            | "原创"
            | "剧场版"
            | "续作"
            | "本地添加"
            | "东映动画"
            | "京阿尼"
            | "京都动画"
            | "节操社"
            | "骨头社"
            | "飞碟社"
            | "霸权社"
            | "芳文社"
            | "新房昭之"
            | "冈田麿里"
            | "麻枝准"
    ) && !t.ends_with('改')
}

pub(crate) fn sort_discover_subjects(items: &mut Vec<&BangumiSubject>, sort: DiscoverSort) {
    match sort {
        DiscoverSort::Recommended => {}
        DiscoverSort::Score => {
            items.sort_by(|a, b| {
                b.score
                    .total_cmp(&a.score)
                    .then_with(|| a.rank.unwrap_or(u32::MAX).cmp(&b.rank.unwrap_or(u32::MAX)))
            });
        }
        DiscoverSort::Rank => {
            items.sort_by(|a, b| {
                a.rank
                    .unwrap_or(u32::MAX)
                    .cmp(&b.rank.unwrap_or(u32::MAX))
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
        DiscoverSort::Newest => {
            items.sort_by(|a, b| {
                b.air_date
                    .cmp(&a.air_date)
                    .then_with(|| b.score.total_cmp(&a.score))
            });
        }
    }
}

pub(crate) fn synth_episodes_for_subject(subject: &BangumiSubject, total: u32) -> Vec<EpisodeInfo> {
    (1..=total)
        .map(|ep| EpisodeInfo {
            id: subject.id.saturating_mul(1000) + u64::from(ep),
            subject_id: subject.id,
            number: ep as f32,
            sort_order: ep,
            name: format!("Episode {ep:02}"),
            name_cn: String::new(),
            air_date: (!subject.air_date.is_empty()).then(|| subject.air_date.clone()),
            duration_secs: Some(1440),
            thumbnail_url: None,
            status: if ep <= subject.watched_episodes {
                EpisodeStatus::Watched
            } else {
                EpisodeStatus::Unwatched
            },
            download_progress: None,
            local_path: None,
            resume_position_secs: None,
        })
        .collect()
}

// -----------------------------------------------------------------------------
// Formatting Helpers (shared between app logic & NanaUI desktop views)
// -----------------------------------------------------------------------------

/// `第 3 话`, or `SP 1` for a special.
#[must_use]
pub fn episode_label(ep: f32) -> String {
    match special_episode_index(ep) {
        Some(n) => format!("SP {}", format_ep(n)),
        None => format!("第 {} 话", format_ep(ep)),
    }
}

#[must_use]
pub fn format_ep(ep: f32) -> String {
    if (ep - ep.round()).abs() < 0.01 {
        format!("{}", ep.round() as u32)
    } else {
        format!("{ep:.1}")
    }
}

#[must_use]
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.0} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[must_use]
pub fn format_speed(bps: u64) -> String {
    const MB: f64 = 1_000_000.0;
    const KB: f64 = 1_000.0;
    if bps == 0 {
        return "0 B/s".into();
    }
    let v = bps as f64;
    if v >= MB {
        format!("{:.1} MB/s", v / MB)
    } else if v >= KB {
        format!("{:.0} KB/s", v / KB)
    } else {
        format!("{bps} B/s")
    }
}

#[must_use]
pub fn format_eta(eta_secs: Option<u64>) -> String {
    match eta_secs {
        None => "—".into(),
        Some(0) => "已完成".into(),
        Some(secs) if secs < 60 => format!("{secs}s"),
        Some(secs) if secs < 3600 => format!("{}m {:02}s", secs / 60, secs % 60),
        Some(secs) => format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60),
    }
}

#[must_use]
pub fn backend_short_label(kind: DownloadBackendKind) -> &'static str {
    match kind {
        DownloadBackendKind::Librqbit => "BT",
        DownloadBackendKind::HttpSegmented => "HTTP",
        DownloadBackendKind::Hls => "HLS",
        DownloadBackendKind::ExternalQbittorrent => "qB",
        DownloadBackendKind::ExternalAria2 => "aria2",
    }
}

/// Formats an episode heading (`第 8 话 · 葬送的芙莉莲`) while stripping any redundant
/// leading `第 N 话` / `第 N 集` prefix that may arrive from external APIs.
#[must_use]
pub fn format_episode_heading(episode_number: f32, raw_title: &str) -> String {
    let label = episode_label(episode_number);
    let cleaned = strip_leading_episode_prefix(raw_title);
    if cleaned.is_empty() {
        label
    } else {
        format!("{label} · {cleaned}")
    }
}

/// Formats a compact single-line episode label (`08 · 葬送的芙莉莲`) for the episode list,
/// zero-padding whole episode numbers below 10 and stripping redundant leading prefixes.
#[must_use]
pub fn format_episode_compact_label(episode_number: f32, raw_title: &str) -> String {
    if special_episode_index(episode_number).is_some() {
        return format_episode_heading(episode_number, raw_title);
    }
    let num_str = if (episode_number.fract()).abs() < 0.05 {
        format!("{:02}", episode_number.round() as u32)
    } else {
        format_ep(episode_number)
    };
    let cleaned = strip_leading_episode_prefix(raw_title);
    if cleaned.is_empty() {
        format!("第 {num_str} 话")
    } else {
        format!("{num_str} · {cleaned}")
    }
}

pub(crate) fn strip_leading_episode_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(after_di) = trimmed.strip_prefix('第') {
        let rest = after_di.trim_start();
        let num_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        if num_end > 0 {
            let after_num = rest[num_end..].trim_start();
            for suffix in ['话', '話', '集'] {
                if let Some(tail) = after_num.strip_prefix(suffix) {
                    return tail.trim_start_matches([' ', '·', '-', ':', '：']);
                }
            }
        }
    }
    trimmed
}

/// Shortens long Windows or POSIX paths into a crisp tail-preserving display string.
#[must_use]
pub fn compact_display_path(path: &str, max_chars: usize) -> String {
    let normalized = path.trim().replace('\\', "/");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let parts: Vec<&str> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    if parts.len() >= 2 {
        let tail2 = format!("…/{}/{}", parts[parts.len() - 2], parts[parts.len() - 1]);
        if tail2.chars().count() <= max_chars {
            return tail2;
        }
    }
    if let Some(last) = parts.last() {
        let tail1 = format!("…/{last}");
        if tail1.chars().count() <= max_chars {
            return tail1;
        }
    }
    let keep = max_chars.saturating_sub(1);
    let chars: Vec<char> = normalized.chars().collect();
    let start = chars.len().saturating_sub(keep);
    format!("…{}", chars[start..].iter().collect::<String>())
}

pub(crate) fn parse_air_year(air_date: &str) -> Option<u16> {
    air_date.trim().get(0..4)?.parse::<u16>().ok()
}
pub(crate) fn parse_air_month(air_date: &str) -> Option<u8> {
    air_date.trim().get(5..7)?.parse::<u8>().ok()
}

/// Download cap applied the first time manual limiting is enabled (4 MB/s).
pub const DEFAULT_MANUAL_DOWNLOAD_KIB_S: u32 = 4096;
/// Upload cap applied the first time manual limiting is enabled (512 KB/s).
pub const DEFAULT_MANUAL_UPLOAD_KIB_S: u32 = 512;
/// Upper bound accepted for a manual cap (1 GB/s).
pub const MAX_SPEED_LIMIT_KIB_S: u32 = 1024 * 1024;

/// Formats a KiB/s cap for display (`0` = uncapped).
#[must_use]
pub fn format_speed_cap(kib_s: u32) -> String {
    match kib_s {
        0 => "不限".to_owned(),
        n if n >= 1024 && n % 1024 == 0 => format!("{} MB/s", n / 1024),
        n if n >= 1024 => format!("{:.1} MB/s", f64::from(n) / 1024.0),
        n => format!("{n} KB/s"),
    }
}

/// One-line description of the limit that is actually configured.
#[must_use]
pub fn speed_limit_summary(settings: &anineko_core::DownloadSettings) -> String {
    use anineko_core::SpeedLimitMode;
    match settings.speed_limit_mode {
        SpeedLimitMode::Unlimited => "不限速".to_owned(),
        SpeedLimitMode::Manual => {
            format!("↓ {}", format_speed_cap(settings.manual_max_download_kib_s))
        }
        SpeedLimitMode::Scheduled => format!(
            "{:02}:00–{:02}:00 ↓ {}",
            settings.schedule.start_hour,
            settings.schedule.end_hour,
            format_speed_cap(settings.schedule.max_download_kib_s)
        ),
    }
}
