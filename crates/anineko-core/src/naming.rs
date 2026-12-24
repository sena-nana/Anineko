//! Canonical Jellyfin / Plex path formatting and Windows NTFS filename sanitization.

use std::path::{Path, PathBuf};

use crate::episodes::special_episode_index;

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const MAX_SEGMENT_CHARS: usize = 160;

/// Sanitizes a single path segment so it is valid on Windows NTFS (and POSIX filesystems).
///
/// - Replaces illegal characters (`< > : " / \ | ? *`) and ASCII control chars with spaces.
/// - Collapses repeated whitespace and trims leading/trailing spaces and trailing dots.
/// - Escapes reserved Windows device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`).
/// - Truncates safely on UTF-8 character boundaries.
#[must_use]
pub fn sanitize_windows_filename(input: &str) -> String {
    let mut cleaned = String::with_capacity(input.len());
    let mut prev_space = false;

    for ch in input.chars() {
        let illegal =
            matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || ch.is_control();
        if illegal || ch.is_whitespace() {
            if !prev_space {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }

    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).trim();
    let mut truncated: String = trimmed.chars().take(MAX_SEGMENT_CHARS).collect();
    let final_trimmed = truncated.trim_end_matches(['.', ' ']).to_owned();
    truncated = final_trimmed;

    if truncated.is_empty() {
        return "Untitled".to_owned();
    }

    // Check reserved device name against the stem before the first dot (Windows rule).
    let stem = truncated.split('.').next().unwrap_or(&truncated);
    if WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        truncated.push('_');
    }

    truncated
}

/// Formats the relative Jellyfin / Plex episode path:
/// `<Series>\Season <SS>\<Series> - S<SS>E<EE> [<Fansub>].<ext>`
#[must_use]
pub fn format_jellyfin_relative_path(
    series_title: &str,
    season: u32,
    episode: f32,
    fansub_group: Option<&str>,
    extension: &str,
) -> PathBuf {
    let series = sanitize_windows_filename(series_title);
    // Jellyfin and Plex keep specials in season 0.
    let special = special_episode_index(episode);
    let season_num = if special.is_some() { 0 } else { season.max(1) };
    let episode = special.unwrap_or(episode);
    let season_dir = format!("Season {season_num:02}");
    let ep_tag = format_episode_number(episode);
    let ext = sanitize_extension(extension);

    let file_name = match fansub_group.map(str::trim).filter(|s| !s.is_empty()) {
        Some(group) => {
            let clean_group = sanitize_windows_filename(group);
            format!("{series} - S{season_num:02}E{ep_tag} [{clean_group}].{ext}")
        }
        None => format!("{series} - S{season_num:02}E{ep_tag}.{ext}"),
    };

    PathBuf::from(series).join(season_dir).join(file_name)
}

/// Formats the absolute canonical Jellyfin / Plex archive path under `library_root`.
#[must_use]
pub fn format_jellyfin_episode_path(
    library_root: &Path,
    series_title: &str,
    season: u32,
    episode: f32,
    fansub_group: Option<&str>,
    extension: &str,
) -> PathBuf {
    library_root.join(format_jellyfin_relative_path(
        series_title,
        season,
        episode,
        fansub_group,
        extension,
    ))
}

fn format_episode_number(episode: f32) -> String {
    let clamped = episode.max(0.0);
    let rounded = clamped.round();
    if (clamped - rounded).abs() < 1e-3 {
        let int_ep = rounded as u32;
        format!("{int_ep:02}")
    } else {
        let whole = clamped.trunc() as u32;
        let frac = ((clamped - clamped.trunc()) * 10.0).round() as u32;
        format!("{whole:02}.{frac}")
    }
}

fn sanitize_extension(ext: &str) -> String {
    let cleaned: String = ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        "mkv".to_owned()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specials_go_to_season_zero() {
        let path = format_jellyfin_relative_path(
            "Show",
            2,
            crate::episodes::special_episode_number(1.0),
            None,
            "mkv",
        );
        assert_eq!(
            path,
            PathBuf::from("Show")
                .join("Season 00")
                .join("Show - S00E01.mkv")
        );
    }

    #[test]
    fn sanitizes_windows_illegal_chars_and_trailing_dots() {
        assert_eq!(
            sanitize_windows_filename(r#"Re:Zero <Kara> / Hajimeru? *Isekai*..."#),
            "Re Zero Kara Hajimeru Isekai"
        );
        assert_eq!(sanitize_windows_filename("   ...  "), "Untitled");
    }

    #[test]
    fn escapes_windows_reserved_device_names() {
        assert_eq!(sanitize_windows_filename("CON"), "CON_");
        assert_eq!(sanitize_windows_filename("nul"), "nul_");
        assert_eq!(sanitize_windows_filename("COM1.txt"), "COM1.txt_");
        assert_eq!(sanitize_windows_filename("Control"), "Control");
    }

    #[test]
    fn formats_canonical_jellyfin_episode_path() {
        let root = Path::new(r"D:\Anime");
        let path =
            format_jellyfin_episode_path(root, "葬送的芙莉莲", 1, 9.0, Some("LoliHouse"), ".MKV");
        assert_eq!(
            path,
            PathBuf::from(r"D:\Anime")
                .join("葬送的芙莉莲")
                .join("Season 01")
                .join("葬送的芙莉莲 - S01E09 [LoliHouse].mkv")
        );
    }

    #[test]
    fn formats_half_episode_and_missing_fansub() {
        let rel = format_jellyfin_relative_path("Re:Zero", 2, 12.5, None, "mp4");
        assert_eq!(
            rel,
            PathBuf::from("Re Zero")
                .join("Season 02")
                .join("Re Zero - S02E12.5.mp4")
        );
    }
}
