//! Anineko's NanaDesign primitives and Left Navigation Sidebar backed by NanaUI components.
//!
//! Provides:
//! - [`surface_card`]: elevated `Card` (`CardKind::Surface`, `RadiusTier::Lg`, `ElevationRole::Surface`, borderless).
//! - [`subtle_row`]: soft `Subtle` `Md` row for structured non-interactive sub-rows.
//! - [`capsule_tab_bar`] / [`capsule_tab_bar_fill`]: official NanaUI `SegmentedControl` + `SegmentedOption`
//!   with `ShapeRecipe::segmented = RadiusTier::Full` capsule touchpoints and auto-wrapping.
//! - [`filter_pill`]: official NanaUI `Chip` with native `Selected` / `Subtle` states.
//! - [`accent_pill_badge`] / [`warning_pill_badge`] / [`emerald_pill_badge`]: full-pill semantic badges.
//! - [`build_nav_sidebar`]: translucent-ready `180px` left navigation column built with NanaUI
//!   `SidebarFrame` + `SidebarRow` (`SidebarRowState::Active` / `Idle`).

use std::sync::Arc;

use anineko_app::{AppAction, Route};
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, Card, Chip, ControlSize, Divider, FlexDirection, IconGlyph, JustifySpec,
    LengthSpec, NodeStyle, PointerEventsSpec, RadiusTier, SegmentedControl, SegmentedOption,
    SegmentedOptionChosen, SemanticColorRole, SidebarFrame, SidebarRow, SidebarRowIcon,
    SidebarRowState, Stack, Text, ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SpacingRole, SpacingStep, TextWeight, TypeRole};
use nana_ui::{CardKind, Icon};

use crate::design::{
    CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, SETTINGS_ICON,
    soft_tint_badge, styled_text,
};
use crate::views::send_action;

/// Clean left navigation sidebar width (`180px`).
pub(crate) const SIDEBAR_WIDTH: f32 = 180.0;

/// Full-pill corner radii (`50%` of short side).
#[must_use]
pub(crate) fn full_pill_radii() -> [LengthSpec; 4] {
    [LengthSpec::Percent(50.0); 4]
}

/// Clean NanaUI `Card` (`CardKind::Surface`, `RadiusTier::Lg`, `ElevationRole::Surface`, no border).
#[must_use]
pub(crate) fn surface_card(gap: impl Into<Option<SpacingStep>>) -> Card {
    let mut card = Card::new().kind(CardKind::Surface);
    card.style.radius = Some(RadiusTier::Lg);
    card.style.set_elevation(Some(ElevationRole::Surface));
    card.style.gap_step = gap.into();
    let l = Arc::make_mut(&mut card.style.layout);
    l.direction = Some(FlexDirection::Column);
    l.align_items = AlignSpec::Stretch;
    l.width = Some(LengthSpec::Fill);
    l.min_width = Some(LengthSpec::Px(0.0));
    card
}

/// Soft interior row inside a `Surface` panel (`Subtle` fill, `Md` radius, theme spacing steps).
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

/// Callback invoked when a [`SegmentedOption`] inside a segmented control is chosen.
pub(crate) type SegmentedSelectCb =
    Box<dyn Fn(&mut ViewContext<'_, SegmentedOption>) + Send + 'static>;

/// Descriptor for one option inside an Anineko [`SegmentedControl`].
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: SegmentedSelectCb,
}

/// Horizontal NanaUI [`SegmentedControl`] (`ShapeRecipe::segmented = RadiusTier::Full` capsule track
/// and active pill, with automatic line wrapping on narrow widths).
pub(crate) fn capsule_tab_bar(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, false)
}

/// Full-width horizontal NanaUI [`SegmentedControl`] where options share equal width.
pub(crate) fn capsule_tab_bar_fill(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, true)
}

fn capsule_tab_bar_inner(items: Vec<CapsuleTabItem>, fill_width: bool) -> view::AnyView {
    let control = SegmentedControl::new()
        .size(ControlSize::Small)
        .fill(fill_width)
        .wrap(true);

    view::widget(control)
        .with(|seg| {
            for item in items {
                let mut opt = SegmentedOption::new(item.label);
                if let Some(ic) = item.icon {
                    opt = opt.icon(ic);
                }
                let cb = item.on_select;
                seg.add(
                    view::widget(opt)
                        .selected(item.active)
                        .on_cx::<SegmentedOptionChosen>(move |_, _, cx| cb(cx)),
                );
            }
        })
        .into_any()
}

/// Official NanaUI [`Chip`] filter button (`Selected` when active, `Subtle` when unselected).
pub(crate) fn filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Chip>) + Send + 'static,
) -> view::AnyView {
    view::widget(
        Chip::new(label.into())
            .selected(selected)
            .size(ControlSize::Small),
    )
    .on_cx::<Activate>(move |_, _, cx| on_click(cx))
    .into_any()
}

/// Reactive state snapshot passed into the left navigation sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NavSidebarSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub active_dl_count: usize,
    pub appearance: nana_ui::ThemeAppearance,
}

impl NavSidebarSnapshot {
    fn is_active(self, target: Route) -> bool {
        self.route == target
            || (matches!(self.route, Route::Watch(_)) && self.previous_route == target)
    }
}

/// Builds Anineko's **180px Left Navigation Sidebar** with NanaUI [`SidebarFrame`] + [`SidebarRow`]:
/// - Transparent over the unified Mica/Acrylic L-frame chrome (no double-alpha seam)
/// - Top group: `我的追番`, `找番`, `缓存` (with numeric pill badge), `本地库`
/// - Footer: hairline divider + `设置`
/// - Uses official [`SidebarRowState::Active`] / [`SidebarRowState::Idle`] and `Activate` events.
pub(crate) fn build_nav_sidebar(snap: NavSidebarSnapshot) -> view::AnyView {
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

    let footer_group = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Sm)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(Divider::horizontal()),
        nav_sidebar_item("设置", SETTINGS_ICON, Route::Settings, snap, 0),
    ));

    let mut frame = SidebarFrame::new();
    frame.style = NodeStyle::default()
        .gap_step(SpacingRole::Attach)
        .padding_step(SpacingStep::Md, SpacingStep::Sm);
    {
        let l = Arc::make_mut(&mut frame.style.layout);
        l.width = Some(LengthSpec::Px(SIDEBAR_WIDTH));
        l.min_width = Some(LengthSpec::Px(SIDEBAR_WIDTH));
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
        row.style.foreground = Some(SemanticColorRole::AccentOnSoft);
    }

    let leading = view::widget(SidebarRowIcon::new(icon));
    let mut row_el = view::widget(row).leading(leading);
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
                .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .surface(badge_bg)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.flex_shrink = Some(0.0);
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        )
        .children((view::widget(badge_num),));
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

/// Helper for rendering an icon glyph tinted with Anineko's Halo accent.
pub(crate) fn accent_icon_glyph(icon: Icon, size: f32) -> view::AnyView {
    view::widget(IconGlyph::new(icon).size(size).style(NodeStyle {
        foreground: Some(SemanticColorRole::Accent),
        ..NodeStyle::default()
    }))
    .into_any()
}
