use super::{AgentKey, Approval, Host, Mode, Wingman, compact, math_preview, mermaid, message_math, provider, transcript};
use egui::{Key, RichText, Ui};

pub(super) fn option<T: PartialEq>(ui: &mut Ui, selected: &mut T, value: T, label: impl Into<egui::WidgetText>) -> egui::Response {
    let response = ui.selectable_value(selected, value, label.into());
    if response.clicked() {
        ui.close();
    }
    response
}

fn literal(ui: &mut Ui, text: &str, refs: &[&str]) {
    let mut job = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let normal = ui.visuals().text_color();
    let link = ui.visuals().hyperlink_color;
    let mut at = 0;
    for (i, _) in text.match_indices('@') {
        if i < at || text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let name = text[i + 1..].split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').next().unwrap_or("");
        if !refs.iter().any(|r| r.trim_start_matches('@') == name) {
            continue;
        }
        job.append(&text[at..i], 0., egui::TextFormat::simple(font.clone(), normal));
        at = i + 1 + name.len();
        job.append(&text[i..at], 0., egui::TextFormat::simple(font.clone(), link));
    }
    job.append(&text[at..], 0., egui::TextFormat::simple(font, normal));
    ui.add(egui::Label::new(job).wrap().selectable(true));
}
fn prose(ui: &mut Ui, text: &str, refs: &[&str]) {
    if text.is_empty() {
        return;
    }
    let mut pos = 0;
    for span in message_math::spans(text, 12, 0, &[]) {
        if pos < span.outer.start {
            literal(ui, &text[pos..span.outer.start], refs);
        }
        let src = &text[span.body];
        let result = if span.display { math_preview::show(ui, src) } else { math_preview::inline(ui, src) };
        if result.is_err() {
            literal(ui, &text[span.outer.clone()], refs);
        }
        pos = span.outer.end;
    }
    if pos < text.len() {
        literal(ui, &text[pos..], refs);
    }
}
fn rich(ui: &mut Ui, text: &str, refs: &[&str]) {
    const MAX: usize = 32 * 1024;
    let end = text.floor_char_boundary(text.len().min(MAX));
    let shown = &text[..end];
    let mut offset = 0;
    let mut start = 0;
    let mut fence = None;
    for line in shown.split_inclusive('\n') {
        let next = offset + line.len();
        let clean = line.trim();
        if let Some((lang, body)) = fence {
            if clean == "```" {
                ui.push_id(offset, |ui| block(ui, lang, &shown[body..offset]));
                fence = None;
                start = next;
            }
        } else if let Some(lang) = clean.strip_prefix("```") {
            prose(ui, &shown[start..offset], refs);
            fence = Some((lang, next));
        }
        offset = next;
    }
    if let Some((lang, body)) = fence {
        block(ui, lang, &shown[body..]);
    } else {
        prose(ui, &shown[start..], refs);
    }
    if end < text.len() {
        ui.weak("Preview limited to 32 KiB.");
        if ui.small_button("Copy full message").clicked() {
            ui.ctx().copy_text(text.to_owned());
        }
    }
}
fn block(ui: &mut Ui, lang: &str, body: &str) {
    if ui.small_button("Copy code").clicked() {
        ui.ctx().copy_text(body.to_owned());
    }
    let rendered = match lang {
        "mermaid" => mermaid::show(ui, body).is_ok(),
        "math" | "latex" | "tex" => math_preview::show(ui, body.trim()).is_ok(),
        _ => false,
    };
    let source = |ui: &mut Ui| {
        use egui_extras::syntax_highlighting::{CodeTheme, highlight};
        let src = &body[..body.floor_char_boundary(body.len().min(8192))];
        let theme = CodeTheme::from_style(ui.style());
        let job = highlight(ui.ctx(), ui.style(), &theme, src, lang);
        ui.add(egui::Label::new(job).wrap().selectable(true));
    };
    if rendered {
        ui.collapsing("Source", source);
    } else {
        source(ui);
    }
}
impl Wingman {
    /// Draw the editor-owned dock. True means the Close button dismissed the pane.
    pub fn show(&mut self, ui: &mut Ui, host: &mut impl Host) -> bool {
        let ctx = ui.ctx().clone();
        if !self.loaded {
            self.reload();
        }
        self.tick(host, &ctx);
        let idle = self.turn.is_none();
        let mut close = false;
        let narrow = ui.available_width() < 245.;
        let actions = |ui: &mut Ui| {
            let button = ui.button("Close");
            ui.ctx().accesskit_node_builder(button.id, |node| node.set_label("Close Wingman"));
            close = button.clicked();
            if ui.button("New").on_hover_text("Keep this thread and start another").clicked() {
                self.fresh();
            }
            self.thread_menu(ui);
        };
        if narrow {
            ui.heading("Wingman");
            ui.horizontal_wrapped(actions);
        } else {
            ui.horizontal(|ui| {
                ui.heading("Wingman");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), actions);
            });
        }
        if close {
            self.close();
            return true;
        }
        ui.separator();
        // Reserve the composer first. A long endpoint, expanded guide or a small
        // window can scroll; it must never push Send or an approval below the dock.
        let height = ui.available_height();
        egui::Panel::bottom("wingman_input").frame(egui::Frame::NONE).max_size((height * 0.65).max(90.)).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("wingman_input_scroll").auto_shrink([false, true]).show(ui, |ui| self.input(ui, host, idle));
        });
        egui::ScrollArea::vertical().id_salt("wingman_settings_scroll").max_height((ui.available_height() * 0.70).max(72.)).show(ui, |ui| {
            self.settings(ui, host);
            if !self.note.is_empty() {
                let response = ui.colored_label(ui.visuals().warn_fg_color, &self.note);
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_role(egui::Role::Status);
                    node.set_live(egui::accesskit::Live::Polite);
                });
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.toggle_value(&mut self.show_tools, "Tool details").on_hover_text("Ctrl+O in the composer");
            ui.toggle_value(&mut self.show_thinking, "Thinking").on_hover_text("Ctrl+T in the composer");
            if let Some(a) = self.agents.get(self.selected) {
                let used = self.turn.as_ref().map_or_else(|| self.thread.retained(), |t| t.estimated);
                meter(ui, used, compact::budget(a), a.context_tokens());
            }
        });
        let refs = host.references();
        egui::ScrollArea::vertical().id_salt("wingman_transcript").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            if self.thread.log.is_empty() {
                if self.agents.is_empty() {
                    ui.label("Choose a provider and model in wingman.json, then reload. For discovery-only servers, choose Find models.");
                } else {
                    ui.label(format!("What would you like to do in {}?", host.app_name()));
                    ui.weak("Type @ to attach context or / for panel commands.");
                }
            }
            for (i, l) in self.thread.log.iter().enumerate() {
                ui.push_id(i, |ui| {
                    if let Some(details) = &l.details {
                        egui::CollapsingHeader::new(format!("{} · {}", l.speaker, l.text))
                            .id_salt(("result", i, self.show_tools))
                            .default_open(self.show_tools)
                            .show(ui, |ui| {
                                if ui.small_button("Copy result").clicked() {
                                    ctx.copy_text(details.clone());
                                }
                                ui.monospace(&details[..details.floor_char_boundary(details.len().min(8192))]);
                            });
                    } else if l.speaker != "Thinking" || self.show_thinking {
                        ui.horizontal_wrapped(|ui| {
                            ui.strong(l.speaker);
                            if ui.small_button("Copy").clicked() {
                                ctx.copy_text(l.text.clone());
                            }
                            if l.speaker == "You" && self.turn.is_none() && self.draft.is_empty() && ui.small_button("Use as draft").clicked() {
                                self.draft.clone_from(&l.text);
                                self.focus_draft = true;
                            }
                        });
                        rich(ui, &l.text, refs);
                        ui.separator();
                    }
                });
            }
            if let Some(t) = &self.turn {
                if t.maintenance.is_some() {
                    ui.weak("Summarizing earlier exchanges…");
                }
                let (why, answer) = transcript::assistant_parts(&t.thinking, &t.partial, false);
                if self.show_thinking && !why.is_empty() {
                    ui.weak(why);
                }
                if !answer.is_empty() {
                    rich(ui, answer, refs);
                }
            }
        });
        false
    }

    fn thread_menu(&mut self, ui: &mut Ui) {
        let owner = self.agents.get(self.selected).map(AgentKey::from);
        let mut restore = None;
        ui.menu_button("Threads", |ui| {
            let mut listed = false;
            for (i, t) in self.archives.iter().enumerate().filter(|(_, t)| t.owner == owner) {
                listed = true;
                if ui.add_enabled(self.turn.is_none(), egui::Button::new(&t.title)).clicked() {
                    restore = Some(i);
                    ui.close();
                }
            }
            if !listed {
                ui.weak("No earlier threads for this agent.");
            }
        });
        if let Some(t) = restore.and_then(|i| self.archives.remove(i)) {
            self.fresh();
            self.thread = t;
        }
    }

    fn settings(&mut self, ui: &mut Ui, host: &impl Host) {
        let busy = self.turn.is_some() || self.discovery.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            if !self.agents.is_empty() {
                let mut idx = self.selected;
                picker(ui, "Agent", &self.agents[idx].name, |ui| {
                    for (i, a) in self.agents.iter().enumerate() {
                        option(ui, &mut idx, i, &a.name);
                    }
                });
                if idx != self.selected {
                    self.fresh();
                    self.selected = idx;
                    self.mode = Mode::initial(self.agents.get(idx));
                }
                let a = &mut self.agents[idx];
                ui.weak(format!("{} · {}", a.model, a.endpoint));
                if !a.is_loopback {
                    ui.label("Remote provider: messages and attached document data are sent to this endpoint.");
                }
                let mut mode = self.mode;
                let tools = a.supports_tools;
                let mut access = |ui: &mut Ui| {
                    if tools {
                        picker(ui, "Access", mode.label(), |ui| {
                            for m in [Mode::Chat, Mode::Read, Mode::Edit, Mode::Mcp] {
                                option(ui, &mut mode, m, m.label());
                            }
                        });
                    } else {
                        ui.weak("Chat only");
                    }
                };
                if ui.available_width() >= 310. {
                    ui.columns(2, |col| {
                        access(&mut col[0]);
                        a.thinking.picker(&mut col[1], crate::i18n::Language);
                    });
                } else {
                    access(ui);
                    a.thinking.picker(ui, crate::i18n::Language);
                }
                let auto = format!("{} · {}", if a.known_context().is_some() { "Automatic" } else { "Local estimate" }, a.default_context());
                picker(ui, "Context limit", &a.context_choice.map_or_else(|| auto.clone(), |n| n.to_string()), |ui| {
                    option(ui, &mut a.context_choice, None, &auto);
                    for n in a.context_choices() {
                        option(ui, &mut a.context_choice, Some(n), n.to_string());
                    }
                });
                self.change_mode(mode);
                if tools {
                    let rounds = |ui: &mut Ui, value: &mut Option<usize>| {
                        let label = |v: Option<usize>| v.map_or_else(|| "Unlimited".into(), |n| n.to_string());
                        picker(ui, "Tool rounds", &label(*value), |ui| {
                            for n in [Some(4), Some(8), Some(12), Some(24), Some(48), Some(96), None] {
                                option(ui, value, n, label(n));
                            }
                        });
                    };
                    let approvals = |ui: &mut Ui, value: &mut Approval| {
                        ui.add_enabled_ui(mode.writes(), |ui| {
                            picker(ui, "Approval", value.label(), |ui| {
                                for p in [Approval::Ask, Approval::AlwaysAllow] {
                                    option(ui, value, p, p.label());
                                }
                            })
                        });
                    };
                    if ui.available_width() >= 275. {
                        ui.columns(2, |col| {
                            rounds(&mut col[0], &mut self.tool_rounds.0);
                            approvals(&mut col[1], &mut self.approval);
                        });
                    } else {
                        rounds(ui, &mut self.tool_rounds.0);
                        approvals(ui, &mut self.approval);
                    }
                    if mode == Mode::Mcp {
                        self.mcp.ui(ui, crate::i18n::Language, !busy);
                    }
                }
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open JSON").clicked() {
                    self.note = provider::open_config().map_or_else(|e| e, |()| "Save the JSON, then choose Reload.".into());
                }
                if ui.button("Reload").clicked() {
                    self.reload();
                }
                if ui.button("Find models").clicked() {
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
                ui.label("Finding models…");
                if ui.button("Cancel").clicked() {
                    self.discovery = None;
                }
            });
        }
        ui.collapsing("Ribbon guide", |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.guide_filter).char_limit(120).hint_text("Find a control or group…"));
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
                    ui.weak(if t.writes { "Read / write" } else { "Read only" });
                }
                if !listed {
                    ui.weak("No matching controls.");
                }
            });
        });
    }

    fn input(&mut self, ui: &mut Ui, host: &mut impl Host, idle: bool) {
        let ctx = ui.ctx().clone();
        let refs = host.references();
        if let Some(c) = self.pending() {
            ui.separator();
            ui.strong(format!("Allow {}?", c.name));
            ui.small(format!("{} · {}", host.app_name(), self.agents.get(self.selected).map_or("", |a| &a.name)));
            if !c.plan_outline().is_empty() {
                ui.label(c.plan_outline());
            }
            egui::ScrollArea::vertical().id_salt("wingman_pending").max_height(60.).show(ui, |ui| {
                ui.monospace(c.preview());
            });
            let allow_label = if c.name == "inspect_visual" { "Send image" } else { "Allow once" };
            ui.horizontal(|ui| {
                if ui.button(allow_label).clicked() {
                    self.decide(host, true, &ctx);
                }
                if ui.button("Decline").clicked() {
                    self.decide(host, false, &ctx);
                }
            });
        }
        if !idle {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Working…");
                if ui.button("Stop").clicked() {
                    self.stop();
                }
            });
            return;
        }
        let mut send = false;
        let mut complete = false;
        let composer_id = ui.make_persistent_id("wingman_draft");
        self.composer_id = Some(composer_id);
        if self.focus_draft {
            ui.memory_mut(|m| m.request_focus(composer_id));
            self.focus_draft = false;
        }
        if ctx.memory(|m| m.has_focus(composer_id)) {
            let was_composing = self.ime_active;
            let ime_event = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Ime(_))));
            ui.input(|i| {
                for event in &i.events {
                    if let egui::Event::Ime(ime) = event {
                        match ime {
                            egui::ImeEvent::Preedit { text, .. } => self.ime_active = !text.is_empty(),
                            egui::ImeEvent::Commit(_) => self.ime_active = false,
                            _ => {}
                        }
                    }
                }
            });
            if let Some(range) = egui::TextEdit::load_state(&ctx, composer_id).and_then(|s| s.cursor.char_range()).filter(|r| r.is_empty()) {
                let cursor = self.draft.char_indices().nth(range.primary.index.into()).map_or(self.draft.len(), |(b, _)| b);
                complete = completions(&self.draft, cursor, refs).is_some() && plain_key(ui, Key::Tab);
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::O)) {
                self.show_tools = !self.show_tools;
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::T)) {
                self.show_thinking = !self.show_thinking;
            }
            if idle && !was_composing && !ime_event && !self.ime_active && plain_key(ui, Key::Enter) {
                send = true;
            }
        }
        let mut output = egui::TextEdit::multiline(&mut self.draft)
            .id(composer_id)
            .return_key(Some(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, Key::Enter)))
            .char_limit(256 * 1024)
            .desired_width(f32::INFINITY)
            .desired_rows(2)
            .hint_text("Message Wingman · @ to attach context")
            .show(ui);
        ctx.accesskit_node_builder(output.response.id, |node| node.set_label("Wingman message"));
        if let Some(range) = output.cursor_range.filter(|r| r.is_empty())
            && output.response.has_focus()
        {
            let cursor = self.draft.char_indices().nth(range.primary.index.into()).map_or(self.draft.len(), |(b, _)| b);
            if let Some((start, choices)) = completions(&self.draft, cursor, refs) {
                let mut pick = None;
                ui.horizontal_wrapped(|ui| {
                    for &v in &choices {
                        if ui.small_button(if v.starts_with('/') { v.to_owned() } else { format!("@{}", v.trim_start_matches('@')) }).clicked() {
                            pick = Some(v);
                        }
                    }
                });
                if complete {
                    pick = choices.first().copied();
                }
                if let Some(v) = pick {
                    let token = if v.starts_with('/') { format!("{v} ") } else { format!("@{} ", v.trim_start_matches('@')) };
                    self.draft.replace_range(start..cursor, &token);
                    let cc = egui::text::CCursor::new(self.draft[..start + token.len()].chars().count());
                    output.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cc)));
                    output.state.store(&ctx, composer_id);
                    output.response.request_focus();
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(idle && !self.draft.trim().is_empty(), egui::Button::new("Send")).clicked() {
                send = true;
            }
            if ui.add_enabled(!idle, egui::Button::new("Stop")).clicked() {
                self.stop();
            }
            ui.weak("Shift+Enter for a new line");
        });
        if send && let Err(e) = self.submit(host, &ctx) {
            self.note = e;
            self.focus_draft = true;
        }
    }
}
// egui shortcut matching intentionally ignores some extra modifiers; editing must not.
fn plain_key(ui: &Ui, key: Key) -> bool {
    ui.input_mut(|input| {
        let mut first = false;
        input.events.retain(|e| {
            if let egui::Event::Key { key: k, pressed: true, modifiers, repeat, .. } = e
                && *k == key
                && modifiers.is_none()
            {
                first |= !repeat;
                false
            } else {
                true
            }
        });
        first
    })
}

fn picker(ui: &mut Ui, label: &str, selected: &str, contents: impl FnOnce(&mut Ui)) {
    let caption = ui.label(label);
    egui::containers::menu::MenuButton::from_button(egui::Button::new(format!("{selected} ▾")).truncate()).ui(ui, contents).0.labelled_by(caption.id);
}

fn completions<'a>(text: &str, cursor: usize, refs: &'a [&str]) -> Option<(usize, Vec<&'a str>)> {
    let before = text.get(..cursor)?;
    if before.starts_with('/') {
        const COMMANDS: &[&str] = &["/help", "/new", "/clear", "/compact", "/settings", "/mode chat", "/mode read", "/mode write", "/mode mcp"];
        let choices: Vec<_> = COMMANDS.iter().copied().filter(|v| v.starts_with(before)).collect();
        return (!choices.is_empty()).then_some((0, choices));
    }
    let start = before.rfind('@')?;
    if before[..start].chars().next_back().is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[')) {
        return None;
    }
    let prefix = &before[start + 1..];
    if prefix.chars().any(|c| !c.is_alphanumeric() && c != '_' && c != '-') {
        return None;
    }
    let choices: Vec<_> = refs.iter().copied().filter(|r| r.trim_start_matches('@').starts_with(prefix)).take(12).collect();
    (!choices.is_empty()).then_some((start, choices))
}
fn meter(ui: &mut Ui, used: usize, total: usize, window: u32) {
    let frac = if total == 0 { 0. } else { (used as f32 / total as f32).min(1.) };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(18., 18.), egui::Sense::hover());
        let p = ui.painter();
        let c = rect.center();
        p.circle_stroke(c, 7., egui::Stroke::new(1., ui.visuals().weak_text_color()));
        if frac > 0. {
            let pts = (0..=24)
                .map(|n| {
                    let a = std::f32::consts::TAU * frac * n as f32 / 24. - std::f32::consts::FRAC_PI_2;
                    c + 7. * egui::vec2(a.cos(), a.sin())
                })
                .collect();
            p.add(egui::Shape::line(pts, egui::Stroke::new(2., ui.visuals().hyperlink_color)));
        }
        ui.label(RichText::new(format!("Context {:.0}% · {window} tokens", frac * 100.)).small())
            .on_hover_text(format!("Full context window: {window}. Estimated input: {used} / {total} tokens; reply space is reserved."));
    });
}
