//! `Adjust` on a review component's style.

use craft_review::comments::ThreadId;
use craft_review::ui::Avatar;
use craft_review::ui::avatar::AvatarStyle;
use craft_review::ui::thread::{CommentPin, CommentPins, PinStyle};
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::{Adjust, Flags, Stateful, StyleColor};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Key, Modifiers, Shape, pos2, vec2};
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

const PLAIN: StyleColor = StyleColor(Color32::from_rgb(0, 120, 120));
const OWN: StyleColor = StyleColor(Color32::from_rgb(200, 0, 200));

/// The fills of a pin at rest and with the keyboard focus.
fn fills(adjust: Option<&'static Adjust<PinStyle>>) -> [Vec<Color32>; 2] {
    let mut fixture = Fixture::new(move |ui| {
        let scope = |o: &mut Overrides| {
            if let Some(adjust) = adjust {
                o.adjust(adjust);
            }
        };
        let pin =
            CommentPin { id: ThreadId(1), point: pos2(100.0, 100.0), author: "Ana", text: "Here", color: [0; 3], unread: false, resolved: false };
        let _ = with_env(ui, scope, |ui| CommentPins::new("Pins", &[pin], "Bo").show(ui));
    });
    fixture.room(vec2(300.0, 300.0)).settle();
    let filled = |shape: Shape| if let Shape::Rect(rect) = shape { (rect.fill.a() > 0).then_some(rect.fill) } else { None };
    let rest = fixture.frame_shapes().into_iter().filter_map(filled).collect();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    [rest, fixture.frame_shapes().into_iter().filter_map(filled).collect()]
}

/// A pin has no focus ring: its fill shows the keyboard focus.
#[trial]
fn a_pin_shows_the_focus_in_every_fill() {
    static ONE: Adjust<PinStyle> = Adjust::new("test.pin-one-fill", |style, _| style.fill = Stateful::new(PLAIN));
    static MOVED: Adjust<PinStyle> = Adjust::new("test.pin-own-focus", |style, _| style.fill = Stateful::new(PLAIN).when(Flags::FOCUS_VISIBLE, OWN));
    let [_, shared] = fills(None);
    let [rest, one] = fills(Some(&ONE));
    assert!(rest.contains(&PLAIN.0) && !one.contains(&PLAIN.0) && one.iter().any(|fill| shared.contains(fill)), "{rest:?}, {one:?}, not {shared:?}");
    let [rest, moved] = fills(Some(&MOVED));
    assert!(rest.contains(&PLAIN.0) && moved.contains(&OWN.0), "{rest:?}, {moved:?}");
}
