use crate::capsule::subtle_row;
use crate::design::{
    ARROW_DOWN_ICON, ARROW_UP_ICON, GRIP_ICON, muted_text, primary_button, secondary_button,
    styled_text,
};
use crate::views::send_action;
use anineko_app::{AninekoApp, ShellAction};
use anineko_core::HomeSectionKind;
use nana_ui::ButtonKind;
use nana_ui::runtime::view::{self, IntoView, footer_bar, signal, switch};
use nana_ui::runtime::{
    Activate, AlignSpec, ControlSize, IconButton, IconGlyph, JustifySpec, LengthSpec, NodeStyle,
    ReorderItem, ReorderList, ReorderListEvent, SemanticColorRole, Stack, ToggleChanged,
};
use nana_ui::theme::{SpacingStep, TextWeight, TypeRole};

pub(crate) fn home_section_key(kind: HomeSectionKind) -> &'static str {
    match kind {
        HomeSectionKind::Hero => "hero",
        HomeSectionKind::ContinueWatching => "continue_watching",
        HomeSectionKind::TrackingGrid => "tracking_grid",
        HomeSectionKind::TodaySchedule => "today_schedule",
        HomeSectionKind::LocalLibraryQuick => "local_library_quick",
    }
}

pub(crate) fn home_section_from_key(key: &str) -> Option<HomeSectionKind> {
    match key {
        "hero" => Some(HomeSectionKind::Hero),
        "continue_watching" => Some(HomeSectionKind::ContinueWatching),
        "tracking_grid" => Some(HomeSectionKind::TrackingGrid),
        "today_schedule" => Some(HomeSectionKind::TodaySchedule),
        "local_library_quick" => Some(HomeSectionKind::LocalLibraryQuick),
        _ => None,
    }
}

pub(crate) fn build_home_layout_dialog_body(app: &AninekoApp) -> view::AnyView {
    let total = app.settings.home_sections.len();
    let reorder_items: Vec<ReorderItem> = app
        .settings
        .home_sections
        .iter()
        .map(|s| ReorderItem::new(home_section_key(s.kind), s.kind.label_zh()))
        .collect();
    let mut rows: Vec<view::AnyView> = Vec::with_capacity(total);

    for (idx, section) in app.settings.home_sections.iter().enumerate() {
        let kind = section.kind;
        let label = view::widget(styled_text(
            kind.label_zh(),
            TypeRole::Body,
            TextWeight::Semibold,
            None,
            Some(1),
        ));
        let desc = view::widget(muted_text(kind.description_zh()));
        let text_col = view::widget(Stack::column(0.0).gap_step(SpacingStep::Xxs).with_layout(
            |l| {
                l.flex_grow = Some(1.0);
                l.min_width = Some(LengthSpec::Px(0.0));
                l.align_items = AlignSpec::Stretch;
            },
        ))
        .children((label, desc));

        let mut up_btn = IconButton::new(ARROW_UP_ICON, "上移模块")
            .kind(ButtonKind::Subtle)
            .size(ControlSize::Small);
        up_btn.disabled = idx == 0;
        let up_view = view::widget(up_btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::MoveHomeSection { kind, delta: -1 });
        });

        let mut down_btn = IconButton::new(ARROW_DOWN_ICON, "下移模块")
            .kind(ButtonKind::Subtle)
            .size(ControlSize::Small);
        down_btn.disabled = idx + 1 >= total;
        let down_view = view::widget(down_btn).on_cx::<Activate>(move |_, _, cx| {
            send_action(cx, ShellAction::MoveHomeSection { kind, delta: 1 });
        });

        let visible_sig = signal(section.visible);
        let toggle = switch("")
            .model(visible_sig)
            .on_cx::<ToggleChanged>(move |_, _, cx| {
                send_action(cx, ShellAction::ToggleHomeSection(kind));
            });

        let controls = view::widget(Stack::row(0.0).gap_step(SpacingStep::Sm).with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_shrink = Some(0.0);
        }))
        .children((up_view, down_view, toggle));

        let grip_icon = view::widget(IconGlyph::new(GRIP_ICON).size(14.0).style(NodeStyle {
            foreground: Some(SemanticColorRole::Muted),
            ..NodeStyle::default()
        }));

        rows.push(
            view::widget(
                subtle_row(SpacingStep::Md, SpacingStep::Md, SpacingStep::Sm).with_layout(|l| {
                    l.justify_content = JustifySpec::SpaceBetween;
                    l.align_items = AlignSpec::Center;
                }),
            )
            .children((grip_icon, text_col, controls))
            .into_any(),
        );
    }

    let reorder_list = view::widget(
        ReorderList::new(reorder_items)
            .live_rows(true)
            .spacing(nana_ui::theme::space::SM)
            .label("首页模块顺序"),
    )
    .on_cx::<ReorderListEvent>(|_, ev, cx| {
        if let ReorderListEvent::Reorder { source, before } = ev
            && let Some(kind) = home_section_from_key(source.as_ref())
        {
            let before_kind = before.as_deref().and_then(home_section_from_key);
            send_action(
                cx,
                ShellAction::ReorderHomeSection {
                    kind,
                    before: before_kind,
                },
            );
        }
    })
    .children(rows);

    view::widget(
        Stack::column(0.0)
            .gap_step(SpacingStep::Md)
            .width(LengthSpec::Fill)
            .with_layout(|l| l.align_items = AlignSpec::Stretch),
    )
    .children((
        view::widget(muted_text(
            "拖拽或使用上下箭头调整首页各内容板块顺序，并用开关控制显示状态，变更立即保存。",
        )),
        reorder_list,
    ))
    .into_any()
}

pub(crate) fn build_home_layout_dialog_footer() -> view::AnyView {
    let reset_btn = view::widget(secondary_button("恢复默认", ControlSize::Small))
        .on_cx::<Activate>(|_, _, cx| {
            send_action(cx, ShellAction::ResetHomeSections);
        });
    let done_btn =
        view::widget(primary_button("完成", ControlSize::Small)).on_cx::<Activate>(|_, _, cx| {
            send_action(cx, ShellAction::CloseHomeLayoutDialog);
        });
    view::widget(footer_bar().with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.align_items = AlignSpec::Center;
    }))
    .children((reset_btn, done_btn))
    .into_any()
}
