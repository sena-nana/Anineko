//! Portable backup of settings and watch records in one JSON file.
//!
//! A backup never holds account tokens, passwords or keys. Restoring replaces preferences, keeps
//! everything tied to this machine (folders, window, account), and merges records so that nothing
//! already recorded here is lost.

use std::collections::BTreeSet;
use std::path::Path;

use anineko_core::storage::{VersionedEnvelope, save_json_atomic};
use anineko_core::{
    AppSettings, LocalTrackingState, RssSubscriptionStore, SourceMemoryStore, WatchHistoryEntry,
    normalize_home_sections,
};
use serde::{Deserialize, Serialize};

use crate::library::LocalBindingStore;
use crate::persistence::{save_local_bindings, save_settings};
use crate::secrets;
use crate::state::AninekoApp;

const BACKUP_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Backup {
    settings: AppSettings,
    #[serde(default)]
    watch_history: Vec<WatchHistoryEntry>,
    #[serde(default)]
    local_tracking: LocalTrackingState,
    #[serde(default)]
    rss: RssSubscriptionStore,
    #[serde(default)]
    source_memory: SourceMemoryStore,
    #[serde(default)]
    local_bindings: LocalBindingStore,
}

impl AninekoApp {
    pub(crate) fn export_backup(&self, path: &Path) -> Result<(), String> {
        let mut settings = self.settings.clone();
        secrets::strip(&mut settings);
        settings.bangumi = Default::default();
        let backup = Backup {
            settings,
            watch_history: self.watch_history.clone(),
            local_tracking: self.local_tracking.clone(),
            rss: self.rss_store.clone(),
            source_memory: self.source_memory.clone(),
            local_bindings: self.local_bindings.clone(),
        };
        save_json_atomic(path, BACKUP_SCHEMA_VERSION, &backup).map_err(|err| err.to_string())
    }

    /// Restores `path` and returns how many watch history entries were added or updated.
    pub(crate) fn import_backup(&mut self, path: &Path) -> Result<usize, String> {
        let raw = std::fs::read_to_string(path).map_err(|err| err.to_string())?;
        let envelope: VersionedEnvelope<Backup> =
            serde_json::from_str(&raw).map_err(|_| "不是有效的 Anineko 备份文件".to_owned())?;
        if envelope.schema_version != BACKUP_SCHEMA_VERSION {
            return Err("备份来自不兼容的版本".to_owned());
        }
        let backup = envelope.payload;

        let mut settings = backup.settings;
        secrets::adopt(&mut settings, &mut self.settings);
        settings.home_sections = normalize_home_sections(settings.home_sections);
        self.keep_machine_settings(&mut settings);
        save_settings(&self.paths, &settings).map_err(|err| err.to_string())?;
        self.apply_loaded_settings(settings);

        let restored = merge_history(&mut self.watch_history, backup.watch_history);
        merge_tracking(&mut self.local_tracking, backup.local_tracking);
        merge_rss(&mut self.rss_store, backup.rss);
        for (id, memory) in backup.source_memory.subjects {
            self.source_memory.subjects.entry(id).or_insert(memory);
        }
        for (key, id) in backup.local_bindings.bindings {
            self.local_bindings.bindings.entry(key).or_insert(id);
        }
        self.save_watch_history();
        self.save_local_tracking();
        self.save_rss_store();
        self.save_source_memory();
        let _ = save_local_bindings(&self.paths, &self.local_bindings);
        self.apply_local_tracking_to_catalog();
        Ok(restored)
    }

    fn keep_machine_settings(&self, settings: &mut AppSettings) {
        let here = &self.settings;
        settings.bangumi = here.bangumi.clone();
        settings.bangumi_last_sync_unix = here.bangumi_last_sync_unix;
        settings.window_width = here.window_width;
        settings.window_height = here.window_height;
        settings.window_x = here.window_x;
        settings.window_y = here.window_y;
        settings.window_maximized = here.window_maximized;
        settings.auto_start = here.auto_start;
        settings
            .download
            .permanent_library_dir
            .clone_from(&here.download.permanent_library_dir);
        settings
            .download
            .stream_cache_dir
            .clone_from(&here.download.stream_cache_dir);
        settings
            .player
            .custom_libmpv_path
            .clone_from(&here.player.custom_libmpv_path);
        for dir in &here.user_library_dirs {
            if !settings.user_library_dirs.contains(dir) {
                settings.user_library_dirs.push(dir.clone());
            }
        }
    }
}

/// Keeps the most recently watched record of each entry, newest first.
fn merge_history(current: &mut Vec<WatchHistoryEntry>, incoming: Vec<WatchHistoryEntry>) -> usize {
    let mut changed = 0;
    for entry in incoming {
        match current.iter_mut().find(|known| known.id == entry.id) {
            Some(known) if known.last_watched_unix >= entry.last_watched_unix => {}
            Some(known) => {
                *known = entry;
                changed += 1;
            }
            None => {
                current.push(entry);
                changed += 1;
            }
        }
    }
    current.sort_by_key(|entry| std::cmp::Reverse(entry.last_watched_unix));
    changed
}

fn merge_tracking(current: &mut LocalTrackingState, incoming: LocalTrackingState) {
    for (id, status) in incoming.collections {
        current.collections.entry(id).or_insert(status);
    }
    for (id, episodes) in incoming.watched_episodes {
        let known = current.watched_episodes.entry(id).or_default();
        let mut all: BTreeSet<u64> = known.iter().copied().collect();
        all.extend(episodes);
        *known = all.into_iter().collect();
    }
    for (key, secs) in incoming.resume_positions {
        current.resume_positions.entry(key).or_insert(secs);
    }
    for (id, subject) in incoming.cached_subjects {
        current.cached_subjects.entry(id).or_insert(subject);
    }
}

fn merge_rss(current: &mut RssSubscriptionStore, incoming: RssSubscriptionStore) {
    if current.rules.is_empty() {
        current.poll_interval_mins = incoming.poll_interval_mins;
        current.windows_notifications_enabled = incoming.windows_notifications_enabled;
    }
    for rule in incoming.rules {
        if !current.rules.iter().any(|known| known.id == rule.id) {
            current.rules.push(rule);
        }
    }
    for mut seen in incoming.seen_episodes {
        let known = |entry: &anineko_core::RssSeenEpisodeRecord| {
            entry.rule_id == seen.rule_id && entry.episode_key == seen.episode_key
        };
        if !current.seen_episodes.iter().any(known) {
            // Download ids only mean something on the machine that wrote the backup.
            seen.download_id = None;
            current.seen_episodes.push(seen);
        }
    }
}
