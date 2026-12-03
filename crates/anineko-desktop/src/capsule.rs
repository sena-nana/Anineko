//! Anineko's NanaDesign v2 primitives and Collapsible Left Navigation Rail (`60px` / `180px`).
//!
//! Provides:
//! - [`surface_card`]: flat `Card` (`CardKind::Surface`, `RadiusTier::Lg`, `1px BorderSoft` hairline, subtle elevation).
//! - [`subtle_row`]: soft `Subtle` `Md` row for structured non-interactive sub-rows.
//! - [`capsule_tab_bar`] / [`capsule_tab_bar_fill`]: NanaUI `SegmentedControl` + `SegmentedOption`
//!   with Seanime high-contrast `Highlight` active pills.
//! - [`filter_pill`]: full-pill filter button with `Highlight` active contrast.
//! - [`accent_pill_badge`] / [`warning_pill_badge`] / [`emerald_pill_badge`] / [`crimson_pill_badge`]:
//!   full-pill semantic badges.
//! - [`build_nav_sidebar`]: collapsible `60px` Seanime icon rail / `180px` expanded `SidebarFrame`.

use std::sync::Arc;

use anineko_app::{AppAction, Route};
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Button, Card, ControlSize, Divider, FlexDirection, FlexWrap, IconButton,
    IconGlyph, JustifySpec, LengthSpec, NodeStyle, PointerEventsSpec, PositionSpec, RadiusTier,
    SemanticColorRole, SidebarFrame, SidebarRow, SidebarRowIcon, SidebarRowState, Stack, Text,
    ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SpacingRole, SpacingStep, TextWeight, TypeRole};
use nana_ui::{ButtonKind, CardKind, Icon};

use crate::design::{
    CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, HAIRLINE, HOME_ICON,
    SETTINGS_ICON, SIDEBAR_COLLAPSE_ICON, SIDEBAR_EXPAND_ICON, apply_crimson_badge_style,
    on_media_text, soft_tint_badge, styled_text,
};
use crate::views::send_action;

/// Collapsed Seanime icon rail width (`60px`).
pub(crate) const SIDEBAR_COLLAPSED_WIDTH: f32 = 60.0;
/// Expanded labeled sidebar width (`180px`).
pub(crate) const SIDEBAR_EXPANDED_WIDTH: f32 = 180.0;

/// Returns the active sidebar width for `expanded`.
#[must_use]
pub(crate) const fn sidebar_width_for(expanded: bool) -> f32 {
    if expanded {
        SIDEBAR_EXPANDED_WIDTH
    } else {
        SIDEBAR_COLLAPSED_WIDTH
    }
}

/// Full-pill corner radii (`50%` of short side).
#[must_use]
pub(crate) fn full_pill_radii() -> [LengthSpec; 4] {
    [LengthSpec::Percent(50.0); 4]
}

/// Clean Seanime-inspired flat hairline-bordered `Card` (`CardKind::Surface`, `RadiusTier::Lg`,
/// `1px BorderSoft`, restrained elevation).
#[must_use]
pub(crate) fn surface_card(gap: impl Into<Option<SpacingStep>>) -> Card {
    let mut card = Card::new().kind(CardKind::Surface);
    card.style.radius = Some(RadiusTier::Lg);
    card.style.border = Some(SemanticColorRole::BorderSoft);
    card.style.set_elevation(Some(ElevationRole::Surface));
    card.style.gap_step = gap.into();
    let l = Arc::make_mut(&mut card.style.layout);
    l.direction = Some(FlexDirection::Column);
    l.align_items = AlignSpec::Stretch;
    l.width = Some(LengthSpec::Fill);
    l.min_width = Some(LengthSpec::Px(0.0));
    l.border_width = Some(HAIRLINE);
    card
}

/// Soft interior row inside a `Surface` panel (`Subtle` fill, `Md` radius, `1px BorderSoft`).
#[must_use]
pub(crate) fn subtle_row(
    gap_step: SpacingStep,
    pad_x: SpacingStep,
    pad_y: SpacingStep,
) -> Stack {
    Stack::row(0.0)
        .gap_step(gap_step)
        .padding_step(pad_x, pad_y)
        .width(LengthSpec::Fill)
        .surface(SemanticColorRole::Subtle)
        .border(SemanticColorRole::BorderSoft, HAIRLINE)
        .radius(RadiusTier::Md)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// Soft amber full-pill badge for downloading / checking states (High Contrast & WCAG AA safe).
pub(crate) fn warning_pill_badge(label: impl Into<String>) -> view::AnyView {
    soft_tint_badge(label, SemanticColorRole::Warning)
}

/// Soft emerald full-pill badge for user-added local media items (High Contrast & WCAG AA safe).
pub(crate) fn emerald_pill_badge(label: impl Into<String>) -> view::AnyView {
    soft_tint_badge(label, SemanticColorRole::Success)
}

/// Seanime crimson full-pill notification badge (`#DC2626` with crisp white label).
pub(crate) fn crimson_pill_badge(label: impl Into<String>) -> view::AnyView {
    let mut text = on_media_text(label, TypeRole::Meta, TextWeight::Bold, Some(1));
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    view::widget(
        Stack::row(0.0)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .with_layout(|l| {
                apply_crimson_badge_style(l);
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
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
        Stack::row(0.0)
            .gap_step(SpacingStep::Xs)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .surface(bg)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(text),))
    .into_any()
}

/// Callback invoked when a tab option inside [`capsule_tab_bar`] is chosen.
pub(crate) type SegmentedSelectCb = Box<dyn Fn(&mut ViewContext<'_, Button>) + Send + 'static>;

/// Descriptor for one option inside [`capsule_tab_bar`] / [`capsule_tab_bar_fill`].
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: SegmentedSelectCb,
}

/// Horizontal capsule tab strip with Seanime high-contrast `Highlight` active pills and auto-wrapping.
pub(crate) fn capsule_tab_bar(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, false)
}

/// Full-width horizontal capsule tab strip where options share equal width.
pub(crate) fn capsule_tab_bar_fill(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, true)
}

fn capsule_tab_bar_inner(items: Vec<CapsuleTabItem>, fill_width: bool) -> view::AnyView {
    let mut track = Stack::row(3.0)
        .padding_step(SpacingStep::Xxs, SpacingStep::Xxs)
        .surface(SemanticColorRole::Subtle)
        .border(SemanticColorRole::BorderSoft, HAIRLINE)
        .radius(RadiusTier::Full)
        .with_layout(move |l| {
            l.align_items = AlignSpec::Center;
            l.flex_wrap = if fill_width {
                FlexWrap::NoWrap
            } else {
                FlexWrap::Wrap
            };
            if fill_width {
                l.width = Some(LengthSpec::Fill);
            }
        });
    if fill_width {
        track = track.width(LengthSpec::Fill);
    }

    view::widget(track)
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
                    btn = btn.icon(ic).icon_size(14.0);
                }
                btn.style.radius = Some(RadiusTier::Full);
                if !item.active {
                    btn.style.foreground = Some(SemanticColorRole::Muted);
                }
                {
                    let l = Arc::make_mut(&mut btn.style.layout);
                    l.height = Some(LengthSpec::Px(26.0));
                    l.min_height = Some(LengthSpec::Px(26.0));
                    l.white_space = WhiteSpaceSpec::Nowrap;
                    if fill_width {
                        l.flex_grow = Some(1.0);
                        l.flex_basis = Some(LengthSpec::Px(0.0));
                        l.min_width = Some(LengthSpec::Px(0.0));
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

/// High-contrast full-pill filter button (`Primary` Highlight when selected, `Subtle` when idle).
pub(crate) fn filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let mut btn = Button::new(label.into())
        .kind(if selected {
            ButtonKind::Primary
        } else {
            ButtonKind::Subtle
        })
        .size(ControlSize::Small);
    btn.style.radius = Some(RadiusTier::Full);
    Arc::make_mut(&mut btn.style.layout).flex_shrink = Some(0.0);
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

/// Reactive state snapshot passed into the collapsible left navigation rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavSidebarSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub detail_return_route: Route,
    pub active_dl_count: usize,
    pub today_schedule_count: usize,
    pub expanded: bool,
    pub appearance: nana_ui::ThemeAppearance,
}

impl NavSidebarSnapshot {
    fn is_active(self, target: Route) -> bool {
        let effective = match self.route {
            Route::Watch(_) => match self.previous_route {
                Route::Detail(_) => self.detail_return_route,
                other => other,
            },
            Route::Detail(_) => self.detail_return_route,
            other => other,
        };
        effective == target
    }
}

/// Builds Anineko's collapsible Left Navigation Rail:
/// - Collapsed (`60px`): centered icon rail (`首页`, `放送日历`, `找番`, `本地库`, `缓存` with crimson
///   badge, `搜索`) + bottom expand button & `设置`.
/// - Expanded (`180px`): `SidebarFrame` + `SidebarRow` with full Chinese labels & badges.
pub(crate) fn build_nav_sidebar(snap: NavSidebarSnapshot) -> view::AnyView {
    if !snap.expanded {
        return build_collapsed_rail(snap);
    }
    build_expanded_sidebar(snap)
}

fn build_collapsed_rail(snap: NavSidebarSnapshot) -> view::AnyView {
    let top_items = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        rail_route_item("首页", HOME_ICON, Route::Tracking, snap, 0, false),
        rail_route_item(
            "放送日历",
            CALENDAR_ICON,
            Route::Schedule,
            snap,
            snap.today_schedule_count,
            false,
        ),
        rail_route_item("找番", DISCOVER_ICON, Route::Discover, snap, 0, false),
        rail_route_item("本地库", FOLDER_OPEN_ICON, Route::Library, snap, 0, false),
        rail_route_item(
            "缓存",
            DOWNLOAD_ICON,
            Route::Cache,
            snap,
            snap.active_dl_count,
            true,
        ),
    ));

    let footer_items = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(Divider::horizontal()),
        rail_action_item("展开侧边栏", SIDEBAR_EXPAND_ICON, |cx| {
            send_action(cx, AppAction::ToggleSidebarExpanded);
        }),
        rail_route_item("设置", SETTINGS_ICON, Route::Settings, snap, 0, false),
    ));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Px(SIDEBAR_COLLAPSED_WIDTH))
            .height(LengthSpec::Fill)
            .padding_step(SpacingStep::Sm, SpacingStep::Md)
            .with_layout(|l| {
                l.min_width = Some(LengthSpec::Px(SIDEBAR_COLLAPSED_WIDTH));
                l.justify_content = JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((top_items, footer_items))
    .into_any()
}

fn rail_route_item(
    label: &'static str,
    icon: Icon,
    target: Route,
    snap: NavSidebarSnapshot,
    badge_count: usize,
    crimson_badge: bool,
) -> view::AnyView {
    let active = snap.is_active(target);
    let mut btn = IconButton::new(icon, label)
        .kind(if active {
            ButtonKind::Subtle
        } else {
            ButtonKind::Ghost
        })
        .size(ControlSize::Medium)
        .with_tooltip(label)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Md);
    btn.style.foreground = Some(if active {
        SemanticColorRole::Text
    } else {
        SemanticColorRole::Muted
    });
    btn.style.background = active.then_some(SemanticColorRole::Raised);
    btn.style.border = active.then_some(SemanticColorRole::BorderSoft);
    btn.style.interaction.hovered.foreground = Some(SemanticColorRole::Text);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(40.0));
        l.height = Some(LengthSpec::Px(40.0));
        l.min_width = Some(LengthSpec::Px(40.0));
        l.min_height = Some(LengthSpec::Px(40.0));
        l.border_width = Some(if active { HAIRLINE } else { 0.0 });
    }

    let btn_view = view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| send_action(cx, AppAction::Navigate(target)));

    let mut children: Vec<view::AnyView> = vec![btn_view.into_any()];

    if active {
        let bar = view::widget(
            Stack::column(0.0)
                .width(LengthSpec::Px(3.0))
                .height(LengthSpec::Px(18.0))
                .radius(RadiusTier::Full)
                .surface(SemanticColorRole::Accent)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_left = Some(LengthSpec::Px(-6.0));
                    l.offset_top = Some(LengthSpec::Px(11.0));
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        );
        children.push(bar.into_any());
    }

    if badge_count > 0 && crimson_badge {
        let mut badge_num = on_media_text(
            badge_count.to_string(),
            TypeRole::Meta,
            TextWeight::Bold,
            Some(1),
        );
        Arc::make_mut(&mut badge_num.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        let badge = view::widget(
            Stack::row(0.0)
                .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .with_layout(|l| {
                    apply_crimson_badge_style(l);
                    l.position = PositionSpec::Absolute;
                    l.offset_right = Some(LengthSpec::Px(-2.0));
                    l.offset_top = Some(LengthSpec::Px(-2.0));
                    l.min_width = Some(LengthSpec::Px(17.0));
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        )
        .children((view::widget(badge_num),));
        children.push(badge.into_any());
    }

    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(40.0))
            .height(LengthSpec::Px(40.0))
            .with_layout(|l| {
                l.position = PositionSpec::Relative;
                l.align_items = AlignSpec::Center;
                l.justify_content = JustifySpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children(children)
    .into_any()
}

fn rail_action_item(
    label: &'static str,
    icon: Icon,
    on_click: impl Fn(&mut ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
    let mut btn = IconButton::new(icon, label)
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Medium)
        .with_tooltip(label)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Md);
    btn.style.foreground = Some(SemanticColorRole::Muted);
    btn.style.interaction.hovered.foreground = Some(SemanticColorRole::Text);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.width = Some(LengthSpec::Px(40.0));
        l.height = Some(LengthSpec::Px(40.0));
        l.min_width = Some(LengthSpec::Px(40.0));
        l.min_height = Some(LengthSpec::Px(40.0));
    }
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn build_expanded_sidebar(snap: NavSidebarSnapshot) -> view::AnyView {
    let top_group = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        nav_sidebar_item("首页", HOME_ICON, Route::Tracking, snap, 0, false),
        nav_sidebar_item(
            "放送日历",
            CALENDAR_ICON,
            Route::Schedule,
            snap,
            snap.today_schedule_count,
            false,
        ),
        nav_sidebar_item("找番", DISCOVER_ICON, Route::Discover, snap, 0, false),
        nav_sidebar_item("本地库", FOLDER_OPEN_ICON, Route::Library, snap, 0, false),
        nav_sidebar_item(
            "缓存",
            DOWNLOAD_ICON,
            Route::Cache,
            snap,
            snap.active_dl_count,
            true,
        ),
    ));

    let mut collapse_row = SidebarRow::new("收起侧栏")
        .state(SidebarRowState::Idle)
        .size(ControlSize::Medium);
    collapse_row.style.radius = Some(RadiusTier::Md);
    let collapse_item = view::widget(collapse_row)
        .leading(view::widget(SidebarRowIcon::new(SIDEBAR_COLLAPSE_ICON)))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AppAction::ToggleSidebarExpanded);
        })
        .into_any();

    let footer_group = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(Divider::horizontal()),
        collapse_item,
        nav_sidebar_item("设置", SETTINGS_ICON, Route::Settings, snap, 0, false),
    ));

    let mut frame = SidebarFrame::new();
    frame.style = NodeStyle::default()
        .gap_step(SpacingRole::Attach)
        .padding_step(SpacingStep::Md, SpacingStep::Sm);
    {
        let l = Arc::make_mut(&mut frame.style.layout);
        l.width = Some(LengthSpec::Px(SIDEBAR_EXPANDED_WIDTH));
        l.min_width = Some(LengthSpec::Px(SIDEBAR_EXPANDED_WIDTH));
        l.height = Some(LengthSpec::Fill);
        l.flex_shrink = Some(0.0);
    }

    view::widget(frame)
        .body(top_group)
        .footer(footer_group)
        .into_any()
}

fn nav_sidebar_item(
    label: &'static str,
    icon: Icon,
    target: Route,
    snap: NavSidebarSnapshot,
    badge_count: usize,
    crimson_badge: bool,
) -> view::AnyView {
    let active = snap.is_active(target);
    let mut row = SidebarRow::new(label)
        .state(if active {
            SidebarRowState::Active
        } else {
            SidebarRowState::Idle
        })
        .size(ControlSize::Medium);
    row.style.radius = Some(RadiusTier::Md);
    if active {
        row.style.foreground = Some(SemanticColorRole::Text);
    }

    let leading = view::widget(SidebarRowIcon::new(icon));
    let mut row_el = view::widget(row).leading(leading);
    if badge_count > 0 {
        let badge = if crimson_badge {
            crimson_pill_badge(badge_count.to_string())
        } else {
            let mut badge_num = Text::new(badge_count.to_string())
                .typography(TypeRole::Meta)
                .text_weight(TextWeight::Medium);
            badge_num.style.foreground = Some(SemanticColorRole::Muted);
            Arc::make_mut(&mut badge_num.style.layout).white_space = WhiteSpaceSpec::Nowrap;
            view::widget(
                Stack::row(0.0)
                    .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                    .radius(RadiusTier::Full)
                    .surface(SemanticColorRole::Raised)
                    .border(SemanticColorRole::BorderSoft, HAIRLINE)
                    .with_layout(|l| {
                        l.align_items = AlignSpec::Center;
                        l.justify_content = JustifySpec::Center;
                        l.flex_shrink = Some(0.0);
                        l.pointer_events = Some(PointerEventsSpec::None);
                    }),
            )
            .children((view::widget(badge_num),))
            .into_any()
        };
        row_el = row_el.trailing(badge);
    }

    row_el
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, AppAction::Navigate(target));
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

/// Helper for rendering an icon glyph tinted with Anineko's sky-blue accent.
#[allow(dead_code)]
pub(crate) fn accent_icon_glyph(icon: Icon, size: f32) -> view::AnyView {
    view::widget(IconGlyph::new(icon).size(size).style(NodeStyle {
        foreground: Some(SemanticColorRole::Accent),
        ..NodeStyle::default()
    }))
    .into_any()
}
