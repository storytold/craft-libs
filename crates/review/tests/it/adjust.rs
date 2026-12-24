//! `Adjust` on a review component's style.

use craft_review::ui::Avatar;
use craft_review::ui::avatar::AvatarStyle;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, trial};
use egui::vec2;
use std::cell::Cell;
use std::rc::Rc;

static SMALL: Adjust<AvatarStyle> = Adjust::new("test.small-avatar", |style, _| style.side /= 2.0);
static LARGE: Adjust<AvatarStyle> = Adjust::new("test.large-avatar", |style, _| style.side *= 2.0);

#[trial]
fn an_avatars_side_alone_makes_it_smaller_or_larger() {
    let sides = Rc::new(Cell::new([0.0; 3]));
    let seen = sides.clone();
    let mut fixture = Fixture::new(move |ui| {
        let avatar = || Avatar::new("Ada Byron");
        let shown = [avatar().show(ui), avatar().adjust(&SMALL).show(ui), avatar().adjust(&LARGE).show(ui)];
        seen.set(shown.map(|out| out.response.rect.height()));
    });
    fixture.room(vec2(300.0, 300.0)).settle();
    let [plain, small, large] = sides.get();
    assert!(small < plain * 0.75 && large > plain * 1.5, "{small} and {large} against {plain}");
}
