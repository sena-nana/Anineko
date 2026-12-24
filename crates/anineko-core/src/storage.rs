//! Versioned atomic JSON persistence with corruption quarantine backups and OS directory layout.

use directories::ProjectDirs;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

/// Versioned JSON envelope written to disk for all local Anineko state files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionedEnvelope<T> {
    pub schema_version: u32,
    pub updated_at_unix: u64,
    pub payload: T,
}

/// Errors produced by versioned atomic storage operations.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to serialize JSON for {path}: {source}")]
    Serialize {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("corrupt JSON at {path} (backed up to {backup_path}): {source}")]
    CorruptFile {
        path: PathBuf,
        backup_path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("unsupported schema version at {path}: found v{found}, expected v{expected}")]
    UnsupportedSchemaVersion {
        path: PathBuf,
        found: u32,
        expected: u32,
    },
}

/// Standard OS directory layout for Anineko config, data, logs, and dual-domain storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// Resolves standard platform directories (e.g. `%APPDATA%\Anineko` and `%LOCALAPPDATA%\Anineko` on Windows).
    #[must_use]
    pub fn resolve() -> Self {
        if let Some(dirs) = ProjectDirs::from("moe", "anineko", "Anineko") {
            Self {
                config_dir: dirs.config_dir().to_path_buf(),
                data_dir: dirs.data_local_dir().to_path_buf(),
                cache_dir: dirs.cache_dir().to_path_buf(),
            }
        } else {
            Self::from_root(PathBuf::from(".anineko"))
        }
    }

    /// Creates a self-contained portable layout rooted at `root` (also used in tests).
    #[must_use]
    pub fn from_root(root: PathBuf) -> Self {
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
        }
    }

    #[must_use]
    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    #[must_use]
    pub fn downloads_state_file(&self) -> PathBuf {
        self.data_dir.join("downloads.json")
    }

    #[must_use]
    pub fn library_index_file(&self) -> PathBuf {
        self.data_dir.join("library.json")
    }

    #[must_use]
    pub fn local_tracking_file(&self) -> PathBuf {
        self.data_dir.join("local_tracking.json")
    }

    #[must_use]
    pub fn watch_history_file(&self) -> PathBuf {
        self.data_dir.join("watch_history.json")
    }

    #[must_use]
    pub fn rss_state_file(&self) -> PathBuf {
        self.data_dir.join("rss_subscriptions.json")
    }

    #[must_use]
    pub fn source_memory_file(&self) -> PathBuf {
        self.data_dir.join("source_memory.json")
    }

    #[must_use]
    pub fn shaders_dir(&self) -> PathBuf {
        self.cache_dir.join("shaders")
    }

    #[must_use]
    pub fn broadcast_cache_file(&self) -> PathBuf {
        self.cache_dir.join("broadcast_times.json")
    }

    #[must_use]
    pub fn aniskip_cache_file(&self) -> PathBuf {
        self.cache_dir.join("aniskip_cache.json")
    }

    #[must_use]
    pub fn stream_cache_dir(&self) -> PathBuf {
        self.cache_dir.join("stream_cache")
    }

    #[must_use]
    pub fn default_permanent_library_dir(&self) -> PathBuf {
        self.data_dir.join("library")
    }

    #[must_use]
    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    /// Creates all standard directories if they do not exist yet.
    pub fn ensure_dirs(&self) -> Result<(), StorageError> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.stream_cache_dir(),
            &self.default_permanent_library_dir(),
            &self.logs_dir(),
        ] {
            fs::create_dir_all(dir).map_err(|source| StorageError::Io {
                path: dir.clone(),
                source,
            })?;
        }
        Ok(())
    }
}

/// Atomically writes a versioned JSON envelope to `path` via sibling temp file + `sync_all` + rename.
pub fn save_json_atomic<T: Serialize>(
    path: &Path,
    schema_version: u32,
    payload: &T,
) -> Result<(), StorageError> {
    save_json_atomic_inner(path, schema_version, payload, true)
}

/// Atomically writes a compact (single-line) versioned JSON envelope to `path`, avoiding
/// pretty-printing overhead on large cache payloads such as `tracker_cache.json`.
pub fn save_json_atomic_compact<T: Serialize>(
    path: &Path,
    schema_version: u32,
    payload: &T,
) -> Result<(), StorageError> {
    save_json_atomic_inner(path, schema_version, payload, false)
}

fn save_json_atomic_inner<T: Serialize>(
    path: &Path,
    schema_version: u32,
    payload: &T,
    pretty: bool,
) -> Result<(), StorageError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| StorageError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }

    let envelope = VersionedEnvelope {
        schema_version,
        updated_at_unix: unix_timestamp_secs(),
        payload,
    };

    let bytes = if pretty {
        serde_json::to_vec_pretty(&envelope)
    } else {
        serde_json::to_vec(&envelope)
    }
    .map_err(|source| StorageError::Serialize {
        path: path.to_path_buf(),
        source,
    })?;

    let tmp_path = sibling_temp_path(path);
    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(StorageError::Io {
            path: tmp_path,
            source,
        });
    }

    if let Err(source) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(StorageError::Io {
            path: path.to_path_buf(),
            source,
        });
    }

    Ok(())
}

/// Loads a versioned JSON envelope from `path`.
///
/// - Returns `Ok(None)` if the file does not exist.
/// - If the file contains corrupt JSON, copies/moves it to `<name>.corrupt.<ts>.bak`
///   and returns `Err(StorageError::CorruptFile { .. })`.
/// - If `schema_version != expected_schema_version`, returns `Err(StorageError::UnsupportedSchemaVersion { .. })`.
pub fn load_json_versioned<T: DeserializeOwned>(
    path: &Path,
    expected_schema_version: u32,
) -> Result<Option<VersionedEnvelope<T>>, StorageError> {
    let raw = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StorageError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };

    let envelope: VersionedEnvelope<T> = match serde_json::from_slice(&raw) {
        Ok(parsed) => parsed,
        Err(source) => {
            let backup_path = quarantine_corrupt_file(path)?;
            return Err(StorageError::CorruptFile {
                path: path.to_path_buf(),
                backup_path,
                source,
            });
        }
    };

    if envelope.schema_version != expected_schema_version {
        return Err(StorageError::UnsupportedSchemaVersion {
            path: path.to_path_buf(),
            found: envelope.schema_version,
            expected: expected_schema_version,
        });
    }

    Ok(Some(envelope))
}

fn quarantine_corrupt_file(path: &Path) -> Result<PathBuf, StorageError> {
    let ts = unix_timestamp_secs();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "state.json".to_owned());
    let backup_name = format!("{file_name}.corrupt.{ts}.bak");
    let backup_path = path.with_file_name(backup_name);
    fs::rename(path, &backup_path).map_err(|source| StorageError::Io {
        path: backup_path.clone(),
        source,
    })?;
    Ok(backup_path)
}

fn sibling_temp_path(path: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "state.json".to_owned());
    path.with_file_name(format!("{file_name}.tmp.{pid}.{nanos}"))
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AppSettings;

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "anineko-core-test-{label}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn atomic_save_and_versioned_load_round_trip() {
        let root = unique_temp_dir("roundtrip");
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("create app dirs");

        let settings_path = paths.settings_file();
        assert!(
            load_json_versioned::<AppSettings>(&settings_path, 1)
                .expect("missing file ok")
                .is_none()
        );

        let mut settings = AppSettings {
            window_width: 1440.0,
            ..Default::default()
        };
        save_json_atomic(&settings_path, 1, &settings).expect("save atomic");

        let loaded = load_json_versioned::<AppSettings>(&settings_path, 1)
            .expect("load saved")
            .expect("envelope present");
        assert_eq!(loaded.schema_version, 1);
        assert_eq!(loaded.payload, settings);

        // Overwrite atomically and verify new payload replaces old cleanly.
        settings.window_width = 1600.0;
        save_json_atomic(&settings_path, 1, &settings).expect("overwrite atomic");
        let loaded2 = load_json_versioned::<AppSettings>(&settings_path, 1)
            .expect("reload")
            .expect("present");
        assert_eq!(loaded2.payload.window_width, 1600.0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_json_is_quarantined_to_backup() {
        let root = unique_temp_dir("corrupt");
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("create app dirs");

        let file = paths.settings_file();
        fs::write(&file, b"{ not valid json !!!").expect("write corrupt fixture");

        let err = load_json_versioned::<AppSettings>(&file, 1).expect_err("must detect corruption");
        match err {
            StorageError::CorruptFile {
                path, backup_path, ..
            } => {
                assert_eq!(path, file);
                assert!(backup_path.exists());
                assert!(!file.exists());
                let name = backup_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .expect("utf8 filename");
                assert!(name.starts_with("settings.json.corrupt."));
                assert!(name.ends_with(".bak"));
                let content = fs::read_to_string(&backup_path).expect("read backup");
                assert_eq!(content, "{ not valid json !!!");
            }
            other => panic!("expected CorruptFile error, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_schema_version_mismatch() {
        let root = unique_temp_dir("schema");
        let paths = AppPaths::from_root(root.clone());
        paths.ensure_dirs().expect("create app dirs");

        let file = paths.settings_file();
        save_json_atomic(&file, 2, &AppSettings::default()).expect("save v2");

        let err = load_json_versioned::<AppSettings>(&file, 1)
            .expect_err("must reject v2 when expecting v1");
        assert!(matches!(
            err,
            StorageError::UnsupportedSchemaVersion {
                found: 2,
                expected: 1,
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }
}
