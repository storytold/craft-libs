//! ListRow as a component: its parts, input, access and paint pass.

use super::ListRowStyleKey;
use super::output::{RowEvent, RowOutput};
use super::paint::{draw_clip_arrow, part_face};
use super::placement::{Placed, Sizes, StatusMeasure, Widths, action_link, lead_run};
use super::style::{FillKey, ListRowStyle, RowForm, disabled_ink_on, fill_ink_of, fill_of, hued_ink, quiet_row_ink, row_ink_of, selected_outline};
use super::thumb::{RowThumb, ThumbTarget, target_at};
use super::trailing::{HostedSize, TrailingFace, TrailingItem, TrailingPart, below_key, cell_key, field_key, label_key, lead_key, progress_key};
use super::{HueTarget, LeadAlign, LeadLine, ListRow, ProgressLayout, RowDragSpot, RowInk};
use crate::buttons::ControlPlace;
use crate::contract::{
    Access, Bind, Component, Cx, DragPreview, Focus as _, MAX_EXTENT, MeasureCx, Name, OpenChange, OutlineLevel, PaintUi, PartsCx, Pointer as _,
    Props as _, Role, RowPressed, Styled as _, WordSetCx as _,
};
use crate::controls::disclosure::Disclosure;
use crate::display::Progress;
use crate::list::toggle::{ToggleCell, ToggleFace, ToggleState};
use crate::list::words::ListWords;
use crate::primitives::{DocRun, DocText, HAlign, PaintShape, RectSide, RuleKind, TextRun, Wrap};
use crate::runtime::commands::FireSource;
use crate::runtime::env::{Label, WordTemplate};
use crate::style::{DataColor, Flags, IconLook, StyleColor, StyleCx, SurfaceLook, TextLook, UiTokens, grown};
use craft_behavior::{ColumnKey, Metrics, NavShape, PartKey, PartRef, PointerButton, PressPhase, Proposal, Roving, Sense};
use craft_keymap::Mods;
use craft_theme::variant::{Emphasis, Tone};
use craft_theme::{Rgba, Stateful, States, TypeRole, TypeTokens, Variant, over};
use egui::{CornerRadius, Pos2, Rect, Vec2};

pub(super) const TOGGLE: PartKey = PartKey::new("toggle");
pub(super) const TEXT_CELL: PartKey = PartKey::new("text-cell");
pub(super) const TOGGLE_CELL: PartKey = PartKey::new("toggle-cell");
const LABEL_CELL: PartKey = PartKey::new("label-cell");
pub(super) const DISCLOSURE: PartKey = PartKey::new("disclosure");

pub(super) const LINK: PartKey = PartKey::new("link");
const PROGRESS: PartKey = PartKey::new("progress");
const LINES: PartKey = PartKey::new("lines");
pub(super) const TRAILING: PartKey = PartKey::new("trailing");
const TRAILING_ICON: PartKey = PartKey::new("trailing-icon");
const TRAILING_TEXT: PartKey = PartKey::new("trailing-text");
pub(super) const THUMB: PartKey = PartKey::new("thumb");
const LEAD: PartKey = PartKey::new("lead");
/// The grip in the leading slot (`ListRow::grip`).
const GRIP: PartKey = PartKey::new("grip");
/// The leading icon's access sub-node.
pub(super) const ICON: PartKey = PartKey::new("icon");
const CHIP: PartKey = PartKey::new("chip");
/// A status cell, by its column's position: its tip's part and its cell node.
const STATUS: PartKey = PartKey::new("status");
/// A status cell's action link, by the cell's index among the row's status cells.
pub(super) const STATUS_ACTION: PartKey = PartKey::new("status-action");
/// The tooltip over a text cell, by its column's position.
const CELL_TIP: PartKey = PartKey::new("cell-tip");
/// The tooltip over the empty room after the label (`ListRow::room_tip`).
const ROOM_TIP: PartKey = PartKey::new("room-tip");
/// The status badge on the first thumbnail (`ListRow::thumb_status`): its tip's part and its node.
const THUMB_STATUS: PartKey = PartKey::new("thumb-status");

/// The name a pattern with `{row}` gives for the row labelled `row`.
pub(super) fn named(pattern: &Label, row: &str) -> String {
    WordTemplate::new(pattern.as_str()).fill(&[("row", row)])
}

impl Component for ListRow<'_> {
    const ROLE: Role = Role::LIST_ITEM;
    fn feedback_role(&self) -> Role {
        if self.option { Role::LIST_BOX_OPTION } else { Self::ROLE }
    }

    const OVERLAYS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::TREE_ITEM, Role::LIST_BOX_OPTION, Role::HEADING, Role::None];
    type Style = ListRowStyle;
    type Output = RowOutput;

    fn style(cx: &StyleCx<'_>, key: ListRowStyleKey) -> ListRowStyle {
        let tokens = cx.tokens;
        let colors = &tokens.color;
        let text = &colors.text;
        let clear = Rgba::TRANSPARENT;
        let c = |rgba: Rgba| cx.color(rgba);
        let form = RowForm::of(key.option, key.command);
        // A card is lifted off the list as a striped row is, with the stripe's tint at rest.
        let card = key.progress_layout == ProgressLayout::Card;
        let fill = fill_of(cx, FillKey { striped: key.striped || card, surface: key.row_surface, layer: key.layer, form });
        let part_on_fill = disabled_ink_on(cx, &fill);
        // An option sits inset in its popup with rounded corners, and a card is rounded; every other row is square.
        let radius = if key.option || card { UiTokens::corner(tokens.shape.radius.control) } else { CornerRadius::ZERO };
        // A card paints its own fill under the gap it keeps above itself (`paint_card`); its row has no surface.
        let (fill, card_fill) = if card { (Stateful::new(c(clear)), Some(fill)) } else { (fill, None) };
        let mut surface = SurfaceLook::new(fill).radius(radius);
        if form == RowForm::List {
            // The collection's current item is framed in the accent, as a grid's current tile is; a selected layer row
            // is outlined where its fill alone does not show.
            let edge = Stateful::new(c(clear)).when(Flags::CURRENT, c(colors.accent.indicator));
            let edge = if key.layer { edge.when(Flags::SELECTED, c(selected_outline(cx))) } else { edge };
            surface = surface.border(edge, tokens.stroke.thin);
        }
        if form == RowForm::Option {
            let edge = Stateful::new(c(clear)).when(Flags::SELECTED, c(colors.accent.text)).when(Flags::LEAD, c(colors.line.control_edge));
            surface = surface.border(edge, tokens.stroke.thin);
        }
        let ink = |base: Rgba| row_ink_of(cx, c(base), form);
        // A status tone reads in its status ink on the neutral surface; any other tone in its own colour.
        let toned = |tone: Tone| {
            let status = &colors.status;
            match tone {
                Tone::Good => ink(status.good.on_neutral),
                Tone::Warn => ink(status.warn.on_neutral),
                Tone::Bad => ink(status.bad.on_neutral),
                Tone::Info => ink(status.info.on_neutral),
                tone => row_ink_of(cx, cx.tone(tone), form),
            }
        };
        // The label and text cells of a toned row take its tone's ink; a `Neutral` tone reads `text.normal` below.
        let row_toned = key.ink == RowInk::Tone && key.tone != Tone::Neutral;
        let text_ink = |base: Rgba| if row_toned { row_ink_of(cx, cx.tone(key.tone), form) } else { ink(base) };
        let base = key.ink.color(text);
        let label = match key.label_tone {
            Tone::Neutral if key.ink == RowInk::Accent => ink(colors.accent.text),
            Tone::Neutral => text_ink(base),
            tone => toned(tone),
        };
        // A side menu's row names its place in the large body role, as the menu's buttons do.
        let role = key.role.unwrap_or(match () {
            _ if key.strong => TypeRole::BodyStrong,
            _ if cx.env::<ControlPlace>() == ControlPlace::SideMenu && !key.sub_row => TypeRole::BodyLarge,
            _ => TypeRole::Body,
        });
        let sizes = Sizes::of(cx, role, key.rows, key.sub_row, key.label_least);
        let muted = match key.ink {
            RowInk::Dimmed => text.faint,
            RowInk::Disabled => text.disabled,
            _ => text.muted,
        };
        ListRowStyle {
            surface,
            // A separator is as high as its rule and the room around it.
            metrics: Metrics::new().min_size(Vec2::new(0.0, if key.separator { 0.0 } else { sizes.row })).gap(sizes.gap),
            focus: cx.focus_look(),
            text: TextLook::new(role, label),
            icon: IconLook::new(
                sizes.icon,
                match key.tone {
                    Tone::Neutral => ink(base),
                    tone => row_ink_of(cx, cx.tone(tone), form),
                },
            ),
            trailing_icon: IconLook::new(
                sizes.icon,
                match key.trailing_tone {
                    Tone::Neutral => ink(base),
                    tone => row_ink_of(cx, cx.tone(tone), form),
                },
            ),
            part_text: Stateful::new(None).off(States::new(None, None, None, Some(cx.color(text.disabled)))),
            part_on_fill,
            fill_ink: fill_ink_of(cx, form),
            // A dimmed row's toggles dim with its name: the children of a hidden group read hidden all along the row.
            toggle: IconLook::new(sizes.icon, quiet_row_ink(cx, form, muted)),
            toggle_off: IconLook::new(sizes.icon, quiet_row_ink(cx, form, text.faint)),
            detail: TextLook::new(
                TypeRole::Caption,
                match key.detail_tone {
                    Tone::Neutral => ink(text.faint),
                    tone => toned(tone),
                },
            ),
            reason: {
                let shade = c(text.muted);
                let mut reason = row_ink_of(cx, shade, form);
                reason.off.disabled = shade;
                // a chosen option keeps its paired ink on its fill, where the muted shade is not read; a radio list's
                // chosen row stands on the rest fill, where it is
                let filled = form == RowForm::Option && cx.env::<super::ChosenOption>() != super::ChosenOption::Radio;
                if let Some(on) = reason.on.as_mut().filter(|_| !filled) {
                    on.disabled = shade;
                }
                reason
            },
            cell: TextLook::new(role, text_ink(base)),
            cell_muted: TextLook::new(role, ink(muted)),

            accent_text: c(colors.accent.text),
            toggle_box: c(colors.line.control_edge),
            toggle_box_fill: c(colors.surface.sunken),
            lamp_mark: crate::display::lamp::lamp_mark(cx, colors.surface.sunken),
            thumb_frame: c(colors.line.frame),
            separator: crate::display::divider::SeparatorRule::of(cx),
            card_fill,
            sizes,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.adopt_facts(&cx.env, cx.resolved.id);
        let sizes = &cx.style.slotted();
        if self.separator {
            return Vec2::new(0.0, cx.style.separator.height(cx.ui.ctx().pixels_per_point()));
        }
        if self.spacer {
            return Vec2::ZERO;
        }
        let lines = self.text_lines(cx.style, &cx.tokens.typography);
        let above = self.room_above(sizes);
        let height = self.height(sizes, lines);
        let rtl = cx.env.direction().is_rtl();
        // A collection measures a row's height at the row's width (`Proposal::Width`), which offers no room of its own.
        let offered = match cx.proposal {
            Proposal::Width(width) => Some(width),
            _ => cx.room,
        };
        let room = offered.unwrap_or(0.0);
        // The room of the columns the row fills or keeps, and of toggle columns outside the label span.
        let span = self.label_span(&self.cells);
        let beside = |at: usize, key: &ColumnKey| {
            self.kept_columns.contains(key)
                || self.toggles.iter().any(|toggle| toggle.column == *key)
                || self.texts.iter().any(|text| text.column == *key)
                || self.statuses.iter().any(|status| status.column == *key)
                || (self.toggle_columns.contains(key) && span.is_none_or(|(_, first, last)| at < first || at > last))
        };
        let toggles: f32 = self.cells.iter().enumerate().filter(|(at, (column, _))| beside(*at, column)).map(|(_, (_, cell))| cell.width()).sum();
        self.measure_hosted(cx);
        // A document label is laid out as it paints, at the document's size; its colour does not change its size.
        let document = self.document_run(cx.resolved.label, egui::Color32::PLACEHOLDER).map(|run| {
            let runs = [run];
            DocText::new(&runs).layout(cx.ui.ctx(), cx.tokens, cx.env.text_direction()).size()
        });
        let widths =
            self.widths_for_label(cx.style, sizes, cx.resolved.label, document.map(|size| size.x), &|run| cx.layout_at(run, f32::INFINITY).size().x);
        if self.thumbnails_only {
            let extent = self.thumbs_extent(sizes, &widths);
            return Vec2::new(extent.x + toggles, extent.y + above);
        }
        let probe = self.place_in(&[], sizes, &widths, Rect::from_min_size(Pos2::ZERO, Vec2::new(room, height)), rtl);
        let probe_min = probe.min_width + toggles;
        // Wrapped lines and a label field take the width the painted row gives its label, which its columns, trailing
        // items and indent decide together.
        let band = match offered {
            Some(_) if self.lines.is_some() || self.label_field.is_some() => {
                // A collection that proposes a width has placed the columns; any other measure has only their widths, so
                // the label takes what the columns outside its span leave.
                let column_row = cx.env.facts_of(cx.resolved.id).and_then(|facts| facts.column_row).filter(|_| !self.cells.is_empty());
                let cells_rtl = column_row.map_or_else(
                    || self.cells.first().zip(self.cells.last()).is_some_and(|((_, first), (_, last))| first.center().x > last.center().x),
                    |(_, rtl)| rtl,
                );
                let start = |rect: Rect| if cells_rtl { -rect.right() } else { rect.left() };
                let origin = column_row.map(|(row, _)| start(row)).or_else(|| self.cells.iter().map(|(_, cell)| start(*cell)).reduce(f32::min));
                match origin.filter(|_| matches!(cx.proposal, Proposal::Width(_))) {
                    Some(origin) => {
                        let left = if cells_rtl { -origin - room } else { origin };
                        let rect = Rect::from_min_size(Pos2::new(left, 0.0), Vec2::new(room, height));
                        self.place_in(&self.cells, sizes, &widths, rect, cells_rtl).label.width()
                    }
                    None => {
                        let outside = |at: usize| span.is_none_or(|(_, first, last)| at < first || at > last);
                        let taken: f32 = self.cells.iter().enumerate().filter(|(at, _)| outside(*at)).map(|(_, (_, cell))| cell.width()).sum();
                        let left = Rect::from_min_size(Pos2::ZERO, Vec2::new((room - taken).max(0.0), height));
                        let label_cell: Vec<_> = self.label_column(&self.cells).map(|key| (key.clone(), left)).into_iter().collect();
                        self.place_in(&label_cell, sizes, &widths, left, rtl).label.width()
                    }
                }
            }
            _ => f32::INFINITY,
        };
        if let Some(field) = &mut self.label_field
            && let Some(item) = field.item.as_mut()
            && let Some(size) = &mut field.size
        {
            size.ideal.y = item.measure(cx, label_key(), Proposal::Size(Vec2::new(band, f32::INFINITY))).y;
        }
        let wrapped = self.lines.as_ref().map_or(0.0, |text| {
            let run = text.run().look(&cx.style.detail).wrap(self.lines_wrap());
            sizes.gap + cx.layout_at(&run, band).size().y
        });
        let detail = if self.detail_line() { lines.detail } else { 0.0 };
        let text = self.label_height(lines) + detail + self.progress_line(sizes) + wrapped + self.below_height(sizes);
        let lead_height = self.lead.as_ref().map_or(0.0, |column| {
            let line = cx.layout(&column.widest_run(&cx.style.detail, self.lead_role)).size().y;
            column.line_heights(line).sum::<f32>() + sizes.gap_row * column.lines.len().saturating_sub(1) as f32
        });
        let height = if self.lines.is_some() || self.progress.is_some() || !self.below.is_empty() || self.label_field.is_some() {
            height.max(text + sizes.gap)
        } else {
            height.max(lines.label)
        }
        .max(self.grown_cell_line(cx.style, &cx.tokens.typography, lines.label))
        .max(lead_height + sizes.gap);
        // A detail on the label's line needs its own line's height there.
        let detail_line = self.detail.as_ref().map_or(0.0, |_| cx.style.detail.grown_line(TypeRole::Caption, &cx.tokens.typography));
        let height = height.max(detail_line);
        // A document label taller than the row's line makes the row its line's height with the room a row keeps around
        // a line of its own text.
        let height = document.map_or(height, |size| height.max(size.y + sizes.gap));
        let height = self
            .texts
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.wrap)
            .filter_map(|(at, cell)| self.cells.iter().find(|(column, _)| *column == cell.column).map(|(_, rect)| (at, cell, rect)))
            .fold(height, |height, (at, cell, rect)| {
                let run = TextRun::new(cell.text.as_str()).look(&self.cell_text_look(cx.style, at)).wrap(Wrap::Wrap);
                height.max(cx.layout_at(&run, sizes.cell_room(rect.width())).size().y + sizes.cell_pad)
            });
        // A cell holding a container and its body is as tall as the body measures, with the room a wrapped cell keeps.
        let height = self
            .cell_fields
            .iter()
            .filter(|(column, _)| self.body_cells.contains(column))
            .filter_map(|(_, field)| field.size)
            .fold(height, |height, size| height.max(size.ideal.y + sizes.cell_pad));
        let height = height + above;
        if cx.proposal == Proposal::Min {
            return Vec2::new(probe_min, height);
        }
        let label = document.map_or_else(|| cx.layout(&self.label_run(cx.resolved.label).look(self.label_look(cx.style))).size().x, |size| size.x);
        // The label band holds the detail line under the label, so it is as wide as the wider of the two.
        // A detail after the label adds its width and the gap before it.
        let label = match (self.detail.as_ref().filter(|_| self.detail_line()), self.detail_after_label()) {
            (Some(detail), _) => label.max(cx.layout(&self.detail_run(detail).look(&cx.style.detail)).size().x),
            (None, Some(detail)) => label + sizes.gap + cx.layout(&self.detail_run(detail).look(&cx.style.detail)).size().x,
            (None, None) => label,
        };
        // A component beside the bar leaves the bar a label's least width.
        let beside_bar = self.progress.map_or(0.0, |_| self.progress_field_width(sizes));
        let label = label
            .max(self.below_width(sizes))
            .max(if beside_bar > 0.0 { beside_bar + sizes.min_label } else { 0.0 })
            .max(self.label_field.as_ref().and_then(|field| field.size).map_or(0.0, |size| size.ideal.x));
        // A label laid out whole can be wider than any component may measure (a name of thousands of characters), and
        // a row measured past `MAX_EXTENT` shows nothing; the label is cut to the row's room anyway, so the row asks for
        // no more than that.
        let own = (probe.ideal_width - sizes.min_label + label.max(sizes.min_label) + self.indent_full(sizes)).min((MAX_EXTENT - toggles).max(0.0));
        if cx.proposal == Proposal::Ideal {
            self.report_cell_widths(cx, sizes, own);
        }
        Vec2::new(own + toggles, height)
    }

    fn sense(&self) -> Sense {
        if self.spacer || self.rule_head || self.caption_head { Sense::empty() } else { Sense::CLICK | Sense::FOCUS }
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        self.record_toggle_names(cx);
        if self.spacer || self.rule_head || self.caption_head {
            return;
        }
        self.adopt_facts(&cx.env, cx.resolved.id);
        self.measure_hosted(cx);
        let document = self.document_run(cx.resolved.label, egui::Color32::PLACEHOLDER).filter(|_| self.fits_label()).map(|run| {
            let runs = [run];
            DocText::new(&runs).layout(cx.ui.ctx(), cx.tokens, cx.env.text_direction()).size().x
        });
        let sizes = &cx.style.slotted();
        let widths = self.widths_for_label(cx.style, sizes, cx.resolved.label, document, &|run| cx.layout_at(run, f32::INFINITY).size().x);
        let placed = self.place(sizes, &widths, rect, cx.flow.is_rtl());
        let lines = self.text_lines(cx.style, &cx.tokens.typography);
        let badge = self.badge_slot(&placed, sizes, cx.flow.is_rtl());
        self.record_cell_bounds(&placed, sizes.icon, badge);
        self.toggle_parts(&placed, sizes.icon, cx);
        for (at, position, _) in &placed.texts {
            if self.cell_selects(*at) {
                cx.selectable_text(TEXT_CELL.at(*position as u64), &self.cell_run(cx.style, *at));
            }
        }
        if let Some(disclosure) = placed.disclosure.filter(|_| !self.disclosure_by_host) {
            let words = cx.words::<ListWords>();
            let tip = if self.group == Some(true) { words.collapse_tip.clone() } else { words.expand_tip.clone() };
            cx.part(DISCLOSURE, disclosure).sense(Sense::CLICK).pointer_only("Left and Right open and close the row").tooltip(tip);
        }
        if self.progress.is_some() {
            let wrapped = self.lines.as_ref().map_or(0.0, |text| {
                let run = text.run().look(&cx.style.detail).wrap(self.lines_wrap());
                sizes.gap + cx.layout_at(&run, self.text_block(placed.label, sizes, lines, 0.0).0.width()).size().y
            });
            let wrapped = wrapped + self.below_height(sizes);
            cx.part(PROGRESS, self.progress_band(placed.label, sizes, lines, wrapped, cx.flow.is_rtl()));
            self.progress_field_at = self.progress_field_rect(placed.label, sizes, lines, wrapped, cx.flow.is_rtl());
        }
        // Clamped lines that the clamp cuts show whole in a tooltip of their own, which a cut label's tooltip on the
        // row does not hide.
        if let Some(text) = self.lines.as_ref().filter(|_| self.line_limit.is_some()) {
            let run = text.run().look(&cx.style.detail).wrap(self.lines_wrap());
            let layout = cx.layout_at(&run, self.text_block(placed.label, sizes, lines, 0.0).0.width());
            if layout.elided {
                let (band, top) = self.text_block(placed.label, sizes, lines, sizes.gap + layout.size().y);
                let detail = if self.detail_line() { lines.detail } else { 0.0 };
                let lines_top = top + lines.label + detail + sizes.gap;
                let rect = Rect::from_x_y_ranges(band.x_range(), lines_top..=lines_top + layout.size().y);
                cx.part(LINES, rect).tooltip(Label::from(text.text().into_owned()));
            }
        }
        // A selectable cell's text part takes the pointer over its text, so a tip there would never show.
        for (at, position, cell) in &placed.texts {
            let Some((_, tip)) = self.tips.iter().find(|(column, _)| *column == self.texts[*at].column) else { continue };
            if !self.cell_selects(*at) {
                cx.part(CELL_TIP.at(*position as u64), Rect::from_x_y_ranges(cell.x_range(), rect.y_range())).tooltip(tip.clone());
            }
        }
        self.room_tip_part(&placed, sizes, rect, cx);
        // The thumbnails come first among the focusable parts, as they come first on the row.
        let mut focusable = self.thumb_parts(&placed, cx);
        // Declared after the thumbnails, so its tip shows over the first one's corner; it senses nothing, so a press
        // there stays the thumbnail's.
        if let (Some(status), Some(badge)) = (&self.thumb_status, badge) {
            let part = cx.part(THUMB_STATUS, badge).pointer_only("A status badge is described in the row's access tree; the keys act on the row");
            if let Some(tip) = &status.tip {
                let _ = part.tooltip(tip.clone());
            }
        }
        let style = cx.style;
        let look = &style.cell;
        for (at, position, cell) in &placed.statuses {
            let cell = Rect::from_x_y_ranges(cell.x_range(), rect.y_range());
            let slots = self.status_slots(
                *at,
                cell,
                sizes,
                cx.flow.is_rtl(),
                look,
                StatusMeasure {
                    text_width: &|run| cx.layout_at(run, f32::INFINITY).size().x,
                    action_width: &|action| cx.face(action_link(action, look)).x,
                },
            );
            let status = &self.statuses[*at].status;
            if let Some(tip) = &status.tip {
                // The tip covers the icon and the text; the action keeps its own pointer target beside them.
                let tipped = slots.icon.map_or(slots.text, |icon| icon.union(slots.text));
                cx.part(STATUS.at(*position as u64), tipped).tooltip(tip.clone());
            }
            if let Some(action) = slots.action {
                cx.part(STATUS_ACTION.at(*at as u64), action).sense(Sense::CLICK | Sense::FOCUS).focusable();
                focusable = true;
            }
        }
        for (at, (_, link)) in placed.extras.iter().enumerate() {
            if let Some(link) = link {
                cx.part(LINK.at(at as u64), *link).sense(Sense::CLICK | Sense::FOCUS).focusable();
                focusable = true;
            }
        }
        focusable |= self.trailing_parts(&placed, sizes.icon, cx);
        if focusable {
            cx.roving(Roving::new(NavShape::Flat));
        }
        self.declare_lead_part(&placed, rect, cx);
        if let Some(slot) = placed.icon.filter(|_| self.shows_icon(sizes)) {
            let shape = Rect::from_center_size(slot.center(), Vec2::splat(sizes.mark));
            cx.part(ICON, shape);
        }
        if let (Some(slot), Some((_, name))) = (placed.chip, &self.label_chip) {
            cx.part(CHIP, slot).tooltip(name.clone());
        }
        if let (true, Some(slot)) = (self.grip, placed.icon) {
            // The click is the grip's (the row's menu); a drag passes on to the list, whose own press moves the row.
            let rect = Rect::from_x_y_ranges(slot.x_range(), rect.y_range());
            cx.part(GRIP, rect)
                .sense(Sense::CLICK | Sense::PASSES_DRAG)
                .drag_to_root()
                .cursor(craft_behavior::CursorIcon::Grab)
                .pointer_only("The grip is a pointer target; the menu key opens the row's menu");
        }
    }

    fn flags(&self) -> Flags {
        if self.highlight { Flags::EMPHASIZED } else { Flags::empty() }
    }

    /// The link between two thumbnails, and a thumbnail that shows and hides what it opens; the row's other flips take
    /// the pointer only.
    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<PartRef>) -> bool {
        part.is_some_and(|part| {
            part.key == LINK || super::ThumbTarget::of_part(part).and_then(|target| self.thumb_button_of(target)).is_some_and(|opens| opens.is_some())
        })
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.spacer {
            return;
        }
        if let Some(open) = self.group {
            // The router hands an AccessKit Expand or Collapse on the disclosure to the row only when it changes the
            // state, so it asks what a click does.
            let disclosure: PartRef = DISCLOSURE.into();
            let by_access = cx
                .intents()
                .take_access_where(|request| {
                    request.target == Some(disclosure)
                        && matches!(request.action, craft_behavior::AccessAction::Expand | craft_behavior::AccessAction::Collapse)
                })
                .is_some();
            if by_access || cx.part_activated(DISCLOSURE).is_some() {
                let change = OpenChange::new((), !open);
                self.open = Some(if !by_access && cx.part(DISCLOSURE).press.mods.alt { change.all() } else { change });
            }
        }
        for (at, thumb) in self.extras.iter().enumerate() {
            let part = LINK.at(at as u64);
            if let Some((linked, _)) = &thumb.link
                && cx.part_activated(part).is_some()
            {
                self.event = Some(RowEvent::LinkToggled { thumb: at, linked: !linked });
            }
        }
        for at in 0..=self.extras.len() {
            let target = target_at(at);
            // An AccessKit Expand or Collapse on a thumbnail that opens something is its click: the router hands it over
            // only when it changes the state.
            if self.thumb_button_of(target).is_some_and(|expanded| expanded.is_some()) {
                let part = target.part();
                let by_access = cx
                    .intents()
                    .take_access_where(|request| {
                        request.target == Some(part)
                            && matches!(request.action, craft_behavior::AccessAction::Expand | craft_behavior::AccessAction::Collapse)
                    })
                    .is_some();
                if by_access {
                    let rect = cx.part_if_declared(part).map_or(Rect::NOTHING, |result| result.rect);
                    self.event = Some(RowEvent::ThumbClicked { target, mods: Mods::NONE, clicks: 1, rect });
                    continue;
                }
            }
            let Some(result) = cx.part_if_declared(target.part()) else { continue };
            let phase = result.press.phase;
            if let (PressPhase::DragStart { start, .. }, Some(payload)) = (phase, self.drag_at(RowDragSpot::Thumb(target)))
                && start.button == PointerButton::Primary
            {
                // The ghost takes the dragged thumbnail's own slot: a fitted extra keeps its picture's shape.
                let size = self.thumb_sizes(&cx.style.sizes).get(at).copied().unwrap_or_else(|| self.thumb_size(&cx.style.sizes));
                let preview = DragPreview::frame(size, None);
                crate::runtime::drag::start(&cx.ctx, cx.id, &cx.env, payload.clone(), Vec::new(), preview);
                self.event = Some(RowEvent::PartDrag(RowDragSpot::Thumb(target)));
            } else if let Some(source) = cx.part_activated(target.part()) {
                let clicks = part_clicks(source, phase);
                self.event = Some(RowEvent::ThumbClicked { target, mods: part_mods(cx, target.part(), source), clicks, rect: result.rect });
            }
        }
        for (at, cell) in self.statuses.iter().enumerate() {
            if cell.status.action.is_some() && cx.part_activated(STATUS_ACTION.at(at as u64)).is_some() {
                self.event = Some(RowEvent::CellAction { column: cell.column.clone() });
            }
        }
        if self.grip && cx.part_activated(GRIP).is_some() {
            self.menu = Some(cx.part(GRIP).rect);
        }
        if self.lead.is_some()
            && let Some(source) = cx.part_activated(LEAD)
        {
            self.event =
                Some(RowEvent::LeadClicked { mods: part_mods(cx, LEAD.into(), source), clicks: part_clicks(source, cx.part(LEAD).press.phase) });
        }
        for trailing in &self.trailing {
            let TrailingItem::Part { part, enabled, .. } = &trailing.item else { continue };
            let key = part.part();
            if let Some(payload) = self.drag_at(RowDragSpot::Trailing(*part)) {
                // A handle's click is the row's: only its drag is its own.
                if let Some(result) = cx.part_if_declared(key)
                    && matches!(result.press.phase, PressPhase::DragStart { start, .. } if start.button == PointerButton::Primary)
                {
                    let preview = DragPreview::frame(result.rect.size(), None);
                    crate::runtime::drag::start(&cx.ctx, cx.id, &cx.env, payload.clone(), Vec::new(), preview);
                    self.event = Some(RowEvent::PartDrag(RowDragSpot::Trailing(*part)));
                }
                continue;
            }
            // A part disabled while it held the focus is still the active part until the pass ends: an Enter in this
            // pass must not press it.
            if !*enabled {
                continue;
            }
            if let Some(source) = cx.part_activated(key) {
                if *part == TrailingPart::MENU {
                    self.menu = Some(cx.part(key).rect);
                } else {
                    let clicks = part_clicks(source, cx.part(key).press.phase);
                    let was_lead = match (source, &self.pressed) {
                        (FireSource::Pointer, Some(RowPressed::Part { was_lead, .. })) => *was_lead,
                        (FireSource::Pointer, _) => false,
                        _ => true,
                    };
                    self.event = Some(RowEvent::Trailing { part: *part, mods: part_mods(cx, key, source), clicks, was_lead, source });
                }
            }
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if !self.node {
            access.role(Role::None);
            return;
        }
        if self.spacer {
            access.name(Name::Decorative);
            return;
        }
        if self.caption_head {
            // A group's title heads its rows: the top groups at level 1, a nested group one level per depth under it.
            access.role(Role::HEADING).level(OutlineLevel::from_zero(self.depth.unwrap_or(0)));
        }
        let words = cx.words::<ListWords>();
        let label = cx.resolved.label;
        let name = match (&self.accessible_name, &self.detail) {
            (Some(name), _) => Name::Text(name.clone()),
            (None, Some(detail)) => Name::Joined(vec![label.to_owned(), detail.as_str().to_owned()]),
            (None, None) => Name::FromLabel,
        };
        access.name(name);
        // A drag handle is no button: its name is part of the row's description, as a mark's is.
        let handle = |part: &TrailingPart| self.drag_at(RowDragSpot::Trailing(*part)).is_some();
        let icons = self.trailing.iter().filter_map(|trailing| match &trailing.item {
            TrailingItem::Icon { name, .. } | TrailingItem::Text { name: Some(name), .. } => Some(name.as_str().to_owned()),
            TrailingItem::Part { part, name, .. } if handle(part) => Some(name.as_str().to_owned()),
            _ => None,
        });
        let percent =
            self.progress.and_then(|progress| progress.amount).map(|fraction| cx.format().percent(f64::from(Progress::clamped(fraction)), 0));
        let described: Vec<String> = self
            .clipped
            .then(|| words.clipped.as_str().to_owned())
            .into_iter()
            .chain(self.common.description.clone())
            .chain(self.lines.as_ref().filter(|_| self.line_limit.is_some()).map(|text| text.text().into_owned()))
            .chain(percent)
            .chain(icons)
            .collect();
        if !described.is_empty() {
            access.description(described.join(", "));
        }
        // The row lists every shortcut, including keycaps and shortcuts that drop out for room.
        let chords: Vec<&str> = self.chord_items.iter().map(|(_, spoken)| spoken.as_str()).collect();
        if !chords.is_empty() {
            access.shortcut(craft_keymap::Chord::list_shown(&chords));
        }
        // A row of read-outs tells its cells as its value, so a reader of the row alone hears what each line says.
        let mut cells: Vec<(usize, &str)> = self
            .texts
            .iter()
            .filter_map(|text| Some((self.cells.iter().position(|(column, _)| *column == text.column)?, text.text.as_str())))
            .collect();
        if !cells.is_empty() && !self.caption_head {
            cells.sort_by_key(|(position, _)| *position);
            let joined = cells.iter().map(|(_, text)| *text).collect::<Vec<_>>().join(", ");
            access.value(WordTemplate::new(words.cells_value.as_str()).fill(&[("row", label), ("cells", &joined)]));
        }
        if self.depth.is_some() {
            access.role(Role::TREE_ITEM);
        } else if self.option {
            access.role(Role::LIST_BOX_OPTION);
        }
        if self.progress.is_some() {
            access.node(PROGRESS, Role::PROGRESS_INDICATOR).name = Name::Text(label.to_owned());
        }
        self.keyed_part_nodes(access, cx, label);
        if let Some((_, name)) = &self.label_chip {
            access.node(CHIP, Role::IMAGE).name = Name::Text(name.as_str().to_owned());
        }
        // A rule head's group is always open and has no disclosure.
        if let Some(open) = self.group.filter(|_| !self.rule_head) {
            access.expanded(open);
            if !self.disclosure_by_host {
                let pattern = if open { &words.collapse } else { &words.expand };
                // the triangle names the row as a screen reader hears it
                let node = access.node(DISCLOSURE, Role::BUTTON);
                node.name = Name::Text(named(pattern, self.accessible_name.as_deref().unwrap_or(label)));
                node.automation_key("toggle");
            }
        }
        let selected =
            cx.resolved.selected == Some(true) || cx.env.facts_of(cx.resolved.id).is_some_and(|facts| facts.flags.contains(Flags::SELECTED));
        // The item step adds the row index; the column index is the cell's position among the row's columns.
        let column_of = |key: &ColumnKey| self.cells.iter().position(|(column, _)| column == key);
        if let Some(column) = self.label_column(&self.cells) {
            let node = access.node(LABEL_CELL, Role::CELL);
            if let Some(rect) = self.cell_rect(LABEL_CELL) {
                node.bounds(rect);
            }
            node.name = Name::Text(label.to_owned());
            node.grid.column_index = column_of(column);
            node.flags.set(Flags::SELECTED, selected);
        }
        self.toggle_nodes(access, &words, label, selected);
        for text in &self.texts {
            let Some(position) = self.cells.iter().position(|(column, _)| *column == text.column) else { continue };
            let node = access.node(TEXT_CELL.at(position as u64), Role::CELL);
            if let Some(rect) = self.cell_rect(TEXT_CELL.at(position as u64)) {
                node.bounds(rect);
            }
            node.name = Name::Text(text.text.as_str().to_owned());
            node.description = self.tips.iter().find(|(column, _)| *column == text.column).map(|(_, tip)| tip.as_str().to_owned());
            node.grid.column_index = Some(position);
            node.flags.set(Flags::SELECTED, selected);
        }
        for (at, cell) in self.statuses.iter().enumerate() {
            let Some(position) = self.cells.iter().position(|(column, _)| *column == cell.column) else { continue };
            let node = access.node(STATUS.at(position as u64), Role::CELL);
            if let Some(rect) = self.cell_rect(STATUS.at(position as u64)) {
                node.bounds(rect);
            }
            node.name = Name::Text(cell.status.text.as_str().to_owned());
            node.description = cell.status.tip.as_ref().map(|tip| tip.as_str().to_owned());
            node.grid.column_index = Some(position);
            node.flags.set(Flags::SELECTED, selected);
            if let Some(action) = &cell.status.action {
                let node = access.node(STATUS_ACTION.at(at as u64), Role::LINK);
                node.name = Name::Text(action.as_str().to_owned());
                node.under(STATUS.at(position as u64));
            }
        }
        for (at, thumb) in self.extras.iter().enumerate() {
            if let Some((_, name)) = &thumb.link {
                access.node(LINK.at(at as u64), Role::BUTTON).name = Name::Text(named(name, label));
            }
        }
        // A thumbnail the row does not show has no recorded rect, so it gets no node.
        for (target, name, description) in &self.thumb_names {
            let Some(rect) = self.cell_rect(target.part()) else { continue };
            let button = self.thumb_button_of(*target);
            let node = access.node(target.part(), if button.is_some() { Role::BUTTON } else { Role::IMAGE });
            node.bounds(rect);
            node.name = Name::Text(named(name, label));
            node.description = description.as_ref().or_else(|| self.thumb_tip_of(*target)).map(|text| cx.env.resolve(text).as_str().to_owned());
            if let Some(Some(open)) = button {
                node.expanded(open);
            }
            if let Some(key) = self.key_of_thumb(*target) {
                node.full_key(key);
            }
        }
        if let (Some(status), Some(rect)) = (&self.thumb_status, self.cell_rect(THUMB_STATUS)) {
            let node = access.node(THUMB_STATUS, Role::IMAGE);
            node.bounds(rect);
            node.name = Name::Text(status.text.as_str().to_owned());
            node.description = status.tip.as_ref().map(|tip| tip.as_str().to_owned());
        }
        self.trailing_nodes(access, cx, &words, label);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.separator {
            ui.draw().rule(RuleKind::Divider, cx.rect.left_center(), cx.rect.right_center());
            return;
        }
        if self.spacer {
            return;
        }
        let style = cx.style;
        let sizes = &style.slotted();
        let rtl = cx.flow.is_rtl();
        let rect = cx.rect;
        self.paint_status_tone(ui, cx);
        if self.rule_head {
            let y = rect.center().y;
            ui.draw().rule(RuleKind::Divider, Pos2::new(rect.left(), y), Pos2::new(rect.right(), y));
            return;
        }
        if let Some(card) = &style.card_fill {
            // The card under the room it keeps above itself, with the row's corners.
            let body = Rect::from_min_max(Pos2::new(rect.left(), (rect.top() + self.room_above(sizes)).min(rect.bottom())), rect.max);
            ui.draw().fill(&PaintShape::Rect(body, style.surface.radius), cx.resolve(card));
        }
        let document = self.document_run(cx.resolved.label, egui::Color32::PLACEHOLDER).map(|run| {
            let runs = [run];
            ui.with_style(cx.resolved.variant, |scx| DocText::new(&runs).layout(&cx.ctx, scx.tokens, cx.env.text_direction()).size())
        });
        let widths =
            self.widths_for_label(style, sizes, cx.resolved.label, document.map(|size| size.x), &|run| ui.draw().layout(run, f32::INFINITY).size().x);
        let document = document.map(|size| size.y);
        let placed = self.place(sizes, &widths, rect, rtl);
        self.label_rect = placed.label;
        {
            let draw = ui.draw();
            if let (Some(slot), Some((color, _))) = (placed.chip, &self.label_chip) {
                draw.icon(Rect::from_center_size(slot.center(), Vec2::splat(sizes.mark)), &crate::primitives::IconSpec::swatch(*color));
            }
            if self.layer && self.divider_below {
                draw.edge_rule(RuleKind::Divider, rect, RectSide::Bottom);
            }
            if self.layer {
                // Each toggle cell's rule lies just past the cell, where a cell's fill never covers it.
                for &x in &placed.dividers {
                    let after = if rtl { rect.left()..=x } else { x..=rect.right() };
                    draw.edge_rule(RuleKind::Divider, Rect::from_x_y_ranges(after, rect.y_range()), RectSide::start(rtl));
                }
            }
        }
        let show_icon = self.shows_icon(sizes);
        self.paint_toggles(ui, cx, &placed);
        let ink = cx.resolve(&style.text.color);
        self.paint_marks(&ui.draw(), cx, &placed, ink);
        let label_hue = self.hued(ui, cx, HueTarget::Label);
        // The row's icon ink: a data hue aimed at the icon, else the style's icon ink. An inked thumbnail takes it too.
        let icon_ink = self.hued(ui, cx, HueTarget::Icon).unwrap_or_else(|| cx.resolve(&style.icon.color));
        self.paint_lead(ui, cx, &placed);
        if let Some(open) = self.group
            && placed.disclosure.is_some()
            && !self.disclosure_by_host
        {
            let name = self.accessible_name.clone().unwrap_or_else(|| cx.resolved.label.to_owned());
            let face = Disclosure::new(Bind::given(open)).node(false).label(name);
            part_face(ui, DISCLOSURE.into(), face, self.on_fill_ink(cx).as_ref());
        }
        {
            let draw = ui.draw();
            if let Some(slot) = placed.marker {
                // `leading_first` puts the thumbnail or icon before the mark, so its arm turns round to reach it.
                let leading_before = self.leading_first && (placed.first.is_some() || placed.icon.is_some());
                draw_clip_arrow(&draw, slot, rtl != leading_before, ink);
            }
            if let (Some(slot), Some(on)) = (placed.check, self.check) {
                let square = Rect::from_center_size(slot.center(), Vec2::splat(sizes.icon));
                // A radio list (`ChosenOption::Radio`) marks every option, as a menu's radio rows do; else the chosen
                // option alone shows the check.
                match (cx.env.get::<super::ChosenOption>() == super::ChosenOption::Radio, on) {
                    (true, true) => draw.filled_radio_mark(square.center(), sizes.icon, ink),
                    (true, false) => draw.empty_radio_mark(square.center(), sizes.icon, ink),
                    (false, true) => draw.check_mark(square, ink),
                    (false, false) => {}
                }
            }
            if let Some(slot) = placed.icon
                && let Some(icon) = self.icon.as_mut()
                && show_icon
            {
                icon.color.get_or_insert(icon_ink);
                draw.icon(Rect::from_center_size(slot.center(), Vec2::splat(sizes.mark)), icon);
            }
        }
        self.paint_thumbs(ui, cx, (&placed, sizes), ink, icon_ink);
        let (text_end, label_rect, name) = if self.thumbnails_only {
            (placed.label.top(), placed.label, placed.label)
        } else {
            let lines = self.text_lines(style, cx.env.type_sizes());
            self.paint_text(&ui.draw(), cx, (placed.label, sizes), lines, label_hue, document)
        };
        self.name_rect = name;
        if let Some(field) = &mut self.label_field
            && let Some(item) = field.item.take()
        {
            item.show(ui, label_key(), label_rect);
        }
        let mut from = 0.0;
        for (at, below) in self.below.iter_mut().enumerate() {
            let (Some(item), Some(size)) = (below.item.take(), below.size) else { continue };
            let width = size.ideal.x.min((placed.label.width() - from).max(0.0));
            let x = if rtl { placed.label.right() - from - width } else { placed.label.left() + from };
            item.show(ui, below_key(at), Rect::from_min_size(Pos2::new(x, text_end + sizes.gap), Vec2::new(width, size.ideal.y)));
            from += width + sizes.gap;
        }
        if let Some(progress) = self.progress {
            let face = progress.amount.map_or_else(Progress::indeterminate, Progress::new);
            let face = if progress.tone == Tone::Neutral { face } else { face.variant(Variant::look(Emphasis::Solid, progress.tone)) };
            ui.face(PROGRESS, face);
        }
        if let (Some(field), Some(at)) = (&mut self.progress_field, self.progress_field_at)
            && let Some(item) = field.item.take()
        {
            item.show(ui, progress_key(), at);
        }
        self.paint_cells(ui, cx, &placed, sizes);
        self.paint_statuses(ui, cx, &placed, sizes);
        self.paint_cell_fields(ui, cx, &placed, sizes);
        self.paint_trailing(ui, cx, &placed, sizes.icon);
        self.paint_outlines(ui, cx, &placed);
    }

    fn finish(self, cx: Cx<'_, Self>) -> RowOutput {
        RowOutput { response: cx.response.clone(), event: self.event, open: self.open, menu: self.menu, label: self.label_rect, name: self.name_rect }
    }
}

/// The press count of an activation: the click's count for a pointer click, 1 for a key or AccessKit activation.
fn part_clicks(source: FireSource, phase: PressPhase) -> u32 {
    match (source, phase) {
        (FireSource::Pointer, PressPhase::Release { start, click: true, .. }) => start.clicks,
        _ => 1,
    }
}

/// The modifiers of an activation of `part`: those held at a click, none for a key or AccessKit activation.
fn part_mods(cx: &Cx<'_, ListRow<'_>>, part: PartRef, source: FireSource) -> Mods {
    match source {
        FireSource::Pointer => cx.part(part).press.mods,
        _ => Mods::NONE,
    }
}

impl ListRow<'_> {
    /// Whether the width of the label's text decides where the trailing items go.
    fn fits_label(&self) -> bool {
        self.trailing_after_label || self.has_further_chords()
    }

    /// The widths a row in `sizes`, those `style` lays out by, places its parts by, with the label's own where the row needs it.
    /// `document` is the width of the label as document text, in a row that paints it so.
    fn widths_for_label(
        &self,
        style: &ListRowStyle,
        sizes: &Sizes,
        label: &str,
        document: Option<f32>,
        text_width: &dyn Fn(&TextRun<'_>) -> f32,
    ) -> Widths {
        let mut widths = self.widths(sizes, &style.detail, text_width);
        if self.fits_label() {
            widths.label_text = Some(document.unwrap_or_else(|| text_width(&self.label_run(label).look(self.label_look(style)))));
        }
        widths
    }

    /// The tooltip over the thumbnail `target` (`thumb_tip`).
    fn thumb_tip_of(&self, target: ThumbTarget) -> Option<&Label> {
        self.thumb_tips.iter().find(|(held, _)| *held == target).map(|(_, tip)| tip)
    }

    /// Declares a part per thumbnail, in the row's order; whether one of them is a focus stop.
    fn thumb_parts(&self, placed: &Placed, cx: &mut PartsCx<'_, Self>) -> bool {
        let mut focusable = false;
        let thumbs = placed.first.into_iter().chain(placed.extras.iter().map(|(thumb, _)| *thumb));
        for (at, thumb) in thumbs.enumerate() {
            let target = target_at(at);
            let button = self.thumb_button_of(target).is_some();
            let pick = Sense::CLICK | Sense::PICKS_ITEM | if button { Sense::FOCUS } else { Sense::empty() };
            let part = cx.part(target.part(), thumb);
            let part = if button { part.focusable() } else { part.pointer_only("A thumbnail is a pointer target; the keys act on the row") };
            // A drag the thumbnail does not start itself passes to the collection, which drags the row.
            let part = if self.drag_at(RowDragSpot::Thumb(target)).is_some() {
                part.sense(pick | Sense::DRAG)
            } else {
                part.sense(pick | Sense::PASSES_DRAG).drag_to_root()
            };
            let part = match self.thumb_tip_of(target) {
                Some(tip) => part.tooltip(tip.clone()),
                None => part,
            };
            if let Some((_, cursor)) = self.cursors.iter().find(|(held, _)| *held == target) {
                part.cursor(cursor.clone());
            }
            focusable |= button;
        }
        focusable
    }

    /// Declares the parts of the trailing items placed in their slots, each a square of `side`; whether one of them is a
    /// focus stop.
    fn trailing_parts(&self, placed: &Placed, side: f32, cx: &mut PartsCx<'_, Self>) -> bool {
        let mut focusable = false;
        for (at, (trailing, slot)) in self.trailing.iter().zip(&placed.items).enumerate() {
            let Some(slot) = slot else { continue };
            let shape = Rect::from_center_size(slot.center(), Vec2::splat(side));
            match &trailing.item {
                TrailingItem::Text { name: None, .. } | TrailingItem::Hosted(_) => {}
                TrailingItem::Text { name: Some(name), short: Some(_), .. } if placed.short => {
                    cx.part(TRAILING_ICON.at(at as u64), shape).tooltip(name.clone());
                }
                TrailingItem::Text { name: Some(name), .. } => {
                    cx.part(TRAILING_TEXT.at(at as u64), *slot).tooltip(name.clone());
                }
                TrailingItem::Icon { name, .. } => {
                    cx.part(TRAILING_ICON.at(at as u64), shape).tooltip(name.clone());
                }
                TrailingItem::Part { part, face, name, enabled, .. } => {
                    // A text face takes its whole slot; the other faces the icon square in it.
                    let shape = if matches!(face, TrailingFace::Strong(_)) { *slot } else { shape };
                    let key = part.part();
                    if self.drag_at(RowDragSpot::Trailing(*part)).is_some() {
                        cx.part(key, shape)
                            .sense(Sense::CLICK | Sense::DRAG | Sense::PICKS_ITEM)
                            .pointer_only("A drag handle is a pointer target; a click on it is a click on the row")
                            .tooltip(name.clone());
                    } else if *enabled {
                        let name = self.part_name(*part, name, &cx.words::<ListWords>(), cx.resolved.label);
                        let on = matches!(face, TrailingFace::Toggle { on: true, .. });
                        let flags = if on { Flags::CHECKED } else { Flags::empty() };
                        cx.part(key, shape).flags(flags).sense(Sense::CLICK | Sense::FOCUS).focusable().tooltip(name);
                        focusable = true;
                    } else {
                        cx.part(key, shape).tooltip(name.clone());
                    }
                }
            }
        }
        focusable
    }

    /// Declares the part of `room_tip`: what the label's band leaves past the row's text, on the side its paragraph
    /// runs to, over the row's height. It senses nothing, so a press there stays the row's, and its hit area is that
    /// room alone. None while the row is renamed or its label is a component, or with a progress line, which crosses
    /// the whole band.
    fn room_tip_part(&self, placed: &Placed, sizes: &Sizes, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let taken = self.renaming || self.label_field.is_some() || self.label_has_field() || self.progress.is_some();
        let Some(tip) = self.room_tip.as_ref().filter(|_| !taken) else {
            return;
        };
        let gap = sizes.gap;
        let width = |run: &TextRun<'_>, room: f32| cx.layout_at(run, room).size().x;
        let detail = self.detail.as_ref().map(|detail| width(&self.detail_run(detail).look(&cx.style.detail), f32::INFINITY));
        // A heading's detail sits at the end of the label's line and leaves the title the rest of it.
        let beside = detail.filter(|_| self.heading).map_or(0.0, |detail| detail.min(placed.label.width()) + gap);
        let title = (placed.label.width() - beside).max(0.0);
        let x = if cx.flow.is_rtl() { placed.label.right() - title } else { placed.label.left() };
        // How far the name reaches from where its line starts: a document label may be centred or end-aligned.
        let label = match (self.document_run(cx.resolved.label, egui::Color32::PLACEHOLDER), &self.document) {
            (Some(run), Some(rows)) => {
                let runs = [run];
                let shown = DocText::new(&runs).layout(cx.ui.ctx(), cx.tokens, cx.env.text_direction()).size().x.min(title);
                let before = match rows.align {
                    HAlign::Start => 0.0,
                    HAlign::Center => 0.5,
                    HAlign::End => 1.0,
                };
                shown + (title - shown) * before
            }
            _ => width(&self.label_run(cx.resolved.label).look(self.label_look(cx.style)), f32::INFINITY),
        };
        let line = match detail.filter(|_| !self.heading) {
            Some(detail) if self.detail_line() => label.max(detail),
            Some(detail) if detail > 0.0 => label + gap + detail,
            _ => label,
        };
        // The wrapped lines and the components under the text.
        let wrapped =
            self.lines.as_ref().map_or(0.0, |lines| width(&lines.run().look(&cx.style.detail).wrap(self.lines_wrap()), placed.label.width()));
        let under = wrapped.max(self.below_width(sizes));
        let (from, to) = if cx.env.text_direction().is_rtl() {
            (x, (x + title - line).min(placed.label.right() - under) - gap)
        } else {
            ((x + line).max(placed.label.left() + under) + gap, x + title)
        };
        if to <= from {
            return;
        }
        cx.part(ROOM_TIP, Rect::from_x_y_ranges(from..=to, rect.y_range())).exact_hit().tooltip(tip.clone());
    }

    /// The access nodes of the toggle cells and of the toggles in them, `selected` as the row is.
    fn toggle_nodes(&self, access: &mut Access, words: &ListWords, label: &str, selected: bool) {
        let column_of = |key: &ColumnKey| self.cells.iter().position(|(column, _)| column == key);
        for (at, toggle) in self.toggles.iter().enumerate() {
            let cell = access.node(TOGGLE_CELL.at(at as u64), Role::CELL);
            if let Some(rect) = self.cell_rect(TOGGLE_CELL.at(at as u64)) {
                cell.bounds(rect);
            }
            cell.name = Name::Text(label.to_owned());
            cell.grid.column_index = column_of(&toggle.column);
            cell.flags.set(Flags::SELECTED, selected);
            // The collection reports the toggle of its own toggle column under this cell, with its state and click: the
            // painted toggle adds no node of its own.
            if self.toggle_columns.contains(&toggle.column) {
                access.node(TOGGLE.at(at as u64), Role::None);
                continue;
            }
            let role = if toggle.check_box { Role::CHECK_BOX } else { Role::BUTTON };
            let node = access.node(TOGGLE.at(at as u64), role);
            node.name = Name::Text(named(toggle.name_pattern(words), label));
            node.under(TOGGLE_CELL.at(at as u64));
            if let Some(key) = &toggle.key {
                node.full_key(key.clone());
            }
        }
    }

    /// Paints the lead column in its slot: its lines placed as its `LeadAlign` says, or the lead picture.
    fn paint_lead(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, placed: &Placed) {
        let rtl = cx.flow.is_rtl();
        let rect = cx.rect;
        let body = self.lead_body(rect, &cx.style.sizes);
        let gap_row = cx.style.sizes.gap_row;
        let Some(slot) = placed.icon else { return };
        let Some(column) = &mut self.lead else {
            if let Some(paint) = self.lead_paint.take() {
                let _ = ui.child("lead", Rect::from_x_y_ranges(slot.x_range(), rect.y_range()), RowThumb::new(paint));
            }
            return;
        };
        let detail = &cx.style.detail;
        let text_height = ui.draw().layout(&column.widest_run(detail, self.lead_role), f32::INFINITY).size().y;
        let heights: Vec<_> = column.line_heights(text_height).collect();
        let height = heights.iter().sum::<f32>() + gap_row * column.lines.len().saturating_sub(1) as f32;
        let mut top = column.top(body, height, cx.style.sizes.gap / 2.0);
        // A page number stands at the slot's end so the labels after it line up; a time and what it is on, and a
        // top-aligned column's lines, read from the slot's start.
        let at_left = (column.at_start || column.align == LeadAlign::Top) != rtl;
        for (at, (line, line_height)) in column.lines.iter_mut().zip(heights).enumerate() {
            let time = matches!(line, LeadLine::Time(_));
            match line {
                LeadLine::Text(text) | LeadLine::Time(text) => {
                    let draw = ui.draw();
                    let run = if time {
                        lead_run(text, detail, TypeRole::Mono).color(cx.style.accent_text)
                    } else {
                        lead_run(text, detail, self.lead_role).color(cx.resolve(&detail.color))
                    };
                    let shown = draw.layout(&run, slot.width());
                    let x = if at_left { slot.left() } else { slot.right() - shown.size().x };
                    draw.galley(Pos2::new(x, top + (line_height - shown.size().y) / 2.0), &shown);
                }
                LeadLine::Field(field) => {
                    if let Some(item) = field.item.take() {
                        item.show(ui, lead_key(at), Rect::from_min_size(Pos2::new(slot.left(), top), Vec2::new(slot.width(), line_height)));
                    }
                }
            }
            top += line_height + gap_row;
        }
    }

    /// The height of the tallest line of the row's shown text and status cells where it is higher than the label's line
    /// `label`, else 0.
    fn grown_cell_line(&self, style: &ListRowStyle, sizes: &TypeTokens, label: f32) -> f32 {
        // Neither look is higher unless an app changed one, and the cells of every row pass here.
        if [&style.cell, &style.cell_muted].iter().all(|look| look.line_height(sizes) <= label) {
            return 0.0;
        }
        let shown = |column: &ColumnKey| self.cells.iter().any(|(key, _)| key == column);
        let texts = self.texts.iter().filter(|text| shown(&text.column)).map(|text| self.cell_look(style, &text.column));
        let status = self.statuses.iter().any(|cell| shown(&cell.column)).then_some(&style.cell);
        grown(texts.chain(status).map(|look| look.line_height(sizes)).fold(0.0, f32::max), label)
    }

    /// Reports the width of the row's content in each of its columns (`MeasureCx::cell_width`): `own` for the label
    /// column, which holds everything but the toggle and text cells, less the empty toggle columns its band spans,
    /// and a text cell's line with its insets. A toggle cell's column has its own width.
    fn report_cell_widths(&self, cx: &MeasureCx<'_, Self>, sizes: &Sizes, own: f32) {
        if let Some((at, first, last)) = self.label_span(&self.cells) {
            let spanned: f32 = (first..=last).filter(|position| *position != at).map(|position| self.cells[position].1.width()).sum();
            cx.cell_width(&self.cells[at].0, (own - spanned).max(0.0));
        }
        let inset = 2.0 * sizes.cell_inset;
        for (at, text) in self.texts.iter().enumerate() {
            if self.cells.iter().any(|(column, _)| *column == text.column) {
                // The run the cell paints, so a numeric column's tabular figures count in its width.
                let line = cx.layout_at(&self.cell_run(cx.style, at), f32::INFINITY).size().x;
                let swatch = if self.cell_swatches.iter().any(|(column, _)| *column == text.column) { sizes.icon + sizes.gap } else { 0.0 };
                cx.cell_width(&text.column, line + swatch + inset);
            }
        }
        for (column, field) in &self.cell_fields {
            if let Some(size) = field.size
                && self.cells.iter().any(|(key, _)| key == column)
            {
                let suffix = self.texts.iter().find(|text| text.column == *column && self.field_suffixes.contains(column)).map_or(0.0, |text| {
                    cx.layout_at(&TextRun::new(text.text.as_str()).look(self.cell_look(cx.style, column)), f32::INFINITY).size().x + sizes.gap
                });
                cx.cell_width(column, size.ideal.x + suffix + inset);
            }
        }
        // A status cell holds its icon, text and action whole, with the gaps the slots keep between them.
        let look = &cx.style.cell;
        for cell in &self.statuses {
            if self.cells.iter().any(|(column, _)| *column == cell.column) {
                let width = |run: &TextRun<'_>| cx.layout_at(run, f32::INFINITY).size().x;
                let status = &cell.status;
                let icon = if crate::notices::tone_icon(status.tone).is_some() { sizes.icon + sizes.gap } else { 0.0 };
                let action = status.action.as_ref().map_or(0.0, |action| sizes.gap + cx.face(action_link(action, look)).x);
                cx.cell_width(&cell.column, icon + width(&TextRun::new(status.text.as_str()).look(look)) + action + inset);
            }
        }
    }

    /// The ink of the part `target` when a colour from data inks it (`hue`): the colour read against the row's fill this
    /// pass over the surface the row sits on, with the selection's and the disabled row's paired inks. A dimmed row
    /// keeps its own ink.
    fn hued(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, target: HueTarget) -> Option<StyleColor> {
        let (color, _) = self.hue.filter(|(_, on)| *on == target && !matches!(self.ink, RowInk::Dimmed | RowInk::Disabled))?;
        let fill = Rgba::from(cx.resolve(&cx.style.surface.fill).egui());
        let form = RowForm::of(self.option, self.command);
        let ink = ui.with_style(cx.resolved.variant, |scx| {
            let ground = Rgba::from(scx.surface(cx.env.surface()).fill);
            hued_ink(scx, color, over(fill, ground), form)
        });
        Some(cx.resolve(&ink))
    }

    /// The label as one run of document text in `ink`, for a row of `document_rows`; `None` for a row of UI text.
    pub(super) fn document_run<'s>(&self, label: &'s str, ink: egui::Color32) -> Option<DocRun<'s>> {
        let rows = self.document.as_ref()?;
        let run = DocRun::new(label, rows.font.clone(), rows.size, DataColor::new(ink));
        Some(if self.italic { run.italic() } else { run })
    }

    /// Measures each hosted component not yet measured in this pass, for its slot.
    fn measure_hosted(&mut self, cx: &MeasureCx<'_, Self>) {
        if let Some(column) = &mut self.lead {
            for (at, line) in column.lines.iter_mut().enumerate() {
                if let LeadLine::Field(field) = line
                    && field.size.is_none()
                    && let Some(item) = field.item.as_mut()
                {
                    let ideal = item.measure(cx, lead_key(at), Proposal::Ideal);
                    let least = item.measure(cx, lead_key(at), Proposal::Min).x;
                    field.size = Some(HostedSize { ideal, least });
                }
            }
        }
        if let Some(field) = &mut self.progress_field
            && field.size.is_none()
            && let Some(item) = field.item.as_mut()
        {
            let ideal = item.measure(cx, progress_key(), Proposal::Ideal);
            let least = item.measure(cx, progress_key(), Proposal::Min).x;
            field.size = Some(HostedSize { ideal, least });
        }
        if let Some(field) = &mut self.label_field
            && field.size.is_none()
            && let Some(item) = field.item.as_mut()
        {
            let ideal = item.measure(cx, label_key(), Proposal::Ideal);
            let least = item.measure(cx, label_key(), Proposal::Min).x;
            field.size = Some(HostedSize { ideal, least });
        }
        for (at, trailing) in self.trailing.iter_mut().enumerate() {
            if let TrailingItem::Hosted(hosted) = &mut trailing.item
                && hosted.size.is_none()
                && let Some(item) = hosted.item.as_mut()
            {
                let ideal = item.measure(cx, field_key(at), Proposal::Ideal);
                let least = item.measure(cx, field_key(at), Proposal::Min).x;
                hosted.size = Some(HostedSize { ideal, least });
            }
        }
        for (at, below) in self.below.iter_mut().enumerate() {
            if below.size.is_none()
                && let Some(item) = below.item.as_mut()
            {
                let ideal = item.measure(cx, below_key(at), Proposal::Ideal);
                let least = item.measure(cx, below_key(at), Proposal::Min).x;
                below.size = Some(HostedSize { ideal, least });
            }
        }
        for (at, (_, field)) in self.cell_fields.iter_mut().enumerate() {
            if field.size.is_none()
                && let Some(item) = field.item.as_mut()
            {
                let ideal = item.measure(cx, cell_key(at), Proposal::Ideal);
                let least = item.measure(cx, cell_key(at), Proposal::Min).x;
                field.size = Some(HostedSize { ideal, least });
            }
        }
    }

    /// The nodes of the lead column and the thumbnails, which are pointer targets with no node of their own until a
    /// host keys them: each keyed with the host's whole key and named by its text, else the row's `label`.
    fn keyed_part_nodes(&self, access: &mut Access, cx: &Cx<'_, Self>, label: &str) {
        if let Some(key) = &self.lead_key
            && cx.part_if_declared(LEAD).is_some()
        {
            let lead = self.lead.as_ref().and_then(|column| {
                column.lines.iter().find_map(|line| match line {
                    LeadLine::Text(text) | LeadLine::Time(text) => Some(cx.env.resolve(text).as_str().to_owned()),
                    LeadLine::Field(_) => None,
                })
            });
            let node = access.node(LEAD, Role::LABEL);
            node.name = Name::Text(lead.unwrap_or_else(|| label.to_owned()));
            node.full_key(key.clone());
        }
        for (at, key) in &self.thumb_keys {
            let target = target_at(*at);
            // A named thumbnail's node carries its key (`thumb_names` in `access`).
            if self.thumb_names.iter().any(|(named, ..)| *named == target) {
                continue;
            }
            let part = target.part();
            if cx.part_if_declared(part).is_some() {
                let node = access.node(part, Role::IMAGE);
                node.name = Name::Text(label.to_owned());
                node.description = self.thumb_tip_of(target).map(|tip| cx.env.resolve(tip).as_str().to_owned());
                node.full_key(key.clone());
            }
        }
    }

    /// The whole key the host gave the thumbnail `target` (`thumb_key`).
    fn key_of_thumb(&self, target: super::ThumbTarget) -> Option<std::sync::Arc<str>> {
        self.thumb_keys.iter().find(|(at, _)| target_at(*at) == target).map(|(_, key)| key.clone())
    }

    /// The nodes of the trailing icons and of the trailing parts, shown or revealed (a drag handle has none: it is part
    /// of the row's description), each with the whole key the host gave its place.
    fn trailing_nodes(&self, access: &mut Access, cx: &Cx<'_, Self>, words: &ListWords, label: &str) {
        let trailing_key = |at: usize| self.trailing_keys.iter().find(|(held, _)| *held == at).map(|(_, key)| key.clone());
        for (at, trailing) in self.trailing.iter().enumerate() {
            match &trailing.item {
                TrailingItem::Text { name: Some(name), short: Some(_), .. } => {
                    if let Some(rect) = self.cell_rect(TRAILING_ICON.at(at as u64)) {
                        let node = access.node(TRAILING_ICON.at(at as u64), Role::IMAGE);
                        node.bounds(rect);
                        node.name = Name::Text(name.as_str().to_owned());
                    }
                }
                TrailingItem::Text { .. } | TrailingItem::Hosted(_) => {}
                TrailingItem::Part { part, .. } if self.drag_at(RowDragSpot::Trailing(*part)).is_some() => {}
                TrailingItem::Icon { name, .. } => {
                    let node = access.node(TRAILING_ICON.at(at as u64), Role::IMAGE);
                    node.name = Name::Text(name.as_str().to_owned());
                    if let Some(key) = trailing_key(at) {
                        node.full_key(key);
                    }
                }
                TrailingItem::Part { part, face, name, enabled, .. } => {
                    // A row's menu remains accessible before hover. A heading never registered
                    // that button, so it must never offer a reader a command it cannot perform.
                    if cx.part_if_declared(part.part()).is_none() {
                        continue;
                    }
                    let name = self.part_name(*part, name, words, label);
                    let role = if matches!(face, TrailingFace::Toggle { .. }) { Role::SWITCH } else { Role::BUTTON };
                    let node = access.node(part.part(), role);
                    node.name = Name::Text(name.as_str().to_owned());
                    node.enabled = *enabled;
                    if let Some(key) = trailing_key(at) {
                        node.full_key(key);
                    }
                    match face {
                        TrailingFace::Disclosure { open } => {
                            node.expanded(*open);
                        }
                        TrailingFace::Toggle { on, .. } => node.flags.set(Flags::CHECKED, *on),
                        _ => {}
                    }
                }
            }
        }
    }

    /// The name of the trailing part `part`: the one given, or "More ({row})" for the row's menu button.
    fn part_name(&self, part: TrailingPart, name: &Label, words: &ListWords, row: &str) -> Label {
        if part == TrailingPart::MENU { Label::from(named(&words.more, row)) } else { name.clone() }
    }

    /// Declares the leading text's row-picking target around any hosted fields.
    fn declare_lead_part(&self, placed: &Placed, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if let (Some(slot), Some(column)) = (placed.icon, &self.lead) {
            let sizes = cx.style.sizes;
            let line_height = cx.layout_at(&column.widest_run(&cx.style.detail, self.lead_role), f32::INFINITY).size().y;
            let heights: Vec<_> = column.line_heights(line_height).collect();
            let total = heights.iter().sum::<f32>() + sizes.gap_row * column.lines.len().saturating_sub(1) as f32;
            // The lines stand where `paint_lead` draws them.
            let mut top = column.top(self.lead_body(rect, &sizes), total, sizes.gap / 2.0);
            let mut previous_field_bottom = rect.top();
            for (at, (line, height)) in column.lines.iter().zip(&heights).enumerate() {
                if matches!(line, LeadLine::Text(_) | LeadLine::Time(_)) {
                    let mut next_top = top + height + sizes.gap_row;
                    let mut bottom = rect.bottom();
                    for (next, height) in column.lines.iter().zip(&heights).skip(at + 1) {
                        if matches!(next, LeadLine::Field(_)) {
                            bottom = next_top;
                            break;
                        }
                        next_top += height + sizes.gap_row;
                    }
                    let target = Rect::from_x_y_ranges(slot.x_range(), previous_field_bottom..=bottom);
                    cx.part(LEAD, target)
                        .sense(Sense::CLICK | Sense::PICKS_ITEM)
                        .pointer_only("The leading text is a pointer target; the keys act on the row");
                    break;
                }
                previous_field_bottom = top + height;
                top += height + sizes.gap_row;
            }
        }
    }

    /// The part of the row's `rect` its content stands in: below the room it keeps above itself (`room_above`), where
    /// the label and the lead column's lines are set.
    fn lead_body(&self, rect: Rect, sizes: &Sizes) -> Rect {
        Rect::from_min_max(Pos2::new(rect.left(), (rect.top() + self.room_above(sizes)).min(rect.bottom())), rect.max)
    }

    /// Keeps the placed rect of each node the access step bounds: the cells (the label cell's is the label band, which
    /// spans the label column and the empty toggle columns beside it), the thumbnails and the status `badge`.
    /// A trailing text shown as its short icon keeps the icon's square under the part key of a trailing icon.
    fn record_cell_bounds(&mut self, placed: &Placed, icon: f32, badge: Option<Rect>) {
        let toggles = placed.toggles.iter().map(|(at, cell)| (TOGGLE_CELL.at(*at as u64), *cell));
        let texts = placed.texts.iter().map(|(_, position, cell)| (TEXT_CELL.at(*position as u64), *cell));
        let statuses = placed.statuses.iter().map(|(_, position, cell)| (STATUS.at(*position as u64), *cell));
        let shorts = self.trailing.iter().zip(&placed.items).enumerate().filter_map(|(at, (trailing, slot))| match (&trailing.item, slot) {
            (TrailingItem::Text { short: Some(_), .. }, Some(slot)) if placed.short => {
                Some((TRAILING_ICON.at(at as u64), Rect::from_center_size(slot.center(), Vec2::splat(icon))))
            }
            _ => None,
        });
        let thumbs = placed
            .first
            .into_iter()
            .chain(placed.extras.iter().map(|(thumb, _)| *thumb))
            .enumerate()
            .map(|(at, thumb)| (target_at(at).part(), thumb));
        let badge = badge.map(|rect| (PartRef::from(THUMB_STATUS), rect));
        self.cell_bounds = std::iter::once((LABEL_CELL.into(), placed.band))
            .chain(toggles)
            .chain(texts)
            .chain(statuses)
            .chain(shorts)
            .chain(thumbs)
            .chain(badge)
            .collect();
    }

    /// Whether the thumbnail `target` acts as a button (`ListRow::thumb_button`), and the expanded state of what it opens.
    fn thumb_button_of(&self, target: super::ThumbTarget) -> Option<Option<bool>> {
        self.thumb_buttons.iter().find(|(held, _)| *held == target).map(|(_, expanded)| *expanded)
    }

    /// The placed rect of the cell node `part`, which `parts` recorded.
    fn cell_rect(&self, part: impl Into<PartRef>) -> Option<Rect> {
        let part = part.into();
        self.cell_bounds.iter().find(|(key, _)| *key == part).map(|(_, rect)| *rect)
    }

    /// The collection does not flip `toggle` in this row (`ItemSource::toggle_enabled`): its cell paints in the
    /// Disabled state and shows no hover.
    pub(super) fn toggle_closed(&self, toggle: &ToggleCell) -> bool {
        self.closed_toggles.contains(&toggle.column)
    }

    /// The parts of the row's toggle cells: their flags, held state, inactive state and tooltip with the toggle's key. A
    /// check face's part is a square of `side`.
    fn toggle_parts(&self, placed: &Placed, side: f32, cx: &mut PartsCx<'_, Self>) {
        for (at, cell) in &placed.toggles {
            let toggle = &self.toggles[*at];
            let mut flags = Flags::empty();
            flags.set(Flags::CHECKED, toggle.state == ToggleState::On);
            flags.set(Flags::MIXED, toggle.state == ToggleState::Mixed);
            let shape = if matches!(toggle.face, ToggleFace::Check) { Rect::from_center_size(cell.center(), Vec2::splat(side)) } else { *cell };
            let key = self.toggle_keys.iter().find(|(column, _)| *column == toggle.column).map(|(_, chord)| *chord);
            let tip = match (&toggle.tooltip, key) {
                (Some(tip), None) => tip.clone(),
                (tip, Some(chord)) => {
                    let base = match tip {
                        Some(tip) => cx.env.resolve(tip).as_str().to_owned(),
                        None => named(toggle.name_pattern(&cx.words::<ListWords>()), cx.resolved.label),
                    };
                    Label::from(crate::contract::tooltip::with_chord(&base, &chord, crate::runtime::windows::os_of(cx.ui.ctx())))
                }
                // Without the host's words the cell says what it switches, its name (L-196: every cell is hinted).
                (None, None) => Label::from(named(toggle.name_pattern(&cx.words::<ListWords>()), cx.resolved.label)),
            };
            let held = match &self.pressed {
                Some(RowPressed::Cell(column)) => *column == toggle.column,
                Some(RowPressed::Row) => toggle.row_press,
                _ => false,
            };
            let part = cx.part(TOGGLE.at(*at as u64), shape).flags(flags).held(held).inactive(self.toggle_closed(toggle));
            let _ = part.tooltip(tip);
        }
    }
}
