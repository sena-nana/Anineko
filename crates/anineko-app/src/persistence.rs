//! Atomic versioned persistence for [`AppSettings`] backed by `anineko_core::storage`.

use anineko_core::AppSettings;
use anineko_core::storage::{AppPaths, StorageError, load_json_versioned, save_json_atomic};

use crate::library::LocalBindingStore;
use crate::secrets;

/// Current schema version for `settings.json`.
pub const SETTINGS_SCHEMA_VERSION: u32 = 1;
/// Current schema version for `local_bindings.json`.
pub const LOCAL_BINDINGS_SCHEMA_VERSION: u32 = 1;

/// Loads persisted [`AppSettings`] from `paths.settings_file()`, returning
/// `AppSettings::default()` when the file does not exist yet.
///
/// Secrets are read back from the credential vault; a file that still holds them in plain text is
/// rewritten once.
pub fn load_settings(paths: &AppPaths) -> Result<AppSettings, StorageError> {
    let Some(mut settings) = read_settings_file(paths)? else {
        return Ok(AppSettings::default());
    };
    let vault = secrets::vault_for(paths);
    let has_plain = secrets::unseal(vault.as_deref(), &mut settings);
    if has_plain && vault.is_some() {
        let _ = save_settings(paths, &settings);
    }
    Ok(settings)
}

fn read_settings_file(paths: &AppPaths) -> Result<Option<AppSettings>, StorageError> {
    let envelope =
        load_json_versioned::<AppSettings>(&paths.settings_file(), SETTINGS_SCHEMA_VERSION)?;
    Ok(envelope.map(|envelope| envelope.payload))
}

/// Persists [`AppSettings`] atomically via sibling temp file + `sync_all` + rename.
/// Secrets go to the credential vault instead of the file.
pub fn save_settings(paths: &AppPaths, settings: &AppSettings) -> Result<(), StorageError> {
    paths.ensure_dirs()?;
    let file = paths.settings_file();
    let Some(vault) = secrets::vault_for(paths) else {
        return save_json_atomic(&file, SETTINGS_SCHEMA_VERSION, settings);
    };
    let mut previous = read_settings_file(paths).ok().flatten();
    let mut sealed = settings.clone();
    secrets::seal(vault.as_ref(), &mut sealed, previous.as_mut());
    save_json_atomic(&file, SETTINGS_SCHEMA_VERSION, &sealed)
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
