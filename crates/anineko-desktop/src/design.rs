//! Anti-cardified desktop design tokens, typography helpers, hairline dividers,
//! and Tabler icons for Anineko.
//!
//! Visual rules (Section 2.3):
//! - Continuous `--background` canvas; NO heavy bordered SaaS cards around sections/lists.
//! - Clear typographic hierarchy, breathing whitespace, and 1px hairline dividers.
//! - Poster Art is King: borderless 2:3 vertical posters and 16:9 thumbnails.

use std::sync::Arc;

use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    AlignSpec, Button, ControlSize, Divider, JustifySpec, LengthSpec, MediaTransportIcons,
    RadiusTier, SemanticColorRole, Stack, Text, WordBreakSpec,
};
use nana_ui::theme::{BorderWidth, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole};

pub(crate) const HAIRLINE: f32 = nana_ui::theme::HAIRLINE;

// Tabler icons (tree-shaken by linker; only referenced icons enter the binary).
pub(crate) use nana_ui::icons_tabler::{
    ARROW_LEFT as BACK_ICON, ARROWS_MAXIMIZE as FULLSCREEN_ICON,
    ARROWS_MINIMIZE as FULLSCREEN_EXIT_ICON, CALENDAR as CALENDAR_ICON, CHECK as CHECK_ICON,
    COMPASS as DISCOVER_ICON, DOWNLOAD as DOWNLOAD_ICON, FOLDER as FOLDER_ICON, HOME as HOME_ICON,
    MESSAGE_CIRCLE as DANMAKU_ICON, MOON as MOON_ICON, PLAYER_PAUSE as PAUSE_ICON,
    PLAYER_PLAY as PLAY_ICON, PLUS as PLUS_ICON, SEARCH as SEARCH_ICON, SEND as SEND_ICON,
    SETTINGS as SETTINGS_ICON, SPARKLES as SPARKLES_ICON, SUN as SUN_ICON, TRASH as TRASH_ICON,
    VOLUME as VOLUME_ICON, VOLUME_OFF as VOLUME_OFF_ICON,
};

pub(crate) fn spacing(step: SpacingStep) -> ThemeExpr {
    ThemeExpr::token(ThemeToken::Space(step))
}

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

/// 1px horizontal hairline divider separating sections or flat list rows.
pub(crate) fn hairline_divider() -> view::El<Divider> {
    view::widget(Divider::horizontal())
}

/// Anti-cardified section header: title + quiet subtitle on the left, optional trailing action,
/// underlined by a single 1px hairline.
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

/// Flat hairline row container (bottom 1px hairline only, zero side/top borders or box cards).
pub(crate) fn flat_hairline_row(gap: f32, pad_y: f32) -> Stack {
    Stack::row(gap)
        .width(LengthSpec::Fill)
        .border(SemanticColorRole::BorderSoft, HAIRLINE)
        .with_layout(move |l| {
            l.align_items = AlignSpec::Center;
            l.min_width = Some(LengthSpec::Px(0.0));
            l.padding_top = Some(LengthSpec::Px(pad_y));
            l.padding_bottom = Some(LengthSpec::Px(pad_y));
            l.border_sides.top_width = Some(0.0);
            l.border_sides.left_width = Some(0.0);
            l.border_sides.right_width = Some(0.0);
            l.theme.border_bottom_width =
                Some(ThemeExpr::token(ThemeToken::Border(BorderWidth::Hairline)));
        })
}

/// Quiet inline pill tag (no heavy card border, subtle semantic fill).
pub(crate) fn quiet_badge(
    label: impl Into<String>,
    bg: SemanticColorRole,
    fg: SemanticColorRole,
) -> view::AnyView {
    view::widget(
        Stack::row(4.0)
            .radius(RadiusTier::Sm)
            .surface(bg)
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.padding_left = Some(LengthSpec::Px(7.0));
                l.padding_right = Some(LengthSpec::Px(7.0));
                l.padding_top = Some(LengthSpec::Px(2.0));
                l.padding_bottom = Some(LengthSpec::Px(2.0));
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((view::widget(styled_text(
        label,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(fg),
        Some(1),
    )),))
    .into_any()
}

/// Minimalist ghost/link action button.
pub(crate) fn ghost_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into()).kind(ButtonKind::Ghost).size(size)
}

/// Primary accent CTA button.
pub(crate) fn primary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Primary)
        .size(size)
}

/// Secondary subtle button (used sparingly for secondary CTAs).
pub(crate) fn secondary_button(label: impl Into<String>, size: ControlSize) -> Button {
    Button::new(label.into())
        .kind(ButtonKind::Subtle)
        .size(size)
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
