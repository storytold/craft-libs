//! The FillStroke layout of the Color panel: the proxy wells with their warnings, the rows the host's model rule
//! shows, the None, Black and White wells with the hex field, the Spectrum ramp and the Recent Colors. It reads the
//! same `Body` as the Photoshop layout and shares its rows, wells, warnings and ramp helpers.

use craft_behavior::{EditEvent, Mixed};
use craft_theme::{ModelValues, Srgba};
use craft_ui::choice::{Swatch, SwatchFill, SwatchSpacing};
use craft_ui::contract::{Bind, Gap, LabelScheme, Props as _, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Label;
use craft_ui::style::TypeRole;
use craft_ui::text::{HexField, TextField};
use egui::Ui;

use super::{Body, ColorPanelMode, ColorPanelShown, PanelTarget, TintRow};
use crate::ui::{ChannelRow, ChannelRule, ChannelUnit, ColorRamp, PaletteCell, PickedColor, RampKind, SwatchPalette};

impl Body<'_> {
    /// The layout. The options (rows, quick wells, recent colours) go when the state hides them; the proxy and the
    /// spectrum stay.
    pub(super) fn fill_stroke(mut self, ui: &mut Ui) -> Self {
        let hidden = self.now.hide_options;
        Stack::new().fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            self.top(ui, hidden);
            if !hidden {
                self.quick_wells(ui);
            }
            self.spectrum(ui);
            if !hidden && self.now.recent_colors {
                self.recent(ui);
            }
        });
        self
    }

    /// The mode whose rows show: the host's, else the state's.
    fn shown_mode(&self) -> ColorPanelMode {
        match self.inputs.shown {
            ColorPanelShown::Mode(mode) => *mode,
            _ => self.now.mode,
        }
    }

    /// The proxy with its warnings beside it, then the rows. The warnings sit in the proxy's own height, and their
    /// column keeps a chip's width without one, so neither the layout under them nor the rows beside them move when
    /// one appears.
    fn top(&mut self, ui: &mut Ui, hidden: bool) {
        let enabled = self.enabled();
        let shown = self.inputs.shown;
        let web = matches!(shown, ColorPanelShown::Mode(ColorPanelMode::WebColorSliders));
        Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
            Row::new().gap(Gap::Tight).show(ui, |ui, _| {
                self.wells(ui);
                if enabled && !matches!(shown, ColorPanelShown::Empty) {
                    self.warnings(ui, web);
                }
            });
            if !hidden {
                Stack::new().fill_width().enabled(enabled).show(ui, |ui, _| match shown {
                    ColorPanelShown::Mode(mode) if mode.is_sliders() => self.mode_rows(ui, *mode),
                    ColorPanelShown::Tint(tint) => self.tint_row(ui, tint),
                    _ => {}
                });
            }
        });
    }

    /// A swatch-linked colour: its chip (tinted, named with its kind), its name and the T row.
    fn tint_row(&mut self, ui: &mut Ui, tint: &TintRow) {
        let strength = tint.tint / 100.0;
        let mix = |channel: f32| 1.0 + (channel - 1.0) * strength;
        let shown = Srgba::new(mix(tint.base.r), mix(tint.base.g), mix(tint.base.b), tint.base.a);
        let kinds: Vec<&str> = [(tint.global, self.words.global.as_str()), (tint.spot, self.words.spot.as_str())]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, word)| word)
            .collect();
        let mut events = Vec::new();
        Stack::new().gap(Gap::Tight).show(ui, |ui, _| {
            Row::new().gap(Gap::Item).show(ui, |ui, _| {
                let _ = Swatch::new(tint.name.clone(), shown).well().description(kinds.join(", ")).show(ui);
                Text::new(tint.name.clone()).show(ui);
            });
            FieldGroup::new(self.words.tint.clone()).labels(LabelScheme::Inspector).gap(Gap::Tight).show(ui, |ui, _| {
                let row = ChannelRow::new(self.words.tint.clone(), Bind::given(f64::from(tint.tint)), ChannelRule::ALPHA.clone())
                    .short("T")
                    .unit(ChannelUnit::Percent)
                    .track(vec![Srgba::rgb(1.0, 1.0, 1.0), tint.base])
                    .show(ui);
                events.extend(row.into_iter().flat_map(|row| row.events));
            });
        });
        // A pass has one tint edit: the last of its events.
        self.tint = events.into_iter().last().map(|event| event.map(|value| value as f32));
    }

    /// The None, Black and White wells and the hex field. The None well shows the No Color face (the sunken well with
    /// the diagonal), not a transparent colour. Alt on a well sets the colour not edited.
    fn quick_wells(&mut self, ui: &mut Ui) {
        let (words, enabled) = (self.words, self.enabled());
        let wells = [(&words.none, None), (&words.black, Some(Srgba::rgb(0.0, 0.0, 0.0))), (&words.white, Some(Srgba::rgb(1.0, 1.0, 1.0)))];
        let mut hit = None;
        Row::new().fill_width().gap(Gap::Item).show(ui, |ui, _| {
            for (at, (label, color)) in wells.iter().enumerate() {
                let out = Swatch::with_fill((*label).clone(), SwatchFill::optional(Mixed::Same(*color))).well().show(ui);
                if out.clicked {
                    hit = Some((at, out.activation.is_some_and(|activation| activation.mods.alt)));
                }
            }
            Stack::new().fill_width().enabled(enabled).show(ui, |ui, _| self.hex(ui));
        });
        if let Some((at, other)) = hit {
            let target = if other { self.target.other() } else { self.target };
            match wells.get(at) {
                Some((_, Some(color))) => self.set_color(target, *color),
                _ => self.none = Some(target),
            }
        }
    }

    /// The hex field: an entry sets the colour with the edited colour's alpha. It is empty for a host's `edited(None)`.
    fn hex(&mut self, ui: &mut Ui) {
        let color = self.color();
        let (words, shown) = (self.words, self.shown(color.to_rgba()));
        let edit = Field::new(words.hex_color.clone())
            .side(HexField::hash_label_in(ui))
            .show(ui, |ui, _| TextField::hex(words.hex_color.clone(), Bind::given(shown)).show(ui))
            .inner;
        for event in edit.into_iter().flat_map(|edit| edit.events) {
            self.push_from_complete(self.target, event.map(|rgba| PickedColor::rgb(Srgba::from(rgba).with_alpha(color.a))));
        }
    }

    /// The Spectrum ramp (gray in Grayscale) with a tooltip naming the shown mode, at least as tall as its square end
    /// boxes and at most four times that, so the rows under it stay next to it in a tall panel. A Cmd or Ctrl click recolors and picks nothing; a Shift click moves to the next mode.
    fn spectrum(&mut self, ui: &mut Ui) {
        let mode = self.shown_mode();
        let kind = if mode == ColorPanelMode::GrayscaleSlider { RampKind::Grayscale } else { RampKind::Spectrum };
        let name = mode.label(self.words);
        let (gamut, revision) = self.ramp_gamut();
        let ramp = ColorRamp::new(self.words.color_ramp.clone(), kind, Bind::kept())
            .kind_name(name.clone())
            .tooltip(name)
            .recolor_clicks(true)
            .gamut(gamut)
            .gamut_revision(revision)
            .web_safe(self.now.web_safe_ramp)
            .square_boxes(true)
            .sizing(Sizing::Fill)
            .show(ui);
        self.ramp_events(ramp.edit.events);
        self.recolor = ramp.recolor;
        if ramp.cycle {
            self.now.mode = mode.fill_stroke_next();
        }
    }

    /// The Recent Colors caption over a spaced palette; a pick sets the color, in the chip's model when the host gave it.
    /// The caption shows while the host's list is empty, where the first applied color will go.
    // PLAN: Alt on a recent colour or a warning chip should set the other colour; `SwatchPaletteOutput` and
    // `ColorWarningChipOutput` report no modifiers (color-w1 for the palette, the owner of warning.rs for the chip).
    fn recent(&mut self, ui: &mut Ui) {
        let Some(recent) = self.inputs.recent else {
            return;
        };
        Text::new(self.words.recent_colors.clone()).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        let room = self.inputs.recent_room;
        if recent.is_empty() && room == 0 {
            return;
        }
        let labels = self.inputs.recent_labels;
        let swatches: Vec<(Label, Srgba)> = recent
            .iter()
            .enumerate()
            .map(|(at, color)| (labels.get(at).cloned().flatten().unwrap_or_else(|| Label::from(color.to_hex())), *color))
            .collect();
        let drawn = self.inputs.recent_drawn;
        let mut current = self.color();
        // Small cells that wrap under the panel's controls: each applied color adds a cell, not panel width.
        let mut palette = SwatchPalette::new(self.words.recent_colors.clone(), Bind::bound(&mut current), &swatches)
            .spacing(SwatchSpacing::Spaced)
            .wells(false)
            .follow_width(true)
            .room_for(room)
            .drawn(move |cell| match cell {
                PaletteCell::Swatch(at) => drawn.get(at).copied(),
                PaletteCell::Recent(_) => None,
            });
        if let Some(setup) = self.inputs.recent_setup {
            palette = setup(palette);
        }
        let out = palette.show(ui);
        let values = match out.cell {
            Some(PaletteCell::Swatch(at)) => self.inputs.recent_models.get(at).copied().flatten(),
            _ => None,
        };
        if let (Some(color), Some(values)) = (out.picked, values) {
            self.set_in_model(color, values);
        } else if let Some(event) = out.edit
            && let Some(color) = event.value()
        {
            self.set_color(self.target, *color);
        }
    }

    /// Sets the edited color to `color` in the model of `values`, keeping its alpha. It sets nothing when the host's
    /// color already has those values and shows that color.
    fn set_in_model(&mut self, color: Srgba, values: ModelValues) {
        let before = self.picked().copied().unwrap_or_else(|| PickedColor::rgb(self.colors[self.target.index()]));
        let after = PickedColor::in_model(color.with_alpha(before.color.a), values);
        if before.model == after.model && before.color.to_rgba() == after.color.to_rgba() {
            return;
        }
        // The rows' kept values in the chip's model would win over a host that keeps only sRGB (a grey's HSB hue).
        self.kept.values[self.target.index()].retain(|v| v.model != values.model);
        let name = self.words.title.as_str();
        self.push(self.target, EditEvent::set(Mixed::Same(before), after, name.into(), None));
    }

    /// Sets `target`'s colour to `color`, keeping its alpha.
    fn set_color(&mut self, target: PanelTarget, color: Srgba) {
        let before = self.colors[target.index()];
        let name = self.words.title.as_str();
        self.push_from_complete(
            target,
            EditEvent::set(Mixed::Same(PickedColor::rgb(before)), PickedColor::rgb(color.with_alpha(before.a)), name.into(), None),
        );
    }
}
