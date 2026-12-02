//! Native Early Splash configuration for Anineko's two-phase startup.
//!
//! NanaUI displays an independent transparent DirectComposition popup animated
//! directly by Windows DWM (`SplashAnimation::FadeIn`) while the GPU device and
//! shader pipelines initialize on a background thread, then hands off seamlessly
//! after the primary window presents its first frame.

use nana_ui::{SplashAnimation, SplashBackground, SplashLogo, SplashSpec, StartupOptions};

pub(crate) const SPLASH_LOGO_PNG: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/splash-logo.png"
));
pub(crate) const SPLASH_LOGO_LOGICAL_SIZE: (f32, f32) = (160.0, 160.0);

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
    StartupOptions::default().with_splash(splash_spec())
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
    }
}
