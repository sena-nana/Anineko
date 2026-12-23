//! Shared layout blocks: every page, panel and dialog takes its margins and gaps from here.
//!
//! Each distance has one owner, and a distance between two groups is at least twice the distance
//! inside them, so grouping reads from whitespace alone. The full table lives in
//! `docs/design/nanadesign.md` §3.

use std::sync::Arc;

use nana_ui::runtime::view::{self, IntoView};
use nana_ui::runtime::{
    AlignSpec, ControlSize, FlexWrap, FormField, JustifySpec, LengthSpec, PointerEventsSpec,
    RadiusTier, ScrollAxes, ScrollView, SemanticColorRole, Stack,
};
use nana_ui::theme::{SpacingRole, SpacingStep, TextWeight, ThemeExpr, ThemeToken, TypeRole};

use crate::design::{body_text, prose_text, styled_text};

/// Left, right and bottom margin of every page.
pub(crate) const PAGE_INSET: SpacingStep = SpacingStep::Page;
/// The fixed header and the scrolling body each hold this much of the 12px between them, so content
/// scrolling under the header never touches its controls.
const HEADER_SEAM: SpacingStep = SpacingStep::Sm;
/// Between the titled sections of a page.
pub(crate) const SECTION_GAP: SpacingStep = SpacingStep::Page;
/// A section's title and its content; a toolbar and what it filters.
pub(crate) const TITLE_GAP: SpacingRole = SpacingRole::GroupInCard;
/// Cards and artwork next to each other in a grid.
pub(crate) const GRID_GAP: SpacingStep = SpacingStep::Xxxl;
/// Rows of one list.
pub(crate) const LIST_GAP: SpacingStep = SpacingStep::Xs;

/// Two CJK characters of `Meta` text.
const FILTER_LABEL_WIDTH: f32 = 28.0;

/// Height reserved for the floating titlebar above a page.
pub(crate) const FLOATING_TITLEBAR_CLEARANCE: f32 = 36.0;

/// Full-width column whose children stretch.
pub(crate) fn column(gap: impl Into<SpacingStep>) -> Stack {
    Stack::column(0.0)
        .gap_step(gap.into())
        .width(LengthSpec::Fill)
        .with_layout(|l| {
            l.align_items = AlignSpec::Stretch;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// Controls side by side, vertically centred, keeping their own widths.
pub(crate) fn cluster(gap: impl Into<SpacingStep>) -> Stack {
    Stack::row(0.0).gap_step(gap.into()).with_layout(|l| {
        l.align_items = AlignSpec::Center;
        l.flex_shrink = Some(0.0);
    })
}

/// Text buttons side by side.
pub(crate) fn buttons() -> Stack {
    cluster(SpacingRole::Buttons)
}

/// Chips or buttons that wrap, with the same gap between lines as between items.
pub(crate) fn wrap_row(gap: impl Into<SpacingStep>) -> Stack {
    Stack::row(0.0)
        .gap_step(gap.into())
        .width(LengthSpec::Fill)
        .with_layout(|l| {
            l.align_items = AlignSpec::Center;
            l.flex_wrap = FlexWrap::Wrap;
            l.min_width = Some(LengthSpec::Px(0.0));
        })
}

/// Full-width line with its two ends pushed apart; wraps when they no longer fit.
pub(crate) fn split_row(leading: impl IntoView, trailing: impl IntoView) -> view::AnyView {
    view::widget(wrap_row(SpacingStep::Md).with_layout(|l| {
        l.justify_content = JustifySpec::SpaceBetween;
        l.flex_shrink = Some(0.0);
    }))
    .children((leading, trailing))
    .into_any()
}

/// One facet of a filter panel: a two-character label, then its choices.
pub(crate) fn filter_row(label: &str, choices: Vec<view::AnyView>) -> view::AnyView {
    labelled_row(label, FILTER_LABEL_WIDTH, choices)
}

/// A fixed-width label, then its choices.
///
/// The choices wrap in their own column, so a second line starts under the first choice.
pub(crate) fn labelled_row(
    label: &str,
    label_width: f32,
    choices: Vec<view::AnyView>,
) -> view::AnyView {
    let label = view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Px(label_width))
            .height(LengthSpec::Px(
                nana_ui::theme::UI_METRICS.compact_control_height,
            ))
            .with_layout(|l| {
                l.align_items = AlignSpec::Center;
                l.flex_shrink = Some(0.0);
            }),
    )
    .children((group_title(label),));
    let choices = view::widget(wrap_row(SpacingRole::Cluster).with_layout(|l| {
        l.flex_grow = Some(1.0);
        l.flex_basis = Some(LengthSpec::Px(0.0));
    }))
    .children(choices);
    view::widget(
        Stack::row(0.0)
            .gap_step(SpacingRole::Label)
            .width(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Start;
                l.min_width = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((label, choices))
    .into_any()
}

/// A title line over the content it names.
pub(crate) fn section(header: impl IntoView, content: impl IntoView) -> view::AnyView {
    view::widget(column(TITLE_GAP))
        .children((header, content))
        .into_any()
}

/// A grid or list with its centred "load more" button attached below.
pub(crate) fn with_load_more(list: impl IntoView, button: impl IntoView) -> view::AnyView {
    let more = view::widget(Stack::row(0.0).width(LengthSpec::Fill).with_layout(|l| {
        l.justify_content = JustifySpec::Center;
    }))
    .children((button,));
    view::widget(column(GRID_GAP))
        .children((list, more))
        .into_any()
}

/// Transparent spacer reserving room for the floating titlebar.
pub(crate) fn titlebar_clearance() -> view::AnyView {
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Px(FLOATING_TITLEBAR_CLEARANCE))
            .with_layout(|l| {
                l.flex_shrink = Some(0.0);
                l.pointer_events = Some(PointerEventsSpec::None);
            }),
    )
    .into_any()
}

/// Page frame: titlebar clearance, a fixed header (title line, then toolbars) and the body.
///
/// `body` comes from [`page_scroll`] or [`page_fill`], which own the page's side margins.
pub(crate) fn page(header: Vec<view::AnyView>, body: view::AnyView) -> view::AnyView {
    let header = view::widget(
        column(TITLE_GAP)
            .padding_step(PAGE_INSET, HEADER_SEAM)
            .with_layout(|l| l.flex_shrink = Some(0.0)),
    )
    .children(header);
    view::widget(
        Stack::column(0.0)
            .width(LengthSpec::Fill)
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.align_items = AlignSpec::Stretch;
                l.min_width = Some(LengthSpec::Px(0.0));
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children((titlebar_clearance(), header, body))
    .into_any()
}

/// Padded column of a page's content.
pub(crate) fn page_body(gap: SpacingStep) -> Stack {
    column(gap)
        .padding_step(PAGE_INSET, HEADER_SEAM)
        .with_layout(|l| {
            l.theme.padding_bottom = Some(ThemeExpr::token(ThemeToken::Space(PAGE_INSET)));
        })
}

/// Scrolling page body holding sections [`SECTION_GAP`] apart.
pub(crate) fn page_scroll(label: &'static str, sections: Vec<view::AnyView>) -> view::AnyView {
    fill_scroll(
        label,
        view::widget(page_body(SECTION_GAP)).children(sections),
    )
}

/// Page body that fills the window; its own children scroll.
pub(crate) fn page_fill(children: Vec<view::AnyView>) -> view::AnyView {
    view::widget(
        page_body(TITLE_GAP.step())
            .height(LengthSpec::Fill)
            .with_layout(|l| {
                l.flex_grow = Some(1.0);
                l.flex_shrink = Some(1.0);
                l.min_height = Some(LengthSpec::Px(0.0));
            }),
    )
    .children(children)
    .into_any()
}

/// Vertical scroll area taking the height that is left.
pub(crate) fn fill_scroll(label: &'static str, content: impl IntoView) -> view::AnyView {
    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label(label);
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.height = Some(LengthSpec::Fill);
        l.flex_grow = Some(1.0);
        l.flex_shrink = Some(1.0);
        l.min_width = Some(LengthSpec::Px(0.0));
        l.min_height = Some(LengthSpec::Px(0.0));
    }
    view::widget(scroll).children((content,)).into_any()
}

/// Vertical scroll area that grows with its content up to `max_height`.
pub(crate) fn capped_scroll(
    label: &'static str,
    max_height: f32,
    content: impl IntoView,
) -> view::AnyView {
    let mut scroll = ScrollView::new(ScrollAxes::Vertical).label(label);
    {
        let l = Arc::make_mut(&mut scroll.style.layout);
        l.width = Some(LengthSpec::Fill);
        l.max_height = Some(LengthSpec::Px(max_height));
    }
    view::widget(scroll).children((content,)).into_any()
}

/// Dialog body: groups and form fields one group gap apart.
pub(crate) fn dialog_body() -> Stack {
    column(SpacingRole::GroupInPane)
}

/// Soft block inside a dialog or a card; the only kind of block that may sit on one.
pub(crate) fn soft_block(gap: impl Into<SpacingStep>) -> Stack {
    column(gap)
        .padding_step(SpacingStep::Xl, SpacingStep::Lg)
        .surface(SemanticColorRole::Subtle)
        .radius(RadiusTier::Md)
}

/// Soft block with a leading sentence and its explanation.
pub(crate) fn info_block(title: impl Into<String>, detail: impl Into<String>) -> view::AnyView {
    view::widget(soft_block(SpacingRole::Cluster))
        .children((
            view::widget(body_text(title).text_weight(TextWeight::Semibold)),
            view::widget(prose_text(detail)),
        ))
        .into_any()
}

/// Labelled form control.
pub(crate) fn field(label: &'static str, control: impl IntoView) -> view::AnyView {
    view::widget(FormField::new(label).size(ControlSize::Medium))
        .control(control)
        .into_any()
}

/// Labelled form control with a line of help under it.
pub(crate) fn field_with_hint(
    label: &'static str,
    hint: &'static str,
    control: impl IntoView,
) -> view::AnyView {
    view::widget(FormField::new(label).hint(hint).size(ControlSize::Medium))
        .control(control)
        .into_any()
}

/// Labelled form control that shows whatever `error` returns under it.
pub(crate) fn field_checked(
    label: &'static str,
    error: impl Fn() -> Option<&'static str> + Send + 'static,
    control: impl IntoView,
) -> view::AnyView {
    view::widget(FormField::new(label).size(ControlSize::Medium))
        .bind(move |field| field.error = error().map(Arc::from))
        .control(control)
        .into_any()
}

/// Row of dialog actions, `ControlSize::Medium` like the ones NanaUI builds; the dialog recipe
/// owns the insets and the hairline. `leading` for the odd one out (reset, sign out), `trailing` for cancel + confirm.
pub(crate) fn dialog_footer(
    leading: Option<view::AnyView>,
    trailing: Vec<view::AnyView>,
) -> view::AnyView {
    let split = leading.is_some();
    view::widget(
        Stack::row(0.0)
            .width(LengthSpec::Fill)
            .with_layout(move |l| {
                l.align_items = AlignSpec::Center;
                l.justify_content = if split {
                    JustifySpec::SpaceBetween
                } else {
                    JustifySpec::End
                };
            }),
    )
    .with(|bar| {
        if let Some(leading) = leading {
            bar.add(leading);
        }
        bar.add(view::widget(buttons()).children(trailing));
    })
    .into_any()
}

/// Titled group inside a panel or a card: a quiet title attached to its rows.
pub(crate) fn panel_group(title: &'static str, rows: Vec<view::AnyView>) -> view::AnyView {
    view::widget(column(SpacingRole::Attach))
        .with(|col| {
            col.add(group_title(title));
            for row in rows {
                col.add(row);
            }
        })
        .into_any()
}

/// Quiet title of a group inside a card or a panel.
pub(crate) fn group_title(title: impl Into<String>) -> view::El<nana_ui::runtime::Text> {
    view::widget(styled_text(
        title,
        TypeRole::Meta,
        TextWeight::Medium,
        Some(SemanticColorRole::Muted),
        Some(1),
    ))
}
