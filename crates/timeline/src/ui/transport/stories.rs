//! Stories of the transport bar and the media controls.

use super::{MediaControls, TransportBar, TransportBarSettings, TransportButton};
use craft_behavior::IconId;
use craft_ui::contract::Show as _;
use craft_ui::display::Text;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Key, Modifiers, Ui};

#[story(TransportBar<'static>, covers = [Default], drive = Drive::Never)]
fn transport_bar(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (settings, settings_at) = data.value_at("settings", TransportBarSettings::default());
    TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(true).looping(true).settings(settings_at.bind(settings)).show(ui).into()
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_with_ends(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let buttons = [TransportButton::GoToIn, TransportButton::PlayStop, TransportButton::GoToOut, TransportButton::Record];
    TransportBar::new("Mixer transport", &buttons)
        .recording(true)
        .leading(|ui, _| {
            Text::new("00:00:12:15").show(ui);
        })
        .trailing(|ui, _| {
            Text::new("00:01:05:00").show(ui);
        })
        .show(ui)
        .into()
}

fn open_more(fixture: &mut Fixture) {
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::End, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Custom(open_more))]
fn transport_bar_overflow(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    craft_ui::testing::memory::scoped(ui, |ui| {
        // Story room narrow enough to show the overflow menu.
        ui.set_max_width(180.0);
        TransportBar::new("Narrow transport", &TransportButton::PROGRAM).show(ui)
    })
    .into()
}

#[story(TransportBar<'static>, covers = [], drive = Drive::Never)]
fn transport_bar_custom_toggle(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let button = TransportButton::custom_toggle("proxy", IconId::new("image"), "Toggle proxies");
    let buttons = [TransportButton::PlayStop, button.clone()];
    TransportBar::new("Transport with proxies", &buttons).toggled(&[button]).show(ui).into()
}

#[story(MediaControls, covers = [Default], drive = Drive::Never)]
fn media_controls(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    MediaControls::new("Media controls", 12.5, 65.0).trim((5.0, 55.0)).show(ui).into()
}
