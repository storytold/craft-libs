//! Stories of the scheme colour menu.

use super::ThemeColorMenu;
use craft_drawingml::color::{ColorScheme, Rgba, SchemeSlot};
use craft_drawingml::theme::Theme;
use craft_ui::buttons::Button;
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::popover::Popover;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::focus::Initial;
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::{Key, Modifiers, Ui};

fn menu(ui: &mut Ui, data: &mut StoryData, scheme: &ColorScheme, none: Option<&'static str>, initial: Initial) -> StoryOutput {
    let shown = Stack::new().show(ui, |ui, _| {
        let opener = Button::new("Fill colour").show(ui);
        let popup = Popover::new("Fill colours", data.bind("open", false)).opened_by(&opener).initial_focus(initial);
        let mut popup = popup.show(ui, |ui, cx| {
            let mut menu = ThemeColorMenu::new("Fill colour", scheme);
            if let Some(label) = none {
                menu = menu.none(label);
            }
            menu.show(ui, cx)
        });
        let picked = popup.settle(|_, output| output.pick.is_some() || output.eyedropper.is_some()).unwrap_or(false);
        let mut output = StoryOutput::from(popup.output);
        output.clicked |= picked;
        output
    });
    shown.inner.unwrap_or_else(|| shown.output.into())
}

#[story(ThemeColorMenu<'static>, covers = [Default], drive = Drive::Never)]
fn theme_color_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    menu(ui, data, &Theme::default().colors, None, Initial::First)
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Never)]
fn theme_color_menu_none(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    menu(ui, data, &Theme::default().colors, Some("No Fill"), Initial::First)
}

fn type_hex(fixture: &mut Fixture) {
    let Some(opener) = fixture.by_label("Fill colour") else { return };
    fixture.click(&opener).settle();
    let Some(field) = fixture.by_role(Role::TEXT_INPUT).into_iter().next() else { return };
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("2E8BC0").settle();
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Custom(type_hex))]
fn theme_color_menu_hex(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    menu(ui, data, &Theme::default().colors, None, Initial::FirstField)
}

#[story(ThemeColorMenu<'static>, covers = [], drive = Drive::Never)]
fn theme_color_menu_tints(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let mut scheme = Theme::default().colors;
    scheme.set(SchemeSlot::Accent1, Rgba::rgb(20, 30, 40));
    scheme.set(SchemeSlot::Accent2, Rgba::rgb(100, 130, 160));
    scheme.set(SchemeSlot::Accent3, Rgba::rgb(230, 240, 250));
    menu(ui, data, &scheme, None, Initial::First)
}
