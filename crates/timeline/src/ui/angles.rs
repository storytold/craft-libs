//! [`AngleGrid`]: one letterboxed picture split into press cells with captions, for a multi-camera monitor.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::preview::{FrameFit, FramePreview, fill_letterbox, frame_rect};
use craft_behavior::{Axis, IconId, Metrics, NavShape, PartKey, PartRef, Roving, Sense};
use craft_theme::{ControlSize, Variant};
use craft_ui::buttons::{ActiveLook, SwitchMeaning, ToggleButton};
use craft_ui::contract::{
    Access, Bind, Common, Component, Cx, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pattern, Pointer as _, Props, Role, RowAlign, Show as _,
    ShowContainer as _,
};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::form_dialogs::{PagerStep, PanePager};
use craft_ui::primitives::{IconSpec, PaintShape, StrokeWidth, TextRun};
use craft_ui::runtime::access::part_key;
use craft_ui::runtime::commands::FireSource;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::style::{ComponentStyle, FocusLook, StyleColor, StyleCx, TypeRole};
use egui::{CornerRadius, Rect, Response, TextureId, Ui, Vec2, pos2, vec2};
use std::{borrow::Cow, sync::Arc};

/// One cell of an [`AngleGrid`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AngleCell {
    /// The cell's caption.
    pub caption: Label,
    /// The cell's tooltip.
    pub tooltip: Option<Label>,
}

impl AngleCell {
    /// A cell captioned `caption`, with no tooltip.
    pub fn new(caption: impl Into<Label>) -> Self {
        Self { caption: caption.into(), tooltip: None }
    }

    /// The cell's tooltip.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Label>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }
}

craft_ui::words! {
    /// The words of the angle grid: the Record chip's texts and its name.
    #[non_exhaustive]
    pub struct AngleWords {
        record: "angles.record" = "Record";
        recording: "angles.recording" = "REC";
        record_toggle: "angles.recordToggle" = "Multi-Camera Record On/Off";
    }
}

/// A secondary activation of an [`AngleGrid`] cell ([`AngleGridOutput::secondary`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AngleSecondary {
    /// The cell, by its place in the cells.
    pub cell: usize,
    /// The modifiers held: for a secondary click, those of its press (Control for a macOS Control-click); none for
    /// the Menu key or the access tree's action.
    pub mods: craft_keymap::Mods,
    /// Whether it was a secondary click, not the Menu key or the access tree's secondary action.
    pub pointer: bool,
}

/// The style of an angle grid.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AngleGridStyle {
    /// The least size. The grid paints over its whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring.
    #[style(focus)]
    pub focus: FocusLook,
    /// Each angle's name: `text.normal`.
    pub caption: StyleColor,
    /// The fill behind each angle's name and behind the Record control: `surface.sunken`.
    pub chip: StyleColor,
    /// The outline of the hovered angle: `overlay.line`.
    pub hover: StyleColor,
    /// The outline of the active angle: `status.warn.solid`.
    pub warn: StyleColor,
    /// The outline of the active angle while recording: `status.bad.solid`.
    pub bad: StyleColor,
    /// How far the hovered and active outlines stand inside an angle's cell, in points.
    pub inset: f32,
    /// Between a name chip's edge and its text, on every side.
    pub chip_padding: f32,
    /// Between a name chip and the room the active outline takes.
    pub chip_margin: f32,
    /// How far the Record chip stands in from the view's top start corner: the regular pad, as a monitor's overlay
    /// controls stand in from its picture area.
    #[style(closed = "the Record chip is placed by the same token; a `TokenAdjust` changes both")]
    record_inset: f32,
    /// The corners of the name chips and of the plate behind the Record control.
    pub radius: CornerRadius,
}

/// What [`AngleGrid`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct AngleGridOutput {
    /// The grid's response.
    pub response: Response,
    /// The cell pressed, by its place in the cells, with the modifiers held: for a click, those of its press.
    pub pressed: Option<(usize, craft_keymap::Mods)>,
    /// The cell given a secondary activation: a secondary click on it (macOS delivers a Control-click as one, with
    /// Control held), the Menu key or Shift+F10 while it has focus, or the access tree's secondary action on its node.
    /// A host gives it its own meaning, beside a press.
    pub secondary: Option<AngleSecondary>,
    /// The pager's step.
    pub page: Option<PagerStep>,
}

impl Outcome for AngleGridOutput {
    type Value = craft_ui::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }

    #[cfg(feature = "screen-testing")]
    fn story_facts(&self) -> craft_ui::testing::StoryOutput {
        craft_ui::testing::StoryOutput { id: Some(self.response.id), clicked: self.pressed.is_some(), ..Default::default() }
    }
}

/// One letterboxed picture split into press cells with captions; the active cell is outlined warn (bad while recording),
/// arrows rove the cells, Enter presses the focused one, and a secondary click, the Menu key or the access tree's
/// secondary action reports the cell as [`AngleGridOutput::secondary`].
#[must_use = "show the grid with `show`"]
#[derive(Pattern, Props)]
pub struct AngleGrid<'a> {
    label: Label,
    cells: &'a [AngleCell],
    cols: usize,
    rows: usize,
    /// The picture the cells split.
    #[prop]
    picture: Option<(TextureId, Vec2)>,
    /// The active cell.
    #[prop]
    active: Option<usize>,
    /// Whether the grid is recording.
    #[prop]
    recording: bool,
    /// The zero-based page index and page count, when there is more than one.
    #[prop]
    pager: Option<(usize, usize)>,
    /// The armed flag of the Record chip; without it no chip shows.
    #[prop]
    record: Option<Bind<'a, bool>>,
    /// The grid's script name; its cells are keyed under it.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
}

impl<'a> AngleGrid<'a> {
    /// A grid named `label` of `cells` in `cols` columns and `rows` rows.
    pub fn new(label: impl Into<Label>, cells: &'a [AngleCell], cols: usize, rows: usize) -> Self {
        Self {
            label: label.into(),
            cells,
            cols,
            rows,
            picture: None,
            active: None,
            recording: false,
            pager: None,
            record: None,
            automation_key: None,
        }
    }

    /// Shows the grid.
    pub fn show(self, ui: &mut Ui) -> AngleGridOutput {
        let Self { label, cells, cols, rows, picture, active, recording, pager, record, automation_key } = self;
        let words = Env::of(ui).words::<AngleWords>();
        let mut record = record;
        let shown = Stack::new().fill().show(ui, |ui, _| {
            // A small flat chip in the view's corner on the captions' plate, a regular pad in, as production's stood: off the
            // angles' pictures where the grid letterboxes, over angle 1's corner where it does not.
            let mut button = record.as_mut().map(|bind| {
                let text = if recording { words.recording.clone() } else { words.record.clone() };
                let button = ToggleButton::new(text, bind.reborrowed())
                    .icon(IconSpec::svg(IconId::new("circle_filled")))
                    .meaning(SwitchMeaning::Record)
                    .active_look(ActiveLook::Ink)
                    .variant(Variant::GHOST)
                    .size(ControlSize::Sm)
                    .tooltip(words.record_toggle.clone());
                match &automation_key {
                    Some(key) => button.automation_key(part_key(key, "record")),
                    None => button,
                }
                .with_changes(ui)
            });
            let size = button.as_mut().map(|button| button.measure_in(ui, craft_behavior::Proposal::Ideal));
            let mut leaf = AngleCells {
                common: Common::new(),
                cells: Cow::Borrowed(cells),
                cols,
                rows,
                picture,
                active,
                recording,
                page: pager.map_or(0, |p| p.0),
                pressed: None,
                secondary: None,
                plate: size,
            }
            .label(label.clone());
            if let Some(key) = &automation_key {
                leaf = leaf.automation_key(Arc::clone(key));
            }
            let out = leaf.show(ui);
            if let (Some(button), Some(size)) = (button, size) {
                let margin = Env::of(ui).tokens.space.pad.regular;
                let rect = out.response.rect.shrink(margin);
                let x = if ui.style().right_to_left { rect.right() - size.x } else { rect.left() };
                button.show_at(ui, Rect::from_min_size(pos2(x, rect.top()), size));
            }
            let mut page = None;
            if let Some((at, count)) = pager.filter(|(_, count)| *count > 1) {
                let mut control =
                    PanePager { shown: at.saturating_add(1), count, back: at > 0, next: at.saturating_add(1) < count, ..PanePager::default() };
                if let Some(key) = &automation_key {
                    control = control.key_buttons(part_key(key, "pagePrev"), part_key(key, "pageNext"));
                }
                Row::new().fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    page = control.clone().show(ui);
                });
            }
            (out, page)
        });
        let (out, page) =
            shown.inner.unwrap_or_else(|| (AngleGridOutput { response: shown.output.clone(), pressed: None, secondary: None, page: None }, None));
        AngleGridOutput { response: out.response, pressed: out.pressed, secondary: out.secondary, page }
    }
}

/// The painted cells of an [`AngleGrid`].
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter, sample = AngleCells::sample)]
struct AngleCells<'a> {
    #[common]
    common: Common,
    cells: Cow<'a, [AngleCell]>,
    cols: usize,
    rows: usize,
    picture: Option<(TextureId, Vec2)>,
    active: Option<usize>,
    recording: bool,
    page: usize,
    pressed: Option<(usize, craft_keymap::Mods)>,
    secondary: Option<AngleSecondary>,
    /// The size of the Record chip, whose plate the cells paint under it.
    plate: Option<Vec2>,
}

const CELL: PartKey = PartKey::new("angle");

fn picture_rect(rect: Rect, picture: Option<(TextureId, Vec2)>) -> Rect {
    picture
        .filter(|(_, size)| size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0)
        .map_or(rect, |(_, size)| frame_rect(rect, size, FrameFit::Letterbox).0)
}

impl AngleCells<'_> {
    fn sample() -> Self {
        // One angle: the story's cell is small, and half of it has no room for a name's chip in larger margins.
        let cells = Cow::Owned(vec![AngleCell::new("Camera 1")]);
        Self {
            common: Common::new(),
            cells,
            cols: 1,
            rows: 1,
            picture: None,
            active: None,
            recording: false,
            page: 0,
            pressed: None,
            secondary: None,
            plate: None,
        }
        .label("Angles")
    }

    fn cell_rect(&self, rect: Rect, i: usize, rtl: bool) -> Rect {
        let cols = self.cols.max(1);
        let size = picture_rect(rect, self.picture).size() / vec2(cols as f32, self.rows.max(1) as f32);
        let col = if rtl { cols - 1 - i % cols } else { i % cols };
        Rect::from_min_size(picture_rect(rect, self.picture).min + vec2(col as f32 * size.x, (i / cols) as f32 * size.y), size)
    }

    fn count(&self) -> usize {
        self.cells.len().min(self.cols.saturating_mul(self.rows))
    }
}

/// The modifiers held as the button of the click on `part` went down. The part's own modifiers are those of the release;
/// they count where the press is not among the last ones that the window took.
fn press_mods(cx: &Cx<'_, AngleCells<'_>>, part: PartRef) -> craft_keymap::Mods {
    let press = cx.part(part).press;
    let taken = press.phase.start().and_then(|start| craft_ui::runtime::pointer::taken_press(&cx.ctx, &start));
    taken.map_or(press.mods, |taken| taken.mods)
}

impl Component for AngleCells<'_> {
    const ROLE: Role = Role::GROUP;
    const SHOWS_LABEL: bool = false;
    type Style = AngleGridStyle;
    type Output = AngleGridOutput;

    fn style(cx: &StyleCx<'_>, _: AngleCellsStyleKey) -> AngleGridStyle {
        let t = cx.tokens;
        AngleGridStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            caption: cx.color(t.color.text.normal),
            chip: cx.color(t.color.surface.sunken),
            hover: cx.color(t.color.overlay.line),
            warn: cx.color(t.color.status.warn.solid),
            bad: cx.color(t.color.status.bad.solid),
            inset: t.space.gap.tight / 2.0,
            chip_padding: t.space.gap.tight,
            chip_margin: t.space.gap.tight,
            record_inset: t.space.pad.regular,
            radius: cx.field().radius,
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }
    fn sense(&self) -> Sense {
        Sense::HOVER
    }
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.room.unwrap_or(0.0), 0.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        for (i, cell) in self.cells.iter().take(self.count()).enumerate() {
            let part = cx
                .part(CELL.at(i as u64), self.cell_rect(rect, i, cx.flow.is_rtl()))
                .sense(Sense::CLICK | Sense::CONTEXT_CLICK | Sense::FOCUS)
                .focusable();
            if let Some(tip) = &cell.tooltip {
                part.tooltip(tip.clone());
            }
        }
        if self.count() > 0 {
            cx.roving(Roving::new(NavShape::bounded_grid(self.cols)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // Activation and pointer releases belong to this pass; a second pass has no repeated input.
        self.pressed = (0..self.count()).find_map(|i| {
            let part = CELL.at(i as u64);
            cx.part_activated(part).map(|source| {
                let mods = match source {
                    FireSource::Pointer => press_mods(cx, part),
                    FireSource::Key => cx.activation().map_or(craft_keymap::Mods::NONE, |a| a.mods),
                    _ => craft_keymap::Mods::NONE,
                };
                (i, mods)
            })
        });
        // Every cell answers its own secondary request, so each pass that shows the cells asks each one.
        self.secondary = None;
        for i in 0..self.count() {
            let part = CELL.at(i as u64);
            if let Some((_, pointer)) = cx.part_context_menu(part)
                && self.secondary.is_none()
            {
                let mods = if pointer { press_mods(cx, part) } else { craft_keymap::Mods::NONE };
                self.secondary = Some(AngleSecondary { cell: i, mods, pointer });
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        let picture = self.picture.filter(|(_, size)| size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0);
        if picture.is_some() {
            ui.child(PartKey::new("picture"), rect, FramePreview::new("", picture));
        } else {
            fill_letterbox(ui, rect);
        }
        let draw = ui.draw();
        // Each caption stands inside where the active outline runs, so the outline frames it rather than crossing it,
        // in every cell alike.
        let outline = cx.style.inset + draw.width(StrokeWidth::Heavy);
        for (i, cell) in self.cells.iter().take(self.count()).enumerate() {
            let r = self.cell_rect(rect, i, cx.flow.is_rtl());
            if cx.part_if_declared(CELL.at(i as u64)).is_some_and(|p| p.hovered) {
                draw.stroke(&PaintShape::Rect(r.shrink(cx.style.inset), CornerRadius::ZERO), StrokeWidth::Hairline, cx.style.hover);
            }
            if self.active == Some(i) {
                // The whole stroke stands inside the inset edge, as production's inside stroke: centred on the edge it
                // straddled the pixels and read thinner than its width.
                let inside = cx.style.inset + draw.width(StrokeWidth::Heavy) / 2.0;
                draw.stroke(
                    &PaintShape::Rect(r.shrink(inside), CornerRadius::ZERO),
                    // The live angle must read at a glance over any picture.
                    StrokeWidth::Heavy,
                    if self.recording { cx.style.bad } else { cx.style.warn },
                );
            }
            let caption = cx.env.resolve(&cell.caption);
            let run = TextRun::new(caption.as_str()).role(TypeRole::Caption).color(cx.style.caption).elide();
            let room = r.shrink(outline + cx.style.chip_margin);
            let padding = 2.0 * cx.style.chip_padding;
            let layout = draw.layout(&run, (room.width() - padding).max(0.0));
            let chip = Rect::from_min_size(pos2(room.left(), room.bottom() - layout.size().y - padding), layout.size() + Vec2::splat(padding));
            draw.fill(&PaintShape::Rect(chip, cx.style.radius), cx.style.chip);
            draw.galley(chip.min + Vec2::splat(cx.style.chip_padding), &layout);
        }
        // The Record chip stands on the captions' plate, in the view's top start corner, over the picture or the panel.
        if let Some(size) = self.plate {
            let inner = rect.shrink(cx.style.record_inset);
            let x = if cx.flow.is_rtl() { inner.right() - size.x } else { inner.left() };
            draw.fill(&PaintShape::Rect(Rect::from_min_size(pos2(x, inner.top()), size), cx.style.radius), cx.style.chip);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        for (i, cell) in self.cells.iter().take(self.count()).enumerate() {
            let node = access.node(CELL.at(i as u64), Role::BUTTON);
            node.name = Name::Text(cx.env.resolve(&cell.caption).as_str().to_owned());
            let number = self.page.saturating_mul(self.cols).saturating_mul(self.rows).saturating_add(i).saturating_add(1);
            node.automation_key(&format!("angle.{number}"));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> AngleGridOutput {
        AngleGridOutput { response: cx.response.clone(), pressed: self.pressed, secondary: self.secondary, page: None }
    }
}
