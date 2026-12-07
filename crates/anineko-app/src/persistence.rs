//! Atomic versioned persistence for [`AppSettings`] backed by `anineko_core::storage`.

use anineko_core::AppSettings;
use anineko_core::storage::{AppPaths, StorageError, load_json_versioned, save_json_atomic};

use crate::library::LocalBindingStore;

/// Current schema version for `settings.json`.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;
/// Current schema version for `local_bindings.json`.
pub const LOCAL_BINDINGS_SCHEMA_VERSION: u32 = 1;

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

/// Loads persisted manual local-to-Bangumi bindings from `local_bindings.json`.
#[must_use]
pub fn load_local_bindings(paths: &AppPaths) -> LocalBindingStore {
    let path = paths.data_dir.join("local_bindings.json");
    load_json_versioned::<LocalBindingStore>(&path, LOCAL_BINDINGS_SCHEMA_VERSION)
        .ok()
        .flatten()
        .map(|env| env.payload)
        .unwrap_or_default()
}

/// Persists manual local-to-Bangumi bindings atomically.
pub fn save_local_bindings(
    paths: &AppPaths,
    store: &LocalBindingStore,
) -> Result<(), StorageError> {
    paths.ensure_dirs()?;
    save_json_atomic(
        &paths.data_dir.join("local_bindings.json"),
        LOCAL_BINDINGS_SCHEMA_VERSION,
        store,
    )
}
