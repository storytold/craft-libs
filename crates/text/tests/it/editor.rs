//! The text editor over an in-memory host: lines of four chars, one unit per char.

use craft_text::ui::editor::{CaretAffinity, ClickRuns, EditorComposition, TextReplacement};

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::CancelReason;
use craft_behavior::CanvasView;
use craft_behavior::kurbo::Point;
use craft_text::quotes::QuoteStyle;
use craft_text::ui::character::TextAlign;
use craft_text::ui::editor::{
    AltDeleteKeys, CaretLine, CaretStop, CharToggle, EditKind, EditorEnd, EditorMode, HostCx, HostLine, StyleKey, TabKeys, TextEditor,
    TextEditorHost, TextSelection,
};
use craft_ui::buttons::Button;
use craft_ui::canvas::{Canvas, CanvasTool, ToolAction, ToolContext, ToolHost, ToolKey, ToolPath, ToolPointer, tool_pass};
use craft_ui::contract::{Bind, FacesCx as _, Props as _, Show as _, ShowContainer as _};
use craft_ui::fonts::{FaceBytes, FaceState};
use craft_ui::primitives::Draw;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandRef, Scope};
use craft_ui::runtime::focus::FocusRequest;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, FontId, ImeEvent, Key, Modifiers, Rect, pos2, vec2};

#[derive(Default)]
struct Host {
    text: String,
    vertical: bool,
    /// The host applies formatting keys.
    formats: bool,
    /// The formatting keys the editor asked for.
    styles: Vec<StyleKey>,
    /// The editor is shown with Esc cancelling (`TextEditor::esc_commits(false)`).
    esc_cancels: bool,
    /// The editor is shown with a physical keypad Enter committing (`TextEditor::keypad_enter_commits(true)`).
    keypad_commits: bool,
    /// The most chars the host keeps: it inserts the start of a text that fits, as a field with a maximum length.
    max_chars: Option<usize>,
    /// The host's text is set in a document face, which it asks for when it lays the text out.
    document_face: bool,
    /// What the last layout found of the document face.
    face: Option<FaceState>,
    /// A fixed-cell layout for trials that distinguish a soft line from a paragraph.
    columns: Option<usize>,
    click_runs: ClickRuns,
    composition: Option<EditorComposition>,
    settlements: usize,
    replacements: usize,
    /// A host may select text elsewhere after an accepted edit.
    replacement: Option<TextReplacement>,
    /// The host lays a selection out as one box per char, ten units wide and the row high.
    selection_boxes: bool,
    /// A replacement may retain a nonempty selection independently of its inserted range.
    replacement_selection: Option<TextSelection>,
    /// The host's own keys: Tab at a paragraph start, stops at spaces and line breaks, a word delete to the text's
    /// end, and bold HTML for Copy.
    own_keys: bool,
    /// The host leaves plain paging at the current caret rather than the text boundaries.
    keep_plain_pages: bool,
    /// The Tabs the host took, `true` for Shift+Tab.
    tabs: Vec<bool>,
    /// The host takes Small Caps, Superscript and Subscript.
    new_toggles: bool,
    /// The host has no alignment.
    no_alignment: bool,
    /// The editor is shown read-only.
    read_only: bool,
    /// The Alt deletes the host was given, `true` for Alt+Delete.
    alt_deletes: Vec<bool>,
}

/// The chars of one line.
const LINE: usize = 4;

impl Host {
    fn rows(&self) -> Vec<Range<usize>> {
        let Some(columns) = self.columns else { return std::iter::once(0..self.text.chars().count()).collect() };
        let chars: Vec<char> = self.text.chars().collect();
        let mut rows = Vec::new();
        let mut start = 0;
        loop {
            let end = chars[start..].iter().position(|c| *c == '\n').map_or(chars.len(), |at| start + at);
            while end - start > columns.max(1) {
                rows.push(start..start + columns.max(1));
                start += columns.max(1);
            }
            rows.push(start..end);
            if end == chars.len() {
                return rows;
            }
            start = end + 1;
        }
    }

    fn row_at(&self, offset: usize, affinity: CaretAffinity) -> usize {
        let rows = self.rows();
        if affinity == CaretAffinity::Upstream
            && let Some(line) = rows.windows(2).position(|pair| pair[0].end == offset && pair[1].start == offset)
        {
            return line;
        }
        rows.iter().rposition(|row| row.start <= offset).unwrap_or(0)
    }

    fn side(&self, offset: usize, line: usize) -> CaretAffinity {
        let rows = self.rows();
        if rows.get(line).is_some_and(|row| row.end == offset) && rows.get(line + 1).is_some_and(|row| row.start == offset) {
            CaretAffinity::Upstream
        } else {
            CaretAffinity::Downstream
        }
    }
}

impl TextEditorHost for Host {
    fn plain_page_keys_move_caret(&self) -> bool {
        !self.keep_plain_pages
    }
    fn composition(&self) -> Option<EditorComposition> {
        self.composition.clone()
    }

    fn settle_composition(&mut self) {
        self.settlements += 1;
        self.composition = None;
    }

    fn text(&self) -> &str {
        &self.text
    }

    fn vertical(&self) -> bool {
        self.vertical
    }

    fn lay_out(&mut self, cx: &HostCx<'_>) {
        if self.document_face {
            let hack =
                || craft_ui::fonts::deflated_default_definitions().font_data.get("Hack").map(|data| FaceBytes::new(Arc::from(data.bytes()), 0));
            self.face = Some(cx.document_face("editor-trial-face", || hack));
        }
    }

    fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) -> Option<TextReplacement> {
        let byte = |chars: usize| self.text.char_indices().nth(chars).map_or(self.text.len(), |(at, _)| at);
        let (from, to) = (byte(range.start), byte(range.end));
        let room = self.max_chars.map_or(usize::MAX, |max| max.saturating_sub(self.text.chars().count().saturating_sub(range.len())));
        let kept: String = text.chars().take(room).collect();
        self.text.replace_range(from..to, &kept);
        self.replacements += 1;
        let inserted = range.start..range.start + kept.chars().count();
        if kind == EditKind::Committed || (kind == EditKind::Composing && kept.is_empty()) {
            self.composition = None;
        } else if kind == EditKind::Composing
            && let Some(composition) = &mut self.composition
        {
            composition.range = inserted.clone();
        }
        let selection = self.replacement_selection.unwrap_or_else(|| TextSelection::caret_at(inserted.end));
        Some(self.replacement.clone().unwrap_or_else(|| TextReplacement::new(inserted, selection)))
    }

    fn hit(&mut self, at: Point) -> (usize, usize) {
        let rows = self.rows();
        let line = if self.columns.is_some() { ((at.y / 10.0).floor().max(0.0) as usize).min(rows.len() - 1) } else { 0 };
        ((rows[line].start + at.x.round().max(0.0) as usize).min(rows[line].end), line)
    }

    fn caret(&mut self, offset: usize, affinity: CaretAffinity) -> Option<CaretLine> {
        let line = self.row_at(offset, affinity);
        let x = offset.saturating_sub(self.rows()[line].start) as f64;
        let y = line as f64 * 10.0;
        Some(CaretLine::new(Point::new(x, y), Point::new(x, y + 1.0)))
    }

    fn selection_quads(&mut self, range: Range<usize>) -> Vec<[Point; 4]> {
        if !self.selection_boxes {
            return Vec::new();
        }
        range
            .map(|at| {
                let (left, right) = (at as f64 * 10.0, (at + 1) as f64 * 10.0);
                [Point::new(left, 0.0), Point::new(right, 0.0), Point::new(right, 10.0), Point::new(left, 10.0)]
            })
            .collect()
    }

    fn underline_segments(&mut self, _: Range<usize>) -> Vec<[Point; 2]> {
        Vec::new()
    }

    fn lines(&mut self) -> Vec<HostLine> {
        self.rows()
            .into_iter()
            .enumerate()
            .map(|(line, chars)| {
                let text = self.text.chars().skip(chars.start).take(chars.len()).collect();
                let rect = Rect::from_min_size(pos2(0.0, line as f32 * 10.0), vec2(chars.len() as f32, 1.0));
                HostLine::new(text, chars, rect, rect.bottom(), Vec::new())
            })
            .collect()
    }

    fn line_range(&mut self, line: usize) -> Range<usize> {
        let rows = self.rows();
        rows[line.min(rows.len() - 1)].clone()
    }

    fn line_step(&mut self, offset: usize, affinity: CaretAffinity, lines: i32) -> (usize, CaretAffinity) {
        if self.columns.is_none() {
            return ((offset as i64 + i64::from(lines) * LINE as i64).clamp(0, self.text.chars().count() as i64) as usize, affinity);
        }
        let rows = self.rows();
        let line = self.row_at(offset, affinity);
        let target = (line as i64 + i64::from(lines)).clamp(0, rows.len() as i64 - 1) as usize;
        let to = (rows[target].start + offset.saturating_sub(rows[line].start)).min(rows[target].end);
        (to, self.side(to, target))
    }

    fn line_edge(&mut self, offset: usize, affinity: CaretAffinity, end: bool) -> (usize, CaretAffinity) {
        let line = self.row_at(offset, affinity);
        let row = &self.rows()[line];
        let to = if end { row.end } else { row.start };
        (to, self.side(to, line))
    }

    fn style_key(&mut self, key: StyleKey, _: TextSelection) -> bool {
        self.styles.push(key);
        self.formats
    }

    fn takes_toggle(&self, toggle: CharToggle) -> bool {
        self.new_toggles || !matches!(toggle, CharToggle::SmallCaps | CharToggle::Superscript | CharToggle::Subscript)
    }

    fn takes_alignment(&self) -> bool {
        !self.no_alignment
    }

    fn tab_keys(&mut self) -> Option<&mut dyn TabKeys> {
        if self.own_keys { Some(self) } else { None }
    }

    fn alt_delete_keys(&mut self) -> Option<&mut dyn AltDeleteKeys> {
        if self.own_keys { Some(self) } else { None }
    }

    fn caret_stop(&mut self, offset: usize, stop: CaretStop, forward: bool) -> Option<usize> {
        if !self.own_keys {
            return None;
        }
        let edge = if stop == CaretStop::Word { ' ' } else { '\n' };
        let chars: Vec<char> = self.text.chars().collect();
        Some(if forward {
            (offset + 1..chars.len()).find(|&at| chars[at - 1] == edge).unwrap_or(chars.len())
        } else {
            (1..offset).rev().find(|&at| chars[at - 1] == edge).unwrap_or(0)
        })
    }

    fn delete_word(&mut self, selection: TextSelection, forward: bool) -> Option<TextSelection> {
        if !self.own_keys || !forward {
            return None;
        }
        let start = selection.range().start;
        self.text = self.text.chars().take(start).collect();
        Some(TextSelection::caret_at(start))
    }

    fn copy_html(&mut self, selection: TextSelection) -> Option<String> {
        let range = selection.range();
        self.own_keys.then(|| format!("<b>{}</b>", self.text.chars().skip(range.start).take(range.len()).collect::<String>()))
    }
}

impl AltDeleteKeys for Host {
    fn alt_delete(&mut self, selection: TextSelection, forward: bool) -> Option<TextSelection> {
        self.alt_deletes.push(forward);
        // Alt+Delete deletes one char, Alt+Backspace is left untaken.
        forward.then(|| {
            self.text = self.text.chars().enumerate().filter(|(at, _)| *at != selection.caret).map(|(_, char)| char).collect();
            selection
        })
    }
}

impl TabKeys for Host {
    fn tab(&mut self, selection: TextSelection, back: bool) -> Option<TextSelection> {
        let start = selection.caret == 0 || self.text.chars().nth(selection.caret - 1) == Some('\n');
        start.then(|| {
            self.tabs.push(back);
            selection
        })
    }
}

struct Session {
    fixture: Fixture,
    host: Rc<RefCell<Host>>,
    selection: Rc<RefCell<TextSelection>>,
    commits: Rc<Cell<u32>>,
    cancels: Rc<Cell<u32>>,
    /// Every session end the editor reported (`TextEditorOutput::ended`).
    ends: Rc<RefCell<Vec<EditorEnd>>>,
    /// Every context click the editor reported (`TextEditorOutput::context`).
    contexts: Rc<RefCell<Vec<egui::Pos2>>>,
    /// The next pass asks egui for a second pass of its frame.
    discard: Rc<Cell<bool>>,
    /// The `Update` events the editor reported.
    updates: Rc<Cell<u32>>,
}

fn session(text: &str, quotes: Option<QuoteStyle>) -> Session {
    session_on(Host { text: text.to_owned(), ..Host::default() }, quotes, false, EditorMode::Canvas, false)
}

/// A session on `host` of an editor in `mode`, `masked` or not; with `beside`, a second editor on its own text is
/// shown after the session's.
fn session_on(host: Host, quotes: Option<QuoteStyle>, beside: bool, mode: EditorMode, masked: bool) -> Session {
    let text = host.text.clone();
    let host = Rc::new(RefCell::new(host));
    let selection = Rc::new(RefCell::new(TextSelection::caret_at(text.chars().count())));
    let (commits, cancels, discard) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let (shown_host, shown_selection, shown_commits) = (Rc::clone(&host), Rc::clone(&selection), Rc::clone(&commits));
    let (shown_cancels, shown_discard) = (Rc::clone(&cancels), Rc::clone(&discard));
    let ends = Rc::new(RefCell::new(Vec::new()));
    let shown_ends = Rc::clone(&ends);
    let contexts = Rc::new(RefCell::new(Vec::new()));
    let shown_contexts = Rc::clone(&contexts);
    let updates = Rc::new(Cell::new(0));
    let shown_updates = Rc::clone(&updates);
    let mut other = (Host { text: "xyz".to_owned(), ..Host::default() }, TextSelection::caret_at(0));
    let mut fixture = Fixture::new(move |ui| {
        if shown_discard.take() {
            ui.ctx().request_discard("the trial reruns the pass");
        }
        let (mut host, mut selection) = (shown_host.borrow_mut(), shown_selection.borrow_mut());
        let room = ui.available_rect_before_wrap();
        // Document (0, 0) at the room's top left, at 100 %.
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let bounds = Rect::from_min_size(body.rect.min, vec2(200.0, (host.rows().len() as f32 * 10.0).max(20.0)));
            let esc_commits = !host.esc_cancels;
            let keypad_commits = host.keypad_commits;
            let click_runs = host.click_runs;
            let read_only = host.read_only;
            let editor = TextEditor::new("Text", &mut *host, Bind::bound(&mut *selection))
                .esc_commits(esc_commits)
                .keypad_enter_commits(keypad_commits)
                .mode(mode)
                .click_runs(click_runs)
                .read_only(read_only);
            let editor = if masked { editor.masked() } else { editor };
            let output = if let Some(style) = quotes { editor.smart_quotes(style) } else { editor }.show_at(ui, bounds);
            let commits = output.edit.events.iter().filter(|event| matches!(event, craft_behavior::EditEvent::Commit { .. })).count() as u32;
            shown_commits.set(shown_commits.get() + commits);
            let cancels = output.edit.events.iter().filter(|event| matches!(event, craft_behavior::EditEvent::Cancel { .. })).count() as u32;
            shown_cancels.set(shown_cancels.get() + cancels);
            let updates = output.edit.events.iter().filter(|event| matches!(event, craft_behavior::EditEvent::Update { .. })).count() as u32;
            shown_updates.set(shown_updates.get() + updates);
            shown_contexts.borrow_mut().extend(output.context);
            shown_ends.borrow_mut().extend(output.ended);
            if beside {
                let (host, selection) = (&mut other.0, &mut other.1);
                drop(TextEditor::new("Other", host, Bind::bound(selection)).show_at(ui, bounds.translate(vec2(0.0, 40.0))));
            }
        });
    });
    fixture.settle();
    Session { fixture, host, selection, commits, cancels, ends, contexts, discard, updates }
}

impl Session {
    fn focus(&mut self) {
        let at = self.fixture.root_id().and(None::<egui::Pos2>).unwrap_or(pos2(20.0, 10.0));
        self.fixture.click_at(at);
        self.fixture.settle();
    }

    fn text(&self) -> String {
        self.host.borrow().text.clone()
    }
}

/// A composition that replaces its marked text with text of the same length changes the text and leaves the selection
/// where it was: the editor still reports the change as an `Update` of the running gesture.
#[trial]
fn a_text_change_under_an_unmoved_selection_is_an_update() {
    let mut editor = session("abc", None);
    editor.focus();
    editor.fixture.frame(vec![preedit("kz")]).settle();
    let (text, selection, updates) = (editor.text(), *editor.selection.borrow(), editor.updates.get());
    editor.fixture.frame(vec![preedit("qy")]).settle();
    assert_ne!(editor.text(), text, "the marked text changed");
    assert_eq!(*editor.selection.borrow(), selection, "the selection stayed");
    assert!(editor.updates.get() > updates, "the change is reported as an Update");
}

#[trial]
fn command_enter_commits_one_session_and_a_session_without_edits_commits_nothing() {
    let mut editor = session("abc", None);
    editor.focus();
    editor.fixture.key(Key::Enter, Modifiers::COMMAND).settle();
    assert_eq!(editor.commits.get(), 0, "no text changed");
    editor.fixture.type_text("d").key(Key::Enter, Modifiers::COMMAND).settle();
    assert_eq!(editor.commits.get(), 1);
    assert_eq!(editor.text(), "abcd");
}

#[trial]
fn hosts_may_keep_plain_page_keys_without_changing_modified_navigation() {
    let text = "ABCDEFGH\nIJKLMNOP";
    for key in [Key::PageUp, Key::PageDown] {
        for selection in [TextSelection::caret_at(4), TextSelection::new(2, 6), TextSelection::new(6, 2)] {
            let mut editor =
                session_on(Host { text: text.into(), keep_plain_pages: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
            editor.focus();
            *editor.selection.borrow_mut() = selection;
            editor.fixture.key(key, Modifiers::NONE).settle();
            assert_eq!(*editor.selection.borrow(), selection, "{key:?} keeps both selection ends");
            assert_eq!(editor.text(), text);
        }
        for mods in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::COMMAND, Modifiers::ALT] {
            let mut normal = session(text, None);
            let mut kept = session_on(Host { text: text.into(), keep_plain_pages: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
            for editor in [&mut normal, &mut kept] {
                editor.fixture.os(craft_host::target::Os::Linux);
                editor.focus();
                *editor.selection.borrow_mut() = TextSelection::caret_at(4);
                editor.fixture.key(key, mods).settle();
            }
            if mods == Modifiers::NONE {
                assert_ne!(*normal.selection.borrow(), *kept.selection.borrow(), "default hosts still page to text boundaries");
            } else {
                assert_eq!(*normal.selection.borrow(), *kept.selection.borrow(), "{key:?} {mods:?} retains its existing move");
            }
        }
    }
}

/// A canvas editor whose host asks for it ends the edit on a separately reported physical keypad Enter. Without the
/// request, a field's own Enter policy, IME confirmation and an explicitly remapped physical key keep their meaning.
#[trial]
fn keypad_enter_commits_a_canvas_editor_only_when_the_host_asks() {
    let keypad = Key::from_name("NumpadEnter").unwrap();
    let press = |logical, physical| Event::Key { key: logical, physical_key: physical, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    let host = |keypad_commits| Host { text: "abc".into(), keypad_commits, ..Host::default() };
    for physical in [None, Some(Key::Enter), Some(Key::A), Some(keypad)] {
        let mut editor = session_on(host(true), None, false, EditorMode::Canvas, false);
        editor.focus();
        editor.fixture.frame(vec![press(Key::Enter, physical)]).settle();
        if physical == Some(keypad) && keypad != Key::Enter {
            assert_eq!(*editor.ends.borrow(), [EditorEnd::Commit]);
            assert_eq!(editor.text(), "abc");
        } else {
            assert!(editor.ends.borrow().is_empty());
            assert_eq!(editor.text(), "abc\n");
        }
    }
    let mut default = session_on(host(false), None, false, EditorMode::Canvas, false);
    default.focus();
    default.fixture.frame(vec![press(Key::Enter, Some(keypad))]).settle();
    assert!(default.ends.borrow().is_empty());
    assert_eq!(default.text(), "abc\n");

    let mut composing = session_on(host(true), None, false, EditorMode::Canvas, false);
    composing.focus();
    composing.fixture.frame(vec![preedit("候")]).settle();
    let marked = composing.text();
    composing.fixture.frame(vec![press(Key::Enter, Some(keypad))]).settle();
    assert!(composing.ends.borrow().is_empty());
    assert_eq!(composing.text(), marked);
    composing.fixture.frame(vec![Event::Ime(ImeEvent::Commit("字".into()))]).settle();
    assert_eq!(composing.text(), "abc字");

    let mut field = session_on(host(true), None, false, EditorMode::FieldLines, false);
    field.focus();
    field.fixture.frame(vec![press(Key::Enter, Some(keypad))]).settle();
    assert!(field.ends.borrow().is_empty());
    assert_eq!(field.text(), "abc\n");
}

/// Typing that comes after Cmd+Enter in the same frame is not the committed session's.
#[trial]
fn command_enter_commits_the_typing_before_it_and_none_after_it_in_one_frame() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;
    let mut editor = session("abc", None);
    editor.focus();
    let cmd_enter =
        [Event::ModifiersChanged(Modifiers::COMMAND), key_press(Key::Enter, Modifiers::COMMAND), key_release(Key::Enter, Modifiers::COMMAND)];
    let events = [vec![Event::Text("d".into())], cmd_enter.to_vec(), vec![Event::ModifiersChanged(Modifiers::NONE), Event::Text("e".into())]];
    editor.fixture.frame(events.concat()).settle();
    assert_eq!(*editor.ends.borrow(), [EditorEnd::Commit]);
    assert_eq!(editor.text(), "abcd");
}

/// A calendar opened above a field editor must not commit the field when its month changes.
#[trial]
fn a_field_editor_keeps_its_draft_when_its_popup_is_used() {
    use craft_ui::contract::overlay::{Anchor, Dismiss};
    use craft_ui::pickers::{CalendarPopover, DatePrecision, PickedDate};
    use craft_ui::runtime::focus::{FocusPolicy, Initial};

    let ends = Rc::new(RefCell::new(Vec::new()));
    let shown_ends = ends.clone();
    let mut host = Host { text: "abc".into(), ..Host::default() };
    let mut selection = TextSelection::caret_at(3);
    let open = Rc::new(Cell::new(false));
    let shown_open = open.clone();
    let mut picked = Some(PickedDate::day(2025, 3, 14));
    let mut fixture = Fixture::new(move |ui| {
        let bounds = Rect::from_min_size(pos2(20.0, 20.0), vec2(200.0, 20.0));
        let output = TextEditor::new("Text", &mut host, Bind::bound(&mut selection)).mode(EditorMode::FieldLine).show_at(ui, bounds);
        shown_ends.borrow_mut().extend(output.ended);
        let mut open = shown_open.get();
        CalendarPopover::new("Calendar", Bind::bound(&mut open), Bind::bound(&mut picked))
            .precisions(&[DatePrecision::Day])
            .overlay(|overlay| {
                overlay
                    .anchor(Anchor::Rect(bounds))
                    .focus(FocusPolicy::POPUP.trap(false).restore(false).initial(Initial::KeepAnchor))
                    .dismiss(Dismiss::new().focus_left(false))
            })
            .show(ui, |_, _| {});
        shown_open.set(open);
    });
    fixture.settle();
    fixture.click_at(pos2(30.0, 30.0)).settle();
    open.set(true);
    fixture.settle();
    let next = fixture.by_label("Next").expect("the calendar is open");
    fixture.click(&next).settle();
    assert!(ends.borrow().is_empty(), "using the popup must not end the field editor");
}

/// A primary press on the canvas background commits and keeps the marked text as typed; a press on the text and a
/// secondary press on the background (the canvas menu acts on the live edit) leave the session open.
#[trial]
fn a_primary_press_on_the_canvas_background_commits_the_session_with_its_marked_text() {
    let mut editor = session("abc", None);
    editor.focus();
    editor.fixture.type_text("d").settle();
    editor.fixture.click_at(pos2(40.0, 10.0)).settle();
    assert_eq!(editor.commits.get(), 0, "a press on the text is the editor's");
    let away = pos2(300.0, 300.0);
    editor
        .fixture
        .frame(vec![pointer::moved(away)])
        .frame(vec![pointer::secondary(away, true)])
        .frame(vec![pointer::secondary(away, false)])
        .settle();
    assert_eq!(editor.commits.get(), 0, "a secondary press on the background leaves the session open");

    editor.focus();
    editor.fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "kzk".to_owned(), active_range_chars: None })]).settle();
    assert_eq!(editor.text(), "abcdkzk", "the marked text is written into the text");
    editor.fixture.click_at(away).settle();
    assert_eq!(editor.commits.get(), 1, "a primary press on the canvas background commits the session");
    assert_eq!(editor.text(), "abcdkzk", "the marked text stays as typed");
}

/// A secondary click on the text is reported once as a context click at its release, and neither moves the caret,
/// selects nor ends the session: the host's menu acts on the live edit.
#[trial]
fn a_secondary_click_on_the_text_reports_a_context_click_and_starts_no_drag() {
    let mut editor = session("abc def", None);
    editor.focus();
    let before = *editor.selection.borrow();
    let at = pos2(60.0, 10.0);
    editor.fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).settle();
    assert!(editor.contexts.borrow().is_empty(), "nothing is reported before the button is released");
    editor.fixture.frame(vec![pointer::secondary(at, false)]).settle();
    assert_eq!(editor.contexts.borrow().len(), 1, "one context click");
    assert!(editor.contexts.borrow()[0].distance(at) < 1.0);
    assert_eq!(*editor.selection.borrow(), before, "the caret and selection stay");
    assert_eq!(editor.commits.get() + editor.cancels.get(), 0, "the session stays open");
}

/// The I-beam is the editor's only over its text and while its own press is held: elsewhere the pointer is the
/// canvas's or the rest of the UI's.
#[trial]
fn the_i_beam_shows_over_the_text_and_during_its_drag_but_not_elsewhere() {
    let mut editor = session("abc def", None);
    editor.focus();
    let i_beam = Some(craft_behavior::Cursor::System(craft_behavior::CursorIcon::Text));
    let cursor = |editor: &Session| craft_ui::runtime::cursor::current(editor.fixture.ctx());
    let (on_text, away) = (pos2(40.0, 10.0), pos2(300.0, 300.0));
    editor.fixture.frame(vec![pointer::moved(on_text)]).settle();
    assert_eq!(cursor(&editor), i_beam, "over the text");
    editor.fixture.frame(vec![pointer::moved(away)]).settle();
    assert_ne!(cursor(&editor), i_beam, "away from the text, with the session open");
    editor.fixture.frame(vec![pointer::moved(on_text)]).frame(vec![pointer::press(on_text)]).frame(vec![pointer::moved(away)]);
    assert_eq!(cursor(&editor), i_beam, "a drag that leaves the text keeps it");
    editor.fixture.frame(vec![pointer::release(away)]).settle();
    assert_ne!(cursor(&editor), i_beam, "after the release");
}

fn preedit(text: &str) -> Event {
    Event::Ime(ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None })
}

/// An editor that takes the focus as it opens (a click that starts editing a slide's text box) composes the preedit of
/// the very next frame: the focus moved in the pass before, so that frame's IME input is the editor's, not left to the
/// app's widgets.
#[trial]
fn an_editor_focused_as_it_opens_composes_the_next_frames_preedit() {
    let open = Rc::new(Cell::new(false));
    let fresh = Rc::new(Cell::new(false));
    let host = Rc::new(RefCell::new(Host { text: "abc".to_owned(), ..Host::default() }));
    let (shown_open, shown_fresh, shown_host) = (Rc::clone(&open), Rc::clone(&fresh), Rc::clone(&host));
    let mut selection = TextSelection::caret_at(3);
    let mut fixture = Fixture::new(move |ui| {
        if !shown_open.get() {
            return;
        }
        let rect = Rect::from_min_size(ui.max_rect().min + vec2(20.0, 20.0), vec2(200.0, 20.0));
        let mut host = shown_host.borrow_mut();
        let editor = TextEditor::new("Text", &mut *host, Bind::bound(&mut selection));
        let editor = if shown_fresh.take() { editor.request_focus(FocusRequest::Take) } else { editor };
        drop(editor.show_at(ui, rect));
    });
    fixture.settle();
    open.set(true);
    fresh.set(true);
    fixture.frame(Vec::new()).frame(vec![preedit("kzk")]).settle();
    assert_eq!(host.borrow().text, "abckzk", "the marked text is written at the caret");
}

/// Composing on a canvas: the marked text is written at the caret, the IME opens at the editor's caret, and
/// Command+Enter while composing commits nothing. A click in the text that arrives with its release and a late commit
/// in one raw frame keeps the marked text as typed and interrupts the composition once: one press per pass holds the
/// release and the commit for the next pass, where the commit is stale. Later events of the interrupted composition
/// are dropped until the OS completes the reset; then a new composition starts at the clicked caret. A preedit and a
/// press in one raw frame apply in that order: the marked text changes once and the press interrupts. A second editor
/// shown after the composing one leaves the composing editor's report standing.
#[trial]
fn a_click_during_composition_keeps_the_marked_text_and_interrupts_the_composition_once() {
    let mut editor = session_on(Host { text: "abc".to_owned(), ..Host::default() }, None, true, EditorMode::Canvas, false);
    editor.focus();
    editor.fixture.frame(vec![preedit("kzk")]).settle();
    assert_eq!(editor.text(), "abckzk", "the marked text is written at the caret");
    let ime = editor.fixture.ime().cloned().expect("the editor owns the IME");
    assert!(!ime.interrupt);
    assert!(
        Rect::from_min_size(pos2(0.0, 0.0), vec2(200.0, 20.0)).expand(1.0).contains_rect(ime.caret),
        "the IME opens at the caret: {:?}",
        ime.caret
    );
    editor.fixture.key(Key::Enter, Modifiers::COMMAND).settle();
    assert_eq!(editor.commits.get(), 0, "Enter while composing belongs to the input method");

    let at = pos2(1.0, 10.0);
    editor.fixture.frame(vec![pointer::moved(at)]);
    editor.fixture.frame(vec![pointer::press(at), pointer::release(at), Event::Ime(ImeEvent::Commit("kzk".to_owned()))]);
    let pressed = editor.fixture.ime().cloned().expect("the editor keeps the IME");
    let reset = pressed.reset.filter(|_| pressed.interrupt).expect("the press pass interrupts the composition and asks for a reset");
    for _ in 0..3 {
        editor.fixture.frame(Vec::new());
        assert!(!editor.fixture.ime().is_some_and(|ime| ime.interrupt), "the composition is interrupted once");
    }
    assert_eq!(editor.text(), "abckzk", "the marked text stays as typed and the late commit is dropped");
    assert_eq!(*editor.selection.borrow(), TextSelection::caret_at(1), "the press placed the caret");
    editor.fixture.frame(vec![preedit("q")]).settle();
    assert_eq!(editor.text(), "abckzk", "a preedit before the reset completes belongs to the interrupted composition");
    editor.fixture.frame(vec![Event::ImeResetCompleted { request_id: reset }, preedit("q")]).settle();
    assert_eq!(editor.text(), "aqbckzk", "after the reset a new composition starts at the caret");

    let at = pos2(6.0, 10.0);
    editor.fixture.frame(vec![pointer::moved(at)]);
    editor.fixture.frame(vec![preedit("qr"), pointer::press(at), pointer::release(at)]);
    let pressed = editor.fixture.ime().cloned().expect("the editor keeps the IME");
    let second = pressed.reset.filter(|_| pressed.interrupt).expect("a press after a preedit in its frame interrupts the composition");
    assert_ne!(second, reset);
    editor.fixture.settle();
    assert_eq!(editor.text(), "aqrbckzk", "the preedit before the press changes the marked text once");
    assert_eq!(*editor.selection.borrow(), TextSelection::caret_at(6), "the press placed the caret after the preedit");
    assert_eq!(editor.commits.get(), 0, "a press in the text keeps the session open");
}

/// The window losing the focus ends the composition with its marked text kept as typed, also when the platform clears the
/// preedit behind the focus event (Wayland), and leaves the session open.
#[trial]
fn the_window_losing_the_focus_keeps_the_marked_text() {
    for behind in [None, Some(preedit(""))] {
        let mut editor = session("abc", None);
        editor.focus();
        editor.fixture.frame(vec![preedit("kzk")]).settle();
        editor.fixture.frame(std::iter::once(Event::WindowFocused(false)).chain(behind.clone()).collect());
        assert!(editor.fixture.ime().is_some_and(|ime| ime.interrupt), "the composition is interrupted, behind the focus: {behind:?}");
        editor.fixture.settle();
        assert_eq!(editor.text(), "abckzk", "behind the focus: {behind:?}");
        assert_eq!(editor.commits.get() + editor.cancels.get(), 0, "the session stays open");
    }
}

/// Another input of the frame in which the window loses the focus ends the composition too. Whichever comes first, the
/// marked text is in the text once.
#[trial]
fn the_window_losing_the_focus_beside_another_input_adds_no_second_copy_of_the_marked_text() {
    let others = [
        ("paste", Event::Paste("5".into()), "abckzk5"),
        ("typing", Event::Text("5".into()), "abckzk5"),
        ("select all", key_press(Key::A, Modifiers::COMMAND), "abckzk"),
        ("arrow", key_press(Key::ArrowLeft, Modifiers::NONE), "abckzk"),
    ];
    for (name, other, expected) in others {
        for window_first in [false, true] {
            let mut editor = session("abc", None);
            editor.focus();
            editor.fixture.frame(vec![preedit("kzk")]).settle();
            let mut events = vec![other.clone(), Event::WindowFocused(false)];
            if window_first {
                events.reverse();
            }
            editor.fixture.frame(events).settle();
            assert_eq!(editor.text(), expected, "{name}, the window first: {window_first}");
        }
    }
}

/// An input method that counts the text around the caret in bytes (winit on macOS and Wayland) deletes the characters
/// those bytes cover: "é" is two bytes, "€" three, and a character the range only partly covers stays. Each accepted
/// replacement keeps the host's complete selection, including its direction and affinity.
#[trial]
fn the_input_methods_byte_counts_delete_the_characters_around_the_caret() {
    let mut editor = session("xé€y", None);
    editor.focus();
    *editor.selection.borrow_mut() = TextSelection::caret_at(2);
    editor.fixture.settle();
    editor.fixture.frame(vec![Event::Ime(ImeEvent::DeleteSurroundingBytes { before_bytes: 1, after_bytes: 2 })]).settle();
    assert_eq!(editor.text(), "xé€y", "a range that ends inside a character deletes nothing of it");
    editor.fixture.frame(vec![Event::Ime(ImeEvent::DeleteSurroundingBytes { before_bytes: 2, after_bytes: 3 })]).settle();
    assert_eq!(editor.text(), "xy", "two bytes before cover \"é\", three after cover \"€\"");
    assert_eq!(*editor.selection.borrow(), TextSelection::caret_at(1), "the caret stays between the neighbours");

    let mut editor = session("aé😀z", None);
    editor.focus();
    *editor.selection.borrow_mut() = TextSelection::new(2, 1);
    editor.fixture.settle();
    // The host owns the selection after a replacement (`TextEditorHost::replace`): this one keeps "é" selected.
    editor.host.borrow_mut().replacement_selection = Some(TextSelection::new(1, 0));
    editor.fixture.frame(vec![Event::Ime(ImeEvent::DeleteSurroundingBytes { before_bytes: 1, after_bytes: 4 })]).settle();
    assert_eq!(editor.text(), "éz", "surrounding deletion preserves the selected text");
    assert_eq!(*editor.selection.borrow(), TextSelection::new(1, 0), "the caret stays before the anchor");

    let text = "xékeep€y";
    let start = text.chars().position(|c| c == 'k').unwrap();
    let end = text.chars().position(|c| c == '€').unwrap();
    let kept: String = text.chars().skip(start).take(end - start).collect();
    for reversed in [false, true] {
        let mut editor = session(text, None);
        editor.focus();
        *editor.selection.borrow_mut() = if reversed { TextSelection::new(end, start) } else { TextSelection::new(start, end) };
        editor.fixture.settle();
        let (from, to) = (start - 1, end - 1);
        let returned = if reversed { TextSelection::new(to, from) } else { TextSelection::new(from, to) }.with_affinity(CaretAffinity::Upstream);
        editor.host.borrow_mut().replacement_selection = Some(returned);
        editor.discard.set(true);
        editor.fixture.frame(vec![Event::Ime(ImeEvent::DeleteSurroundingBytes { before_bytes: 2, after_bytes: 3 })]).settle();
        assert_eq!(editor.text(), format!("x{kept}y"), "only the neighbours of the selection are removed");
        assert_eq!(*editor.selection.borrow(), returned, "surrounding deletion retains the complete host selection");
    }
}

/// Cmd+. cancels a session with edits, though Esc commits (the default); while a composition is open it does nothing,
/// and a session without edits gives no `Cancel`. A press frame that runs a second pass cancels once.
#[trial]
fn cmd_period_cancels_the_session_but_not_while_composing() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::key_press;

    let mut editor = session("abc", None);
    editor.focus();
    editor.fixture.key(Key::Period, Modifiers::COMMAND).settle();
    assert_eq!((editor.commits.get(), editor.cancels.get()), (0, 0), "a session without edits ends with nothing to cancel");

    editor.fixture.type_text("d").settle();
    editor.fixture.frame(vec![preedit("kzk")]).settle();
    assert_eq!(editor.text(), "abcdkzk", "the composition is open");
    editor.fixture.key(Key::Period, Modifiers::COMMAND).settle();
    assert_eq!((editor.commits.get(), editor.cancels.get()), (0, 0), "Cmd+. while composing belongs to the input method");

    editor.fixture.frame(vec![Event::Ime(ImeEvent::Commit("kzk".to_owned()))]).settle();
    editor.fixture.hold(Modifiers::COMMAND).frame(Vec::new());
    editor.discard.set(true);
    editor.fixture.frame(vec![key_press(Key::Period, Modifiers::COMMAND)]);
    assert_eq!(editor.fixture.passes(), 2, "the press frame ran a second pass");
    editor.fixture.frame(vec![key_release(Key::Period, Modifiers::COMMAND)]).hold(Modifiers::NONE).settle();
    assert_eq!(editor.cancels.get(), 1, "Cmd+. cancels the session once");
    assert_eq!(editor.commits.get(), 0, "Cmd+. cancels though Esc commits");
}

/// Escape ends a session with no text change (an untouched placeholder, an empty mask) on the editor itself: it
/// commits or cancels as Esc is set to, and does not first return focus to the canvas. With typed text the session's
/// gesture ends with it.
#[trial]
fn escape_ends_an_untouched_session_and_a_typed_one() {
    let mut editor = session("abc", None);
    editor.focus();
    editor.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*editor.ends.borrow(), [EditorEnd::Commit], "Esc commits an untouched session");
    assert_eq!((editor.commits.get(), editor.cancels.get()), (0, 0), "no text changed, so no gesture ends");

    let mut editor = session_on(Host { text: "abc".to_owned(), esc_cancels: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
    editor.focus();
    editor.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*editor.ends.borrow(), [EditorEnd::Cancel], "Esc cancels an untouched session where it does not commit");
    editor.fixture.type_text("d").key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*editor.ends.borrow(), [EditorEnd::Cancel, EditorEnd::Cancel], "the focus stayed on the editor");
    assert_eq!(editor.cancels.get(), 1, "the typed session's gesture is cancelled");
}

/// Each reset key asks the host for its own setting's default (storytold/photocraft#28588).
#[trial]
fn reset_keys_ask_the_host_for_their_setting() {
    use craft_text::ui::editor::CharReset;
    let mut editor = session_on(Host { text: "abcdefgh".to_owned(), formats: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
    editor.focus();
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let tracking = if cfg!(target_os = "macos") { shift | Modifiers::CTRL } else { shift };
    for (key, modifiers) in [(Key::Q, tracking), (Key::X, shift), (Key::X, shift | Modifiers::ALT), (Key::A, shift | Modifiers::ALT)] {
        editor.fixture.key(key, modifiers).settle();
    }
    assert_eq!(
        editor.host.borrow().styles,
        [CharReset::Tracking, CharReset::HorizontalScale, CharReset::VerticalScale, CharReset::Leading].map(StyleKey::Reset)
    );
    assert_eq!(editor.text(), "abcdefgh", "Cmd+Shift+X cuts nothing");
}

/// In vertical text Alt+Down follows the flow and loosens the tracking; a host that applies no formatting leaves
/// Alt+Up to move the caret a line up.
#[trial]
fn formatting_keys_follow_the_flow_and_fall_back_to_caret_moves() {
    let mut vertical =
        session_on(Host { text: "abcdefgh".to_owned(), vertical: true, formats: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
    vertical.focus();
    vertical.fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    let asked = vertical.host.borrow().styles.last().copied();
    assert!(matches!(asked, Some(StyleKey::Kern(by) | StyleKey::Tracking(by)) if by > 0.0), "Alt+Down tracks in vertical text: {asked:?}");

    let mut plain = session_on(Host { text: "abcdefgh".to_owned(), ..Host::default() }, None, false, EditorMode::Canvas, false);
    plain.focus();
    let before = plain.selection.borrow().caret;
    assert!(before >= LINE, "the click left the caret past the first line");
    plain.fixture.key(Key::ArrowUp, Modifiers::ALT).settle();
    assert!(!plain.host.borrow().styles.is_empty(), "the host was asked for the leading step");
    assert_eq!(plain.selection.borrow().caret, before.saturating_sub(LINE), "the step the host did not take moved the caret a line up");
}

/// Ctrl+Shift+= is Superscript only in an editor whose host takes that toggle. Over a host that does not, the editor
/// offers no such command and the press goes on to the canvas's Zoom In, as it did before the toggle existed.
#[trial]
fn a_toggle_the_host_does_not_take_leaves_its_chord_to_the_canvas_zoom() {
    for (new_toggles, key) in [(false, Key::Equals), (false, Key::Plus), (true, Key::Equals), (true, Key::Plus)] {
        let host = Rc::new(RefCell::new(Host { text: "abc".to_owned(), new_toggles, ..Host::default() }));
        let selection = Rc::new(RefCell::new(TextSelection::caret_at(3)));
        let zooms = Rc::new(Cell::new(0u32));
        let (shown_host, shown_selection, shown_zooms) = (Rc::clone(&host), Rc::clone(&selection), Rc::clone(&zooms));
        let mut fixture = Fixture::new(move |ui| {
            let (mut host, mut selection) = (shown_host.borrow_mut(), shown_selection.borrow_mut());
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            let shown = Canvas::new("Document").document(craft_behavior::kurbo::Size::new(4000.0, 4000.0)).view(view).show(ui, |ui, body| {
                let bounds = Rect::from_min_size(body.rect.min, vec2(200.0, 20.0));
                drop(TextEditor::new("Text", &mut *host, Bind::bound(&mut *selection)).show_at(ui, bounds));
            });
            if shown.output.zoomed {
                shown_zooms.set(shown_zooms.get() + 1);
            }
        });
        fixture.os(craft_host::target::Os::Linux);
        fixture.settle();
        fixture.click_at(pos2(20.0, 10.0));
        fixture.settle();
        fixture.key(key, Modifiers::COMMAND | Modifiers::SHIFT).settle();
        let asked = host.borrow().styles.clone();
        if new_toggles {
            assert_eq!(asked, [StyleKey::Toggle(CharToggle::Superscript)], "{key:?}: the host that takes the toggle is asked for it");
            assert_eq!(zooms.get(), 0, "{key:?}: the toggle uses the press up");
        } else {
            assert!(asked.is_empty(), "{key:?}: the host that does not take it is not asked: {asked:?}");
            assert!(zooms.get() > 0, "{key:?}: the press zooms the canvas in");
        }
        assert_eq!(host.borrow().text, "abc", "{key:?}: the press types nothing");
    }
}

/// The alignment keys ask the host for their alignment and leave the text and the selection alone
/// (storytold/photocraft#28586).
#[trial]
fn alignment_keys_ask_the_host_for_their_alignment() {
    let mut editor = session_on(Host { text: "abcdefgh".to_owned(), formats: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
    editor.focus();
    let selection = *editor.selection.borrow();
    for key in [Key::C, Key::R, Key::J, Key::F, Key::L] {
        editor.fixture.key(key, Modifiers::COMMAND | Modifiers::SHIFT).settle();
    }
    assert_eq!(
        editor.host.borrow().styles,
        [TextAlign::Center, TextAlign::Right, TextAlign::JustifyLeft, TextAlign::JustifyAll, TextAlign::Left].map(StyleKey::Align)
    );
    assert_eq!((editor.text().as_str(), *editor.selection.borrow()), ("abcdefgh", selection));
}

/// An app command on an alignment chord runs where the editor has no alignment: in every form field, and on the canvas
/// of a host without it (storytold/craft-libs#11511). On the canvas of a host with it the editor takes the press.
#[trial]
fn alignment_keys_go_to_the_app_where_the_editor_has_no_alignment() {
    use craft_ui::runtime::frame::take_output;
    const APP: &str = "trial.find";
    let keys = [Key::L, Key::C, Key::R, Key::J, Key::F];
    let chords = ["L", "C", "R", "J", "F"].map(|key| Binding::parse(&format!("Cmd+Shift+{key}")).expect("the trial's chord parses"));
    let find = chords.into_iter().fold(CommandDef::new(CommandRef::new(APP), "Find", Scope::app()), CommandDef::with_default);
    let catalog = AppCatalog::new(vec![find], 1).expect("the trial's catalog is valid");
    for os in [craft_host::target::Os::Mac, craft_host::target::Os::Windows, craft_host::target::Os::Linux] {
        for mode in [EditorMode::Canvas, EditorMode::FieldLine, EditorMode::FieldLines] {
            for (no_alignment, masked) in [(false, false), (false, true), (true, false), (true, true)] {
                for key in keys {
                    let case = format!("{key:?} in {mode:?} on {os:?}, no alignment {no_alignment}, masked {masked}");
                    let host = Host { text: "abc".to_owned(), formats: true, no_alignment, ..Host::default() };
                    let mut editor = session_on(host, None, false, mode, masked);
                    editor.fixture.os(os).commands(CommandInput::new().catalog(catalog.clone()));
                    editor.focus();
                    let _ = take_output(editor.fixture.ctx());
                    editor.fixture.key(key, Modifiers::COMMAND | Modifiers::SHIFT).settle();
                    let app_runs = take_output(editor.fixture.ctx()).fired.iter().filter(|fired| fired.command.id == APP).count();
                    let aligned = editor.host.borrow().styles.len();
                    let editor_aligns = mode == EditorMode::Canvas && !no_alignment;
                    assert_eq!((aligned, app_runs), if editor_aligns { (1, 0) } else { (0, 1) }, "{case}");
                    assert_eq!(editor.text(), "abc", "{case}: the press types nothing");
                }
            }
        }
    }
}

/// Desktops send Ctrl+Shift+C as a copy, not as a key press: in a form field it still runs the app's command and leaves
/// the clipboard alone.
#[trial]
fn a_shifted_copy_runs_the_apps_command_in_a_form_field() {
    use craft_ui::runtime::frame::take_output;
    const APP: &str = "trial.pickFormat";
    let chord = Binding::parse("Cmd+Shift+C").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(CommandRef::new(APP), "Pick Format", Scope::app()).with_default(chord)], 1);
    let catalog = catalog.expect("the trial's catalog is valid");
    for mode in [EditorMode::FieldLine, EditorMode::FieldLines] {
        let mut editor = field(mode, false);
        editor.fixture.commands(CommandInput::new().catalog(catalog.clone()));
        editor.fixture.key(Key::A, Modifiers::COMMAND).settle();
        let _ = take_output(editor.fixture.ctx());
        editor.fixture.frame(vec![Event::ModifiersChanged(Modifiers::COMMAND | Modifiers::SHIFT), Event::Copy]);
        assert!(editor.fixture.copied().is_empty(), "{mode:?}: the clipboard keeps its content");
        editor.fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]).settle();
        let runs = take_output(editor.fixture.ctx()).fired.iter().filter(|fired| fired.command.id == APP).count();
        assert_eq!(runs, 1, "{mode:?}: the app's command runs");
        assert!(editor.host.borrow().styles.is_empty(), "{mode:?}: the field's host is not asked");
        assert_eq!(editor.text(), "abc", "{mode:?}");
    }
}

/// A focused editor in `mode` over "abc", `masked` or not, with the caret after the text.
fn field(mode: EditorMode, masked: bool) -> Session {
    let mut editor = session_on(Host { text: "abc".to_owned(), ..Host::default() }, None, false, mode, masked);
    editor.focus();
    editor
}

#[trial]
fn a_form_editor_commits_when_a_press_focuses_another_editor() {
    for mode in [EditorMode::FieldLine, EditorMode::FieldLines] {
        let mut editor = session_on(Host { text: "abc".to_owned(), ..Host::default() }, None, true, mode, false);
        editor.focus();
        editor.fixture.frame(vec![Event::Text("d".to_owned())]).settle();
        editor.fixture.click_at(pos2(20.0, 50.0)).settle();
        assert_eq!(*editor.ends.borrow(), [EditorEnd::Commit], "the form session ends on a press in the other editor ({mode:?})");
        assert_eq!(editor.text(), "abcd", "the committed text is kept");
    }
}

/// A field's session that a key ends in the frame a chord fires an app command ends as the key says: the chord's commit
/// of the focused draft does not turn an Escape's cancel or a Tab's move into a commit end. The chord alone commits.
#[trial]
fn a_key_that_ends_a_field_session_outranks_a_chord_fired_in_the_same_frame() {
    let save =
        CommandDef::new(CommandRef::new("trial.save"), "Save", Scope::app()).with_default(Binding::parse("Cmd+S").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![save], 1).expect("the trial's catalog is valid");
    let save_chord = || [Event::ModifiersChanged(Modifiers::COMMAND), key_press(Key::S, Modifiers::COMMAND), key_release(Key::S, Modifiers::COMMAND)];
    let cases: [(&str, Vec<Event>, EditorEnd); 3] = [
        ("the chord alone", Vec::new(), EditorEnd::Commit),
        ("Escape, then the chord", vec![key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)], EditorEnd::Cancel),
        ("Tab, then the chord", vec![key_press(Key::Tab, Modifiers::NONE), key_release(Key::Tab, Modifiers::NONE)], EditorEnd::Next),
    ];
    for (case, keys, end) in cases {
        let mut editor = session_on(Host { text: "abc".to_owned(), esc_cancels: true, ..Host::default() }, None, false, EditorMode::FieldLine, false);
        editor.fixture.commands(CommandInput::new().catalog(catalog.clone()));
        editor.focus();
        editor.fixture.frame(vec![Event::Text("d".to_owned())]).settle();
        let mut events = keys;
        events.extend(save_chord());
        editor.fixture.frame(events).frame(vec![Event::ModifiersChanged(Modifiers::NONE)]).settle();
        assert_eq!(*editor.ends.borrow(), [end], "{case}: the session ends once, as {end:?}");
    }
}

/// A one-line field ends its session on Enter (commit), Tab (next) and Shift+Tab (previous) and pastes line breaks as
/// spaces; a multi-line field takes Enter as a line break and ends on Tab; while a composition is open no key ends a
/// field's session; the canvas editor still types Tab as a tab character.
#[trial]
fn field_modes_end_on_enter_tab_and_shift_tab_but_not_while_composing() {
    let mut line = field(EditorMode::FieldLine, false);
    line.fixture.key(Key::Enter, Modifiers::NONE).settle();
    line.fixture.key(Key::Tab, Modifiers::NONE).settle();
    line.fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(*line.ends.borrow(), [EditorEnd::Commit, EditorEnd::Next, EditorEnd::Previous], "Enter, Tab and Shift+Tab end the session");
    assert_eq!(line.text(), "abc", "the keys that end the session type nothing");
    line.fixture.frame(vec![Event::Paste("d\r\ne\nf\rg".to_owned())]).settle();
    assert_eq!(line.text(), "abcd e f g", "each pasted line ending becomes one space");
    line.fixture.frame(vec![preedit("k")]).settle();
    line.fixture.key(Key::Enter, Modifiers::NONE).settle();
    line.fixture.key(Key::Tab, Modifiers::NONE).settle();
    line.fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(line.ends.borrow().len(), 3, "while composing the keys belong to the input method: {:?}", line.ends.borrow());

    let mut lines = field(EditorMode::FieldLines, false);
    lines.fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(lines.text(), "abc\n", "Enter is a line break in a multi-line field");
    assert!(lines.ends.borrow().is_empty(), "Enter does not end a multi-line field's session");
    lines.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*lines.ends.borrow(), [EditorEnd::Next], "Tab moves on from a multi-line field");
    assert_eq!(lines.text(), "abc\n", "Tab types nothing in a field");

    let mut canvas = field(EditorMode::Canvas, false);
    canvas.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(canvas.text(), "abc\t", "the canvas editor types Tab");
    assert!(canvas.ends.borrow().is_empty(), "Tab does not end a canvas session");
}

/// Off the Mac a lone Alt tap in the canvas editor refuses nothing, so the app plays no alert, and the session goes on
/// with the focus on the editor; in a form field, which holds its draft as the other fields do, the tap still alerts.
#[trial]
fn a_lone_alt_in_the_canvas_editor_plays_no_alert_but_a_form_fields_does() {
    use craft_ui::runtime::frame::take_output;
    for os in [craft_host::target::Os::Windows, craft_host::target::Os::Linux] {
        for mode in [EditorMode::Canvas, EditorMode::FieldLine, EditorMode::FieldLines] {
            let mut editor = session_on(Host { text: "abc".to_owned(), ..Host::default() }, None, false, mode, false);
            editor.fixture.os(os);
            editor.focus();
            let _ = take_output(editor.fixture.ctx());
            editor.fixture.frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
            editor.fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
            editor.fixture.settle();
            let alerted = take_output(editor.fixture.ctx()).refused;
            if mode == EditorMode::Canvas {
                assert!(!alerted, "{os:?}: a lone Alt in the canvas editor plays no alert");
                editor.fixture.type_text("d").settle();
                assert_eq!(editor.text(), "abcd", "{os:?}: the canvas editor keeps the focus after the tap");
                assert!(editor.ends.borrow().is_empty(), "{os:?}: the tap does not end the canvas session");
            } else {
                assert!(alerted, "{os:?}: a lone Alt in a {mode:?} form field still alerts");
            }
        }
    }
}

/// The canvas editor keeps Shift+Tab only for a host with its own Tab: on any other host Shift+Tab moves the focus out
/// of the editor and types nothing. A second editor beside it gives the focus somewhere to go: Tab order wraps, so the
/// only stop in a window would take the focus back.
#[trial]
fn shift_tab_leaves_a_canvas_editor_whose_host_has_no_tab_keys() {
    use craft_ui::testing::access::{focused_key, name};
    let mut editor = session_on(Host { text: "abc".to_owned(), ..Host::default() }, None, true, EditorMode::Canvas, false);
    editor.focus();
    let focused = |editor: &Session| name(editor.fixture.tree(), focused_key(editor.fixture.tree())).map(str::to_owned);
    assert_eq!(focused(&editor).as_deref(), Some("Text"), "the editor has the focus");
    editor.fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_ne!(focused(&editor).as_deref(), Some("Text"), "Shift+Tab moved the focus out of the editor");
    assert_eq!(editor.text(), "abc", "Shift+Tab typed nothing");
}

/// A host may give the editing keys its own meaning: Tab and Shift+Tab at a paragraph start are the host's and type
/// nothing, while Tab elsewhere still types; Ctrl+arrows stop where the host's word and paragraph rules say; a word
/// delete is the host's edit; Copy still offers the plain text beside the host's HTML.
#[trial]
fn a_host_takes_tab_the_word_keys_and_rich_copy() {
    let host = Host { text: "ab.cd ef\ngh".to_owned(), own_keys: true, ..Host::default() };
    let mut editor = session_on(host, None, false, EditorMode::Canvas, false);
    editor.fixture.os(craft_host::target::Os::Linux);
    editor.focus();
    let ctrl = Modifiers::COMMAND;
    let caret = |editor: &Session| editor.selection.borrow().caret;
    *editor.selection.borrow_mut() = TextSelection::caret_at(11);
    editor.fixture.settle();
    editor.fixture.key(Key::ArrowUp, ctrl).settle();
    assert_eq!(caret(&editor), 9, "Ctrl+Up goes to the host's paragraph start, not a line up");
    editor.fixture.key(Key::Tab, Modifiers::NONE).settle();
    editor.fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(editor.host.borrow().tabs, [false, true], "the host takes Tab and Shift+Tab at a paragraph start");
    assert_eq!(editor.text(), "ab.cd ef\ngh", "a Tab the host takes types nothing");

    let mut stops = Vec::new();
    for _ in 0..2 {
        editor.fixture.key(Key::ArrowLeft, ctrl).settle();
        stops.push(caret(&editor));
    }
    assert_eq!(stops, [6, 0], "the host's word stops, not the editor's punctuation stop");
    editor.fixture.key(Key::ArrowDown, ctrl).settle();
    assert_eq!(caret(&editor), 9, "Ctrl+Down goes to the host's next paragraph");
    editor.fixture.key(Key::Delete, ctrl).settle();
    assert_eq!((editor.text().as_str(), caret(&editor)), ("ab.cd ef\n", 9), "a word delete is the host's edit");

    editor.fixture.key(Key::ArrowLeft, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(editor.text(), "ab.cd ef\t\n", "Tab the host leaves types a tab");
    assert_eq!(editor.host.borrow().tabs.len(), 2);

    // The fixture's clipboard is egui's, which keeps only the text of an offer: the HTML beside it must not cost it.
    editor.fixture.key(Key::A, ctrl).settle();
    editor.fixture.frame(vec![Event::Copy]);
    assert_eq!(editor.fixture.copied().to_vec(), ["ab.cd ef\t\n".to_owned()], "Copy offers the plain text beside the host's HTML");
}

/// Off the Mac, Alt+Backspace and Alt+Delete go to a host that has them, in their place among a frame's other keys;
/// without one, and in a read-only editor, they do nothing (storytold/photocraft#28594).
#[trial]
fn a_host_takes_alt_backspace_and_alt_delete() {
    use craft_ui::testing::input::key_press;
    for (own_keys, read_only) in [(true, false), (false, false), (true, true)] {
        let host = Host { text: "ab cde".to_owned(), own_keys, read_only, ..Host::default() };
        let mut editor = session_on(host, None, false, EditorMode::Canvas, false);
        editor.fixture.os(craft_host::target::Os::Linux);
        editor.focus();
        *editor.selection.borrow_mut() = TextSelection::caret_at(3);
        editor.fixture.settle();
        let (alt, none) = (Event::ModifiersChanged(Modifiers::ALT), Event::ModifiersChanged(Modifiers::NONE));
        let deletes = [Key::Delete, Key::Backspace].map(|key| key_press(key, Modifiers::ALT));
        editor.fixture.frame([vec![alt], deletes.to_vec(), vec![none, key_press(Key::ArrowRight, Modifiers::NONE)]].concat()).settle();
        let taken = own_keys && !read_only;
        assert_eq!(editor.host.borrow().alt_deletes, if taken { vec![true, false] } else { vec![] });
        assert_eq!(editor.text(), if taken { "ab de" } else { "ab cde" }, "the delete comes before Right");
        assert_eq!(editor.selection.borrow().caret, if read_only { 3 } else { 4 });
        // The caret stays where it is, so only the text's change can report this one.
        let updates = editor.updates.get();
        editor.fixture.frame(vec![Event::ModifiersChanged(Modifiers::ALT), key_press(Key::Delete, Modifiers::ALT)]).settle();
        assert_eq!(editor.text(), if taken { "ab d" } else { "ab cde" });
        assert_eq!(editor.updates.get() > updates, taken, "the delete is reported as an Update");
    }
}

/// A masked editor puts nothing on the clipboard for Copy or Cut, and a Cut keeps the text; the same editor
/// unmasked copies the selection.
#[trial]
fn a_masked_editor_copies_and_cuts_nothing() {
    let mut plain = field(EditorMode::FieldLine, false);
    plain.fixture.key(Key::A, Modifiers::COMMAND).settle();
    plain.fixture.frame(vec![Event::Copy]);
    assert_eq!(plain.fixture.copied().to_vec(), vec!["abc".to_owned()], "an unmasked editor copies its selection");

    let mut masked = field(EditorMode::FieldLine, true);
    masked.fixture.key(Key::A, Modifiers::COMMAND).settle();
    masked.fixture.frame(vec![Event::Copy]);
    assert!(masked.fixture.copied().is_empty(), "Copy puts nothing on the clipboard: {:?}", masked.fixture.copied());
    masked.fixture.frame(vec![Event::Cut]);
    assert!(masked.fixture.copied().is_empty(), "Cut puts nothing on the clipboard: {:?}", masked.fixture.copied());
    masked.fixture.settle();
    assert_eq!(masked.text(), "abc", "Cut keeps the text");
}

/// A host that keeps only part of a paste (a field's maximum length) reports what it kept, and the caret goes after
/// the kept chars rather than after the whole paste.
#[trial]
fn the_caret_follows_the_part_of_a_paste_the_host_kept() {
    let mut editor = session_on(Host { text: "abc".to_owned(), max_chars: Some(5), ..Host::default() }, None, false, EditorMode::FieldLine, false);
    editor.focus();
    *editor.selection.borrow_mut() = TextSelection::caret_at(1);
    editor.fixture.settle();
    editor.fixture.frame(vec![Event::Paste("defgh".to_owned())]).settle();
    assert_eq!(editor.text(), "adebc", "the host keeps what fits");
    assert_eq!(*editor.selection.borrow(), TextSelection::caret_at(3), "the caret is after the kept chars");
}

/// The editor hands its host the document faces of its context when the host lays the text out: a face the host asks
/// for there becomes ready, and its family lays text out.
#[trial]
fn the_host_lays_its_text_out_in_a_document_face_it_asks_the_editor_for() {
    let editor = session_on(Host { text: "abc".to_owned(), document_face: true, ..Host::default() }, None, false, EditorMode::Canvas, false);
    let state = editor.host.borrow().face.clone();
    let Some(FaceState::Ready(face)) = state.clone() else { panic!("the face is ready once the editor settles: {state:?}") };
    let font = FontId::new(14.0, face.family());
    assert!(editor.fixture.ctx().fonts_mut(|fonts| fonts.has_glyph(&font, 'a')), "the face's family lays the text out");
}

/// A tool whose click opens a box (`opened`), and that counts the Escapes the canvas offers it as `Cancel`.
struct Leaver {
    opened: Rc<Cell<bool>>,
    cancels: usize,
}

impl CanvasTool for Leaver {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.opened.set(true);
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn key(&mut self, key: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        if *key != ToolKey::Cancel {
            return false;
        }
        self.cancels += 1;
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the leaver's form")
    }
}

/// A box a tool's click opens in the canvas body, its editor focused as it opens (a typed-text box): the first Escape
/// cancels the editor, which closes, and the next reaches the tool as `Cancel` (it leaves for Select). Each Escape
/// comes up in the frame it went down in.
#[trial]
fn after_escape_closes_a_focused_editor_in_the_canvas_body_the_next_escape_reaches_the_tool() {
    let opened = Rc::new(Cell::new(false));
    let open = Rc::new(Cell::new(false));
    let tool = Rc::new(RefCell::new(Leaver { opened: Rc::clone(&opened), cancels: 0 }));
    let (asked, shown, shown_tool) = (Rc::clone(&opened), Rc::clone(&open), Rc::clone(&tool));
    let (mut host, mut selection) = (Host::default(), TextSelection::caret_at(0));
    let mut fixture = Fixture::new(move |ui| {
        let room = Rect::from_min_size(ui.max_rect().min, vec2(400.0, 300.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
            Canvas::new("Document").show(ui, |ui, body| {
                // The box opens in the pass after the click, focused as it first shows.
                let fresh = asked.take();
                if fresh {
                    shown.set(true);
                }
                if shown.get() {
                    let rect = Rect::from_min_size(body.rect.min + vec2(20.0, 20.0), vec2(120.0, 20.0));
                    let editor = TextEditor::new("Text to place", &mut host, Bind::bound(&mut selection)).esc_commits(false);
                    let editor = if fresh { editor.request_focus(FocusRequest::Take) } else { editor };
                    if editor.show_at(ui, rect).ended == Some(EditorEnd::Cancel) {
                        shown.set(false);
                    }
                }
                if let Some(pass) = tool_pass(&body.env) {
                    let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
                }
            });
        });
        // A control after the canvas in the window's Tab order: the stop after the editor.
        let _ = Button::new("After").show(ui);
    });
    let escape = || vec![key_press(Key::Escape, Modifiers::NONE), key_release(Key::Escape, Modifiers::NONE)];
    fixture.settle();
    fixture.click_at(pos2(200.0, 200.0)).settle();
    assert!(open.get(), "the click opened the box");
    fixture.frame(escape()).settle();
    assert!(!open.get(), "the first Escape cancels the editor");
    assert_eq!(tool.borrow().cancels, 0, "the editor's Escape is not the tool's");
    fixture.frame(escape()).settle();
    assert_eq!(tool.borrow().cancels, 1, "the next Escape reaches the tool");
}

/// #15555: a session the app ends (Cmd+Enter, then the editor is not shown) on a canvas with rulers hands the focus back
/// to the canvas it came from, not to the stop before the editor (the rulers' corner, whose arrows move the zero point),
/// and the view stays where it was. Without rulers the canvas is that stop anyway.
#[trial]
fn an_ended_session_returns_the_focus_to_the_canvas_and_the_view_stays() {
    const EDITOR: craft_behavior::DocKey = craft_behavior::DocKey::new("trial.type-editor");
    use craft_ui::canvas::Rulers;
    use craft_ui::contract::Props as _;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::access::{focused_key, name};

    for rulers in [true, false] {
        let editing = Rc::new(Cell::new(false));
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let (shown_editing, shown_view) = (Rc::clone(&editing), Rc::clone(&view));
        let mut host = Host { text: "abc".to_owned(), ..Host::default() };
        let mut selection = TextSelection::caret_at(3);
        let mut zero = Point::ZERO;
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let given = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(100.0, 100.0), 1.0));
            let strips = rulers.then(|| Rulers::new("Rulers", Bind::bound(&mut zero)));
            let canvas = Canvas::new("Document").view(given).with_rulers(strips).show(ui, |ui, body| {
                if shown_editing.get() {
                    let bounds = Rect::from_min_size(body.rect.min + vec2(40.0, 40.0), vec2(200.0, 20.0));
                    drop(TextEditor::new("Text", &mut host, Bind::bound(&mut selection)).doc_key(EDITOR).show_at(ui, bounds));
                }
            });
            shown_view.set(Some(canvas.output.view.unwrap_or(given)));
        });
        fixture.room(vec2(600.0, 400.0)).settle();
        let focused = |fixture: &Fixture| name(fixture.tree(), focused_key(fixture.tree())).map(str::to_owned);
        // A press on the canvas focuses it, and the session that press starts asks for the editor's focus.
        fixture.click_at(pos2(400.0, 300.0)).settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Document"), "rulers {rulers}: the press focused the canvas");
        editing.set(true);
        fixture.settle();
        request(fixture.ctx(), FocusTarget::Doc(EDITOR));
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Text"), "rulers {rulers}: the editor took the focus");
        let before = view.get();
        editing.set(false);
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Document"), "rulers {rulers}: the focus went back to the canvas");
        assert_eq!(view.get(), before, "rulers {rulers}: the view stays");
    }
}

/// An editor shown with `returns_focus(false)` opens no focus scope: when its session ends, focus does not go back to
/// the stop that handed it over (a form field's part, which would open the field again), while the default editor
/// hands it back there.
#[trial]
fn an_editor_that_does_not_return_focus_leaves_its_opener_alone() {
    const EDITOR: craft_behavior::DocKey = craft_behavior::DocKey::new("trial.field-editor");
    const OPENER: craft_behavior::DocKey = craft_behavior::DocKey::new("trial.field-opener");
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::access::{focused_key, name};

    for returns in [true, false] {
        let editing = Rc::new(Cell::new(false));
        let shown_editing = Rc::clone(&editing);
        let mut host = Host { text: "abc".to_owned(), ..Host::default() };
        let mut selection = TextSelection::caret_at(3);
        let mut fixture = Fixture::new(move |ui| {
            drop(Button::new("Opener").doc_key(OPENER).show(ui));
            if shown_editing.get() {
                let bounds = Rect::from_min_size(ui.cursor().min, vec2(200.0, 20.0));
                drop(
                    TextEditor::new("Field", &mut host, Bind::bound(&mut selection))
                        .mode(EditorMode::FieldLine)
                        .returns_focus(returns)
                        .doc_key(EDITOR)
                        .show_at(ui, bounds),
                );
            }
            ui.add_space(30.0);
            drop(Button::new("After").show(ui));
        });
        fixture.room(vec2(400.0, 300.0)).settle();
        let focused = |fixture: &Fixture| name(fixture.tree(), focused_key(fixture.tree())).map(str::to_owned);
        request(fixture.ctx(), FocusTarget::Doc(OPENER));
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Opener"), "returns {returns}: the opener has the focus");
        editing.set(true);
        fixture.settle();
        request(fixture.ctx(), FocusTarget::Doc(EDITOR));
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Field"), "returns {returns}: the editor took the focus");
        editing.set(false);
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref() == Some("Opener"), returns, "returns {returns}: the focus went back to the opener only when asked");
    }
}

/// A canvas editor at a rect with no width (a text box at a point, before its first character) is still an editor:
/// it has its node, takes the focus, types, and draws its caret where it is not clipped away.
#[trial]
fn a_canvas_editor_at_a_zero_width_rect_keeps_its_node_focus_and_caret() {
    const EDITOR: craft_behavior::DocKey = craft_behavior::DocKey::new("trial.point-editor");
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::access::{focused_key, name};

    let host = Rc::new(RefCell::new(Host::default()));
    let shown_host = Rc::clone(&host);
    let mut selection = TextSelection::caret_at(0);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown_host.borrow_mut();
        let room = ui.available_rect_before_wrap();
        // Document (0, 0) at the room's top left, at 100 %: the box's point, where the caret stands at the text's start.
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        Canvas::new("Document").view(view).show(ui, |ui, body| {
            let point = Rect::from_min_size(body.rect.min, vec2(0.0, 20.0));
            drop(TextEditor::new("Text", &mut *host, Bind::bound(&mut selection)).doc_key(EDITOR).show_at(ui, point));
        });
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    assert!(fixture.by_label("Text").is_some(), "the editor has its node");
    request(fixture.ctx(), FocusTarget::Doc(EDITOR));
    fixture.settle();
    assert_eq!(name(fixture.tree(), focused_key(fixture.tree())), Some("Text"), "the editor takes the focus");
    fixture.type_text("a").settle();
    assert_eq!(host.borrow().text, "a", "the focused editor types");
    fixture.key(Key::Home, Modifiers::NONE).settle();
    let shapes = fixture.frame_clipped_shapes();
    let caret = shapes.iter().any(|(clip, shape)| match shape {
        egui::Shape::Path(path) => {
            path.points.len() == 2 && path.points[0].x == path.points[1].x && path.points.iter().all(|&p| clip.expand(0.5).contains(p))
        }
        _ => false,
    });
    assert!(caret, "the caret is drawn inside its clip");
}

/// A canvas editor opened at any moment draws its caret on its first frame: its blink starts with the session, not
/// in whatever phase the pass clock is in (a new text box showed no caret until the next blink).
#[trial]
fn a_new_canvas_editor_shows_its_caret_on_its_first_frame() {
    let mut hidden = Vec::new();
    for tenth in 0..24 {
        let open = Rc::new(Cell::new(false));
        let shown = Rc::clone(&open);
        let mut host = Host { text: "abcd".into(), ..Host::default() };
        let mut selection = TextSelection::caret_at(0);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                if shown.get() {
                    let rect = Rect::from_min_size(body.rect.min, vec2(40.0, 20.0));
                    drop(TextEditor::new("Text", &mut host, Bind::bound(&mut selection)).request_focus(FocusRequest::Take).show_at(ui, rect));
                }
            });
        });
        fixture.motion(craft_behavior::MotionMode::Full).room(vec2(400.0, 300.0)).settle();
        fixture.advance(f64::from(tenth) / 10.0).settle();
        open.set(true);
        fixture.settle();
        let caret = fixture.frame_clipped_shapes().iter().any(|(_, shape)| match shape {
            egui::Shape::Path(path) => path.points.len() == 2 && path.points[0].x == path.points[1].x,
            _ => false,
        });
        if !caret {
            hidden.push(tenth);
        }
    }
    assert!(hidden.is_empty(), "a new editor opened at these tenths of a second showed no caret: {hidden:?}");
}

/// An edit from outside the editor (an undo, a command setting the text) restarts the caret's blink as the editor's own
/// edits do: the caret shows on the frame after the text changes, at any moment of the blink.
#[trial]
fn an_edit_from_outside_shows_the_caret_at_once() {
    let mut hidden = Vec::new();
    for tenth in 0..24 {
        let host = Rc::new(RefCell::new(Host { text: "abcd".into(), ..Host::default() }));
        let shown_host = Rc::clone(&host);
        let mut selection = TextSelection::caret_at(0);
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown_host.borrow_mut();
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            Canvas::new("Document").view(view).show(ui, |ui, body| {
                let rect = Rect::from_min_size(body.rect.min, vec2(40.0, 20.0));
                drop(TextEditor::new("Text", &mut *host, Bind::bound(&mut selection)).request_focus(FocusRequest::Take).show_at(ui, rect));
            });
        });
        fixture.motion(craft_behavior::MotionMode::Full).room(vec2(400.0, 300.0)).settle();
        fixture.advance(f64::from(tenth) / 10.0).settle();
        host.borrow_mut().text = "abcd\nefgh".into();
        fixture.settle();
        let caret = fixture.frame_clipped_shapes().iter().any(|(_, shape)| match shape {
            egui::Shape::Path(path) => path.points.len() == 2 && path.points[0].x == path.points[1].x,
            _ => false,
        });
        if !caret {
            hidden.push(tenth);
        }
    }
    assert!(hidden.is_empty(), "the text changed from outside at these tenths of a second and showed no caret: {hidden:?}");
}

/// The screen point of document x `x` on the trial host's line: one char per document unit at 100 %.
fn at_char(session: &Session, x: f32) -> egui::Pos2 {
    let origin = session.fixture.by_label("Document").map_or(pos2(0.0, 0.0), |canvas| canvas.rect.min);
    origin + vec2(x, 10.0)
}

/// A double press on a one-letter word selects only that word, from either half of its letter (production 439401188,
/// #7413: "Take a calm" selected "Take a").
#[trial]
fn a_double_press_on_a_one_letter_word_selects_only_that_word() {
    for x in [5.2, 5.8] {
        let mut editor = session("Take a calm walk.", None);
        let at = at_char(&editor, x);
        editor.fixture.click_at(at).click_at(at).settle();
        assert_eq!(editor.selection.borrow().range(), 5..6, "a double press at {x} selects the a");
    }
}

/// After a double press selects a word, Shift-clicks extend from the whole word in either direction and keep it: before
/// it, after it, and back before it again; a click inside it keeps just the word (production 439401188).
#[trial]
fn shift_clicks_after_a_word_selection_extend_from_the_whole_word() {
    let mut editor = session("Take a calm walk.", None);
    let calm = at_char(&editor, 9.0);
    editor.fixture.click_at(calm).click_at(calm).settle();
    assert_eq!(editor.selection.borrow().range(), 7..11, "the double press selects calm");
    editor.fixture.advance(1.0).hold(Modifiers::SHIFT);
    for (x, expected) in [(2.0, 2..11), (15.0, 7..15), (1.0, 1..11), (9.0, 7..11)] {
        editor.fixture.click_at(at_char(&editor, x)).advance(1.0).settle();
        assert_eq!(editor.selection.borrow().range(), expected, "a Shift-click at {x} extends from calm");
    }
    editor.fixture.hold(Modifiers::NONE);
}

/// A key that moves the selection ends the word anchor: a Shift-click after it extends from the selection's own anchor
/// (production 439401188).
#[trial]
fn a_key_move_ends_the_word_anchor() {
    let mut editor = session("Take a calm walk.", None);
    let a = at_char(&editor, 5.2);
    editor.fixture.click_at(a).click_at(a).settle();
    assert_eq!(editor.selection.borrow().range(), 5..6, "the double press selects the a");
    editor.fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    assert_eq!(editor.selection.borrow().range(), 5..7, "Shift+Right extends by a char");
    editor.fixture.advance(1.0).hold(Modifiers::SHIFT);
    editor.fixture.click_at(at_char(&editor, 2.0)).settle();
    editor.fixture.hold(Modifiers::NONE);
    assert_eq!(editor.selection.borrow().range(), 2..5, "the Shift-click extends from the selection's anchor, not the word");
}

/// A paragraph run skips the soft line, wraps after selecting all, and drags by the selected unit.
#[trial]
fn three_quick_clicks_select_the_paragraph_in_paragraph_runs() {
    let text = "calm walks beside water\nbirds fly over hills";
    let paragraph = text.split('\n').next().unwrap().chars().count();
    let word = text.split_whitespace().next().unwrap().chars().count();
    let all = text.chars().count();
    for runs in [ClickRuns::Paragraphs, ClickRuns::Lines] {
        let mut editor =
            session_on(Host { text: text.into(), columns: Some(11), click_runs: runs, ..Host::default() }, None, false, EditorMode::Canvas, false);
        let origin = editor.fixture.by_label("Document").unwrap().rect.min;
        let at = origin + vec2(2.0, 5.0);
        let run = if runs == ClickRuns::Paragraphs { 4 } else { 5 };
        let mut caret = None;
        for click in 1..=run + 1 {
            editor.fixture.frame(vec![pointer::moved(at)]);
            editor.discard.set(true);
            editor.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
            let selected = editor.selection.borrow().range();
            match click {
                1 => {
                    assert!(selected.is_empty());
                    caret = Some(selected);
                }
                2 => assert_eq!(selected, 0..word, "the word is smaller than its laid-out line"),
                3 if runs == ClickRuns::Lines => {
                    assert_eq!(selected.start, 0);
                    assert!(word < selected.len() && selected.len() < paragraph, "the soft line is smaller than the paragraph");
                }
                3 => assert_eq!(selected, 0..paragraph, "the third click skips the soft line"),
                4 if runs == ClickRuns::Lines => assert_eq!(selected, 0..paragraph),
                click if click == run => assert_eq!(selected, 0..all, "the last unit includes both paragraphs"),
                _ => assert_eq!(Some(selected), caret, "the run restarts at the clicked caret"),
            }
        }
        if runs == ClickRuns::Paragraphs {
            editor.fixture.advance(1.0).click_at(at).click_at(at);
            editor.discard.set(true);
            editor.fixture.frame(vec![pointer::press(at)]);
            let other = origin + vec2(3.0, 35.0);
            editor.fixture.frame(vec![pointer::moved(other)]).frame(vec![pointer::release(other)]).settle();
            assert_eq!(editor.selection.borrow().range(), 0..all, "a third-press drag keeps whole paragraphs selected");
        }
    }
}

/// Host composition is adopted before input without an insertion. Pointer settlement interrupts once, platform
/// commits do not settle, and an empty commit without composition preserves the ordinary selection.
#[trial]
fn host_composition_is_adopted_and_settled_once_across_two_passes() {
    let text = "before marked after";
    let start = text.find("marked").unwrap();
    let marked = start..start + "marked".chars().count();
    let mut editor = session_on(
        Host { text: text.into(), composition: Some(EditorComposition::new(marked.clone(), Some(0..marked.len()))), ..Host::default() },
        None,
        false,
        EditorMode::Canvas,
        false,
    );
    assert_eq!(editor.text(), text);
    assert_eq!(editor.host.borrow().replacements, 0, "adoption never reinserts the marked text");
    let at = at_char(&editor, 2.0);
    editor.discard.set(true);
    editor.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    editor.fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(editor.host.borrow().settlements, 1, "the host settles only in the input-bearing pass");
    assert!(editor.host.borrow().composition.is_none());
    assert_eq!(editor.text(), text, "settlement keeps the marked text");

    for (committed, event) in [
        ("kept", Event::Ime(ImeEvent::Commit("kept".into()))),
        ("\"", Event::Ime(ImeEvent::Commit("\"".into()))),
        ("", Event::Ime(ImeEvent::Commit(String::new()))),
        ("", preedit("")),
    ] {
        let mut editor = session(text, Some(QuoteStyle::ENGLISH));
        editor.focus();
        editor.host.borrow_mut().composition = Some(EditorComposition::new(marked.clone(), None));
        editor.discard.set(true);
        editor.fixture.frame(vec![event]).settle();
        let expected: String = text.chars().take(marked.start).chain(committed.chars()).chain(text.chars().skip(marked.end)).collect();
        assert_eq!(editor.text(), expected, "a commit replaces the host's marked range even when it is empty");
        assert_eq!(editor.host.borrow().replacements, 1, "the input-bearing pass replaces once without reinserting host composition");
        assert_eq!(editor.host.borrow().settlements, 0, "a platform commit does not send an application settlement");
        assert!(editor.host.borrow().composition.is_none());
    }

    let mut editor = session(text, Some(QuoteStyle::ENGLISH));
    editor.focus();
    let selected = TextSelection::new(marked.end, marked.start).with_affinity(CaretAffinity::Upstream);
    *editor.selection.borrow_mut() = selected;
    editor.fixture.settle();
    editor.discard.set(true);
    editor.fixture.frame(vec![Event::Ime(ImeEvent::Commit(String::new()))]).settle();
    assert_eq!(editor.text(), text, "an empty commit cannot delete selected, unmarked text");
    assert_eq!(*editor.selection.borrow(), selected);
    assert_eq!(editor.host.borrow().replacements, 0);
    editor.discard.set(true);
    editor.fixture.frame(vec![Event::Ime(ImeEvent::Commit("\"".into()))]).settle();
    let quote = QuoteStyle::ENGLISH.double.0;
    let expected: String = text.chars().take(marked.start).chain(std::iter::once(quote)).chain(text.chars().skip(marked.end)).collect();
    assert_eq!(editor.text(), expected, "a commit without composition follows the typed-text smart-quote path");
    assert_eq!(editor.host.borrow().settlements, 0);

    let mut editor = session(text, None);
    editor.focus();
    editor.host.borrow_mut().composition = Some(EditorComposition::new(marked.clone(), None));
    editor.fixture.frame(Vec::new());
    let at = at_char(&editor, 2.0);
    editor.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    let request_id = editor.fixture.ime().and_then(|ime| ime.reset).expect("application settlement fences the old composition");
    editor.fixture.frame(vec![pointer::release(at)]).settle();
    editor.host.borrow_mut().composition = Some(EditorComposition::new(marked, None));
    editor.discard.set(true);
    editor.fixture.frame(vec![Event::Ime(ImeEvent::Commit(String::new()))]).settle();
    assert_eq!(editor.text(), text, "host adoption cannot lift the reset fence for a late commit");
    assert_eq!(editor.host.borrow().replacements, 0);
    editor.discard.set(true);
    editor.fixture.frame(vec![Event::ImeResetCompleted { request_id }, Event::Ime(ImeEvent::Commit(String::new()))]).settle();
    assert_eq!(editor.text(), text.replace("marked", ""), "the completion admits the adopted composition before the following empty commit");
    assert_eq!(editor.host.borrow().replacements, 1);
    assert_eq!(editor.host.borrow().settlements, 1, "platform completion does not repeat application settlement");
}

/// Replacement selection, wrap hits and line moves carry affinity through the bound selection.
#[trial]
fn a_host_replacement_and_line_navigation_keep_the_selected_side_of_a_soft_wrap() {
    let mut editor =
        session_on(Host { text: "alpha beta gamma".into(), columns: Some(6), ..Host::default() }, None, false, EditorMode::Canvas, false);
    let origin = editor.fixture.by_label("Document").unwrap().rect.min;
    editor.fixture.click_at(origin + vec2(6.0, 5.0)).settle();
    let upstream = *editor.selection.borrow();
    let upstream_caret = editor.fixture.ime().expect("the editor reports its caret").caret;
    assert_eq!(upstream.affinity, CaretAffinity::Upstream);
    editor.fixture.advance(1.0).click_at(origin + vec2(0.0, 15.0)).settle();
    let downstream = *editor.selection.borrow();
    assert_eq!(downstream.caret, upstream.caret, "both points touch the same logical offset");
    assert_ne!(downstream.affinity, upstream.affinity, "their visible carets belong to different rows");
    assert!(editor.fixture.ime().unwrap().caret.min.y > upstream_caret.min.y, "the painted caret follows the selected row");
    editor.fixture.key(Key::Home, Modifiers::NONE).settle();
    assert_eq!(*editor.selection.borrow(), downstream, "Home stays on the starting side of this row");
    editor.fixture.key(Key::End, Modifiers::NONE).settle();
    let end = *editor.selection.borrow();
    assert!(end.caret > downstream.caret);
    assert_eq!(end.affinity, upstream.affinity, "End chooses the ending side of the next wrap");
    editor.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*editor.selection.borrow(), upstream, "vertical motion returns the host's offset and affinity");

    let result =
        TextReplacement::new(upstream.caret..upstream.caret + 1, TextSelection::new(0, upstream.caret).with_affinity(CaretAffinity::Upstream));
    editor.host.borrow_mut().replacement = Some(result.clone());
    editor.discard.set(true);
    editor.fixture.type_text("z").settle();
    assert_eq!(*editor.selection.borrow(), result.selection, "the host owns the post-edit selection, independently of the inserted range");
}

/// The strongest alpha of the filled polygons (meshes) the latest frame painted: the editor's selection.
fn selection_alpha(editor: &mut Session) -> u8 {
    editor
        .fixture
        .frame_clipped_shapes()
        .iter()
        .filter_map(|(_, shape)| match shape {
            egui::Shape::Mesh(mesh) => mesh.vertices.iter().map(|vertex| vertex.color.a()).max(),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// By default the selection is filled in the theme's text selection colour as it is; an app that asks for
/// `EditorSelectionFill::ReadThrough` fills it fainter, so the host's letters read through it.
#[trial]
fn the_selection_fill_is_the_token_unless_the_app_asks_it_to_read_through() {
    use craft_text::ui::editor::EditorSelectionFill;
    let host = Host { text: "abcd".to_owned(), selection_boxes: true, ..Host::default() };
    let mut editor = session_on(host, None, false, EditorMode::Canvas, false);
    editor.focus();
    *editor.selection.borrow_mut() = TextSelection::new(0, 4);
    editor.fixture.settle();
    let token = selection_alpha(&mut editor);
    assert!(token > 0, "the selection is filled");
    editor.fixture.root_value(EditorSelectionFill::ReadThrough).settle();
    let read_through = selection_alpha(&mut editor);
    assert!(read_through > 0, "the read-through selection is filled too");
    assert!(read_through < token, "the read-through fill is fainter than the token: {read_through} vs {token}");
}
