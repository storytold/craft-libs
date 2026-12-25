//! `DropVeil`'s window target under a modal layer, with a file filter.

use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, ShowContainer as _};
use craft_ui::popover::DropVeil;
use craft_ui::style::StyleCx;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Pos2, Response, Ui, Vec2};
use std::cell::RefCell;

/// A modal layer with an empty body, in the middle of the window.
#[derive(Component)]
#[component(container, unregistered)]
struct Modal {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Modal {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ModalStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Modal {}

/// The names of the files each drop of `files` gave the body of a veil that takes only images, `under_modal` or not,
/// while a modal layer is open over it.
fn landed_under_a_modal(under_modal: bool, files: &[&str]) -> Vec<Vec<String>> {
    let landed = RefCell::new(Vec::new());
    let mut frames = Frames::new();
    let mut show = |ui: &mut Ui| {
        let veil = DropVeil::new("Import images").under_modal(under_modal).accepting(|file| file.name.ends_with(".png"));
        let shown = veil.show_with_files(ui, |_, _| {});
        if let Some(dropped) = shown.output.dropped {
            landed.borrow_mut().push(dropped.files.iter().map(|file| file.name.clone()).collect::<Vec<_>>());
        }
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::modal()));
        Modal { common: Common::new(), props }.id_salt("modal").show(ui, |_, _| {});
    };
    frames.idle(2, &mut show);
    frames.hover_files(files);
    frames.frame(vec![moved(Pos2::new(40.0, 40.0))], &mut show);
    frames.frame(vec![], &mut show);
    frames.drop_files(files);
    frames.frame(vec![], &mut show);
    frames.frame(vec![], &mut show);
    landed.into_inner()
}

/// A window target that takes only images under a modal (production TextureCraft: Project Configuration lets images
/// through to Import Resources, which refuses other files) takes the images of a mixed drop, in order, and refuses a
/// drop with none; without `under_modal` the modal refuses them all.
#[trial]
fn an_images_only_veil_under_a_modal_takes_the_images_of_a_mixed_drop_and_refuses_the_rest() {
    let mixed = landed_under_a_modal(true, &["a.png", "notes.txt", "b.png"]);
    assert_eq!(mixed, vec![vec!["a.png".to_owned(), "b.png".to_owned()]], "the images of the drop land, and only they");
    assert!(landed_under_a_modal(true, &["notes.txt"]).is_empty(), "a drop with no image is refused");
    assert!(landed_under_a_modal(false, &["a.png"]).is_empty(), "by default the modal refuses the drop");
}
