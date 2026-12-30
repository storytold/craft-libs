//! The sizes the panel's cards and rows are measured by.

use craft_behavior::Proposal;
use craft_ui::buttons::{Button, ButtonStyle, IconButtonStyle};
use craft_ui::contract::{Component as _, Meta as _};
use craft_ui::runtime::env::Label;
use craft_ui::style::{Insets, StyleCx, Variant, grown};
use egui::Vec2;

/// The height of a line of controls: a control's, or that of an icon button or of a button of `variants` where an app's
/// adjustment makes it higher than the tokens do.
pub(super) fn control_height(cx: &StyleCx<'_>, variants: &[Variant]) -> f32 {
    let line = cx.control().height.max(IconButtonStyle::grown_side(cx));
    if !cx.adjusts::<ButtonStyle>() {
        return line;
    }
    let height = |cx: &StyleCx<'_>, style: &ButtonStyle| {
        let (padding, line) = (style.metrics.padding, cx.tokens.typography.get(style.text.role).line_height);
        (line + padding.top + padding.bottom).max(style.metrics.min_size.y)
    };
    let buttons = variants.iter().map(|variant| {
        let cx = &cx.with_variant(*variant);
        let own = Button::style(cx, Button::new(Label::default()).style_key());
        let tokens = height(cx, &own);
        grown(height(cx, &cx.adjusted_style(own)), tokens)
    });
    buttons.fold(line, f32::max)
}

/// The width the content of a card or row is measured at: the one its list proposes less the style's `padding`, else the
/// room it is offered, which is the content's.
pub(super) fn given_width(proposal: Proposal, room: Option<f32>, padding: Insets) -> Option<f32> {
    match proposal {
        Proposal::Width(width) | Proposal::Size(Vec2 { x: width, .. }) => Some((width - padding.start - padding.end).max(0.0)),
        _ => room,
    }
}
