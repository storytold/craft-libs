use std::ops::Range;

use egui::{
    Key, Modifiers, TextEdit,
    text::{CCursor, CCursorRange},
};

use super::Host;
use crate::Labels;
/// Format the original text, not normalized addresses: selection, copying and caret offsets
/// must continue to refer to exactly what the user typed.
pub(super) fn reference_layout(ui: &egui::Ui, text: &str, spans: impl IntoIterator<Item = Range<usize>>) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let plain = egui::TextFormat::simple(font.clone(), ui.visuals().text_color());
    let color = ui.visuals().hyperlink_color;
    let reference = egui::TextFormat { underline: egui::Stroke::new(1.0, color), ..egui::TextFormat::simple(font, color) };
    let mut job = egui::text::LayoutJob { keep_trailing_whitespace: true, ..Default::default() };
    let mut last = 0;
    for range in spans {
        if last < range.start {
            job.append(&text[last..range.start], 0.0, plain.clone());
        }
        job.append(&text[range.clone()], 0.0, reference.clone());
        last = range.end;
    }
    job.append(&text[last..], 0.0, plain);
    job
}

#[derive(Default)]
pub struct Composer {
    pub text: String,
    pristine_after_submit: bool,
    focus_requested: bool,
    picker: Option<Picker>,
    no_matches: Option<Completion>,
    dismissed: Option<Completion>,
    ime_active: bool,
    menu_rect: Option<egui::Rect>,
    pub(super) selected_row: Option<egui::Id>,
}

#[derive(PartialEq, Eq, Clone)]
pub struct Completion {
    /// Byte range of the entire word, not just the typed prefix before the insertion point.
    pub span: Range<usize>,
    pub prefix: String,
    /// Identity and revision invalidate suggestions after a rename, hide, or workbook switch.
    pub context: Option<(u64, u64)>,
}

struct Picker {
    query: Completion,
    matches: Vec<String>,
    selected: usize,
}

impl Composer {
    pub(super) fn reset_focus(&mut self) {
        self.picker = None;
        self.selected_row = None;
        self.menu_rect = None;
        self.ime_active = false;
        self.request_focus();
    }
    pub(super) fn focused(&self, ctx: &egui::Context) -> bool {
        [Some(Self::id()), self.selected_row].into_iter().flatten().any(|id| ctx.memory(|m| m.has_focus(id)))
    }
    pub fn id() -> egui::Id {
        egui::Id::unique("craft.wingman.composer")
    }

    pub fn request_focus(&mut self) {
        self.focus_requested = true;
    }

    pub(super) fn submitted(&mut self, ctx: &egui::Context) {
        // A sent message belongs to the transcript; it is not the predecessor of the next draft.
        if let Some(mut state) = TextEdit::load_state(ctx, Self::id()) {
            state.clear_undoer();
            TextEdit::store_state(ctx, Self::id(), state);
        }
        self.pristine_after_submit = true;
    }

    pub fn document_owns_undo(&self) -> bool {
        self.pristine_after_submit && self.text.is_empty() && !self.ime_active
    }

    pub(super) fn take_draft(&mut self) -> Option<String> {
        if self.text.trim().is_empty() {
            return None;
        }
        self.dismissed = None;
        self.no_matches = None;
        self.picker = None;
        self.menu_rect = None;
        self.request_focus();
        Some(std::mem::take(&mut self.text))
    }

    fn refresh<S: Default>(&mut self, cursor: Option<CCursorRange>, app: &impl Host<S>) {
        let query = cursor
            .filter(|c| c.is_empty())
            .and_then(|c| app.completion(&self.text, self.text.char_indices().nth(c.primary.index.into()).map_or(self.text.len(), |(at, _)| at)));
        if query != self.dismissed {
            self.dismissed = None;
        }
        let Some(query) = query.filter(|q| self.dismissed.as_ref() != Some(q)) else {
            self.picker = None;
            return;
        };
        if self.no_matches.as_ref() == Some(&query) {
            self.picker = None;
            return;
        }
        if self.picker.as_ref().is_some_and(|p| p.query == query) {
            return;
        }
        let matches = app.candidates(&query);
        if matches.is_empty() {
            self.no_matches = Some(query);
            self.picker = None;
        } else {
            self.no_matches = None;
            self.picker = Some(Picker { query, matches, selected: 0 });
        }
    }

    fn accept(&mut self, ui: &egui::Ui, index: usize) {
        let Some(p) = self.picker.take() else { return };
        let Some(name) = p.matches.get(index) else { return };
        let end = p.query.span.end;
        let tail = &self.text[end..];
        let sheet = p.query.context.is_some();
        let insert_space = !sheet && !tail.starts_with(char::is_whitespace);
        let before_chars = self.text[..p.query.span.start].chars().count();
        let advance_over_space = usize::from(!sheet && !insert_space);
        let replacement = if insert_space { format!("{name} ") } else { name.to_owned() };
        self.text.replace_range(p.query.span, &replacement);
        let caret = before_chars + replacement.chars().count() + advance_over_space;
        let mut state = TextEdit::load_state(ui.ctx(), Self::id()).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
        state.store(ui.ctx(), Self::id());
        ui.memory_mut(|m| m.request_focus(Self::id()));
        self.dismissed = None;
        self.menu_rect = None;
        ui.ctx().request_repaint();
    }

    fn keys(&mut self, ui: &egui::Ui, focused: bool, on_row: bool) -> ComposerKey {
        if !focused {
            self.ime_active = false;
            return ComposerKey::None;
        }
        // Enter belongs to the IME while a preedit is live, including its final commit frame.
        let had_preedit = self.ime_active;
        let ime_frame = ui.input(|input| {
            let mut touched = false;
            for e in &input.events {
                if let egui::Event::Ime(ev) = e {
                    touched = true;
                    match ev {
                        egui::ImeEvent::Preedit { text, .. } => self.ime_active = !text.is_empty(),
                        egui::ImeEvent::Commit(_) => self.ime_active = false,
                        _ => {}
                    }
                }
            }
            touched
        });
        if ime_frame || had_preedit || self.ime_active {
            return ComposerKey::None;
        }
        ui.input_mut(|input| {
            // Require an unmodified key. In particular, Shift+Enter is a newline and Shift+Tab
            // can always leave the composer.
            let consume = |i: &mut egui::InputState, key| {
                let mut first = false;
                i.events.retain(|event| {
                    if let egui::Event::Key { key: k, modifiers, repeat, pressed: true, .. } = event
                        && *k == key
                        && modifiers.is_none()
                    {
                        first |= !*repeat || matches!(key, Key::ArrowDown | Key::ArrowUp);
                        return false;
                    }
                    true
                });
                first
            };
            if let Some(p) = self.picker.as_mut() {
                if input.consume_key(Modifiers::SHIFT, Key::Tab) {
                    self.dismissed = Some(p.query.clone());
                    self.picker = None;
                    return ComposerKey::PreviousFocus;
                }
                if consume(input, Key::Escape) {
                    self.dismissed = Some(p.query.clone());
                    self.picker = None;
                    return ComposerKey::EditorFocus;
                } else if consume(input, Key::ArrowDown) {
                    p.selected = (p.selected + 1) % p.matches.len();
                    return ComposerKey::RowFocus;
                } else if consume(input, Key::ArrowUp) {
                    p.selected = (p.selected + p.matches.len() - 1) % p.matches.len();
                    return ComposerKey::RowFocus;
                } else if consume(input, Key::Tab) {
                    if on_row {
                        self.dismissed = Some(p.query.clone());
                        self.picker = None;
                        return ComposerKey::NextFocus;
                    }
                    return ComposerKey::Accept;
                }
            }
            if consume(input, Key::Enter) { ComposerKey::Enter } else { ComposerKey::None }
        })
    }

    /// The caller handles slash actions locally before starting a provider turn.
    pub fn show<S: Default>(&mut self, ui: &mut egui::Ui, enabled: bool, lang: impl Labels, app: &impl Host<S>) -> Option<String> {
        let id = Self::id();
        if std::mem::take(&mut self.focus_requested) && enabled {
            ui.memory_mut(|m| m.request_focus(id));
        }
        let mut on_row = self.selected_row.is_some_and(|row| ui.memory(|m| m.has_focus(row)));
        if on_row && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::Text(_) | egui::Event::Ime(_)))) {
            ui.memory_mut(|m| m.request_focus(id));
            on_row = false;
        }
        let focused = on_row || ui.memory(|m| m.has_focus(id));
        let key = self.keys(ui, focused && enabled, on_row);
        if matches!(key, ComposerKey::EditorFocus | ComposerKey::PreviousFocus | ComposerKey::NextFocus) {
            ui.memory_mut(|m| {
                m.request_focus(id);
                match key {
                    ComposerKey::PreviousFocus => m.move_focus(egui::FocusDirection::Previous),
                    ComposerKey::NextFocus => m.move_focus(egui::FocusDirection::Next),
                    _ => {}
                }
            });
        }
        let label = ui.label(lang.tr("Message"));
        let width = ui.available_width();
        let field = egui::ScrollArea::vertical()
            .id_salt(id.with("lines"))
            .max_height(ui.spacing().interact_size.y * 5.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                TextEdit::multiline(&mut self.text)
                    .id(id)
                    .layouter(&mut |ui, buf, wrap| {
                        let text = buf.as_str();
                        let mut job = reference_layout(ui, text, app.mention_spans(text));
                        job.wrap.max_width = wrap;
                        ui.fonts_mut(|f| f.layout_job(job))
                    })
                    .interactive(enabled)
                    .char_limit(65_536)
                    .hint_text(lang.tr("Type @ to attach context or / for commands"))
                    .desired_width(width)
                    .desired_rows(3)
                    .event_filter(egui::EventFilter {
                        tab: self.picker.is_some(),
                        escape: self.picker.is_some(),
                        horizontal_arrows: true,
                        vertical_arrows: true,
                    })
                    .return_key(Some(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)))
                    .show(ui)
            })
            .inner;
        let response = field.response.response.labelled_by(label.id);
        if response.changed() || !self.text.is_empty() {
            self.pristine_after_submit = false;
        }
        let over_menu = self.menu_rect.is_some_and(|rect| ui.rect_contains_pointer(rect));
        let finishing_click = self.menu_rect.is_some() && ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
        let cursor = field.cursor_range.or_else(|| field.state.cursor.char_range());
        if enabled && (response.has_focus() || over_menu || on_row || finishing_click) {
            self.refresh(cursor, app);
        } else {
            self.picker = None;
        }
        let mut submit = false;
        if let Some(p) = &self.picker {
            let exact = p.matches.get(p.selected).is_some_and(|s| self.text.get(p.query.span.clone()) == Some(s.as_str()));
            if key == ComposerKey::Accept || key == ComposerKey::Enter && (on_row || !exact || p.query.prefix == "/mode") {
                self.accept(ui, p.selected);
            } else if key == ComposerKey::Enter {
                submit = true;
            }
        } else if key == ComposerKey::Enter {
            submit = true;
        }
        self.menu(ui, lang, key == ComposerKey::RowFocus, app);
        if response.has_focus() {
            // egui chooses Tab's focus target at the beginning of the *next* frame, so publish
            // the filter after processing this frame's typed '@', rather than a frame later.
            let picking = self.picker.is_some();
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, egui::EventFilter { tab: picking, escape: picking, horizontal_arrows: true, vertical_arrows: true })
            });
        }
        if submit { self.take_draft() } else { None }
    }

    fn menu<S: Default>(&mut self, ui: &mut egui::Ui, lang: impl Labels, move_focus: bool, app: &impl Host<S>) {
        self.selected_row = None;
        let Some(p) = &self.picker else {
            self.menu_rect = None;
            return;
        };
        let mut clicked = None;
        let area =
            egui::ScrollArea::vertical().id_salt(Self::id().with("suggestions")).max_height(ui.spacing().interact_size.y * 4.0).show(ui, |ui| {
                for (i, name) in p.matches.iter().enumerate() {
                    let label = app.hint(name);
                    let row = ui.selectable_label(p.selected == i, format!("{name}   {}", lang.tr(label)));
                    if row.clicked() {
                        clicked = Some(i);
                    }
                    if p.selected == i {
                        self.selected_row = Some(row.id);
                        if move_focus {
                            row.request_focus();
                            row.scroll_to_me(None);
                        }
                        if row.has_focus() {
                            ui.memory_mut(|m| {
                                m.set_focus_lock_filter(
                                    row.id,
                                    egui::EventFilter { tab: true, escape: true, horizontal_arrows: false, vertical_arrows: true },
                                )
                            });
                        }
                        ui.ctx().accesskit_node_builder(Self::id(), |n| {
                            n.set_active_descendant(row.id.accesskit_id());
                            n.set_expanded(true);
                        });
                    }
                }
            });
        self.menu_rect = Some(area.inner_rect);
        if let Some(i) = clicked {
            self.accept(ui, i);
        }
    }
}

#[derive(PartialEq, Eq)]
enum ComposerKey {
    None,
    Enter,
    Accept,
    EditorFocus,
    RowFocus,
    NextFocus,
    PreviousFocus,
}

fn completions<'a>(text: &str, cursor: usize, refs: &'a [&str]) -> Option<(usize, Vec<&'a str>)> {
    let before = text.get(..cursor)?;
    if before.starts_with('/') {
        const COMMANDS: &[&str] = &["/help", "/new", "/clear", "/compact", "/settings", "/mode chat", "/mode read", "/mode write", "/mode mcp"];
        let choices: Vec<_> = COMMANDS.iter().copied().filter(|v| v.starts_with(before)).collect();
        return (!choices.is_empty()).then_some((0, choices));
    }
    let mut start = None;
    super::references::tokens(before, |token| {
        if token.end == cursor {
            start = Some(token.start);
        }
    });
    let start = start?;
    let prefix = &before[start + 1..];
    let choices: Vec<_> = refs
        .iter()
        .copied()
        .filter(|r| r.trim_start_matches('@') == prefix)
        .chain(refs.iter().copied().filter(|r| r.trim_start_matches('@') != prefix && r.trim_start_matches('@').starts_with(prefix)))
        .take(12)
        .collect();
    (!choices.is_empty()).then_some((start, choices))
}

fn completion_end(text: &str, cursor: usize, slash: bool) -> usize {
    cursor
        + text[cursor..]
            .find(|c: char| if slash { matches!(c, '\r' | '\n') } else { !c.is_alphanumeric() && !matches!(c, '_' | '-') })
            .unwrap_or(text.len() - cursor)
}

pub(super) fn query(text: &str, cursor: usize, refs: &[&str]) -> Option<Completion> {
    let (start, _) = completions(text, cursor, refs)?;
    let slash = text[start..].starts_with('/');
    Some(Completion { span: start..completion_end(text, cursor, slash), prefix: text[start..cursor].to_owned(), context: None })
}
pub(super) fn choices(q: &Completion, refs: &[&str]) -> Vec<String> {
    completions(&q.prefix, q.prefix.len(), refs)
        .map(|(_, opts)| {
            opts.into_iter().map(|v| if v.starts_with('/') { v.to_owned() } else { format!("@{}", v.trim_start_matches('@')) }).collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_respects_prose_boundaries_and_existing_command_arguments() {
        let choices = ["documentary", "document"];
        for text in ["help+@doc", "user@doc", "\\@doc", "`@doc", "```rs\n@doc", "~~~\n@doc"] {
            assert!(completions(text, text.len(), &choices).is_none(), "{text}");
        }
        assert_eq!(completions("(@document", 10, &choices).unwrap().1, ["document", "documentary"]);
        let escaped = r"\` see @doc";
        assert!(completions(escaped, escaped.len(), &choices).is_some());
        let mut draft = String::from("/mode write");
        draft.replace_range(..completion_end(&draft, 3, true), "/mode read");
        assert_eq!(draft, "/mode read");
        let mut prose = String::from("See @documen later.");
        prose.replace_range(4..completion_end(&prose, 7, false), "@document");
        assert_eq!(prose, "See @document later.");
    }
}
