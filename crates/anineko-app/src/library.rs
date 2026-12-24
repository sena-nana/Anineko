//! Local Library (`本地库`) media scanner, cached-item aggregator, Bangumi title matcher,
//! and anime-title grouper.
//!
//! Responsibilities:
//! - Automatically collect already-cached/downloaded anime from completed/seeding
//!   [`DownloadTaskSnapshot`]s, [`LibraryEntry`] archives, catalog subjects with
//!   [`EpisodeStatus::Cached`], and any real video files present in `permanent_library_dir`
//!   or `stream_cache_dir`, tagged as [`LocalLibraryOrigin::Cached`].
//! - Scan user-added local directories or individual video files (`.mkv`, `.mp4`, `.webm`,
//!   `.avi`, `.mov`, `.m4v`) via [`anineko_core::parse_anime_title`], tagged as
//!   [`LocalLibraryOrigin::UserAdded`].
//! - Match parsed anime titles against known [`BangumiSubject`] entries so local libraries
//!   reuse real Bangumi cover artwork whenever possible.
//! - Group individual files into [`LocalLibraryGroup`] buckets sorted deterministically.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use anineko_core::{
    AppSettings, BangumiSubject, DemoCatalog, DownloadState, EpisodeStatus, LibraryEntry,
    LocalEpisodeFile, LocalLibraryGroup, LocalLibraryOrigin, LocalMediaItem, ParsedAnimeTitle,
    StorageIntent, parse_anime_title, season_from_title,
};
use anineko_download::is_ntfs_hardlinked;

use crate::SubjectId;

/// Supported local video file extensions scanned by `本地库`.
pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &["mkv", "mp4", "webm", "avi", "mov", "m4v"];

/// Maximum recursive directory traversal depth when scanning a local folder.
const MAX_SCAN_DEPTH: usize = 6;

/// Returns `true` when `path` ends with a supported local anime video extension.
#[must_use]
pub fn is_supported_video_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            SUPPORTED_VIDEO_EXTENSIONS.contains(&lower.as_str())
        })
}

/// Cleans user-entered path strings (trims whitespace and outer quotes from Windows "Copy as path").
#[must_use]
pub fn sanitize_user_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(trimmed);
    unquoted.trim().to_owned()
}

/// Canonicalizes a path string into a comparison key for duplicate detection.
#[must_use]
pub fn normalize_path_key(path: &str) -> String {
    let unified = path.trim().replace('\\', "/");
    let trimmed = unified.trim_end_matches('/');
    #[cfg(windows)]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_owned()
    }
}

/// Scans a single local directory (recursively up to [`MAX_SCAN_DEPTH`]) or video file
/// and parses each discovered video using [`parse_anime_title`].
#[must_use]
pub fn scan_path_for_media(
    target: &Path,
    origin: LocalLibraryOrigin,
    subjects: &[BangumiSubject],
) -> Vec<LocalMediaItem> {
    if !target.exists() {
        return Vec::new();
    }

    let mut files = Vec::new();
    if target.is_file() {
        if is_supported_video_path(target) {
            files.push(target.to_path_buf());
        }
    } else if target.is_dir() {
        collect_video_files(target, 0, &mut files);
    }

    files.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));

    let root_dir = if target.is_dir() {
        target.to_string_lossy().into_owned()
    } else {
        target
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };

    files
        .into_iter()
        .map(|file_path| build_item_from_disk_file(&file_path, &root_dir, origin, subjects))
        .collect()
}

/// Aggregates all automatically cached items from completed/seeding downloads,
/// `catalog.library`, subjects with [`EpisodeStatus::Cached`], and real files found in
/// `permanent_library_dir` / `stream_cache_dir`.
#[must_use]
pub fn build_cached_local_items(
    catalog: &DemoCatalog,
    settings: &AppSettings,
) -> Vec<LocalMediaItem> {
    build_cached_local_items_strict(catalog, settings, false)
}

/// Scans `permanent_library_dir` and `stream_cache_dir` on disk for real cached video files.
#[must_use]
pub fn scan_cached_storage_dirs(
    permanent_dir: &str,
    stream_cache_dir: &str,
    subjects: &[BangumiSubject],
) -> Vec<LocalMediaItem> {
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    for dir_str in [permanent_dir, stream_cache_dir] {
        let trimmed = dir_str.trim();
        if trimmed.is_empty() || trimmed.contains('%') {
            continue;
        }
        let dir_path = Path::new(trimmed);
        if dir_path.is_dir() {
            for item in scan_path_for_media(dir_path, LocalLibraryOrigin::Cached, subjects) {
                let key = normalize_path_key(&item.path);
                if seen_paths.insert(key) {
                    items.push(item);
                }
            }
        }
    }
    items
}

/// Variant of [`build_cached_local_items`] that can require referenced files to exist on disk
/// (`require_existing_files = true` in live mode).
#[must_use]
pub fn build_cached_local_items_strict(
    catalog: &DemoCatalog,
    settings: &AppSettings,
    require_existing_files: bool,
) -> Vec<LocalMediaItem> {
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut seen_subject_eps: HashSet<(SubjectId, i32)> = HashSet::new();

    // 1. Real files found on disk inside permanent_library_dir & stream_cache_dir.
    for item in scan_cached_storage_dirs(
        &settings.download.permanent_library_dir,
        &settings.download.stream_cache_dir,
        &catalog.subjects,
    ) {
        let key = normalize_path_key(&item.path);
        if seen_paths.insert(key) {
            if let Some(sid) = item.subject_id {
                seen_subject_eps.insert((sid, (item.episode_number * 10.0).round() as i32));
            }
            items.push(item);
        }
    }

    // 2. Indexed LibraryEntry records (permanent hardlinks & cached streams).
    for entry in &catalog.library {
        if require_existing_files && !Path::new(&entry.file_path).is_file() {
            continue;
        }
        let path_key = normalize_path_key(&entry.file_path);
        if !seen_paths.insert(path_key) {
            continue;
        }
        let filename = Path::new(&entry.file_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&entry.subject_title);
        let parsed = parse_anime_title(filename);

        let subject_id = entry
            .subject_id
            .filter(|&sid| catalog.subjects.iter().any(|s| s.id == sid))
            .or_else(|| {
                match_subject_id(&entry.subject_title, &parsed.alt_titles, &catalog.subjects)
            });
        let subject = subject_id.and_then(|sid| catalog.subjects.iter().find(|s| s.id == sid));
        let title = subject
            .map(|s| s.display_title().to_owned())
            .unwrap_or_else(|| {
                if !entry.subject_title.trim().is_empty() {
                    entry.subject_title.clone()
                } else {
                    parsed.title.clone()
                }
            });
        let ep_num = local_episode_number(
            subject,
            entry.episode.or(parsed.episode).unwrap_or(1.0),
            parsed.season,
        );
        if let Some(sid) = subject_id {
            seen_subject_eps.insert((sid, (ep_num * 10.0).round() as i32));
        }

        let directory = Path::new(&entry.file_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| settings.download.permanent_library_dir.clone());

        let default_codec = if entry.file_path.to_ascii_lowercase().ends_with(".mp4") {
            "AVC"
        } else {
            "HEVC"
        };

        items.push(LocalMediaItem {
            id: format!("cached-lib-{}", entry.id),
            subject_id,
            title,
            origin: LocalLibraryOrigin::Cached,
            path: entry.file_path.clone(),
            directory,
            episode_number: ep_num,
            resolution: parsed.resolution.or_else(|| Some("1080p".into())),
            codec: parsed.video_codec.or_else(|| Some(default_codec.into())),
            fansub_group: entry.fansub_group.clone().or(parsed.fansub_group),
            size_bytes: entry.size_bytes,
        });
    }

    // 3. Completed / Seeding DownloadTaskSnapshots (and fully downloaded video files inside batches).
    for task in &catalog.downloads {
        let task_done = matches!(
            task.state,
            DownloadState::Completed | DownloadState::Seeding
        ) || task.progress >= 0.999;

        let parsed_task = parse_anime_title(&task.name);

        let completed_files: Vec<_> = task
            .files
            .iter()
            .filter(|f| {
                f.is_video
                    && (task_done || (f.size_bytes > 0 && f.downloaded_bytes >= f.size_bytes))
            })
            .collect();

        for file in completed_files {
            let parsed_file = parse_anime_title(&file.relative_path);
            let release_ep = file
                .parsed_episode
                .or(parsed_file.episode)
                .or(task.episode_number)
                .or(parsed_task.episode)
                .unwrap_or(1.0);
            let subject_id = task
                .subject_id
                .filter(|&sid| catalog.subjects.iter().any(|s| s.id == sid))
                .or_else(|| {
                    match_subject_id(
                        &parsed_file.title,
                        &parsed_file.alt_titles,
                        &catalog.subjects,
                    )
                });

            let ep_num = local_episode_number(
                subject_id.and_then(|sid| catalog.subjects.iter().find(|s| s.id == sid)),
                release_ep,
                parsed_file.season.or(parsed_task.season),
            );

            if let Some(sid) = subject_id
                && seen_subject_eps.contains(&(sid, (ep_num * 10.0).round() as i32))
            {
                continue;
            }

            let path = if task.files.len() == 1
                && let Some(hl) = &task.hardlink_target
            {
                hl.clone()
            } else {
                Path::new(&task.save_dir)
                    .join(&file.relative_path)
                    .to_string_lossy()
                    .into_owned()
            };
            if require_existing_files && !Path::new(&path).is_file() {
                continue;
            }

            let path_key = normalize_path_key(&path);
            if !seen_paths.insert(path_key) {
                continue;
            }
            if let Some(sid) = subject_id {
                seen_subject_eps.insert((sid, (ep_num * 10.0).round() as i32));
            }

            let title = subject_id
                .and_then(|sid| catalog.subjects.iter().find(|s| s.id == sid))
                .map(|s| s.display_title().to_owned())
                .unwrap_or_else(|| {
                    if !parsed_file.title.is_empty() {
                        parsed_file.title.clone()
                    } else if !parsed_task.title.is_empty() {
                        parsed_task.title.clone()
                    } else {
                        task.name.clone()
                    }
                });

            let directory = Path::new(&path)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| task.save_dir.clone());

            items.push(LocalMediaItem {
                id: format!("cached-dl-{}-{}", task.id, file.index),
                subject_id,
                title,
                origin: LocalLibraryOrigin::Cached,
                path,
                directory,
                episode_number: ep_num,
                resolution: parsed_file
                    .resolution
                    .or_else(|| parsed_task.resolution.clone())
                    .or_else(|| Some("1080p".into())),
                codec: parsed_file
                    .video_codec
                    .or_else(|| parsed_task.video_codec.clone())
                    .or_else(|| Some("HEVC".into())),
                fansub_group: parsed_file
                    .fansub_group
                    .or_else(|| parsed_task.fansub_group.clone()),
                size_bytes: if file.size_bytes > 0 {
                    file.size_bytes
                } else {
                    task.total_bytes
                },
            });
        }
    }

    // 4. Catalog subjects with EpisodeStatus::Cached.
    for subject in &catalog.subjects {
        for ep in subject.all_episodes() {
            if ep.status != EpisodeStatus::Cached {
                continue;
            }
            let ep_key = (subject.id, (ep.number * 10.0).round() as i32);
            if seen_subject_eps.contains(&ep_key) {
                continue;
            }
            let path = if require_existing_files {
                let Some(local_path) = ep.local_path.as_ref().filter(|p| Path::new(p).is_file())
                else {
                    continue;
                };
                local_path.clone()
            } else {
                ep.local_path.clone().unwrap_or_else(|| {
                    format!(
                        r"{}\{}\Season {:02}\{} - S{:02}E{:02}.mkv",
                        settings.download.permanent_library_dir,
                        subject.display_title(),
                        subject.season_number.max(1),
                        subject.display_title(),
                        subject.season_number.max(1),
                        ep.number.round() as u32
                    )
                })
            };
            let path_key = normalize_path_key(&path);
            if !seen_paths.insert(path_key) {
                continue;
            }
            seen_subject_eps.insert(ep_key);

            let filename = Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let parsed = parse_anime_title(filename);
            let directory = Path::new(&path)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| settings.download.permanent_library_dir.clone());
            let size_bytes = if require_existing_files {
                std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
            } else {
                536_870_912
            };

            items.push(LocalMediaItem {
                id: format!("cached-ep-{}-{}", subject.id, ep.id),
                subject_id: Some(subject.id),
                title: subject.display_title().to_owned(),
                origin: LocalLibraryOrigin::Cached,
                path,
                directory,
                episode_number: ep.number,
                resolution: parsed.resolution.or_else(|| Some("1080p".into())),
                codec: parsed.video_codec.or_else(|| Some("HEVC".into())),
                fansub_group: parsed.fansub_group,
                size_bytes,
            });
        }
    }

    items
}

/// Scans all user-added directories / video files in `settings.user_library_dirs`.
#[must_use]
pub fn scan_user_library_dirs(
    user_dirs: &[String],
    subjects: &[BangumiSubject],
) -> Vec<LocalMediaItem> {
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    for dir_str in user_dirs {
        let cleaned = sanitize_user_path(dir_str);
        if cleaned.is_empty() {
            continue;
        }
        for item in
            scan_path_for_media(Path::new(&cleaned), LocalLibraryOrigin::UserAdded, subjects)
        {
            if seen_paths.insert(normalize_path_key(&item.path)) {
                items.push(item);
            }
        }
    }
    items
}

/// Scans real video files inside `permanent_dir` and `stream_cache_dir` to produce
/// [`LibraryEntry`] records for `缓存 -> 已归档媒体库`.
#[must_use]
pub fn scan_archived_library_entries(
    permanent_dir: &str,
    stream_cache_dir: &str,
    subjects: &[BangumiSubject],
) -> Vec<LibraryEntry> {
    let mut entries = Vec::new();
    let mut seen_paths = HashSet::new();

    for (dir_str, intent) in [
        (permanent_dir, StorageIntent::PermanentLibrary),
        (stream_cache_dir, StorageIntent::StreamCache),
    ] {
        let trimmed = dir_str.trim();
        if trimmed.is_empty() || trimmed.contains('%') {
            continue;
        }
        let dir_path = Path::new(trimmed);
        if !dir_path.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_video_files(dir_path, 0, &mut files);
        files.sort();
        for file_path in files {
            let path_str = file_path.to_string_lossy().into_owned();
            if !seen_paths.insert(normalize_path_key(&path_str)) {
                continue;
            }
            let filename = file_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("video");
            let parsed = parse_anime_title(filename);
            let raw_title = if parsed.title.trim().is_empty() {
                file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(filename)
                    .to_owned()
            } else {
                parsed.title.clone()
            };
            let matched = match_release_subject(&raw_title, &parsed, subjects);
            let subject_id = matched.map(|s| s.id);
            let subject_title = matched
                .map(|s| s.display_title().to_owned())
                .unwrap_or(raw_title);
            let meta = std::fs::metadata(&file_path).ok();
            let size_bytes = meta.as_ref().map_or(0, std::fs::Metadata::len);
            let modified_unix = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let created_unix = meta
                .as_ref()
                .and_then(|m| m.created().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(modified_unix, |d| d.as_secs());
            let is_hardlinked =
                intent == StorageIntent::PermanentLibrary && is_ntfs_hardlinked(&file_path);

            entries.push(LibraryEntry {
                id: format!("lib-disk-{:016x}", fnv1a_64(&normalize_path_key(&path_str))),
                subject_id,
                subject_title,
                season: parsed.season.unwrap_or(1),
                episode: parsed.episode,
                fansub_group: parsed.fansub_group,
                file_path: path_str,
                source_seed_path: None,
                is_hardlinked,
                intent,
                size_bytes,
                added_at_unix: created_unix,
                last_accessed_unix: modified_unix,
            });
        }
    }

    entries
}

/// Persisted user overrides mapping normalized local folder/title keys to Bangumi `SubjectId`s.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalBindingStore {
    #[serde(default)]
    pub bindings: BTreeMap<String, SubjectId>,
}

/// Canonical binding key used for [`LocalLibraryGroup`] and [`LocalMediaItem`] lookup.
#[must_use]
pub fn local_group_binding_key(title: &str, directory: &str) -> String {
    let dir_key = normalize_path_key(directory);
    if !dir_key.is_empty() {
        return format!("dir:{dir_key}");
    }
    format!("title:{}", normalize_title_key(title))
}

impl LocalBindingStore {
    /// Looks up a manual Bangumi `SubjectId` binding by directory first, then title key, then subject key.
    #[must_use]
    pub fn lookup(
        &self,
        title: &str,
        directory: &str,
        existing_sid: Option<SubjectId>,
    ) -> Option<SubjectId> {
        let dir_key = format!("dir:{}", normalize_path_key(directory));
        if let Some(&sid) = self.bindings.get(&dir_key) {
            return Some(sid);
        }
        let title_key = format!("title:{}", normalize_title_key(title));
        if let Some(&sid) = self.bindings.get(&title_key) {
            return Some(sid);
        }
        existing_sid.and_then(|sid| self.bindings.get(&format!("sid:{sid}")).copied())
    }
}

/// Resolves Bangumi subject IDs and canonical titles for scanned [`LibraryEntry`] records,
/// prioritizing explicit user overrides in `bindings`.
pub fn resolve_library_entry_matches_with_bindings(
    entries: &mut [LibraryEntry],
    subjects: &[BangumiSubject],
    bindings: &LocalBindingStore,
) {
    if entries.is_empty() {
        return;
    }
    let subject_by_id: HashMap<SubjectId, &BangumiSubject> =
        subjects.iter().map(|s| (s.id, s)).collect();
    for entry in entries {
        let dir = Path::new(&entry.file_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if let Some(bound_sid) = bindings.lookup(&entry.subject_title, &dir, entry.subject_id) {
            entry.subject_id = Some(bound_sid);
            if let Some(sub) = subject_by_id.get(&bound_sid) {
                entry.subject_title = sub.display_title().to_owned();
            }
            continue;
        }
        if entry
            .subject_id
            .is_some_and(|sid| subject_by_id.contains_key(&sid))
        {
            continue;
        }
        if subjects.is_empty() {
            continue;
        }
        let filename = Path::new(&entry.file_path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&entry.subject_title);
        let parsed = parse_anime_title(filename);
        let candidate_title = if parsed.title.trim().is_empty() {
            entry.subject_title.as_str()
        } else {
            parsed.title.as_str()
        };
        if let Some(sub) = match_release_subject(candidate_title, &parsed, subjects) {
            entry.subject_id = Some(sub.id);
            entry.subject_title = sub.display_title().to_owned();
        }
    }
}

/// Resolves Bangumi subject IDs and canonical titles for scanned [`LibraryEntry`] records.
pub fn resolve_library_entry_matches(entries: &mut [LibraryEntry], subjects: &[BangumiSubject]) {
    resolve_library_entry_matches_with_bindings(entries, subjects, &LocalBindingStore::default());
}

/// Resolves Bangumi subject IDs and canonical titles in memory for items scanned on a
/// background thread, prioritizing explicit user overrides in `bindings`.
pub fn resolve_subject_matches_with_bindings(
    items: &mut [LocalMediaItem],
    subjects: &[BangumiSubject],
    bindings: &LocalBindingStore,
) {
    if items.is_empty() {
        return;
    }
    let subject_by_id: HashMap<SubjectId, &BangumiSubject> =
        subjects.iter().map(|s| (s.id, s)).collect();
    for item in items {
        if let Some(bound_sid) = bindings.lookup(&item.title, &item.directory, item.subject_id) {
            item.subject_id = Some(bound_sid);
            if let Some(sub) = subject_by_id.get(&bound_sid) {
                item.title = sub.display_title().to_owned();
                let filename = Path::new(&item.path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&item.path);
                let parsed = parse_anime_title(filename);
                if let Some(ep) = parsed.episode {
                    item.episode_number = local_episode_number(Some(sub), ep, parsed.season);
                }
            }
            continue;
        }
        if item
            .subject_id
            .is_some_and(|sid| subject_by_id.contains_key(&sid))
        {
            continue;
        }
        if subjects.is_empty() {
            continue;
        }
        let filename = Path::new(&item.path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&item.title);
        let parsed = parse_anime_title(filename);
        let candidate_title = if parsed.title.trim().is_empty() {
            item.title.as_str()
        } else {
            parsed.title.as_str()
        };
        if let Some(sub) = match_release_subject(candidate_title, &parsed, subjects) {
            item.subject_id = Some(sub.id);
            item.title = sub.display_title().to_owned();
            if let Some(ep) = parsed.episode {
                item.episode_number = local_episode_number(Some(sub), ep, parsed.season);
            }
        }
    }
}

/// Resolves Bangumi subject IDs and canonical titles in memory for items scanned on a
/// background thread without holding a copy of the catalog.
pub fn resolve_subject_matches(items: &mut [LocalMediaItem], subjects: &[BangumiSubject]) {
    resolve_subject_matches_with_bindings(items, subjects, &LocalBindingStore::default());
}

/// Groups flat [`LocalMediaItem`]s by anime title / Bangumi `subject_id` in stable display order.
#[must_use]
pub fn group_local_media_items(items: &[LocalMediaItem]) -> Vec<LocalLibraryGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut buckets: HashMap<String, LocalLibraryGroup> = HashMap::new();

    for item in items {
        let key = match item.subject_id {
            Some(sid) => format!("sid:{sid}"),
            None => format!("title:{}", normalize_title_key(&item.title)),
        };

        let ep_file = LocalEpisodeFile {
            path: item.path.clone(),
            episode_number: item.episode_number,
            resolution: item.resolution.clone(),
            codec: item.codec.clone(),
            fansub_group: item.fansub_group.clone(),
            size_bytes: item.size_bytes,
            origin: item.origin,
        };

        if let Some(group) = buckets.get_mut(&key) {
            group.episodes.push(ep_file);
            group.episode_count = group.episodes.len();
            group.total_size_bytes = group.total_size_bytes.saturating_add(item.size_bytes);
            if item.origin == LocalLibraryOrigin::UserAdded
                && group
                    .episodes
                    .iter()
                    .all(|e| e.origin == LocalLibraryOrigin::UserAdded)
            {
                group.origin = LocalLibraryOrigin::UserAdded;
            }
        } else {
            order.push(key.clone());
            buckets.insert(
                key,
                LocalLibraryGroup {
                    subject_id: item.subject_id,
                    title: item.title.clone(),
                    origin: item.origin,
                    episode_count: 1,
                    total_size_bytes: item.size_bytes,
                    directory: item.directory.clone(),
                    episodes: vec![ep_file],
                },
            );
        }
    }

    let mut groups = Vec::with_capacity(order.len());
    for key in order {
        if let Some(mut group) = buckets.remove(&key) {
            group.episodes.sort_by(|a, b| {
                a.episode_number
                    .total_cmp(&b.episode_number)
                    .then_with(|| a.path.cmp(&b.path))
            });
            groups.push(group);
        }
    }
    // Keep groups with matched Bangumi posters ahead of fallback cards while preserving order.
    groups.sort_by_key(|g| usize::from(g.subject_id.is_none()));
    groups
}
/// Attempts to match a parsed anime title against known Bangumi catalog subjects.
#[must_use]
pub fn match_subject_id(
    title: &str,
    alt_titles: &[String],
    subjects: &[BangumiSubject],
) -> Option<SubjectId> {
    title_matches(title, alt_titles, subjects)
        .first()
        .map(|s| s.id)
}

/// Finds the subject a parsed release belongs to. Seasons of one series share most of their title,
/// so among title matches the one whose season and episode numbers fit the release wins.
#[must_use]
pub fn match_release_subject<'a>(
    title: &str,
    parsed: &ParsedAnimeTitle,
    subjects: &'a [BangumiSubject],
) -> Option<&'a BangumiSubject> {
    let matches = title_matches(title, &parsed.alt_titles, subjects);
    let season = parsed.season.or_else(|| season_from_title(title));
    parsed
        .episode
        .and_then(|ep| {
            matches.iter().find(|subject| {
                let context = subject.season_context();
                context.local_episode(ep, season).is_some_and(|local| {
                    local.certain
                        && (context.episode_count == 0
                            || local.number <= context.episode_count as f32)
                })
            })
        })
        .or_else(|| matches.first())
        .copied()
}

/// Converts a release's episode number to `subject`'s own numbering, or keeps it when unknown.
fn local_episode_number(
    subject: Option<&BangumiSubject>,
    episode: f32,
    release_season: Option<u32>,
) -> f32 {
    subject
        .and_then(|s| s.season_context().local_episode(episode, release_season))
        .map_or(episode, |local| local.number)
}

/// Subjects whose title matches, exact matches before partial ones.
fn title_matches<'a>(
    title: &str,
    alt_titles: &[String],
    subjects: &'a [BangumiSubject],
) -> Vec<&'a BangumiSubject> {
    let mut candidates = Vec::with_capacity(1 + alt_titles.len());
    for name in std::iter::once(title).chain(alt_titles.iter().map(String::as_str)) {
        let norm = normalize_title_key(name);
        if !norm.is_empty() && !candidates.contains(&norm) {
            candidates.push(norm);
        }
    }
    let mut exact = Vec::new();
    let mut partial = Vec::new();
    if candidates.is_empty() {
        return exact;
    }
    for sub in subjects {
        let names = [
            normalize_title_key(&sub.name_cn),
            normalize_title_key(&sub.name),
        ];
        if candidates.iter().any(|c| names.contains(c)) {
            exact.push(sub);
        } else if candidates
            .iter()
            .filter(|c| c.chars().count() >= 3)
            .any(|c| {
                names.iter().any(|name| {
                    name.chars().count() >= 3
                        && (name.contains(c.as_str()) || c.contains(name.as_str()))
                })
            })
        {
            partial.push(sub);
        }
    }
    exact.append(&mut partial);
    exact
}

fn collect_video_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = read_dir.filter_map(Result::ok).map(|e| e.path()).collect();
    entries.sort();

    for path in entries {
        if path.is_dir() {
            collect_video_files(&path, depth + 1, out);
        } else if path.is_file() && is_supported_video_path(&path) {
            out.push(path);
        }
    }
}

fn build_item_from_disk_file(
    file_path: &Path,
    root_dir: &str,
    origin: LocalLibraryOrigin,
    subjects: &[BangumiSubject],
) -> LocalMediaItem {
    let filename = file_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let parsed = parse_anime_title(filename);

    let fallback_title = || {
        file_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .filter(|name| {
                !name.eq_ignore_ascii_case("Season 01") && !name.eq_ignore_ascii_case("Season 1")
            })
            .map(ToOwned::to_owned)
            .or_else(|| {
                file_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| filename.to_owned())
    };

    let raw_title = if parsed.title.trim().is_empty() {
        fallback_title()
    } else {
        parsed.title.clone()
    };

    let matched = match_release_subject(&raw_title, &parsed, subjects);
    let subject_id = matched.map(|s| s.id);
    let display_title = matched
        .map(|s| s.display_title().to_owned())
        .unwrap_or(raw_title);

    let size_bytes = std::fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
    let path_str = file_path.to_string_lossy().into_owned();
    let directory = if root_dir.is_empty() {
        file_path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        root_dir.to_owned()
    };

    LocalMediaItem {
        id: format!(
            "local-file-{:016x}",
            fnv1a_64(&normalize_path_key(&path_str))
        ),
        subject_id,
        title: display_title,
        origin,
        path: path_str,
        directory,
        episode_number: local_episode_number(matched, parsed.episode.unwrap_or(1.0), parsed.season),
        resolution: parsed.resolution,
        codec: parsed.video_codec,
        fansub_group: parsed.fansub_group,
        size_bytes,
    }
}

pub(crate) fn normalize_title_key(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && !is_ignorable_punct(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_ignorable_punct(c: char) -> bool {
    matches!(
        c,
        '!' | '！'
            | '?'
            | '？'
            | ':'
            | '：'
            | '-'
            | '—'
            | '–'
            | '・'
            | '·'
            | '.'
            | '。'
            | ','
            | '，'
            | '_'
            | '/'
    )
}

pub(crate) fn fnv1a_64(input: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
