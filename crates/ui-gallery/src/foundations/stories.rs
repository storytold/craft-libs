//! Stories of the Foundations cards.

use super::{Colours, EditPolicy, PointerLooks, Surfaces};
use craft_behavior::EditPolicy as Policy;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

// The colour roles of the story's own theme: the card shows the theme, mode and contrast it is drawn in.
#[story(Colours<'static>, covers = [], drive = Drive::Never, title = "Semantic")]
fn semantic(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let tokens = std::sync::Arc::clone(&Env::of(ui).tokens);
    Colours::new(&tokens).show(ui);
    StoryOutput::default()
}

// The colour roles of the suite default theme under a user's accent family (`RootEnv::accents`): copper, a deeper
// shade on light panels and a brighter one on dark ones, each mode under its own heading.
#[story(Colours<'static>, covers = [], drive = Drive::Never, title = "Accent family")]
fn accent_family(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    use craft_theme::{AccentSeeds, Appearance, Contrast, Mode, Rgba, Size, TextSize, builtins, resolve};
    use craft_ui::contract::Show as _;
    let seeds = AccentSeeds { light: Rgba::rgb(0xae, 0x54, 0x19), dark: Rgba::rgb(0xe5, 0x8a, 0x4e) };
    let Some(theme) = builtins().iter().find(|theme| theme.id.as_str() == craft_theme::SUITE_DEFAULT) else {
        return StoryOutput::default();
    };
    let theme = theme.with_accents(seeds);
    for (title, mode) in [("Light", Mode::Light), ("Dark", Mode::Dark)] {
        let appearance =
            Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
        craft_ui::display::Text::new(title.to_owned()).role(craft_ui::style::TypeRole::Heading).show(ui);
        Colours::new(&resolve(&theme, appearance, None).tokens).show(ui);
    }
    StoryOutput::default()
}

// Each surface kind in the story's own theme, with the ink that reads on it.
#[story(Surfaces<'static>, covers = [], drive = Drive::Never, title = "Surface kinds")]
fn surface_kinds(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Surfaces::new().show(ui);
    StoryOutput::default()
}

// The painted pointers at three scales, as the window takes them (canvas-w3's card, cv.K29).
#[story(PointerLooks, covers = [], drive = Drive::Never, title = "Pointer looks")]
fn pointer_looks(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    PointerLooks::new().show(ui);
    StoryOutput::default()
}

#[story(EditPolicy, covers = [], drive = Drive::Never, group = "Event log", title = "Write-through")]
fn write_through(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    EditPolicy::new(Policy::WriteThrough).show(ui);
    StoryOutput::default()
}

#[story(EditPolicy, covers = [], drive = Drive::Never, group = "Event log", title = "On commit")]
fn on_commit(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    EditPolicy::new(Policy::OnCommit).show(ui);
    StoryOutput::default()
}
