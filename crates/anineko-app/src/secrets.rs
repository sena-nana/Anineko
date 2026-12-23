//! Keeps secrets out of `settings.json`.
//!
//! Source API keys, WebDAV and proxy passwords, custom request headers and the danmaku AppSecret
//! live in the OS credential vault. The settings file only holds [`VAULT_MARKER`] in their place.
//! A secret the vault refuses to store stays in the file, so a save never loses it.

use std::collections::BTreeSet;

use anineko_core::storage::AppPaths;
use anineko_core::{AppSettings, StreamingSourceKind};

/// Stands in for a value that is kept in the credential vault.
pub const VAULT_MARKER: &str = "$vault";

/// Key-value store for secrets.
pub(crate) trait SecretVault {
    fn read(&self, key: &str) -> Result<Option<String>, String>;
    fn write(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// Windows Credential Manager, one generic credential per secret.
#[cfg(windows)]
struct WindowsVault;

#[cfg(windows)]
impl SecretVault for WindowsVault {
    fn read(&self, key: &str) -> Result<Option<String>, String> {
        anineko_tracker::read_os_secret(key).map_err(|err| err.to_string())
    }

    fn write(&self, key: &str, value: &str) -> Result<(), String> {
        anineko_tracker::write_os_secret(key, value).map_err(|err| err.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        anineko_tracker::delete_os_secret(key).map_err(|err| err.to_string())
    }
}

/// The vault behind `paths`. Only the installed profile uses the OS vault: test and capture
/// workspaces must never touch the credentials of the person running them.
pub(crate) fn vault_for(paths: &AppPaths) -> Option<Box<dyn SecretVault>> {
    #[cfg(windows)]
    if paths.settings_file() == AppPaths::resolve().settings_file() {
        return Some(Box::new(WindowsVault));
    }
    let _ = paths;
    None
}

/// Visits every secret field together with its stable vault key.
pub(crate) fn for_each_secret(
    settings: &mut AppSettings,
    mut visit: impl FnMut(&str, &mut String),
) {
    visit("proxy/password", &mut settings.proxy.password);
    if let Some(secret) = &mut settings.danmaku.app_secret {
        visit("danmaku/app_secret", secret);
    }
    for source in &mut settings.streaming_sources {
        let id = &source.id;
        match &mut source.kind {
            StreamingSourceKind::CustomHttpApi {
                api_key, headers, ..
            } => {
                if let Some(key) = api_key {
                    visit(&format!("source/{id}/api_key"), key);
                }
                for (index, (_, value)) in headers.iter_mut().enumerate() {
                    visit(&format!("source/{id}/header/{index}"), value);
                }
            }
            StreamingSourceKind::Jellyfin { api_key, .. }
            | StreamingSourceKind::Emby { api_key, .. } => {
                visit(&format!("source/{id}/api_key"), api_key);
            }
            StreamingSourceKind::WebDav {
                password: Some(password),
                ..
            } => visit(&format!("source/{id}/password"), password),
            StreamingSourceKind::Alist {
                token: Some(token), ..
            } => visit(&format!("source/{id}/token"), token),
            _ => {}
        }
    }
}

/// Moves the secrets of `settings` into `vault`, leaving markers behind. `previous` is what the
/// settings file held before, and tells which vault entries are no longer needed.
pub(crate) fn seal(
    vault: &dyn SecretVault,
    settings: &mut AppSettings,
    previous: Option<&mut AppSettings>,
) {
    let mut kept = BTreeSet::new();
    for_each_secret(settings, |key, value| {
        if value.is_empty() {
            return;
        }
        kept.insert(key.to_owned());
        let stored = vault.read(key).ok().flatten().as_deref() == Some(value.as_str())
            || vault.write(key, value).is_ok();
        if stored {
            VAULT_MARKER.clone_into(value);
        }
    });
    if let Some(previous) = previous {
        for_each_secret(previous, |key, value| {
            if value == VAULT_MARKER && !kept.contains(key) {
                let _ = vault.delete(key);
            }
        });
    }
}

/// Replaces markers with the stored values. Returns `true` when the file still held a plain-text
/// secret, i.e. it was written before secrets moved to the vault.
pub(crate) fn unseal(vault: Option<&dyn SecretVault>, settings: &mut AppSettings) -> bool {
    let mut has_plain = false;
    for_each_secret(settings, |key, value| {
        if value == VAULT_MARKER {
            *value = vault
                .and_then(|vault| vault.read(key).ok().flatten())
                .unwrap_or_default();
        } else if !value.is_empty() {
            has_plain = true;
        }
    });
    has_plain
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default)]
    struct MemoryVault {
        entries: RefCell<BTreeMap<String, String>>,
        read_only: bool,
    }

    impl SecretVault for MemoryVault {
        fn read(&self, key: &str) -> Result<Option<String>, String> {
            Ok(self.entries.borrow().get(key).cloned())
        }
        fn write(&self, key: &str, value: &str) -> Result<(), String> {
            if self.read_only {
                return Err("read only".into());
            }
            self.entries.borrow_mut().insert(key.into(), value.into());
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.entries.borrow_mut().remove(key);
            Ok(())
        }
    }

    fn settings_with_secrets() -> AppSettings {
        let mut settings = AppSettings::default();
        settings.proxy.password = "proxy-pass".into();
        settings.danmaku.app_secret = Some("app-secret".into());
        let mut source = settings.streaming_sources[0].clone();
        source.id = "api".into();
        source.kind = StreamingSourceKind::CustomHttpApi {
            endpoint_url: "https://example.test".into(),
            api_key: Some("api-secret".into()),
            headers: vec![("Authorization".into(), "header-secret".into())],
        };
        settings.streaming_sources.push(source);
        settings
    }

    #[test]
    fn sealed_settings_hold_no_secret_and_unseal_restores_them() {
        let vault = MemoryVault::default();
        let original = settings_with_secrets();
        let mut sealed = original.clone();
        seal(&vault, &mut sealed, None);
        let json = serde_json::to_string(&sealed).unwrap();
        for secret in ["proxy-pass", "app-secret", "api-secret", "header-secret"] {
            assert!(!json.contains(secret), "{secret} leaked into settings");
        }
        assert!(!unseal(Some(&vault), &mut sealed));
        assert_eq!(sealed, original);
    }

    #[test]
    fn clearing_a_secret_or_removing_its_source_deletes_the_vault_entry() {
        let vault = MemoryVault::default();
        let mut on_disk = settings_with_secrets();
        seal(&vault, &mut on_disk, None);
        let mut next = settings_with_secrets();
        next.proxy.password.clear();
        next.streaming_sources.pop();
        seal(&vault, &mut next, Some(&mut on_disk));
        let keys: Vec<_> = vault.entries.borrow().keys().cloned().collect();
        assert_eq!(keys, ["danmaku/app_secret"]);
    }

    #[test]
    fn a_vault_that_refuses_writes_keeps_the_secret_in_the_file() {
        let vault = MemoryVault {
            read_only: true,
            ..MemoryVault::default()
        };
        let mut settings = settings_with_secrets();
        seal(&vault, &mut settings, None);
        assert_eq!(settings, settings_with_secrets());
        assert!(unseal(Some(&vault), &mut settings));
    }

    #[test]
    fn workspaces_outside_the_installed_profile_never_use_the_os_vault() {
        let paths = AppPaths::from_root(std::env::temp_dir().join("anineko-vault-scope"));
        assert!(vault_for(&paths).is_none());
    }
}
