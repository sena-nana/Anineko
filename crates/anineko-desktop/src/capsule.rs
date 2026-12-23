//! Anineko's NanaDesign v3 primitives and Collapsible Left Navigation Rail (`56px` / `180px`).
//!
//! Provides:
//! - [`surface_card`]: borderless `Card` (`CardKind::Surface`, `RadiusTier::Lg`, `ElevationRole::Surface`).
//! - [`framed_surface_card`]: bordered `Card` (`1px BorderSoft`) for structured tables/inspectors.
//! - [`subtle_row`]: soft `Subtle` `Md` row for structured non-interactive sub-rows.
//! - [`capsule_tab_bar`] / [`capsule_tab_bar_fill`]: backed by NanaUI native `SegmentedControl`.
//! - [`filter_pill`]: backed by NanaUI native `Chip`.
//! - [`accent_pill_badge`] / [`warning_pill_badge`] / [`emerald_pill_badge`] / [`crimson_pill_badge`]:
//!   full-pill semantic badges.
//! - [`mount_nav_sidebar`]: NanaUI `SidebarFrame` in both `56px` icon rail and `180px` expanded mode.

use std::sync::Arc;

use anineko_app::{
    AccountAction, AninekoApp, CacheViewSection, DownloadAction, Route, SettingsAction, ShellAction,
};
use anineko_core::ThemePreference;
use nana_ui::runtime::view::{self, EntityRef, IntoView};
use nana_ui::runtime::{
    Activate, AlignSpec, AppContext, Card, Chip, ContentFit, ControlSize, Divider, Entity,
    FlexDirection, FrameworkError, IconButton, IconGlyph, JustifySpec, LengthSpec, MountedView,
    NodeStyle, PointerEventsSpec, PositionSpec, RadiusTier, SegmentedControl, SegmentedOption,
    SegmentedOptionChosen, SemanticColorRole, SidebarFrame, SidebarRow, SidebarRowIcon,
    SidebarRowState, StableNodeId, Stack, Text, Thumbnail, ViewContext, WhiteSpaceSpec,
};
use nana_ui::theme::{ElevationRole, SpacingRole, SpacingStep, TextWeight, TypeRole, space};
use nana_ui::{ButtonKind, CardKind, Icon, ThemeAppearance};

use crate::design::{
    CALENDAR_ICON, DISCOVER_ICON, DOWNLOAD_ICON, FOLDER_OPEN_ICON, HAIRLINE, HOME_ICON, MOON_ICON,
    RSS_ICON, SEARCH_ICON, SETTINGS_ICON, SIDEBAR_COLLAPSE_ICON, SIDEBAR_EXPAND_ICON, SUN_ICON,
    USER_ICON, on_media_text, soft_tint_badge, styled_text,
};
use crate::layout::LIST_GAP;
use crate::textures::APP_BRAND_SLOT;
use crate::views::send_action;

/// Collapsed Seanime-inspired icon rail width (`56px`).
pub(crate) const SIDEBAR_COLLAPSED_WIDTH: f32 = 56.0;
/// Expanded labeled sidebar width (`180px`).
pub(crate) const SIDEBAR_EXPANDED_WIDTH: f32 = 180.0;

/// Side inset of the collapsed rail (`SpacingStep::Sm`); the active mark sits on the window edge.
const RAIL_INSET: f32 = space::SM;
/// How far a count badge reaches past its icon button.
const RAIL_BADGE_OVERHANG: f32 = 3.0;
const DOT_SIZE: f32 = 7.0;

/// Returns the active sidebar width for `expanded`.
#[must_use]
pub(crate) const fn sidebar_width_for(expanded: bool) -> f32 {
    if expanded {
        SIDEBAR_EXPANDED_WIDTH
    } else {
        SIDEBAR_COLLAPSED_WIDTH
    }
}

/// Clean borderless `Card` (`CardKind::Surface`, `RadiusTier::Lg`, `ElevationRole::Surface`)
/// following NanaUI `look.md` (depth via surface tone & elevation, without noisy box strokes).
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

/// Structured bordered `Card` (`1px BorderSoft`) for data tables & dense inspectors.
#[must_use]
pub(crate) fn framed_surface_card(gap: impl Into<Option<SpacingStep>>) -> Card {
    let mut card = surface_card(gap);
    card.style.border = Some(SemanticColorRole::BorderSoft);
    Arc::make_mut(&mut card.style.layout).border_width = Some(HAIRLINE);
    card
}

/// Soft interior row inside a `Surface` panel (`Subtle` fill, `Md` radius, `1px BorderSoft`).
#[must_use]
pub(crate) fn subtle_row(gap_step: SpacingStep, pad_x: SpacingStep, pad_y: SpacingStep) -> Stack {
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

/// Card holding a list: its inset plus [`list_row`]'s puts the text 16px from the card edge.
#[must_use]
pub(crate) fn list_card() -> Card {
    let mut card = surface_card(SpacingStep::Xs);
    card.style = card.style.padding_step(SpacingStep::Md, SpacingStep::Md);
    card
}

/// Plain row of a [`list_card`]: the card already groups the rows, so they carry no fill or border.
#[must_use]
pub(crate) fn list_row(gap: SpacingStep) -> Stack {
    Stack::row(0.0)
        .gap_step(gap)
        .padding_step(SpacingStep::Md, SpacingStep::Md)
        .width(LengthSpec::Fill)
        .radius(RadiusTier::Sm)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// [`list_row`] for a list inside a padded panel: its text lines up with the panel's own.
pub(crate) fn plain_row(gap: SpacingStep) -> Stack {
    Stack::row(0.0)
        .gap_step(gap)
        .width(LengthSpec::Fill)
        .with_layout(|l| {
            l.padding_top = Some(LengthSpec::Px(space::MD));
            l.padding_bottom = Some(LengthSpec::Px(space::MD));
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

/// Semantic danger full-pill notification badge (`SemanticColorRole::Danger` with crisp `OnMedia` label).
pub(crate) fn crimson_pill_badge(label: impl Into<String>) -> view::AnyView {
    let mut text = on_media_text(label, TypeRole::Meta, TextWeight::Bold, Some(1));
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    view::widget(
        Stack::row(0.0)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Danger)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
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
pub(crate) type SegmentedSelectCb =
    Box<dyn Fn(&mut ViewContext<'_, SegmentedOption>) + Send + 'static>;

/// Descriptor for one option inside [`capsule_tab_bar`] / [`capsule_tab_bar_fill`].
pub(crate) struct CapsuleTabItem {
    pub label: String,
    pub icon: Option<Icon>,
    pub active: bool,
    pub on_select: SegmentedSelectCb,
}

/// Horizontal segmented tab bar backed by NanaUI native `SegmentedControl`.
pub(crate) fn capsule_tab_bar(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, false)
}

/// Full-width horizontal segmented tab bar where options share equal width.
pub(crate) fn capsule_tab_bar_fill(items: Vec<CapsuleTabItem>) -> view::AnyView {
    capsule_tab_bar_inner(items, true)
}

fn capsule_tab_bar_inner(items: Vec<CapsuleTabItem>, fill_width: bool) -> view::AnyView {
    let mut ctrl = SegmentedControl::new()
        .size(ControlSize::Small)
        .fill(fill_width)
        .wrap(!fill_width);
    if fill_width {
        let l = Arc::make_mut(&mut ctrl.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.min_width = Some(LengthSpec::Px(0.0));
    }

    view::widget(ctrl)
        .with(|row| {
            for item in items {
                let mut opt = SegmentedOption::new(item.label.clone()).with_selected(item.active);
                if let Some(ic) = item.icon {
                    opt = opt.icon(ic);
                }
                let cb = item.on_select;
                row.add(
                    view::widget(opt)
                        .selected(item.active)
                        .on_cx::<SegmentedOptionChosen>(move |_, _, cx| cb(cx)),
                );
            }
        })
        .into_any()
}

/// Tabs shared by the three media library surfaces: local shows, downloads and auto-follow rules.
pub(crate) fn library_hub_tabs(app: &AninekoApp) -> view::AnyView {
    let count = |label: &str, n: usize| {
        if n > 0 {
            format!("{label} ({n})")
        } else {
            label.to_owned()
        }
    };
    let on_downloads = matches!(app.nav.route, Route::Cache);
    let section_tab = |section, label, icon| CapsuleTabItem {
        label,
        icon: Some(icon),
        active: on_downloads && app.downloads.section == section,
        on_select: Box::new(move |cx: &mut ViewContext<'_, _>| {
            if !on_downloads {
                send_action(cx, ShellAction::Navigate(Route::Cache));
            }
            send_action(cx, DownloadAction::SetCacheSection(section));
        }),
    };
    capsule_tab_bar(vec![
        CapsuleTabItem {
            label: "本地番剧".into(),
            icon: Some(FOLDER_OPEN_ICON),
            active: !on_downloads,
            on_select: Box::new(|cx| send_action(cx, ShellAction::Navigate(Route::Library))),
        },
        section_tab(
            CacheViewSection::Tasks,
            count("下载任务", app.catalog.downloads.len()),
            DOWNLOAD_ICON,
        ),
        section_tab(
            CacheViewSection::RssSubscriptions,
            count("自动追新", app.rss.store.rules.len()),
            RSS_ICON,
        ),
    ])
}

/// Selectable filter chip backed by NanaUI native `Chip` (restrained `Selected` vs `Subtle`).
pub(crate) fn filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Chip>) + Send + 'static,
) -> view::AnyView {
    let mut chip = Chip::new(label.into())
        .selected(selected)
        .size(ControlSize::Small);
    Arc::make_mut(&mut chip.style.layout).flex_shrink = Some(0.0);
    view::widget(chip)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

/// Reactive state snapshot passed into the collapsible left navigation rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NavSidebarSnapshot {
    pub route: Route,
    pub previous_route: Route,
    pub detail_return_route: Route,
    pub active_dl_count: usize,
    pub failed_dl_count: usize,
    pub today_schedule_count: usize,
    pub expanded: bool,
    pub appearance: ThemeAppearance,
    pub bangumi_connected: bool,
    pub bangumi_assumed_logged_in: bool,
    pub bangumi_sync_busy: bool,
    pub bangumi_session_checking: bool,
    pub bangumi_display_name: Option<String>,
}

impl NavSidebarSnapshot {
    pub(crate) fn is_active(&self, target: Route) -> bool {
        let effective = match self.route {
            Route::Watch(_) => match self.previous_route {
                Route::Detail(_) => self.detail_return_route,
                other => other,
            },
            Route::Detail(_) => self.detail_return_route,
            other => other,
        };
        // Downloads are a tab of the media library, not a destination of their own.
        let effective = match effective {
            Route::Cache => Route::Library,
            other => other,
        };
        effective == target
    }

    pub(crate) fn same_non_route_state(&self, other: &Self) -> bool {
        self.active_dl_count == other.active_dl_count
            && self.failed_dl_count == other.failed_dl_count
            && self.today_schedule_count == other.today_schedule_count
            && self.expanded == other.expanded
            && self.appearance == other.appearance
            && self.bangumi_connected == other.bangumi_connected
            && self.bangumi_assumed_logged_in == other.bangumi_assumed_logged_in
            && self.bangumi_sync_busy == other.bangumi_sync_busy
            && self.bangumi_session_checking == other.bangumi_session_checking
            && self.bangumi_display_name == other.bangumi_display_name
    }
}

/// Mounted entity handles for the 5 primary sidebar route items so switching routes
/// updates active highlights in-place without unmounting/remounting the sidebar.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SidebarRouteHandles {
    Collapsed([(Route, Entity<IconButton>, view::Signal<bool>); 5]),
    Expanded([(Route, Entity<SidebarRow>); 5]),
}

/// Mounts the left navigation rail/sidebar and returns entity handles for in-place route updates.
pub(crate) fn mount_nav_sidebar(
    cx: &mut AppContext,
    host: StableNodeId,
    snap: NavSidebarSnapshot,
) -> Result<(MountedView, SidebarRouteHandles), FrameworkError> {
    if !snap.expanded {
        let ind_sigs = [
            view::signal(snap.is_active(Route::Tracking)),
            view::signal(snap.is_active(Route::Schedule)),
            view::signal(snap.is_active(Route::Discover)),
            view::signal(snap.is_active(Route::Library)),
            view::signal(snap.is_active(Route::Settings)),
        ];
        let (mounted, (r0, r1, r2, r3, r4)) = cx.mount_view(host, || {
            let refs = [
                view::entity_ref::<IconButton>(),
                view::entity_ref::<IconButton>(),
                view::entity_ref::<IconButton>(),
                view::entity_ref::<IconButton>(),
                view::entity_ref::<IconButton>(),
            ];
            let root = build_collapsed_rail(snap, Some(refs), Some(ind_sigs));
            view::with_refs(root, (refs[0], refs[1], refs[2], refs[3], refs[4]))
        })?;
        Ok((
            mounted,
            SidebarRouteHandles::Collapsed([
                (Route::Tracking, r0, ind_sigs[0]),
                (Route::Schedule, r1, ind_sigs[1]),
                (Route::Discover, r2, ind_sigs[2]),
                (Route::Library, r3, ind_sigs[3]),
                (Route::Settings, r4, ind_sigs[4]),
            ]),
        ))
    } else {
        let (mounted, (r0, r1, r2, r3, r4)) = cx.mount_view(host, || {
            let refs = [
                view::entity_ref::<SidebarRow>(),
                view::entity_ref::<SidebarRow>(),
                view::entity_ref::<SidebarRow>(),
                view::entity_ref::<SidebarRow>(),
                view::entity_ref::<SidebarRow>(),
            ];
            let root = build_expanded_sidebar(snap, Some(refs));
            view::with_refs(root, (refs[0], refs[1], refs[2], refs[3], refs[4]))
        })?;
        Ok((
            mounted,
            SidebarRouteHandles::Expanded([
                (Route::Tracking, r0),
                (Route::Schedule, r1),
                (Route::Discover, r2),
                (Route::Library, r3),
                (Route::Settings, r4),
            ]),
        ))
    }
}

/// Updates active route styling across the 5 mounted sidebar items in-place.
pub(crate) fn sync_nav_sidebar_active_route(
    cx: &mut AppContext,
    handles: &SidebarRouteHandles,
    snap: &NavSidebarSnapshot,
) -> Result<(), FrameworkError> {
    match handles {
        SidebarRouteHandles::Collapsed(items) => {
            for &(route, entity, ind_sig) in items {
                let active = snap.is_active(route);
                ind_sig.set_if_changed(active);
                cx.update_component(entity, |btn, _| {
                    apply_rail_route_active(btn, active);
                })?;
            }
        }
        SidebarRouteHandles::Expanded(items) => {
            for &(route, entity) in items {
                let active = snap.is_active(route);
                cx.update_component(entity, |row, _| {
                    apply_sidebar_row_active(row, active);
                })?;
            }
        }
    }
    Ok(())
}

const fn opposite_theme(current: ThemeAppearance) -> ThemePreference {
    match current {
        ThemeAppearance::Dark => ThemePreference::Light,
        _ => ThemePreference::Dark,
    }
}

fn brand_emblem_thumb() -> view::AnyView {
    let mut emblem_thumb = Thumbnail::new(APP_BRAND_SLOT)
        .fit(ContentFit::Contain)
        .label("Anineko");
    emblem_thumb.style.background = None;
    emblem_thumb.style.border = None;
    emblem_thumb.style.radius = None;
    let l = Arc::make_mut(&mut emblem_thumb.style.layout);
    l.width = Some(LengthSpec::Px(24.0));
    l.height = Some(LengthSpec::Px(24.0));
    l.min_width = Some(LengthSpec::Px(24.0));
    l.min_height = Some(LengthSpec::Px(24.0));
    l.flex_shrink = Some(0.0);
    view::widget(emblem_thumb).into_any()
}

fn build_collapsed_rail(
    snap: NavSidebarSnapshot,
    refs: Option<[EntityRef<IconButton>; 5]>,
    ind_sigs: Option<[view::Signal<bool>; 5]>,
) -> view::AnyView {
    let is_dark = snap.appearance == ThemeAppearance::Dark;
    let opposite_theme = opposite_theme(snap.appearance);
    let top_brand = view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::Center;
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((brand_emblem_thumb(),));

    let dl_badge_count = if snap.failed_dl_count > 0 {
        snap.failed_dl_count
    } else {
        snap.active_dl_count
    };
    let dl_badge_danger = snap.failed_dl_count > 0;

    let body_items = view::widget(
        Stack::column(0.0)
            .gap_step(LIST_GAP)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        rail_route_item(
            "首页",
            HOME_ICON,
            Route::Tracking,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[0]),
            ind_sigs.map(|s| s[0]),
        ),
        rail_route_item(
            "放送日历",
            CALENDAR_ICON,
            Route::Schedule,
            &snap,
            snap.today_schedule_count,
            false,
            false,
            refs.map(|r| r[1]),
            ind_sigs.map(|s| s[1]),
        ),
        rail_route_item(
            "找番",
            DISCOVER_ICON,
            Route::Discover,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[2]),
            ind_sigs.map(|s| s[2]),
        ),
        rail_route_item(
            "媒体库",
            FOLDER_OPEN_ICON,
            Route::Library,
            &snap,
            dl_badge_count,
            true,
            dl_badge_danger,
            refs.map(|r| r[3]),
            ind_sigs.map(|s| s[3]),
        ),
        view::widget(Divider::horizontal()),
        rail_action_item("搜索番剧或指令 (Ctrl+K)", SEARCH_ICON, |cx| {
            send_action(cx, ShellAction::ToggleCommandPalette);
        }),
    ));

    let bangumi_tip = if snap.bangumi_connected {
        format!(
            "Bangumi · {}",
            snap.bangumi_display_name.as_deref().unwrap_or("已连接")
        )
    } else if snap.bangumi_session_checking {
        "Bangumi 验证凭据中…".into()
    } else {
        "登录 Bangumi".into()
    };
    let bangumi_dot_color = if snap.bangumi_connected {
        Some(SemanticColorRole::Success)
    } else if snap.bangumi_session_checking {
        Some(SemanticColorRole::Accent)
    } else {
        None
    };

    let footer_items = view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Xs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((
        view::widget(Divider::horizontal()),
        rail_status_action_item(bangumi_tip, USER_ICON, bangumi_dot_color, |cx| {
            send_action(cx, AccountAction::OpenBangumiAccountDialog);
        }),
        rail_action_item(
            if is_dark {
                "切换至浅色模式"
            } else {
                "切换至深色模式"
            },
            if is_dark { SUN_ICON } else { MOON_ICON },
            move |cx| {
                send_action(cx, SettingsAction::SetTheme(opposite_theme));
            },
        ),
        rail_action_item("展开侧边栏", SIDEBAR_EXPAND_ICON, |cx| {
            send_action(cx, ShellAction::ToggleSidebarExpanded);
        }),
        rail_route_item(
            "设置",
            SETTINGS_ICON,
            Route::Settings,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[4]),
            ind_sigs.map(|s| s[4]),
        ),
    ));

    let mut frame = SidebarFrame::new();
    frame.style = NodeStyle::default()
        .gap_step(SpacingStep::Md)
        .padding_step(SpacingStep::Sm, SpacingStep::Xl);
    {
        let l = Arc::make_mut(&mut frame.style.layout);
        l.width = Some(LengthSpec::Px(SIDEBAR_COLLAPSED_WIDTH));
        l.min_width = Some(LengthSpec::Px(SIDEBAR_COLLAPSED_WIDTH));
        l.height = Some(LengthSpec::Fill);
        l.flex_shrink = Some(0.0);
    }

    view::widget(frame)
        .top(top_brand)
        .body(body_items)
        .footer(footer_items)
        .into_any()
}

fn apply_rail_route_active(btn: &mut IconButton, active: bool) {
    *btn = btn.clone().kind(if active {
        ButtonKind::Selected
    } else {
        ButtonKind::Ghost
    });
    btn.style.foreground = Some(if active {
        SemanticColorRole::AccentOnSoft
    } else {
        SemanticColorRole::Muted
    });
    btn.style.background = active.then_some(SemanticColorRole::Selected);
}

#[allow(clippy::too_many_arguments)]
fn rail_route_item(
    label: &'static str,
    icon: Icon,
    target: Route,
    snap: &NavSidebarSnapshot,
    badge_count: usize,
    show_badge: bool,
    danger_badge: bool,
    entity_ref: Option<EntityRef<IconButton>>,
    indicator_sig: Option<view::Signal<bool>>,
) -> view::AnyView {
    let active = snap.is_active(target);
    let mut btn = IconButton::new(icon, label)
        .size(ControlSize::Medium)
        .with_tooltip(label)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Sm);
    btn.style.border = None;
    btn.style.interaction.hovered.foreground = Some(SemanticColorRole::Text);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    apply_rail_route_active(&mut btn, active);

    let mut btn_el = view::widget(btn);
    if let Some(r) = entity_ref {
        btn_el = btn_el.entity_ref(r);
    }
    let btn_view =
        btn_el.on_cx::<Activate>(move |_, _, cx| send_action(cx, ShellAction::Navigate(target)));

    let mut indicator = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(3.0))
            .height(LengthSpec::Px(16.0))
            .radius(RadiusTier::Full)
            .surface(SemanticColorRole::Accent)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(-RAIL_INSET));
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    );
    if let Some(sig) = indicator_sig {
        indicator = indicator.visible(sig);
    } else {
        let sig = view::signal(active);
        indicator = indicator.visible(sig);
    }

    let mut children: Vec<view::AnyView> = vec![indicator.into_any(), btn_view.into_any()];

    if badge_count > 0 && show_badge {
        let fg = if danger_badge {
            SemanticColorRole::OnMedia
        } else {
            SemanticColorRole::AccentText
        };
        let bg = if danger_badge {
            SemanticColorRole::Danger
        } else {
            SemanticColorRole::Accent
        };
        let mut badge_num = styled_text(
            badge_count.to_string(),
            TypeRole::Hint,
            TextWeight::Bold,
            Some(fg),
            Some(1),
        );
        Arc::make_mut(&mut badge_num.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        let badge = view::widget(
            Stack::row(0.0)
                .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .surface(bg)
                .with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_right = Some(LengthSpec::Px(-RAIL_BADGE_OVERHANG));
                    l.offset_top = Some(LengthSpec::Px(-RAIL_BADGE_OVERHANG));
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        )
        .children((view::widget(badge_num),));
        children.push(badge.into_any());
    }

    view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children(children)
    .into_any()
}

fn rail_action_item(
    label: impl Into<String>,
    icon: Icon,
    on_click: impl Fn(&mut ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
    let tip = label.into();
    let mut btn = IconButton::new(icon, tip.clone())
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Medium)
        .with_tooltip(tip)
        .colors_from_style();
    btn.style.radius = Some(RadiusTier::Sm);
    btn.style.foreground = Some(SemanticColorRole::Muted);
    btn.style.interaction.hovered.foreground = Some(SemanticColorRole::Text);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    view::widget(btn)
        .on_cx::<Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

fn rail_status_action_item(
    label: String,
    icon: Icon,
    dot_color: Option<SemanticColorRole>,
    on_click: impl Fn(&mut ViewContext<'_, IconButton>) + Send + 'static,
) -> view::AnyView {
    let btn = rail_action_item(label, icon, on_click);
    let Some(color) = dot_color else {
        return btn;
    };
    let dot = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(DOT_SIZE))
            .height(LengthSpec::Px(DOT_SIZE))
            .radius(RadiusTier::Full)
            .surface(color)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_right = Some(LengthSpec::Px(2.0));
                l.offset_top = Some(LengthSpec::Px(2.0));
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    );
    view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Relative;
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((btn, dot))
    .into_any()
}

fn build_expanded_sidebar(
    snap: NavSidebarSnapshot,
    refs: Option<[EntityRef<SidebarRow>; 5]>,
) -> view::AnyView {
    let is_dark = snap.appearance == ThemeAppearance::Dark;
    let opposite_theme = opposite_theme(snap.appearance);
    let mut wordmark = styled_text(
        "Anineko",
        TypeRole::CardTitle,
        TextWeight::Bold,
        None,
        Some(1),
    );
    Arc::make_mut(&mut wordmark.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let top_brand = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Label)
            .padding_step(SpacingStep::Xs, SpacingStep::Xxs)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((brand_emblem_thumb(), view::widget(wordmark)));

    let search_row = view::widget(
        SidebarRow::new("搜索")
            .state(SidebarRowState::Idle)
            .size(ControlSize::Small),
    )
    .leading(view::widget(SidebarRowIcon::new(SEARCH_ICON)))
    .trailing(nana_ui::runtime::view::chord("Ctrl+K"))
    .on_cx::<Activate>(|_, _, cx| {
        send_action(cx, ShellAction::ToggleCommandPalette);
    })
    .into_any();

    let dl_badge_count = if snap.failed_dl_count > 0 {
        snap.failed_dl_count
    } else {
        snap.active_dl_count
    };
    let dl_badge_danger = snap.failed_dl_count > 0;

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
        nav_sidebar_item(
            "首页",
            HOME_ICON,
            Route::Tracking,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[0]),
        ),
        nav_sidebar_item(
            "放送日历",
            CALENDAR_ICON,
            Route::Schedule,
            &snap,
            snap.today_schedule_count,
            false,
            false,
            refs.map(|r| r[1]),
        ),
        nav_sidebar_item(
            "找番",
            DISCOVER_ICON,
            Route::Discover,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[2]),
        ),
        nav_sidebar_item(
            "媒体库",
            FOLDER_OPEN_ICON,
            Route::Library,
            &snap,
            dl_badge_count,
            true,
            dl_badge_danger,
            refs.map(|r| r[3]),
        ),
        view::widget(Divider::horizontal()),
        search_row,
    ));

    let bangumi_label = if snap.bangumi_connected {
        snap.bangumi_display_name
            .clone()
            .unwrap_or_else(|| "Bangumi".to_owned())
    } else if snap.bangumi_session_checking {
        "验证凭据…".to_owned()
    } else {
        "登录 Bangumi".to_owned()
    };
    let bangumi_row = {
        let mut r = view::widget(
            SidebarRow::new(bangumi_label)
                .state(SidebarRowState::Idle)
                .size(ControlSize::Small),
        )
        .leading(view::widget(SidebarRowIcon::new(USER_ICON)));
        if snap.bangumi_connected {
            r = r.trailing(status_dot(SemanticColorRole::Success));
        } else if snap.bangumi_session_checking {
            r = r.trailing(status_dot(SemanticColorRole::Accent));
        }
        r.on_cx::<Activate>(|_, _, cx| {
            send_action(cx, AccountAction::OpenBangumiAccountDialog);
        })
        .into_any()
    };

    let theme_row = view::widget(
        SidebarRow::new(if is_dark {
            "浅色主题"
        } else {
            "深色主题"
        })
        .state(SidebarRowState::Idle)
        .size(ControlSize::Small),
    )
    .leading(view::widget(SidebarRowIcon::new(if is_dark {
        SUN_ICON
    } else {
        MOON_ICON
    })))
    .on_cx::<Activate>(move |_, _, cx| {
        send_action(cx, SettingsAction::SetTheme(opposite_theme));
    })
    .into_any();

    let collapse_row = SidebarRow::new("收起侧栏")
        .state(SidebarRowState::Idle)
        .size(ControlSize::Small);
    let collapse_item = view::widget(collapse_row)
        .leading(view::widget(SidebarRowIcon::new(SIDEBAR_COLLAPSE_ICON)))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, ShellAction::ToggleSidebarExpanded);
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
        bangumi_row,
        theme_row,
        collapse_item,
        nav_sidebar_item(
            "设置",
            SETTINGS_ICON,
            Route::Settings,
            &snap,
            0,
            false,
            false,
            refs.map(|r| r[4]),
        ),
    ));

    let mut frame = SidebarFrame::new();
    frame.style = NodeStyle::default()
        .gap_step(SpacingStep::Md)
        .padding_step(SpacingStep::Md, SpacingStep::Xl);
    {
        let l = Arc::make_mut(&mut frame.style.layout);
        l.width = Some(LengthSpec::Px(SIDEBAR_EXPANDED_WIDTH));
        l.min_width = Some(LengthSpec::Px(SIDEBAR_EXPANDED_WIDTH));
        l.height = Some(LengthSpec::Fill);
        l.flex_shrink = Some(0.0);
    }

    view::widget(frame)
        .top(top_brand)
        .body(top_group)
        .footer(footer_group)
        .into_any()
}

fn apply_sidebar_row_active(row: &mut SidebarRow, active: bool) {
    row.state = if active {
        SidebarRowState::Active
    } else {
        SidebarRowState::Idle
    };
    row.style.foreground = active.then_some(SemanticColorRole::Text);
}

#[allow(clippy::too_many_arguments)]
fn nav_sidebar_item(
    label: &'static str,
    icon: Icon,
    target: Route,
    snap: &NavSidebarSnapshot,
    badge_count: usize,
    show_badge: bool,
    danger_badge: bool,
    entity_ref: Option<EntityRef<SidebarRow>>,
) -> view::AnyView {
    let active = snap.is_active(target);
    let mut row = SidebarRow::new(label).size(ControlSize::Small);
    row.style.radius = Some(RadiusTier::Sm);
    apply_sidebar_row_active(&mut row, active);

    let leading = view::widget(SidebarRowIcon::new(icon));
    let mut row_el = view::widget(row).leading(leading);
    if let Some(r) = entity_ref {
        row_el = row_el.entity_ref(r);
    }
    if badge_count > 0 && show_badge {
        let badge = if danger_badge {
            crimson_pill_badge(badge_count.to_string())
        } else {
            accent_pill_badge(badge_count.to_string(), true)
        };
        row_el = row_el.trailing(badge);
    } else if badge_count > 0 {
        let mut badge_num = Text::new(badge_count.to_string())
            .typography(TypeRole::Meta)
            .text_weight(TextWeight::Medium);
        badge_num.style.foreground = Some(SemanticColorRole::Muted);
        Arc::make_mut(&mut badge_num.style.layout).white_space = WhiteSpaceSpec::Nowrap;
        let badge = view::widget(
            Stack::row(0.0)
                .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
                .radius(RadiusTier::Full)
                .surface(SemanticColorRole::Raised)
                .with_layout(|l| {
                    l.align_items = AlignSpec::Center;
                    l.justify_content = JustifySpec::Center;
                    l.flex_shrink = Some(0.0);
                    l.pointer_events = Some(PointerEventsSpec::None);
                }),
        )
        .children((view::widget(badge_num),))
        .into_any();
        row_el = row_el.trailing(badge);
    }

    row_el
        .on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::Navigate(target));
        })
        .into_any()
}

/// Compact inline status indicator dot (`7×7` circle) with semantic color.
pub(crate) fn status_dot(color: SemanticColorRole) -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(DOT_SIZE))
            .height(LengthSpec::Px(DOT_SIZE))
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
