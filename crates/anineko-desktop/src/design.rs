//! Anineko desktop typography helpers, hairline dividers, pill badges,
//! and Tabler icons.

use std::sync::Arc;

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    AlignSpec, Button, ControlSize, Divider, JustifySpec, LengthSpec, MediaTransportIcons,
    NodeStyle, PositionSpec, RadiusTier, SemanticColorRole, SemanticPaint, Stack, Text,
    WhiteSpaceSpec, WordBreakSpec,
};
use nana_ui::theme::{BorderWidth, TextWeight, ThemeExpr, ThemeToken, TypeRole};

pub(crate) const HAIRLINE: f32 = nana_ui::theme::HAIRLINE;

// Tabler icons (tree-shaken by linker; only referenced icons enter the binary).
pub(crate) use nana_ui::icons_tabler::{
    ARCHIVE as ARCHIVE_ICON, ARROW_LEFT as BACK_ICON, ARROWS_MAXIMIZE as FULLSCREEN_ICON,
    ARROWS_MINIMIZE as FULLSCREEN_EXIT_ICON, ASPECT_RATIO as PAGE_FULLSCREEN_ICON,
    BOLT as VSR_ICON, CALENDAR as CALENDAR_ICON, CHART_LINE as CHART_LINE_ICON,
    CHECK as CHECK_ICON, CIRCLE as CIRCLE_ICON, CIRCLE_ARROW_DOWN as CIRCLE_ARROW_DOWN_ICON,
    CIRCLE_CHECK as CIRCLE_CHECK_ICON, CLOCK as CLOCK_ICON, CLOUD_DOWNLOAD as CLOUD_DOWNLOAD_ICON,
    COMPASS as DISCOVER_ICON, CPU as GPU_ICON, DOWNLOAD as DOWNLOAD_ICON, FILES as FILES_ICON,
    FILTER as FILTER_ICON, FOLDER_OPEN as FOLDER_OPEN_ICON, HDR as HDR_ICON,
    LAYOUT_GRID as LAYOUT_GRID_ICON, LINK as LINK_ICON, LIST as LIST_ICON, MOON as MOON_ICON,
    PICTURE_IN_PICTURE as PIP_ICON, PICTURE_IN_PICTURE_OFF as PIP_EXIT_ICON,
    PLAYER_PAUSE as PAUSE_ICON, PLAYER_PLAY as PLAY_ICON, PLAYLIST as PLAYLIST_ICON,
    PLUS as PLUS_ICON, REFRESH as REFRESH_ICON, SEARCH as SEARCH_ICON, SERVER as SERVER_ICON,
    SETTINGS as SETTINGS_ICON, SPARKLES as SPARKLES_ICON, SUN as SUN_ICON, TRASH as TRASH_ICON,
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

/// Clean section header with title + quiet subtitle on the left and optional trailing element.
pub(crate) fn section_header(
    title: &str,
    subtitle: &str,
    trailing: impl IntoView + 'static,
) -> view::AnyView {
    let left = view::widget(Stack::row(10.0).with_layout(|l| {
        l.align_items = AlignSpec::Baseline;
        l.min_width = Some(LengthSpec::Px(0.0));
        l.flex_grow = Some(1.0);
    }))
    .children((
        view::widget(section_title(title)),
        view::widget(muted_text(subtitle)),
    ));

    let bar = view::widget(Stack::row(12.0).width(LengthSpec::Fill).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.justify_content = JustifySpec::SpaceBetween;
        l.padding_bottom = Some(LengthSpec::Px(8.0));
    }))
    .children((left, trailing));

    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .border(SemanticColorRole::BorderSoft, HAIRLINE)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.border_sides.top_width = Some(0.0);
                l.border_sides.left_width = Some(0.0);
                l.border_sides.right_width = Some(0.0);
                l.theme.border_bottom_width =
                    Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
            }),
    )
    .children((bar,))
    .into_any()
}

/// Full-pill tag (`RadiusTier::Full` everywhere).
pub(crate) fn quiet_badge(
    label: impl Into<String>,
    bg: SemanticColorRole,
    fg: SemanticColorRole,
) -> view::AnyView {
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

/// Minimalist ghost pill action button.
pub(crate) fn ghost_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into()).kind(ButtonKind::Ghost).size(size)
}

/// Primary Halo pill CTA button (`AccentText` on `Accent`).
pub(crate) fn primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
}

/// Restrained neutral pill button (`Text` on `Hover`/`Background` + `1px BorderSoft`).
pub(crate) fn secondary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Subtle)
        .size(size)
}

/// Builds a full-bleed `Absolute` overlay [`Button`] hit target opted into
/// [`Button::colors_from_style`] so NanaUI's `ButtonKind::Ghost` recipe does
/// not overwrite custom hover/press/focus backgrounds during projection.
pub(crate) fn overlay_hit_button(
    radius: Option<RadiusTier>,
    configure: impl FnOnce(&mut NodeStyle),
) -> Button {
    let mut btn = Button::new("")
        .kind(ButtonKind::Ghost)
        .size(ControlSize::Small)
        .colors_from_style();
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
        if radius == Some(RadiusTier::Full) {
            l.paint.border_radii = Some(crate::capsule::full_pill_radii());
        }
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
