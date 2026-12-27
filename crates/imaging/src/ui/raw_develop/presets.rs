//! Session-local preset browser. Only the host knows how to read settings.
//! Try each look over the same starting edit until a manual edit or a photo change.
use super::{Action, RawDevelopSettings as Settings, RawDevelopWords, RawDevelopWorkspace, controls};
use crate::raw::GradeWheel;
use craft_ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui::form::SliderField;
use egui::{Button, ScrollArea, Ui};
use std::cell::RefCell;
use std::sync::Arc;

type Loader = dyn Fn(usize, &Settings) -> Result<(Settings, Vec<String>), String> + Send + Sync;

pub(super) struct Chooser {
    pub(super) names: Vec<String>,
    load: Box<Loader>,
    browsing: bool,
    query: String,
    active: Option<Active>,
    error: Option<String>,
}

struct Active {
    index: usize,
    base: Settings,
    full: Settings,
    amount: f64,
    skipped: Vec<String>,
}

impl RawDevelopWorkspace {
    /// Supply a session's ordered names and a reader for the selected row.
    /// The reader receives the zero-based list index and the pre-selection settings,
    /// and returns the resulting edit and any field names it could not import.
    /// Without a reader the workspace keeps its usual controls.
    pub fn set_presets(
        &mut self,
        names: Vec<String>,
        load: impl Fn(usize, &Settings) -> Result<(Settings, Vec<String>), String> + Send + Sync + 'static,
    ) {
        self.presets = Some(Chooser { names, load: Box::new(load), browsing: true, query: String::new(), active: None, error: None });
    }

    /// Apply one named look or restore the values from before browsing.
    pub fn choose_preset(&mut self, words: &RawDevelopWords, index: Option<usize>) -> Result<(), String> {
        let chooser = self.presets.as_mut().ok_or_else(|| words.no_library.as_str().to_owned())?;
        chooser.reconcile(&self.settings);
        let base = chooser.active.as_ref().map_or(&self.settings, |a| &a.base).clone();
        let Some(index) = index else {
            chooser.clear();
            self.apply(base, Arc::from(words.remove_preset.as_str()));
            return Ok(());
        };
        let name = chooser.names.get(index).ok_or_else(|| words.unknown_preset.as_str().to_owned())?.clone();
        let (full, skipped) = (chooser.load)(index, &base)
            .and_then(|(full, skipped)| {
                full.validate_changes(&self.stored)?;
                Ok((full, skipped))
            })
            .inspect_err(|e| chooser.error = Some(format!("{name} — {e}")))?;
        chooser.active = Some(Active { index, base, full: full.clone(), amount: 100., skipped });
        chooser.error = None;
        self.apply(full, Arc::from(name));
        Ok(())
    }
}

impl Chooser {
    pub(super) fn clear(&mut self) {
        self.active = None;
        self.error = None;
    }

    fn reconcile(&mut self, settings: &Settings) {
        if self.active.as_ref().is_some_and(|a| &a.at(a.amount) != settings) {
            // A slider edit, a file load, or history navigation supersedes the comparison.
            self.clear();
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        words: &RawDevelopWords,
        settings: &Settings,
        actions: &RefCell<Vec<Action>>,
        edit: impl FnOnce(&mut Ui),
    ) {
        self.reconcile(settings);
        ui.vertical(|ui| {
            // Only the measurement pass sees the entire dialog. Once the footer
            // and canvas have been laid out, fill the actual sidebar allocation.
            if ui.is_sizing_pass() || craft_ui::runtime::measure::active(ui.ctx()) {
                ui.set_width(288.);
            } else {
                ui.set_width(ui.available_width());
            }
            let height = ui.spacing().interact_size.y.max(24.);
            ui.horizontal(|ui| {
                let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
                for (tab, title) in [(false, &words.settings), (true, &words.presets)] {
                    let button = Button::new(title.as_str()).selected(tab == self.browsing);
                    if ui.add_sized([width, height], button).clicked() {
                        self.browsing = tab;
                    }
                }
            });
            ui.separator();
            if !self.browsing {
                edit(ui);
                return;
            }
            if let Some(a) = &mut self.active {
                ui.horizontal(|ui| {
                    if ui.button(words.remove_preset.as_str()).clicked() {
                        actions.borrow_mut().push(Action::Preset(None));
                    }
                    ui.add(egui::Label::new(egui::RichText::new(&self.names[a.index]).strong()).truncate());
                });
                let slider = SliderField::new(words.preset_amount.clone(), Bind::bound(&mut a.amount).reset(100.), 0.0..=200.0)
                    .sizing(Sizing::FillWidth)
                    .step(1.)
                    .show(ui);
                let events = controls::lift(slider.edit.events, settings, &|s, v| *s = a.at(v));
                actions.borrow_mut().extend(events.into_iter().map(|e| Action::Edit(Box::new(e))));
                if !a.skipped.is_empty() {
                    ui.small(words.skipped.fill(&[("n", &a.skipped.len().to_string())])).on_hover_text(a.skipped.join(", "));
                }
            }
            if let Some(message) = &self.error {
                ui.label(message);
            }
            let query =
                ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(words.search_presets.as_str().to_owned()).desired_width(f32::INFINITY));
            let needle = self.query.trim().to_lowercase();
            let mut scroll = ScrollArea::vertical().id_salt("raw-presets");
            if query.changed() {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show(ui, |ui| {
                let rows: Vec<_> = self.names.iter().enumerate().filter(|(_, n)| needle.is_empty() || n.to_lowercase().contains(&needle)).collect();
                let title = words.user_presets.fill(&[("n", &rows.len().to_string())]);
                egui::CollapsingHeader::new(title).id_salt("raw-user-presets").default_open(true).show(ui, |ui| {
                    if rows.is_empty() {
                        ui.label(words.no_presets.as_str());
                    }
                    for (i, name) in rows {
                        let selected = self.active.as_ref().is_some_and(|a| a.index == i);
                        let label = if selected { format!("✓  {name}") } else { name.clone() };
                        let row = Button::selectable(selected, &label).truncate().min_size(egui::vec2(ui.available_width(), height));
                        let response = ui.push_id(i, |ui| ui.add(row)).inner;
                        if response.hovered() {
                            let font = egui::TextStyle::Button.resolve(ui.style());
                            let text_width = ui.painter().layout_no_wrap(label, font, ui.visuals().text_color()).size().x;
                            if text_width + 2. * ui.spacing().button_padding.x > response.rect.width() {
                                response.clone().on_hover_text(name);
                            }
                        }
                        if response.gained_focus() {
                            response.scroll_to_me(None);
                        }
                        if response.clicked() {
                            response.request_focus();
                            actions.borrow_mut().push(Action::Preset(Some(i)));
                        }
                    }
                });
            });
        });
    }
}

// Blend from the pre-selection settings, not the last preview. A full-strength
// selection is exactly the host result, including all curve knots and enums.
impl Active {
    fn at(&self, amount: f64) -> Settings {
        let (base, full) = (&self.base, &self.full);
        if amount <= 0. {
            return base.clone();
        }
        if amount == 100. {
            return full.clone();
        }
        let t = amount as f32 / 100.;
        let mix = |x: f32, y: f32| x + (y - x) * t;
        let mut out = full.clone();
        for row in controls::TABLES.into_iter().flatten() {
            let (x, y) = ((row.get)(base), (row.get)(full));
            if x != y {
                (row.set)(&mut out, mix(x, y).clamp(row.min as f32, row.max as f32));
            }
        }
        let channels = |dest: &mut [f32], src: &[f32]| {
            for (v, x) in dest.iter_mut().zip(src) {
                *v = mix(*x, *v).clamp(-100., 100.);
            }
        };
        channels(&mut out.hsl_hue, &base.hsl_hue);
        channels(&mut out.hsl_sat, &base.hsl_sat);
        channels(&mut out.hsl_lum, &base.hsl_lum);
        channels(&mut out.calibration_hue, &base.calibration_hue);
        channels(&mut out.calibration_sat, &base.calibration_sat);
        // Do not extrapolate ordered breakpoints beyond each other.
        out.curve_splits = std::array::from_fn(|i| base.curve_splits[i] + (full.curve_splits[i] - base.curve_splits[i]) * t.min(1.));
        let grade = |x: GradeWheel, mut y: GradeWheel| {
            if x.sat > 0. && y.sat > 0. {
                let delta = (y.hue - x.hue + 180.).rem_euclid(360.) - 180.;
                y.hue = (x.hue + delta * t.min(1.)).rem_euclid(360.);
            } else if y.sat == 0. {
                y.hue = x.hue;
            }
            y.sat = mix(x.sat, y.sat).clamp(0., 100.);
            y.lum = mix(x.lum, y.lum).clamp(-100., 100.);
            y
        };
        out.grade_shadows = grade(base.grade_shadows, full.grade_shadows);
        out.grade_midtones = grade(base.grade_midtones, full.grade_midtones);
        out.grade_highlights = grade(base.grade_highlights, full.grade_highlights);
        out.grade_global = grade(base.grade_global, full.grade_global);
        for (curve, from) in [
            (&mut out.point_curve, &base.point_curve),
            (&mut out.point_curve_red, &base.point_curve_red),
            (&mut out.point_curve_green, &base.point_curve_green),
            (&mut out.point_curve_blue, &base.point_curve_blue),
        ] {
            if curve == from {
                continue;
            }
            if curve.is_empty() {
                *curve = from.iter().map(|[x, _]| [*x, *x]).collect();
            }
            for [x, y] in curve {
                let start = from.windows(2).find(|p| p[0][0] <= *x && *x <= p[1][0]).map_or_else(
                    || from.first().map_or(*x, |first| if *x < first[0] { first[1] } else { from.last().map_or(*x, |p| p[1]) }),
                    |p| p[0][1] + (*x - p[0][0]) / (p[1][0] - p[0][0]) * (p[1][1] - p[0][1]),
                );
                *y = mix(start, *y).clamp(0., 255.);
            }
        }
        out
    }
}
