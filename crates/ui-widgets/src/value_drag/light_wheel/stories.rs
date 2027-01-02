//! Stories of `LightWheel`.

use super::{FACE, LightWheel};
use crate::contract::{Props as _, Show as _, Validity};
use crate::runtime::env::Message;
use crate::testing::{Drive, Grip, StoryData, StoryOutput, story};
use craft_behavior::Mixed;
use egui::Ui;

#[story(LightWheel<'static>, covers = [Default], drive = Drive::Drag(Grip::new(FACE)))]
fn light_wheel(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    LightWheel::new(data.bind("light", [45.0, 40.0])).label("Light direction").show(ui).into()
}

#[story(LightWheel<'static>, covers = [Mixed], drive = Drive::Never)]
fn light_wheel_mixed(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    LightWheel::new(data.bind_mixed("light", Mixed::Mixed)).label("Light direction").show(ui).into()
}

#[story(LightWheel<'static>, covers = [Invalid], drive = Drive::Never)]
fn light_wheel_invalid(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let check = |light: &[f64; 2]| if light[1] > 30.0 { Validity::Refuse(Message::new("Above the limit")) } else { Validity::Ok };
    LightWheel::new(data.bind("light", [45.0, 40.0]).check(check)).label("Light direction").show(ui).into()
}
