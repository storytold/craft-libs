//! Painting a row's trailing items, toggles, thumbnails, text and cells.

use super::placement::{LineHeights, Placed, Sizes, StatusMeasure, action_link};
use super::show::{LINK, STATUS_ACTION, TEXT_CELL, TOGGLE};
use super::style::{ListRowStyle, RowForm, row_ink_of};
use super::thumb::{RowThumb, ThumbPaint, ThumbTargetLook, target_at};
use super::trailing::{TrailingFace, TrailingItem, cell_key, field_key, trailing_run};
use super::{LabelUnderline, ListRow, ProgressLayout, RowRun, StripeLook, ThumbTarget};
use crate::buttons::{IconButton, ToggleButton};
use crate::choice::Checkbox;
use crate::contract::{Bind, Cx, PaintUi, Pointer as _, Props as _, Role, Show, Styled as _, item_part_open};
use crate::controls::disclosure::Disclosure;
use crate::display::lamp::{LampInks, lamp_face_unlit};
use crate::list::toggle::{ToggleFace, ToggleState};
use crate::notices::tone_icon;
use crate::primitives::{ContentPainterCx, DocText, Draw, HAlign, IconSpec, PaintShape, RectSide, RuleKind, Span, StrokeWidth, TextRun, Wrap};
use crate::style::{DataColor, Flags, GlyphRole, State, StateMix, StateSet, StyleColor};
use craft_behavior::{Flow, IconId, Mixed, PartRef};
use craft_theme::{ControlSize, Rgba, Stateful, States, over};
use egui::{CornerRadius, Pos2, Rect, Vec2};

/// Paints `face` for the row's part `key`, in `on_fill` where the row's fill has a paired ink and as on the panel
/// elsewhere.
pub(super) fn part_face<C: Show>(ui: &mut PaintUi<'_>, key: PartRef, face: C, on_fill: Option<&Stateful<StyleColor>>) {
    match on_fill {
        Some(ink) => ui.face_on_fill(key, face, ink),
        None => ui.face(key, face),
    }
}

impl ListRow<'_> {
    /// Whether the trailing part `key` shows: a `revealed` one only on a hovered or `selected` row, while it has focus,
    /// while the menu it opens is open, or while it is a toggle that is `on`. A declared part can be
    /// accessible before hover. Headings and spacers declare no such parts.
    pub(super) fn part_shown(cx: &Cx<'_, Self>, key: PartRef, revealed: bool, on: bool, selected: bool, menu_open: bool) -> bool {
        if cx.part_if_declared(key).is_none() {
            return false;
        }
        !revealed
            || on
            || cx.response.hovered()
            || selected
            || menu_open
            || cx.part_state(key).flags.contains(Flags::FOCUSED)
            || item_part_open(&cx.ctx, cx.id, key)
    }

    /// The ink the faces of the row's parts take for `part_face`: on a selection's or a command highlight's fill they read
    /// in the ink paired with that fill and tint it. `None` elsewhere, and under a status tone, whose fill covers that
    /// one, so there they look as on the panel.
    pub(super) fn on_fill_ink(&self, cx: &Cx<'_, Self>) -> Option<Stateful<StyleColor>> {
        cx.resolve(&cx.style.fill_ink).filter(|_| self.status_tone.is_none()).map(|ink| {
            let disabled = cx.resolve(&cx.style.part_on_fill);
            Stateful::new(ink).off(States::new(ink, ink, ink, disabled))
        })
    }

    pub(super) fn paint_trailing(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed, icon: f32) {
        let side = Vec2::splat(icon);
        let selected = cx.resolved.selected == Some(true) || cx.env.facts_of(cx.id).is_some_and(|facts| facts.flags.contains(Flags::SELECTED));
        let on_fill = self.on_fill_ink(cx);
        let on_fill = on_fill.as_ref();
        let drags = &self.drags;
        let handle = |part: &super::TrailingPart| drags.iter().any(|(spot, _)| *spot == super::RowDragSpot::Trailing(*part));
        for (at, (trailing, slot)) in self.trailing.iter_mut().zip(&placed.items).enumerate() {
            let Some(slot) = slot else { continue };
            let shape = Rect::from_center_size(slot.center(), side);
            match &mut trailing.item {
                TrailingItem::Text { text, strong, short, accent, .. } => {
                    if let Some(icon) = short.as_ref().filter(|_| placed.short) {
                        let mut icon = icon.clone();
                        let ink = if *accent { cx.style.accent_text } else { cx.resolve(&cx.style.trailing_icon.color) };
                        icon.color.get_or_insert(ink);
                        ui.draw().icon(shape, &icon);
                    } else {
                        let ink = if *accent { cx.style.accent_text } else { cx.resolve(&cx.style.cell_muted.color) };
                        let run = trailing_run(text, *strong).color(ink);
                        ui.draw().text(*slot, &run);
                    }
                }
                TrailingItem::Icon { icon, .. } => {
                    let mut icon = icon.clone();
                    icon.color.get_or_insert(cx.resolve(&cx.style.trailing_icon.color));
                    ui.draw().icon(shape, &icon);
                }
                TrailingItem::Hosted(hosted) => {
                    if let Some(item) = hosted.item.take() {
                        let height = hosted.size.map_or(slot.height(), |size| size.ideal.y.min(slot.height()));
                        item.show(ui, field_key(at), Rect::from_center_size(slot.center(), Vec2::new(slot.width(), height)));
                    }
                }
                // `rests_on`: the part rests in full ink ([`ListRow::part_on`]); `on`: a toggle face that is on.
                TrailingItem::Part { part, face, name, enabled, revealed, on: rests_on } => {
                    let key = part.part();
                    let on = matches!(face, TrailingFace::Toggle { on: true, .. });
                    if !Self::part_shown(cx, key, *revealed, on, selected, self.menu_open) {
                        continue;
                    }
                    match face {
                        // A drag handle is no button (`access` names it in the row's description): its icon is a mark.
                        TrailingFace::Icon(icon) if handle(part) => {
                            let mut icon = icon.clone();
                            icon.color.get_or_insert(cx.resolve(&cx.style.trailing_icon.color));
                            ui.draw().icon(shape, &icon);
                        }
                        // A part that shows a state that holds rests in the control's ink, a rail action in the faint one.
                        TrailingFace::Icon(icon) => {
                            let role = if *rests_on { GlyphRole::Control } else { GlyphRole::PanelRail };
                            part_face(ui, key, IconButton::new(icon.clone()).focusable(false).enabled(*enabled).glyphs(role), on_fill);
                        }
                        TrailingFace::Disclosure { open } => {
                            part_face(ui, key, Disclosure::new(Bind::given(*open)).node(false).enabled(*enabled), on_fill);
                        }
                        TrailingFace::Strong(text) => {
                            let part = StateSet::new(if *enabled { State::Rest } else { State::Disabled }, Flags::empty(), StateMix::REST);
                            let own = part.resolve(&cx.style.part_text);
                            let on_fill = on_fill.map(|ink| part.resolve(ink)).filter(|_| own.is_some());
                            let ink = on_fill.or(own).unwrap_or_else(|| cx.resolve(&cx.style.cell_muted.color));
                            let draw = ui.draw();
                            draw.text(*slot, &trailing_run(text, true).color(ink));
                            // The parts of a disabled row lie inside the row's own outline.
                            if cx.resolved.enabled
                                && let Some(pressed) = cx.part_if_declared(key)
                            {
                                // The part is as wide as its text, so the outline stands a little off the letters.
                                let around = pressed.rect.expand2(Vec2::new(draw.width(StrokeWidth::Thick), 0.0));
                                match on_fill {
                                    Some(ink) => draw.disabled_outline_in(around, CornerRadius::ZERO, &part, ink),
                                    None => draw.disabled_outline(around, CornerRadius::ZERO, &part),
                                };
                            }
                        }
                        TrailingFace::Toggle { icon, on_icon, on } => {
                            let mut button = ToggleButton::new(name.clone(), Bind::given(*on)).icon(icon.clone()).icon_only().enabled(*enabled);
                            if let Some(on_icon) = on_icon {
                                button = button.on_icon(on_icon.clone());
                            }
                            part_face(ui, key, button, on_fill);
                        }
                    }
                }
            }
        }
    }

    pub(super) fn paint_toggles(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        let icon = cx.style.sizes.mark;
        let form = RowForm::of(self.option, self.command);
        for (at, cell) in &placed.toggles {
            let toggle = &self.toggles[*at];
            let part = TOGGLE.at(*at as u64);
            if let Some(fill) = toggle.fill {
                ui.draw().data_fill(&PaintShape::Rect(*cell, CornerRadius::ZERO), fill);
            }
            match &toggle.face {
                ToggleFace::Check => {
                    let value = match toggle.state {
                        ToggleState::Mixed => Mixed::Mixed,
                        state => Mixed::Same(state == ToggleState::On),
                    };
                    ui.face(part, Checkbox::new(Bind::given(value)).size(ControlSize::Sm));
                }
                ToggleFace::Lamp => {
                    let face = Rect::from_center_size(cell.center(), Vec2::splat(icon));
                    toggle_lamp(&ui.draw(), cx, part, face, toggle.state, self.on_fill_ink(cx).as_ref());
                }
                ToggleFace::Icons { on, off } => {
                    if toggle.outlined_off && toggle.state == ToggleState::Off {
                        let ink = if self.toggle_closed(toggle) {
                            glyph_ink(cx, part, false)
                        } else {
                            let row_fill = Rgba::from(cx.resolve(&cx.style.surface.fill).egui());
                            ui.with_style(cx.resolved.variant, |scx| {
                                let ground = Rgba::from(scx.surface(cx.env.surface()).fill);
                                let row = over(row_fill, ground);
                                let background = toggle.fill.map_or(row, |fill| over(Rgba::from(fill.0), row));
                                scx.ink_on(DataColor::new(scx.color(background).egui()))
                            })
                        };
                        let outline = PaintShape::Rect(Rect::from_center_size(cell.center(), Vec2::splat(icon)), CornerRadius::ZERO);
                        ui.draw().stroke(&outline, StrokeWidth::Hairline, ink);
                        continue;
                    }
                    if toggle.off_box && toggle.state == ToggleState::Off {
                        let r = PaintShape::Rect(Rect::from_center_size(cell.center(), Vec2::splat(icon)), CornerRadius::ZERO);
                        let draw = ui.draw();
                        draw.fill(&r, cx.style.toggle_box_fill);
                        let ink = if self.toggle_closed(toggle) { glyph_ink(cx, part, false) } else { cx.style.toggle_box };
                        draw.stroke(&r, StrokeWidth::Thin, ink);
                    }
                    let shown = match toggle.state {
                        ToggleState::On | ToggleState::Mixed => Some(on),
                        ToggleState::Off if toggle.shows_off(cx.part(part).hovered && !self.toggle_closed(toggle)) => Some(off),
                        ToggleState::Off => None,
                    };
                    if let Some(id) = shown {
                        let spec = IconSpec::svg(id.clone());
                        // An on glyph in a status tone reads in its tone against the row's surface; a cell that does
                        // not flip keeps the disabled ink its state gives it.
                        let toned =
                            toggle.state == ToggleState::On && toggle.on_tone != craft_theme::variant::Tone::Neutral && !self.toggle_closed(toggle);
                        let spec = if let Some(fill) = toggle.fill {
                            // A host fill can be pale or translucent. Choose ink against the colour actually drawn.
                            let row_fill = Rgba::from(cx.resolve(&cx.style.surface.fill).egui());
                            spec.color(ui.with_style(cx.resolved.variant, |scx| {
                                let row = over(row_fill, Rgba::from(scx.surface(cx.env.surface()).fill));
                                let background = over(Rgba::from(fill.0), row);
                                scx.ink_on(DataColor::new(scx.color(background).egui()))
                            }))
                        } else if toned {
                            spec.color(cx.resolve(&ui.with_style(cx.resolved.variant, |scx| row_ink_of(scx, scx.tone(toggle.on_tone), form))))
                        } else {
                            spec.color(glyph_ink(cx, part, toggle.state == ToggleState::On))
                        };
                        ui.draw().icon(Rect::from_center_size(cell.center(), Vec2::splat(icon)), &spec);
                    }
                }
            }
        }
    }

    /// Paints the thumbnails, their frames and the target marks in `ink`; an inked first thumbnail gets `icon_ink`, the
    /// ink the row's icon is drawn in unless the icon has a colour of its own.
    pub(super) fn paint_thumbs(
        &mut self,
        ui: &mut PaintUi<'_>,
        cx: &Cx<'_, Self>,
        (placed, sizes): (&Placed, &Sizes),
        ink: StyleColor,
        icon_ink: StyleColor,
    ) {
        let style = cx.style;
        let (frame, outset, arm) = (sizes.thumb_frame, sizes.tight, sizes.gap);
        let rects: Vec<Rect> = placed.first.into_iter().chain(placed.extras.iter().map(|(thumb, _)| *thumb)).collect();
        // Whether the first thumbnail's slot gets its frame: an inked painter says so.
        let first_framed = std::cell::Cell::new(true);
        let first = match self.first_inked.take() {
            Some(inked) => {
                let framed = &first_framed;
                Some(Box::new(move |painter: &ContentPainterCx, rect: Rect| framed.set(inked(painter, rect, icon_ink))) as ThumbPaint<'_>)
            }
            None => self.first.take(),
        };
        let mut paints = first.into_iter().map(Some).chain(self.extras.iter_mut().map(|extra| extra.paint.take()));
        for (at, thumb) in rects.iter().enumerate() {
            if let Some(Some(paint)) = paints.next() {
                let _ = ui.child(("thumb", at), thumb.shrink(frame), RowThumb::new(paint));
            }
            // The frame is the slot's square edge, and the picture fills the slot inside it.
            if at > 0 || first_framed.get() {
                ui.draw().stroke(&PaintShape::Rect(*thumb, CornerRadius::ZERO), StrokeWidth::Thin, style.thumb_frame);
            }
        }
        // Adjacent targets are one target together (a frame and its content): one set of brackets frames them all.
        let mut at = 0;
        while at < rects.len() {
            if !self.targets.contains(target_at(at)) {
                at += 1;
                continue;
            }
            let mut framed = rects[at];
            while at + 1 < rects.len() && self.targets.contains(target_at(at + 1)) {
                at += 1;
                framed = framed.union(rects[at]);
            }
            at += 1;
            let draw = ui.draw();
            if self.target_look == ThumbTargetLook::Ring {
                // The line lies inside its rect: a gap of the outset less the line between it and the thumbnails'
                // frame, at least a line wide also where the theme's tight gap is 0.
                let ring = framed.expand(outset.max(2.0 * frame));
                draw.stroke(&PaintShape::Rect(ring, CornerRadius::ZERO), StrokeWidth::Thin, ink);
                continue;
            }
            let r = framed.expand(outset);
            for (corner, dx, dy) in
                [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.right_bottom(), -1.0, -1.0), (r.left_bottom(), 1.0, -1.0)]
            {
                let path = vec![corner + Vec2::new(arm * dx, 0.0), corner, corner + Vec2::new(0.0, arm * dy)];
                draw.stroke(&PaintShape::Path(path), StrokeWidth::Medium, ink);
            }
        }
        for (at, (_, link)) in placed.extras.iter().enumerate() {
            let (Some(slot), Some((linked, _))) = (link, &self.extras[at].link) else { continue };
            // An unlinked chain shows only while its slot is hovered, pressed or has the keyboard focus: at rest the
            // slot is empty, and a click on it still links.
            if !*linked && !shows_unlinked(&cx.part_state(LINK.at(at as u64))) {
                continue;
            }
            let id = IconId::new(if *linked { "link" } else { "unlink" });
            let side = Rect::from_center_size(slot.center(), Vec2::splat(sizes.icon));
            let color = glyph_ink(cx, LINK.at(at as u64), *linked);
            ui.draw().icon(side, &IconSpec::svg(id).color(color));
        }
        if let (Some(status), Some(slot)) = (&self.thumb_status, self.badge_slot(placed, sizes, cx.flow.is_rtl()))
            && let Some(icon) = tone_icon(status.tone)
        {
            let form = RowForm::of(self.option, self.command);
            let badge = cx.resolve(&ui.with_style(cx.resolved.variant, |scx| row_ink_of(scx, scx.tone(status.tone), form)));
            ui.draw().icon(slot, &IconSpec::svg(IconId::new(icon)).color(badge));
        }
    }

    /// Paints the row's status look (`status_tone`) first, under its content: the tone's tint over the row's rect and
    /// a thin border in the tone's ink inside it.
    pub(super) fn paint_status_tone(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(tone) = self.status_tone else { return };
        let (fill, ink) = ui.with_style(cx.resolved.variant, |scx| (scx.tone_fill(tone), scx.tone(tone)));
        let draw = ui.draw();
        let shape = PaintShape::Rect(cx.rect, CornerRadius::ZERO);
        draw.fill(&shape, fill);
        // A rect's stroke lies inside it, so the border stays inside the row.
        draw.stroke(&shape, StrokeWidth::Thin, ink);
    }

    /// Paints the row's outline (`outline`) inside its rect and each thumbnail outline (`thumb_outline`) just outside
    /// its thumbnail and inside the row, at the thick stroke in their tones' inks. The row paints them last, over its
    /// content and its selection fill and under the focus ring the collection draws after it; they never reach a
    /// neighbouring row.
    pub(super) fn paint_outlines(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        if self.outline.is_none() && self.thumb_outlines.is_empty() {
            return;
        }
        let row = self.outline.map(|tone| ui.with_style(cx.resolved.variant, |scx| scx.tone(tone)));
        let thumbs: Vec<(ThumbTarget, StyleColor)> =
            self.thumb_outlines.iter().map(|(target, tone)| (*target, ui.with_style(cx.resolved.variant, |scx| scx.tone(*tone)))).collect();
        let draw = ui.draw();
        let width = draw.width(StrokeWidth::Thick);
        // A rect's stroke lies inside it, so each outline stays wholly inside the row.
        if let Some(color) = row {
            draw.stroke(&PaintShape::Rect(cx.rect, CornerRadius::ZERO), StrokeWidth::Thick, color);
        }
        let rects = placed.first.into_iter().chain(placed.extras.iter().map(|(thumb, _)| *thumb));
        for (at, thumb) in rects.enumerate() {
            for (target, color) in &thumbs {
                if *target == target_at(at) {
                    let around = thumb.expand(width).intersect(cx.rect);
                    draw.stroke(&PaintShape::Rect(around, CornerRadius::ZERO), StrokeWidth::Thick, *color);
                }
            }
        }
    }

    /// Paints the stripe at the start of the content, the corner mark in the trailing top corner (in `ink`) and the
    /// outline of the row's run.
    pub(super) fn paint_marks(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, placed: &Placed, ink: StyleColor) {
        let rtl = cx.flow.is_rtl();
        let rect = cx.rect;
        if let Some((color, width)) = self.stripe {
            let sizes = &cx.style.sizes;
            let (bar, corner) = match sizes.stripe.unwrap_or(self.stripe_look) {
                StripeLook::Bar => {
                    let room = placed.band.shrink2(Vec2::new(0.0, sizes.bar_inset.y));
                    (Flow::new(room, rtl).span(sizes.bar_inset.x, draw.width(width)), sizes.bar_corner)
                }
                _ => (Flow::new(placed.band, rtl).span(0.0, draw.width(width)), CornerRadius::ZERO),
            };
            draw.data_fill(&PaintShape::Rect(bar, corner), color);
        }
        if self.corner_mark {
            let side = cx.style.sizes.handle;
            let (edge, inward) = if rtl { (rect.left(), 1.0) } else { (rect.right(), -1.0) };
            let corner = vec![Pos2::new(edge, rect.top()), Pos2::new(edge + inward * side, rect.top()), Pos2::new(edge, rect.top() + side)];
            draw.fill(&PaintShape::Polygon(corner), ink);
        }
        if let Some(run) = self.run {
            // PLAN: `ListRowStyle` (style.rs) holds no outline radius, so the run's ends are square, not `radius.control`.
            let sides: &[RectSide] = match run {
                RowRun::Alone => &[RectSide::Top, RectSide::Bottom, RectSide::Left, RectSide::Right],
                RowRun::First => &[RectSide::Top, RectSide::Left, RectSide::Right],
                RowRun::Middle => &[RectSide::Left, RectSide::Right],
                RowRun::Last => &[RectSide::Bottom, RectSide::Left, RectSide::Right],
            };
            for side in sides {
                draw.edge_rule(RuleKind::Divider, rect, *side);
            }
        }
    }

    /// Paints the label, detail and wrapped lines in the label band; returns the bottom of the text, where the component
    /// under it (`below`) starts after a gap. `hue` is the label's ink when a colour from data inks it; `document` is
    /// the height of the label laid out as document text, for a row of `document_rows`. Also returns the rect of the
    /// label's line, where a hosted label field shows, and the painted name's rect: the label's line as far as its text
    /// reaches, or the whole label band when no plain text is painted.
    pub(super) fn paint_text(
        &self,
        draw: &Draw<'_>,
        cx: &Cx<'_, Self>,
        (label, sizes): (Rect, &Sizes),
        lines: LineHeights,
        hue: Option<StyleColor>,
        document: Option<f32>,
    ) -> (f32, Rect, Rect) {
        let style = cx.style;
        let rtl = cx.flow.is_rtl();
        let wrapped = self.lines.as_ref().map(|text| {
            let run = text.run().look(&style.detail).color(cx.resolve(&style.detail.color)).wrap(self.lines_wrap());
            let layout = draw.layout(&run, self.text_block(label, sizes, lines, 0.0).0.width());
            (run, layout)
        });
        let wrapped_height = wrapped.as_ref().map_or(0.0, |(_, layout)| sizes.gap + layout.size().y);
        let band = label;
        let (label, mut top) = self.text_block(label, sizes, lines, wrapped_height + self.below_height(sizes));
        let label_height = self.label_height(lines);
        let label_rect = Rect::from_min_size(Pos2::new(label.left(), top), Vec2::new(label.width(), label_height));
        let mut name = band;
        // A heading's detail sits at the end of the label's line and the title is cut to what it leaves.
        let beside = match (&self.detail, self.heading) {
            (Some(detail), true) => {
                let run = self.detail_run(detail).look(&style.detail).color(cx.resolve(&style.detail.color)).elide();
                let shown = draw.layout(&run, label.width());
                let x = if rtl { label.left() } else { label.right() - shown.size().x };
                draw.galley(Pos2::new(x, top + (lines.label - shown.size().y) / 2.0), &shown);
                shown.size().x + sizes.gap
            }
            _ => 0.0,
        };
        if !self.renaming && !self.label_has_field() && self.label_field.is_none() {
            let look = self.label_look(style);
            let ink = hue.unwrap_or_else(|| cx.resolve(&look.color));
            let width = (label.width() - beside).max(0.0);
            // A heading's detail at the left end of the line leaves the room right of it.
            let from = if rtl { label.right() - width } else { label.left() };
            match (self.document_run(cx.resolved.label, ink.egui()), document, &self.document) {
                (Some(run), Some(height), Some(rows)) => {
                    // The document line is centred on the label's line, which is the band's middle in a row of a label
                    // alone; measure made the row tall enough for it.
                    let runs = [run];
                    let text = DocText { align: rows.align, ..DocText::new(&runs).elide() };
                    draw.doc(Rect::from_min_size(Pos2::new(from, top + (lines.label - height) / 2.0), Vec2::new(width, height)), &text);
                }
                _ => {
                    let cut = if self.elide_middle { Wrap::ElideMiddle } else { Wrap::Elide };
                    let run = self.label_run(cx.resolved.label).look(look).color(ink).wrap(cut);
                    let room = Rect::from_min_size(Pos2::new(from, top), Vec2::new(width, lines.label));
                    let after = self.detail_after_label();
                    if self.underline == LabelUnderline::Dashed || after.is_some() {
                        let shown = draw.layout(&run, room.width());
                        // The detail takes the room the shown label leaves on its line, a gap after it.
                        let used = shown.size().x + sizes.gap;
                        let left = (room.width() - used).max(0.0);
                        let after = after.filter(|_| left > 0.0).map(|detail| {
                            let run = TextRun::new(detail.as_str()).look(&style.detail).color(cx.resolve(&style.detail.color)).elide();
                            draw.layout(&run, left)
                        });
                        // A look that centres the label or ends it moves the two as one line.
                        let aligned = run.align != HAlign::Start;
                        let text_rtl = cx.env.text_direction().is_rtl();
                        let label_room = match &after {
                            Some(detail) if aligned => Flow::new(room, text_rtl).take_end(sizes.gap + detail.size().x).1.rect(),
                            _ => room,
                        };
                        let x = draw.text_x(label_room, &run, &shown);
                        draw.galley(Pos2::new(x, room.top()), &shown);
                        name = Rect::from_x_y_ranges(x..=x + shown.size().x, room.y_range());
                        if self.underline == LabelUnderline::Dashed {
                            // The line runs under the shown (elided) text only.
                            let y = room.top() + shown.size().y;
                            draw.dashed(&[Pos2::new(x, y), Pos2::new(x + shown.size().x, y)], draw.dashes(), StrokeWidth::Thin, ink);
                        }
                        if let Some(detail) = &after {
                            let width = detail.size().x;
                            // The label stands where its paragraph starts, which a row that keeps its axis does not turn:
                            // with room left, a label off the room's left edge reads from the right.
                            let from_right = if aligned { text_rtl } else { x > room.left() };
                            let at = match (aligned, from_right) {
                                (true, true) => x - sizes.gap - width,
                                (true, false) => x + used,
                                (false, true) => room.left() + left - width,
                                (false, false) => room.left() + used,
                            };
                            draw.galley(Pos2::new(at, top + (lines.label - detail.size().y) / 2.0), detail);
                        }
                    } else {
                        let shown = draw.text(room, &run);
                        let x = draw.text_x(room, &run, &shown);
                        name = Rect::from_x_y_ranges(x..=x + shown.size().x, room.y_range());
                    }
                }
            }
        }
        top += label_height;
        if self.progress_layout == ProgressLayout::Card {
            top += self.progress_line(sizes);
        }
        if let Some(detail) = self.detail.as_ref().filter(|_| self.detail_line()) {
            let run = self.detail_run(detail).look(&style.detail).color(cx.resolve(&style.detail.color)).elide();
            draw.text(Rect::from_min_size(Pos2::new(label.left(), top), Vec2::new(label.width(), lines.detail)), &run);
            top += lines.detail;
        }
        if let Some((run, layout)) = wrapped {
            // Under the label, at the side its paragraph starts at.
            let x = draw.text_x(label, &run, &layout);
            draw.galley(Pos2::new(x, top + sizes.gap), &layout);
        }
        (top + wrapped_height, label_rect, name)
    }
}

impl ListRow<'_> {
    /// Builds the detail run consistently for measurement and painting.
    pub(super) fn detail_run<'s>(&self, detail: &'s crate::runtime::env::Label) -> TextRun<'s> {
        let mut span = Span::new(detail.as_str());
        span.tabular = self.detail_tabular;
        TextRun::spans(vec![span])
    }

    /// The label as a run without its role and colour: its styled spans (`label_spans`) when it has them, else `label`
    /// as one span, every span italic under `italic` and underlined under a solid `underline`.
    pub(super) fn label_run<'s>(&'s self, label: &'s str) -> TextRun<'s> {
        let mut spans: Vec<Span<'s>> = if self.label_spans.is_empty() { vec![Span::new(label)] } else { self.label_spans.clone() };
        let underline = self.underline == LabelUnderline::Solid;
        for span in &mut spans {
            span.italic |= self.italic;
            span.underline |= underline;
        }
        TextRun::spans(spans)
    }

    /// The text cells, inset and centred on the row's height, each aligned as its column says.
    /// The text cell `at` as a run in its column's look, without its colour.
    pub(super) fn cell_run(&self, style: &ListRowStyle, at: usize) -> TextRun<'_> {
        let text = &self.texts[at];
        let (align, numeric, cut) = self.align_of(&text.column);
        let mut span = Span::new(text.text.as_str());
        span.tabular = numeric;
        let run = TextRun::spans(vec![span]).look(&self.cell_text_look(style, at)).align(align);
        if text.wrap { run.wrap(Wrap::Wrap) } else { run.wrap(cut) }
    }

    /// Whether the text cell `at` is a selection part: wrapped text in a column `cell_selectable` names.
    pub(super) fn cell_selects(&self, at: usize) -> bool {
        let text = &self.texts[at];
        text.wrap && self.selectable.contains(&text.column)
    }

    pub(super) fn paint_cells(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed, sizes: &Sizes) {
        let rtl = cx.flow.is_rtl();
        for (column, color) in &self.cell_swatches {
            let room = if self.label_column(&self.cells) == Some(column) {
                placed.label
            } else if let Some((_, cell)) = self.cells.iter().find(|(key, _)| key == column) {
                let cell = Rect::from_x_y_ranges(cell.x_range(), cx.rect.y_range());
                Flow::new(cell, rtl).span(sizes.cell_inset, sizes.cell_room(cell.width()))
            } else {
                continue;
            };
            if let (Some(slot), _) = cell_swatch_room(room, rtl, sizes, true) {
                ui.draw().icon(Rect::from_center_size(slot.center(), Vec2::splat(sizes.mark)), &IconSpec::swatch(*color));
            }
        }
        for (at, position, cell) in &placed.texts {
            let text = &self.texts[*at];
            let field = self.cell_fields.iter().any(|(column, _)| *column == text.column);
            if field && !self.field_suffixes.contains(&text.column) {
                continue;
            }
            let look = self.cell_look(cx.style, &text.column);
            let cell = Rect::from_x_y_ranges(cell.x_range(), cx.rect.y_range());
            let mut room = if field && self.label_column(&self.cells) == Some(&text.column) {
                placed.label
            } else {
                Flow::new(cell, rtl).span(sizes.cell_inset, sizes.cell_room(cell.width()))
            };
            let (_, rest) = cell_swatch_room(room, rtl, sizes, self.cell_swatches.iter().any(|(column, _)| *column == text.column));
            room = rest;
            let run = self.cell_run(cx.style, *at).color(cx.resolve(&look.color));
            if field {
                let width = ui.draw().layout(&run, f32::INFINITY).size().x;
                room = split_field_text(room, rtl, width, sizes.gap).1;
            }
            let layout = ui.draw().layout(&run, room.width());
            // A letter from a taller fallback face can make a line of the look's own type taller than the role's.
            let line = look.line_height(cx.env.type_sizes());
            let line = if look.font.is_some() || look.line_spacing.is_some() { line.max(layout.size().y) } else { line };
            let top = if text.wrap { room.top() + ((room.height() - layout.size().y) / 2.0).max(0.0) } else { room.center().y - line / 2.0 };
            let x = ui.draw().text_x(room, &run, &layout);
            if self.cell_selects(*at) {
                ui.selectable_text(TEXT_CELL.at(*position as u64), Rect::from_min_size(Pos2::new(x, top), layout.size()), &run);
            } else {
                ui.draw().galley(Pos2::new(x, top), &layout);
            }
        }
    }

    /// The status cells, centred on the row's height: the tone icon and the text in the tone's ink (the selection's
    /// paired ink on a selected row), then the action link in the link look of its own part's state.
    pub(super) fn paint_statuses(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed, sizes: &Sizes) {
        let rtl = cx.flow.is_rtl();
        let look = &cx.style.cell;
        let form = RowForm::of(self.option, self.command);
        for (at, _, cell) in &placed.statuses {
            let status = &self.statuses[*at].status;
            let ink = cx.resolve(&ui.with_style(cx.resolved.variant, |scx| row_ink_of(scx, scx.tone(status.tone), form)));
            let cell = Rect::from_x_y_ranges(cell.x_range(), cx.rect.y_range());
            let part = STATUS_ACTION.at(*at as u64);
            let action = {
                let draw = ui.draw();
                // The action's slot is its part's rect, which `parts` declared from the link's measured width.
                let slots = self.status_slots(
                    *at,
                    cell,
                    sizes,
                    rtl,
                    look,
                    StatusMeasure { text_width: &|run| draw.layout(run, f32::INFINITY).size().x, action_width: &|_| cx.part(part).rect.width() },
                );
                if let (Some(slot), Some(icon)) = (slots.icon, tone_icon(status.tone)) {
                    draw.icon(Rect::from_center_size(slot.center(), Vec2::splat(sizes.mark)), &IconSpec::svg(IconId::new(icon)).color(ink));
                }
                draw.text(slots.text, &TextRun::new(status.text.as_str()).look(look).color(ink).elide());
                slots.action.and(status.action.as_ref())
            };
            if let Some(action) = action {
                ui.face(part, action_link(action, look));
            }
        }
    }
}

impl ListRow<'_> {
    /// Whether a cell field stands in the label's place.
    pub(super) fn label_has_field(&self) -> bool {
        self.label_column(&self.cells).is_some_and(|label| self.cell_fields.iter().any(|(column, _)| column == label))
    }

    /// Shows each cell field in its column's cell, or in the label's room in the label's column, at its own height up to
    /// the row's, centred on the row's band. A link is as wide as its text, at the room's start, as a text cell's text
    /// is: a press past it acts on the row.
    pub(super) fn paint_cell_fields(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed, sizes: &Sizes) {
        let rtl = cx.flow.is_rtl();
        let label = self.label_column(&self.cells).cloned();
        let band = placed.label.y_range();
        let suffixes: Vec<_> = self
            .texts
            .iter()
            .filter(|text| self.field_suffixes.contains(&text.column))
            .map(|text| {
                let run = TextRun::new(text.text.as_str()).look(self.cell_look(cx.style, &text.column));
                (text.column.clone(), ui.draw().layout(&run, f32::INFINITY).size().x)
            })
            .collect();
        for (at, (column, field)) in self.cell_fields.iter_mut().enumerate() {
            let (Some(item), Some(size)) = (field.item.take(), field.size) else { continue };
            let link = item.role() == Role::LINK;
            let room = if label.as_ref() == Some(column) {
                placed.label
            } else {
                let Some((_, cell)) = self.cells.iter().find(|(key, _)| key == column) else { continue };
                let cell = Rect::from_x_y_ranges(cell.x_range(), band);
                Flow::new(cell, rtl).span(sizes.cell_inset, sizes.cell_room(cell.width()))
            };
            let (_, room) = cell_swatch_room(room, rtl, sizes, self.cell_swatches.iter().any(|(key, _)| key == column));
            let room = suffixes.iter().find(|(key, _)| key == column).map_or(room, |(_, width)| split_field_text(room, rtl, *width, sizes.gap).0);
            let height = size.ideal.y.min(room.height());
            let width = if link { size.ideal.x.min(room.width()) } else { room.width() };
            let slot = Flow::new(room, rtl).take_start(width).0;
            item.show(ui, cell_key(at), Rect::from_center_size(Pos2::new(slot.center().x, room.center().y), Vec2::new(width, height)));
        }
    }
}

fn cell_swatch_room(room: Rect, rtl: bool, sizes: &Sizes, has_swatch: bool) -> (Option<Rect>, Rect) {
    if !has_swatch {
        return (None, room);
    }
    let flow = Flow::new(room, rtl);
    let slot = flow.span(0.0, sizes.icon.min(room.width()));
    let used = (sizes.icon + sizes.gap).min(room.width());
    (Some(slot), flow.span(used, room.width() - used))
}

/// Divides a cell's inset room into a field and its trailing text, in reading order.
fn split_field_text(room: Rect, rtl: bool, text_width: f32, gap: f32) -> (Rect, Rect) {
    let text = text_width.min(room.width());
    let gap = gap.min((room.width() - text).max(0.0));
    let field = (room.width() - text - gap).max(0.0);
    let flow = Flow::new(room, rtl);
    (flow.span(0.0, field), flow.span(field + gap, text))
}

/// Whether an unlinked chain glyph in a link slot of state `cell` shows: under the pointer, pressed or with the
/// keyboard focus on the slot.
fn shows_unlinked(cell: &StateSet) -> bool {
    let shown = Stateful::new(0.0_f32).off(States::new(0.0, 1.0, 1.0, 0.0)).when(Flags::FOCUS_VISIBLE, 1.0);
    cell.resolve(&shown) > 0.0
}

/// The ink of a toggle or link glyph that is `on` or not: its own part's hover and press, over the row's selection and
/// lead.
fn glyph_ink(cx: &Cx<'_, ListRow<'_>>, part: PartRef, on: bool) -> StyleColor {
    let (row, cell) = (cx.state(), cx.part_state(part));
    let look = if on { &cx.style.toggle } else { &cx.style.toggle_off };
    StateSet::new(cell.state, row.flags, StateMix::new(cell.t.hover, cell.t.press, row.t.on)).resolve(&look.color)
}

/// A lamp toggle cell's face in `face`: lit while on, half lit while mixed, unlit while off, in the accent, with the
/// hover and press of its own part as the other faces have them, and its disabled ink from `on_fill` (`on_fill_ink`).
fn toggle_lamp(draw: &Draw<'_>, cx: &Cx<'_, ListRow<'_>>, part: PartRef, face: Rect, state: ToggleState, on_fill: Option<&Stateful<StyleColor>>) {
    let level = match state {
        ToggleState::On => 1.0,
        ToggleState::Mixed => 0.5,
        ToggleState::Off => 0.0,
    };
    let cell = cx.part_state(part);
    let mark = (cx.resolved.enabled && !cell.is_disabled() && state == ToggleState::Off).then_some(cx.style.lamp_mark);
    let inks = LampInks { mark, disabled: on_fill.map_or_else(|| draw.disabled_ink(), |ink| ink.off.disabled) };
    lamp_face_unlit(draw, face, level, draw.role(|c| c.accent.indicator), cx.style.toggle_box_fill, &cell, inks);
}

/// The clipping mark: a short arm at the top on the thumbnail's side, then a stem down to an arrowhead that points at
/// the layer below, the clipping base. The arm reaches right, or left when `mirrored`.
pub(super) fn draw_clip_arrow(draw: &Draw<'_>, slot: Rect, mirrored: bool, ink: StyleColor) {
    let side = slot.width().min(slot.height());
    let square = Rect::from_center_size(slot.center(), Vec2::splat(side));
    let at = |x: f32, y: f32| Pos2::new(if mirrored { square.right() - x * side } else { square.left() + x * side }, square.top() + y * side);
    draw.stroke(&PaintShape::Path(vec![at(0.75, 0.2), at(0.45, 0.2), at(0.45, 0.8)]), StrokeWidth::Medium, ink);
    draw.stroke(&PaintShape::Path(vec![at(0.2, 0.55), at(0.45, 0.8), at(0.7, 0.55)]), StrokeWidth::Medium, ink);
}
