//! Anineko desktop typography helpers, hairline dividers, pill badges,
//! media overlay styles, and Tabler icons.

use std::sync::Arc;

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, heading_row};
use nana_ui::runtime::{
    AlignSpec, Button, ControlSize, Divider, LayoutStyle, LengthSpec, MediaTransportIcons,
    NodeStyle, PositionSpec, RadiusTier, SemanticColorRole, SemanticPaint, Stack, StatusBadge,
    StatusTone, Text, ViewContext, WhiteSpaceSpec, WordBreakSpec,
};
use nana_ui::theme::{
    SemanticColorMix, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole,
};

pub(crate) const HAIRLINE: f32 = nana_ui::theme::HAIRLINE;

// Tabler icons (tree-shaken by linker; only referenced icons enter the binary).
pub(crate) use nana_ui::icons_tabler::{
    ADJUSTMENTS_HORIZONTAL as ADJUSTMENTS_ICON, ALERT_CIRCLE as ALERT_CIRCLE_ICON,
    ALERT_TRIANGLE as ALERT_TRIANGLE_ICON, ARCHIVE as ARCHIVE_ICON, ARROW_DOWN as ARROW_DOWN_ICON,
    ARROW_LEFT as BACK_ICON, ARROW_UP as ARROW_UP_ICON, ARROWS_MAXIMIZE as FULLSCREEN_ICON,
    ARROWS_MINIMIZE as FULLSCREEN_EXIT_ICON, ASPECT_RATIO as PAGE_FULLSCREEN_ICON,
    BOLT as VSR_ICON, CALENDAR as CALENDAR_ICON, CHART_LINE as CHART_LINE_ICON,
    CHECK as CHECK_ICON, CHEVRON_LEFT as CHEVRON_LEFT_ICON, CHEVRON_RIGHT as CHEVRON_RIGHT_ICON,
    CIRCLE as CIRCLE_ICON, CIRCLE_ARROW_DOWN as CIRCLE_ARROW_DOWN_ICON,
    CIRCLE_CHECK as CIRCLE_CHECK_ICON, CLOCK as CLOCK_ICON, CLOUD_DOWNLOAD as CLOUD_DOWNLOAD_ICON,
    COMPASS as DISCOVER_ICON, CPU as GPU_ICON, DOWNLOAD as DOWNLOAD_ICON, FILES as FILES_ICON,
    FILTER as FILTER_ICON,
    FOLDER_OPEN as FOLDER_OPEN_ICON, HDR as HDR_ICON, HOME as HOME_ICON,
    INFO_CIRCLE as INFO_CIRCLE_ICON, LAYOUT_GRID as LAYOUT_GRID_ICON,
    LAYOUT_SIDEBAR_LEFT_COLLAPSE as SIDEBAR_COLLAPSE_ICON,
    LAYOUT_SIDEBAR_LEFT_EXPAND as SIDEBAR_EXPAND_ICON, LINK as LINK_ICON, LIST as LIST_ICON,
    MOON as MOON_ICON, PICTURE_IN_PICTURE as PIP_ICON,
    PICTURE_IN_PICTURE_OFF as PIP_EXIT_ICON, PLAYER_PAUSE as PAUSE_ICON, PLAYER_PLAY as PLAY_ICON,
    PLAYLIST as PLAYLIST_ICON, PLUS as PLUS_ICON,
    REFRESH as REFRESH_ICON, SEARCH as SEARCH_ICON, SERVER as SERVER_ICON,
    SETTINGS as SETTINGS_ICON, SPARKLES as SPARKLES_ICON, STAR as STAR_ICON,
    SUBTITLES as SUBTITLES_ICON, SUN as SUN_ICON, TRASH as TRASH_ICON, USERS as USERS_ICON,
    VIDEO as VIDEO_ICON, VOLUME as VOLUME_ICON, VOLUME_OFF as VOLUME_OFF_ICON, X as CLOSE_ICON,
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

/// 1px horizontal hairline divider separating sections or rows.
pub(crate) fn hairline_divider() -> view::El<Divider> {
    view::widget(Divider::horizontal())
}

/// Clean section header backed by NanaUI `heading_row` (no decorative underline).
pub(crate) fn section_header(
    title: &str,
    subtitle: &str,
    trailing: impl IntoView + 'static,
) -> view::AnyView {
    let left = view::widget(
        Stack::row(0.0)
            .gap_step(SpacingStep::Md)
            .with_layout(|l| {
                l.align_items = AlignSpec::Baseline;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.flex_grow = Some(1.0);
            }),
    )
    .children((
        view::widget(section_title(title)),
        view::widget(muted_text(subtitle)),
    ));

    heading_row(left, trailing).into_any()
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
    let mut text = styled_text(label, TypeRole::Meta, TextWeight::Medium, Some(role), Some(1));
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

/// Subtle dark translucent hairline border (`rgba(255,255,255,0.08)`) for the black cinema stage,
/// avoiding a harsh white outline in Light mode.
pub(crate) fn apply_cinema_stage_border_style(l: &mut LayoutStyle) {
    l.theme.border_width = Some(ThemeExpr::token(ThemeToken::Border(
        nana_ui::theme::BorderWidth::Hairline,
    )));
    l.paint_colors.border = Some(crate::theme::paint_rgba([1.0, 1.0, 1.0, 0.08]));
}

/// Layered dark scrim over Hero atmospheric backdrops (`0.34` alpha) for crisp white copy
/// while letting anime artwork breathe on the right half.
pub(crate) fn apply_hero_scrim_style(l: &mut LayoutStyle) {
    l.paint_colors.background = Some(crate::theme::paint_rgba([0.035, 0.035, 0.045, 0.34]));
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

/// Minimalist ghost pill action button.
pub(crate) fn ghost_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into()).kind(ButtonKind::Ghost).size(size)
}

/// High-contrast Seanime primary pill CTA button (`HighlightText` on `Highlight`).
pub(crate) fn primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
}

/// Anineko sky-blue brand CTA pill button (`AccentText` on `Accent`).
#[allow(dead_code)]
pub(crate) fn accent_button(label: impl Into<String>, size: ControlSize) -> Button {
    let mut btn = Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
        .colors_from_style();
    btn.style.foreground = Some(SemanticColorRole::AccentText);
    btn.style.background = Some(SemanticColorRole::Accent);
    btn.style.interaction.hovered.background = Some(SemanticColorRole::AccentStrong);
    btn.style.interaction.pressed.background = Some(SemanticColorRole::AccentOnSoft);
    btn
}

/// Restrained neutral pill button (`Text` on `Hover`/`Background` + `1px BorderSoft`).
pub(crate) fn secondary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Subtle)
        .size(size)
}

/// Fixed-contrast primary CTA for dark Hero/media banners in both Dark & Light modes
/// (`#09090B` ink on `#FAFAFA` pill, never inverting when Light mode is active).
pub(crate) fn media_primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    let mut btn = Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
        .colors_from_style();
    btn.style.foreground = None;
    btn.style.background = Some(SemanticColorRole::OnMedia);
    btn.style.interaction.hovered.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.88));
    btn.style.interaction.pressed.background_mix =
        Some(SemanticColorMix::alpha(SemanticColorRole::OnMedia, 0.78));
    let l = Arc::make_mut(&mut btn.style.layout);
    l.paint_colors.color = Some(crate::theme::paint_rgba([0.035, 0.035, 0.043, 1.0]));
    l.flex_shrink = Some(0.0);
    btn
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

/// Theme-invariant pill selector for dark Hero/media headers (`media_primary_button` when selected).
pub(crate) fn media_filter_pill(
    label: impl Into<String>,
    selected: bool,
    on_click: impl Fn(&mut ViewContext<'_, Button>) + Send + 'static,
) -> view::AnyView {
    let btn = if selected {
        media_primary_button(label, ControlSize::Small)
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
