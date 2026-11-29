//! Anineko's native Fresh Cyan-Mint Capsule design system.
//!
//! - **Light Mode**: crisp clean white surfaces (`#FFFFFF`) over a refreshing mist canvas
//!   (`#F6F9F9`), soft mint-tinted sidebar/rows (`#EDF4F4`), deep teal-slate typography
//!   (`#132A2E`), and vibrant fresh cyan-teal accents (`#0AA5A8`).
//! - **Dark Mode**: clean charcoal-slate canvas (`#121517`), softly layered slate panels
//!   (`#181C1F` / `#1F2529`), crisp pale-mint ink (`#EAF2F3`), and luminous mint-cyan
//!   accents (`#2DD4BF`) with deep teal ink (`#0B2222`) on solid capsules.
//! - **Lively Capsule Shape Language**: full pills (`RadiusTier::Full`) for buttons,
//!   icon buttons, tags, active navigation items, and tabs; `Md` (`11px`) for fields and
//!   rows; `Lg` (`15px`) for anime posters and surface panels.
//! - **Two-Step Cyan-Mint Button Ladder**: solid `Primary` (`AccentText` on `Accent`) paired
//!   with soft mint-tinted `Subtle` (`AccentOnSoft` on `Selected`).
//! - **Lively Semantic Accents**: warm amber `#F59E0B` (ratings / downloading), mint green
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

/// Fresh cyan-teal wash base for Light Mode translucent accents (`#0AA5A8`).
const CYAN_TEAL_LIGHT: (u8, u8, u8) = (10, 165, 168);
/// Luminous mint-cyan wash base for Dark Mode translucent accents (`#2DD4BF`).
const MINT_CYAN_DARK: (u8, u8, u8) = (45, 212, 191);

/// Light Mode: crisp clean white + refreshing cyan-mint.
pub(crate) const LIGHT_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(246, 249, 249), // #F6F9F9
    surface: SemanticColor::rgb8(255, 255, 255),    // #FFFFFF
    raised: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    subtle: SemanticColor::rgb8(237, 244, 244),     // #EDF4F4
    header: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    hover: SemanticColor::rgb8(226, 240, 240),      // #E2F0F0
    active: SemanticColor::rgb8(205, 231, 231),     // #CDE7E7
    selected: SemanticColor::rgb8(212, 243, 242),   // #D4F3F2
    selected_hover: SemanticColor::rgb8(190, 236, 235),
    selected_pressed: SemanticColor::rgb8(164, 227, 225),
    border: SemanticColor::rgb8(198, 221, 221), // #C6DDDD
    border_soft: SemanticColor::rgb8(220, 234, 234), // #DCEAEA
    border_strong: SemanticColor::rgb8(154, 194, 196),
    text: SemanticColor::rgb8(19, 42, 46),           // #132A2E
    muted: SemanticColor::rgb8(78, 107, 112),        // #4E6B70
    faint: SemanticColor::rgb8(130, 159, 164),       // #829FA4
    accent: SemanticColor::rgb8(10, 165, 168),       // #0AA5A8
    accent_strong: SemanticColor::rgb8(8, 137, 140), // #08898C
    accent_soft: SemanticColor::rgba8(
        CYAN_TEAL_LIGHT.0,
        CYAN_TEAL_LIGHT.1,
        CYAN_TEAL_LIGHT.2,
        0.12,
    ),
    accent_soft_hover: SemanticColor::rgba8(
        CYAN_TEAL_LIGHT.0,
        CYAN_TEAL_LIGHT.1,
        CYAN_TEAL_LIGHT.2,
        0.20,
    ),
    accent_soft_pressed: SemanticColor::rgba8(
        CYAN_TEAL_LIGHT.0,
        CYAN_TEAL_LIGHT.1,
        CYAN_TEAL_LIGHT.2,
        0.28,
    ),
    accent_on_soft: SemanticColor::rgb8(7, 108, 110), // #076C6E
    accent_text: SemanticColor::rgb8(255, 255, 255),  // #FFFFFF
    focus_surface: SemanticColor::rgba8(8, 137, 140, 0.94),
    focus_border: SemanticColor::rgb8(8, 137, 140),
    focus_text: SemanticColor::rgb8(255, 255, 255),
    highlight: SemanticColor::rgb8(10, 165, 168),
    highlight_hover: SemanticColor::rgb8(8, 137, 140),
    highlight_pressed: SemanticColor::rgb8(7, 108, 110),
    highlight_text: SemanticColor::rgb8(255, 255, 255),
    success: SemanticColor::rgb8(16, 185, 129), // #10B981
    warning: SemanticColor::rgb8(245, 158, 11), // #F59E0B
    danger: SemanticColor::rgb8(229, 72, 109),  // #E5486D
};

/// Dark Mode: clean charcoal-slate + luminous mint-cyan.
pub(crate) const DARK_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(18, 21, 23), // #121517
    surface: SemanticColor::rgb8(31, 37, 41),    // #1F2529
    raised: SemanticColor::rgb8(31, 37, 41),     // #1F2529
    subtle: SemanticColor::rgb8(24, 28, 31),     // #181C1F
    header: SemanticColor::rgb8(24, 28, 31),     // #181C1F
    hover: SemanticColor::rgb8(39, 48, 53),      // #273035
    active: SemanticColor::rgb8(49, 61, 68),     // #313D44
    selected: SemanticColor::rgb8(27, 59, 59),   // #1B3B3B
    selected_hover: SemanticColor::rgb8(34, 73, 73),
    selected_pressed: SemanticColor::rgb8(22, 49, 49),
    border: SemanticColor::rgb8(59, 71, 78),      // #3B474E
    border_soft: SemanticColor::rgb8(42, 51, 56), // #2A3338
    border_strong: SemanticColor::rgb8(81, 98, 108),
    text: SemanticColor::rgb8(234, 242, 243),  // #EAF2F3
    muted: SemanticColor::rgb8(154, 176, 181), // #9AB0B5
    faint: SemanticColor::rgb8(109, 131, 137), // #6D8389
    accent: SemanticColor::rgb8(45, 212, 191), // #2DD4BF
    accent_strong: SemanticColor::rgb8(94, 234, 212), // #5EEAD4
    accent_soft: SemanticColor::rgba8(MINT_CYAN_DARK.0, MINT_CYAN_DARK.1, MINT_CYAN_DARK.2, 0.14),
    accent_soft_hover: SemanticColor::rgba8(
        MINT_CYAN_DARK.0,
        MINT_CYAN_DARK.1,
        MINT_CYAN_DARK.2,
        0.22,
    ),
    accent_soft_pressed: SemanticColor::rgba8(
        MINT_CYAN_DARK.0,
        MINT_CYAN_DARK.1,
        MINT_CYAN_DARK.2,
        0.30,
    ),
    accent_on_soft: SemanticColor::rgb8(124, 242, 227), // #7CF2E3
    accent_text: SemanticColor::rgb8(11, 34, 34),       // #0B2222
    focus_surface: SemanticColor::rgba8(45, 212, 191, 0.85),
    focus_border: SemanticColor::rgb8(45, 212, 191),
    focus_text: SemanticColor::rgb8(11, 34, 34),
    highlight: SemanticColor::rgb8(45, 212, 191),
    highlight_hover: SemanticColor::rgb8(94, 234, 212),
    highlight_pressed: SemanticColor::rgb8(20, 184, 166),
    highlight_text: SemanticColor::rgb8(11, 34, 34),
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

/// Returns Anineko's cyan-mint palette for `mode`.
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

/// Two-step cyan-mint button ladder:
/// - `Primary`: solid cyan-mint pill (`AccentText` on `Accent`).
/// - `Subtle`: soft mint-tinted pill (`AccentOnSoft` on `Selected`).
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

/// Builds Anineko's complete cyan-mint [`ThemeDefinition`] for `mode`.
#[must_use]
pub(crate) fn anineko_definition(mode: ThemeAppearance) -> ThemeDefinition {
    let id = match mode {
        ThemeAppearance::Dark => ThemeId::new("anineko.mint.dark"),
        ThemeAppearance::Light | ThemeAppearance::Custom => ThemeId::new("anineko.mint.light"),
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
        ThemeAppearance::Light | ThemeAppearance::Custom => SemanticColor::rgba8(19, 42, 46, 0.28),
    };
    def.bump()
}

/// Compiles Anineko's cyan-mint [`CompiledTheme`] for `mode`.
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
                .expect("anineko mint theme compiles");
            assert_eq!(compiled.recipes().shape(), SHAPE);
            assert_eq!(compiled.style_model().metrics.radius_md, DEFAULT_RADIUS_MD);
            assert_eq!(compiled.style_model().metrics.radius_lg, DEFAULT_RADIUS_LG);
        }
    }

    #[test]
    fn palettes_match_anineko_cyan_mint_identity() {
        let light = palette(ThemeAppearance::Light);
        let dark = palette(ThemeAppearance::Dark);
        assert!(light.background.r > 0.9);
        assert!(dark.background.r < 0.1);
        // Light accent is cyan-teal (#0AA5A8): green & blue significantly stronger than red.
        assert!(light.accent.g > light.accent.r * 5.0);
        assert!(light.accent.b > light.accent.r * 5.0);
        // Dark accent is luminous mint-cyan (#2DD4BF).
        assert!(dark.accent.g > 0.8);
        assert!(dark.accent.b > 0.7);
    }
}
