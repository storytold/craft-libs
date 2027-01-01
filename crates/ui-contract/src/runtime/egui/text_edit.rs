//! Building `TextEdit` and its state: the one caller of egui's text editing.

use crate::fonts::FontRef;
use crate::primitives::{COLORED_TEXT_LIMIT, ColorRange, ColorRanges, RangeInk};
use crate::runtime::env::Env;
use crate::runtime::text_budget::{first_line as cut_first_line, utf16_insert};
use crate::style::UiTokens;
use craft_behavior::CursorPriority;
use craft_theme::TypeRole;
use egui::FontFamily;
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::text_edit::TextEditState;
use egui::text_selection::TextCursorState;
use egui::{Color32, Context, EventFilter, FontId, Id, Rect, Ui};
use std::ops::Range;

/// One text editing widget.
pub(crate) struct Edit<'a> {
    pub id: Id,
    /// The component that shows the widget: the widget's state outlives it for a while (`text_fields`).
    pub owner: Id,
    pub rect: Rect,
    /// The buffer; `None` shows `text` read-only.
    pub text: &'a mut String,
    pub read_only: bool,
    /// Whether the widget senses focus and input; a disabled one declares neither to AccessKit.
    pub enabled: bool,
    /// The widget takes key focus, which a disabled one does while its reason shows on focus.
    pub focusable: bool,
    /// The widget takes the pointer: presses, drags and clicks. A part whose component scrubs by drag leaves the pointer
    /// to the component until the field is in edit; the part stays a focus stop.
    pub pointer: bool,
    pub multiline: bool,
    pub password: bool,
    pub hint: Option<&'a str>,
    pub muted_hint: bool,
    pub mono: bool,
    pub tabular: bool,
    /// Underline an inline scrub field while hovered or scrubbing, outside edit.
    pub inline_underline: bool,
    pub role: TypeRole,
    /// The text size in points in place of the role's (`TextOptions::size`).
    pub size: Option<f32>,
    /// How heavy the text is set (`TextOptions::weight`).
    pub weight: Option<crate::style::TextWeight>,
    /// A factor on the size (`TextOptions::scale`).
    pub scale: f32,
    /// The family the text is set in, in place of the face `role` and `mono` give (`TextOptions::font`).
    pub font: Option<&'a FontRef>,
    /// The height of a line as a multiple of the font's row height (`TextOptions::line_spacing`).
    pub line_spacing: Option<f32>,
    /// A multi-line text starts at the top of the rect (`TextOptions::top`).
    pub top: bool,
    pub ink: Color32,
    pub filter: EventFilter,
    pub char_limit: Option<usize>,
    pub max_utf16_units: Option<usize>,
    /// Typed text of several lines enters only its first line (`LineBreaks::FirstLine`).
    pub first_line: bool,
    /// The bytes of `text` that are IME preedit, underlined.
    pub preedit: Option<Range<usize>>,
    pub rtl: bool,
    /// The text sits in the middle of the rect.
    pub centred: bool,
    /// The text sits at the end edge of the rect (unless `centred`).
    pub end_aligned: bool,
    /// Whether the caret is drawn in this pass.
    pub caret_visible: bool,
    /// The width of the preedit underline.
    pub underline: f32,
    /// The text laid out already, as a run is painted: the widget shows this galley, which never scrolls, so the text
    /// is not clipped to `rect`.
    pub galley: Option<std::sync::Arc<egui::Galley>>,
    /// The screen y of the baseline a single line without a laid-out galley sits on: its control's line's, which a
    /// text in another face (mono digits) shares. `None` centres the line's row on the rect's centre line.
    pub baseline: Option<f32>,
    /// How far a multi-line text taller than `rect` is scrolled up inside it, in points; the text part owns the offset
    /// (`text_adapter`), and a single line or a laid-out galley ignores it.
    pub scroll: f32,
    /// The modifiers of the Enter chord that breaks the line of a multi-line text. egui inserts the line break itself
    /// before the adapter sees the Enter, so the adapter passes the chord its submit key leaves free: Shift under a plain
    /// Enter submit, none under Cmd or Ctrl+Enter.
    pub line_break: egui::Modifiers,
    /// The app's colour ranges of the text (`TextOptions::color_ranges`).
    pub colors: Option<&'a ColorRanges>,
    /// How a single line that does not fit is cut (`TextOptions::elide`), for a line no one is editing; `None` lays
    /// the whole line out and lets the widget scroll it.
    pub cut: Option<LineCut<'a>>,
    /// The part has no focus, draft, composition, selection change or press this pass, and AccessKit builds no nodes:
    /// a single line the widget last ran over under the same conditions is drawn where that run put it, without
    /// running the widget ([`show_idle`]).
    pub idle: bool,
}

/// Cuts a single line to its room: given the line's job, the room's width, whether the paragraph runs right to left and
/// the widget's layouter, it gives the laid-out line and whether it was cut. The caller supplies the cut of its wrap
/// (`text::cut_line_job`).
pub(crate) type LineCut<'a> =
    &'a dyn Fn(&LayoutJob, f32, bool, &dyn Fn(LayoutJob) -> std::sync::Arc<egui::Galley>) -> (std::sync::Arc<egui::Galley>, bool);

/// The type a text is set in: its font, and the height of its lines.
struct Typeset {
    font: FontId,
    /// The placeholder's family: the interface face, a strong text's semibold one, or the caller's own.
    hint_family: FontFamily,
    /// The optical size of the role's face, where it has one.
    optical_size: Option<f32>,
    /// The height of a line in a family or at a line spacing of the caller's own; `None` is the font's row height.
    line_height: Option<f32>,
    /// The font egui sizes an empty row and its caret by: `font`, or where `line_height` is set the size of it whose row
    /// is as tall as a line.
    row_font: FontId,
}

impl Typeset {
    fn of(ctx: &Context, tokens: &UiTokens, edit: &Edit<'_>) -> Typeset {
        // The same font and optical size as a label of the same role: one text path.
        let facts = crate::fonts::stack_facts(ctx);
        let mut font = tokens.font_weighted(facts, edit.role, edit.mono, edit.weight);
        // A size of the caller's own keeps the role's face, and the optical size follows it. A look's factor on the
        // size leaves the optical size alone, as it does in a label.
        let mut optical_size = tokens.optical_size(facts, edit.role, edit.mono).map(|role_size| edit.size.unwrap_or(role_size));
        // egui lays the placeholder out itself, so the size is made drawable here and not only where the value is laid out.
        let scale = crate::style::usable_factor(edit.scale);
        font.size = super::text_layout::drawable_size(edit.size.unwrap_or(font.size) * scale);
        let own = edit.font.filter(|own| super::fonts::has_family(ctx, own));
        if let Some(own) = own {
            // The optical size is the role face's; another family draws at its default, as in a measured run.
            font.family = crate::fonts::earlier::family_in(ctx, facts, own.family());
            optical_size = None;
        }
        let spacing = edit.line_spacing.and_then(super::text_layout::usable_spacing);
        let own_line = || {
            let sized = if edit.mono { tokens.typography.mono } else { tokens.typography.get(edit.role) };
            let role_line = sized.line_height * (edit.size.map_or(1.0, |size| size / sized.size) * scale);
            ctx.fonts_mut(|fonts| super::text_layout::spaced_line(fonts, &font, role_line, spacing).map(|line| (line, fonts.row_height(&font))))
        };
        let spaced = if own.is_some() || spacing.is_some() { own_line() } else { None };
        let row_font = match spaced {
            Some((line, row)) => FontId::new(font.size * (line - ROW_SLACK).max(0.0) / row, font.family.clone()),
            None => font.clone(),
        };
        let hint_family = if own.is_some() || (!edit.mono && edit.weight == Some(crate::style::TextWeight::Semibold)) {
            font.family.clone()
        } else {
            FontFamily::Proportional
        };
        Typeset { font, hint_family, optical_size, line_height: spaced.map(|(line, _)| line), row_font }
    }

    /// The format of the text in `ink`.
    fn format(&self, ink: Color32, tabular: bool) -> TextFormat {
        let mut format = TextFormat::simple(self.font.clone(), ink);
        if tabular {
            format.font_features = crate::style::text_measure::tabular_features();
        }
        if let Some(size) = self.optical_size {
            format.coords.push(*b"opsz", size);
        }
        format.line_height = self.line_height;
        format
    }

    /// The placeholder `hint`: in the interface face at the text's size, or in the caller's own family, with the text's
    /// line height, so it sits where the typed text will.
    fn hint(&self, hint: &str) -> egui::RichText {
        let font = FontId::new(self.font.size, self.hint_family.clone());
        egui::RichText::new(hint).font(font).line_height(self.line_height)
    }
}

/// How much shorter than a spaced line, in points, the row of [`Typeset::row_font`] is: egui rounds a font's row height
/// at each size, and a row taller than the line would make a one-line text taller than its measured height, so its part
/// would scroll.
const ROW_SLACK: f32 = 0.25;

/// What the widget did in one pass.
pub(crate) struct Shown {
    pub edits: Vec<(usize, usize, usize)>,
    /// Input changed the text; never set for a read-only text.
    pub changed: bool,
    pub focused: bool,
    pub lost_focus: bool,
    /// Enter was pressed while the widget held focus.
    pub entered: bool,
    /// A primary click on the widget ended this pass.
    pub clicked: bool,
    pub caret: Option<Rect>,
    pub galley: std::sync::Arc<egui::Galley>,
    /// Where the galley sits on screen.
    pub galley_pos: egui::Pos2,
    /// The galley is the line cut to its room ([`Edit::cut`]), not the whole text.
    pub elided: bool,
    /// The height the widget's text takes, margins included: more than the rect's when a multi-line text scrolls.
    pub content: f32,
}

/// Runs the widget at `edit.rect`, under `env`, the env of the `Ui` the caller shows the field in.
pub(crate) fn show(ui: &mut Ui, env: &crate::runtime::env::Env, edit: Edit<'_>) -> Shown {
    let typeset = Typeset::of(ui.ctx(), &env.tokens, &edit);
    let Edit {
        id,
        owner,
        rect,
        text,
        read_only,
        enabled,
        focusable,
        pointer,
        multiline,
        password,
        hint,
        muted_hint,
        mono: _,
        tabular,
        inline_underline,
        role: _,
        size: _,
        weight: _,
        scale: _,
        font: _,
        line_spacing: _,
        top,
        ink,
        filter,
        char_limit,
        max_utf16_units,
        first_line,
        preedit,
        rtl,
        centred,
        end_aligned,
        caret_visible,
        underline,
        galley,
        baseline,
        scroll,
        line_break,
        colors,
        cut,
        idle,
    } = edit;
    super::text_fields::note(ui.ctx(), owner, id);
    let cut = cut.filter(|_| !multiline && galley.is_none());
    let tokens = &env.tokens;
    // Behind selected text and the selected text itself: the selected-text roles every text surface reads.
    let selection = (tokens.color.state.text_selection, tokens.color.state.text_selection_ink);
    let had_focus = ui.memory(|memory| memory.has_focus(id));
    // Tab, Shift+Tab or F6 moved the focus in this pass, to this widget's `holder` or away from every stop.
    let keyed_to = (!had_focus && crate::runtime::focus::move_this_pass(ui.ctx()) == crate::runtime::focus::FocusMove::Keys)
        .then(|| super::focus::holder(ui.ctx()));
    let command_enter = crate::runtime::keys::enter_is_commands(ui.ctx());
    let entered = had_focus && !command_enter && ui.input(|input| input.key_pressed(egui::Key::Enter));
    // A masked text shows dots and a disabled one the disabled colour: neither is coloured.
    let colors = colors.filter(|_| !password && enabled);
    let inks = colors.map(|_| RANGE_INKS.map(|range_ink| (range_ink, ink_of(env, range_ink))));
    let ink_of_range = |range_ink: RangeInk| inks.iter().flatten().find(|(of, _)| *of == range_ink).map_or(ink, |(_, color)| *color);
    // The room the widget last laid the line out in, which an idle pass cuts the line to again, and whether the last
    // layout cut it.
    let room = std::cell::Cell::new(f32::INFINITY);
    let elided = std::cell::Cell::new(false);
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
        if let Some(galley) = &galley {
            return galley.clone();
        }
        // egui masks only in its own layouter: a custom one lays out what it is given, so the dots are made here. The
        // preedit range counts bytes of the real text, so a masked field shows no preedit underline.
        let masked;
        let text = if password {
            masked = "\u{2022}".repeat(text.as_str().chars().count());
            masked.as_str()
        } else {
            text.as_str()
        };
        let mut job = LayoutJob::default();
        job.wrap.max_width = if multiline { wrap_width } else { f32::INFINITY };
        let plain = typeset.format(ink, tabular);
        let preedit = preedit
            .clone()
            .filter(|_| !password)
            .filter(|range| range.end <= text.len() && text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        if let Some(colors) = colors.filter(|_| !text.is_empty() && text.len() <= COLORED_TEXT_LIMIT) {
            for (run, color) in color_runs(text, &colors(text), ink, &ink_of_range) {
                append_run(&mut job, text, run, &TextFormat { color, ..plain.clone() }, preedit.as_ref(), underline);
            }
        } else {
            match preedit {
                Some(range) => {
                    job.append(&text[..range.start], 0.0, plain.clone());
                    job.append(&text[range.clone()], 0.0, TextFormat { underline: egui::Stroke::new(underline, ink), ..plain.clone() });
                    job.append(&text[range.end..], 0.0, plain);
                }
                None => job.append(text, 0.0, plain),
            }
        }
        let lay = |job: LayoutJob| {
            #[cfg(feature = "testing")]
            crate::runtime::measure::count_text_layout(ui.ctx());
            ui.fonts_mut(|fonts| crate::runtime::egui::text_layout::layout_with(fonts, job))
        };
        let Some(cut_line) = cut else {
            return lay(job);
        };
        // The widget hands a single line the width inside its margins; a line drawn without the widget (`show_idle`)
        // gets the width its last run had.
        let width = if wrap_width.is_finite() { wrap_width } else { rect.width() };
        room.set(width);
        let (galley, cut) = cut_line(&job, width, rtl, &lay);
        elided.set(cut);
        // The adapter notes the full text of the cut line it is given back (`painted::note_elided`).
        if cut { super::painted::own_run(&galley) } else { galley }
    };
    let hint_text = hint.map(|hint| typeset.hint(hint));
    // A single-line edit runs in a rect one text row tall, or the part's height when that is taller, placed so the
    // text's baseline is `baseline`, else centred on the part's centre line. egui centres the row in the rect, whatever
    // row it allocates from the rect's top.
    let rect = if multiline || galley.is_some() {
        rect
    } else {
        let probe = {
            let mut job = LayoutJob::default();
            job.append("x", 0.0, typeset.format(ink, tabular));
            super::text_layout::layout(ui.ctx(), job)
        };
        let row = probe.size().y;
        let first_baseline = probe.rows.first().and_then(|placed| placed.row.glyphs.first().map(|glyph| placed.pos.y + glyph.pos.y));
        // The row sits on the control's baseline, which every text of the line shares.
        let centre = match baseline.zip(first_baseline) {
            Some((baseline, first)) => baseline - first + row / 2.0,
            None => rect.center().y,
        };
        Rect::from_center_size(egui::pos2(rect.center().x, centre), egui::vec2(rect.width(), rect.height().max(row)))
    };
    // The component's root took its place in the flow already: the editor runs in a child that takes none, so the
    // parent's cursor stays past the root, not past the text part inside it.
    // A scrolled multi-line text runs moved up by its offset and shows only inside `rect` (the clip below), so the
    // widget's own hit test, caret and selection follow the text where it is drawn.
    let placed = if multiline && galley.is_none() && scroll > 0.0 { rect.translate(egui::vec2(0.0, -scroll)) } else { rect };
    // A single line the widget lays out itself, with no hint showing, in a `Ui` the widget does not disable: the place
    // of an idle run of it is kept, and an idle pass under the same conditions draws the text there.
    let settles = !multiline && galley.is_none() && !had_focus && settles_idle(text, hint, enabled || focusable);
    let align = text_align(galley.is_some(), Placing { centred, end_aligned, rtl, top: multiline && top });
    let run = IdleRun { id, rect, align, interactive: focusable && pointer, focusable, pointer, ink };
    if idle
        && settles
        && let Some(shown) = show_idle(ui, &run, |ui, width| layouter(ui, &*text, width))
    {
        return Shown { elided: elided.get(), ..shown };
    }
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_text_edit_run(ui.ctx());
    // Composing text is no step of the field's history until it is committed, however long it rests; the widget records
    // every text it is shown.
    let history = preedit.is_some().then(|| read_state(ui.ctx(), id, TextEditState::undoer).unwrap_or_default());
    let mut edits = Vec::new();
    let mut refused = None;
    let selected = self::selection(ui.ctx(), id);
    let output = {
        let ui = &mut super::alloc::child(ui, egui::UiBuilder::new().max_rect(placed));
        super::style::set_text_edit_unfloored(ui);
        // The text shows only inside the text part, however wide the line is.
        if galley.is_none() {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        }
        if !enabled && !focusable {
            super::style::disable_without_fade(ui);
        }
        // The placeholder is the faint text colour, or the muted one on a fill the faint one does not read on, and the
        // disabled one when the field is off.
        let text_colors = &tokens.color.text;
        let hint_color = match (enabled, muted_hint) {
            (false, _) => text_colors.disabled,
            (true, true) => text_colors.muted,
            (true, false) => text_colors.faint,
        };
        super::style::set_hint_color(ui, crate::style::rgba_color(hint_color));
        super::style::set_text_cursor(ui, caret_visible);
        super::style::set_text_selection(ui, crate::style::rgba_color(selection.0), crate::style::rgba_color(selection.1));
        let mut read = text.as_str();
        macro_rules! build {
            ($buffer:expr) => {{
                let mut edit = if multiline { egui::TextEdit::multiline($buffer) } else { egui::TextEdit::singleline($buffer) };
                edit = edit
                    .id(id)
                    // egui sizes the text row by this font: the text's own, not egui's default.
                    .font(typeset.row_font.clone())
                    .interactive(focusable && pointer)
                    .frame(egui::Frame::NONE)
                    .desired_width(rect.width())
                    .min_size(rect.size())
                    // The part's rect sets the height; egui's default of four rows would grow past it.
                    .desired_rows(1)
                    .password(password)
                    .event_filter(filter)
                    .return_key((multiline && !command_enter).then_some(egui::KeyboardShortcut::new(line_break, egui::Key::Enter)))
                    .layouter(&mut layouter)
                    .align(align);
                if let Some(hint) = hint_text.clone() {
                    edit = edit.hint_text(hint);
                }
                if let Some(limit) = char_limit {
                    edit = edit.char_limit(limit);
                }
                edit.show(ui)
            }};
        }
        let shown = if read_only {
            build!(&mut read)
        } else {
            cut_middle_click_pastes(ui, placed, first_line);
            let mut tracked = TrackedText { text, edits: &mut edits, max_utf16_units, first_line, removed: String::new(), refused: &mut refused };
            build!(&mut tracked)
        };
        // egui gives a widget of a disabled `Ui` no focus stop and drops its focus, and so does one that is not
        // interactive; a disabled part whose reason shows on focus, and a part that leaves the pointer to its
        // component, keep both (as `response::widget` does for a root).
        if focusable && (!ui.is_enabled() || !pointer) {
            let layer = ui.layer_id();
            ui.ctx().memory_mut(|memory| {
                memory.interested_in_focus(id, layer);
                if had_focus {
                    super::focus::keep_focus(memory, id);
                }
            });
        }
        shown
    };
    reselect_refused(ui.ctx(), id, refused, selected);
    if let Some(history) = history
        && let Some(mut state) = TextEditState::load(ui.ctx(), id)
    {
        state.set_undoer(history);
        state.store(ui.ctx(), id);
    }
    // A press on a cut line placed the caret by the line the user saw.
    if elided.get() && (output.response.is_pointer_button_down_on() || output.response.clicked()) {
        let full = if password { "\u{2022}".repeat(text.chars().count()) } else { text.clone() };
        uncut_selection(ui.ctx(), id, &output.galley.job.text, &full);
    }
    if inline_underline && !output.galley.rows.is_empty() {
        let bounds = output.galley.rect.translate(output.galley_pos.to_vec2());
        let baseline = output.galley.rows.first().and_then(|row| row.row.glyphs.first().map(|glyph| output.galley_pos.y + row.pos.y + glyph.pos.y));
        let y = baseline.zip(crate::fonts::descent(ui.ctx(), &typeset.font)).map_or(bounds.bottom(), |(baseline, descent)| baseline + descent);
        ui.painter().line_segment([egui::pos2(bounds.left(), y), egui::pos2(bounds.right(), y)], egui::Stroke::new(tokens.stroke.thin, ink));
    }
    // egui's own text cursor lives in this pass's output only, which a settled view's replay does not repeat: ask for it
    // through the cursor service too, whose requests a replay makes again, so a replayed field keeps its I-beam. The
    // service's winner replaces egui's, so a painted I-beam (`WindowsTextCursor`) hides the system one.
    if focusable && pointer && output.response.hovered() {
        crate::runtime::cursor::request(ui.ctx(), crate::runtime::cursor::text_field_cursor(env), CursorPriority::Hover);
    }
    // A multi-line text taller than its part scrolls inside it: the part is the view, and the text, which the clip
    // above cuts to the view, the content (S-L186: the text adapter owns the offset).
    if multiline && galley.is_none() && output.response.rect.height() > rect.height() {
        let text_rect = egui::Rect::from_min_size(output.galley_pos, output.galley.rect.size());
        let content = placed.union(output.response.rect).union(text_rect);
        super::widgets::note_scroll_region(ui.ctx(), rect.intersect(ui.clip_rect()), content);
    }
    // egui's text edit takes the focus again on the release of its click. A key that moved the focus in the pass of that
    // release came after the press, so the focus stays where the key put it.
    if let Some(to) = keyed_to
        && output.response.clicked()
        && !ui.input(|input| input.pointer.any_pressed())
    {
        match to {
            Some((holder, keys)) => super::focus::focus_with_filter(ui.ctx(), holder, keys),
            None => super::focus::surrender(ui.ctx(), id),
        }
    }
    // The widget's key focus, whether or not the window has the system's: switching to another app is no focus move,
    // so the typing run, caret and selection carry on (egui's `Response::has_focus` is false while the window is in
    // the background).
    let focused = ui.memory(|memory| memory.has_focus(id));
    if settles && !focused {
        keep_idle_place(ui, &run, &output, room.get());
    }
    let caret = output.cursor_range.map(|range| {
        let at = output.galley.pos_from_cursor(range.primary);
        at.translate(output.galley_pos.to_vec2())
    });
    Shown {
        edits,
        // egui reports a change for keys it handled over a read-only buffer too, though the text stays as it was.
        changed: !read_only && output.response.changed(),
        focused,
        lost_focus: output.response.lost_focus() || (had_focus && !focused),
        entered,
        clicked: output.response.clicked(),
        caret,
        content: output.response.rect.height(),
        galley: output.galley,
        galley_pos: output.galley_pos,
        elided: elided.get(),
    }
}

/// With `first_line`, cuts the text of the middle clicks that land on what `ui`'s clip shows of `rect`, a rect in the space
/// of `ui`'s layer, to its first line. A middle click pastes the primary selection straight into egui's widget, which
/// joins the lines with spaces before the buffer sees them, so the cut is made on the event. The events are shared: a
/// click that lands on a layer above this one belongs to a field there, which keeps its lines.
fn cut_middle_click_pastes(ui: &Ui, rect: Rect, first_line: bool) {
    if !first_line {
        return;
    }
    let (ctx, layer) = (ui.ctx(), ui.layer_id());
    // The event's position is on screen, which a transformed layer maps to other points than its own.
    let (map, shown) = (super::areas::layer_map(ctx, layer), rect.intersect(ui.clip_rect()));
    let over = |pos: egui::Pos2| shown.contains(map.map_or(pos, |map| map.to_layer(pos)));
    let clicks: Vec<(usize, egui::Pos2)> = ui.input(|input| {
        let events = input.events.iter().enumerate();
        events
            .filter_map(|(at, event)| match event {
                egui::Event::MiddleClickPaste { pos, .. } if over(*pos) => Some((at, *pos)),
                _ => None,
            })
            .collect()
    });
    // egui's context is locked while the events are changed, so the layers are read before.
    let mine: Vec<usize> =
        clicks.into_iter().filter(|&(_, pos)| super::areas::layer_at(ctx, pos).is_none_or(|top| top == layer)).map(|(at, _)| at).collect();
    if mine.is_empty() {
        return;
    }
    ui.input_mut(|input| {
        for at in mine {
            if let Some(egui::Event::MiddleClickPaste { text, .. }) = input.events.get_mut(at) {
                *text = cut_first_line(text).into_owned();
            }
        }
    });
}

/// Selects the characters `refused`, `(start, end)`, that text was entered over in the widget `id` when none of it fit:
/// egui put the caret after them. `before` is the selection the pass began with, whose direction they keep.
fn reselect_refused(ctx: &Context, id: Id, refused: Option<(usize, usize)>, before: Option<(usize, usize)>) {
    let Some((start, end)) = refused.filter(|&(_, end)| selection(ctx, id) == Some((end, end))) else { return };
    let (caret, anchor) = before.filter(|&(caret, anchor)| (caret.min(anchor), caret.max(anchor)) == (start, end)).unwrap_or((end, start));
    select(ctx, id, anchor, caret);
}

/// Moves the selection of the widget `id`, counted in the characters of the cut line `shown`, to the same characters of
/// the whole text `full`.
fn uncut_selection(ctx: &Context, id: Id, shown: &str, full: &str) {
    let Some((caret, anchor)) = selection(ctx, id) else { return };
    let (shown_len, full_len) = (shown.chars().count(), full.chars().count());
    // A cut line is a start of the text, the ellipsis, then an end of the text: a character before the ellipsis counts
    // from the start, one after it from the end. A clipped line is the whole text.
    let prefix = shown.chars().zip(full.chars()).take_while(|(a, b)| a == b).count();
    let uncut = |at: usize| if at <= prefix { at } else { full_len.saturating_sub(shown_len.saturating_sub(at)).max(prefix) };
    select(ctx, id, uncut(anchor), uncut(caret));
}

/// Where the widget's last run without focus put a single line, and the conditions that run had: the rect, how the
/// widget sensed the pointer, the text's alignment, the scale, the layout and spacing of the `Ui` it ran in, and the
/// text's extent. egui places an unfocused line without a frame from these alone: the widget's theme sets only its
/// frame, which the widget does not use, and its height floor, from the spacing.
#[derive(Clone)]
struct IdlePlace {
    rect: Rect,
    align: egui::Align2,
    interactive: bool,
    pixels_per_point: f32,
    layout: egui::Layout,
    spacing: egui::style::Spacing,
    galley_rect: Rect,
    mesh_bounds: Rect,
    galley_pos: egui::Pos2,
    /// The clip the widget painted the text under, before its one-point margin.
    clip: Rect,
    /// The widget's hit rect.
    response: Rect,
    /// The width the widget laid the line out in, which a cut line ([`Edit::cut`]) is cut to.
    room: f32,
}

/// The key of a widget's [`IdlePlace`] in its temp data.
fn idle_key(id: Id) -> Id {
    id.with("craft_text_idle")
}

/// The key of a multi-line widget's scroll in its temp data, `(offset, most)`: the offset, and the most it can scroll
/// as its last pass found it. The text part owns both.
pub(crate) fn scroll_key(id: Id) -> Id {
    id.with("craft_text_scroll")
}

/// Drops where the widget's last idle run put its line: the next pass that shows the widget runs it.
pub(super) fn forget_idle_place(ctx: &Context, id: Id) {
    drop(super::memory::take_boxed::<IdlePlace>(ctx, idle_key(id)));
}

/// Drops everything kept of the widget `id`: its caret, selection, undo history and scroll.
pub(super) fn forget(ctx: &Context, id: Id) {
    forget_idle_place(ctx, id);
    discard_display_cursor(ctx, id);
    drop(super::memory::take_boxed::<(f32, f32)>(ctx, scroll_key(id)));
    // The removal of a persisted value does not hand it over; the state holds plain data, so it drops under the lock.
    super::memory::locked(ctx, |data| data.remove::<TextEditState>(id));
}

/// Whether a line over `text` with the hint `hint`, in a `Ui` the widget leaves enabled (`undisabled`), can be drawn
/// idle: no hint shows in place of the text.
fn settles_idle(text: &str, hint: Option<&str>, undisabled: bool) -> bool {
    undisabled && !(text.is_empty() && hint.is_some_and(|hint| !hint.is_empty()))
}

/// How a text sits in its part: what [`text_align`] reads besides whether the text was laid out already.
struct Placing {
    centred: bool,
    end_aligned: bool,
    rtl: bool,
    /// A multi-line text starts at the part's top (`TextOptions::top`).
    top: bool,
}

/// Where the widget aligns its text in the part. A laid-out galley sits at the rect's corner, as a painted run does;
/// the lines of a multi-line text start at the top of its part when the part asks (`top`), whatever room is left below
/// them.
fn text_align(laid_out: bool, placing: Placing) -> egui::Align2 {
    let Placing { centred, end_aligned, rtl, top } = placing;
    if laid_out {
        return egui::Align2::LEFT_TOP;
    }
    let across = match (centred, end_aligned == rtl) {
        (true, _) => egui::Align::Center,
        (false, true) => egui::Align::Min,
        (false, false) => egui::Align::Max,
    };
    let down = if top { egui::Align::Min } else { egui::Align::Center };
    egui::Align2([across, down])
}

/// Keeps where the widget's run without focus `output`, in `ui`, put the line of `run`, laid out in `room`, for
/// [`show_idle`].
fn keep_idle_place(ui: &Ui, run: &IdleRun, output: &egui::text_edit::TextEditOutput, room: f32) {
    let place = IdlePlace {
        rect: run.rect,
        align: run.align,
        interactive: run.interactive,
        pixels_per_point: ui.ctx().pixels_per_point(),
        layout: *ui.layout(),
        spacing: ui.spacing().clone(),
        galley_rect: output.galley.rect,
        mesh_bounds: output.galley.mesh_bounds,
        galley_pos: output.galley_pos,
        clip: output.text_clip_rect,
        response: output.response.rect,
        room,
    };
    super::memory::put(ui.ctx(), idle_key(run.id), place);
}

/// What [`show_idle`] reads of the widget.
struct IdleRun {
    id: Id,
    rect: Rect,
    align: egui::Align2,
    /// The widget takes the pointer and the focus.
    interactive: bool,
    focusable: bool,
    pointer: bool,
    ink: Color32,
}

/// Draws an idle single line where the widget's last unfocused run put it, without running the widget: the galley
/// `layout` makes in the width that run laid the line out in, the hit rect and focus stop the widget registers, and
/// nothing else, as egui's widget does for a line without focus. `None` when the run's conditions changed, the pointer
/// is within reach of the widget (it may hover, press or paste), or the widget is being dragged: the widget then runs.
fn show_idle(ui: &mut Ui, run: &IdleRun, layout: impl FnOnce(&Ui, f32) -> std::sync::Arc<egui::Galley>) -> Option<Shown> {
    let &IdleRun { id, rect, align, interactive, focusable, pointer, ink } = run;
    let ctx = ui.ctx().clone();
    let place = super::memory::peek_clone::<IdlePlace>(&ctx, idle_key(id))?;
    let same = place.rect == rect
        && place.align == align
        && place.interactive == interactive
        && place.pixels_per_point == ctx.pixels_per_point()
        && place.layout == *ui.layout()
        && place.spacing == *ui.spacing();
    if !same || ctx.dragged_id() == Some(id) {
        return None;
    }
    let reach = ui.style().interaction.interact_radius + 1.0;
    let near = ctx
        .pointer_latest_pos()
        .map(|at| ctx.layer_transform_from_global(ui.layer_id()).map_or(at, |to_layer| to_layer * at))
        .is_some_and(|at| place.response.union(rect).expand(reach).contains(at));
    if near {
        return None;
    }
    let galley = layout(ui, place.room);
    if galley.rect != place.galley_rect || galley.mesh_bounds != place.mesh_bounds {
        return None;
    }
    let child = &mut super::alloc::child(ui, egui::UiBuilder::new().max_rect(rect));
    child.set_clip_rect(rect.intersect(child.clip_rect()));
    let sense = match (interactive, child.input(|input| input.has_touch_screen())) {
        (false, _) => egui::Sense::hover(),
        (true, true) => egui::Sense::click(),
        (true, false) => egui::Sense::click_and_drag(),
    };
    let response = child.interact(place.response, id, sense);
    if interactive {
        child.memory_mut(|memory| memory.mark_text_candidate(id));
    }
    if focusable && (!child.is_enabled() || !pointer) {
        let layer = child.layer_id();
        child.memory_mut(|memory| memory.interested_in_focus(id, layer));
    }
    // The rect egui paints the text in: the clip without the room it leaves for marks above and below the row.
    let over = ((galley.rect.top() - galley.mesh_bounds.top()).max(0.0), (galley.mesh_bounds.bottom() - galley.rect.bottom()).max(0.0));
    let inner = Rect::from_min_max(place.clip.min + egui::vec2(0.0, over.0), place.clip.max - egui::vec2(0.0, over.1));
    if child.is_rect_visible(inner) {
        child.painter_at(place.clip.expand(1.0)).galley(place.galley_pos - egui::vec2(galley.rect.left(), 0.0), std::sync::Arc::clone(&galley), ink);
    }
    let focused = child.memory(|memory| memory.has_focus(id));
    Some(Shown {
        edits: Vec::new(),
        changed: false,
        focused,
        lost_focus: response.lost_focus(),
        entered: false,
        clicked: response.clicked(),
        caret: None,
        content: place.response.height(),
        galley,
        galley_pos: place.galley_pos,
        // The caller reads the cut from its layouter, which `layout` ran.
        elided: false,
    })
}

/// A text buffer that records each insertion and deletion as `(start, removed, inserted)` in characters.
struct TrackedText<'a> {
    text: &'a mut String,
    edits: &'a mut Vec<(usize, usize, usize)>,
    max_utf16_units: Option<usize>,
    first_line: bool,
    /// What the last deletion removed. egui enters text over a selection as a deletion, empty with no selection, and
    /// then an insertion.
    removed: String,
    /// The characters text was entered over, `(start, end)`, when nothing of it fit and they stayed, until a later
    /// deletion or insertion changes the text: more refused text in the same pass leaves them.
    refused: &'a mut Option<(usize, usize)>,
}

impl egui::TextBuffer for TrackedText<'_> {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<TrackedText<'static>>()
    }

    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        self.text.as_str()
    }

    fn insert_text(&mut self, text: &str, at: egui::text::CharIndex) -> usize {
        let removed = std::mem::take(&mut self.removed);
        let text = if self.first_line { cut_first_line(text) } else { text.into() };
        let Some(text) = utf16_insert(self.text, at.0..at.0, &text, self.max_utf16_units) else {
            // Nothing fits: the deletion before it is taken back.
            let kept = egui::TextBuffer::insert_text(self.text, &removed, at);
            if kept != 0 {
                self.edits.pop();
                *self.refused = Some((at.0, at.0 + kept));
            }
            return kept;
        };
        let inserted = egui::TextBuffer::insert_text(self.text, text, at);
        if inserted != 0 {
            *self.refused = None;
            self.edits.push((at.0, 0, inserted));
        }
        inserted
    }

    fn delete_char_range(&mut self, range: Range<egui::text::CharIndex>) {
        let len = self.text.chars().count();
        let (start, end) = (range.start.0.min(len), range.end.0.min(len));
        self.removed = self.text.chars().skip(start).take(end.saturating_sub(start)).collect();
        egui::TextBuffer::delete_char_range(self.text, range);
        if end > start {
            *self.refused = None;
            self.edits.push((start, end - start, 0));
        }
    }

    /// egui's own redo (Ctrl+Y) puts back a text the field had, which can be longer than the limit.
    fn replace_with(&mut self, text: &str) {
        self.removed.clear();
        *self.refused = None;
        self.edits.push((0, self.text.chars().count(), 0));
        self.edits.push((0, 0, text.chars().count()));
        text.clone_into(self.text);
    }
}

/// Every [`RangeInk`].
const RANGE_INKS: [RangeInk; 6] = [RangeInk::Muted, RangeInk::Accent, RangeInk::Good, RangeInk::Warn, RangeInk::Bad, RangeInk::Info];

/// The colour of `ink` on a field: its token moved to the text contrast minimum on the field's fill where it is short of it.
fn ink_of(env: &Env, ink: RangeInk) -> Color32 {
    let colors = &env.tokens.color;
    let token = match ink {
        RangeInk::Muted => colors.text.muted,
        RangeInk::Accent => colors.accent.text,
        RangeInk::Good => colors.status.good.text,
        RangeInk::Warn => colors.status.warn.text,
        RangeInk::Bad => colors.status.bad.text,
        RangeInk::Info => colors.status.info.text,
    };
    let min = craft_theme::text_contrast_min(env.tokens.contrast());
    crate::style::rgba_color(craft_theme::ensure_contrast(token, colors.surface.sunken, min))
}

/// `text` cut into runs that cover it in order, each with its colour: the valid `ranges` in theirs, the gaps in `plain`.
/// A range that is empty, starts before the end of the one before, ends past the text or splits a character is skipped.
fn color_runs(text: &str, ranges: &[ColorRange], plain: Color32, ink: &impl Fn(RangeInk) -> Color32) -> Vec<(Range<usize>, Color32)> {
    let mut runs = Vec::new();
    let mut at = 0;
    for ColorRange { range, ink: range_ink } in ranges {
        let Range { start, end } = *range;
        if start < at || end <= start || end > text.len() || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            continue;
        }
        if start > at {
            runs.push((at..start, plain));
        }
        runs.push((start..end, ink(*range_ink)));
        at = end;
    }
    if at < text.len() {
        runs.push((at..text.len(), plain));
    }
    runs
}

/// Appends the bytes `run` of `text` in `format`, the part inside `preedit` underlined in the run's colour.
fn append_run(job: &mut LayoutJob, text: &str, run: Range<usize>, format: &TextFormat, preedit: Option<&Range<usize>>, underline: f32) {
    let composed = preedit.map_or(run.end..run.end, |preedit| preedit.start.clamp(run.start, run.end)..preedit.end.clamp(run.start, run.end));
    let underlined = TextFormat { underline: egui::Stroke::new(underline, format.color), ..format.clone() };
    for (piece, format) in [(run.start..composed.start, format), (composed.clone(), &underlined), (composed.end..run.end, format)] {
        if let Some(piece) = text.get(piece).filter(|piece| !piece.is_empty()) {
            job.append(piece, 0.0, format.clone());
        }
    }
}

/// `read` of the widget's state, `None` when it has none. A state in memory is read where it is; loading copies the
/// whole state, undo history included, and is left for a state still in its saved form.
fn read_state<R>(ctx: &Context, id: Id, read: impl Fn(&TextEditState) -> R) -> Option<R> {
    match super::memory::read_in_place::<TextEditState, _>(ctx, id, &read) {
        Some(found) => Some(found),
        None => TextEditState::load(ctx, id).map(|state| read(&state)),
    }
}

/// The selection of the widget as character indices, `(primary, secondary)`.
pub(crate) fn selection(ctx: &Context, id: Id) -> Option<(usize, usize)> {
    read_state(ctx, id, |state| state.cursor.char_range()).flatten().map(|range| (range.primary.index.0, range.secondary.index.0))
}

/// Sets the selection: `anchor` and `caret` are character indices.
pub(crate) fn select(ctx: &Context, id: Id, anchor: usize, caret: usize) {
    discard_display_cursor(ctx, id);
    let mut state = TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(CCursorRange { primary: CCursor::new(caret), secondary: CCursor::new(anchor), h_pos: None }));
    state.store(ctx, id);
}

#[derive(Clone)]
struct DisplayCursor {
    cursor: TextCursorState,
    text: String,
}

pub(crate) fn discard_display_cursor(ctx: &Context, id: Id) {
    let _ = super::memory::take::<DisplayCursor>(ctx, id);
}

/// Exposes draft offsets to edit commands. If the displayed text is still the draft plus preedit,
/// keep the matching display cursor for the next pass.
pub(crate) fn project_draft_selection(ctx: &Context, id: Id, text: Option<String>, map: impl FnOnce((usize, usize)) -> (usize, usize)) {
    let Some(mut state) = TextEditState::load(ctx, id) else { return };
    let Some(mut range) = state.cursor.char_range() else { return };
    let before = (range.primary.index.0, range.secondary.index.0);
    let (caret, anchor) = map(before);
    if (caret, anchor) != before {
        // Changing either endpoint through egui's setter clears its private word/line drag anchor.
        if let Some(text) = text {
            super::memory::put(ctx, id, DisplayCursor { cursor: state.cursor, text });
        }
        range.primary.index.0 = caret;
        range.secondary.index.0 = anchor;
        state.cursor.set_char_range(Some(range));
        state.store(ctx, id);
    }
}

/// Places the selection in the composing layout. The mapping flags endpoints reused from the same composition.
pub(crate) fn place_display_selection(ctx: &Context, id: Id, text: &str, map: impl FnOnce((usize, usize)) -> ((usize, usize), bool)) {
    let saved = super::memory::take::<DisplayCursor>(ctx, id);
    let Some(mut state) = TextEditState::load(ctx, id) else { return };
    let Some(mut range) = state.cursor.char_range() else { return };
    let before = (range.primary.index.0, range.secondary.index.0);
    let ((caret, anchor), reused) = map(before);
    let saved = saved.filter(|saved| {
        reused
            && saved.text == text
            && saved.cursor.char_range().is_some_and(|range| (range.primary.index.0, range.secondary.index.0) == (caret, anchor))
    });
    if let Some(saved) = saved {
        state.cursor = saved.cursor;
    } else if (caret, anchor) != before {
        range.primary.index.0 = caret;
        range.secondary.index.0 = anchor;
        state.cursor.set_char_range(Some(range));
    } else {
        return;
    }
    state.store(ctx, id);
}

/// Discards Undo and Redo belonging to the previous target while keeping the widget's caret and focus.
pub(crate) fn clear_history(ctx: &Context, id: Id) {
    if let Some(mut state) = TextEditState::load(ctx, id) {
        state.set_undoer(Default::default());
        state.store(ctx, id);
    }
}

/// Starts the widget's undo history afresh with one step: `text` and the widget's caret. An edit after it is a step
/// that Undo takes back to `text`, and with no edit the field has nothing to undo. A caret past the end of `text` (the
/// app put a shorter value in) moves to its end, so the caret an Undo in this pass compares with is the one recorded.
pub(crate) fn seed_history(ctx: &Context, id: Id, text: &str) {
    let Some(mut state) = TextEditState::load(ctx, id) else { return };
    let len = text.chars().count();
    let clamp = |cursor: CCursor| if cursor.index.0 > len { CCursor::new(len) } else { cursor };
    let held = state.cursor.char_range();
    let range = match held {
        Some(range) => CCursorRange { primary: clamp(range.primary), secondary: clamp(range.secondary), h_pos: range.h_pos },
        None => CCursorRange::one(CCursor::new(len)),
    };
    if held != Some(range) {
        discard_display_cursor(ctx, id);
        state.cursor.set_char_range(Some(range));
    }
    state.set_undoer(Default::default());
    let mut undoer = state.undoer();
    undoer.add_undo(&(range, text.to_owned()));
    state.set_undoer(undoer);
    state.store(ctx, id);
}

/// Makes `text`, the widget's text, with its selection an undo step now, before the widget would after a rest.
pub(crate) fn add_undo(ctx: &Context, id: Id, text: &str) {
    let Some(mut state) = TextEditState::load(ctx, id) else { return };
    let mut undoer = state.undoer();
    undoer.add_undo(&(state.cursor.char_range().unwrap_or_default(), text.to_owned()));
    state.set_undoer(undoer);
    state.store(ctx, id);
}

/// Whether the widget's field has an undo step and a redo step, as `(undo, redo)`, against its current text `text`
/// (egui's undoer compares its steps with the text, which the widget's state does not hold). It steps the widget's copy
/// of the undoer, so it agrees with what [`undo`] would do now: a step that only moves the caret is not counted. The
/// copy is copied again only when the field has both an undo and a redo step to check.
pub(crate) fn history(ctx: &Context, id: Id, text: &str) -> (bool, bool) {
    read_state(ctx, id, |state| {
        let now = (state.cursor.char_range().unwrap_or_default(), text.to_owned());
        let mut undoer = state.undoer();
        let (undo, redo) = (undoer.has_undo(&now), undoer.has_redo(&now));
        let undo = undo && if redo { text_step(&mut undoer.clone(), &now, false).is_some() } else { text_step(&mut undoer, &now, false).is_some() };
        let redo = redo && text_step(&mut undoer, &now, true).is_some();
        (undo, redo)
    })
    .unwrap_or((false, false))
}

/// The undo steps of the widget: `Some(text)` when `step` changed it. A step that would put back the same text with
/// another caret is not a step of the field's: the undoer and caret stay as they are, and the call returns `None`.
pub(crate) fn undo(ctx: &Context, id: Id, current: &str, redo: bool) -> Option<String> {
    let mut state = TextEditState::load(ctx, id)?;
    let range = state.cursor.char_range().unwrap_or_default();
    let now = (range, current.to_owned());
    let mut undoer = state.undoer();
    let (range, text) = text_step(&mut undoer, &now, redo)?;
    discard_display_cursor(ctx, id);
    state.set_undoer(undoer);
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
    Some(text)
}

/// Steps `undoer` back (or forward, with `redo`) from `now` past the steps that hold the same text, to the first step
/// whose text differs from `now`'s. It returns that step, or `None` when no step changes the text; the caller then
/// drops `undoer`, so the steps it went through are not kept.
fn text_step(
    undoer: &mut egui::util::undoer::Undoer<(CCursorRange, String)>,
    now: &(CCursorRange, String),
    redo: bool,
) -> Option<(CCursorRange, String)> {
    let mut at = now.clone();
    loop {
        let step = if redo { undoer.redo(&at) } else { undoer.undo(&at) }.cloned()?;
        if step.1 != now.1 {
            return Some(step);
        }
        at = step;
    }
}
