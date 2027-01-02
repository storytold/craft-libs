//! [`NotesEditor`] (N3.18): a multi-line rich-text box for speaker or page notes (PowerPoint's Notes pane): the
//! notes' bold, italic, underline and colour runs drawn while editing, bullets and numbers at each paragraph's start
//! with wrapped lines under the text, not under the bullet; typing keeps the formatting around the caret. Read-only,
//! the same component is the presenter's notes pane.
//!
//! The notes are the app's; [`NotesText`] is the shape the editor reads and writes.

#[cfg(feature = "suite")]
pub(crate) mod stories;

mod text;

use craft_behavior::{EditCommand, EditorInput, Granularity, Insets, Intent, Metrics, NavMove, PointerButton, PressPhase, Sense, TextPos};
use craft_theme::variant::Tone;
use craft_ui::canvas::context_click;
use craft_ui::contract::{
    Animate as _, Commands as _, Common, Component, Cx, Focus as _, MeasureCx, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _,
    Remember as _, Role, WordSetCx as _,
};
use craft_ui::fonts::FontRef;
use craft_ui::primitives::{
    DocRun, DocText, EditorLine, EditorPurpose, EditorRun, EditorState, FlagMark, PaintShape, StrokeWidth, TextLayout, TextRun, paint_galley_flags,
};
use craft_ui::runtime::commands::ClipItem;
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::runtime::pending::Pending;
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, SurfaceLook, TypeRole, within};
use egui::epaint::text::CharIndex;
use egui::{Pos2, Rect, Response, Shape, Vec2};
use std::ops::Range;

use super::editor::word_boundary;
use crate::lists::line_starts;
pub use text::{NotesParagraph, NotesRun, NotesText};
use text::{locate, markers_of, paragraph_range, splice};

/// The largest indent, points.
const MAX_INDENT: f32 = 400.0;
/// The notes' default text size in document points: indents are in document points and scale by the shown text
/// size over this size.
const DOCUMENT_SIZE: f32 = 12.0;
/// The width the editor measures at its zoom of 1 when its parent gives no room, document points.
const DEFAULT_WIDTH: f32 = 168.0;
/// The document form's minimum number of zoomed body-role lines.
const DOCUMENT_MIN_LINES: f32 = 4.0;
/// The pane form's minimum number of zoomed body-role lines.
const PANE_MIN_LINES: f32 = 2.0;
craft_ui::words! {
    /// The notes pane's words (PowerPoint's).
    #[non_exhaustive]
    pub struct NotesLabels {
        notes: "notes.notes" = "Notes";
        placeholder: "notes.placeholder" = "Click to add notes";
        empty: "notes.empty" = "No notes.";
    }
}

/// Which flags remain visible while editing, without changing their context lookup indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotesFlagPolicy {
    /// Paints every flag.
    #[default]
    All,
    /// Hides a flag containing the focused live caret, including its end.
    OutsideCaret,
}

/// The notes editor's minimum content height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotesEditorForm {
    /// Keeps the four-line minimum.
    #[default]
    Document,
    /// Measures at least two body-role lines at the current zoom.
    Pane,
}

/// A flagged character range in the notes, such as a misspelt or repeated word.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NotesFlag {
    /// The flagged character range of the notes text.
    pub range: Range<usize>,
    /// The tone used to paint the flag.
    pub tone: Tone,
    /// The mark shape of this flag; [`None`] uses the environment's [`FlagMark`]. It never changes context targeting.
    pub mark: Option<FlagMark>,
}

impl NotesFlag {
    /// A flagged character range painted in `tone` with the environment's [`FlagMark`].
    pub fn new(range: Range<usize>, tone: Tone) -> Self {
        Self { range, tone, mark: None }
    }

    /// Paints this flag with `mark` instead of the environment's [`FlagMark`].
    #[must_use]
    pub fn mark(mut self, mark: FlagMark) -> Self {
        self.mark = Some(mark);
        self
    }
}

/// The context menu position, the character under it and its containing flag's index.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct NotesContext {
    /// Where the context menu hangs.
    pub at: Pos2,
    /// The character under a pointer request, or the live caret offset for a keyboard request.
    pub char: usize,
    /// The first containing flag's original input index, including flags hidden by the paint policy.
    pub flag: Option<usize>,
}

/// What the editor did this pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct NotesEditorOutput {
    /// The editor's response.
    pub response: Response,
    /// The notes changed this pass: the app stores them (one undo step per typing run).
    pub changed: bool,
    /// The context request received this pass, including the character and containing flag.
    pub context: Option<NotesContext>,
}

impl Outcome for NotesEditorOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The notes' look: the text well with a field's side padding all round, the body type at the pane's zoom, the text and
/// caret colours and the selection fill. Indents are in document points and scale with the text size.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NotesEditorStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// The padding round the text and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The text colour.
    pub ink: StyleColor,
    /// The placeholder's colour: the muted text role. The placeholder is in the body role whatever `body_size` says.
    pub muted: StyleColor,
    /// The selection fill.
    pub selection: StyleColor,
    /// The size of the body text, points.
    pub body_size: f32,
    /// The body role's line height, points: the editor is at least a few of these high. The text's own lines follow
    /// `body_size`.
    pub line_height: f32,
    /// The largest indent, points.
    pub max_indent: f32,
}

/// The position of the caret and the selection anchor in chars of [`NotesText::plain`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Cursor {
    caret: usize,
    anchor: usize,
    /// The pass time of the last edit or move: the blink restarts from it.
    blink_start: f64,
}

impl Cursor {
    /// The caret and anchor after the pointer reached char `at`: a press (`Some((clicks, shift))`) places the caret,
    /// Shift extends from the anchor, a double press selects the word and a triple press the paragraph; a drag
    /// (`None`) moves the caret from the anchor.
    fn point(&mut self, plain: &str, at: usize, press: Option<(u32, bool)>) {
        let Some((clicks, shift)) = press else {
            self.caret = at;
            return;
        };
        match clicks {
            0 | 1 => {
                self.caret = at;
                if !shift {
                    self.anchor = at;
                }
            }
            2 => {
                self.caret = word_boundary(plain, at, true);
                self.anchor = word_boundary(plain, self.caret, false);
            }
            _ => {
                let range = paragraph_range(plain, locate(plain, at).0);
                self.anchor = range.start;
                self.caret = range.end;
            }
        }
    }
}

/// The editor, built per pass over the app's notes.
///
/// - Text at the body type role × [`zoom`](NotesEditor::zoom), wrapped to the width; each paragraph laid out at its
///   indent, its marker ([`crate::lists::markers`]) drawn at its first line's start.
/// - An empty editor shows the placeholder, or the empty word when read-only; the editor is named by the notes word.
/// - Read-only (`Props::read_only`) it filters input to what changes no text and is the presenter's view.
/// - Bold, italic and underline toggles are the app's commands, not the editor's.
/// - [`flags`](NotesEditor::flags) paint character ranges with their tone and the environment's [`FlagMark`], or the
///   flag's own [`NotesFlag::mark`]; [`flag_policy`](NotesEditor::flag_policy) can hide flags containing the focused live caret.
/// - Pointer and keyboard context requests report their character and the first containing flag's original index
///   through [`NotesEditorOutput::context`], including in read-only editors.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub struct NotesEditor<'a> {
    #[common]
    common: Common,
    notes: &'a mut NotesText,
    /// Flagged character ranges painted with each flag's tone and mark, or the environment's flag mark.
    #[prop]
    flags: &'a [NotesFlag],
    /// Hides the caret's flag in paint only when requested.
    #[prop]
    flag_policy: NotesFlagPolicy,
    /// The editor's document or pane form.
    #[prop]
    form: NotesEditorForm,
    /// The notes pane's zoom (PowerPoint's Zoom of the notes pane), a factor over the body type role's size; 1 by
    /// default.
    #[prop(quantity = "zoom factor")]
    zoom: f32,
    changed: bool,
    context: Option<NotesContext>,
}

impl<'a> NotesEditor<'a> {
    /// An editor named `label` over `notes`, shown at the body size.
    pub fn new(label: impl Into<Label>, notes: &'a mut NotesText) -> Self {
        NotesEditor {
            common: Common::new(),
            notes,
            flags: Default::default(),
            flag_policy: Default::default(),
            form: Default::default(),
            zoom: 1.0,
            changed: false,
            context: None,
        }
        .label(label)
    }
}
impl NotesEditor<'_> {
    fn context_at(&self, at: Pos2, char: usize) -> NotesContext {
        NotesContext { at, char, flag: self.flags.iter().position(|flag| flag.range.contains(&char)) }
    }

    /// The char of the notes under `pos`: the paragraph whose rows hold the point (the last one below them all), then
    /// the galley's character at the point, laid out as `paint` lays it out.
    fn char_at(&self, cx: &Cx<'_, Self>, pos: Pos2) -> usize {
        let style = &cx.style;
        let area = cx.content_rect;
        let size = style.body_size * self.zoom;
        let marks = markers_of(self.notes);
        let mut y = area.top();
        let mut at = 0usize;
        let mut hit = 0usize;
        for (index, (paragraph, marker)) in self.notes.paragraphs.iter().zip(&marks).enumerate() {
            let laid = lay_out(style, paragraph, marker.as_deref(), size, area.width(), &|text| cx.layout_doc(text));
            let origin = area.left() + laid.margin;
            let length: usize = paragraph.runs.iter().map(|run| run.text.chars().count()).sum();
            if index == 0 || pos.y >= y {
                hit = at + laid.text.galley.cursor_from_pos(pos - Pos2::new(origin, y)).index.0.min(length);
            }
            y += laid.text.size().y.max(size);
            at += length + 1;
        }
        hit
    }

    /// A keyboard anchor uses the owned character offset, avoiding a hit test at a soft wrap or a dependency on paint.
    fn position_of_char(&self, cx: &Cx<'_, Self>, char: usize) -> Pos2 {
        let style = &cx.style;
        let area = cx.content_rect;
        let size = style.body_size * self.zoom;
        let marks = markers_of(self.notes);
        let mut y = area.top();
        let mut at = 0usize;
        for (paragraph, marker) in self.notes.paragraphs.iter().zip(&marks) {
            let laid = lay_out(style, paragraph, marker.as_deref(), size, area.width(), &|text| cx.layout_doc(text));
            let length: usize = paragraph.runs.iter().map(|run| run.text.chars().count()).sum();
            if (at..=at + length).contains(&char) {
                let cursor = laid.text.galley.pos_from_cursor(egui::text::CCursor::new(char - at));
                return Pos2::new(area.left() + laid.margin, y) + cursor.left_bottom().to_vec2();
            }
            y += laid.text.size().y.max(size);
            at += length + 1;
        }
        area.min + Vec2::new(0.0, size)
    }

    /// Applies one input to the notes' plain text and the cursor; returns whether the text changed.
    fn apply(&self, plain: &mut String, cursor: &mut Cursor, input: EditorInput, clip: Option<&str>) -> bool {
        let chars = plain.chars().count();
        cursor.caret = cursor.caret.min(chars);
        cursor.anchor = cursor.anchor.min(chars);
        let selected = cursor.caret.min(cursor.anchor)..cursor.caret.max(cursor.anchor);
        let insert = |plain: &mut String, cursor: &mut Cursor, text: &str| {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            splice(plain, selected.clone(), &text);
            cursor.caret = selected.start + text.chars().count();
            cursor.anchor = cursor.caret;
            true
        };
        match input {
            EditorInput::Text(text) => insert(plain, cursor, &text),
            EditorInput::Newline { .. } => insert(plain, cursor, "\n"),
            EditorInput::Tab => insert(plain, cursor, "\t"),
            EditorInput::Edit(EditCommand::Paste) => clip.is_some_and(|text| insert(plain, cursor, text)),
            EditorInput::Edit(EditCommand::Cut) if !selected.is_empty() => insert(plain, cursor, ""),
            EditorInput::Edit(EditCommand::SelectAll) => {
                cursor.anchor = 0;
                cursor.caret = chars;
                false
            }
            EditorInput::Delete { forward, by, .. } => {
                let range = if !selected.is_empty() {
                    selected
                } else {
                    let at = cursor.caret;
                    let to = match (forward, by) {
                        (false, Granularity::Line | Granularity::Paragraph | Granularity::Document) => {
                            paragraph_range(plain, locate(plain, at).0).start
                        }
                        (false, Granularity::Word) => word_boundary(plain, at, false),
                        (false, _) => at.saturating_sub(1),
                        (true, Granularity::Unit) => (at + 1).min(chars),
                        (true, _) => word_boundary(plain, at, true),
                    };
                    to.min(at)..to.max(at)
                };
                if range.is_empty() {
                    return false;
                }
                splice(plain, range.clone(), "");
                cursor.caret = range.start;
                cursor.anchor = range.start;
                true
            }
            EditorInput::DeleteSurrounding { before, after, unit, .. } => {
                let byte = |at: usize| plain.char_indices().nth(at).map_or(plain.len(), |(byte, _)| byte);
                let (before, after) =
                    (unit.chars_before(before, &plain[..byte(selected.start)]), unit.chars_after(after, &plain[byte(selected.end)..]));
                let (from, to) = (selected.start.saturating_sub(before), (selected.end + after).min(chars));
                if from == selected.start && to == selected.end {
                    return false;
                }
                splice(plain, selected.end..to, "");
                splice(plain, from..selected.start, "");
                cursor.caret = from + selected.len();
                cursor.anchor = from;
                true
            }
            EditorInput::Move(step, mods) => {
                let (index, column) = locate(plain, cursor.caret);
                let to = match step {
                    NavMove::Back | NavMove::Forward => {
                        let forward = step == NavMove::Forward;
                        if mods.by != Granularity::Unit {
                            word_boundary(plain, cursor.caret, forward)
                        } else if !selected.is_empty() && !mods.extend {
                            if forward { selected.end } else { selected.start }
                        } else if forward {
                            (cursor.caret + 1).min(chars)
                        } else {
                            cursor.caret.saturating_sub(1)
                        }
                    }
                    NavMove::Up | NavMove::Down if matches!(mods.by, Granularity::Paragraph | Granularity::Document) => {
                        if step == NavMove::Up {
                            0
                        } else {
                            chars
                        }
                    }
                    NavMove::Up | NavMove::Down => {
                        let paragraphs = plain.split('\n').count();
                        let target = if step == NavMove::Up { index.checked_sub(1) } else { Some(index + 1).filter(|next| *next < paragraphs) };
                        target.map_or(cursor.caret, |target| {
                            let range = paragraph_range(plain, target);
                            range.start + column.min(range.len())
                        })
                    }
                    NavMove::Start | NavMove::End => {
                        if mods.by == Granularity::Document {
                            if step == NavMove::End { chars } else { 0 }
                        } else {
                            let range = paragraph_range(plain, index);
                            if step == NavMove::End { range.end } else { range.start }
                        }
                    }
                    _ => cursor.caret,
                };
                cursor.caret = to;
                if !mods.extend {
                    cursor.anchor = to;
                }
                false
            }
            EditorInput::Select { anchor, focus, .. } => {
                let at = |pos: TextPos| {
                    let range = paragraph_range(plain, pos.line);
                    let line: String = plain.chars().skip(range.start).take(range.len()).collect();
                    range.start + line.get(..pos.byte.min(line.len())).map_or(0, |head| head.chars().count())
                };
                cursor.anchor = at(anchor);
                cursor.caret = at(focus);
                false
            }
            _ => false,
        }
    }
}

impl Component for NotesEditor<'_> {
    const ROLE: Role = Role::MULTILINE_TEXT_INPUT;
    const INPUT: craft_ui::contract::Input = craft_ui::contract::Input::Editor;
    const KEYS: KeyUse = KeyUse::CODE;
    type Style = NotesEditorStyle;
    type Output = NotesEditorOutput;

    fn style(cx: &StyleCx<'_>, _: NotesEditorStyleKey) -> NotesEditorStyle {
        NotesEditorStyle {
            surface: cx.text_well(),
            metrics: Metrics::new().padding(Insets::uniform(cx.control().pad_x)),
            ink: cx.color(cx.tokens.color.text.normal),
            muted: cx.color(cx.tokens.color.text.muted),
            selection: cx.color(cx.tokens.color.state.text_selection),
            body_size: cx.tokens.typography.body.size,
            line_height: cx.tokens.typography.body.line_height,
            max_indent: MAX_INDENT,
        }
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::CONTEXT_CLICK | Sense::DRAG | Sense::FOCUS | Sense::TAKE_FOCUS
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        let size = style.body_size * self.zoom;
        let width = cx.room.unwrap_or(DEFAULT_WIDTH * self.zoom);
        let marks = markers_of(self.notes);
        let height: f32 = self
            .notes
            .paragraphs
            .iter()
            .zip(&marks)
            .map(|(paragraph, marker)| {
                let laid = lay_out(style, paragraph, marker.as_deref(), size, width, &|text| cx.layout_doc(text));
                laid.text.size().y.max(size)
            })
            .sum();
        let lines = match self.form {
            NotesEditorForm::Document => DOCUMENT_MIN_LINES,
            NotesEditorForm::Pane => PANE_MIN_LINES,
        };
        Vec2::new(width, height.max(style.line_height * self.zoom * lines))
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        cx.editor(EDITOR, rect, EditorPurpose::Text);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let inputs: Vec<EditorInput> = cx.editor_input().collect();
        let press = *cx.press();
        // `context_click` reports once, in the pass that receives the press.
        let context = context_click(&press);
        let context_key = cx.is_focused() && cx.intents().take(Intent::ContextMenu);
        let pointed = match press.phase {
            PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                Some((self.char_at(cx, start.origin), Some((start.clicks, press.mods.shift))))
            }
            PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => Some((self.char_at(cx, pos), None)),
            _ => None,
        };
        if inputs.is_empty() && pointed.is_none() && context.is_none() && !context_key {
            return;
        }
        let clip = if inputs.iter().any(|input| matches!(input, EditorInput::Edit(EditCommand::Paste))) {
            match cx.clipboard().paste() {
                Pending::Ready(content) => content.text.as_ref().map(|text| text.to_string()),
                _ => None,
            }
        } else {
            None
        };
        let now = cx.now();
        let mut cursor = *cx.memory::<Cursor>();
        let mut plain = self.notes.plain();
        if let Some((at, press)) = pointed {
            cursor.point(&plain, at, press);
        }
        let mut copied = None;
        let mut text_changed = false;
        for input in inputs {
            if matches!(input, EditorInput::Edit(EditCommand::Copy | EditCommand::Cut)) {
                let range = cursor.caret.min(cursor.anchor)..cursor.caret.max(cursor.anchor);
                copied = Some(plain.chars().skip(range.start).take(range.len()).collect::<String>()).filter(|text| !text.is_empty());
            }
            text_changed |= self.apply(&mut plain, &mut cursor, input, clip.as_deref());
        }
        if text_changed {
            *self.notes = self.notes.typed(&plain).unwrap_or_else(|| NotesText::from_plain(&plain));
            self.changed = true;
        }
        if let Some(at) = context {
            let char = self.char_at(cx, at);
            if !(cursor.caret.min(cursor.anchor)..cursor.caret.max(cursor.anchor)).contains(&char) {
                cursor.point(&plain, char, Some((1, false)));
            }
            self.context = Some(self.context_at(at, char));
        } else if context_key {
            let char = cursor.caret.min(plain.chars().count());
            self.context = Some(self.context_at(self.position_of_char(cx, char), char));
        }
        cursor.blink_start = now;
        *cx.memory::<Cursor>() = cursor;
        if let Some(text) = copied {
            cx.clipboard().put(&[ClipItem::Text(text.into())]);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let painter = ui.content_painter(cx);
        let draw = ui.draw();
        let style = &cx.style;
        let area = cx.content_rect;
        let size = style.body_size * self.zoom;
        let ink_color = style.ink.egui();
        let cursor = cx.recall::<Cursor>();
        let plain = self.notes.plain();
        let chars = plain.chars().count();
        let caret = cursor.caret.min(chars);
        let selected = cursor.caret.min(cursor.anchor).min(chars)..cursor.caret.max(cursor.anchor).min(chars);
        let marks = markers_of(self.notes);

        let mut y = area.top();
        let mut at = 0usize;
        let mut editor_lines: Vec<(String, Rect, f32)> = Vec::new();
        let mut caret_rect = Rect::from_min_size(area.min, Vec2::new(0.0, size));
        for (paragraph, marker) in self.notes.paragraphs.iter().zip(&marks) {
            let laid = lay_out(style, paragraph, marker.as_deref(), size, area.width(), &|text| painter.layout(text));
            let layout = laid.text;
            let origin = area.left() + laid.margin;
            let length: usize = paragraph.runs.iter().map(|run| run.text.chars().count()).sum();
            let range = at..at + length;
            let top_left = Pos2::new(origin, y);
            // Selection bands under the text, one per row the selection touches.
            if !selected.is_empty() && selected.start <= range.end && selected.end >= range.start {
                let (from, to) = (selected.start.max(range.start) - range.start, selected.end.min(range.end) - range.start);
                for band in selection_bands(&layout.galley, from, to) {
                    let band = band.translate(top_left.to_vec2());
                    draw.fill(
                        &PaintShape::Polygon(vec![band.left_top(), band.right_top(), band.right_bottom(), band.left_bottom()]),
                        style.selection,
                    );
                }
            }
            // The notes' runs are document text, so they paint as data.
            painter.data_shapes([Shape::galley(top_left, layout.galley.clone(), ink_color)]);
            if !self.flags.is_empty() {
                let clipped = painter.painter.with_clip_rect(painter.painter.clip_rect().intersect(area));
                let default_mark = cx.env.get::<FlagMark>();
                let width = painter.stroke_width(StrokeWidth::Thin);
                for flag in self.flags {
                    if self.flag_policy == NotesFlagPolicy::OutsideCaret && cx.is_focused() && flag.range.start <= caret && caret <= flag.range.end {
                        continue;
                    }
                    let from = flag.range.start.max(range.start);
                    let to = flag.range.end.min(range.end);
                    if from < to {
                        let mark = flag.mark.unwrap_or(default_mark);
                        let ink = painter.style_cx().tone(flag.tone).egui();
                        let flag = (from - range.start..to - range.start, ink);
                        paint_galley_flags(&clipped, top_left, 0.0, &layout.galley, &[flag], mark, width);
                    }
                }
            }
            if let Some((x, marker)) = laid.marker {
                painter.data_shapes([Shape::galley(Pos2::new(area.left() + x, y), marker.galley, ink_color)]);
            }
            if (range.start..=range.end).contains(&caret) {
                let cursor_pos = layout.galley.pos_from_cursor(egui::text::CCursor::new(caret - range.start));
                caret_rect = Rect::from_min_max(top_left + cursor_pos.min.to_vec2(), top_left + cursor_pos.max.to_vec2());
            }
            let height = layout.size().y;
            editor_lines.push((
                paragraph.runs.iter().map(|run| run.text.as_str()).collect(),
                Rect::from_min_size(top_left, Vec2::new(layout.size().x, height)),
                top_left.y + layout.first_baseline,
            ));
            y += height.max(size);
            at = range.end + 1;
        }
        if self.notes.paragraphs.iter().all(|p| p.runs.iter().all(|r| r.text.is_empty())) && (cx.resolved.read_only || !cx.is_focused()) {
            let words = cx.words::<NotesLabels>();
            let empty = if cx.resolved.read_only { &words.empty } else { &words.placeholder };
            draw.text(area, &TextRun::new(empty.as_str()).role(TypeRole::Body).color(style.muted));
        }

        if cx.is_focused() && selected.is_empty() && cx.blink(cursor.blink_start) {
            draw.stroke(&PaintShape::Path(vec![caret_rect.center_top(), caret_rect.center_bottom()]), StrokeWidth::Thin, style.ink);
        }
        let runs: Vec<[EditorRun<'_>; 1]> = editor_lines.iter().map(|(text, _, _)| [EditorRun::new(0..text.len(), false, &[], &[])]).collect();
        let lines: Vec<EditorLine<'_>> =
            editor_lines.iter().zip(&runs).map(|((text, rect, baseline), runs)| EditorLine::new(text, *rect, *baseline, runs)).collect();
        let position = |c: usize| {
            let (line, column) = locate(&plain, c.min(chars));
            let text = editor_lines.get(line).map_or("", |l| l.0.as_str());
            TextPos::new(line, text.char_indices().nth(column).map_or(text.len(), |(b, _)| b))
        };
        let mut state = EditorState::new(caret_rect, &lines, position(cursor.caret));
        state.selection = (!selected.is_empty()).then(|| (position(cursor.anchor), position(cursor.caret)));
        cx.editor_state(state);
    }

    fn finish(self, cx: Cx<'_, Self>) -> NotesEditorOutput {
        NotesEditorOutput { response: cx.response.clone(), changed: self.changed, context: self.context }
    }
}

/// A paragraph laid out for the editor: its text from `margin`, the first line's text past the marker, and the marker
/// with its offset, both from the text area's start edge.
struct Laid {
    margin: f32,
    text: TextLayout,
    marker: Option<(f32, TextLayout)>,
}

/// Lays `paragraph` out `width` wide with `layout`, the one rule `measure`, `char_at` and `paint` share: wrapped lines
/// start at the margin, the marker sits at the first line's start, and the first line's text starts at the margin or,
/// when the marker and a space are wider than the hanging indent, after them.
fn lay_out(
    style: &NotesEditorStyle,
    paragraph: &NotesParagraph,
    marker: Option<&str>,
    size: f32,
    width: f32,
    layout: &dyn Fn(&DocText<'_>) -> TextLayout,
) -> Laid {
    let (font, ink, scale) = (FontRef::proportional(), DataColor::new(style.ink.egui()), size / DOCUMENT_SIZE);
    let (first, margin) = line_starts(paragraph.level, paragraph.margin, paragraph.indent);
    let (first, margin) = (indent(style, first, scale), indent(style, margin, scale));
    // The marker is laid out with the space after it, so its width is where the text may start.
    let marker = marker.map(|marker| layout(&DocText::new(&[DocRun::new(format!("{marker} "), font.clone(), size, ink)])));
    let start = margin.max(first + marker.as_ref().map_or(0.0, |marker| marker.size().x));
    let mut runs = paragraph_runs(paragraph, &font, size, ink);
    if let Some(run) = runs.first_mut() {
        run.indent = start - margin;
    }
    let mut text = DocText::new(&runs);
    text.wrap = Some((width - margin).max(0.0));
    Laid { margin, text: layout(&text), marker: marker.map(|marker| (first, marker)) }
}

/// The indent of `points` document points at `scale`, within the largest indent.
fn indent(style: &NotesEditorStyle, points: f64, scale: f32) -> f32 {
    if points.is_finite() { within(points as f32, 0.0, style.max_indent.max(0.0)) * scale } else { 0.0 }
}

/// The runs of `paragraph` at `size`: one document run per styled run, or one empty run for an empty paragraph so
/// it keeps a line.
fn paragraph_runs<'a>(paragraph: &'a NotesParagraph, font: &FontRef, size: f32, ink: DataColor) -> Vec<DocRun<'a>> {
    let runs: Vec<DocRun<'a>> = paragraph
        .runs
        .iter()
        .filter(|run| !run.text.is_empty())
        .map(|run| {
            let mut doc = DocRun::new(&run.text, font.clone(), size, run.color.map_or(ink, DataColor::new));
            if run.italic {
                doc = doc.italic();
            }
            if run.bold {
                doc = doc.bold();
            }
            if run.underline {
                doc = doc.underline();
            }
            if run.strikethrough {
                doc = doc.strikethrough();
            }
            doc
        })
        .collect();
    if runs.is_empty() { vec![DocRun::new("", font.clone(), size, ink)] } else { runs }
}

/// The selection of the chars `from..to` of a laid-out paragraph as one band per galley row it touches, in the
/// galley's coordinates.
fn selection_bands(galley: &egui::Galley, from: usize, to: usize) -> Vec<Rect> {
    let mut bands = Vec::new();
    let mut start = 0usize;
    for placed in &galley.rows {
        let row = &placed.row;
        let length = row.char_count_excluding_newline().0;
        let (a, b) = (from.max(start), to.min(start + length));
        if a < b {
            let (x0, x1) = (placed.pos.x + row.x_offset(CharIndex(a - start)), placed.pos.x + row.x_offset(CharIndex(b - start)));
            let rect = placed.rect();
            bands.push(Rect::from_x_y_ranges(x0.min(x1)..=x0.max(x1), rect.y_range()));
        }
        start += placed.char_count_including_newline().0;
    }
    bands
}

/// The part key of the editor part.
const EDITOR: craft_behavior::PartKey = craft_behavior::PartKey::new("editor");
