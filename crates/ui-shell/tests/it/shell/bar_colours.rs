//! A window's bars paint the colours a theme gives them one by one, and the chrome's colour without one: the bars
//! themselves, and the shell's panes under them, so a bar smaller than its pane leaves no band of another colour.

use craft_theme::{ColorToken, ModeChoice, Rgba};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::{ShowContainer as _, Tracked};
use craft_ui::rails::{LastUsed, RailTool, ToolRail, ToolSlot};
use craft_ui::runtime::commands::EditCommands;
use craft_ui::runtime::env::{RootEnv, WindowKey};
use craft_ui::shell::{AppShell, Caption, CaptionFamily, Captions, Frame, Slot, Title, TitleBar};
use craft_ui::style::SurfaceKind;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Rect, Shape, Ui, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const CHROME: Color32 = Color32::from_rgb(0x30, 0x34, 0x3c);
const MENU_BAR: Color32 = Color32::from_rgb(0x5a, 0x14, 0x14);
const OPTIONS_BAR: Color32 = Color32::from_rgb(0x14, 0x4a, 0x1c);
const TOOL_BAR: Color32 = Color32::from_rgb(0x16, 0x2a, 0x66);
const STATUS_BAR: Color32 = Color32::from_rgb(0x4a, 0x1a, 0x5a);

/// The places `show` draws, by name.
type Places = Vec<(&'static str, Rect)>;

/// The app's environment under a theme that sets the chrome and, when `own`, each bar too.
fn themed(own: bool) -> RootEnv {
    let base = craft_theme::builtins().iter().find(|theme| theme.id.as_str() == craft_theme::SUITE_DEFAULT);
    let mut theme = base.expect("the suite's default theme").clone();
    let bars = [
        (ColorToken::SurfaceMenuBar, MENU_BAR),
        (ColorToken::SurfaceOptionsBar, OPTIONS_BAR),
        (ColorToken::SurfaceToolBar, TOOL_BAR),
        (ColorToken::SurfaceStatusBar, STATUS_BAR),
    ];
    let set = bars.into_iter().filter(|_| own).chain([(ColorToken::SurfaceChrome, CHROME)]);
    theme.pins.dark.colors.extend(set.map(|(token, color)| (token, Rgba(color.to_array()))));
    RootEnv::new().library_theme(Arc::new(theme)).mode(ModeChoice::Dark)
}

/// The colour that shows at each place of `show` under [`themed`]: the last fill that covers the whole place.
fn shown(own: bool, show: impl Fn(&mut Ui) -> Places + 'static) -> Vec<(&'static str, Option<Color32>)> {
    let places = Rc::new(RefCell::new(Places::new()));
    let seen = Rc::clone(&places);
    let mut fixture = Fixture::new(move |ui| *seen.borrow_mut() = show(ui));
    fixture.root(themed(own));
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    let fills: Vec<(Rect, Color32)> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(part) if part.fill.a() == u8::MAX => Some((part.rect.expand(1.0), part.fill)),
            _ => None,
        })
        .collect();
    let places = places.borrow();
    places.iter().map(|&(name, place)| (name, fills.iter().rev().find(|(rect, _)| rect.contains_rect(place)).map(|(_, fill)| *fill))).collect()
}

/// Each bar of the library on its own, outside a shell.
fn bars(ui: &mut Ui) -> Places {
    let slots = Tracked::new(vec![ToolSlot::new(0, vec![RailTool::new(0u8, EditCommands::Undo)])]);
    let mut places = vec![("title bar", TitleBar::new().show_titled(ui, Title::new("Landscape"), |_, _| {}, |_, _| {}).response.rect)];
    for (name, kind) in [("options bar", BarKind::Options), ("tool bar", BarKind::Tool), ("status bar", BarKind::Status)] {
        places.push((name, Bar::new(name, kind).show(ui, |_, _| {}).output.response.rect));
    }
    places.push(("tool rail", ToolRail::new("Tools", &slots, &0, &Tracked::new(LastUsed::default())).show_rail(ui, |_, _| {}).response.rect));
    places
}

/// A shell whose slots hold nothing, so only their panes paint there.
fn panes(ui: &mut Ui) -> Places {
    let shell = AppShell::new(WindowKey::main())
        .title_bar(|_| None, |_, _, ()| {})
        .options_bar(true, |_| None, |_, _, ()| {})
        .top(Slot::new("ribbon"), |_| None, |_, _, ()| {})
        .start(Slot::new("tools"), |_| None, |_, _, ()| {})
        .end(Slot::new("rail"), |_| None, |_, _, ()| {})
        .status(true, |_| None, |_, _, ()| {})
        .body(|_, _, ()| {});
    shell.show(ui, &mut ()).regions.slots.iter().map(|(key, rect)| (*key, *rect)).collect()
}

#[trial]
fn each_bar_paints_its_own_colour_and_the_chrome_without_one() {
    let own = [("title bar", MENU_BAR), ("options bar", OPTIONS_BAR), ("tool bar", TOOL_BAR), ("status bar", STATUS_BAR), ("tool rail", TOOL_BAR)];
    assert_eq!(shown(true, bars), own.map(|(name, color)| (name, Some(color))));
    assert_eq!(shown(false, bars), own.map(|(name, _)| (name, Some(CHROME))), "a theme that sets the chrome alone");
}

/// The pane of a slot the shell knows the bar of takes that bar's colour; a host's own top slot stays the chrome.
#[trial]
fn each_slots_pane_paints_the_colour_of_the_bar_it_holds() {
    let mut own = shown(true, panes);
    own.sort_by_key(|(name, _)| *name);
    let expected =
        [("options", OPTIONS_BAR), ("rail", TOOL_BAR), ("ribbon", CHROME), ("status", STATUS_BAR), ("title", MENU_BAR), ("tools", TOOL_BAR)];
    assert_eq!(own, expected.map(|(name, color)| (name, Some(color))));
    assert!(shown(false, panes).iter().all(|(_, color)| *color == Some(CHROME)), "a theme that sets the chrome alone");
}

/// A lit KDE window button cuts its glyph out of its disc in the colour of the bar it stands on, also when the host
/// gives the bar another surface.
#[trial]
fn a_lit_window_buttons_glyph_takes_the_colour_of_its_bar() {
    for (surface, color) in [(SurfaceKind::MenuBar, MENU_BAR), (SurfaceKind::Chrome, CHROME)] {
        let mut fixture = Fixture::new(move |ui| {
            let layout = craft_window::Layout { left: Vec::new(), right: vec![Caption::Minimize, Caption::Close] };
            let frame = Frame::Integrated(Captions { family: CaptionFamily::Breeze, layout });
            TitleBar::new().frame(frame).surface(surface).show_titled(ui, Title::new("Landscape"), |_, _| {}, |_, _| {});
        });
        fixture.root(themed(true)).room(Vec2::new(600.0, 60.0)).settle();
        let button = fixture.by_label("Minimize").expect("the Minimize button").rect;
        fixture.frame(vec![moved(button.center())]);
        fixture.settle();
        // The Breeze glyph is an open line, so its colour is the path's stroke.
        let glyph = fixture.frame_shapes().into_iter().find_map(|shape| match shape {
            Shape::Path(path) if button.contains_rect(path.visual_bounding_rect()) => Some(path.stroke.color),
            _ => None,
        });
        assert_eq!(glyph, Some(ColorMode::Solid(color)), "on {surface:?} the glyph has the bar's colour");
    }
}
