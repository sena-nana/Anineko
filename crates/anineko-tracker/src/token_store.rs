//! Secure token storage abstraction for Bangumi OAuth2 / Personal Access Tokens.
//!
//! Provides a [`TokenStore`] trait with:
//! - [`WindowsCredentialStore`] (Windows Credential Manager via `advapi32` FFI, zero extra deps)
//! - [`FileTokenStore`] (versioned atomic JSON fallback via `anineko_core::storage`)
//! - [`DefaultTokenStore`] (uses Windows Credential Manager when available, falling back to file)
//! - [`MemoryTokenStore`] (in-memory store for unit tests and ephemeral sessions)

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use anineko_core::storage::{load_json_versioned, save_json_atomic};
use serde::{Deserialize, Serialize};

use crate::TrackerError;

const TOKEN_FILE_SCHEMA_VERSION: u32 = 1;

/// Default Windows Credential Manager target name for Anineko's Bangumi token.
pub const DEFAULT_CREDENTIAL_TARGET: &str = "Anineko/BangumiToken";

/// Stored Bangumi authentication token metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredToken {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_at_unix: Option<u64>,
    pub username: Option<String>,
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    #[serde(default)]
    pub oauth_client_secret: Option<String>,
    #[serde(default)]
    pub oauth_redirect_uri: Option<String>,
}

impl StoredToken {
    /// Creates a new token entry from a Personal Access Token or OAuth2 access token.
    #[must_use]
    pub fn from_access_token(access_token: impl Into<String>) -> Self {
        Self {
            access_token: access_token.into(),
            refresh_token: None,
            expires_at_unix: None,
            username: None,
            oauth_client_id: None,
            oauth_client_secret: None,
            oauth_redirect_uri: None,
        }
    }

    /// Attaches a Bangumi username to the stored token record.
    #[must_use]
    pub fn with_username(mut self, username: impl Into<String>) -> Self {
        self.username = Some(username.into());
        self
    }

    /// Attaches an OAuth2 refresh token and optional UNIX expiry timestamp.
    #[must_use]
    pub fn with_refresh(
        mut self,
        refresh_token: impl Into<String>,
        expires_at_unix: Option<u64>,
    ) -> Self {
        self.refresh_token = Some(refresh_token.into());
        self.expires_at_unix = expires_at_unix;
        self
    }

    /// Returns true if the token has an expiry timestamp that has already passed.
    #[must_use]
    pub fn is_expired(&self, now_unix: u64) -> bool {
        self.expires_at_unix.is_some_and(|exp| now_unix >= exp)
    }
}

/// Abstract persistence backend for Bangumi access tokens.
pub trait TokenStore: Send + Sync {
    /// Loads the stored token if one exists.
    fn load(&self) -> Result<Option<StoredToken>, TrackerError>;

    /// Persists or replaces the stored token.
    fn save(&self, token: &StoredToken) -> Result<(), TrackerError>;

    /// Deletes any stored token (no-op if none exists).
    fn delete(&self) -> Result<(), TrackerError>;
}

/// Thread-safe in-memory token store for tests and ephemeral sessions.
#[derive(Debug, Default)]
pub struct MemoryTokenStore {
    inner: RwLock<Option<StoredToken>>,
}

impl MemoryTokenStore {
    #[must_use]
    pub fn new(initial: Option<StoredToken>) -> Self {
        Self {
            inner: RwLock::new(initial),
        }
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self) -> Result<Option<StoredToken>, TrackerError> {
        let guard = self
            .inner
            .read()
            .map_err(|_| TrackerError::Storage("token store lock poisoned".into()))?;
        Ok(guard.clone())
    }

    fn save(&self, token: &StoredToken) -> Result<(), TrackerError> {
        let mut guard = self
            .inner
            .write()
            .map_err(|_| TrackerError::Storage("token store lock poisoned".into()))?;
        *guard = Some(token.clone());
        Ok(())
    }

    fn delete(&self) -> Result<(), TrackerError> {
        let mut guard = self
            .inner
            .write()
            .map_err(|_| TrackerError::Storage("token store lock poisoned".into()))?;
        *guard = None;
        Ok(())
    }
}

/// Local atomic JSON file fallback token store.
#[derive(Debug, Clone)]
pub struct FileTokenStore {
    path: PathBuf,
}

impl FileTokenStore {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl TokenStore for FileTokenStore {
    fn load(&self) -> Result<Option<StoredToken>, TrackerError> {
        match load_json_versioned::<StoredToken>(&self.path, TOKEN_FILE_SCHEMA_VERSION) {
            Ok(Some(env)) => Ok(Some(env.payload)),
            Ok(None) => Ok(None),
            Err(err) => Err(TrackerError::Storage(err.to_string())),
        }
    }

    fn save(&self, token: &StoredToken) -> Result<(), TrackerError> {
        save_json_atomic(&self.path, TOKEN_FILE_SCHEMA_VERSION, token)
            .map_err(|err| TrackerError::Storage(err.to_string()))
    }

    fn delete(&self) -> Result<(), TrackerError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(TrackerError::Storage(format!(
                "failed to remove token file {}: {err}",
                self.path.display()
            ))),
        }
    }
}

/// Windows Credential Manager backed token store (`advapi32` `CredReadW` / `CredWriteW` / `CredDeleteW`).
#[cfg(windows)]
#[derive(Debug, Clone)]
pub struct WindowsCredentialStore {
    target_name: String,
}

#[cfg(windows)]
impl Default for WindowsCredentialStore {
    fn default() -> Self {
        Self::new(DEFAULT_CREDENTIAL_TARGET)
    }
}

#[cfg(windows)]
impl WindowsCredentialStore {
    #[must_use]
    pub fn new(target_name: impl Into<String>) -> Self {
        Self {
            target_name: target_name.into(),
        }
    }

    #[must_use]
    pub fn target_name(&self) -> &str {
        &self.target_name
    }
}

#[cfg(windows)]
mod win_cred {
    use std::ffi::c_void;
    use std::ptr;

    pub const CRED_TYPE_GENERIC: u32 = 1;
    pub const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    pub const ERROR_NOT_FOUND: u32 = 1168;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct FileTime {
        pub low_date_time: u32,
        pub high_date_time: u32,
    }

    #[repr(C)]
    pub struct CredentialW {
        pub flags: u32,
        pub cred_type: u32,
        pub target_name: *mut u16,
        pub comment: *mut u16,
        pub last_written: FileTime,
        pub credential_blob_size: u32,
        pub credential_blob: *mut u8,
        pub persist: u32,
        pub attribute_count: u32,
        pub attributes: *mut c_void,
        pub target_alias: *mut u16,
        pub user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        pub fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;

        pub fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;

        pub fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;

        pub fn CredFree(buffer: *mut c_void);
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetLastError() -> u32;
    }

    pub fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn read_generic(target: &str) -> Result<Option<Vec<u8>>, u32> {
        let wide_target = to_wide_null(target);
        let mut cred_ptr: *mut CredentialW = ptr::null_mut();
        // SAFETY: `wide_target` is NUL-terminated UTF-16; `cred_ptr` is a valid out-pointer
        // freed via `CredFree` before returning.
        let ok = unsafe { CredReadW(wide_target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) };
        if ok == 0 {
            // SAFETY: Thread-local Win32 error query immediately after failed call.
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(None);
            }
            return Err(err);
        }

        let bytes = if cred_ptr.is_null() {
            None
        } else {
            // SAFETY: `CredReadW` succeeded and populated `cred_ptr` with a valid `CredentialW`.
            let cred = unsafe { &*cred_ptr };
            let slice = if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                Vec::new()
            } else {
                // SAFETY: `credential_blob` points to `credential_blob_size` initialized bytes.
                unsafe {
                    std::slice::from_raw_parts(
                        cred.credential_blob,
                        cred.credential_blob_size as usize,
                    )
                }
                .to_vec()
            };
            // SAFETY: Buffer was allocated by `CredReadW` and must be freed with `CredFree`.
            unsafe { CredFree(cred_ptr.cast::<c_void>()) };
            Some(slice)
        };

        Ok(bytes)
    }

    pub fn write_generic(target: &str, username: Option<&str>, blob: &[u8]) -> Result<(), u32> {
        let mut wide_target = to_wide_null(target);
        let mut wide_user = username.map(to_wide_null);
        let mut blob_buf = blob.to_vec();

        let cred = CredentialW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: wide_target.as_mut_ptr(),
            comment: ptr::null_mut(),
            last_written: FileTime {
                low_date_time: 0,
                high_date_time: 0,
            },
            credential_blob_size: u32::try_from(blob_buf.len()).unwrap_or(u32::MAX),
            credential_blob: if blob_buf.is_empty() {
                ptr::null_mut()
            } else {
                blob_buf.as_mut_ptr()
            },
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: ptr::null_mut(),
            target_alias: ptr::null_mut(),
            user_name: wide_user.as_mut().map_or(ptr::null_mut(), Vec::as_mut_ptr),
        };

        // SAFETY: All pointers inside `cred` live for the duration of the `CredWriteW` call.
        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            // SAFETY: Thread-local Win32 error query immediately after failed call.
            return Err(unsafe { GetLastError() });
        }
        Ok(())
    }

    pub fn delete_generic(target: &str) -> Result<(), u32> {
        let wide_target = to_wide_null(target);
        // SAFETY: `wide_target` is NUL-terminated UTF-16.
        let ok = unsafe { CredDeleteW(wide_target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok == 0 {
            // SAFETY: Thread-local Win32 error query immediately after failed call.
            let err = unsafe { GetLastError() };
            if err == ERROR_NOT_FOUND {
                return Ok(());
            }
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(windows)]
impl TokenStore for WindowsCredentialStore {
    fn load(&self) -> Result<Option<StoredToken>, TrackerError> {
        let Some(bytes) = win_cred::read_generic(&self.target_name).map_err(|code| {
            TrackerError::Storage(format!(
                "Windows Credential Manager CredReadW failed (code {code})"
            ))
        })?
        else {
            return Ok(None);
        };

        if bytes.is_empty() {
            return Ok(None);
        }

        serde_json::from_slice::<StoredToken>(&bytes)
            .map(Some)
            .map_err(|err| {
                TrackerError::Storage(format!(
                    "corrupt token in Windows Credential Manager: {err}"
                ))
            })
    }

    fn save(&self, token: &StoredToken) -> Result<(), TrackerError> {
        let bytes = serde_json::to_vec(token)
            .map_err(|err| TrackerError::Storage(format!("failed to serialize token: {err}")))?;
        win_cred::write_generic(&self.target_name, token.username.as_deref(), &bytes).map_err(
            |code| {
                TrackerError::Storage(format!(
                    "Windows Credential Manager CredWriteW failed (code {code})"
                ))
            },
        )
    }

    fn delete(&self) -> Result<(), TrackerError> {
        win_cred::delete_generic(&self.target_name).map_err(|code| {
            TrackerError::Storage(format!(
                "Windows Credential Manager CredDeleteW failed (code {code})"
            ))
        })
    }
}

/// Credential Manager target prefix for application secrets other than the Bangumi token.
#[cfg(windows)]
const SECRET_TARGET_PREFIX: &str = "Anineko/Secret/";

/// Reads one application secret from Windows Credential Manager.
#[cfg(windows)]
pub fn read_os_secret(key: &str) -> Result<Option<String>, TrackerError> {
    let bytes = win_cred::read_generic(&format!("{SECRET_TARGET_PREFIX}{key}"))
        .map_err(|code| TrackerError::Storage(format!("CredReadW failed (code {code})")))?;
    bytes
        .map(|bytes| {
            String::from_utf8(bytes)
                .map_err(|_| TrackerError::Storage("credential is not UTF-8".into()))
        })
        .transpose()
}

/// Stores one application secret in Windows Credential Manager.
#[cfg(windows)]
pub fn write_os_secret(key: &str, value: &str) -> Result<(), TrackerError> {
    let target = format!("{SECRET_TARGET_PREFIX}{key}");
    win_cred::write_generic(&target, None, value.as_bytes())
        .map_err(|code| TrackerError::Storage(format!("CredWriteW failed (code {code})")))
}

/// Removes one application secret from Windows Credential Manager (no-op if absent).
#[cfg(windows)]
pub fn delete_os_secret(key: &str) -> Result<(), TrackerError> {
    win_cred::delete_generic(&format!("{SECRET_TARGET_PREFIX}{key}"))
        .map_err(|code| TrackerError::Storage(format!("CredDeleteW failed (code {code})")))
}

/// Platform default token store: tries Windows Credential Manager on Windows and falls
/// back gracefully to [`FileTokenStore`] if the OS credential vault is unavailable.
#[derive(Debug, Clone)]
pub struct DefaultTokenStore {
    #[cfg(windows)]
    keyring: WindowsCredentialStore,
    fallback_file: FileTokenStore,
}

impl DefaultTokenStore {
    /// Creates a platform token store using `fallback_path` for local file fallback.
    #[must_use]
    pub fn new(fallback_path: PathBuf) -> Self {
        Self {
            #[cfg(windows)]
            keyring: WindowsCredentialStore::default(),
            fallback_file: FileTokenStore::new(fallback_path),
        }
    }

    /// Creates a platform token store with a custom Windows credential target name.
    #[cfg(windows)]
    #[must_use]
    pub fn with_target(target_name: impl Into<String>, fallback_path: PathBuf) -> Self {
        Self {
            keyring: WindowsCredentialStore::new(target_name),
            fallback_file: FileTokenStore::new(fallback_path),
        }
    }
}

impl TokenStore for DefaultTokenStore {
    fn load(&self) -> Result<Option<StoredToken>, TrackerError> {
        #[cfg(windows)]
        {
            if let Ok(Some(token)) = self.keyring.load() {
                return Ok(Some(token));
            }
        }
        self.fallback_file.load()
    }

    fn save(&self, token: &StoredToken) -> Result<(), TrackerError> {
        #[cfg(windows)]
        {
            if self.keyring.save(token).is_ok() {
                let _ = self.fallback_file.delete();
                return Ok(());
            }
        }
        self.fallback_file.save(token)
    }

    fn delete(&self) -> Result<(), TrackerError> {
        #[cfg(windows)]
        let keyring_res = self.keyring.delete();
        let file_res = self.fallback_file.delete();

        #[cfg(windows)]
        if keyring_res.is_err() && file_res.is_err() {
            return keyring_res;
        }
        file_res
    }
}
