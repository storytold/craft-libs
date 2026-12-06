use super::{AgentKey, Approval, Host, Mode, ToolRounds, Wingman, provider};
use crate::Labels;
use egui::{Align, Button, Layout, ScrollArea, Ui};
pub(super) fn option<T: PartialEq>(ui: &mut Ui, selected: &mut T, value: T, label: impl Into<egui::WidgetText>) -> egui::Response {
    let response = ui.selectable_value(selected, value, label.into());
    if response.clicked() {
        ui.close();
    }
    response
}

fn picker(ui: &mut Ui, current: impl std::fmt::Display, options: impl FnOnce(&mut Ui)) -> egui::Response {
    egui::containers::menu::MenuButton::from_button(Button::new(format!("{current} ▾")).truncate()).ui(ui, options).0
}

fn context_picker(ui: &mut Ui, l: impl Labels, agent: &mut provider::Agent) {
    let label = ui.label(l.tr("Context limit"));
    let auto = format!("{} · {}", l.tr(if agent.known_context().is_some() { "Automatic" } else { "Local estimate" }), agent.default_context());
    picker(ui,agent.context_choice.map_or_else(|| auto.clone(), |n| n.to_string()),|ui| {
            option(ui,&mut agent.context_choice, None, auto);
            for n in agent.context_choices() {
                option(ui,&mut agent.context_choice, Some(n), n.to_string());
            }
        }).labelled_by(label.id)
        .on_hover_text(l.tr("Token budget for conversation and reply. This changes when Wingman compacts history, not the model server's capacity. Set context_window in wingman.json for a persistent limit."));
}

impl<S: Default> Wingman<S> {
    fn header(&mut self, ui: &mut Ui, l: impl Labels) -> bool {
        let mut close = false;
        let actions = |ui: &mut Ui| {
            if ui.button(l.tr("Close")).clicked() {
                close = true;
            }
            if ui.button(l.tr("New")).on_hover_text(l.tr("Keep this thread and start another")).clicked() {
                self.fresh();
            }
            self.thread_menu(ui, l);
        };
        if ui.available_width() < 245.0 {
            ui.heading(l.tr("Wingman"));
            ui.horizontal_wrapped(actions);
        } else {
            ui.horizontal(|ui| {
                ui.heading(l.tr("Wingman"));
                ui.with_layout(Layout::right_to_left(Align::Center), actions);
            });
        }
        close
    }

    pub fn show(&mut self, ui: &mut Ui, host: &mut impl Host<S>) -> bool {
        self.show_localized(ui, host, crate::i18n::Language)
    }

    pub fn show_localized(&mut self, ui: &mut Ui, app: &mut impl Host<S>, l: impl Labels) -> bool {
        if !self.loaded {
            self.reload();
        }
        self.tick(app, ui.ctx());
        self.transcript_shortcuts(app.shortcuts_available(), ui);
        if self.header(ui, l) {
            self.close();
            return true;
        }
        ui.separator();
        let display_focus = self.transcript_controls(ui, l);
        let composing = self.turn.is_none();
        if !self.agents.is_empty() {
            let available = ui.available_height();
            // Keep Send fixed while focus moves between the draft and its suggestions.
            if composing {
                egui::Panel::bottom("wingman_send").frame(egui::Frame::NONE).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(self.discovery.is_none() && !self.composer.text.trim().is_empty(), Button::new(l.tr("Send"))).clicked() {
                            self.send(app, ui.ctx());
                        }
                        ui.weak(l.tr("Shift+Enter for a new line"));
                    });
                });
            }
            egui::Panel::bottom("wingman_input").frame(egui::Frame::NONE).max_size((available * 0.6).max(72.)).show(ui, |ui| {
                ScrollArea::vertical().id_salt("wingman_input_scroll").auto_shrink([false, true]).show(ui, |ui| self.input(app, ui, l));
            });
        }
        if composing && self.turn.is_some() {
            ui.memory_mut(|m| m.request_focus(display_focus));
        }
        ScrollArea::vertical().id_salt("wingman_settings_scroll").max_height((ui.available_height() * 0.7).max(72.)).show(ui, |ui| {
            self.settings(ui, l, app.physical_input());
            if !app.guide(ui, l) {
                self.guide(ui, l, app);
            }
            if let Some(t) = self.turn.as_ref().filter(|t| t.agent.supports_tools && self.mode != Mode::Chat) {
                let (tab, group) = app.location(&t.state).unwrap_or((&t.section, None));
                let path = group.map_or_else(|| l.tr(tab).to_owned(), |g| format!("{} › {}", l.tr(tab), l.tr(g)));
                ui.weak(format!("{}: {path}", l.tr("Agent ribbon")));
            }
        });
        if !self.note.is_empty() {
            status(ui, &self.note);
        }
        if self.agents.is_empty() {
            ui.separator();
            ui.label(l.tr("Choose a provider and model in wingman.json, then reload. For discovery-only servers, choose Find models."));
            return false;
        }
        ui.separator();
        ScrollArea::vertical().id_salt("wingman_transcript").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            if self.thread.log.is_empty() {
                ui.label(l.tr("What would you like to do with this document?"));
                ui.weak(l.tr("Type @ to attach context or / for panel commands."));
            }
            for line in &mut self.thread.log {
                if line.speaker == "Thinking" && !self.show_thinking {
                    continue;
                }
                ui.push_id(line.view.id, |ui| {
                    if let Some(detail) = &mut line.detail {
                        detail.show(ui, l, l.tr(line.speaker), &line.text, self.show_tools);
                    } else {
                        ui.horizontal(|ui| {
                            ui.strong(l.tr(line.speaker));
                            if ui.small_button(l.tr("Copy")).clicked() {
                                ui.ctx().copy_text(line.text.clone());
                            }
                            if line.speaker == "You"
                                && self.turn.is_none()
                                && self.composer.text.is_empty()
                                && ui.small_button(l.tr("Use as draft")).clicked()
                            {
                                self.composer.text.clone_from(&line.text);
                                self.composer.request_focus();
                            }
                        });
                        let spans = line.references.get_or_insert_with(|| {
                            if matches!(line.speaker, "You" | "Assistant") && line.text.contains('@') {
                                app.mention_spans(&line.text)
                            } else {
                                Vec::new()
                            }
                        });
                        message(ui, l, &line.text, true, spans, &mut line.view, app);
                    }
                    ui.separator();
                });
            }
            if let Some(t) = &mut self.turn {
                let (thinking, answer) = super::display::assistant_parts(&t.thinking, &t.partial, false);
                if self.show_thinking && !thinking.is_empty() {
                    ui.strong(l.tr("Thinking"));
                    ui.push_id(t.live_views.thinking.id, |ui| message(ui, l, thinking, false, &[], &mut t.live_views.thinking, app));
                }
                if !answer.is_empty() {
                    ui.push_id(t.live_views.answer.id, |ui| message(ui, l, answer, false, &[], &mut t.live_views.answer, app));
                }
            }
        });
        false
    }

    fn thread_menu(&mut self, ui: &mut Ui, l: impl Labels) {
        let mut restore = None;
        let current = self.agents.get(self.selected).map(AgentKey::from);
        ui.menu_button(l.tr("Threads"), |ui| {
            let mut listed = false;
            for (i, thread) in self.archives.iter().enumerate().filter(|(_, t)| t.owner == current) {
                listed = true;
                if ui.button(&thread.title).clicked() {
                    restore = Some(i);
                    ui.close();
                }
            }
            if !listed {
                ui.weak(l.tr("No earlier threads for this agent."));
            }
        });
        if let Some(thread) = restore.and_then(|i| self.archives.remove(i)) {
            self.fresh();
            self.thread = thread;
        }
    }

    fn settings(&mut self, ui: &mut Ui, l: impl Labels, physical: bool) {
        let busy = self.turn.is_some() || self.discovery.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            if !self.agents.is_empty() {
                let mut index = self.selected;
                let label = ui.label(l.tr("Agent"));
                picker(ui, &self.agents[index].name, |ui| {
                    for (i, a) in self.agents.iter().enumerate() {
                        option(ui, &mut index, i, &a.name).on_hover_text(format!("{} · {}", a.provider, a.model));
                    }
                })
                .labelled_by(label.id);
                if index != self.selected {
                    self.fresh();
                    self.selected = index;
                    self.mode = Mode::initial(self.agents.get(index));
                }
                if let Some(a) = self.agents.get_mut(self.selected) {
                    ui.weak(format!("{} · {}", a.model, a.endpoint));
                    if !a.is_loopback {
                        ui.label(l.tr("Remote provider: messages and attached document data are sent to this endpoint."));
                    }
                    let mut mode = self.mode;
                    let supports_tools = a.supports_tools;
                    let mut access = |ui: &mut Ui| {
                        let label = ui.label(l.tr("Access"));
                        if supports_tools {
                            let selected = l.tr(mode.label());
                            picker(ui, selected, |ui| {
                                for m in [Mode::Chat, Mode::Read, Mode::Edit, Mode::Mcp] {
                                    option(ui, &mut mode, m, l.tr(m.label()));
                                }
                            })
                            .labelled_by(label.id);
                        } else {
                            ui.weak(l.tr("Chat only")).on_hover_text(l.tr("Text only · explicitly attached context is available"));
                        }
                    };
                    if ui.available_width() >= 495.0 {
                        ui.columns(3, |col| {
                            access(&mut col[0]);
                            a.thinking.picker(&mut col[1], l);
                            context_picker(&mut col[2], l, a);
                        });
                    } else if ui.available_width() >= 310.0 {
                        ui.columns(2, |col| {
                            access(&mut col[0]);
                            a.thinking.picker(&mut col[1], l);
                        });
                        context_picker(ui, l, a);
                    } else {
                        access(ui);
                        a.thinking.picker(ui, l);
                        context_picker(ui, l, a);
                    }
                    if supports_tools {
                        self.change_mode(mode);
                        self.turn_controls(ui, l, physical);
                        if self.mode == Mode::Mcp {
                            self.mcp.ui(ui, l, physical);
                        }
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button(l.tr("Open JSON")).clicked() {
                    self.note = match provider::open_config() {
                        Ok(()) => l.tr("Save the JSON, then choose Reload.").into(),
                        Err(e) => e,
                    };
                }
                if ui.button(l.tr("Reload")).clicked() {
                    self.reload();
                }
                if ui.button(l.tr("Find models")).clicked() {
                    match provider::discover(ui.ctx().clone()) {
                        Ok(d) => {
                            self.discovery = Some(d);
                            self.note.clear();
                        }
                        Err(e) => self.note = e,
                    }
                }
            });
        });
        if self.discovery.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.tr("Finding models…"));
                if ui.button(l.tr("Cancel")).clicked() {
                    self.discovery = None;
                }
            });
        }
    }

    fn turn_controls(&mut self, ui: &mut Ui, l: impl Labels, physical: bool) {
        let rounds = |ui: &mut Ui, budget: &mut ToolRounds| {
            let label = ui.label(l.tr("Tool rounds"));
            let caption = |n: Option<usize>| n.map_or_else(|| l.tr("Unlimited").to_owned(), |n| n.to_string());
            picker(ui, caption(budget.0), |ui| {
                for n in [Some(4), Some(8), Some(12), Some(24), Some(48), Some(96), None] {
                    option(ui, budget, ToolRounds(n), caption(n));
                }
            })
            .labelled_by(label.id)
            .on_hover_text(l.tr("Finite limits reserve the last round for an answer. Unlimited runs until the model finishes or you stop it."));
        };
        let may_change_approval = physical && self.mode.writes();
        let approvals = |ui: &mut Ui, approval: &mut Approval| {
            let label = ui.label(l.tr("Approval"));
            let mut choice = *approval;
            ui.add_enabled_ui(may_change_approval, |ui| {
                    picker(ui,l.tr(choice.label()),|ui| {
                            for value in [Approval::Ask, Approval::AlwaysAllow] {
                                option(ui,&mut choice, value, l.tr(value.label()));
                            }
                        }).labelled_by(label.id)
                        .on_hover_text(l.tr(
                            "Always allow skips confirmations for edits and connected MCP tools in this thread and access mode. Wingman still asks before sending each document image.",
                        ))
                        .on_disabled_hover_text(l.tr("Wingman asks before sending each document image."));
                });
            if may_change_approval {
                *approval = choice;
            }
        };
        let mut approval = self.approval;
        if ui.available_width() >= 275.0 {
            ui.columns(2, |cols| {
                rounds(&mut cols[0], &mut self.tool_rounds);
                approvals(&mut cols[1], &mut approval);
            });
        } else {
            rounds(ui, &mut self.tool_rounds);
            approvals(ui, &mut approval);
        }
        self.approval.choose(approval, self.turn.as_mut().map(|t| &mut t.approval));
        if self.approval == Approval::AlwaysAllow && self.mode == Mode::Mcp {
            ui.weak(l.tr("Connected tools can act without another prompt. The editor cannot undo external actions."));
        }
    }

    fn input(&mut self, app: &mut impl Host<S>, ui: &mut Ui, l: impl Labels) {
        let ctx = ui.ctx().clone();
        ui.separator();
        if self.turn.is_some() {
            let waiting = self.turn.as_ref().filter(|t| t.external.is_none()).and_then(|t| self.pending().map(|c| (c, t.offered.get(&c.name))));
            if let Some((call, external)) = waiting {
                let visual = call.name == "inspect_visual" && external.is_none();
                status(
                    ui,
                    l.tr(if visual {
                        "Review visual inspection"
                    } else if external.is_some() {
                        "Review external tool call"
                    } else {
                        "Review document edit"
                    }),
                );
                let mut can_send = app.physical_input();
                if visual && let Some(t) = &self.turn {
                    ui.weak(format!("{}: {} / {}", l.tr("Send document pixels to the configured model"), t.agent.provider, t.agent.model));
                    let description = if !app.matches_target(&t.state, &t.target) {
                        Err("The document target changed. Send a new request.".to_owned())
                    } else {
                        serde_json::from_str(&call.arguments)
                            .map_err(|_| "Invalid visual inspection arguments.".to_owned())
                            .and_then(|v| app.visual_description(&ctx, &v))
                    };
                    match description {
                        Ok(description) => {
                            status(ui, &format!("{}: {description}", l.tr("Image to send")));
                        }
                        Err(reason) => {
                            status(ui, &format!("{}: {reason}", l.tr("Cannot send this image")));
                            can_send = false;
                        }
                    }
                }
                if let Some(e) = external {
                    ui.strong(e.label());
                    ui.weak(l.tr("These arguments go to this server. External actions cannot be undone by the editor."));
                }
                if !visual && let Some(label) = app.selection_label() {
                    ui.weak(format!("{}: {label}", l.tr("Current selection")));
                }
                ui.monospace(&call.name);
                let note = app.review_note(&call.name);
                if !note.is_empty() {
                    ui.weak(l.tr(note));
                }
                ScrollArea::vertical().id_salt("wingman_args").max_height((ctx.content_rect().height() * 0.22).max(48.0)).show(ui, |ui| {
                    if call.name == "apply_edits" && external.is_none() {
                        ui.label(l.tr("One approval and one undo step. If a step fails, the plan is rolled back."));
                        ui.monospace(call.plan_outline());
                        ui.collapsing(l.tr("Exact arguments"), |ui| ui.monospace(call.preview()));
                    } else {
                        ui.monospace(call.preview());
                    }
                });
                let label = if visual {
                    "Send image"
                } else if external.is_some() {
                    "Allow call"
                } else {
                    "Apply edit"
                };
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(can_send, Button::new(l.tr(label))).clicked() {
                        self.decide(app, true, &ctx);
                    }
                    if ui.button(l.tr("Deny")).clicked() {
                        self.decide(app, false, &ctx);
                    }
                    if ui.button(l.tr("Stop")).clicked() {
                        self.stop();
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.tr(self.turn.as_ref().map_or("Working…", |t| app.activity(&t.state))));
                    if ui.button(l.tr("Stop")).clicked() {
                        self.stop();
                    }
                });
            }
            return;
        }
        if let Some(text) = self.composer.show(ui, self.discovery.is_none(), l, app) {
            self.composer.text = text;
            self.send(app, &ctx);
        }
    }
    fn send(&mut self, app: &impl Host<S>, ctx: &egui::Context) {
        if let Err(e) = self.submit(app, ctx) {
            self.note = e;
            self.composer.request_focus();
        }
    }
    fn guide(&mut self, ui: &mut Ui, l: impl Labels, host: &impl Host<S>) {
        ui.collapsing(l.tr("Ribbon guide"), |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.guide_filter).char_limit(120).hint_text(l.tr("Find a control or group…")));
            let query = self.guide_filter.to_lowercase();
            let mut tools = host.tools();
            tools.sort_by(|a, b| (&a.section, &a.name).cmp(&(&b.section, &b.name)));
            let mut listed = false;
            egui::ScrollArea::vertical().id_salt("wingman_tool_guide").max_height(150.).show(ui, |ui| {
                for t in tools
                    .iter()
                    .filter(|t| query.is_empty() || [&t.name, &t.section, &t.description].iter().any(|s| s.to_lowercase().contains(&query)))
                {
                    listed = true;
                    ui.label(format!("{} › {}", t.section, t.name)).on_hover_text(&t.description);
                    ui.weak(l.tr(if t.writes { "Read / write" } else { "Read only" }));
                }
                if !listed {
                    ui.weak(l.tr("No matching controls."));
                }
            });
        });
    }
}
fn message<S: Default>(
    ui: &mut Ui,
    l: impl Labels,
    text: &str,
    finished: bool,
    references: &[std::ops::Range<usize>],
    view: &mut super::message_view::MessageView,
    host: &impl Host<S>,
) {
    let mut left = 32;
    let end = text.floor_char_boundary(text.len().min(32 * 1024));
    super::transcript::preview_parts(text, end, |language, start, value, closed| {
        if start >= end {
            return;
        }
        ui.push_id(start, |ui| match language {
            Some(language) => view.code_block(host, ui, l, super::message_view::Fence { start, language, body: value, closed, finished }, &mut left),
            None => super::message_view::prose(ui, l, &value[..value.len().min(end - start)], start, references, &mut left),
        });
    });
    if text.len() > end {
        ui.weak(l.tr("Preview limited to 32 KiB."));
        if ui.small_button(l.tr("Copy full message")).clicked() {
            ui.ctx().copy_text(text.to_owned());
        }
    }
}

fn status(ui: &mut Ui, text: &str) {
    let id = ui.label(text).id;
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_role(egui::Role::Status);
        node.set_live(egui::accesskit::Live::Polite);
    });
}

#[cfg(test)]
mod message_tests {
    #[test]
    fn copyable_blocks_keep_source_and_exclude_surrounding_prose() {
        let mut parts = Vec::new();
        super::super::message_parts(
            "First\n````vba\r\nSub Update()\r\n  ' ```\r\nEnd Sub\r\n````\r\nNext\n~~~\n  x\n~~~\nLast",
            |lang, _, s, closed| {
                parts.push((lang, s, closed));
            },
        );
        assert_eq!(
            parts,
            vec![
                (None, "First\n", true),
                (Some("vba"), "Sub Update()\r\n  ' ```\r\nEnd Sub\r\n", true),
                (None, "Next\n", true),
                (Some(""), "  x\n", true),
                (None, "Last", true)
            ]
        );
        parts.clear();
        super::super::message_parts("```vb\nSub Pending()", |lang, _, s, closed| parts.push((lang, s, closed)));
        assert_eq!(parts, vec![(Some("vb"), "Sub Pending()", false)]);
    }
}
