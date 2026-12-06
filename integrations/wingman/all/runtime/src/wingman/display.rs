//! Presentation controls do not mutate model settings, pending actions, or provider messages.
use super::{Composer, Thread, ToolDetail, Wingman};
use crate::Labels;
use egui::{Button, Event, Id, Key, Ui};

/// Keep wire text intact for replay; duplicated leading model tags are presentation only.
pub(super) fn assistant_parts<'a>(thinking: &'a str, content: &'a str, finished: bool) -> (&'a str, &'a str) {
    let (tagged, answer) = super::transcript::assistant_parts("", content, finished);
    if thinking.is_empty() { (tagged, answer) } else { (thinking, answer) }
}

impl Thread {
    pub(super) fn assistant_line(
        &mut self,
        speaker: &'static str,
        thinking: &str,
        content: &str,
        finished: bool,
        views: super::message_view::ReplyViews,
    ) {
        let (thinking, answer) = assistant_parts(thinking, content, finished);
        if !thinking.is_empty() {
            self.line_with_view("Thinking", thinking.to_owned(), views.thinking);
        }
        if !answer.is_empty() {
            self.line_with_view(speaker, answer.to_owned(), views.answer);
        }
    }
}

impl ToolDetail {
    pub(super) fn show(&mut self, ui: &mut Ui, lang: impl Labels, speaker: &str, caption: &str, default_open: bool) {
        let mut open = self.expanded.unwrap_or(default_open);
        let disclosure = if open { "▾" } else { "▸" };
        let header = ui.add(Button::new(format!("{disclosure} {speaker} · {caption}")).frame(false).wrap());
        if header.clicked() {
            open = !open;
            self.expanded = Some(open);
        }
        ui.ctx().accesskit_node_builder(header.id, |node| node.set_expanded(open));
        if open {
            if ui.small_button(lang.tr("Copy")).clicked() {
                ui.ctx().copy_text(self.text.clone());
            }
            ui.monospace(&self.text);
        }
    }
}

impl<S: Default> Wingman<S> {
    fn reset_disclosures(&mut self) {
        for thread in std::iter::once(&mut self.thread).chain(&mut self.archives) {
            for detail in thread.log.iter_mut().filter_map(|line| line.detail.as_mut()) {
                detail.expanded = None;
            }
        }
    }

    pub(super) fn transcript_controls(&mut self, ui: &mut Ui, lang: impl Labels) -> Id {
        ui.horizontal_wrapped(|ui| {
            let tools =
                ui.checkbox(&mut self.show_tools, lang.tr("Tool details")).on_hover_text(lang.tr("Expand or collapse all tool results (Ctrl+O)"));
            if tools.changed() {
                self.reset_disclosures();
            }
            let thinking = ui
                .checkbox(&mut self.show_thinking, lang.tr("Thinking blocks"))
                .on_hover_text(lang.tr("Show or hide provider thinking in the transcript (Ctrl+T)"));
            for (widget, shortcut) in [(&tools, "Ctrl+O"), (&thinking, "Ctrl+T")] {
                ui.ctx().accesskit_node_builder(widget.id, |node| {
                    node.set_keyboard_shortcut(shortcut);
                    node.set_live(egui::accesskit::Live::Polite);
                });
            }
            super::context_meter::show(ui, lang, self);
            tools.id
        })
        .inner
    }

    pub fn transcript_shortcuts(&mut self, available: bool, ui: &Ui) {
        if !ui.input(|i| i.key_pressed(Key::O) || i.key_pressed(Key::T)) || !available || egui::Popup::is_any_open(ui.ctx()) {
            return;
        }
        let Some(id) = ui.memory(|m| m.focused()) else { return };
        if id != Composer::id() && (ui.ctx().text_edit_focused() || !dock_owns_focus(ui, id)) {
            return;
        }
        ui.input_mut(|i| {
            i.events.retain(|e| {
                let Event::Key { key: key @ (Key::O | Key::T), pressed: true, repeat, modifiers, .. } = e else { return true };
                if !modifiers.ctrl || modifiers.alt || modifiers.shift || modifiers.mac_cmd {
                    return true;
                }
                if !repeat {
                    if *key == Key::O {
                        self.show_tools = !self.show_tools;
                        self.reset_disclosures();
                    } else {
                        self.show_thinking = !self.show_thinking;
                    }
                }
                false
            });
        });
    }
}

// Follow widget ownership, not pointer location: the sheet and adjacent panes keep their shortcuts.
pub fn dock_owns_focus(ui: &Ui, mut id: egui::Id) -> bool {
    for _ in 0..64 {
        if id == ui.unique_id() {
            return true;
        }
        let Some(widget) = ui.ctx().widget_rect_last_pass(id) else { break };
        if widget.parent_id == id {
            break;
        }
        id = widget.parent_id;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::assistant_parts;
    #[test]
    fn only_leading_model_tags_separate_a_thought_from_the_answer() {
        assert_eq!(assistant_parts("", "  <think>work</think>\nResult", true), ("work", "Result"));
        assert_eq!(assistant_parts("", "<think>unfinished", true), ("unfinished", ""));
        assert_eq!(assistant_parts("separate", "<think>same thing</think>result", true), ("separate", "result"));
        let code = "```\n<think>not a model directive</think>\n```";
        assert_eq!(assistant_parts("", code, true), ("", code));
        assert_eq!(assistant_parts("", "<thi", false), ("", ""));
        assert_eq!(assistant_parts("", "<thi", true), ("", "<thi"));
    }
}
