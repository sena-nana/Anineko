//! Anineko's native NanaDesign system — fusing Windows Fluent 2 restraint with
//! NanaLive「光环 Halo」palette and tactile capsule touchpoints.
//!
//! - **Light Mode**: crisp white surfaces (`#FFFFFF`) over a pale sky wash (`#EAF4FB`),
//!   soft sky-tinted header/sidebar (`#F3F9FD`), deep indigo-navy typography (`#1B2F4B`),
//!   and calibrated sky blue accents (`#0876D0`).
//! - **Dark Mode**: calm graphite-slate canvas (`#13151A`), layered slate panels
//!   (`#1C1F26` / `#22262E`), crisp mist ink (`#E7EBF1`), and low-chroma mist blue
//!   accents (`#97B7D7`) with deep slate ink (`#18212D`) on solid primary buttons.
//! - **Squircle & Fluent Ladder**: `CornerShape::SQUIRCLE` across all GPU-rendered
//!   surfaces; `Xs` (`3px`), `Sm` (`6px`), `Md` (`8px`), `Lg` (`12px`), `Xl` (`16px`),
//!   `Xxl` (`20px`), paired with `RadiusTier::Full` capsule touchpoints for buttons,
//!   icon buttons, and tags.
//! - **Restrained Button & Scrollbar Recipes**: solid `Primary` (`AccentText` on `Accent`)
//!   paired with neutral `Subtle` (`Text` on `Hover`/`Background` + `BorderSoft`) and soft
//!   `Selected` (`AccentOnSoft` on `Selected`), plus Halo's thin neutral scrollbar.

use std::sync::Arc;

use anineko_core::WindowMaterialPreference;
use nana_ui::runtime::{Easing, SemanticColorRole as Role};
use nana_ui::theme::{
    CornerShape, DialogInsets, DialogMotion, DialogRecipe, DialogTransition, ElevationRole,
    RadiusTier, RecipeText, ScrollbarRecipe, SemanticColor, SemanticColorMix, SemanticPalette,
    ShapeRecipe, TextWeight, ThemeDefinition, ThemeId, ToastGlyphs, ToastIndicator, ToastMotion,
    ToastProgressRecipe, ToastRecipe, TypeRole, space,
};
use nana_ui::{ButtonKind, CompiledTheme, ThemeAppearance, ThemeAppearanceExt, ThemeMetrics};

/// Spring-settle curve borrowed from NanaLive for tactile hovers, dialogs, and transitions.
pub(crate) const NANA_SETTLE: Easing = Easing::CubicBezier([0.22, 1.3, 0.36, 1.0]);
/// Slightly crisper spring-settle curve for small interactive pills and sidebar items.
pub(crate) const NANA_SNAPPY: Easing = Easing::CubicBezier([0.22, 1.18, 0.36, 1.0]);

/// Default medium corner radius for fields, selects, segmented controls, and rows (`11px`).
pub(crate) const DEFAULT_RADIUS_MD: f32 = 11.0;
/// Large corner radius for posters and surface panels (`14px`).
pub(crate) const DEFAULT_RADIUS_LG: f32 = 14.0;
/// Gentle superellipse corner curvature (`1.35`) preserving circular pills & dots alongside
/// soft Nana-series surface corners.
pub(crate) const CORNER_SHAPE: CornerShape = CornerShape::Superellipse(1.35);

/// Subtle surface shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const SURFACE_ELEVATION: (f32, f32, f32) = (4.0, 16.0, -6.0);
/// Overlay / dialog shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const OVERLAY_ELEVATION: (f32, f32, f32) = (10.0, 28.0, -4.0);

/// Typography heading scale.
pub(crate) const TYPOGRAPHY_SECTION: f32 = 15.0;
pub(crate) const TYPOGRAPHY_HEADING: f32 = 18.0;
pub(crate) const TYPOGRAPHY_TITLE: f32 = 21.0;
pub(crate) const TYPOGRAPHY_DISPLAY: f32 = 24.0;

/// Bright ice-sky blue wash base for Light Mode translucent accents.
const SKY_BLUE_LIGHT: (u8, u8, u8) = (22, 148, 248);
/// Luminous ice-sky blue wash base for Dark Mode translucent accents.
const ICE_SKY_DARK: (u8, u8, u8) = (116, 188, 255);

/// Light Mode: crisp neutral off-white workspace + bright clear sky-blue + youthful Mint/Gold/Sakura accents.
pub(crate) const LIGHT_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(247, 248, 250), // #F7F8FA
    surface: SemanticColor::rgb8(255, 255, 255),    // #FFFFFF
    raised: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    subtle: SemanticColor::rgb8(240, 242, 245),     // #F0F2F5
    header: SemanticColor::rgb8(239, 243, 248),     // #EFF3F8
    hover: SemanticColor::rgb8(235, 239, 244),      // #EBEFF4
    active: SemanticColor::rgb8(223, 229, 236),     // #DFE5EC
    selected: SemanticColor::rgb8(222, 240, 255),   // #DEF0FF
    selected_hover: SemanticColor::rgb8(202, 230, 255),
    selected_pressed: SemanticColor::rgb8(180, 218, 252),
    border: SemanticColor::rgb8(213, 220, 229),      // #D5DCE5
    border_soft: SemanticColor::rgb8(228, 232, 238), // #E4E8EE
    border_strong: SemanticColor::rgb8(178, 190, 203),
    text: SemanticColor::rgb8(26, 36, 51),    // #1A2433
    muted: SemanticColor::rgb8(82, 96, 113),  // #526071
    faint: SemanticColor::rgb8(133, 146, 163), // #8592A3
    accent: SemanticColor::rgb8(11, 118, 214), // #0B76D6
    accent_strong: SemanticColor::rgb8(8, 98, 186), // #0862BA
    accent_soft: SemanticColor::rgba8(SKY_BLUE_LIGHT.0, SKY_BLUE_LIGHT.1, SKY_BLUE_LIGHT.2, 0.12),
    accent_soft_hover: SemanticColor::rgba8(
        SKY_BLUE_LIGHT.0,
        SKY_BLUE_LIGHT.1,
        SKY_BLUE_LIGHT.2,
        0.20,
    ),
    accent_soft_pressed: SemanticColor::rgba8(
        SKY_BLUE_LIGHT.0,
        SKY_BLUE_LIGHT.1,
        SKY_BLUE_LIGHT.2,
        0.29,
    ),
    accent_on_soft: SemanticColor::rgb8(9, 82, 152), // #095298
    accent_text: SemanticColor::rgb8(255, 255, 255), // #FFFFFF
    focus_surface: SemanticColor::rgba8(8, 98, 186, 0.95),
    focus_border: SemanticColor::rgb8(8, 98, 186),
    focus_text: SemanticColor::rgb8(255, 255, 255),
    highlight: SemanticColor::rgb8(24, 162, 224),
    highlight_hover: SemanticColor::rgb8(14, 144, 206),
    highlight_pressed: SemanticColor::rgb8(10, 126, 184),
    highlight_text: SemanticColor::rgb8(255, 255, 255),
    success: SemanticColor::rgb8(11, 143, 106), // #0B8F6A (fresh mint)
    warning: SemanticColor::rgb8(204, 134, 0),  // #CC8600 (honey gold)
    danger: SemanticColor::rgb8(224, 62, 102),  // #E03E66 (sakura rose)
};

/// Dark Mode: neutral deep graphite workspace + luminous ice-sky `#74BCFF` + Mint/Gold/Sakura accents.
pub(crate) const DARK_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(20, 21, 25), // #141519
    surface: SemanticColor::rgb8(30, 32, 38),    // #1E2026
    raised: SemanticColor::rgb8(30, 32, 38),     // #1E2026
    subtle: SemanticColor::rgb8(25, 27, 32),     // #191B20
    header: SemanticColor::rgb8(24, 27, 33),     // #181B21
    hover: SemanticColor::rgb8(42, 45, 53),      // #2A2D35
    active: SemanticColor::rgb8(54, 58, 68),     // #363A44
    selected: SemanticColor::rgb8(32, 54, 78),   // #20364E
    selected_hover: SemanticColor::rgb8(40, 66, 95),
    selected_pressed: SemanticColor::rgb8(26, 45, 66),
    border: SemanticColor::rgb8(58, 63, 75),      // #3A3F4B
    border_soft: SemanticColor::rgb8(41, 45, 54),  // #292D36
    border_strong: SemanticColor::rgb8(85, 92, 107),
    text: SemanticColor::rgb8(232, 236, 241),  // #E8ECF1
    muted: SemanticColor::rgb8(167, 177, 190), // #A7B1BE
    faint: SemanticColor::rgb8(126, 136, 151), // #7E8897
    accent: SemanticColor::rgb8(116, 188, 255), // #74BCFF
    accent_strong: SemanticColor::rgb8(152, 208, 255), // #98D0FF
    accent_soft: SemanticColor::rgba8(ICE_SKY_DARK.0, ICE_SKY_DARK.1, ICE_SKY_DARK.2, 0.10),
    accent_soft_hover: SemanticColor::rgba8(
        ICE_SKY_DARK.0,
        ICE_SKY_DARK.1,
        ICE_SKY_DARK.2,
        0.16,
    ),
    accent_soft_pressed: SemanticColor::rgba8(
        ICE_SKY_DARK.0,
        ICE_SKY_DARK.1,
        ICE_SKY_DARK.2,
        0.22,
    ),
    accent_on_soft: SemanticColor::rgb8(174, 218, 255), // #AEDAFF
    accent_text: SemanticColor::rgb8(15, 29, 46),       // #0F1D2E
    focus_surface: SemanticColor::rgba8(116, 188, 255, 0.80),
    focus_border: SemanticColor::rgb8(116, 188, 255),
    focus_text: SemanticColor::rgb8(15, 29, 46),
    highlight: SemanticColor::rgb8(96, 198, 240),
    highlight_hover: SemanticColor::rgb8(124, 210, 246),
    highlight_pressed: SemanticColor::rgb8(72, 178, 224),
    highlight_text: SemanticColor::rgb8(15, 29, 46),
    success: SemanticColor::rgb8(82, 214, 174),  // #52D6AE (fresh mint)
    warning: SemanticColor::rgb8(250, 200, 74),  // #FAC84A (honey gold)
    danger: SemanticColor::rgb8(246, 126, 156),  // #F67E9C (sakura rose)
};

/// NanaDesign shape recipe: Halo tactile capsule touchpoints (`Full` for buttons, icon
/// buttons, tags) paired with Fluent 2 refined container corners (`Md` 8px for fields,
/// selects, segmented controls; `Sm` 6px for tabs, list/menu/radio/tree rows).
pub(crate) const SHAPE: ShapeRecipe = ShapeRecipe {
    button: RadiusTier::Full,
    icon_button: RadiusTier::Full,
    tag: RadiusTier::Full,
    field: RadiusTier::Md,
    select: RadiusTier::Md,
    list_item: RadiusTier::Sm,
    segmented: RadiusTier::Md,
    menu_row: RadiusTier::Sm,
    tab: RadiusTier::Sm,
    radio_row: RadiusTier::Sm,
    tree_row: RadiusTier::Sm,
};

/// Returns Anineko's NanaDesign palette for `mode`.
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

/// Returns a whisper-light mist-blue translucent tint for the unified L-frame chrome (titlebar +
/// sidebar) so real Windows 11 Mica/Acrylic shines directly through; returns `None` in Solid mode.
#[must_use]
pub(crate) const fn chrome_backdrop_paint(
    mode: ThemeAppearance,
    material: WindowMaterialPreference,
) -> Option<nana_ui::runtime::rich::PaintColor> {
    let color = match (mode, material) {
        (_, WindowMaterialPreference::Solid) => return None,
        (ThemeAppearance::Dark, WindowMaterialPreference::Mica) => {
            SemanticColor::rgba8(116, 188, 255, 0.04)
        }
        (ThemeAppearance::Dark, WindowMaterialPreference::Acrylic) => {
            SemanticColor::rgba8(22, 30, 42, 0.24)
        }
        (ThemeAppearance::Light | ThemeAppearance::Custom, WindowMaterialPreference::Mica) => {
            SemanticColor::rgba8(180, 218, 250, 0.08)
        }
        (ThemeAppearance::Light | ThemeAppearance::Custom, WindowMaterialPreference::Acrylic) => {
            SemanticColor::rgba8(224, 240, 253, 0.28)
        }
    };
    Some(paint_color(color))
}

/// Returns a high-luminance translucent glass layer for the primary workspace over Mica/Acrylic so
/// content pages transition seamlessly from the translucent L-frame without hard color seams;
/// returns `None` in Solid mode.
#[must_use]
pub(crate) const fn workspace_backdrop_paint(
    mode: ThemeAppearance,
    material: WindowMaterialPreference,
) -> Option<nana_ui::runtime::rich::PaintColor> {
    let color = match (mode, material) {
        (_, WindowMaterialPreference::Solid) => return None,
        (ThemeAppearance::Dark, WindowMaterialPreference::Mica | WindowMaterialPreference::Acrylic) => {
            SemanticColor::rgba8(20, 22, 27, 0.84)
        }
        (
            ThemeAppearance::Light | ThemeAppearance::Custom,
            WindowMaterialPreference::Mica | WindowMaterialPreference::Acrylic,
        ) => SemanticColor::rgba8(252, 253, 255, 0.82),
    };
    Some(paint_color(color))
}

/// Anineko `Superellipse(1.35)` radius ladder and desktop control metrics (`md = 11px`, `lg = 14px`).
#[must_use]
pub(crate) fn anineko_metrics() -> ThemeMetrics {
    let mut metrics = ThemeMetrics {
        compact_control_padding_x: 10.0,
        control_padding_x: 14.0,
        large_control_padding_x: 18.0,
        field_padding_x: 12.0,
        icon_button_size: 30.0,
        radius_xs: 3.0,
        radius_sm: 7.0,
        radius_md: DEFAULT_RADIUS_MD,
        radius_lg: DEFAULT_RADIUS_LG,
        radius_xl: 18.0,
        radius_xxl: 22.0,
        corner_shape: CORNER_SHAPE,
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

/// Restrained NanaDesign button ladder:
/// - `Primary`: solid Halo accent pill (`AccentText` on `Accent`).
/// - `Subtle`: calm neutral pill (`Text` on `Hover`/`Background` + `1px BorderSoft`).
/// - `Selected`: soft Halo selection pill (`AccentOnSoft` on `Selected` + `1px BorderSoft`).
fn apply_buttons(mode: ThemeAppearance, definition: &mut ThemeDefinition) {
    let mut recipe = definition.components.button;
    let (subtle_bg, subtle_hover, subtle_pressed) = match mode {
        ThemeAppearance::Dark => (Role::Hover, Role::Active, Role::Border),
        ThemeAppearance::Light | ThemeAppearance::Custom => {
            (Role::Background, Role::Hover, Role::Active)
        }
    };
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
            Role::Text,
            subtle_bg,
            Some(Role::BorderSoft),
            subtle_hover,
            subtle_pressed,
        ),
        (
            ButtonKind::Selected,
            Role::AccentOnSoft,
            Role::Selected,
            Some(Role::BorderSoft),
            Role::SelectedHover,
            Role::SelectedPressed,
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

/// Halo's thin neutral scrollbar: crisp white/mist thumb over a faint neutral track without
/// turning bright blue on hover.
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
            thumb_border: Some(SemanticColorMix::alpha(Role::Text, 0.78)),
            thumb_border_hot: Some(SemanticColorMix::alpha(Role::Text, 0.86)),
            track: Some(SemanticColorMix::alpha(Role::Text, 0.14)),
            track_resident: Some(SemanticColorMix::alpha(Role::Text, 0.14)),
            track_hot: Some(SemanticColorMix::alpha(Role::Text, 0.23)),
            media_track: Some(SemanticColorMix::alpha(Role::Surface, 0.07)),
            media_track_hot: Some(SemanticColorMix::alpha(Role::Surface, 0.13)),
            track_border: Some(SemanticColorMix::alpha(Role::Text, 0.16)),
            ..built_in
        },
    };
    definition.with_scrollbar(recipe)
}

fn apply_dialogs(definition: &mut ThemeDefinition) {
    let built_in = definition.components.dialog.unwrap_or(DialogRecipe::DEFAULT);
    definition.components.dialog = Some(DialogRecipe {
        radius: RadiusTier::Xl,
        motion: DialogMotion {
            scrim: DialogTransition::new(150, Easing::EaseOutCubic),
            card_fade: DialogTransition::new(170, Easing::EaseOutCubic),
            card_move: DialogTransition::new(220, NANA_SETTLE),
            enter_offset_y: -10.0,
            enter_scale: 0.96,
        },
        ..built_in
    });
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
        motion: ToastMotion {
            enter: DialogTransition::new(210, NANA_SETTLE),
            exit: DialogTransition::new(150, Easing::EaseOutCubic),
            enter_offset_y: 12.0,
            enter_scale: 0.96,
            change: DialogTransition::new(200, NANA_SETTLE),
            change_scale: 0.985,
            stack_move: DialogTransition::new(200, NANA_SNAPPY),
            ..ToastMotion::DEFAULT
        },
        stack_gap: space::MD,
        ..built_in
    });
}

/// Builds Anineko's complete NanaDesign [`ThemeDefinition`] for `mode`.
#[must_use]
pub(crate) fn anineko_definition(mode: ThemeAppearance) -> ThemeDefinition {
    let id = match mode {
        ThemeAppearance::Dark => ThemeId::new("anineko.nanadesign.dark"),
        ThemeAppearance::Light | ThemeAppearance::Custom => {
            ThemeId::new("anineko.nanadesign.light")
        }
    };
    let mut def = apply_scrollbar(
        mode,
        mode.definition()
            .with_id(id)
            .with_palette(palette(mode))
            .with_metrics(anineko_metrics())
            .with_shape(SHAPE),
    );
    def.motion.hover_color_ms = 120;
    def.motion.emphasized_easing = NANA_SETTLE;
    apply_typography(&mut def);
    apply_elevation(&mut def);
    apply_buttons(mode, &mut def);
    apply_dialogs(&mut def);
    apply_toasts(&mut def);
    def.effects.modal_scrim = match mode {
        ThemeAppearance::Dark => SemanticColor::rgba8(0, 0, 0, 0.50),
        ThemeAppearance::Light | ThemeAppearance::Custom => SemanticColor::rgba8(27, 47, 75, 0.30),
    };
    def.bump()
}

/// Compiles Anineko's NanaDesign [`CompiledTheme`] for `mode`.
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

    fn luminance(color: SemanticColor) -> f32 {
        fn ch(v: f32) -> f32 {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * ch(color.r) + 0.7152 * ch(color.g) + 0.0722 * ch(color.b)
    }

    fn contrast(a: SemanticColor, b: SemanticColor) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn anineko_definitions_compile_cleanly_in_both_modes() {
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let compiled = anineko_definition(mode)
                .compile()
                .expect("anineko nanadesign theme compiles");
            assert_eq!(compiled.recipes().shape(), SHAPE);
            assert_eq!(compiled.style_model().metrics.radius_md, DEFAULT_RADIUS_MD);
            assert_eq!(compiled.style_model().metrics.radius_lg, DEFAULT_RADIUS_LG);
            assert_eq!(
                compiled.style_model().metrics.corner_shape,
                CORNER_SHAPE
            );
        }
    }

    #[test]
    fn palettes_match_nanadesign_halo_wcag_and_popup_sniff() {
        let light = palette(ThemeAppearance::Light);
        let dark = palette(ThemeAppearance::Dark);
        assert!(light.background.r > 0.5);
        assert!(dark.background.r <= 0.5);

        for p in [light, dark] {
            assert!(contrast(p.text, p.background) >= 4.5);
            assert!(contrast(p.text, p.surface) >= 4.5);
            assert!(contrast(p.muted, p.surface) >= 4.5);
            assert!(contrast(p.accent_text, p.accent) >= 4.5);
            assert!(contrast(p.accent_on_soft, p.selected) >= 4.5);
        }
    }
}
