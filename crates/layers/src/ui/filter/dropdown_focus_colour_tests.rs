//! photocraft#18650: right after a pick with the mouse, the filter-type select's focus edge is the blue the reference
//! application shows in each of PhotoCraft's four grey themes; keyboard focus keeps the focus line.

use craft_host::{AppInfo, Host};
use craft_layers::ui::filter::{FilterBy, LayerFilter, LayerFilterBar};
use craft_theme::{AppId, Appearance, Contrast, Mode, Size, TextSize, ThemeId, builtins};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Key, Modifiers, Rect, Shape, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// PhotoCraft's four grey themes (Dark, Medium Dark, Medium Light, Light) and the focus edge the reference
/// application shows after a pick in each (measured, plan/specs/panel-layers-filter-row-look-light-themes-icon.md §2.4).
const MEASURED: [(&str, Mode, [u8; 3]); 4] = [
    ("craft.pro", Mode::Dark, [0x0f, 0x64, 0xd2]),
    ("craft.artcraft", Mode::Dark, [0x0f, 0x64, 0xd2]),
    ("craft.pro-light-gray", Mode::Light, [0x14, 0x73, 0xe6]),
    ("craft.pro", Mode::Light, [0x1e, 0x76, 0xe3]),
];

fn fixture(theme: &str, mode: Mode) -> (Fixture, Rc<RefCell<LayerFilter>>) {
    let filter = Rc::new(RefCell::new(LayerFilter::default()));
    let shown = Rc::clone(&filter);
    let mut fixture = Fixture::new(move |ui| {
        let _ = LayerFilterBar::new(Bind::bound(&mut *shown.borrow_mut())).show(ui);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "0" }).build()));
    fixture.theme_id(ThemeId::parse(theme).expect("a built-in theme id")).theme(mode, Contrast::Standard).room(Vec2::new(420.0, 120.0));
    fixture.settle();
    (fixture, filter)
}

/// The colour of the stroked rectangle that fits the select's box closest: its edge.
fn edge(fixture: &mut Fixture) -> Color32 {
    let select = fixture.by_label("Filter type").expect("the type select is shown").rect;
    fn rects(shape: &Shape, out: &mut Vec<(Rect, Color32)>) {
        match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color.a() > 0 => out.push((r.rect, r.stroke.color)),
            Shape::Vec(shapes) => shapes.iter().for_each(|s| rects(s, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    fixture.frame_shapes().iter().for_each(|s| rects(s, &mut found));
    let off = |r: &Rect| (r.min - select.min).length() + (r.max - select.max).length();
    let (rect, color) = found.into_iter().min_by(|a, b| off(&a.0).total_cmp(&off(&b.0))).expect("the select draws a stroked box");
    assert!(off(&rect) < 3.0, "the edge {rect:?} is the select's box {select:?}");
    color
}

/// Within a few levels of `want` on each channel.
fn near(got: Color32, want: [u8; 3]) -> bool {
    [got.r(), got.g(), got.b()].iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 3)
}

fn focus_line(theme: &str, mode: Mode) -> Color32 {
    let def = builtins().iter().find(|def| def.id.as_str() == theme).expect("a built-in theme");
    let appearance = Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    let app = AppId::parse("photocraft").expect("PhotoCraft's app id");
    let [r, g, b, _] = craft_theme::resolve(def, appearance, Some(&app)).tokens.color.line.focus.0;
    Color32::from_rgb(r, g, b)
}

#[trial]
fn a_mouse_pick_leaves_the_measured_focus_edge_in_each_grey_theme() {
    for (theme, mode, want) in MEASURED {
        let (mut fixture, filter) = fixture(theme, mode);
        let select = fixture.by_label("Filter type").expect("the type select is shown");
        fixture.click(&select);
        fixture.idle(3);
        let entry = fixture.by_label("Smart Object").expect("Smart Object is offered");
        fixture.click(&entry);
        fixture.idle(3);
        assert_eq!(filter.borrow().by, FilterBy::SmartObject, "{theme} {mode:?}: the pick took");
        let got = edge(&mut fixture);
        assert!(near(got, want), "{theme} {mode:?}: the edge after a pick is {got:?}, the reference shows {want:02x?}");
    }
}

#[trial]
fn keyboard_focus_keeps_the_focus_line() {
    for (theme, mode, want) in MEASURED {
        let (mut fixture, _) = fixture(theme, mode);
        // Tab reaches the type select first: the bar's first control.
        fixture.key(Key::Tab, Modifiers::NONE).idle(3);
        let (got, line) = (edge(&mut fixture), focus_line(theme, mode));
        assert_eq!(got, line, "{theme} {mode:?}: keyboard focus draws the focus line");
        if !near(line, want) {
            assert!(!near(got, want), "{theme} {mode:?}: keyboard focus does not take the pick's colour");
        }
    }
}
