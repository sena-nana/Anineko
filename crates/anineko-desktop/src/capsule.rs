//! Anineko's NanaDesign primitives and Left Navigation Sidebar (Windows Fluent 2 × Halo).
//!
//! Provides:
//! - [`surface_panel`]: crisp `Lg` (`12px` Squircle) `Surface` panel with `1px BorderSoft` border.
//! - [`subtle_row`]: soft `Subtle` `Md` (`8px` Squircle) interior row.
//! - [`capsule_tab_bar`]: horizontal Fluent segmented strip (`Md` `8px` Squircle plate) where the
//!   active tab uses soft Halo `Selected` + `AccentOnSoft` + `1px BorderSoft` (`Sm` `6px`).
//! - [`filter_pill`]: Halo tactile full-pill filter button (`Selected` + `AccentOnSoft` + `Border`
//!   when active, crisp `Surface` + `BorderSoft` when inactive).
//! - [`accent_pill_badge`]: full-pill badge (`solid` or soft `Selected` tint).
//! - [`build_nav_sidebar`]: translucent-ready `180px` left navigation column with `Sm` (`6px`)
//!   Fluent items, soft `Selected` active surface, and a crisp `3px` vertical Accent indicator.

use std::sync::Arc;
use std::time::Duration;

use anineko_app::{AppAction, Route};
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, Easing, IconGlyph, JustifySpec, LengthSpec,
    NodeStyle, PaintTransform, PointerEventsSpec, PointerHoverChanged, PositionSpec, RadiusTier,
    SemanticColorRole, Stack, Text, ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{TextWeight, TypeRole};
use nana_ui::{ButtonKind, Icon, ThemeAppearance};

use crate::design::{
    CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, HAIRLINE, SETTINGS_ICON,
    overlay_hit_button, styled_text,
};
use crate::theme::NANA_SNAPPY;
use crate::views::send_action;

/// Clean left navigation sidebar width (`180px`).
pub(crate) const SIDEBAR_WIDTH: f32 = 180.0;

/// Standard horizontal segmented tab height (`28px` entry + `2 * (3px pad + 1px border) = 36px`).
pub(crate) const CAPSULE_ENTRY_HEIGHT: f32 = 28.0;
pub(crate) const CAPSULE_PADDING: f32 = 3.0;
pub(crate) const CAPSULE_HEIGHT: f32 = CAPSULE_ENTRY_HEIGHT + 2.0 * (CAPSULE_PADDING + 1.0);

/// Full-pill corner radii (`50%` of short side).
#[must_use]
pub(crate) fn full_pill_radii() -> [LengthSpec; 4] {
    [LengthSpec::Percent(50.0); 4]
}

/// Clean Nana segmented capsule plate (`Surface` fill + `1px BorderSoft` hairline, `RadiusTier::Full`).
#[must_use]
pub(crate) fn capsule_strip(gap: f32) -> Stack {
    Stack::row(gap)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        })
}

/// Clean `Lg` (`12px` Squircle) `Surface` panel with `1px BorderSoft` stroke.
#[must_use]
pub(crate) fn surface_panel(gap: f32) -> Stack {
    Stack::column(gap)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Surface)
        .border(SemanticColorRole::BorderSoft, 1.0)
        .radius(RadiusTier::Lg)
        .with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// Soft interior row inside a `Surface` panel (`Subtle` fill, `Md` `8px` Squircle radius).
#[must_use]
pub(crate) fn subtle_row(gap: f32, pad_x: f32, pad_y: f32) -> Stack {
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

/// Vertical hairline separator (`1px × height`).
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

/// Soft amber full-pill badge for downloading / checking states (high contrast in Light & Dark).
pub(crate) fn warning_pill_badge(label: impl Into<String>) -> view::AnyView {
    let mut text = styled_text(
        label,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Warning),
        Some(1),
    );
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    view::widget(Stack::row(4.0).radius(RadiusTier::Full).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(9.0));
        l.padding_right = Some(LengthSpec::Px(9.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
        l.flex_shrink = Some(0.0);
        l.paint_colors.background = Some(crate::theme::paint_rgba([0.76, 0.51, 0.0, 0.14]));
    }))
    .children((view::widget(text),))
    .into_any()
}

/// Soft emerald full-pill badge for user-added local media items (high contrast in Light & Dark).
pub(crate) fn emerald_pill_badge(label: impl Into<String>) -> view::AnyView {
    let mut text = styled_text(
        label,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Success),
        Some(1),
    );
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    view::widget(Stack::row(4.0).radius(RadiusTier::Full).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.padding_left = Some(LengthSpec::Px(9.0));
        l.padding_right = Some(LengthSpec::Px(9.0));
        l.padding_top = Some(LengthSpec::Px(2.0));
        l.padding_bottom = Some(LengthSpec::Px(2.0));
        l.flex_shrink = Some(0.0);
        l.paint_colors.background = Some(crate::theme::paint_rgba([0.04, 0.50, 0.36, 0.14]));
    }))
    .children((view::widget(text),))
    .into_any()
}

/// Single full-pill Halo badge (`solid`: `AccentText` on `Accent`; soft: `AccentOnSoft` on `Selected`).
pub(crate) fn accent_pill_badge(label: impl Into<String>, solid: bool) -> view::AnyView {
    let bg = if solid {
        SemanticColorRole::Accent
    } else {
        SemanticColorRole::Selected
    };
    let fg = if solid {
        SemanticColorRole::AccentText
    } else {
        SemanticColorRole::AccentOnSoft
    };

    let mut text = styled_text(label, TypeRole::Meta, TextWeight::Medium, Some(fg), Some(1));
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    view::widget(
        Stack::row(4.0)
            .radius(RadiusTier::Full)
            .surface(bg)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(9.0));
                l.padding_right = Some(LengthSpec::Px(9.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
                l.padding_bottom = Some(LengthSpec::Px(2.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(text),))
    .into_any()
}

/// Callback invoked when a [`Button`] inside a segmented tab bar is activated.
pub(crate) type ButtonActivateCb = Box<dyn Fn(&mut ViewContext<'_, Button>) + Send + 'static>;

/// Descriptor for one tab inside a horizontal Anineko segmented tab bar.
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: ButtonActivateCb,
}

/// Horizontal Fluent segmented tab bar (`Surface` `Md` plate, `1px BorderSoft` border).
///
/// The active tab renders with soft Halo `Selected` fill, `AccentOnSoft` foreground, and
/// `1px BorderSoft` stroke (`Sm` concentric corners); inactive tabs stay crisp on the plate.
pub(crate) fn capsule_tab_bar(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, false)
}

/// Full-width horizontal segmented tab bar where all tabs share equal width.
pub(crate) fn capsule_tab_bar_fill(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, true)
}

fn capsule_tab_bar_inner(items: Vec<CapsuleTabItem>, fill_width: bool) -> view::AnyView {
    let mut plate = capsule_strip(3.0).with_layout(|l| {
        l.height = Some(LengthSpec::Px(CAPSULE_HEIGHT));
        l.padding_left = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_right = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_top = Some(LengthSpec::Px(CAPSULE_PADDING));
        l.padding_bottom = Some(LengthSpec::Px(CAPSULE_PADDING));
    });
    if fill_width {
        plate = plate.width(LengthSpec::Fill);
    }

    view::widget(plate)
        .with(|row| {
            for item in items {
                let mut btn = Button::new(item.label)
                    .kind(ButtonKind::Ghost)
                    .size(ControlSize::Small);
                if let Some(ic) = item.icon {
                    btn = btn.icon(ic);
                }
                if item.active {
                    btn = btn.colors_from_style();
                    btn.style.radius = Some(RadiusTier::Full);
                    btn.style.background = Some(SemanticColorRole::Selected);
                    btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
                    btn.style.border = Some(SemanticColorRole::BorderSoft);
                    btn.style.interaction.hovered.background =
                        Some(SemanticColorRole::SelectedHover);
                    btn.style.interaction.pressed.background =
                        Some(SemanticColorRole::SelectedPressed);
                } else {
                    btn.style.radius = Some(RadiusTier::Full);
                    btn.style.foreground = Some(SemanticColorRole::Muted);
                }
                {
                    let l = Arc::make_mut(&mut btn.style.layout);
                    l.height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.min_height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.padding_left = Some(LengthSpec::Px(11.0));
                    l.padding_right = Some(LengthSpec::Px(11.0));
                    l.white_space = WhiteSpaceSpec::Nowrap;
                    if item.active {
                        l.border_width = Some(1.0);
                    }
                    if fill_width {
                        l.flex_grow = Some(1.0);
                        l.flex_basis = Some(LengthSpec::Px(0.0));
                        l.min_width = Some(LengthSpec::Px(0.0));
                        l.justify_content = JustifySpec::Center;
                    } else {
                        l.flex_shrink = Some(0.0);
                    }
                }
                let cb = item.on_select;
                row.add(view::widget(btn).on_cx::<Activate>(move |_, _, cx| cb(cx)));
            }
        })
        .into_any()
}

/// Warm circular icon medallion used in onboarding banners and empty states.
pub(crate) fn icon_medallion(
    icon: Icon,
    bg: SemanticColorRole,
    fg: SemanticColorRole,
    size: f32,
) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(size))
            .height(LengthSpec::Px(size))
            .radius(RadiusTier::Full)
            .surface(bg)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(
        IconGlyph::new(icon)
            .size((size * 0.48).round())
            .style(NodeStyle {
                foreground: Some(fg),
                ..NodeStyle::default()
            }),
    ),))
    .into_any()
}

/// Interactive Halo full-pill filter button (soft `Selected` + `AccentOnSoft` + `Border` when
/// selected, crisp `Surface` + `BorderSoft` when unselected, with snappy hover lift).
pub(crate) fn filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label.into())
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    if selected {
        btn = btn.colors_from_style();
        btn.style.background = Some(SemanticColorRole::Selected);
        btn.style.foreground = Some(SemanticColorRole::AccentOnSoft);
        btn.style.border = Some(SemanticColorRole::Border);
        btn.style.interaction.hovered.background = Some(SemanticColorRole::SelectedHover);
        btn.style.interaction.pressed.background = Some(SemanticColorRole::SelectedPressed);
    } else {
        btn.style.background = Some(SemanticColorRole::Surface);
        btn.style.foreground = Some(SemanticColorRole::Muted);
        btn.style.border = Some(SemanticColorRole::BorderSoft);
        btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
        btn.style.interaction.hovered.border = Some(SemanticColorRole::BorderStrong);
    }
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(28.0));
        l.min_height = Some(LengthSpec::Px(28.0));
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.border_width = Some(1.0);
    }

    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .on_cx::<PointerHoverChanged>(|_, ev, cx| {
            let scale = if ev.hovered { 1.025_f32 } else { 1.0_f32 };
            cx.transition()
                .transform(PaintTransform {
                    a: scale,
                    d: scale,
                    ..PaintTransform::IDENTITY
                })
                .duration(Duration::from_millis(if ev.hovered { 170 } else { 130 }))
                .ease(if ev.hovered {
                    NANA_SNAPPY
                } else {
                    Easing::EaseOutCubic
                })
                .start();
        })
        .into_any()
}

/// Reactive state snapshot passed into the left navigation sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavSidebarSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub active_dl_count: usize,
    pub appearance: ThemeAppearance,
}

impl NavSidebarSnapshot {
    fn is_active(self, target: Route) -> bool {
        self.route == target
            || (matches!(self.route, Route::Watch(_)) && self.previous_route == target)
    }
}

/// Builds Anineko's clean **180px Left Navigation Sidebar**:
/// - Transparent over the unified pale-blue translucent L-frame chrome (no double-alpha seam)
/// - Top group: `我的追番`, `找番`, `缓存` (with numeric pill badge), `本地库`
/// - Footer: subtle hairline divider + `设置`
/// - Active item = `Sm` (`6px`) elevated `Surface` (Light) / `Selected` (Dark) + `1px BorderSoft`
///   + left `3px` vertical `Accent` pill
/// - Inactive item = clean icon + readable label with subtle `Sm` hover
pub(crate) fn build_nav_sidebar(snap: NavSidebarSnapshot) -> view::AnyView {
    let top_group = view::widget(Stack::column(4.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        nav_sidebar_item("我的追番", CALENDAR_ICON, Route::Tracking, snap, 0),
        nav_sidebar_item("找番", DISCOVER_ICON, Route::Discover, snap, 0),
        nav_sidebar_item(
            "缓存",
            DOWNLOAD_ICON,
            Route::Cache,
            snap,
            snap.active_dl_count,
        ),
        nav_sidebar_item("本地库", FOLDER_OPEN_ICON, Route::Library, snap, 0),
    ));

    let spacer = view::widget(Stack::column(0.0).with_layout(|l| {
        l.flex_grow = Some(1.0);
    }));

    let footer_divider = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(1.0))
            .surface(SemanticColorRole::BorderSoft)
            .with_layout(|l| {
                l.margin_bottom = Some(LengthSpec::Px(4.0));
                l.flex_shrink = Some(0.0);
            }),
    );

    let footer_group = view::widget(Stack::column(4.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        footer_divider,
        nav_sidebar_item("设置", SETTINGS_ICON, Route::Settings, snap, 0),
    ));

    let sidebar = Stack::column(8.0)
        .width(LengthSpec::Px(SIDEBAR_WIDTH))
        .height(LengthSpec::Fill)
        .with_layout(|l| {
            l.min_width = Some(LengthSpec::Px(SIDEBAR_WIDTH));
            l.flex_shrink = Some(0.0);
            l.align_items = AlignSpec::Stretch;
            l.padding_left = Some(LengthSpec::Px(10.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.padding_top = Some(LengthSpec::Px(8.0));
            l.padding_bottom = Some(LengthSpec::Px(12.0));
        });

    view::widget(sidebar)
        .children((top_group, spacer, footer_group))
        .into_any()
}

fn nav_sidebar_item(
    label: &'static str,
    icon: Icon,
    target: Route,
    snap: NavSidebarSnapshot,
    badge_count: usize,
) -> view::AnyView {
    let active = snap.is_active(target);

    let icon_role = if active {
        SemanticColorRole::AccentOnSoft
    } else {
        SemanticColorRole::Muted
    };
    let text_role = if active {
        SemanticColorRole::AccentOnSoft
    } else {
        SemanticColorRole::Text
    };

    let mut glyph_style = NodeStyle {
        foreground: Some(icon_role),
        ..NodeStyle::default()
    };
    Arc::make_mut(&mut glyph_style.layout).pointer_events = Some(PointerEventsSpec::None);
    let glyph = view::widget(IconGlyph::new(icon).size(17.0).style(glyph_style));

    let mut label_text = styled_text(
        label,
        TypeRole::Body,
        if active {
            TextWeight::Semibold
        } else {
            TextWeight::Medium
        },
        Some(text_role),
        Some(1),
    );
    {
        let l = Arc::make_mut(&mut label_text.style.layout);
        l.flex_grow = Some(1.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
        l.pointer_events = Some(PointerEventsSpec::None);
    }

    let hit_btn = overlay_hit_button(Some(RadiusTier::Md), |s| {
        if !active {
            s.interaction.hovered.background = Some(SemanticColorRole::Hover);
            s.interaction.pressed.background = Some(SemanticColorRole::Active);
        }
    });

    let mut nav_row = Stack::row(10.0)
        .width(LengthSpec::Fill)
        .height(LengthSpec::Px(36.0))
        .radius(RadiusTier::Md)
        .with_layout(|l| {
            l.position = PositionSpec::Relative;
            l.align_items = AlignSpec::Center;
            l.padding_left = Some(LengthSpec::Px(12.0));
            l.padding_right = Some(LengthSpec::Px(10.0));
            l.flex_shrink = Some(0.0);
        });
    if active {
        let active_surface = if snap.appearance == ThemeAppearance::Dark {
            SemanticColorRole::Selected
        } else {
            SemanticColorRole::Surface
        };
        nav_row = nav_row
            .surface(active_surface)
            .border(SemanticColorRole::BorderSoft, HAIRLINE);
    }

    let mut row_el = view::widget(nav_row).with(|row| {
        row.add(view::widget(hit_btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(target));
        }));
        if active {
            // Fluent 2 left vertical 3px Accent pill indicator
            let indicator = view::widget(
                Stack::row(0.0)
                    .width(LengthSpec::Px(3.0))
                    .height(LengthSpec::Px(16.0))
                    .radius(RadiusTier::Full)
                    .surface(SemanticColorRole::Accent)
                    .with_layout(|l| {
                        l.position = PositionSpec::Absolute;
                        l.offset_left = Some(LengthSpec::Px(0.0));
                        l.offset_top = Some(LengthSpec::Px(10.0));
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            );
            row.add(indicator);
        }
        row.add(glyph);
        row.add(view::widget(label_text));
        if badge_count > 0 {
            let badge_bg = if active {
                SemanticColorRole::Accent
            } else {
                SemanticColorRole::Selected
            };
            let badge_fg = if active {
                SemanticColorRole::AccentText
            } else {
                SemanticColorRole::AccentOnSoft
            };
            let mut badge_num = Text::new(badge_count.to_string())
                .typography(TypeRole::Meta)
                .text_weight(TextWeight::Bold);
            badge_num.style.foreground = Some(badge_fg);
            Arc::make_mut(&mut badge_num.style.layout).white_space = WhiteSpaceSpec::Nowrap;

            let badge = view::widget(
                Stack::row(0.0)
                    .radius(RadiusTier::Full)
                    .surface(badge_bg)
                    .with_layout(|l| {
                        l.min_width = Some(LengthSpec::Px(20.0));
                        l.height = Some(LengthSpec::Px(20.0));
                        l.padding_left = Some(LengthSpec::Px(6.0));
                        l.padding_right = Some(LengthSpec::Px(6.0));
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::Center;
                        l.flex_shrink = Some(0.0);
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .children((view::widget(badge_num),));
            row.add(badge);
        }
    });
    if !active {
        row_el = row_el.on_cx::<PointerHoverChanged>(|_, ev, cx| {
            let scale = if ev.hovered { 1.015_f32 } else { 1.0_f32 };
            cx.transition()
                .transform(PaintTransform {
                    a: scale,
                    d: scale,
                    ..PaintTransform::IDENTITY
                })
                .duration(Duration::from_millis(if ev.hovered { 160 } else { 120 }))
                .ease(if ev.hovered {
                    NANA_SNAPPY
                } else {
                    Easing::EaseOutCubic
                })
                .start();
        });
    }
    row_el.into_any()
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

/// Helper for rendering an icon glyph tinted with Anineko's Halo accent.
pub(crate) fn accent_icon_glyph(icon: Icon, size: f32) -> view::AnyView {
    view::widget(IconGlyph::new(icon).size(size).style(NodeStyle {
        foreground: Some(SemanticColorRole::Accent),
        ..NodeStyle::default()
    }))
    .into_any()
}
