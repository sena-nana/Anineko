//! NanaLive-inspired 「光环 Halo」 capsule & floating-card primitives for Anineko Desktop.
//!
//! Provides:
//! - [`floating_capsule`] / [`floating_card`]: elevated `Surface` plates with `BorderSoft`
//!   1px strokes and Halo `ElevationRole::Surface` shadows.
//! - [`subtle_capsule_row`]: soft `Subtle` `Md`-rounded interior rows (`4px` list cadence).
//! - [`capsule_tab_bar`]: 38px horizontal full-pill capsule tab bar where the active entry
//!   renders as a solid functional-color pill (`AccentText` ink) and inactive entries stay crisp.
//! - [`expandable_capsule_tabs`]: NanaLive Right-Stack style 38px horizontal capsule tab bar
//!   where the active tab expands into a solid functional-color pill (icon + label) and
//!   inactive tabs collapse into sleek `30×30` round icon buttons with hover tooltips.
//! - [`build_mode_rail`]: 54px vertical floating Mode Capsule with `44×44` circular entries
//!   (`22px` Tabler icons), solid domain-colored active circle, hover tooltips, active download
//!   badge, and subtle internal hairline divider before `设置`.

use std::sync::Arc;

use anineko_app::{AppAction, Route};
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, DisplaySpec, IconButton, IconGlyph, JustifySpec,
    LengthSpec, OverflowSpec, PositionSpec, RadiusTier, SemanticColorRole, Stack, Text,
    ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, TextWeight, TypeRole};
use nana_ui::{ButtonKind, Icon, ThemeAppearance};

use crate::design::{CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, SETTINGS_ICON, styled_text};
use crate::halo_theme::{AninekoDomain, domain_tone, paint_color, palette};
use crate::views::send_action;

/// Standard Halo capsule plate height: `30px` entry + `2 * (3px pad + 1px border) = 38px`.
pub(crate) const CAPSULE_ENTRY_HEIGHT: f32 = 30.0;
pub(crate) const CAPSULE_PADDING: f32 = 3.0;
pub(crate) const CAPSULE_HEIGHT: f32 = CAPSULE_ENTRY_HEIGHT + 2.0 * (CAPSULE_PADDING + 1.0);

/// Floating vertical Mode Capsule geometry (`44 + 2 * (4 + 1) = 54px`).
pub(crate) const MODE_SLOT_SIZE: f32 = 44.0;
pub(crate) const MODE_GLYPH_SIZE: f32 = 22.0;
pub(crate) const MODE_BAR_PADDING: f32 = 4.0;
pub(crate) const MODE_RAIL_WIDTH: f32 = MODE_SLOT_SIZE + 2.0 * (MODE_BAR_PADDING + 1.0);

/// Full-pill corner radii (`50%` of short side).
#[must_use]
pub(crate) fn full_pill_radii() -> [LengthSpec; 4] {
    [LengthSpec::Percent(50.0); 4]
}

/// Floating full-pill `Surface` capsule (`BorderSoft` 1px stroke + Halo surface elevation).
#[must_use]
pub(crate) fn floating_capsule(gap: f32) -> Stack {
    Stack::row(gap)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .radius(RadiusTier::Full)
        .elevation(ElevationRole::Surface)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        })
}

/// Floating `Lg` (`16px`) `Surface` card (`BorderSoft` 1px stroke + Halo surface elevation).
#[must_use]
pub(crate) fn floating_card(gap: f32) -> Stack {
    Stack::column(gap)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .radius(RadiusTier::Lg)
        .elevation(ElevationRole::Surface)
        .with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// Soft interior capsule row inside a floating `Surface` card (`Subtle` fill, `Md` 12px radius).
#[must_use]
pub(crate) fn subtle_capsule_row(gap: f32, pad_x: f32, pad_y: f32) -> Stack {
    Stack::row(gap)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Subtle)
        .radius(RadiusTier::Md)
        .with_layout(move |l| {
            l.align_items = AlignSpec::Center;
            l.min_width = Some(LengthSpec::Px(0.0));
            l.padding_left = Some(LengthSpec::Px(pad_x));
            l.padding_right = Some(LengthSpec::Px(pad_x));
            l.padding_top = Some(LengthSpec::Px(pad_y));
            l.padding_bottom = Some(LengthSpec::Px(pad_y));
        })
}

/// Vertical hairline separator inside a horizontal capsule (`1px × height`).
pub(crate) fn capsule_v_divider(height_px: f32) -> view::AnyView {
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(1.0))
            .height(LengthSpec::Px(height_px))
            .surface(SemanticColorRole::BorderSoft)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
            }),
    )
    .into_any()
}

/// Horizontal hairline separator inside the vertical Mode Capsule (`width × 1px`).
pub(crate) fn capsule_h_divider(width_px: f32) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(width_px))
            .height(LengthSpec::Px(1.0))
            .surface(SemanticColorRole::BorderSoft)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.margin_top = Some(LengthSpec::Px(2.0));
                l.margin_bottom = Some(LengthSpec::Px(2.0));
            }),
    )
    .into_any()
}

/// Single pill tag / badge with full-pill radius (`RadiusTier::Full`) and literal domain colors.
pub(crate) fn domain_pill_badge(
    label: impl Into<String>,
    domain: AninekoDomain,
    appearance: ThemeAppearance,
    colorful: bool,
    solid: bool,
) -> view::AnyView {
    let tone = domain_tone(domain, appearance, colorful);
    let pal = palette(appearance);
    let bg = if solid { tone.solid } else { tone.soft };
    let fg = if solid { pal.accent_text } else { tone.ink };

    let mut text = styled_text(label, TypeRole::Meta, TextWeight::Medium, None, Some(1));
    Arc::make_mut(&mut text.style.layout).paint_colors.color = Some(paint_color(fg));
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    view::widget(
        Stack::row(4.0)
            .radius(RadiusTier::Full)
            .with_layout(move |l| {
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(9.0));
                l.padding_right = Some(LengthSpec::Px(9.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
                l.padding_bottom = Some(LengthSpec::Px(2.0));
                l.flex_shrink = Some(0.0);
                l.paint_colors.background = Some(paint_color(bg));
            }),
    )
    .children((view::widget(text),))
    .into_any()
}

/// Callback invoked when a [`Button`] inside a capsule tab bar is activated.
pub(crate) type ButtonActivateCb = Box<dyn Fn(&mut ViewContext<'_, Button>) + Send + 'static>;
/// Callback invoked when an [`IconButton`] inside an expandable capsule tab bar is activated.
pub(crate) type IconButtonActivateCb =
    Box<dyn Fn(&mut ViewContext<'_, IconButton>) + Send + 'static>;

/// Descriptor for one tab inside a Halo Horizontal Capsule Tab Bar.
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: ButtonActivateCb,
}

/// NanaLive-style 38px Horizontal Capsule Tab Bar (`Surface` plate, `BorderSoft` 1px stroke,
/// `RadiusTier::Full`, `ElevationRole::Surface`).
///
/// The active tab renders as a solid domain-colored full-pill (`AccentText` ink);
/// inactive tabs stay clean compact pills on the `Surface` plate.
pub(crate) fn capsule_tab_bar(
    items: Vec<CapsuleTabItem>,
    domain: AninekoDomain,
    appearance: ThemeAppearance,
    colorful: bool,
) -> view::AnyView {
    let tone = domain_tone(domain, appearance, colorful);
    let pal = palette(appearance);

    let plate = floating_capsule(2.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_right = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_top = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_bottom = Some(LengthSpec::Px(CAPSULE_PADDING));
    });

    view::widget(plate)
        .with(|row| {
            for item in items {
                let mut btn = Button::new(item.label)
                    .kind(if item.active {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Ghost
                    })
                    .size(ControlSize::Small);
                if let Some(ic) = item.icon {
                    btn = btn.icon(ic);
                }
                btn.style.radius = Some(RadiusTier::Full);
                {
                    let l = Arc::make_mut(&mut btn.style.layout);
                    l.height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.min_height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.padding_left = Some(LengthSpec::Px(12.0));
                    l.padding_right = Some(LengthSpec::Px(12.0));
                    l.flex_shrink = Some(0.0);
                    l.white_space = WhiteSpaceSpec::Nowrap;
                    if item.active {
                        l.paint_colors.background = Some(paint_color(tone.solid));
                        l.paint_colors.color = Some(paint_color(pal.accent_text));
                    } else {
                        l.paint_colors.color = Some(paint_color(pal.muted));
                    }
                }
                if item.active {
                    btn.style.foreground = Some(SemanticColorRole::AccentText);
                } else {
                    btn.style.foreground = Some(SemanticColorRole::Muted);
                }
                let cb = item.on_select;
                row.add(view::widget(btn).on_cx::<Activate>(move |_, _, cx| cb(cx)));
            }
        })
        .into_any()
}

/// Descriptor for an expandable NanaLive Right-Stack capsule tab (icon always shown;
/// label expands only when active, inactive tabs collapse into `30×30` circular icon buttons!).
pub(crate) struct ExpandableCapsuleTab {
    pub label: String,
    pub icon: Icon,
    pub active: bool,
    pub on_select_btn: ButtonActivateCb,
    pub on_select_icon: IconButtonActivateCb,
}

/// NanaLive Right-Stack style 38px Horizontal Capsule Tab Bar:
/// - Active tab expands into a solid functional-color pill with `16px` icon + title (`AccentText`).
/// - Inactive tabs stay sleek `30×30` round icon buttons with hover tooltips!
pub(crate) fn expandable_capsule_tabs(
    items: Vec<ExpandableCapsuleTab>,
    domain: AninekoDomain,
    appearance: ThemeAppearance,
    colorful: bool,
) -> view::AnyView {
    let tone = domain_tone(domain, appearance, colorful);
    let pal = palette(appearance);

    let plate = floating_capsule(3.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_right = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_top = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_bottom = Some(LengthSpec::Px(CAPSULE_PADDING));
    });

    view::widget(plate)
        .with(|row| {
            for item in items {
                if item.active {
                    let mut btn = Button::new(item.label)
                        .icon(item.icon)
                        .kind(ButtonKind::Primary)
                        .size(ControlSize::Small);
                    btn.style.radius = Some(RadiusTier::Full);
                    btn.style.foreground = Some(SemanticColorRole::AccentText);
                    {
                        let l = Arc::make_mut(&mut btn.style.layout);
                        l.height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.min_height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.padding_left = Some(LengthSpec::Px(12.0));
                        l.padding_right = Some(LengthSpec::Px(12.0));
                        l.flex_shrink = Some(0.0);
                        l.white_space = WhiteSpaceSpec::Nowrap;
                        l.paint_colors.background = Some(paint_color(tone.solid));
                        l.paint_colors.color = Some(paint_color(pal.accent_text));
                    }
                    let cb = item.on_select_btn;
                    row.add(view::widget(btn).on_cx::<Activate>(move |_, _, cx| cb(cx)));
                } else {
                    let mut ib = IconButton::new(item.icon, item.label.clone())
                        .kind(ButtonKind::Ghost)
                        .size(ControlSize::Small)
                        .with_tooltip(item.label);
                    ib.icon_size = Some(16.0);
                    ib.style.radius = Some(RadiusTier::Full);
                    ib.style.foreground = Some(SemanticColorRole::Text);
                    {
                        let l = Arc::make_mut(&mut ib.style.layout);
                        l.width = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.min_width = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.min_height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                        l.flex_shrink = Some(0.0);
                        l.paint.border_radii = Some(full_pill_radii());
                    }
                    let cb = item.on_select_icon;
                    row.add(view::widget(ib).on_cx::<Activate>(move |_, _, cx| cb(cx)));
                }
            }
        })
        .into_any()
}

/// Interactive Halo filter pill button (full-pill shape, domain-colored when selected,
/// soft `Surface` or `Subtle` pill when unselected).
pub(crate) fn domain_filter_pill(
    label: impl Into<String>,
    selected: bool,
    domain: AninekoDomain,
    appearance: ThemeAppearance,
    colorful: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let tone = domain_tone(domain, appearance, colorful);
    let pal = palette(appearance);

    let mut btn = Button::new(label.into())
        .kind(if selected {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(28.0));
        l.min_height = Some(LengthSpec::Px(28.0));
        l.padding_left = Some(LengthSpec::Px(11.0));
        l.padding_right = Some(LengthSpec::Px(11.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
        if selected {
            l.paint_colors.background = Some(paint_color(tone.solid));
            l.paint_colors.color = Some(paint_color(pal.accent_text));
        } else {
            l.paint_colors.background = Some(paint_color(pal.surface));
            l.paint_colors.color = Some(paint_color(pal.muted));
            l.border_width = Some(1.0);
        }
    }
    if selected {
        btn.style.foreground = Some(SemanticColorRole::AccentText);
    } else {
        btn.style.foreground = Some(SemanticColorRole::Muted);
        btn.style.border = Some(SemanticColorRole::BorderSoft);
    }

    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

/// Reactive state snapshot passed into the floating 54px Left Mode Capsule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModeRailSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub active_dl_count: usize,
    pub appearance: ThemeAppearance,
    pub colorful_domains: bool,
}

impl ModeRailSnapshot {
    fn is_active(self, target: Route) -> bool {
        self.route == target
            || (matches!(self.route, Route::Watch(_)) && self.previous_route == target)
    }
}

/// Builds NanaLive's signature **54px Floating Left Mode Capsule**:
/// - Vertical full-pill `Surface` plate (`BorderSoft` 1px stroke, Halo surface elevation)
/// - Vertically centered in its left margin lane so the Halo canvas breathes around it
/// - 4 circular `44×44` entries (`22px` Tabler icons): `我的追番`, `找番`, `缓存` (+ crisp tiny
///   numeric pill badge when active downloads > 0), hairline divider, `设置`
/// - Active mode = solid domain-colored circle with `AccentText` glyph
/// - Inactive mode = domain-tinted glyph + hover tooltip
pub(crate) fn build_mode_rail(snap: ModeRailSnapshot) -> view::AnyView {
    let capsule = Stack::column(MODE_BAR_PADDING)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .elevation(ElevationRole::Surface)
        .with_layout(|l| {
            l.width = Some(LengthSpec::Px(MODE_RAIL_WIDTH));
            l.min_width = Some(LengthSpec::Px(MODE_RAIL_WIDTH));
            l.align_items = AlignSpec::Center;
            l.padding_top = Some(LengthSpec::Px(MODE_BAR_PADDING));
            l.padding_bottom = Some(LengthSpec::Px(MODE_BAR_PADDING));
            l.padding_left = Some(LengthSpec::Px(MODE_BAR_PADDING));
            l.padding_right = Some(LengthSpec::Px(MODE_BAR_PADDING));
            l.flex_grow = Some(0.0);
            l.flex_shrink = Some(0.0);
            l.paint.border_radii = Some(full_pill_radii());
        });

    view::widget(capsule)
        .children((
            mode_rail_entry(
                "我的追番",
                CALENDAR_ICON,
                Route::Tracking,
                AninekoDomain::Tracking,
                snap,
                0,
            ),
            mode_rail_entry(
                "找番",
                DISCOVER_ICON,
                Route::Discover,
                AninekoDomain::Discover,
                snap,
                0,
            ),
            mode_rail_entry(
                "缓存",
                DOWNLOAD_ICON,
                Route::Cache,
                AninekoDomain::Cache,
                snap,
                snap.active_dl_count,
            ),
            capsule_h_divider(24.0),
            mode_rail_entry(
                "设置",
                SETTINGS_ICON,
                Route::Settings,
                AninekoDomain::Settings,
                snap,
                0,
            ),
        ))
        .into_any()
}

fn mode_rail_entry(
    label: &'static str,
    icon: Icon,
    target: Route,
    domain: AninekoDomain,
    snap: ModeRailSnapshot,
    badge_count: usize,
) -> view::AnyView {
    let active = snap.is_active(target);
    let tone = domain_tone(domain, snap.appearance, snap.colorful_domains);
    let pal = palette(snap.appearance);

    let mut btn = IconButton::new(icon, label)
        .kind(if active {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .colors_from_style()
        .with_tooltip(label);
    btn.icon_size = Some(MODE_GLYPH_SIZE);
    btn.style.square = None;
    btn.style.control_padding_x = None;
    btn.style.radius = Some(RadiusTier::Full);

    if active {
        btn.style.foreground = Some(SemanticColorRole::AccentText);
        btn.style.interaction.hovered.foreground = Some(SemanticColorRole::AccentText);
        btn.style.interaction.pressed.foreground = Some(SemanticColorRole::AccentText);
    } else {
        btn.style.foreground = Some(SemanticColorRole::Text);
        btn.style.interaction.hovered.background = Some(SemanticColorRole::Subtle);
        btn.style.interaction.pressed.background = Some(SemanticColorRole::Hover);
    }

    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(MODE_SLOT_SIZE));
        l.min_width = Some(LengthSpec::Px(MODE_SLOT_SIZE));
        l.height = Some(LengthSpec::Px(MODE_SLOT_SIZE));
        l.min_height = Some(LengthSpec::Px(MODE_SLOT_SIZE));
        l.flex_shrink = Some(0.0);
        l.paint.border_radii = Some(full_pill_radii());
        if active {
            l.paint_colors.background = Some(paint_color(tone.solid));
            l.paint_colors.color = Some(paint_color(pal.accent_text));
        } else if snap.colorful_domains && domain != AninekoDomain::Settings {
            l.paint_colors.color = Some(paint_color(tone.ink));
        } else {
            l.paint_colors.color = Some(paint_color(pal.muted));
        }
    }

    let badge = if badge_count > 0 {
        let badge_bg = if active { pal.surface } else { tone.solid };
        let badge_fg = if active { tone.ink } else { pal.accent_text };
        let mut badge_text = Text::new(badge_count.to_string())
            .typography(TypeRole::Meta)
            .text_weight(TextWeight::Bold);
        {
            let l = Arc::make_mut(&mut badge_text.style.layout);
            l.paint_colors.color = Some(paint_color(badge_fg));
            l.white_space = WhiteSpaceSpec::Nowrap;
        }
        view::widget(
            Stack::row(0.0)
                .radius(RadiusTier::Full)
                .border(SemanticColorRole::Surface, 1.5)
                .with_layout(move |l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_top = Some(LengthSpec::Px(2.0));
                    l.offset_right = Some(LengthSpec::Px(1.0));
                    l.min_width = Some(LengthSpec::Px(16.0));
                    l.height = Some(LengthSpec::Px(16.0));
                    l.padding_left = Some(LengthSpec::Px(4.0));
                    l.padding_right = Some(LengthSpec::Px(4.0));
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.paint_colors.background = Some(paint_color(badge_bg));
                }),
        )
        .children((view::widget(badge_text),))
        .into_any()
    } else {
        view::widget(Stack::row(0.0).with_layout(|l| l.display = Some(DisplaySpec::None)))
            .into_any()
    };

    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(MODE_SLOT_SIZE))
            .height(LengthSpec::Px(MODE_SLOT_SIZE))
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
                l.overflow_x = OverflowSpec::Visible;
                l.overflow_y = OverflowSpec::Visible;
            }),
    )
    .children((
        view::widget(btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(target));
        }),
        badge,
    ))
    .into_any()
}

/// Compact inline status indicator dot (`7×7` circle) with semantic color.
pub(crate) fn status_dot(color: SemanticColorRole) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(7.0))
            .height(LengthSpec::Px(7.0))
            .radius(RadiusTier::Full)
            .surface(color)
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
            }),
    )
    .into_any()
}

/// Helper for rendering an icon glyph tinted with a domain's solid or ink color.
pub(crate) fn domain_icon_glyph(
    icon: Icon,
    size: f32,
    domain: AninekoDomain,
    appearance: ThemeAppearance,
    colorful: bool,
) -> view::AnyView {
    let tone = domain_tone(domain, appearance, colorful);
    let mut glyph = IconGlyph::new(icon).size(size);
    Arc::make_mut(&mut glyph.style.layout).paint_colors.color = Some(paint_color(tone.ink));
    view::widget(glyph).into_any()
}
