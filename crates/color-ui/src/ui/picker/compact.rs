//! The picker's body: the Compact layout, and the parts both layouts show (the area and strip, the hex field and the
//! screen-pick button). The Full layout is in `full.rs`.

use std::sync::Arc;

use craft_behavior::IconId;
use craft_theme::ColorModel;
<<<<<<< HEAD
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, Entry, Gap, LabelScheme, PopupKind, Props as _, Show as _, ShowContainer as _, Sizing, Trigger};
use craft_ui::display::{Shade, Text};
=======
use craft_theme::variant::Tone;
use craft_ui::buttons::Button;
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, Entry, Gap, LabelScheme, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::Text;
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::Row;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::{ClipItem, Commands as _};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::style::TypeRole;
use craft_ui::text::{HexField, TextField};
use egui::Ui;

use super::channel::{ChannelRow, ChannelRule, ChannelUnit, channel_name};
use super::screen_pick::ScreenPickButton;
<<<<<<< HEAD
use super::{Collected, ColorPickerLayout, ColorPickerWords, Pass, ShownSpace};
=======
use super::{Collected, ColorPickerLayout, ColorPickerWords, HeldInput, Pass, Rules};
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
use crate::ui::channels::WEB_LEVELS;
use crate::ui::{AreaMode, AreaShape, ColorArea, ColorStrip, ColorWarning};

/// What the body shows.
pub(super) struct Body<'a> {
    pub layout: ColorPickerLayout,
    pub models: Vec<&'a dyn ColorModel>,
    pub warnings: Vec<ColorWarning>,
    /// Compact only: the host gave a compare colour, so the compare block stands beside the area (Word's Colors
    /// dialog's New over Current). The Full layout always shows it.
    pub compare: bool,
    /// The compare block's current half shows no colour.
    pub no_current: bool,
    pub alpha: bool,
    pub dynamic_tracks: bool,
    pub eyedropper: bool,
    pub eyedropper_busy: bool,
<<<<<<< HEAD
    /// Compact only: the "More" menu at the hex row's end, which copies the shown colour.
    pub copy: bool,
=======
    pub keeps_incomplete_hex: bool,
    pub incomplete_hex_note: Option<Label>,
    /// The first show leaves the hex field unfocused (`ColorPicker::hex_unfocused`).
    pub hex_unfocused: bool,
    pub key: Option<String>,
    pub panel_error: Option<Label>,
    pub retry_panel: bool,
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
}

impl<'a> Body<'a> {
    /// Fills the container's body; what the children report is left in `got`.
    pub(super) fn run(&self, ui: &mut Ui, pass: &Pass<'a>, got: &mut Collected) {
        match self.layout {
            ColorPickerLayout::Compact => self.compact(ui, pass, got),
            ColorPickerLayout::Full => self.full(ui, pass, got),
            ColorPickerLayout::SystemPanel => self.system_panel(ui, pass, got),
        }
        if self.retry_panel {
            let words = Env::of(ui).words::<ColorPickerWords>();
            self.choose_button(ui, &words, got);
        }
        if let Some(error) = &self.panel_error {
            Text::new(error.clone()).tone(Tone::Bad).show(ui);
        }
    }

    fn system_panel(&self, ui: &mut Ui, pass: &Pass<'a>, got: &mut Collected) {
        let words = Env::of(ui).words::<ColorPickerWords>();
        Row::new().show(ui, |ui, _| {
            let _ = Swatch::new(words.new_color.clone(), pass.shown.color).show(ui);
            Field::new(words.hex.as_str().to_owned()).side(HexField::hash_label_in(ui)).show(ui, |ui, _| self.hex_field(ui, pass, &words, None, got));
            self.choose_button(ui, &words, got);
        });
        self.hex_note(ui, got);
    }

    fn choose_button(&self, ui: &mut Ui, words: &ColorPickerWords, got: &mut Collected) {
        let mut button = Button::new(words.choose_color.clone());
        if let Some(key) = &self.key {
            button = button.automation_key(format!("{key}.native"));
        }
        got.choose = button.show(ui).clicks > 0;
    }

    /// The space choice when the host binds a space, then the area at plot proportions and the strip, which set the
    /// width, over rows across it: the channel rows of one model, the opacity row, the working-values line with a
    /// bound space, the model switch, and the hex row with the screen-pick button and the "More" menu at its end.
    fn compact(&self, ui: &mut Ui, pass: &Pass<'a>, got: &mut Collected) {
        let words = Env::of(ui).words::<ColorPickerWords>();
        let model = self.models.iter().copied().find(|m| Some(m.id()) == pass.model);
        let visible: Vec<&dyn ColorModel> = model.into_iter().chain([pass.mode.model()]).collect();
        if let Some(space) = pass.space {
            let entries = [
                Entry::new(ShownSpace::Encoded, Label::from(words.srgb.as_str().to_owned())),
                Entry::new(ShownSpace::Linear, Label::from(words.linear.as_str().to_owned())),
            ];
            let out = Select::new(words.space.as_str().to_owned(), Bind::given(space), &entries).show(ui);
            if let Some(picked) = out.value() {
                got.space_pick = Some(*picked);
            }
        }
        Row::new().show(ui, |ui, _| {
            self.area_and_strip(ui, pass, &visible, AreaShape::Plot, got);
            if self.compare {
                self.compare_block(ui, pass, &words, got);
            }
        });
        if let Some(model) = model {
            FieldGroup::new(words.channels.as_str().to_owned()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                let values = pass.shown.shown_values(model, &pass.rules);
                for (i, channel) in model.channels().iter().enumerate() {
                    let mut row = ChannelRow::new(
                        channel_name(model, i, &visible),
                        Bind::given(pass.shows(f64::from(values.values[i]))),
                        ChannelRule::in_model(model, channel),
                    )
                    .short(channel.label)
                    .unit(ChannelUnit::of(channel.unit));
                    if self.dynamic_tracks {
                        row = row.track(model.track(i, &values));
                    }
                    if let Some(edit) = row.show(ui) {
                        got.adopt(edit, pass.shown, |v, mine| *mine = mine.with_channel(model, i, *v, &pass.rules));
                    }
                }
                self.alpha_row(ui, pass, &words, got);
            });
            if pass.space.is_some() {
                Self::working_line(ui, pass, &words);
            }
            if self.models.len() > 1 {
                let entries: Vec<Entry<&'static str>> = self.models.iter().map(|m| Entry::new(m.id(), Label::from(m.name()))).collect();
                let label = words.color_model.fill(&[("model", model.name())]);
                let out = Select::new(label, Bind::given(model.id()), &entries).show(ui);
                if let Some(picked) = out.value() {
                    got.model_pick = Some(*picked);
                }
            }
        }
        // The hex field at the row's start; the rest of the row puts the screen-pick button and the menu at its end.
        Row::new().fill_width().show(ui, |ui, _| {
<<<<<<< HEAD
            Field::new(words.hex.as_str().to_owned()).side(HexField::hash_label()).show(ui, |ui, _| self.hex_field(ui, pass, &words, None, got));
            Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                self.sample_button(ui, &words, got);
                self.copy_menu(ui, pass, &words);
            });
        });
    }

    /// The colour's linear values, muted, under the channel rows: what a host working in linear light stores,
    /// whichever space the rows show.
    fn working_line(ui: &mut Ui, pass: &Pass<'a>, words: &ColorPickerWords) {
        let muted = |text: String| Text::new(Label::from(text)).role(TypeRole::Caption).shade(Shade::Muted);
        Row::new().fill_width().show(ui, |ui, _| {
            muted(words.working_space.as_str().to_owned()).show(ui);
            if !pass.empty {
                let [r, g, b] = pass.shown.color.to_linear_rgb();
                Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| {
                    for value in [r, g, b] {
                        muted(format!("{value:.2}")).show(ui);
                    }
                });
            }
        });
    }

    /// The "More" menu: copies the shown colour as 8-bit RGB values or as a hex code, the values the rows show. It is
    /// disabled while the picker shows no colour, so nothing unseen is copied.
    fn copy_menu(&self, ui: &mut Ui, pass: &Pass<'a>, words: &ColorPickerWords) {
        if !self.copy {
            return;
        }
        let shown = pass.shown.hex(&pass.rules);
        let [r, g, b, _] = shown.0;
        let more = words.more.as_str().to_owned();
        let button =
            IconButton::new(IconId::new("more")).label(more.clone()).tooltip(more.clone()).popup(PopupKind::Menu).enabled(!pass.empty).show(ui);
        let _ = Menu::new(more).opened_by(&button.response, Trigger::Press).show(ui, |ui, cx| {
            if MenuItem::new(words.copy_rgb.as_str().to_owned()).show(ui).ran {
                cx.clipboard().put(&[ClipItem::Text(Arc::from(format!("{r}, {g}, {b}")))]);
            }
            if MenuItem::new(words.copy_hex.as_str().to_owned()).show(ui).ran {
                cx.clipboard().put(&[ClipItem::Text(Arc::from(shown.with_alpha(255).to_hex()))]);
            }
=======
            Field::new(words.hex.as_str().to_owned()).side(HexField::hash_label_in(ui)).show(ui, |ui, _| self.hex_field(ui, pass, &words, None, got));
            Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| self.sample_button(ui, &words, got));
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        });
        self.hex_note(ui, got);
    }

    /// The area in `shape` and the strip beside it, as tall as the area, for the mode of the pass.
    pub(super) fn area_and_strip(&self, ui: &mut Ui, pass: &Pass<'a>, visible: &[&dyn ColorModel], shape: AreaShape, got: &mut Collected) {
        let mode: AreaMode = pass.mode;
        let model = mode.model();
        let [across, down] = mode.area();
        let values = pass.shown.area_values(model, &pass.rules);
        let levels = pass.rules.web.then_some(WEB_LEVELS);
        Row::new().gap(Gap::Item).show(ui, |ui, _| {
            let mut area = ColorArea::new(Label::from(mode.name()), mode, Bind::given(values))
                .keep_primary_drag_on_escape(self.layout == ColorPickerLayout::Full)
                .names([channel_name(model, across, visible), channel_name(model, down, visible)])
                .shape(shape)
                .hide_marker_while_pressed(self.layout == ColorPickerLayout::Full)
                .mark_at_pointer(self.layout == ColorPickerLayout::Full);
            let mut strip = ColorStrip::new(channel_name(model, mode.strip(), visible), mode, Bind::given(values));
            if let Some(key) = &self.key {
                area = area.automation_key(format!("{key}.area"));
            }
            if let Some(levels) = levels {
                area = area.quantize(levels);
                strip = strip.quantize(levels);
            }
            let edit = area.show(ui);
            got.adopt(edit, pass.shown, |v, mine| *mine = mine.with_area_values(v, model, &[across, down], &pass.rules));
            let edit = strip.show(ui);
            got.adopt(edit, pass.shown, |v, mine| *mine = mine.with_area_values(v, model, &[mode.strip()], &pass.rules));
        });
    }

    /// The "Opacity" row, 0 to 100 % over the checkerboard, when the picker edits alpha.
    pub(super) fn alpha_row(&self, ui: &mut Ui, pass: &Pass<'a>, words: &ColorPickerWords, got: &mut Collected) {
        if !self.alpha {
            return;
        }
        let opaque = pass.shown.color.with_alpha(1.0);
        let row = ChannelRow::new(words.opacity.as_str().to_owned(), Bind::given(pass.shows(pass.shown.alpha_percent())), ChannelRule::ALPHA)
            .unit(ChannelUnit::Percent)
            .track(vec![opaque.with_alpha(0.0), opaque])
            .checker(true);
        if let Some(edit) = row.show(ui) {
            got.adopt(edit, pass.shown, |v, mine| *mine = mine.with_alpha(*v, &pass.rules));
        }
    }

    /// The hex field, at `sizing` when given. The picker's first show focuses it, its text selected. In the Compact
    /// layout (the tabbed Colors dialog) Enter in it commits the typed digits and does not reach the dialog's OK, as in
    /// the production Colors dialog. In the Full layout Enter commits the digits and confirms the dialog, as in the
    /// reference image editor's Color Picker, whose field shows lower-case digits (`ff8000`), reads short input (`12` is `000012`) and holds more
    /// than six digits to `ffffff`, which the output reports as [`HeldInput::Hex`]; the dialog then stays open for the alert.
    pub(super) fn hex_field(&self, ui: &mut Ui, pass: &Pass<'a>, words: &ColorPickerWords, sizing: Option<Sizing>, got: &mut Collected) {
        let full = self.layout == ColorPickerLayout::Full;
        let mut held = None;
        let field =
<<<<<<< HEAD
            TextField::hex(words.hex.as_str().to_owned(), Bind::given(pass.shows(pass.shown.hex(&pass.rules)))).empty(pass.shown.hex(&pass.rules));
        let field = if self.layout == ColorPickerLayout::Compact { field.submits() } else { field };
=======
            TextField::hex(words.hex.as_str().to_owned(), Bind::given(pass.shows(pass.shown.color.to_rgba()))).empty(pass.shown.color.to_rgba());
        let field = if full { field.short_input(true).lower_case(true).held_into(&mut held) } else { field.submits() };
        let field = if self.keeps_incomplete_hex { field.keeps_rejected() } else { field };
        let field = if let Some(key) = &self.key { field.automation_key(format!("{key}.hex")) } else { field };
>>>>>>> 4d3914f57033140a345d0ff3d1090d32961e02fb
        let edit = match sizing {
            Some(sizing) => field.sizing(sizing),
            None => field,
        }
        .show(ui);
        if held.is_some() {
            got.held = Some(HeldInput::Hex);
        }
        if pass.initial_focus && !pass.lab_lightness_first {
            focus::request(ui.ctx(), FocusTarget::Id(edit.response.id));
        }
        got.hex_unparsed |= edit.unparsed;
        // A draft applies through the host's constraint only: snapped as typed, the colour the field applied would come
        // back moved and the field would drop the draft. The commit goes through Only Web Colors' snap as well, so a
        // typed 123456 commits as 003366.
        let typing = Rules { web: false, ..pass.rules.clone() };
        // The commit takes the typed digits through the rules once, so a host constraint that is not idempotent does
        // not apply twice to the draft it already moved, and exact RGB commits the typed 8-bit value.
        got.adopt_typed(edit, pass.shown, &|v, mine| *mine = mine.with_hex(*v, &typing), &|v, mine| *mine = mine.with_typed_hex(*v, &pass.rules));
    }

    /// The host's note under the hex row while the field's text is no colour (`ColorPicker::incomplete_hex_note`).
    fn hex_note(&self, ui: &mut Ui, got: &Collected) {
        let Some(note) = self.incomplete_hex_note.clone().filter(|_| got.hex_unparsed) else { return };
        let note = Text::new(note).tone(Tone::Bad);
        let note = if let Some(key) = &self.key { note.automation_key(format!("{key}.hexNote")) } else { note };
        note.show(ui);
    }

    /// The screen-pick button; its press is the output's `screen_pick`.
    pub(super) fn sample_button(&self, ui: &mut Ui, words: &ColorPickerWords, got: &mut Collected) {
        if !self.eyedropper {
            return;
        }
        let label = words.sample_screen.as_str().to_owned();
        let out = ScreenPickButton::new().label(label.clone()).tooltip(label).enabled(!self.eyedropper_busy).show(ui);
        got.screen_pick = out.gesture;
    }
}
