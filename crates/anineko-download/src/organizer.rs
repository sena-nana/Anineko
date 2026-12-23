//! Dual-domain storage management (`StreamCache` vs `PermanentLibrary`),
//! LRU stream cache eviction, task promotion, and Windows NTFS hardlink archiving.

use crate::DownloadError;
use anineko_core::naming::format_jellyfin_episode_path;
use anineko_core::{DownloadId, StorageIntent};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Configured dual-domain storage roots and stream cache quota.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageDomainConfig {
    pub stream_cache_dir: PathBuf,
    pub permanent_library_dir: PathBuf,
    pub stream_cache_quota_bytes: u64,
}

impl StorageDomainConfig {
    /// Returns the default base save directory for the given `StorageIntent`.
    #[must_use]
    pub fn base_dir_for(&self, intent: StorageIntent) -> &Path {
        match intent {
            StorageIntent::StreamCache => &self.stream_cache_dir,
            StorageIntent::PermanentLibrary => &self.permanent_library_dir,
        }
    }

    /// Returns the per-task directory under the appropriate domain root.
    #[must_use]
    pub fn task_dir_for(&self, intent: StorageIntent, task_id: &DownloadId) -> PathBuf {
        self.base_dir_for(intent)
            .join(sanitize_task_dir_name(task_id))
    }
}

/// Structured outcome of archiving a downloaded media file into the permanent Jellyfin library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ArchiveOutcome {
    /// Created a zero-copy NTFS / POSIX hardlink while preserving the original seeding file.
    Hardlinked { source: PathBuf, target: PathBuf },
    /// Canonical destination file already existed; left untouched.
    AlreadyExists { source: PathBuf, target: PathBuf },
    /// Source and destination reside on different volumes/filesystems (`EXDEV` / `ERROR_NOT_SAME_DEVICE`).
    CrossVolume {
        source: PathBuf,
        target: PathBuf,
        reason: String,
    },
    /// The underlying filesystem does not support hardlinks (e.g. FAT32 / exFAT).
    UnsupportedFilesystem {
        source: PathBuf,
        target: PathBuf,
        reason: String,
    },
}

impl ArchiveOutcome {
    /// Returns the canonical destination path computed for the archive attempt.
    #[must_use]
    pub fn target_path(&self) -> &Path {
        match self {
            Self::Hardlinked { target, .. }
            | Self::AlreadyExists { target, .. }
            | Self::CrossVolume { target, .. }
            | Self::UnsupportedFilesystem { target, .. } => target,
        }
    }

    /// Returns `true` if the target file is now available at the canonical library path.
    #[must_use]
    pub const fn is_archived(&self) -> bool {
        matches!(self, Self::Hardlinked { .. } | Self::AlreadyExists { .. })
    }
}

/// Summary produced by [`evict_stream_cache_lru`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvictionReport {
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub evicted_bytes: u64,
    pub evicted_entries: Vec<PathBuf>,
    pub skipped_protected: Vec<PathBuf>,
}

/// Hardlinks `src_file` into the Jellyfin-canonical path under `library_root`:
/// `<library_root>\<Title>\Season <SS>\<Title> - S<SS>E<EE> [<Group>].<ext>`.
///
/// On Windows this delegates to `std::fs::hard_link` (`CreateHardLinkW` on NTFS), leaving the
/// original seeding file untouched with zero duplicate disk usage. Cross-volume and unsupported
/// filesystem errors are mapped cleanly to structured [`ArchiveOutcome`] variants.
pub fn hardlink_to_library(
    src_file: &Path,
    library_root: &Path,
    title: &str,
    season: u32,
    episode: f32,
    group: Option<&str>,
) -> Result<ArchiveOutcome, DownloadError> {
    if !src_file.is_file() {
        return Err(DownloadError::Io(io::Error::new(
            io::ErrorKind::NotFound,
            format!("source media file does not exist: {}", src_file.display()),
        )));
    }

    let ext = src_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mkv");

    let target = format_jellyfin_episode_path(library_root, title, season, episode, group, ext);

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    if target.exists() {
        return Ok(ArchiveOutcome::AlreadyExists {
            source: src_file.to_path_buf(),
            target,
        });
    }

    // Fast path detection if paths explicitly point to different drive/volume prefixes.
    if !likely_same_volume(src_file, &target) {
        return Ok(ArchiveOutcome::CrossVolume {
            source: src_file.to_path_buf(),
            target,
            reason: "source and library root reside on different volumes".to_owned(),
        });
    }

    match fs::hard_link(src_file, &target) {
        Ok(()) => Ok(ArchiveOutcome::Hardlinked {
            source: src_file.to_path_buf(),
            target,
        }),
        Err(err) if is_cross_volume_error(&err) => Ok(ArchiveOutcome::CrossVolume {
            source: src_file.to_path_buf(),
            target,
            reason: err.to_string(),
        }),
        Err(err) if is_unsupported_fs_error(&err) => Ok(ArchiveOutcome::UnsupportedFilesystem {
            source: src_file.to_path_buf(),
            target,
            reason: err.to_string(),
        }),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            Ok(ArchiveOutcome::AlreadyExists {
                source: src_file.to_path_buf(),
                target,
            })
        }
        Err(err) => Err(DownloadError::Io(err)),
    }
}

/// Computes total disk bytes used inside `dir` (recursively). Returns `0` if `dir` does not exist.
pub fn dir_size_bytes(dir: &Path) -> Result<u64, DownloadError> {
    if !dir.exists() {
        return Ok(0);
    }
    let meta = fs::metadata(dir)?;
    if meta.is_file() {
        return Ok(meta.len());
    }
    let mut total = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            total = total.saturating_add(dir_size_bytes(&path)?);
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

/// Evicts oldest stream-cache entries inside `cache_dir` until total usage fits within `quota_bytes`.
///
/// Safety guarantees:
/// - Only operates on direct children of `cache_dir`; `PermanentLibrary` paths outside `cache_dir`
///   are never inspected or touched.
/// - Any entry whose task ID (directory name or file stem) is present in `protected_ids` is strictly
///   skipped, even if usage remains above `quota_bytes`.
pub fn evict_stream_cache_lru(
    cache_dir: &Path,
    quota_bytes: u64,
    protected_ids: &HashSet<DownloadId>,
) -> Result<EvictionReport, DownloadError> {
    if !cache_dir.exists() {
        return Ok(EvictionReport::default());
    }

    let protected_names: HashSet<String> = protected_ids
        .iter()
        .flat_map(|id| [id.as_str().to_owned(), sanitize_task_dir_name(id)])
        .collect();

    struct CacheCandidate {
        path: PathBuf,
        is_dir: bool,
        size_bytes: u64,
        last_used_nanos: u128,
        protected: bool,
    }

    let mut candidates = Vec::new();
    let mut bytes_before = 0u64;

    for entry in fs::read_dir(cache_dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = entry.metadata()?;
        let is_dir = meta.is_dir();
        let size_bytes = if is_dir {
            dir_size_bytes(&path)?
        } else {
            meta.len()
        };
        bytes_before = bytes_before.saturating_add(size_bytes);

        let file_name = entry.file_name().to_string_lossy().into_owned();
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

        let protected = protected_names.contains(&file_name)
            || (!stem.is_empty() && protected_names.contains(&stem));

        let last_used_nanos = entry_last_used_nanos(&path, &meta);

        candidates.push(CacheCandidate {
            path,
            is_dir,
            size_bytes,
            last_used_nanos,
            protected,
        });
    }

    let mut report = EvictionReport {
        bytes_before,
        bytes_after: bytes_before,
        evicted_bytes: 0,
        evicted_entries: Vec::new(),
        skipped_protected: Vec::new(),
    };

    if bytes_before <= quota_bytes {
        return Ok(report);
    }

    // Oldest accessed/modified entries are evicted first (LRU).
    candidates.sort_by_key(|c| (c.last_used_nanos, c.path.clone()));

    for candidate in candidates {
        if report.bytes_after <= quota_bytes {
            break;
        }
        if candidate.protected {
            report.skipped_protected.push(candidate.path);
            continue;
        }

        if candidate.is_dir {
            fs::remove_dir_all(&candidate.path)?;
        } else {
            fs::remove_file(&candidate.path)?;
        }

        report.bytes_after = report.bytes_after.saturating_sub(candidate.size_bytes);
        report.evicted_bytes = report.evicted_bytes.saturating_add(candidate.size_bytes);
        report.evicted_entries.push(candidate.path);
    }

    Ok(report)
}

/// Promotes a task's files from `current_path` (typically in `StreamCache`) into `permanent_root`.
///
/// Attempts an atomic `fs::rename` first; if source and destination are on different volumes,
/// falls back to recursive copy followed by cleanup of the source.
pub fn promote_to_permanent(
    task_id: &DownloadId,
    current_path: &Path,
    permanent_root: &Path,
) -> Result<PathBuf, DownloadError> {
    fs::create_dir_all(permanent_root)?;
    let target_dir = permanent_root.join(sanitize_task_dir_name(task_id));

    if current_path == target_dir {
        return Ok(target_dir);
    }

    if !current_path.exists() {
        fs::create_dir_all(&target_dir)?;
        return Ok(target_dir);
    }

    if target_dir.exists() {
        return Err(DownloadError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!(
                "permanent destination already exists: {}",
                target_dir.display()
            ),
        )));
    }

    match fs::rename(current_path, &target_dir) {
        Ok(()) => Ok(target_dir),
        Err(err) if is_cross_volume_error(&err) => {
            copy_path_recursive(current_path, &target_dir)?;
            if current_path.is_dir() {
                fs::remove_dir_all(current_path)?;
            } else {
                fs::remove_file(current_path)?;
            }
            Ok(target_dir)
        }
        Err(err) => Err(DownloadError::Io(err)),
    }
}

/// Sanitizes a `DownloadId` into a safe single directory component name.
#[must_use]
pub fn sanitize_task_dir_name(task_id: &DownloadId) -> String {
    let cleaned: String = task_id
        .as_str()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "task".to_owned()
    } else {
        cleaned
    }
}

fn copy_path_recursive(src: &Path, dst: &Path) -> Result<(), DownloadError> {
    if src.is_file() {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        return Ok(());
    }

    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let child_src = entry.path();
        let child_dst = dst.join(entry.file_name());
        copy_path_recursive(&child_src, &child_dst)?;
    }
    Ok(())
}

fn entry_last_used_nanos(path: &Path, meta: &fs::Metadata) -> u128 {
    let mut latest = meta
        .modified()
        .ok()
        .or_else(|| meta.accessed().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    if meta.is_dir()
        && let Ok(entries) = fs::read_dir(path)
    {
        for entry in entries.flatten() {
            if let Ok(child_meta) = entry.metadata() {
                let child_ts = entry_last_used_nanos(&entry.path(), &child_meta);
                if child_ts > latest {
                    latest = child_ts;
                }
            }
        }
    }

    latest
}

fn likely_same_volume(a: &Path, b: &Path) -> bool {
    let prefix_a = a.components().next();
    let prefix_b = b.components().next();
    match (prefix_a, prefix_b) {
        (Some(Component::Prefix(pa)), Some(Component::Prefix(pb))) => pa
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&pb.as_os_str().to_string_lossy()),
        _ => true,
    }
}

fn is_cross_volume_error(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::ERROR_NOT_SAME_DEVICE;
        if err.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE.0 as i32) {
            return true;
        }
    }
    #[cfg(unix)]
    {
        if err.raw_os_error() == Some(18) {
            return true;
        }
    }
    false
}

fn is_unsupported_fs_error(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED};
        if matches!(
            err.raw_os_error(),
            Some(code)
                if code == ERROR_INVALID_FUNCTION.0 as i32
                    || code == ERROR_NOT_SUPPORTED.0 as i32
        ) {
            return true;
        }
    }
    false
}

/// Touches a cache entry's modified timestamp to mark it as recently used for LRU protection.
pub fn touch_cache_entry(path: &Path) -> Result<(), DownloadError> {
    if !path.exists() {
        return Ok(());
    }
    if path.is_file() {
        let file = fs::OpenOptions::new().write(true).open(path)?;
        file.set_modified(SystemTime::now())?;
    }
    Ok(())
}

/// Queries available disk space in bytes on the volume containing `path`
/// (walking up to the nearest existing ancestor directory when `path` does not exist yet).
#[must_use]
pub fn available_disk_space_bytes(path: &Path) -> Option<u64> {
    let mut probe = path;
    while !probe.exists() {
        probe = probe.parent()?;
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        use windows::core::PCWSTR;

        let wide: Vec<u16> = probe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_available = 0u64;
        // SAFETY: `wide` is NUL-terminated UTF-16 and `free_available` is a valid mutable stack u64.
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR::from_raw(wide.as_ptr()),
                Some(&mut free_available),
                None,
                None,
            )
            .is_ok()
        };
        ok.then_some(free_available)
    }

    #[cfg(not(windows))]
    {
        let _ = probe;
        None
    }
}

/// Returns `true` when `path` exists as a regular file with more than one hard link
/// (`nNumberOfLinks > 1` on Windows NTFS).
#[must_use]
pub fn is_ntfs_hardlinked(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };

        let Ok(file) = fs::File::open(path) else {
            return false;
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: `file` owns an open OS file handle for the duration of the call and `info` is valid.
        let ok =
            unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).is_ok() };
        ok && info.nNumberOfLinks > 1
    }

    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "anineko-dl-org-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn real_ntfs_hardlink_archives_without_duplicating_data() {
        let root = unique_temp_dir("hardlink");
        let seed_dir = root.join("seeding");
        let library_root = root.join("library");
        fs::create_dir_all(&seed_dir).expect("create seed dir");

        let src_file = seed_dir.join("[LoliHouse] Frieren - 09 [WebRip 1080p].mkv");
        let payload = b"MKV_HEADER_TEST_BYTES_FOR_NTFS_HARDLINK_VERIFICATION";
        fs::write(&src_file, payload).expect("write seed file");

        let outcome = hardlink_to_library(
            &src_file,
            &library_root,
            "葬送的芙莉莲",
            1,
            9.0,
            Some("LoliHouse"),
        )
        .expect("hardlink succeeds");

        let target = match outcome {
            ArchiveOutcome::Hardlinked { source, target } => {
                assert_eq!(source, src_file);
                target
            }
            other => panic!("expected Hardlinked outcome, got {other:?}"),
        };

        assert!(target.exists());
        assert!(
            target
                .to_string_lossy()
                .ends_with("葬送的芙莉莲 - S01E09 [LoliHouse].mkv")
        );
        assert_eq!(fs::read(&target).expect("read target"), payload);

        // Mutating through the original seed file is visible via the hardlink (proves shared inode/file record).
        let updated = b"UPDATED_SHARED_INODE_CONTENT_1234567890";
        fs::write(&src_file, updated).expect("update source in-place");
        assert_eq!(fs::read(&target).expect("read linked target"), updated);

        // Second call reports AlreadyExists cleanly.
        let second = hardlink_to_library(
            &src_file,
            &library_root,
            "葬送的芙莉莲",
            1,
            9.0,
            Some("LoliHouse"),
        )
        .expect("idempotent second call");
        assert!(matches!(second, ArchiveOutcome::AlreadyExists { .. }));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn detects_cross_volume_cleanly() {
        let root = unique_temp_dir("cross-vol");
        fs::create_dir_all(&root).expect("create temp");
        let src_file = root.join("ep01.mkv");
        fs::write(&src_file, b"demo").expect("write src");

        // Compare two distinct drive letters to verify cross-volume detection without failing hard.
        let src_drive = src_file
            .components()
            .next()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default();
        let other_root = if src_drive.starts_with("Z:") {
            PathBuf::from(r"Y:\AninekoLibrary")
        } else {
            PathBuf::from(r"Z:\AninekoLibrary")
        };

        // Call helper directly so we do not attempt to create dirs on a nonexistent drive.
        assert!(!likely_same_volume(&src_file, &other_root));
        assert!(likely_same_volume(&src_file, &root.join("lib")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lru_eviction_protects_permanent_files_and_active_streams() {
        let root = unique_temp_dir("lru");
        let cache_dir = root.join("stream_cache");
        let perm_dir = root.join("permanent_library");
        fs::create_dir_all(&cache_dir).expect("create cache");
        fs::create_dir_all(&perm_dir).expect("create perm");

        // Permanent file outside stream_cache must never be touched.
        let perm_file = perm_dir.join("permanent_ep01.mkv");
        fs::write(&perm_file, vec![9u8; 4096]).expect("write permanent");

        // 3 stream cache task directories with deterministic age ordering.
        let oldest = cache_dir.join("task-oldest");
        let active = cache_dir.join("task-active-stream");
        let newest = cache_dir.join("task-newest");

        fs::create_dir_all(&oldest).expect("mkdir oldest");
        fs::write(oldest.join("video.mkv"), vec![1u8; 2000]).expect("write oldest");
        thread::sleep(Duration::from_millis(25));

        fs::create_dir_all(&active).expect("mkdir active");
        fs::write(active.join("video.mkv"), vec![2u8; 2000]).expect("write active");
        thread::sleep(Duration::from_millis(25));

        fs::create_dir_all(&newest).expect("mkdir newest");
        fs::write(newest.join("video.mkv"), vec![3u8; 2000]).expect("write newest");

        let mut protected = HashSet::new();
        protected.insert(DownloadId::new("task-active-stream"));

        // Quota 4500 bytes: total is 6000 -> must evict oldest (2000) to reach 4000 <= 4500.
        let report = evict_stream_cache_lru(&cache_dir, 4500, &protected).expect("evict");
        assert_eq!(report.bytes_before, 6000);
        assert_eq!(report.bytes_after, 4000);
        assert_eq!(report.evicted_bytes, 2000);
        assert!(!oldest.exists(), "oldest unprotected entry must be evicted");
        assert!(active.exists(), "protected active stream must stay");
        assert!(newest.exists(), "newest entry fits in quota");
        assert!(
            perm_file.exists(),
            "permanent library must never be touched"
        );

        // Tighter quota 1000 bytes: newest (2000) evicted, protected active (2000) skipped!
        let report2 = evict_stream_cache_lru(&cache_dir, 1000, &protected).expect("evict2");
        assert!(
            !newest.exists(),
            "newest unprotected entry evicted under tight quota"
        );
        assert!(active.exists(), "protected active stream must still remain");
        assert_eq!(report2.skipped_protected.len(), 1);
        assert!(perm_file.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn promote_to_permanent_moves_task_directory() {
        let root = unique_temp_dir("promote");
        let cache_dir = root.join("stream_cache");
        let perm_dir = root.join("permanent");
        let task_id = DownloadId::new("bt-42");
        let src = cache_dir.join("bt-42");
        fs::create_dir_all(&src).expect("create src");
        fs::write(src.join("ep01.mkv"), b"episode data").expect("write ep");

        let promoted = promote_to_permanent(&task_id, &src, &perm_dir).expect("promote");
        assert!(!src.exists());
        assert!(promoted.join("ep01.mkv").exists());
        assert_eq!(
            fs::read(promoted.join("ep01.mkv")).expect("read promoted"),
            b"episode data"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn available_disk_space_and_hardlink_probe_work_on_real_paths() {
        let root = unique_temp_dir("disk-probe");
        let missing_child = root.join("nested").join("future_dir");
        fs::create_dir_all(&root).expect("create root");

        let free = available_disk_space_bytes(&missing_child);
        #[cfg(windows)]
        assert!(free.is_some_and(|bytes| bytes > 0));
        #[cfg(not(windows))]
        let _ = free;

        let src = root.join("src.mkv");
        let link = root.join("link.mkv");
        fs::write(&src, b"data").expect("write src");
        assert!(!is_ntfs_hardlinked(&src));

        fs::hard_link(&src, &link).expect("create hardlink");
        #[cfg(windows)]
        assert!(is_ntfs_hardlinked(&link));

        let _ = fs::remove_dir_all(&root);
    }
}
