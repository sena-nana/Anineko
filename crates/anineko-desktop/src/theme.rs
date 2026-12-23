//! Anineko's native NanaDesign v3 system — Frameless Obsidian Cinema × NanaUI Refinement.
//!
//! - **Light Mode (Editorial Zinc Light)**: crisp `#FFFFFF` elevated cards over a `#FAFAFB`
//!   canvas, `#F4F4F6` subtle containers, `#E4E4EA` hairlines, deep `#09090B` ink, and WCAG AA
//!   calibrated sky-blue primary accents (`#0969C6`) + restrained neutral selections.
//! - **Dark Mode (Obsidian Cinema)**: deep `#09090B` canvas, flat `#111114` surfaces,
//!   `#18181C` raised controls, `#141418` subtle containers, `#FAFAFA` mist ink, and luminous
//!   ice-sky blue primary CTAs (`#74BCFF`).
//! - **Superellipse(1.35) & Refined Radius Ladder**: `Xs` (`3px`), `Sm` (`6px`), `Md` (`10px`),
//!   `Lg` (`12px`), `Xl` (`18px`), `Xxl` (`22px`), using crisp `RadiusTier::Sm` for buttons,
//!   inputs, tabs, and segmented controls via [`SHAPE`] (`ShapeRecipe`), reserving `RadiusTier::Full`
//!   strictly for semantic tags, status badges, and dots.
//! - **Restrained Button & Scrollbar Recipes**: brand sky-blue `Primary` (`AccentText` on
//!   `Accent`, max 1 CTA per view) paired with neutral `Subtle` (`Text` on `Raised`/`Surface` +
//!   `BorderSoft`) and soft `Selected` (`AccentOnSoft` on `Selected`), plus Halo's thin neutral scrollbar.

use std::sync::Arc;

use anineko_core::{ThemePreference, WindowMaterialPreference};
use nana_ui::runtime::{Easing, SemanticColorRole as Role};
use nana_ui::theme::{
    CornerShape, DialogDividerInset, DialogInsets, DialogMotion, DialogRecipe, DialogTransition,
    ElevationRole, RadiusTier, RecipeText, ScrollbarRecipe, SemanticColor, SemanticColorMix,
    SemanticPalette, ShapeRecipe, TextWeight, ThemeDefinition, ThemeId, ToastGlyphs,
    ToastIndicator, ToastMotion, ToastProgressRecipe, ToastRecipe, TypeRole, space,
};
use nana_ui::{ButtonKind, CompiledTheme, ThemeAppearance, ThemeAppearanceExt, ThemeMetrics};

/// Spring-settle curve borrowed from NanaLive for tactile hovers, dialogs, and transitions.
pub(crate) const NANA_SETTLE: Easing = Easing::CubicBezier([0.22, 1.3, 0.36, 1.0]);
/// Slightly crisper spring-settle curve for small interactive pills and sidebar items.
pub(crate) const NANA_SNAPPY: Easing = Easing::CubicBezier([0.22, 1.18, 0.36, 1.0]);

/// Default medium corner radius for list rows and small panels (`10px`).
pub(crate) const DEFAULT_RADIUS_MD: f32 = 10.0;
/// Large corner radius for posters and surface panels (`12px`).
pub(crate) const DEFAULT_RADIUS_LG: f32 = 12.0;
/// Gentle superellipse corner curvature (`1.35`) preserving circular pills & dots alongside
/// soft Nana-series surface corners.
pub(crate) const CORNER_SHAPE: CornerShape = CornerShape::Superellipse(1.35);

/// Subtle flat surface shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const SURFACE_ELEVATION: (f32, f32, f32) = (2.0, 10.0, -4.0);
/// Overlay / dialog shadow geometry `(offset_y, blur_radius, spread_radius)`.
pub(crate) const OVERLAY_ELEVATION: (f32, f32, f32) = (10.0, 28.0, -4.0);

/// Steeper Seanime-aligned editorial typography heading scale.
pub(crate) const TYPOGRAPHY_CARD_TITLE: f32 = 15.0;
pub(crate) const TYPOGRAPHY_SECTION: f32 = 18.0;
pub(crate) const TYPOGRAPHY_HEADING: f32 = 20.0;
pub(crate) const TYPOGRAPHY_TITLE: f32 = 24.0;
pub(crate) const TYPOGRAPHY_DISPLAY: f32 = 34.0;

/// Bright ice-sky blue wash base for Light Mode translucent accents.
const SKY_BLUE_LIGHT: (u8, u8, u8) = (9, 105, 198);
/// Luminous ice-sky blue wash base for Dark Mode translucent accents.
const ICE_SKY_DARK: (u8, u8, u8) = (116, 188, 255);

/// Light Mode: Editorial Zinc canvas + crisp `#FFFFFF` hairline-bordered cards + WCAG AA sky/emerald/amber/rose.
pub(crate) const LIGHT_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(250, 250, 251), // #FAFAFB
    surface: SemanticColor::rgb8(255, 255, 255),    // #FFFFFF
    raised: SemanticColor::rgb8(255, 255, 255),     // #FFFFFF
    subtle: SemanticColor::rgb8(244, 244, 246),     // #F4F4F6
    header: SemanticColor::rgb8(242, 242, 245),     // #F2F2F5
    hover: SemanticColor::rgb8(236, 236, 240),      // #ECECF0
    active: SemanticColor::rgb8(226, 226, 232),     // #E2E2E8
    selected: SemanticColor::rgb8(230, 239, 250),   // #E6EFFA
    selected_hover: SemanticColor::rgb8(215, 231, 250),
    selected_pressed: SemanticColor::rgb8(199, 221, 247),
    border: SemanticColor::rgb8(212, 212, 220), // #D4D4DC
    border_soft: SemanticColor::rgb8(228, 228, 234), // #E4E4EA
    border_strong: SemanticColor::rgb8(158, 158, 170),
    text: SemanticColor::rgb8(9, 9, 11),            // #09090B
    muted: SemanticColor::rgb8(82, 82, 91),         // #52525B
    faint: SemanticColor::rgb8(104, 104, 114),      // #686872
    accent: SemanticColor::rgb8(9, 105, 198),       // #0969C6
    accent_strong: SemanticColor::rgb8(6, 86, 168), // #0656A8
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
    accent_on_soft: SemanticColor::rgb8(7, 75, 145), // #074B91
    accent_text: SemanticColor::rgb8(255, 255, 255), // #FFFFFF
    focus_surface: SemanticColor::rgba8(6, 86, 168, 0.94),
    focus_border: SemanticColor::rgb8(6, 86, 168),
    focus_text: SemanticColor::rgb8(255, 255, 255),
    highlight: SemanticColor::rgb8(24, 24, 27), // #18181B (Seanime high-contrast pill)
    highlight_hover: SemanticColor::rgb8(39, 39, 42), // #27272A
    highlight_pressed: SemanticColor::rgb8(63, 63, 70),
    highlight_text: SemanticColor::rgb8(250, 250, 250), // #FAFAFA
    success: SemanticColor::rgb8(4, 120, 87),           // #047857
    warning: SemanticColor::rgb8(154, 91, 0),           // #9A5B00
    danger: SemanticColor::rgb8(200, 30, 58),           // #C81E3A
};

/// Dark Mode: Seanime Obsidian Cinema (`#09090B` canvas, `#111114` flat bordered cards, `#74BCFF` sky accent).
pub(crate) const DARK_PALETTE: SemanticPalette = SemanticPalette {
    background: SemanticColor::rgb8(9, 9, 11),       // #09090B
    surface: SemanticColor::rgb8(17, 17, 20),        // #111114
    raised: SemanticColor::rgb8(24, 24, 28),         // #18181C
    subtle: SemanticColor::rgb8(20, 20, 24),         // #141418
    header: SemanticColor::rgb8(11, 11, 14),         // #0B0B0E
    hover: SemanticColor::rgb8(31, 31, 37),          // #1F1F25
    active: SemanticColor::rgb8(42, 42, 50),         // #2A2A32
    selected: SemanticColor::rgb8(29, 39, 54),       // #1D2736
    selected_hover: SemanticColor::rgb8(37, 50, 69), // #253245
    selected_pressed: SemanticColor::rgb8(24, 33, 46),
    border: SemanticColor::rgb8(46, 46, 54),        // #2E2E36
    border_soft: SemanticColor::rgb8(32, 32, 38),   // #202026
    border_strong: SemanticColor::rgb8(69, 69, 82), // #454552
    text: SemanticColor::rgb8(250, 250, 250),       // #FAFAFA
    muted: SemanticColor::rgb8(161, 161, 170),      // #A1A1AA
    faint: SemanticColor::rgb8(130, 130, 142),      // #82828E
    accent: SemanticColor::rgb8(116, 188, 255),     // #74BCFF
    accent_strong: SemanticColor::rgb8(152, 208, 255), // #98D0FF
    accent_soft: SemanticColor::rgba8(ICE_SKY_DARK.0, ICE_SKY_DARK.1, ICE_SKY_DARK.2, 0.10),
    accent_soft_hover: SemanticColor::rgba8(ICE_SKY_DARK.0, ICE_SKY_DARK.1, ICE_SKY_DARK.2, 0.16),
    accent_soft_pressed: SemanticColor::rgba8(ICE_SKY_DARK.0, ICE_SKY_DARK.1, ICE_SKY_DARK.2, 0.22),
    accent_on_soft: SemanticColor::rgb8(184, 223, 255), // #B8DFFF
    accent_text: SemanticColor::rgb8(9, 9, 11),         // #09090B
    focus_surface: SemanticColor::rgba8(116, 188, 255, 0.85),
    focus_border: SemanticColor::rgb8(116, 188, 255),
    focus_text: SemanticColor::rgb8(9, 9, 11),
    highlight: SemanticColor::rgb8(250, 250, 250), // #FAFAFA (Seanime high-contrast white pill)
    highlight_hover: SemanticColor::rgb8(228, 228, 231), // #E4E4E7
    highlight_pressed: SemanticColor::rgb8(212, 212, 216),
    highlight_text: SemanticColor::rgb8(9, 9, 11), // #09090B
    success: SemanticColor::rgb8(52, 211, 153),    // #34D399
    warning: SemanticColor::rgb8(251, 191, 36),    // #FBBF24
    danger: SemanticColor::rgb8(251, 123, 123),    // #FB7B7B
};

/// NanaDesign v3 shape recipe: crisp `RadiusTier::Sm` (`6px`) across controls, segmented strips,
/// fields, and tabs (matching NanaUI defaults and Seanime's refined geometry), `Md` for list rows,
/// and `RadiusTier::Full` reserved strictly for semantic tags and badges.
pub(crate) const SHAPE: ShapeRecipe = ShapeRecipe {
    button: RadiusTier::Sm,
    icon_button: RadiusTier::Sm,
    tag: RadiusTier::Full,
    field: RadiusTier::Sm,
    select: RadiusTier::Sm,
    list_item: RadiusTier::Md,
    segmented: RadiusTier::Sm,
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

/// Returns a whisper-light obsidian/zinc translucent tint for the unified L-frame chrome
/// (titlebar + sidebar) so real Windows 11 Mica/Acrylic shines through without washing out
/// obsidian contrast; returns `None` in Solid mode.
#[must_use]
pub(crate) const fn chrome_backdrop_paint(
    mode: ThemeAppearance,
    material: WindowMaterialPreference,
) -> Option<nana_ui::runtime::rich::PaintColor> {
    let color = match (mode, material) {
        (_, WindowMaterialPreference::Solid) => return None,
        (ThemeAppearance::Dark, WindowMaterialPreference::Mica) => {
            SemanticColor::rgba8(9, 9, 14, 0.14)
        }
        (ThemeAppearance::Dark, WindowMaterialPreference::Acrylic) => {
            SemanticColor::rgba8(12, 12, 16, 0.36)
        }
        (ThemeAppearance::Light | ThemeAppearance::Custom, WindowMaterialPreference::Mica) => {
            SemanticColor::rgba8(244, 244, 248, 0.16)
        }
        (ThemeAppearance::Light | ThemeAppearance::Custom, WindowMaterialPreference::Acrylic) => {
            SemanticColor::rgba8(248, 248, 250, 0.38)
        }
    };
    Some(paint_color(color))
}

/// Anineko `Superellipse(1.35)` radius ladder and desktop control metrics (`sm = 6px`, `md = 10px`, `lg = 12px`).
#[must_use]
pub(crate) fn anineko_metrics() -> ThemeMetrics {
    let mut metrics = ThemeMetrics {
        compact_control_padding_x: 10.0,
        control_padding_x: 14.0,
        large_control_padding_x: 18.0,
        field_padding_x: 12.0,
        icon_button_size: 28.0,
        radius_xs: 3.0,
        radius_sm: 6.0,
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
    definition.typography.card_title = TYPOGRAPHY_CARD_TITLE;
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

/// Restrained NanaDesign v3 button ladder:
/// - `Primary`: Restrained Anineko sky-blue accent (`AccentText` on `Accent`, strictly 1 CTA per screen).
/// - `Subtle`: calm flat dark/zinc surface button (`Text` on `Raised`/`Surface` + `1px BorderSoft`).
/// - `Selected`: soft sky-blue selection surface (`AccentOnSoft` on `Selected` + `1px BorderSoft`).
fn apply_buttons(mode: ThemeAppearance, definition: &mut ThemeDefinition) {
    let mut recipe = definition.components.button;
    let (subtle_bg, subtle_hover, subtle_pressed) = match mode {
        ThemeAppearance::Dark => (Role::Raised, Role::Hover, Role::Active),
        ThemeAppearance::Light | ThemeAppearance::Custom => {
            (Role::Surface, Role::Hover, Role::Active)
        }
    };
    for (kind, foreground, background, border, hovered, pressed) in [
        (
            ButtonKind::Primary,
            Role::AccentText,
            Role::Accent,
            None,
            Role::AccentStrong,
            Role::AccentStrong,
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
    let built_in = definition
        .components
        .dialog
        .unwrap_or(DialogRecipe::DEFAULT);
    definition.components.dialog = Some(DialogRecipe {
        radius: RadiusTier::Xl,
        header: DialogInsets::new(space::XXXL, space::MD, space::XXXL),
        body: DialogInsets::new(space::SM, space::XXXL, space::XXXL),
        footer: DialogInsets::new(space::XL, space::XXXL, space::XXXL),
        action_gap: space::role(nana_ui::theme::SpacingRole::Buttons),
        footer_divider: Some(Role::BorderSoft),
        divider_inset: DialogDividerInset::Content,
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

/// Returns the stable `ThemeId` for Anineko's NanaDesign `mode`.
#[must_use]
pub(crate) fn theme_id_for(mode: ThemeAppearance) -> ThemeId {
    match mode {
        ThemeAppearance::Dark => ThemeId::new("anineko.nanadesign.dark"),
        ThemeAppearance::Light | ThemeAppearance::Custom => {
            ThemeId::new("anineko.nanadesign.light")
        }
    }
}

/// Builds Anineko's complete NanaDesign [`ThemeDefinition`] for `mode`.
#[must_use]
pub(crate) fn anineko_definition(mode: ThemeAppearance) -> ThemeDefinition {
    let id = theme_id_for(mode);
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
    if mode == ThemeAppearance::Dark {
        def.tokens.opacity.warning_soft = 0.08;
        def.tokens.opacity.warning_soft_hover = 0.12;
        def.tokens.opacity.warning_soft_pressed = 0.16;
    }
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

/// Registers both Light and Dark NanaDesign definitions into a NanaUI [`ThemeRegistry`].
#[must_use]
pub(crate) fn build_theme_registry() -> nana_ui::theme::ThemeRegistry {
    let mut registry = nana_ui::theme::ThemeRegistry::default();
    let _ = registry.register_with_label(
        anineko_definition(ThemeAppearance::Light),
        "NanaDesign 浅色",
    );
    let _ =
        registry.register_with_label(anineko_definition(ThemeAppearance::Dark), "NanaDesign 深色");
    registry
}

/// Resolves the preference to a concrete appearance, reading the Windows setting for `System`.
pub(crate) fn resolve_theme(pref: ThemePreference) -> ThemeAppearance {
    match pref {
        ThemePreference::Light => ThemeAppearance::Light,
        ThemePreference::Dark => ThemeAppearance::Dark,
        ThemePreference::System => {
            #[cfg(windows)]
            {
                use winreg::RegKey;
                use winreg::enums::HKEY_CURRENT_USER;
                let hkcu = RegKey::predef(HKEY_CURRENT_USER);
                if let Ok(key) = hkcu
                    .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
                    && let Ok(val) = key.get_value::<u32, _>("AppsUseLightTheme")
                {
                    return if val == 0 {
                        ThemeAppearance::Dark
                    } else {
                        ThemeAppearance::Light
                    };
                }
            }
            ThemeAppearance::Dark
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(v: f32) -> f64 {
        let v = f64::from(v);
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }

    fn linear_rgb(color: SemanticColor) -> [f64; 3] {
        [channel(color.r), channel(color.g), channel(color.b)]
    }

    fn over_linear(top: SemanticColor, alpha_scale: f32, bottom: [f64; 3]) -> [f64; 3] {
        let a = f64::from(top.a * alpha_scale);
        let top_lin = linear_rgb(top);
        [
            top_lin[0] * a + bottom[0] * (1.0 - a),
            top_lin[1] * a + bottom[1] * (1.0 - a),
            top_lin[2] * a + bottom[2] * (1.0 - a),
        ]
    }

    fn luminance_linear(rgb: [f64; 3]) -> f64 {
        0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
    }

    fn contrast_linear(a: [f64; 3], b: [f64; 3]) -> f64 {
        let (la, lb) = (luminance_linear(a), luminance_linear(b));
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn contrast(a: SemanticColor, b: SemanticColor) -> f64 {
        contrast_linear(linear_rgb(a), linear_rgb(b))
    }

    #[test]
    fn anineko_definitions_compile_cleanly_in_both_modes() {
        let registry = build_theme_registry();
        for mode in [ThemeAppearance::Light, ThemeAppearance::Dark] {
            let compiled = anineko_definition(mode)
                .compile()
                .expect("anineko nanadesign theme compiles");
            assert_eq!(compiled.recipes().shape(), SHAPE);
            assert_eq!(compiled.style_model().metrics.radius_md, DEFAULT_RADIUS_MD);
            assert_eq!(compiled.style_model().metrics.radius_lg, DEFAULT_RADIUS_LG);
            assert_eq!(compiled.style_model().metrics.corner_shape, CORNER_SHAPE);
            let registered = registry
                .get(&theme_id_for(mode))
                .expect("theme registered in ThemeRegistry");
            assert_eq!(registered.recipes().shape(), SHAPE);
        }
    }

    #[test]
    fn palettes_satisfy_wcag_aa_and_nanaui_hierarchy_in_both_modes() {
        let light = palette(ThemeAppearance::Light);
        let dark = palette(ThemeAppearance::Dark);
        assert!(light.background.r > 0.5);
        assert!(dark.background.r <= 0.5);

        for (mode, p) in [
            (ThemeAppearance::Light, light),
            (ThemeAppearance::Dark, dark),
        ] {
            let compiled = anineko_definition(mode)
                .compile()
                .expect("anineko theme compiles");
            let opacity = compiled.opacity();

            // Primary & secondary text on all container roles >= 4.5:1
            for bg in [p.background, p.surface, p.subtle, p.raised, p.selected] {
                assert!(contrast(p.text, bg) >= 4.5, "{mode:?} text contrast < 4.5");
                assert!(
                    contrast(p.muted, bg) >= 4.5,
                    "{mode:?} muted contrast < 4.5"
                );
            }
            assert!(
                contrast(p.muted, p.header) >= 4.5,
                "{mode:?} muted on header contrast < 4.5"
            );

            // Faint hint / disabled readability floor
            assert!(
                contrast(p.faint, p.surface) >= 3.5,
                "{mode:?} faint on surface < 3.5"
            );
            assert!(
                contrast(p.faint, p.background) >= 3.5,
                "{mode:?} faint on background < 3.5"
            );

            // Accent, Highlight & button label contrast >= 4.5:1
            assert!(contrast(p.accent, p.background) >= 4.5);
            assert!(contrast(p.accent, p.surface) >= 4.5);
            assert!(contrast(p.accent_text, p.accent) >= 4.5);
            assert!(contrast(p.accent_text, p.accent_strong) >= 4.5);
            assert!(contrast(p.highlight, p.background) >= 4.5);
            assert!(contrast(p.highlight, p.surface) >= 4.5);
            assert!(contrast(p.highlight_text, p.highlight) >= 4.5);
            assert!(contrast(p.highlight_text, p.highlight_hover) >= 4.5);
            assert!(contrast(p.accent_on_soft, p.selected) >= 4.5);
            assert!(contrast(p.accent_on_soft, p.selected_hover) >= 4.5);
            assert!(contrast(p.accent_on_soft, p.surface) >= 4.5);

            // Semantic status text on surface, background, and 0.10 notice/badge soft tint in linear light
            let surface_lin = linear_rgb(p.surface);
            for (name, c) in [
                ("success", p.success),
                ("warning", p.warning),
                ("danger", p.danger),
            ] {
                assert!(
                    contrast(c, p.surface) >= 4.5,
                    "{mode:?} {name} on surface < 4.5"
                );
                assert!(
                    contrast(c, p.background) >= 4.5,
                    "{mode:?} {name} on background < 4.5"
                );
                let soft_bg = over_linear(c, opacity.notice_tint, surface_lin);
                let soft_cr = contrast_linear(linear_rgb(c), soft_bg);
                assert!(
                    soft_cr >= 4.5,
                    "{mode:?} {name} on 0.10 soft tint is {soft_cr:.2}:1 (< 4.5)"
                );
            }

            // Focus surface contrast >= 3.0:1 (WCAG 2.4.11) and focus text >= 4.5:1
            let bg_lin = linear_rgb(p.background);
            let focused_lin = over_linear(p.focus_surface, 1.0, bg_lin);
            assert!(
                contrast_linear(focused_lin, bg_lin) >= 3.0,
                "{mode:?} focus_surface vs background < 3.0"
            );
            assert!(
                contrast_linear(linear_rgb(p.focus_text), focused_lin) >= 4.5,
                "{mode:?} focus_text vs focus_surface < 4.5"
            );

            // NanaUI official hierarchy check: detail >= 4.5:1 and primary >= detail * 1.5
            for (state, fill) in [
                ("surface", linear_rgb(p.surface)),
                ("hover", linear_rgb(p.hover)),
                ("selected", linear_rgb(p.selected)),
            ] {
                let label_cr = contrast_linear(linear_rgb(p.text), fill);
                let detail_cr =
                    contrast_linear(over_linear(p.text, opacity.secondary_text, fill), fill);
                assert!(
                    detail_cr >= 4.5,
                    "{mode:?} {state} detail is {detail_cr:.2}:1 (< 4.5)"
                );
                assert!(
                    label_cr >= detail_cr * 1.5,
                    "{mode:?} {state} label {label_cr:.2}:1 is < 1.5x detail {detail_cr:.2}:1"
                );
            }
        }
    }
}
