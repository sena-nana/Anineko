//! Anineko's native Clear Azure Blue Capsule primitives and Left Navigation Sidebar.
//!
//! Provides:
//! - [`surface_panel`]: clean `Lg` (`15px`) rounded `Surface` panel with `1px BorderSoft` border.
//! - [`subtle_row`]: soft `Subtle` `Md`-rounded interior row (`4-6px` list cadence).
//! - [`capsule_tab_bar`]: horizontal full-pill tab strip where the active entry renders as a
//!   lively solid azure blue pill (`AccentText` on `Accent`) and inactive entries stay crisp.
//! - [`filter_pill`]: interactive full-pill filter button (azure blue solid when selected,
//!   crisp `Surface` pill with soft border when unselected).
//! - [`accent_pill_badge`]: full-pill azure blue badge (`solid` or soft `Selected` tint).
//! - [`build_nav_sidebar`]: clean `180px` left navigation column (`Subtle` surface + `1px` right
//!   hairline) with icon + readable label for all 4 Animeko entries (`我的追番`, `找番`, `缓存`
//!   with playful numeric pill badge, footer `设置`) and solid azure blue capsule active state.

use std::sync::Arc;

use anineko_app::{AppAction, Route};
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, ControlSize, IconGlyph, JustifySpec, LengthSpec, NodeStyle,
    PointerEventsSpec, PositionSpec, RadiusTier, SemanticColorRole, Stack, Text, ViewContext,
    WhiteSpaceSpec,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};
use nana_ui::{ButtonKind, Icon};

use crate::design::{
    CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, HAIRLINE, SETTINGS_ICON,
    styled_text,
};
use crate::views::send_action;

/// Clean left navigation sidebar width (`180px`).
pub(crate) const SIDEBAR_WIDTH: f32 = 180.0;

/// Standard horizontal capsule tab height (`30px` pill + `2 * (3px pad + 1px border) = 38px`).
pub(crate) const CAPSULE_ENTRY_HEIGHT: f32 = 30.0;
pub(crate) const CAPSULE_PADDING: f32 = 3.0;
pub(crate) const CAPSULE_HEIGHT: f32 = CAPSULE_ENTRY_HEIGHT + 2.0 * (CAPSULE_PADDING + 1.0);

/// Full-pill corner radii (`50%` of short side).
#[must_use]
pub(crate) fn full_pill_radii() -> [LengthSpec; 4] {
    [LengthSpec::Percent(50.0); 4]
}

/// Clean full-pill container plate (`Surface` fill + `1px BorderSoft` hairline, no heavy float).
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

/// Clean `Lg` (`15px`) rounded `Surface` panel with `1px BorderSoft` stroke.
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

/// Soft interior row inside a `Surface` panel (`Subtle` fill, `Md` 11px radius).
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
        l.paint_colors.background = Some(crate::theme::paint_rgba([0.96, 0.62, 0.04, 0.16]));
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
        l.paint_colors.background = Some(crate::theme::paint_rgba([0.06, 0.72, 0.50, 0.16]));
    }))
    .children((view::widget(text),))
    .into_any()
}

/// Single full-pill azure blue badge (`solid`: `AccentText` on `Accent`; soft: `AccentOnSoft` on `Selected`).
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

/// Callback invoked when a [`Button`] inside a capsule tab bar is activated.
pub(crate) type ButtonActivateCb = Box<dyn Fn(&mut ViewContext<'_, Button>) + Send + 'static>;

/// Descriptor for one tab inside a horizontal Anineko capsule tab bar.
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: ButtonActivateCb,
}

/// Horizontal full-pill azure blue capsule tab bar (`Surface` plate, `1px BorderSoft` border).
///
/// The active tab renders as a lively solid azure blue full pill (`AccentText` on `Accent`);
/// inactive tabs stay crisp compact pills on the plate with subtle hover.
pub(crate) fn capsule_tab_bar(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, false)
}

/// Full-width horizontal capsule tab bar where all tabs share equal width (ideal for Watch right panel).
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
                if item.active {
                    btn.style.background = Some(SemanticColorRole::Accent);
                    btn.style.foreground = Some(SemanticColorRole::AccentText);
                } else {
                    btn.style.foreground = Some(SemanticColorRole::Muted);
                }
                {
                    let l = Arc::make_mut(&mut btn.style.layout);
                    l.height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.min_height = Some(LengthSpec::Px(CAPSULE_ENTRY_HEIGHT));
                    l.padding_left = Some(LengthSpec::Px(12.0));
                    l.padding_right = Some(LengthSpec::Px(12.0));
                    l.white_space = WhiteSpaceSpec::Nowrap;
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

/// Interactive full-pill filter button (solid azure blue when selected, crisp `Surface` pill when unselected).
pub(crate) fn filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label.into())
        .kind(if selected {
            ButtonKind::Primary
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    if selected {
        btn.style.background = Some(SemanticColorRole::Accent);
        btn.style.foreground = Some(SemanticColorRole::AccentText);
    } else {
        btn.style.background = Some(SemanticColorRole::Surface);
        btn.style.foreground = Some(SemanticColorRole::Muted);
        btn.style.border = Some(SemanticColorRole::BorderSoft);
    }
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.height = Some(LengthSpec::Px(28.0));
        l.min_height = Some(LengthSpec::Px(28.0));
        l.padding_left = Some(LengthSpec::Px(12.0));
        l.padding_right = Some(LengthSpec::Px(12.0));
        l.flex_shrink = Some(0.0);
        l.white_space = WhiteSpaceSpec::Nowrap;
        if !selected {
            l.border_width = Some(1.0);
        }
    }

    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

/// Reactive state snapshot passed into the left navigation sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavSidebarSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub active_dl_count: usize,
}

impl NavSidebarSnapshot {
    fn is_active(self, target: Route) -> bool {
        self.route == target
            || (matches!(self.route, Route::Watch(_)) && self.previous_route == target)
    }
}

/// Builds Anineko's clean, airy **180px Left Navigation Sidebar**:
/// - Soft `Subtle` tinted full-height column with a crisp `1px` right `BorderSoft` hairline
/// - Top group: `我的追番`, `找番`, `缓存` (with playful azure blue numeric pill badge when downloads are active)
/// - Footer: subtle hairline divider + `设置`
/// - Active item = full-pill solid azure blue capsule (`Accent` fill + `AccentText` icon & bold text)
/// - Inactive item = clean icon + readable label with subtle pill hover
pub(crate) fn build_nav_sidebar(snap: NavSidebarSnapshot) -> view::AnyView {
    let top_group = view::widget(Stack::column(6.0).width(LengthSpec::Fill).with_layout(|l| {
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

    let footer_group = view::widget(Stack::column(6.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Stretch;
        l.flex_shrink = Some(0.0);
    }))
    .children((
        footer_divider,
        nav_sidebar_item("设置", SETTINGS_ICON, Route::Settings, snap, 0),
    ));

    view::widget(
        Stack::column(8.0)
            .width(LengthSpec::Px(SIDEBAR_WIDTH))
            .height(LengthSpec::Fill)
            .surface(SemanticColorRole::Subtle)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.min_width = Some(LengthSpec::Px(SIDEBAR_WIDTH));
                l.flex_shrink = Some(0.0);
                l.align_items = AlignSpec::Stretch;
                l.padding_left = Some(LengthSpec::Px(12.0));
                l.padding_right = Some(LengthSpec::Px(12.0));
                l.padding_top = Some(LengthSpec::Px(16.0));
                l.padding_bottom = Some(LengthSpec::Px(14.0));
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.bottom_width = Some(0.0);
                l.theme.border_right_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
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
        SemanticColorRole::AccentText
    } else {
        SemanticColorRole::Muted
    };
    let text_role = if active {
        SemanticColorRole::AccentText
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
            TextWeight::Bold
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

    let mut hit_btn = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small);
    hit_btn.style.radius = Some(RadiusTier::Full);
    hit_btn.style.control_padding_x = None;
    if active {
        hit_btn.style.interaction.hovered.background = None;
        hit_btn.style.interaction.pressed.background = None;
    } else {
        hit_btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
        hit_btn.style.interaction.pressed.background = Some(SemanticColorRole::Active);
    }
    {
        let l = Arc::make_mut(&mut hit_btn.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
        l.paint.border_radii = Some(full_pill_radii());
    }

    let mut pill_row = Stack::row(10.0)
        .width(LengthSpec::Fill)
        .height(LengthSpec::Px(38.0))
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.position = PositionSpec::Relative;
            l.align_items = AlignSpec::Center;
            l.padding_left = Some(LengthSpec::Px(14.0));
            l.padding_right = Some(LengthSpec::Px(12.0));
            l.flex_shrink = Some(0.0);
        });
    if active {
        pill_row = pill_row.surface(SemanticColorRole::Accent);
    }

    view::widget(pill_row)
        .with(|row| {
            row.add(view::widget(hit_btn).on_cx::<Activate>(move |_, _, cx| {
                send_action(cx, AppAction::Navigate(target));
            }));
            row.add(glyph);
            row.add(view::widget(label_text));
            if badge_count > 0 {
                let badge_bg = if active {
                    SemanticColorRole::Surface
                } else {
                    SemanticColorRole::Accent
                };
                let badge_fg = if active {
                    SemanticColorRole::AccentOnSoft
                } else {
                    SemanticColorRole::AccentText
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
        })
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

/// Helper for rendering an icon glyph tinted with Anineko's azure blue accent.
pub(crate) fn accent_icon_glyph(icon: Icon, size: f32) -> view::AnyView {
    view::widget(IconGlyph::new(icon).size(size).style(NodeStyle {
        foreground: Some(SemanticColorRole::Accent),
        ..NodeStyle::default()
    }))
    .into_any()
}
