//! Anineko's native Clear Azure Blue Capsule design system.
//!
//! - **Light Mode**: crisp clean white surfaces (`#FFFFFF`) over a clean mist canvas
//!   (`#F7F9FC`), soft azure-tinted sidebar/rows (`#EFF4FA`), deep slate-navy typography
//!   (`#152438`), and vibrant clear azure blue accents (`#2580F5`).
//! - **Dark Mode**: clean graphite-slate canvas (`#12151B`), softly layered slate panels
//!   (`#181C24` / `#1F2530`), crisp pale-sky ink (`#EDF2F8`), and luminous sky blue
//!   accents (`#5CA8FF`) with deep navy ink (`#0B1A2E`) on solid capsules.
//! - **Lively Capsule Shape Language**: full pills (`RadiusTier::Full`) for buttons,
//!   icon buttons, tags, active navigation items, and tabs; `Md` (`11px`) for fields and
//!   rows; `Lg` (`15px`) for anime posters and surface panels.
//! - **Two-Step Azure Blue Button Ladder**: solid `Primary` (`AccentText` on `Accent`) paired
//!   with soft azure-tinted `Subtle` (`AccentOnSoft` on `Selected`).
//! - **Lively Semantic Accents**: warm amber `#F59E0B` (ratings / downloading), emerald green
//!   `#10B981` (watched / cached / online), and coral rose `#E5486D` (danger).

use std::sync::Arc;

use nana_ui::runtime::SemanticColorRole as Role;
use nana_ui::theme::{
    DialogInsets, ElevationRole, RadiusTier, RecipeText, ScrollbarRecipe, SemanticColor,
    SemanticColorMix, SemanticPalette, ShapeRecipe, TextWeight, ThemeDefinition, ThemeId,
    ToastGlyphs, ToastIndicator, ToastProgressRecipe, ToastRecipe, TypeRole, space,
};
use nana_ui::{ButtonKind, CompiledTheme, ThemeAppearance, ThemeAppearanceExt, ThemeMetrics};

/// Default medium corner radius for fields, selects, segmented controls, and rows (`11px`).
pub(crate) const DEFAULT_RADIUS_MD: f32 = 11.0;
/// Large corner radius for posters and surface panels (`15px`).
pub(crate) const DEFAULT_RADIUS_LG: f32 = 15.0;

/// Subtle surface shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const SURFACE_ELEVATION: (f32, f32, f32) = (4.0, 16.0, -6.0);
/// Overlay / dialog shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const OVERLAY_ELEVATION: (f32, f32, f32) = (10.0, 28.0, -4.0);

/// Typography heading scale.
pub(crate) const TYPOGRAPHY_SECTION: f32 = 15.0;
pub(crate) const TYPOGRAPHY_HEADING: f32 = 18.0;
pub(crate) const TYPOGRAPHY_TITLE: f32 = 21.0;
pub(crate) const TYPOGRAPHY_DISPLAY: f32 = 24.0;

/// Clear azure blue wash base for Light Mode translucent accents (`#2580F5`).
const AZURE_LIGHT: (u8, u8, u8) = (37, 128, 245);
/// Luminous sky blue wash base for Dark Mode translucent accents (`#5CA8FF`).
const SKY_BLUE_DARK: (u8, u8, u8) = (92, 168, 255);

/// Light Mode: crisp clean white + clear azure blue.
pub(crate) const LIGHT_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(247, 249, 252), // #F7F9FC
    surface: SemanticColor::rgb8(255, 255, 255),    // #FFFFFF
    raised: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    subtle: SemanticColor::rgb8(239, 244, 250),     // #EFF4FA
    header: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    hover: SemanticColor::rgb8(228, 238, 249),      // #E4EEF9
    active: SemanticColor::rgb8(207, 225, 247),     // #CFE1F7
    selected: SemanticColor::rgb8(220, 235, 255),   // #DCEBFF
    selected_hover: SemanticColor::rgb8(200, 224, 255),
    selected_pressed: SemanticColor::rgb8(176, 210, 255),
    border: SemanticColor::rgb8(200, 216, 236), // #C8D8EC
    border_soft: SemanticColor::rgb8(223, 232, 243), // #DFE8F3
    border_strong: SemanticColor::rgb8(166, 191, 224),
    text: SemanticColor::rgb8(21, 36, 56),            // #152438
    muted: SemanticColor::rgb8(82, 103, 128),         // #526780
    faint: SemanticColor::rgb8(135, 154, 178),        // #879AB2
    accent: SemanticColor::rgb8(37, 128, 245),        // #2580F5
    accent_strong: SemanticColor::rgb8(21, 101, 216), // #1565D8
    accent_soft: SemanticColor::rgba8(AZURE_LIGHT.0, AZURE_LIGHT.1, AZURE_LIGHT.2, 0.12),
    accent_soft_hover: SemanticColor::rgba8(AZURE_LIGHT.0, AZURE_LIGHT.1, AZURE_LIGHT.2, 0.20),
    accent_soft_pressed: SemanticColor::rgba8(AZURE_LIGHT.0, AZURE_LIGHT.1, AZURE_LIGHT.2, 0.28),
    accent_on_soft: SemanticColor::rgb8(18, 84, 181), // #1254B5
    accent_text: SemanticColor::rgb8(255, 255, 255),  // #FFFFFF
    focus_surface: SemanticColor::rgba8(21, 101, 216, 0.94),
    focus_border: SemanticColor::rgb8(21, 101, 216),
    focus_text: SemanticColor::rgb8(255, 255, 255),
    highlight: SemanticColor::rgb8(37, 128, 245),
    highlight_hover: SemanticColor::rgb8(21, 101, 216),
    highlight_pressed: SemanticColor::rgb8(18, 84, 181),
    highlight_text: SemanticColor::rgb8(255, 255, 255),
    success: SemanticColor::rgb8(16, 185, 129), // #10B981
    warning: SemanticColor::rgb8(245, 158, 11), // #F59E0B
    danger: SemanticColor::rgb8(229, 72, 109),  // #E5486D
};

/// Dark Mode: clean graphite-slate + luminous sky blue.
pub(crate) const DARK_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(18, 21, 27), // #12151B
    surface: SemanticColor::rgb8(31, 37, 48),    // #1F2530
    raised: SemanticColor::rgb8(31, 37, 48),     // #1F2530
    subtle: SemanticColor::rgb8(24, 28, 36),     // #181C24
    header: SemanticColor::rgb8(24, 28, 36),     // #181C24
    hover: SemanticColor::rgb8(38, 46, 60),      // #262E3C
    active: SemanticColor::rgb8(48, 59, 77),     // #303B4D
    selected: SemanticColor::rgb8(29, 53, 84),   // #1D3554
    selected_hover: SemanticColor::rgb8(36, 65, 102),
    selected_pressed: SemanticColor::rgb8(24, 44, 70),
    border: SemanticColor::rgb8(61, 73, 92),      // #3D495C
    border_soft: SemanticColor::rgb8(43, 52, 66), // #2B3442
    border_strong: SemanticColor::rgb8(83, 99, 124),
    text: SemanticColor::rgb8(237, 242, 248),  // #EDF2F8
    muted: SemanticColor::rgb8(155, 169, 188), // #9BA9BC
    faint: SemanticColor::rgb8(109, 124, 146), // #6D7C92
    accent: SemanticColor::rgb8(92, 168, 255), // #5CA8FF
    accent_strong: SemanticColor::rgb8(128, 188, 255), // #80BCFF
    accent_soft: SemanticColor::rgba8(SKY_BLUE_DARK.0, SKY_BLUE_DARK.1, SKY_BLUE_DARK.2, 0.14),
    accent_soft_hover: SemanticColor::rgba8(
        SKY_BLUE_DARK.0,
        SKY_BLUE_DARK.1,
        SKY_BLUE_DARK.2,
        0.22,
    ),
    accent_soft_pressed: SemanticColor::rgba8(
        SKY_BLUE_DARK.0,
        SKY_BLUE_DARK.1,
        SKY_BLUE_DARK.2,
        0.30,
    ),
    accent_on_soft: SemanticColor::rgb8(147, 197, 253), // #93C5FD
    accent_text: SemanticColor::rgb8(11, 26, 46),       // #0B1A2E
    focus_surface: SemanticColor::rgba8(92, 168, 255, 0.85),
    focus_border: SemanticColor::rgb8(92, 168, 255),
    focus_text: SemanticColor::rgb8(11, 26, 46),
    highlight: SemanticColor::rgb8(92, 168, 255),
    highlight_hover: SemanticColor::rgb8(128, 188, 255),
    highlight_pressed: SemanticColor::rgb8(59, 142, 245),
    highlight_text: SemanticColor::rgb8(11, 26, 46),
    success: SemanticColor::rgb8(16, 185, 129), // #10B981
    warning: SemanticColor::rgb8(245, 158, 11), // #F59E0B
    danger: SemanticColor::rgb8(229, 72, 109),  // #E5486D
};

/// Lively Capsule shape recipe: full pills for buttons, icon buttons, and tags;
/// `Md` (`11px`) for fields, selects, segmented controls, and tabs.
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

/// Returns Anineko's azure blue palette for `mode`.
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

/// Anineko radius ladder and desktop control metrics (`md = 11px`, `lg = 15px`, `xl = 18px`).
#[must_use]
pub(crate) fn anineko_metrics() -> ThemeMetrics {
    let mut metrics = ThemeMetrics {
        compact_control_padding_x: 10.0,
        control_padding_x: 14.0,
        large_control_padding_x: 18.0,
        field_padding_x: 12.0,
        icon_button_size: 30.0,
        radius_xs: 4.0,
        radius_sm: 7.0,
        radius_md: DEFAULT_RADIUS_MD,
        radius_lg: DEFAULT_RADIUS_LG,
        radius_xl: 18.0,
        radius_xxl: 22.0,
        ..ThemeMetrics::default()
    };
    metrics.scrollbar.thickness = 10.0;
    metrics.scrollbar.track_inset = 2.0;
    metrics.scrollbar.thumb_thickness = 5.0;
    metrics.scrollbar.thumb_active_thickness = 7.0;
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

/// Two-step azure blue button ladder:
/// - `Primary`: solid azure blue pill (`AccentText` on `Accent`).
/// - `Subtle`: soft azure-tinted pill (`AccentOnSoft` on `Selected`).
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
            thumb: SemanticColorMix::alpha(Role::Muted, 0.55),
            thumb_hot: SemanticColorMix::alpha(Role::Accent, 0.78),
            thumb_active: SemanticColorMix::role(Role::Accent),
            thumb_border: Some(SemanticColorMix::alpha(Role::Background, 0.40)),
            thumb_border_hot: Some(SemanticColorMix::alpha(Role::Background, 0.50)),
            track: Some(SemanticColorMix::alpha(Role::Text, 0.03)),
            track_resident: Some(SemanticColorMix::alpha(Role::Text, 0.03)),
            track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.07)),
            media_track: Some(SemanticColorMix::alpha(Role::Text, 0.05)),
            media_track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.10)),
            track_border: Some(SemanticColorMix::alpha(Role::Background, 0.20)),
            ..built_in
        },
        ThemeAppearance::Light | ThemeAppearance::Custom => ScrollbarRecipe {
            thumb: SemanticColorMix::alpha(Role::Muted, 0.40),
            thumb_hot: SemanticColorMix::alpha(Role::Accent, 0.72),
            thumb_active: SemanticColorMix::role(Role::AccentStrong),
            thumb_border: Some(SemanticColorMix::alpha(Role::Surface, 0.65)),
            thumb_border_hot: Some(SemanticColorMix::alpha(Role::Surface, 0.80)),
            track: Some(SemanticColorMix::alpha(Role::Text, 0.04)),
            track_resident: Some(SemanticColorMix::alpha(Role::Text, 0.04)),
            track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.08)),
            media_track: Some(SemanticColorMix::alpha(Role::Surface, 0.07)),
            media_track_hot: Some(SemanticColorMix::alpha(Role::Surface, 0.13)),
            track_border: Some(SemanticColorMix::alpha(Role::Text, 0.08)),
            ..built_in
        },
    };
    definition.with_scrollbar(recipe)
}

fn apply_toasts(definition: &mut ThemeDefinition) {
    use nana_ui::icons_tabler::{ALERT_CIRCLE, ALERT_TRIANGLE, CIRCLE_CHECK, INFO_CIRCLE};
    let built_in = definition.components.toast.unwrap_or(ToastRecipe::DEFAULT);
    definition.components.toast = Some(ToastRecipe {
        radius: RadiusTier::Lg,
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

/// Builds Anineko's complete clear azure blue [`ThemeDefinition`] for `mode`.
#[must_use]
pub(crate) fn anineko_definition(mode: ThemeAppearance) -> ThemeDefinition {
    let id = match mode {
        ThemeAppearance::Dark => ThemeId::new("anineko.azure.dark"),
        ThemeAppearance::Light | ThemeAppearance::Custom => ThemeId::new("anineko.azure.light"),
    };
    let mut def = apply_scrollbar(
        mode,
        mode.definition()
            .with_id(id)
            .with_palette(palette(mode))
            .with_metrics(anineko_metrics())
            .with_shape(SHAPE),
    );
    apply_typography(&mut def);
    apply_elevation(&mut def);
    apply_buttons(&mut def);
    apply_toasts(&mut def);
    def.effects.modal_scrim = match mode {
        ThemeAppearance::Dark => SemanticColor::rgba8(0, 0, 0, 0.54),
        ThemeAppearance::Light | ThemeAppearance::Custom => SemanticColor::rgba8(21, 36, 56, 0.28),
    };
    def.bump()
}

/// Compiles Anineko's clear azure blue [`CompiledTheme`] for `mode`.
#[must_use]
pub(crate) fn compile_anineko_theme(mode: ThemeAppearance) -> Arc<CompiledTheme> {
    anineko_definition(mode)
        .compile()
        .map(Arc::new)
        .unwrap_or_else(|_| nana_ui::builtin_theme_arc(mode))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anineko_definitions_compile_cleanly_in_both_modes() {
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let compiled = anineko_definition(mode)
                .compile()
                .expect("anineko azure theme compiles");
            assert_eq!(compiled.recipes().shape(), SHAPE);
            assert_eq!(compiled.style_model().metrics.radius_md, DEFAULT_RADIUS_MD);
            assert_eq!(compiled.style_model().metrics.radius_lg, DEFAULT_RADIUS_LG);
        }
    }

    #[test]
    fn palettes_match_anineko_azure_blue_identity() {
        let light = palette(ThemeAppearance::Light);
        let dark = palette(ThemeAppearance::Dark);
        assert!(light.background.r > 0.9);
        assert!(dark.background.r < 0.1);
        // Light accent is clear azure blue (#2580F5): blue dominant over green and red.
        assert!(light.accent.b > 0.9);
        assert!(light.accent.b > light.accent.g);
        assert!(light.accent.g > light.accent.r * 2.5);
        // Dark accent is luminous sky blue (#5CA8FF): blue dominant over green and red.
        assert!(dark.accent.b > 0.9);
        assert!(dark.accent.b > dark.accent.g);
        assert!(dark.accent.g > dark.accent.r * 1.5);
    }
}
