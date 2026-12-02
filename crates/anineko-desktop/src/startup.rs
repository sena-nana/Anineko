//! Native Early Splash & disk GPU shader pipeline cache configuration for Anineko's startup.
//!
//! NanaUI displays an independent transparent DirectComposition popup animated
//! directly by Windows DWM (`SplashAnimation::FadeIn`) while the GPU device and
//! shader pipelines initialize on a background thread (restoring compiled DX12
//! shader bytecode from disk so warm starts skip shader compilation), then hands
//! off seamlessly after the primary window presents its first frame.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anineko_core::AppPaths;
use nana_ui::{
    PipelineCacheKey, PipelineCacheStore, SplashAnimation, SplashBackground, SplashLogo,
    SplashSpec, StartupOptions,
};

pub(crate) const SPLASH_LOGO_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/splash-logo.png"
));
pub(crate) const SPLASH_LOGO_LOGICAL_SIZE: (f32, f32) = (160.0, 160.0);

/// Disk-backed NanaUI `PipelineCacheStore` persisting compiled shader/pipeline blobs
/// under `%LOCALAPPDATA%\Anineko\cache\gpu_pipeline_cache`.
#[derive(Debug, Clone)]
pub(crate) struct DiskPipelineCacheStore {
    dir: PathBuf,
}

impl DiskPipelineCacheStore {
    #[must_use]
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn entry_path(&self, stem: &str) -> PathBuf {
        self.dir.join(format!("{stem}.nana-plc"))
    }

    fn load_stem(&self, stem: &str) -> Option<Vec<u8>> {
        std::fs::read(self.entry_path(stem)).ok()
    }

    fn save_stem(&self, stem: &str, bytes: &[u8]) {
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let target = self.entry_path(stem);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let tmp = self
            .dir
            .join(format!("{stem}.tmp.{}.{nanos}", std::process::id()));
        if std::fs::write(&tmp, bytes).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        if std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&target);
            if std::fs::rename(&tmp, &target).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
}

impl PipelineCacheStore for DiskPipelineCacheStore {
    fn load(&self, key: &PipelineCacheKey) -> Option<Vec<u8>> {
        self.load_stem(key.file_stem())
    }

    fn save(&self, key: &PipelineCacheKey, bytes: &[u8]) {
        self.save_stem(key.file_stem(), bytes);
    }
}

/// Builds the Early Splash specification for `anineko-desktop`.
#[must_use]
pub(crate) const fn splash_spec() -> SplashSpec {
    SplashSpec::new(SplashLogo::png(SPLASH_LOGO_PNG))
        .with_logo_size(SPLASH_LOGO_LOGICAL_SIZE.0, SPLASH_LOGO_LOGICAL_SIZE.1)
        .with_background(SplashBackground::Transparent)
        .with_animation(SplashAnimation::FadeIn)
}

/// Builds the [`StartupOptions`] passed to `nana_ui::with_startup`.
#[must_use]
pub(crate) fn startup_options() -> StartupOptions {
    let pipeline_dir = AppPaths::resolve().cache_dir.join("gpu_pipeline_cache");
    StartupOptions::default()
        .with_splash(splash_spec())
        .with_pipeline_cache(Arc::new(DiskPipelineCacheStore::new(pipeline_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui::startup::{
        LogoInfo, MAX_LOGO_DECODED_BYTES, MAX_LOGO_ENCODED_BYTES, SplashLogoSource, validate_logo,
    };

    #[test]
    fn embedded_splash_logo_passes_nana_validation() {
        assert!(SPLASH_LOGO_PNG.len() <= MAX_LOGO_ENCODED_BYTES);
        let info =
            validate_logo(SPLASH_LOGO_PNG).expect("splash logo PNG passes header validation");
        assert_eq!(
            info,
            LogoInfo {
                width: 320,
                height: 320,
            }
        );
        assert!((info.width as usize) * (info.height as usize) * 4 <= MAX_LOGO_DECODED_BYTES);
    }

    #[test]
    fn startup_options_configures_transparent_fade_in_early_splash() {
        let options = startup_options();
        let expected = splash_spec();
        assert_eq!(options.splash, Some(expected));
        assert_eq!(
            expected.logo.source(),
            SplashLogoSource::Embedded(SPLASH_LOGO_PNG)
        );
        assert_eq!(expected.logo_size, (160.0, 160.0));
        assert_eq!(expected.background, SplashBackground::Transparent);
        assert_eq!(expected.animation, SplashAnimation::FadeIn);
        assert!(options.pipeline_cache.is_some());
    }

    #[test]
    fn disk_pipeline_cache_store_round_trips_bytes() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("anineko_plc_test_{}_{nanos}", std::process::id()));
        let store = DiskPipelineCacheStore::new(dir.clone());
        assert!(store.load_stem("dx12").is_none());
        store.save_stem("dx12", b"shader-cache-v1");
        assert_eq!(
            store.load_stem("dx12").as_deref(),
            Some(b"shader-cache-v1".as_slice())
        );
        store.save_stem("dx12", b"shader-cache-v2");
        assert_eq!(
            store.load_stem("dx12").as_deref(),
            Some(b"shader-cache-v2".as_slice())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
