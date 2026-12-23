//! Anineko desktop typography helpers, hairline dividers, pill badges,
//! media overlay styles, and Tabler icons.

use std::sync::Arc;

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, css, heading_row};
use nana_ui::runtime::{
    AlignSpec, Button, ControlSize, LayoutStyle, LengthSpec, MediaTransportIcons, NodeStyle,
    PositionSpec, RadiusTier, SemanticColorRole, SemanticPaint, Stack, StatusBadge, StatusTone,
    Text, ViewContext, WhiteSpaceSpec, WordBreakSpec,
};
use nana_ui::theme::{SemanticColorMix, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole};

pub(crate) const HAIRLINE: f32 = nana_ui::theme::HAIRLINE;

// Tabler icons (tree-shaken by linker; only referenced icons enter the binary).
pub(crate) use nana_ui::icons_tabler::{
    ADJUSTMENTS_HORIZONTAL as ADJUSTMENTS_ICON, ALERT_CIRCLE as ALERT_CIRCLE_ICON,
    ALERT_TRIANGLE as ALERT_TRIANGLE_ICON, ARCHIVE as ARCHIVE_ICON, ARROW_DOWN as ARROW_DOWN_ICON,
    ARROW_LEFT as BACK_ICON, ARROW_RIGHT as FORWARD_ICON, ARROW_UP as ARROW_UP_ICON,
    ARROWS_MAXIMIZE as FULLSCREEN_ICON, ARROWS_MINIMIZE as FULLSCREEN_EXIT_ICON,
    ASPECT_RATIO as PAGE_FULLSCREEN_ICON, BOLT as VSR_ICON, BOOK_2 as BOOK_ICON,
    CALENDAR as CALENDAR_ICON, CHART_LINE as CHART_LINE_ICON, CHECK as CHECK_ICON,
    CHECKLIST as CHECKLIST_ICON, CHEVRON_LEFT as CHEVRON_LEFT_ICON,
    CHEVRON_RIGHT as CHEVRON_RIGHT_ICON, CIRCLE as CIRCLE_ICON,
    CIRCLE_ARROW_DOWN as CIRCLE_ARROW_DOWN_ICON, CIRCLE_CHECK as CIRCLE_CHECK_ICON,
    CLOCK as CLOCK_ICON, CLOUD_DOWNLOAD as CLOUD_DOWNLOAD_ICON, COMPASS as DISCOVER_ICON,
    CPU as GPU_ICON, DOTS as DOTS_ICON, DOWNLOAD as DOWNLOAD_ICON, FILES as FILES_ICON,
    FILTER as FILTER_ICON, FOLDER_OPEN as FOLDER_OPEN_ICON, GRIP_VERTICAL as GRIP_ICON,
    HDR as HDR_ICON, HOME as HOME_ICON, INFO_CIRCLE as INFO_CIRCLE_ICON, KEYBOARD as KEYBOARD_ICON,
    LAYOUT_GRID as LAYOUT_GRID_ICON, LAYOUT_SIDEBAR_LEFT_COLLAPSE as SIDEBAR_COLLAPSE_ICON,
    LAYOUT_SIDEBAR_LEFT_EXPAND as SIDEBAR_EXPAND_ICON, LINK as LINK_ICON, LIST as LIST_ICON,
    MOON as MOON_ICON, PALETTE as PALETTE_ICON, PICTURE_IN_PICTURE as PIP_ICON,
    PICTURE_IN_PICTURE_OFF as PIP_EXIT_ICON, PLAYER_PAUSE as PAUSE_ICON, PLAYER_PLAY as PLAY_ICON,
    PLAYLIST as PLAYLIST_ICON, PLUS as PLUS_ICON, REFRESH as REFRESH_ICON, RSS as RSS_ICON,
    SEARCH as SEARCH_ICON, SERVER as SERVER_ICON, SETTINGS as SETTINGS_ICON,
    SPARKLES as SPARKLES_ICON, SQUARE as SQUARE_ICON, SQUARE_CHECK as SQUARE_CHECK_ICON,
    STAR as STAR_ICON, SUN as SUN_ICON, TOOL as TOOL_ICON, TRASH as TRASH_ICON, USER as USER_ICON,
    USERS as USERS_ICON, VIDEO as VIDEO_ICON, VOLUME as VOLUME_ICON, VOLUME_OFF as VOLUME_OFF_ICON,
    X as CLOSE_ICON,
};

/// Editorial text builder with proper shrinkable `min_width = 0` and clean word wrapping.
pub(crate) fn styled_text(
    value: impl Into<String>,
    role: TypeRole,
    text_weight: TextWeight,
    color: Option<SemanticColorRole>,
    clamp: Option<u16>,
) -> Text {
    let mut text = Text::new(value.into())
        .typography(role)
        .text_weight(text_weight);
    let layout = Arc::make_mut(&mut text.style.layout);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.text_ext.line_clamp = clamp;
    layout.text_ext.word_break = Some(WordBreakSpec::BreakWord);
    if let Some(fg) = color {
        text.style.foreground = Some(fg);
    }
    text
}

pub(crate) fn body_text(value: impl Into<String>) -> Text {
    styled_text(value, TypeRole::Body, TextWeight::Regular, None, None)
}

/// Explanatory sentence that wraps in full; [`muted_text`] is the one-line variant.
pub(crate) fn prose_text(value: impl Into<String>) -> Text {
    styled_text(
        value,
        TypeRole::Meta,
        TextWeight::Regular,
        Some(SemanticColorRole::Muted),
        None,
    )
}

pub(crate) fn muted_text(value: impl Into<String>) -> Text {
    styled_text(
        value,
        TypeRole::Meta,
        TextWeight::Regular,
        Some(SemanticColorRole::Muted),
        Some(1),
    )
}

pub(crate) fn meta_text(value: impl Into<String>, color: SemanticColorRole) -> Text {
    styled_text(
        value,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(color),
        Some(1),
    )
}

pub(crate) fn section_title(value: impl Into<String>) -> Text {
    styled_text(
        value,
        TypeRole::Section,
        TextWeight::Semibold,
        None,
        Some(1),
    )
}

/// Light text rendered directly over dark cinematic artwork / hero scrims.
/// Uses `SemanticColorRole::OnMedia` so it stays crisp white in both Light and Dark themes.
pub(crate) fn on_media_text(
    value: impl Into<String>,
    role: TypeRole,
    text_weight: TextWeight,
    clamp: Option<u16>,
) -> Text {
    styled_text(
        value,
        role,
        text_weight,
        Some(SemanticColorRole::OnMedia),
        clamp,
    )
}

/// Clean editorial section header backed by NanaUI `heading_row` (no decorative underline;
/// omits subtitle completely when empty for Seanime-level breathing room).
pub(crate) fn section_header(
    title: &str,
    subtitle: &str,
    trailing: impl IntoView + 'static,
) -> view::AnyView {
    let title_view = view::widget(section_title(title));
    let left: view::AnyView = if subtitle.trim().is_empty() {
        title_view.into_any()
    } else {
        view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
            l.align_items = AlignSpec::Baseline;
            l.min_width = Some(LengthSpec::Px(0.0));
            l.flex_grow = Some(1.0);
        }))
        .children((title_view, view::widget(muted_text(subtitle))))
        .into_any()
    };

    heading_row(left, trailing).into_any()
}

/// Consistent top-level page header for non-Hero routes (`Title = 24px Bold` + optional pill/summary + trailing controls).
pub(crate) fn page_header(
    title: &str,
    badge: Option<view::AnyView>,
    trailing: impl IntoView + 'static,
) -> view::AnyView {
    let mut title_view = styled_text(title, TypeRole::Title, TextWeight::Bold, None, Some(1));
    Arc::make_mut(&mut title_view.style.layout).white_space = WhiteSpaceSpec::Nowrap;

    let left = view::widget(Stack::row(0.0).gap_step(SpacingStep::Md).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_wrap = nana_ui::runtime::FlexWrap::Wrap;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .with(|row| {
        row.add(view::widget(title_view));
        if let Some(b) = badge {
            row.add(b);
        }
    });

    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.justify_content = nana_ui::runtime::JustifySpec::SpaceBetween;
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((left, trailing))
    .into_any()
}

/// Non-interactive compact status legend item (`8px` colored dot + muted label).
pub(crate) fn legend_dot_item(color: SemanticColorRole, label: &str) -> view::AnyView {
    let dot = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(8.0))
            .height(LengthSpec::Px(8.0))
            .radius(RadiusTier::Full)
            .surface(color)
            .with_layout(|l| l.flex_shrink = Some(0.0)),
    );
    let mut txt = muted_text(label);
    Arc::make_mut(&mut txt.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    view::widget(Stack::row(0.0).gap_step(SpacingStep::Xs).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    }))
    .children((dot, view::widget(txt)))
    .into_any()
}

/// Full-pill tag (`RadiusTier::Full` everywhere) using theme spacing steps.
pub(crate) fn quiet_badge(
    label: impl Into<String>,
    bg: SemanticColorRole,
    fg: SemanticColorRole,
) -> view::AnyView {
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

/// Soft semantic-tinted full-pill badge (0.10 opacity tint via `SemanticColorMix`, High Contrast safe).
pub(crate) fn soft_tint_badge(label: impl Into<String>, role: SemanticColorRole) -> view::AnyView {
    let mut text = styled_text(
        label,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(role),
        Some(1),
    );
    Arc::make_mut(&mut text.style.layout).white_space = WhiteSpaceSpec::Nowrap;
    let mut style = NodeStyle::default();
    style.interaction.base.background_mix = Some(SemanticColorMix::alpha(role, 0.10));
    let row = Stack::row(0.0)
        .style(style)
        .gap_step(SpacingStep::Xs)
        .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
        .radius(RadiusTier::Full)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        });
    view::widget(row).children((view::widget(text),)).into_any()
}

/// Official NanaUI `StatusBadge` wrapped as `AnyView`.
#[allow(dead_code)]
pub(crate) fn status_pill(label: impl Into<String>, tone: StatusTone) -> view::AnyView {
    view::widget(StatusBadge::new(label.into(), tone)).into_any()
}

/// Centralized dark media-overlay scrim (`paint_rgba` isolated to media-artwork overlays).
pub(crate) fn apply_media_scrim_style(l: &mut LayoutStyle, alpha: f32, border_alpha: f32) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([0.04, 0.06, 0.09, alpha]));
    if border_alpha > 0.0 {
        l.theme.border_width = Some(ThemeExpr::token(ThemeToken::Border(
            nana_ui::theme::BorderWidth::Hairline,
        )));
        l.paint_colors.border = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, border_alpha]));
    }
}

/// Centralized deep cinema canvas fill (`#06080C`) for video stages without leaking RGB literals across views.
pub(crate) fn apply_cinema_canvas_style(l: &mut LayoutStyle) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([0.025, 0.032, 0.048, 1.0]));
}

/// Centralized dark-tinted emerald origin badge for artwork corners (`本地添加`).
pub(crate) fn apply_media_emerald_badge_style(l: &mut LayoutStyle) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([0.07, 0.24, 0.19, 0.94]));
    l.theme.border_width = Some(ThemeExpr::token(ThemeToken::Border(
        nana_ui::theme::BorderWidth::Hairline,
    )));
    l.paint_colors.border = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, 0.16]));
}

/// Low-interference Seanime dark translucent badge scrim (`rgba(9,9,11,0.78)` + subtle white hairline).
pub(crate) fn apply_badge_dark_scrim_style(l: &mut LayoutStyle) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([0.035, 0.035, 0.043, 0.80]));
    l.theme.border_width = Some(ThemeExpr::token(ThemeToken::Border(
        nana_ui::theme::BorderWidth::Hairline,
    )));
    l.paint_colors.border = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, 0.12]));
}

/// Subtle translucent border on posters placed over dark atmospheric media backdrops.
pub(crate) fn apply_media_poster_border_style(l: &mut LayoutStyle) {
    l.theme.border_width = Some(ThemeExpr::token(ThemeToken::Border(
        nana_ui::theme::BorderWidth::Hairline,
    )));
    l.paint_colors.border = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, 0.16]));
}

/// Subtle translucent progress track over blurred continue-watching media thumbnails.
pub(crate) fn apply_media_progress_track_style(l: &mut LayoutStyle) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, 0.22]));
}

/// Seamless bottom fade blending Hero artwork into the active theme's `Background` canvas
/// (works in both Obsidian Dark `#09090B` and Editorial Zinc Light `#FAFAFB`).
pub(crate) fn hero_bottom_fade() -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .surface(SemanticColorRole::Background)
            .with_layout(|l| {
                l.position = PositionSpec::Absolute;
                l.offset_left = Some(LengthSpec::Px(0.0));
                l.offset_right = Some(LengthSpec::Px(0.0));
                l.offset_bottom = Some(LengthSpec::Px(0.0));
                l.height = Some(LengthSpec::Percent(30.0));
                l.pointer_events = Some(nana_ui::runtime::PointerEventsSpec::None);
            }),
    )
    .css(css! {
        mask-image: linear-gradient(180deg, rgba(255, 255, 255, 0.0) 0%, rgba(255, 255, 255, 0.35) 50%, rgba(255, 255, 255, 1.0) 100%);
    })
    .into_any()
}

/// Left directional dark vignette over Hero artwork so `OnMedia` white typography reads cleanly
/// while letting the right side of the anime artwork shine clearly.
pub(crate) fn hero_left_scrim() -> view::AnyView {
    view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(75.0));
        l.pointer_events = Some(nana_ui::runtime::PointerEventsSpec::None);
    }))
    .css(css! {
        background: linear-gradient(90deg, rgba(9, 9, 11, 0.88) 0%, rgba(9, 9, 11, 0.56) 56%, rgba(9, 9, 11, 0.0) 100%);
    })
    .into_any()
}

/// Subtle top edge scrim keeping the floating `36px` transparent titlebar controls legible
/// over bright Hero artwork in both Light and Dark themes.
pub(crate) fn hero_top_scrim() -> view::AnyView {
    view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_right = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.height = Some(LengthSpec::Percent(24.0));
        l.pointer_events = Some(nana_ui::runtime::PointerEventsSpec::None);
    }))
    .css(css! {
        background: linear-gradient(180deg, rgba(9, 9, 11, 0.72) 0%, rgba(9, 9, 11, 0.0) 100%);
    })
    .into_any()
}

/// Quiet bottom linear gradient over 2:3 posters and calendar artwork cells so bottom labels
/// remain crisp without boxed pill borders.
pub(crate) fn poster_bottom_scrim() -> view::AnyView {
    view::widget(Stack::row(0.0).with_layout(|l| {
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_right = Some(LengthSpec::Px(0.0));
        l.offset_bottom = Some(LengthSpec::Px(0.0));
        l.height = Some(LengthSpec::Percent(42.0));
        l.pointer_events = Some(nana_ui::runtime::PointerEventsSpec::None);
    }))
    .css(css! {
        background: linear-gradient(180deg, rgba(9, 9, 11, 0.0) 0%, rgba(9, 9, 11, 0.82) 100%);
    })
    .into_any()
}

/// Minimalist ghost pill action button.
pub(crate) fn ghost_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into()).kind(ButtonKind::Ghost).size(size)
}

/// Primary sky-blue CTA button (`AccentText` on `Accent`, strictly 1 per screen).
pub(crate) fn primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
}

/// Anineko sky-blue brand CTA button (`AccentText` on `Accent`).
#[allow(dead_code)]
pub(crate) fn accent_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
}

/// Restrained neutral button (`Text` on `Raised`/`Surface` + `1px BorderSoft`).
pub(crate) fn secondary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Subtle)
        .size(size)
}

/// Primary CTA for dark Hero/media banners (`ButtonKind::Primary` — restrained sky-blue `Accent`
/// with high-contrast `AccentText` ink).
pub(crate) fn media_primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    let mut btn = Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size);
    Arc::make_mut(&mut btn.style.layout).flex_shrink = Some(0.0);
    btn
}

/// Fixed-contrast secondary glass pill style for `ActionMenu::trigger_style` on dark media banners.
pub(crate) fn media_secondary_trigger_style() -> NodeStyle {
    let mut style = NodeStyle {
        foreground: Some(SemanticColorRole::OnMedia),
        ..NodeStyle::default()
    };
    style.interaction.hovered.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.16));
    style.interaction.pressed.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.24));
    let l = Arc::make_mut(&mut style.layout);
    apply_media_scrim_style(l, 0.64, 0.18);
    l.flex_shrink = Some(0.0);
    style
}

/// Fixed-contrast secondary glass pill for dark Hero/media banners in both Dark & Light modes
/// (`#FAFAFA` ink over translucent dark glass scrim).
pub(crate) fn media_secondary_button(label: impl Into<String>, size: ControlSize) -> Button {
    let mut btn = Button::new(label.into())
        .kind(ButtonKind::Ghost)
        .size(size)
        .colors_from_style();
    btn.style.foreground = Some(SemanticColorRole::OnMedia);
    btn.style.interaction.hovered.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.16));
    btn.style.interaction.pressed.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.24));
    let l = Arc::make_mut(&mut btn.style.layout);
    apply_media_scrim_style(l, 0.64, 0.18);
    l.flex_shrink = Some(0.0);
    btn
}

/// Restrained selector pill for dark Hero/media headers (`ButtonKind::Selected` when active).
pub(crate) fn media_filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let btn = if selected {
        let mut b = Button::new(label.into())
            .kind(ButtonKind::Selected)
            .size(ControlSize::Small);
        Arc::make_mut(&mut b.style.layout).flex_shrink = Some(0.0);
        b
    } else {
        media_secondary_button(label, ControlSize::Small)
    };
    view::widget(btn)
        .on_cx::<nana_ui::runtime::Activate>(move |_, _, cx| on_click(cx))
        .into_any()
}

/// Builds a full-bleed `Absolute` overlay [`Button`] hit target opted into
/// [`Button::colors_from_style`] so NanaUI's `ButtonKind::Ghost` recipe does
/// not overwrite custom hover/press/focus backgrounds during projection.
pub(crate) fn overlay_hit_button(
    accessible_name: impl Into<String>,
    radius: Option<RadiusTier>,
    configure: impl FnOnce(&mut NodeStyle),
) -> Button {
    let mut btn = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .colors_from_style();
    btn.accessible_name = accessible_name.into();
    btn.style.shape = None;
    btn.style.radius = radius;
    btn.style.control_padding_x = None;
    btn.style.control_height = None;
    btn.style.background = None;
    btn.style.border = None;
    btn.style.interaction.hovered = SemanticPaint::default();
    btn.style.interaction.pressed = SemanticPaint::default();
    btn.style.interaction.focused = SemanticPaint::FOCUS_BORDER;
    {
        let l = Arc::make_mut(&mut btn.style.layout);
        l.position = PositionSpec::Absolute;
        l.offset_left = Some(LengthSpec::Px(0.0));
        l.offset_top = Some(LengthSpec::Px(0.0));
        l.width = Some(LengthSpec::Percent(100.0));
        l.height = Some(LengthSpec::Percent(100.0));
    }
    configure(&mut btn.style);
    btn
}

pub(crate) fn transport_icons() -> MediaTransportIcons {
    MediaTransportIcons {
        play: PLAY_ICON,
        pause: PAUSE_ICON,
        volume: VOLUME_ICON,
        volume_muted: VOLUME_OFF_ICON,
        fullscreen: FULLSCREEN_ICON,
        fullscreen_exit: FULLSCREEN_EXIT_ICON,
        settings: SETTINGS_ICON,
    }
}
