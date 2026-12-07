//! Scene D, module and browse (LightCraft): the module picker, the library's folders, a photo grid with its toolbar,
//! the filmstrip, and the right column's histogram and Quick Develop sliders. Proportions follow Lightroom Classic's
//! Library module (reference-docs/text/lightcraft).

mod histogram;
mod library;
mod panels;

use craft_ui::choice::Segmented;
use craft_ui::contract::{Entry, MemoView, Remember as _, Show as _, ShowContainer as _, Tracked};
use craft_ui::display::{Divider, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::runtime::env::Env;
use egui::{Rect, Ui, pos2};

/// The modules of the picker, in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::PlainData)]
enum Module {
    #[default]
    Library,
    Develop,
    Map,
    Book,
    Slideshow,
    Print,
    Web,
}

const MODULES: [(Module, &str); 7] = [
    (Module::Library, "Library"),
    (Module::Develop, "Develop"),
    (Module::Map, "Map"),
    (Module::Book, "Book"),
    (Module::Slideshow, "Slideshow"),
    (Module::Print, "Print"),
    (Module::Web, "Web"),
];

/// The scene's view state: each part is its own tracked value, so a region reruns only when what it shows changed.
#[derive(Clone, Default)]
struct Scene {
    module: Tracked<Module>,
    places: Tracked<panels::Places>,
    library: Tracked<library::Library>,
    develop: Tracked<panels::Develop>,
}

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    Stack::new().fill().show(ui, |ui, cx| {
        let scene = cx.keep::<Scene>();
        let room = ui.max_rect();
        let control = Env::of(ui).tokens.size.control.md;
        let top = control * 1.5;
        let film = (room.height() * 0.16).max(control * 4.0);
        let tools = control * 1.5;
        let left = (room.width() * 0.18).max(control * 6.0);
        let right = (room.width() * 0.14).max(control * 6.0);
        let (x0, x1, x2, x3) = (room.left(), room.left() + left, room.right() - right, room.right());
        let (y0, y1, y2, y3) = (room.top(), room.top() + top, room.bottom() - film, room.bottom());
        let part = |ui: &mut Ui, rect: Rect, body: &mut dyn FnMut(&mut Ui)| {
            Stack::new().fill().show_at(ui, rect, |ui, _| body(ui));
        };
        part(ui, Rect::from_min_max(pos2(x0, y0), pos2(x3, y1)), &mut |ui| {
            let _ = MemoView::new("browse.modules", &mut scene.module, modules).show(ui);
        });
        part(ui, Rect::from_min_max(pos2(x0, y1), pos2(x1, y2)), &mut |ui| {
            let _ = MemoView::new("browse.places", &mut scene.places, panels::places).show(ui);
        });
        part(ui, Rect::from_min_max(pos2(x1, y1), pos2(x2, y2 - tools)), &mut |ui| {
            let _ = MemoView::new("browse.grid", &mut scene.library, library::grid).show(ui);
        });
        part(ui, Rect::from_min_max(pos2(x1, y2 - tools), pos2(x2, y2)), &mut |ui| {
            let _ = MemoView::new("browse.tools", &mut scene.library, library::toolbar).show(ui);
        });
        part(ui, Rect::from_min_max(pos2(x2, y1), pos2(x3, y2)), &mut |ui| {
            let _ = MemoView::new("browse.develop", &mut scene.develop, panels::develop).show(ui);
        });
        part(ui, Rect::from_min_max(pos2(x0, y2), pos2(x3, y3)), &mut |ui| {
            let _ = MemoView::new("browse.film", &mut scene.library, library::filmstrip).show(ui);
        });
    });
}

/// The identity text and the module picker.
fn modules(module: &mut &mut Tracked<Module>, ui: &mut Ui) {
    let entries: Vec<_> = MODULES.iter().map(|(value, name)| Entry::new(*value, *name).enabled(*value != Module::Web)).collect();
    Row::new().fill_width().show(ui, |ui, _| {
        Text::new("LightCraft").show(ui);
        Divider::vertical().show(ui);
        Segmented::new("Module", craft_ui::contract::bind_tracked!(module), &entries).show(ui);
    });
}
