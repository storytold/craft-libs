//! Session-local preset browser. Only the host knows how to read settings.
//! Each comparison affects only the displayed photo. A manual edit, switching photos,
//! or navigating history to a different edit ends the comparison.
use super::{Action, RawDevelopSettings as Settings, RawDevelopWords, RawDevelopWorkspace, controls};
use crate::raw::{GradeWheel, MAX_CURVE_POINTS, validate_curve};
use crate::ui::curve::Curve;
use craft_ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft_ui::form::SliderField;
use craft_ui::runtime::env::{WheelScope, with_env};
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

    /// Apply or remove a look on the displayed raw only. After undo or redo changes
    /// the settings, the next comparison starts from that history step.
    pub fn choose_preset(&mut self, words: &RawDevelopWords, index: Option<usize>) -> Result<(), String> {
        let chooser = self.presets.as_mut().ok_or_else(|| words.no_library.as_str().to_owned())?;
        chooser.reconcile(&self.settings);
        let base = chooser.active.as_ref().map_or(&self.settings, |a| &a.base).clone();
        let Some(index) = index else {
            chooser.clear();
            if base != self.settings {
                self.apply_changes(vec![(self.current, base)], Arc::from(words.remove_preset.as_str()));
            }
            return Ok(());
        };
        let name = chooser.names.get(index).ok_or_else(|| words.unknown_preset.as_str().to_owned())?.clone();
        let loaded = (chooser.load)(index, &base).and_then(|(full, skipped)| {
            full.validate_changes(&base)?;
            self.validate_current(&full)?;
            Ok((full, skipped))
        });
        let chooser = self.presets.as_mut().ok_or_else(|| words.no_library.as_str().to_owned())?;
        let (full, skipped) = loaded.inspect_err(|e| chooser.error = Some(format!("{name} — {e}")))?;
        chooser.active = Some(Active { index, base, full: full.clone(), amount: 100., skipped });
        chooser.error = None;
        if full != self.settings {
            self.apply_changes(vec![(self.current, full)], Arc::from(name));
        }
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
                let remove = ui
                    .horizontal(|ui| {
                        let clicked = ui.button(words.remove_preset.as_str()).clicked();
                        ui.add(egui::Label::new(egui::RichText::new(&self.names[a.index]).strong()).truncate());
                        clicked
                    })
                    .inner;
                let mut amount = a.amount;
                let slider = with_env(
                    ui,
                    |set| set.wheel = Some(WheelScope::Scroll),
                    |ui| {
                        SliderField::new(words.preset_amount.clone(), Bind::bound(&mut amount).reset(100.), 0.0..=200.0)
                            .sizing(Sizing::FillWidth)
                            .step(1.)
                            .show(ui)
                    },
                );
                // Clicking Remove can also commit the Amount field as it loses focus.
                // Keep the last applied amount for reconciliation and discard that commit.
                if remove {
                    actions.borrow_mut().push(Action::Preset(None));
                } else {
                    a.amount = amount;
                    let events = controls::lift(slider.edit.events, settings, &|s, v| *s = a.at(v));
                    actions.borrow_mut().extend(events.into_iter().map(|e| Action::PresetAmount(Box::new(e))));
                }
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
            if curve != from {
                *curve = blend_curve(from, curve, t);
            }
        }
        out
    }
}

// Sample both monotone curves at their combined input levels. As in RAW Develop,
// a legacy curve with fewer than two distinct inputs renders as a straight line.
fn blend_curve(base: &[[f32; 2]], full: &[[f32; 2]], t: f32) -> Vec<[f32; 2]> {
    let sample = |points: &[[f32; 2]]| {
        let finite: Vec<_> = points.iter().copied().filter(|p| p.iter().all(|v| v.is_finite())).collect();
        Curve::through(&finite, &[], |p| Curve::monotone(if p.len() < 2 { &[] } else { p }, 255.))
    };
    let (a, b) = (sample(base), sample(full));
    let point = |x: usize| [x as f32, (a[x] + (b[x] - a[x]) * t).clamp(0., 255.)];
    let mut levels = [false; 256];
    levels[0] = true;
    levels[255] = true;
    for [x, _] in base.iter().chain(full) {
        levels[x.round().clamp(0., 255.) as usize] = true;
    }
    let mut points: Vec<_> = (0..256).filter(|&x| levels[x]).map(point).collect();
    // When the combined knots exceed the editor's limit, discard the least
    // significant bend first. Keep the endpoints and the strongest features.
    while points.len() > MAX_CURVE_POINTS {
        let error = |p: &[[f32; 2]]| {
            let fraction = (p[1][0] - p[0][0]) / (p[2][0] - p[0][0]);
            (p[1][1] - (p[0][1] + fraction * (p[2][1] - p[0][1]))).abs()
        };
        let Some((i, _)) = points.windows(3).enumerate().min_by(|(_, a), (_, b)| error(a).total_cmp(&error(b))) else { break };
        points.remove(i + 1);
    }
    if validate_curve(&points).is_ok() { points } else { base.to_vec() }
}
