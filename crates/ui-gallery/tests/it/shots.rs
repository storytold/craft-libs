//! Scene screenshots of the ThemeCraft window for review. Does nothing unless `THEMECRAFT_SHOTS=<dir>` is set; then it
//! writes `<scene>-<mode>.png` for every scene in light and dark, plus the side-by-side and pick-tool shots.

use crate::menus::menu_item;
use crate::theme::workspace_unshown;
use craft_ui::testing::snapshot::Renderer;
use craft_ui::testing::{Fixture, trial};
use craft_ui_gallery::chrome::label_of;
use craft_ui_gallery::viewer::ViewCommands;
use std::path::Path;

/// Fires the menu path `names` (View > Scene > Components, ...) with real clicks.
fn choose(fixture: &mut Fixture, names: &[&str]) {
    for name in names {
        let item = menu_item(fixture, name);
        fixture.click(&item).settle();
    }
}

/// Renders the frames since the last call to `<dir>/<name>.png` and prints the path.
fn shoot(fixture: &mut Fixture, renderer: &mut Renderer, dir: &Path, name: &str) {
    fixture.settle();
    let paint = fixture.take_paint().expect("paint is recorded");
    let image = renderer.render(fixture.ctx(), paint).expect("the window renders");
    let path = dir.join(format!("{name}.png"));
    image.save(&path).expect("the image saves");
    println!("{}", path.display());
}

#[trial]
fn themecraft_scene_shots() {
    let Some(dir) = std::env::var_os("THEMECRAFT_SHOTS") else { return };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("the shots directory");
    let tmp = tempfile::tempdir().unwrap();
    let (_gallery, mut fixture) = workspace_unshown(tmp.path(), "", "theme", &[]);
    fixture.pixels_per_point(1.0).record_paint().room(egui::vec2(1440.0, 900.0)).settle();
    let mut renderer = Renderer::new();
    let scene = |command: ViewCommands| ["View".to_owned(), "Scene".to_owned(), label_of(command)];
    let pick = |fixture: &mut Fixture, path: &[String]| choose(fixture, &path.iter().map(String::as_str).collect::<Vec<_>>());
    for (mode, mode_name) in [("light", "Light"), ("dark", "Dark")] {
        pick(&mut fixture, &["View".to_owned(), "Mode".to_owned(), mode_name.to_owned()]);
        for (command, _) in ViewCommands::SCENES {
            pick(&mut fixture, &scene(command));
            let name = label_of(command).to_lowercase().replace(' ', "-");
            shoot(&mut fixture, &mut renderer, dir, &format!("{name}-{mode}"));
        }
    }
    pick(&mut fixture, &["View".to_owned(), "Mode".to_owned(), "Light".to_owned()]);
    pick(&mut fixture, &scene(ViewCommands::SceneComponents));
    pick(&mut fixture, &["View".to_owned(), "Mode".to_owned(), label_of(ViewCommands::SideBySide)]);
    shoot(&mut fixture, &mut renderer, dir, "components-side-by-side");
    pick(&mut fixture, &["View".to_owned(), "Mode".to_owned(), label_of(ViewCommands::Light)]);
    pick(&mut fixture, &["Theme".to_owned(), label_of(ViewCommands::PickTool)]);
    let button = fixture.by_label("Apply").expect("a primary Button (Apply) in the Components scene");
    fixture.click(&button);
    shoot(&mut fixture, &mut renderer, dir, "components-pick");
    renderer.finish();
}
