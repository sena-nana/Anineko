//! Self-contained 「光环 Halo」 design system for Anineko Desktop.
//!
//! Inspired by NanaLive's Halo visual language:
//! - **Halo Light**: pale sky-wash canvas (`rgb(234, 244, 251)`), pure white floating
//!   capsules & cards (`#FFFFFF`), soft sky-tinted interior rows (`rgb(243, 249, 253)`),
//!   indigo-navy typography (`rgb(27, 47, 75)`), and vivid sky-blue accents (`rgb(8, 118, 208)`).
//! - **Halo Dark**: deep graphite canvas (`rgb(19, 21, 26)`), elevated slate floating
//!   capsules & cards (`rgb(34, 38, 46)`), mist-blue accents (`rgb(151, 183, 215)`),
//!   and dark ink (`rgb(24, 33, 45)`) on solid accent surfaces.
//! - **Shape & Radius Ladder**: full pills (`RadiusTier::Full`) for buttons, icon buttons,
//!   tags, and floating capsules; `Md` (`12px`) for fields/rows; `Lg` (`16px`) for cards/panels.
//! - **Two-Step Blue Button Ladder**: solid `Primary` (`AccentText` on `Accent`) paired
//!   with soft tinted `Subtle` (`AccentOnSoft` on `Selected`).
//! - **Anineko Domain Functional Hues (多彩功能色)**: Sky Blue (`我的追番`), Lavender/Iris
//!   Violet (`找番`), Emerald/Teal (`缓存`), and Neutral (`设置`), with optional monochrome fallback.

use std::sync::Arc;

use nana_ui::runtime::SemanticColorRole as Role;
use nana_ui::theme::{
    DialogInsets, ElevationRole, RadiusTier, RecipeText, ScrollbarRecipe, SemanticColor,
    SemanticColorMix, SemanticPalette, ShapeRecipe, TextWeight, ThemeDefinition, ThemeId,
    ToastGlyphs, ToastIndicator, ToastProgressRecipe, ToastRecipe, TypeRole, space,
};
use nana_ui::{ButtonKind, CompiledTheme, ThemeAppearance, ThemeAppearanceExt, ThemeMetrics};

/// Halo default control corner radius (`md = 12px`).
pub(crate) const DEFAULT_RADIUS: f32 = 12.0;

/// Halo surface elevation shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const SURFACE_ELEVATION: (f32, f32, f32) = (6.0, 22.0, -8.0);
/// Halo overlay elevation shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const OVERLAY_ELEVATION: (f32, f32, f32) = (12.0, 32.0, -5.0);

/// Halo typography heading scale.
pub(crate) const TYPOGRAPHY_SECTION: f32 = 15.0;
pub(crate) const TYPOGRAPHY_HEADING: f32 = 18.0;
pub(crate) const TYPOGRAPHY_TITLE: f32 = 21.0;
pub(crate) const TYPOGRAPHY_DISPLAY: f32 = 24.0;

/// Sky blue alpha source for Halo Light washes.
const SKY_BLUE: (u8, u8, u8) = (30, 155, 245);

/// White floating chrome over a pale sky-wash canvas, sky-tinted neutrals, indigo-navy text.
pub(crate) const LIGHT_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(234, 244, 251),
    surface: SemanticColor::rgb8(255, 255, 255),
    raised: SemanticColor::rgb8(255, 255, 255),
    subtle: SemanticColor::rgb8(243, 249, 253),
    header: SemanticColor::rgb8(243, 249, 253),
    hover: SemanticColor::rgb8(221, 238, 250),
    active: SemanticColor::rgb8(181, 217, 242),
    selected: SemanticColor::rgb8(211, 236, 253),
    selected_hover: SemanticColor::rgb8(190, 226, 251),
    selected_pressed: SemanticColor::rgb8(165, 212, 245),
    border: SemanticColor::rgb8(203, 224, 239),
    border_soft: SemanticColor::rgb8(225, 238, 248),
    border_strong: SemanticColor::rgb8(159, 191, 216),
    text: SemanticColor::rgb8(27, 47, 75),
    muted: SemanticColor::rgb8(70, 92, 121),
    faint: SemanticColor::rgb8(127, 149, 174),
    accent: SemanticColor::rgb8(8, 118, 208),
    accent_strong: SemanticColor::rgb8(7, 96, 176),
    accent_soft: SemanticColor::rgba8(SKY_BLUE.0, SKY_BLUE.1, SKY_BLUE.2, 0.12),
    accent_soft_hover: SemanticColor::rgba8(SKY_BLUE.0, SKY_BLUE.1, SKY_BLUE.2, 0.20),
    accent_soft_pressed: SemanticColor::rgba8(SKY_BLUE.0, SKY_BLUE.1, SKY_BLUE.2, 0.29),
    accent_on_soft: SemanticColor::rgb8(9, 80, 142),
    accent_text: SemanticColor::rgb8(255, 255, 255),
    focus_surface: SemanticColor::rgba8(7, 96, 176, 0.95),
    focus_border: SemanticColor::rgb8(7, 96, 176),
    focus_text: SemanticColor::rgb8(255, 255, 255),
    highlight: SemanticColor::rgb8(14, 150, 200),
    highlight_hover: SemanticColor::rgb8(10, 132, 180),
    highlight_pressed: SemanticColor::rgb8(8, 114, 158),
    highlight_text: SemanticColor::rgb8(255, 255, 255),
    success: SemanticColor::rgb8(10, 128, 92),
    warning: SemanticColor::rgb8(180, 118, 0),
    danger: SemanticColor::rgb8(214, 52, 88),
};

/// Graphite canvas, elevated slate capsules, serene mist-blue accents, dark ink on solid pills.
pub(crate) const DARK_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(19, 21, 26),
    surface: SemanticColor::rgb8(34, 38, 46),
    raised: SemanticColor::rgb8(34, 38, 46),
    subtle: SemanticColor::rgb8(28, 31, 38),
    header: SemanticColor::rgb8(28, 31, 38),
    hover: SemanticColor::rgb8(47, 53, 63),
    active: SemanticColor::rgb8(61, 69, 81),
    selected: SemanticColor::rgb8(51, 65, 81),
    selected_hover: SemanticColor::rgb8(61, 77, 95),
    selected_pressed: SemanticColor::rgb8(43, 56, 71),
    border: SemanticColor::rgb8(78, 88, 103),
    border_soft: SemanticColor::rgb8(49, 56, 66),
    border_strong: SemanticColor::rgb8(111, 125, 144),
    text: SemanticColor::rgb8(231, 235, 241),
    muted: SemanticColor::rgb8(181, 190, 203),
    faint: SemanticColor::rgb8(150, 163, 181),
    accent: SemanticColor::rgb8(151, 183, 215),
    accent_strong: SemanticColor::rgb8(168, 197, 225),
    accent_soft: SemanticColor::rgba8(151, 183, 215, 0.08),
    accent_soft_hover: SemanticColor::rgba8(151, 183, 215, 0.13),
    accent_soft_pressed: SemanticColor::rgba8(151, 183, 215, 0.18),
    accent_on_soft: SemanticColor::rgb8(190, 211, 233),
    accent_text: SemanticColor::rgb8(24, 33, 45),
    focus_surface: SemanticColor::rgba8(151, 183, 215, 0.76),
    focus_border: SemanticColor::rgb8(151, 183, 215),
    focus_text: SemanticColor::rgb8(24, 33, 45),
    highlight: SemanticColor::rgb8(132, 170, 201),
    highlight_hover: SemanticColor::rgb8(151, 186, 214),
    highlight_pressed: SemanticColor::rgb8(119, 155, 188),
    highlight_text: SemanticColor::rgb8(24, 33, 45),
    success: SemanticColor::rgb8(138, 196, 169),
    warning: SemanticColor::rgb8(232, 196, 96),
    danger: SemanticColor::rgb8(225, 151, 164),
};

/// Halo shape recipe: true full pills for buttons, icon buttons, and tags;
/// `Md` (`12px`) for fields, selects, segmented controls, and tabs.
pub(crate) const SHAPE: ShapeRecipe = ShapeRecipe {
    button: RadiusTier::Full,
    icon_button: RadiusTier::Full,
    tag: RadiusTier::Full,
    field: RadiusTier::Md,
    select: RadiusTier::Md,
    segmented: RadiusTier::Md,
    tab: RadiusTier::Md,
    ..ShapeRecipe::DEFAULT
};

/// Functional domain hues (多彩功能色) for Anineko's 4 top-level modes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum AninekoDomain {
    /// 我的追番 & Watch: Sky Blue (Halo Accent family).
    Tracking,
    /// 找番: Lavender / Iris Violet (discovery & exploration).
    Discover,
    /// 缓存: Emerald / Teal (transfer & storage).
    Cache,
    /// 设置: Neutral `Muted` under colorful mode (accent under monochrome).
    Settings,
}

/// Three coordinated roles for one functional domain in one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DomainTone {
    /// Solid fill carrying `AccentText` foreground.
    pub solid: SemanticColor,
    /// Soft translucent/pastel plate carrying `ink` foreground.
    pub soft: SemanticColor,
    /// Legible foreground ink on `surface` and `soft`.
    pub ink: SemanticColor,
}

/// Returns the Halo palette for `mode`.
#[must_use]
pub(crate) const fn palette(mode: ThemeAppearance) -> SemanticPalette {
    match mode {
        ThemeAppearance::Dark => DARK_PALETTE,
        ThemeAppearance::Light | ThemeAppearance::Custom => LIGHT_PALETTE,
    }
}

/// Converts a `SemanticColor` to `[r, g, b, a]` for clear colors or literal paints.
#[must_use]
pub(crate) const fn rgba(color: SemanticColor) -> [f32; 4] {
    [color.r, color.g, color.b, color.a]
}

/// Converts a `SemanticColor` to a NanaUI literal [`nana_ui::runtime::rich::PaintColor`].
#[must_use]
pub(crate) const fn paint_color(color: SemanticColor) -> nana_ui::runtime::rich::PaintColor {
    nana_ui::runtime::rich::PaintColor::Srgb { rgba: rgba(color) }
}

/// Converts an `[r, g, b, a]` array to a NanaUI literal [`nana_ui::runtime::rich::PaintColor`].
#[must_use]
pub(crate) const fn paint_rgba(rgba: [f32; 4]) -> nana_ui::runtime::rich::PaintColor {
    nana_ui::runtime::rich::PaintColor::Srgb { rgba }
}

/// Resolves the functional domain tone for `domain` in `mode`.
/// When `colorful` is `false` (纯色模式), every domain unifies onto Halo's primary sky/mist blue.
#[must_use]
pub(crate) const fn domain_tone(
    domain: AninekoDomain,
    mode: ThemeAppearance,
    colorful: bool,
) -> DomainTone {
    let dark = matches!(mode, ThemeAppearance::Dark);
    let pal = palette(mode);
    if !colorful {
        return DomainTone {
            solid: pal.accent,
            soft: pal.selected,
            ink: pal.accent_on_soft,
        };
    }

    match (domain, dark) {
        // 我的追番: Sky Blue (Halo Accent family)
        (AninekoDomain::Tracking, false) => DomainTone {
            solid: SemanticColor::rgb8(8, 118, 208),
            soft: SemanticColor::rgb8(211, 236, 253),
            ink: SemanticColor::rgb8(9, 80, 142),
        },
        (AninekoDomain::Tracking, true) => DomainTone {
            solid: SemanticColor::rgb8(151, 183, 215),
            soft: SemanticColor::rgb8(42, 55, 69),
            ink: SemanticColor::rgb8(187, 215, 248),
        },
        // 找番: Lavender / Iris Violet (NanaLive Scene hue)
        (AninekoDomain::Discover, false) => DomainTone {
            solid: SemanticColor::rgb8(130, 104, 175),
            soft: SemanticColor::rgb8(243, 236, 255),
            ink: SemanticColor::rgb8(100, 78, 137),
        },
        (AninekoDomain::Discover, true) => DomainTone {
            solid: SemanticColor::rgb8(197, 179, 232),
            soft: SemanticColor::rgb8(56, 50, 67),
            ink: SemanticColor::rgb8(217, 205, 244),
        },
        // 缓存: Emerald / Teal (NanaLive Tracking hue)
        (AninekoDomain::Cache, false) => DomainTone {
            solid: SemanticColor::rgb8(0, 130, 131),
            soft: SemanticColor::rgb8(220, 246, 246),
            ink: SemanticColor::rgb8(0, 99, 99),
        },
        (AninekoDomain::Cache, true) => DomainTone {
            solid: SemanticColor::rgb8(130, 205, 205),
            soft: SemanticColor::rgb8(34, 58, 58),
            ink: SemanticColor::rgb8(170, 224, 223),
        },
        // 设置: Neutral Muted
        (AninekoDomain::Settings, false) => DomainTone {
            solid: SemanticColor::rgb8(70, 92, 121),
            soft: SemanticColor::rgb8(228, 238, 247),
            ink: SemanticColor::rgb8(70, 92, 121),
        },
        (AninekoDomain::Settings, true) => DomainTone {
            solid: SemanticColor::rgb8(181, 190, 203),
            soft: SemanticColor::rgb8(50, 57, 68),
            ink: SemanticColor::rgb8(181, 190, 203),
        },
    }
}

/// Halo radius ladder and desktop control metrics (`md = 12px`, `lg = 16px`, `xl = 20px`, `xxl = 24px`).
#[must_use]
pub(crate) fn halo_metrics() -> ThemeMetrics {
    let mut metrics = ThemeMetrics {
        compact_control_padding_x: 10.0,
        control_padding_x: 14.0,
        large_control_padding_x: 18.0,
        field_padding_x: 12.0,
        icon_button_size: 30.0,
        radius_xs: 3.0,
        radius_sm: 7.0,
        radius_md: DEFAULT_RADIUS,
        radius_lg: 16.0,
        radius_xl: 20.0,
        radius_xxl: 24.0,
        ..ThemeMetrics::default()
    };
    metrics.scrollbar.thickness = 12.0;
    metrics.scrollbar.track_inset = 2.0;
    metrics.scrollbar.thumb_thickness = 6.0;
    metrics.scrollbar.thumb_active_thickness = 8.0;
    metrics
}

fn apply_typography(definition: &mut ThemeDefinition) {
    definition.typography.section = TYPOGRAPHY_SECTION;
    definition.typography.heading = TYPOGRAPHY_HEADING;
    definition.typography.title = TYPOGRAPHY_TITLE;
    definition.typography.display = TYPOGRAPHY_DISPLAY;
}

fn apply_elevation(definition: &mut ThemeDefinition) {
    let (sy, sb, ss) = SURFACE_ELEVATION;
    definition.effects.surface.offset_y = sy;
    definition.effects.surface.blur_radius = sb;
    definition.effects.surface.spread_radius = ss;

    let (oy, ob, os) = OVERLAY_ELEVATION;
    definition.effects.overlay.offset_y = oy;
    definition.effects.overlay.blur_radius = ob;
    definition.effects.overlay.spread_radius = os;
}

/// Halo two-step blue button ladder:
/// - `Primary`: solid sky-blue / mist-blue pill (`AccentText` on `Accent`).
/// - `Subtle`: soft sky-blue / tinted pill (`AccentOnSoft` on `Selected`).
/// - `Selected`: deeper solid accent pill (`AccentText` on `AccentStrong`).
fn apply_buttons(definition: &mut ThemeDefinition) {
    let mut recipe = definition.components.button;
    for (kind, foreground, background, border, hovered, pressed) in [
        (
            ButtonKind::Primary,
            Role::AccentText,
            Role::Accent,
            None,
            Role::AccentStrong,
            Role::AccentOnSoft,
        ),
        (
            ButtonKind::Subtle,
            Role::AccentOnSoft,
            Role::Selected,
            None,
            Role::SelectedHover,
            Role::SelectedPressed,
        ),
        (
            ButtonKind::Selected,
            Role::AccentText,
            Role::AccentStrong,
            None,
            Role::Accent,
            Role::AccentOnSoft,
        ),
    ] {
        let mut variant = recipe.variant(kind);
        variant.foreground = Some(foreground);
        variant.background = Some(Some(background));
        variant.border = Some(border);
        variant.hovered_background = Some(hovered);
        variant.pressed_background = Some(pressed);
        recipe = recipe.with(kind, variant);
    }
    definition.components.button = recipe;
}

fn apply_scrollbar(mode: ThemeAppearance, definition: ThemeDefinition) -> ThemeDefinition {
    let built_in = definition
        .components
        .scrollbar
        .unwrap_or(ScrollbarRecipe::DEFAULT);
    let recipe = match mode {
        ThemeAppearance::Dark => ScrollbarRecipe {
            thumb: SemanticColorMix::alpha(Role::Text, 0.78),
            thumb_hot: SemanticColorMix::alpha(Role::Text, 0.92),
            thumb_active: SemanticColorMix::role(Role::Text),
            thumb_border: Some(SemanticColorMix::alpha(Role::Background, 0.42)),
            thumb_border_hot: Some(SemanticColorMix::alpha(Role::Background, 0.55)),
            track: Some(SemanticColorMix::alpha(Role::Text, 0.04)),
            track_resident: Some(SemanticColorMix::alpha(Role::Text, 0.04)),
            track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.08)),
            media_track: Some(SemanticColorMix::alpha(Role::Text, 0.06)),
            media_track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.11)),
            track_border: Some(SemanticColorMix::alpha(Role::Background, 0.28)),
            ..built_in
        },
        ThemeAppearance::Light | ThemeAppearance::Custom => ScrollbarRecipe {
            thumb: SemanticColorMix::role(Role::Surface),
            thumb_hot: SemanticColorMix::role(Role::Surface),
            thumb_active: SemanticColorMix::role(Role::Surface),
            thumb_border: Some(SemanticColorMix::alpha(Role::Text, 0.65)),
            thumb_border_hot: Some(SemanticColorMix::alpha(Role::Text, 0.80)),
            track: Some(SemanticColorMix::alpha(Role::Text, 0.10)),
            track_resident: Some(SemanticColorMix::alpha(Role::Text, 0.10)),
            track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.18)),
            media_track: Some(SemanticColorMix::alpha(Role::Surface, 0.07)),
            media_track_hot: Some(SemanticColorMix::alpha(Role::Surface, 0.13)),
            track_border: Some(SemanticColorMix::alpha(Role::Text, 0.12)),
            ..built_in
        },
    };
    definition.with_scrollbar(recipe)
}

fn apply_toasts(definition: &mut ThemeDefinition) {
    use nana_ui::icons_tabler::{ALERT_CIRCLE, ALERT_TRIANGLE, CIRCLE_CHECK, INFO_CIRCLE};
    let built_in = definition.components.toast.unwrap_or(ToastRecipe::DEFAULT);
    definition.components.toast = Some(ToastRecipe {
        radius: RadiusTier::Xl,
        background: Role::Surface,
        border: Some(Role::BorderSoft),
        elevation: Some(ElevationRole::Surface),
        padding: DialogInsets::symmetric(space::LG, space::XL),
        gap: space::LG,
        indicator: ToastIndicator::Glyph {
            size: 18.0,
            glyphs: ToastGlyphs {
                info: INFO_CIRCLE,
                success: CIRCLE_CHECK,
                warning: ALERT_TRIANGLE,
                danger: ALERT_CIRCLE,
            },
        },
        title: RecipeText::from_role(TypeRole::Body).with_text_weight(TextWeight::Medium),
        title_max_lines: 2,
        description: RecipeText::from_role(TypeRole::Meta),
        description_max_lines: 3,
        copy_gap: space::XXS,
        progress: ToastProgressRecipe {
            height: 3.0,
            track: Role::Hover,
            fill: Role::Accent,
            top_gap: space::MD,
            show_percent: true,
            percent: RecipeText::from_role(TypeRole::Meta).with_text_weight(TextWeight::Medium),
            percent_role: Role::Accent,
            min_width: 260.0,
        },
        action_kind: ButtonKind::Subtle,
        control_radius: RadiusTier::Full,
        stack_gap: space::MD,
        ..built_in
    });
}

/// Builds Anineko's complete Halo [`ThemeDefinition`] for `mode`.
#[must_use]
pub(crate) fn halo_definition(mode: ThemeAppearance) -> ThemeDefinition {
    let id = match mode {
        ThemeAppearance::Dark => ThemeId::new("anineko.halo.dark"),
        ThemeAppearance::Light | ThemeAppearance::Custom => ThemeId::new("anineko.halo.light"),
    };
    let mut def = apply_scrollbar(
        mode,
        mode.definition()
            .with_id(id)
            .with_palette(palette(mode))
            .with_metrics(halo_metrics())
            .with_shape(SHAPE),
    );
    apply_typography(&mut def);
    apply_elevation(&mut def);
    apply_buttons(&mut def);
    apply_toasts(&mut def);
    def.effects.modal_scrim = match mode {
        ThemeAppearance::Dark => SemanticColor::rgba8(0, 0, 0, 0.50),
        ThemeAppearance::Light | ThemeAppearance::Custom => SemanticColor::rgba8(27, 47, 75, 0.30),
    };
    def.bump()
}

/// Compiles Anineko's Halo [`CompiledTheme`] for `mode`.
#[must_use]
pub(crate) fn compile_halo_theme(mode: ThemeAppearance) -> Arc<CompiledTheme> {
    halo_definition(mode)
        .compile()
        .map(Arc::new)
        .unwrap_or_else(|_| nana_ui::builtin_theme_arc(mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halo_definitions_compile_cleanly_in_both_modes() {
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let compiled = halo_definition(mode).compile().expect("halo compiles");
            assert_eq!(compiled.recipes().shape(), SHAPE);
            assert_eq!(compiled.style_model().metrics.radius_md, DEFAULT_RADIUS);
            assert_eq!(compiled.style_model().metrics.radius_lg, 16.0);
        }
    }

    #[test]
    fn palettes_land_on_correct_side_of_shadow_threshold() {
        assert!(palette(ThemeAppearance::Light).background.r > 0.5);
        assert!(palette(ThemeAppearance::Dark).background.r <= 0.5);
    }

    #[test]
    fn monochrome_mode_unifies_domain_tones_to_accent() {
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let pal = palette(mode);
            for domain in [
                AninekoDomain::Tracking,
                AninekoDomain::Discover,
                AninekoDomain::Cache,
                AninekoDomain::Settings,
            ] {
                let tone = domain_tone(domain, mode, false);
                assert_eq!(tone.solid, pal.accent);
                assert_eq!(tone.soft, pal.selected);
            }
        }
    }
}
