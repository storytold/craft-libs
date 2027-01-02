//! Stories of the balance wheel.

use super::{BalanceWheel, WELL};
use craft_ui::contract::{Props as _, Show as _, Validity};
use craft_ui::runtime::env::Message;
use craft_ui::testing::{Drive, Grip, StoryData, StoryOutput, story};
use egui::Ui;

#[derive(Clone, Debug, PartialEq)]
struct Values {
    offset: [f64; 2],
    lightness: f64,
}

#[story(BalanceWheel<'static>, covers = [Default], drive = Drive::Drag(Grip::new(WELL)))]
fn balance_wheel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    BalanceWheel::new("Balance", data.bind("offset", [0.0, 0.0])).show(ui).into()
}

#[story(BalanceWheel<'static>, covers = [], drive = Drive::Drag(Grip::new(WELL)), title = "Offset")]
fn balance_wheel_offset(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    BalanceWheel::new("Balance", data.bind("offset", [0.4, 0.3])).show(ui).into()
}

#[story(BalanceWheel<'static>, covers = [], drive = Drive::Drag(Grip::new(WELL)), title = "With lightness")]
fn balance_wheel_lightness(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let (values, at) = data.value_at("values", Values { offset: [0.0, 0.0], lightness: 0.0 });
    BalanceWheel::new("Balance", at.bind(&mut values.offset)).lightness(at.bind(&mut values.lightness), -1.0..=1.0).show(ui).into()
}

#[story(BalanceWheel<'static>, covers = [], drive = Drive::Never, title = "Disabled")]
fn balance_wheel_disabled(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    BalanceWheel::new("Balance", data.bind("offset", [0.2, 0.1])).enabled(false).show(ui).into()
}

#[story(BalanceWheel<'static>, covers = [], drive = Drive::Drag(Grip::new(WELL)), title = "Small")]
fn balance_wheel_small(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    ui.set_max_width(100.0);
    BalanceWheel::new("Balance", data.bind("offset", [0.0, 0.0])).show(ui).into()
}

#[story(BalanceWheel<'static>, covers = [Invalid], drive = Drive::Never)]
fn balance_wheel_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let refuse = |_: &[f64; 2]| Validity::Refuse(Message::new("Invalid balance"));
    BalanceWheel::new("Balance", data.bind("offset", [0.0, 0.0]).check(refuse)).show(ui).into()
}
