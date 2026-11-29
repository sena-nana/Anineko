//! Atomic versioned persistence for [`AppSettings`] backed by `anineko_core::storage`.

use anineko_core::AppSettings;
use anineko_core::storage::{AppPaths, StorageError, load_json_versioned, save_json_atomic};

/// Current schema version for `settings.json`.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;

/// Loads persisted [`AppSettings`] from `paths.settings_file()`, returning
/// `AppSettings::default()` when the file does not exist yet.
pub fn load_settings(paths: &AppPaths) -> Result<AppSettings, StorageError> {
    let settings_path = paths.settings_file();
    match load_json_versioned::<AppSettings>(&settings_path, SETTINGS_SCHEMA_VERSION)? {
        Some(envelope) => Ok(envelope.payload),
        None => Ok(AppSettings::default()),
    }
}

/// Persists [`AppSettings`] atomically via sibling temp file + `sync_all` + rename.
pub fn save_settings(paths: &AppPaths, settings: &AppSettings) -> Result<(), StorageError> {
    paths.ensure_dirs()?;
    save_json_atomic(&paths.settings_file(), SETTINGS_SCHEMA_VERSION, settings)
}
