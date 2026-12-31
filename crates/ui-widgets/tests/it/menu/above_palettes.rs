//! The menus of the main window's bar over a floating palette window: the palette stays shown, the menus show in windows
//! above it, and the pointer works across those windows and the main one as in one window.

use std::cell::RefCell;
use std::sync::Arc;

use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, ViewportCommand, ViewportId, ViewportInfo};

/// A floating palette in a window of its own.
#[derive(craft_ui::contract::Component)]
#[component(container)]
pub(crate) struct Floating {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Floating {
    /// The palette of the trials here: a tool window titled `palette`.
    pub(crate) fn palette() -> Self {
        let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::tool());
        Floating { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("palette")
    }
}

impl Component for Floating {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: FloatingStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

impl Container for Floating {}

/// The main window with File and Edit menus, File with an Export submenu, and a palette window at `palette` on the
/// desktop, which the main window's content starts at the origin of.
struct Bar {
    windows: Windows,
    palette: Rect,
    /// The rows that ran.
    ran: RefCell<Vec<&'static str>>,
    /// Whether the palette shows.
    shown: std::cell::Cell<Option<bool>>,
}

fn palette_shown(out: &Out, previous: Option<bool>) -> bool {
    let (palette, builder) = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("palette")).expect("the palette is open");
    let mut shown = previous.unwrap_or_else(|| builder.visible.unwrap_or(true));
    for (id, command) in &out.commands {
        if let (true, ViewportCommand::Visible(on)) = (id == palette, command) {
            shown = *on;
        }
    }
    shown
}

impl Bar {
    fn new(palette: Rect) -> Self {
        Self::on(Os::Linux, palette)
    }

    fn on(os: Os, palette: Rect) -> Self {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let main = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        windows.root_info(ViewportInfo { focused: Some(true), inner_rect: Some(main), ..ViewportInfo::default() });
        let bar = Bar { windows, palette, ran: RefCell::default(), shown: std::cell::Cell::new(None) };
        for _ in 0..4 {
            bar.frame(vec![]);
        }
        bar
    }

    /// One frame with `root` events in the main window. The palette shows after it.
    fn frame(&self, root: Vec<Event>) -> Out {
        let place = Some(self.palette);
        self.windows.child_info(ViewportInfo { focused: Some(false), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        let row = |ui: &mut egui::Ui, name: &'static str| {
            if MenuItem::new(name).show(ui).ran {
                self.ran.borrow_mut().push(name);
            }
        };
        let out = self.windows.frame(root, vec![], |ui| {
            let titles = vec![
                MenuTitle::new("File", |ui| {
                    row(ui, "New");
                    Menu::submenu_row(ui, "Export", |ui, _| {
                        for name in ["Pages", "Layers", "Selection"] {
                            row(ui, name);
                        }
                    });
                    row(ui, "Save");
                }),
                MenuTitle::new("Edit", |ui| row(ui, "Undo")),
            ];
            MenuBar::new("Main menu", titles).in_view(true).show(ui);
            let _ = Floating::palette().show(ui, |_, _| {});
        });
        self.shown.set(Some(palette_shown(&out, self.shown.get())));
        out
    }

    /// The windows above the palette in `out`.
    fn lifted(out: &Out) -> Vec<ViewportId> {
        let layer = |title: &Option<String>| title.as_deref().is_some_and(|title| title.starts_with("layer "));
        out.builders.iter().filter(|(_, builder)| layer(&builder.title)).map(|(id, _)| *id).collect()
    }

    /// A point on the text `name` that the window `viewport` paints in `out`, in that window's points.
    fn at(out: &Out, viewport: ViewportId, name: &str) -> Option<Pos2> {
        let shapes = out.shapes.iter().rev().find(|(id, _)| *id == viewport)?;
        shapes.1.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == name => Some(text.pos + text.galley.size() / 2.0),
            _ => None,
        })
    }

    /// The window above the palette that paints `name` in `out`, with the place of the text in it.
    fn lifted_at(out: &Out, name: &str) -> (ViewportId, Pos2) {
        let find = |window: ViewportId| Self::at(out, window, name).map(|at| (window, at));
        Self::lifted(out).into_iter().find_map(find).unwrap_or_else(|| panic!("{name} shows in a window above the palette"))
    }

    /// Runs `frames` frames, the first with `root` events, and returns the last. The palette shows in each.
    fn run(&self, root: Vec<Event>, frames: usize, when: &str) -> Out {
        let mut out = self.frame(root);
        assert_eq!(self.shown.get(), Some(true), "{when}: the palette shows in the first frame");
        for frame in 1..frames {
            out = self.frame(vec![]);
            assert_eq!(self.shown.get(), Some(true), "{when}: the palette shows in frame {frame}");
        }
        out
    }

    /// Opens File by a click on its title.
    fn open_file(&self) -> Out {
        let title = Self::at(&self.frame(vec![]), ViewportId::ROOT, "File").expect("the bar shows File");
        self.run(vec![moved(title)], 1, "over File");
        self.run(vec![press(title)], 1, "File pressed");
        self.run(vec![release(title)], 4, "File open")
    }
}

#[trial]
fn palette_visibility_starts_with_its_opening_builder() {
    for (initial, shown) in [(Some(false), false), (Some(true), true), (None, true)] {
        let windows = Windows::new();
        let palette = ViewportId::from_hash_of("palette");
        let frame = |commands: &[bool]| {
            windows.frame(Vec::new(), Vec::new(), |ui| {
                let mut builder = egui::ViewportBuilder::default().with_title("palette");
                if let Some(visible) = initial {
                    builder = builder.with_visible(visible);
                }
                ui.ctx().show_viewport_immediate(palette, builder, |_, _| {});
                for &visible in commands {
                    ui.ctx().send_viewport_cmd_to(palette, ViewportCommand::Visible(visible));
                }
            })
        };
        assert_eq!(palette_shown(&frame(&[]), None), shown, "the opening builder sets visibility without commands");
        assert!(palette_shown(&frame(&[false, true]), Some(shown)), "the last visibility command wins");
        assert!(palette_shown(&frame(&[]), Some(true)), "a later builder does not reset live visibility");
    }
}

/// A submenu that opens over a palette from a menu above it shows in a window of its own, whether the palette lies under
/// both menus or under the edge between them. The palette shows in every frame, and a click in the submenu runs its row
/// once.
#[trial]
fn a_submenu_above_a_palette_keeps_the_palette_and_runs_its_row() {
    let corner = |x: f32, y: f32| Rect::from_min_max(Pos2::new(x, y), Pos2::new(700.0, 500.0));
    for palette in [corner(0.0, 30.0), corner(40.0, 60.0)] {
        let bar = Bar::new(palette);
        let out = bar.open_file();
        assert_eq!(Bar::lifted(&out).len(), 1, "{palette}: File shows above the palette");
        let (menu, export) = Bar::lifted_at(&out, "Export");
        bar.windows.send(menu, vec![moved(export)]);
        let out = bar.run(vec![], 6, "the submenu opens");
        assert_eq!(Bar::lifted(&out).len(), 2, "{palette}: both menus show above the palette");
        let (submenu, layers) = Bar::lifted_at(&out, "Layers");
        assert_ne!(submenu, menu, "{palette}: the submenu has a window of its own");
        assert!(bar.windows.in_front(submenu, menu), "{palette}: the submenu's window is in front of the menu's");
        bar.windows.send(menu, vec![Event::PointerGone]);
        bar.windows.send(submenu, vec![moved(layers)]);
        bar.run(vec![], 2, "over the submenu");
        bar.windows.send(submenu, vec![press(layers)]);
        bar.run(vec![], 1, "the row pressed");
        bar.windows.send(submenu, vec![release(layers)]);
        let out = bar.run(vec![], 30, "the menus close");
        assert_eq!(*bar.ran.borrow(), ["Layers"], "{palette}: the row runs once");
        assert!(Bar::lifted(&out).is_empty(), "{palette}: no window stays above the palette");
    }
}

/// On Windows, where a window has no transparency, the window that shows a menu above a palette closes as the menu starts
/// to fade out. Elsewhere that window fades with the menu. The palette shows in every frame on both.
#[trial]
fn a_menu_above_a_palette_fades_out_in_the_main_window_alone_on_windows() {
    let [linux, windows] = [Os::Linux, Os::Windows].map(|os| {
        let bar = Bar::on(os, Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(700.0, 500.0)));
        let title = Bar::at(&bar.frame(vec![]), ViewportId::ROOT, "File").expect("the bar shows File");
        bar.run(vec![moved(title)], 1, "over File");
        bar.run(vec![press(title)], 1, "File pressed");
        let row_alpha = |out: &Out, window: ViewportId| {
            let (_, shapes) = out.shapes.iter().rev().find(|(id, _)| *id == window)?;
            shapes.iter().find_map(|shape| {
                let egui::Shape::Text(text) = shape else { return None };
                if text.galley.text() != "Save" {
                    return None;
                }
                let vertex = text.galley.rows.iter().flat_map(|row| &row.row.visuals.mesh.vertices).map(|vertex| vertex.color).next();
                let ink = text.override_text_color.or(vertex.filter(|color| *color != egui::Color32::PLACEHOLDER)).unwrap_or(text.fallback_color);
                Some(text.opacity_factor * f32::from(ink.a()))
            })
        };
        let frames = |events: Vec<Event>, when: &str| {
            let first = bar.run(events, 1, when);
            std::iter::once(first)
                .chain((0..40).map(|_| bar.run(vec![], 1, when)))
                .map(|out| {
                    let lifts = Bar::lifted(&out);
                    (lifts.len(), row_alpha(&out, ViewportId::ROOT), lifts.into_iter().find_map(|window| row_alpha(&out, window)))
                })
                .collect::<Vec<_>>()
        };
        let opening = frames(vec![release(title)], "File opens");
        let Some(&(1, _, Some(open_alpha))) = opening.last() else { panic!("{os:?}: the open menu paints its row above the palette") };
        let closing = frames(vec![key_press(Key::Escape, Modifiers::NONE)], "File closes");
        assert_eq!(closing.last(), Some(&(0, None, None)), "{os:?}: the closed menu has neither a window nor a painted row");
        if os == Os::Windows {
            let fading_in_owner =
                closing.iter().any(|(lifts, opacity, _)| *lifts == 0 && opacity.is_some_and(|alpha| alpha > 0.0 && alpha < open_alpha));
            assert!(fading_in_owner, "the menu still paints with intermediate opacity in its owner after the lift closes: {closing:?}");
        }
        closing.iter().map(|(lifts, _, _)| lifts).sum::<usize>()
    });
    // The frame that reads Escape still shows the open menu.
    assert!(windows <= 2 && linux > 4, "the window shows for {windows} frames after Escape on Windows, {linux} elsewhere");
}

/// Whether an opaque fill that `window` paints in `out` reaches all four corners of the window.
pub(crate) fn fills_corners(windows: &Windows, out: &Out, window: ViewportId) -> bool {
    let size = windows.facts(window).inner_rect.expect("the window has a place").size();
    let (_, shapes) = out.shapes.iter().rev().find(|(id, _)| *id == window).expect("the window paints");
    shapes.iter().any(|shape| {
        let egui::Shape::Rect(fill) = shape else { return false };
        let square = fill.corner_radius == egui::CornerRadius::ZERO && fill.blur_width == 0.0;
        square && fill.fill.is_opaque() && fill.rect.contains_rect(Rect::from_min_size(Pos2::ZERO, size))
    })
}

/// The root of a theme with rounded menus; the default theme is square.
pub(crate) fn rounded_root() -> RootEnv {
    RootEnv::default().theme(craft_theme::ThemeId::parse("craft.pro").expect("a built-in theme id"))
}

/// The window that shows a rounded menu above a palette is filled up to its corners on Windows, where an unpainted part
/// of a window is black. Elsewhere the corners stay clear.
#[trial]
fn a_menu_above_a_palette_leaves_no_corner_of_its_window_unpainted_on_windows() {
    for (os, filled) in [(Os::Windows, true), (Os::Linux, false), (Os::Mac, false)] {
        let bar = Bar::on(os, Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(700.0, 500.0)));
        bar.windows.root_env(rounded_root());
        let out = bar.open_file();
        let (menu, _) = Bar::lifted_at(&out, "Save");
        assert_eq!(fills_corners(&bar.windows, &out, menu), filled, "{os:?}");
    }
}

/// With a menu open above a palette, the pointer moving from the menu's window onto another title of the bar opens that
/// title's menu above the palette, and a press on a title released over a row of the menu's window runs the row.
#[trial]
fn the_bar_follows_the_pointer_out_of_and_into_a_menu_above_a_palette() {
    let bar = Bar::new(Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(700.0, 500.0)));
    let out = bar.open_file();
    let edit = Bar::at(&out, ViewportId::ROOT, "Edit").expect("the bar shows Edit");
    let (menu, save) = Bar::lifted_at(&out, "Save");
    bar.windows.send(menu, vec![moved(save)]);
    bar.run(vec![], 2, "over the menu");
    bar.windows.send(menu, vec![Event::PointerGone]);
    bar.run(vec![moved(edit - Vec2::X)], 1, "onto Edit");
    let out = bar.run(vec![moved(edit)], 5, "across Edit");
    Bar::lifted_at(&out, "Undo");
    assert!(Bar::at(&out, ViewportId::ROOT, "Save").is_none(), "File closed");

    let bar = Bar::new(Rect::from_min_max(Pos2::new(0.0, 30.0), Pos2::new(700.0, 500.0)));
    let title = Bar::at(&bar.frame(vec![]), ViewportId::ROOT, "File").expect("the bar shows File");
    bar.run(vec![moved(title)], 1, "over File");
    let out = bar.run(vec![press(title)], 5, "File held");
    let (menu, save) = Bar::lifted_at(&out, "Save");
    // The main window has the press, so its window system keeps sending it the pointer until the release.
    let place = bar.windows.facts(menu).inner_rect.expect("the menu's window has a place");
    let save = save + place.min.to_vec2();
    bar.run(vec![moved(save)], 2, "the press over the row");
    let out = bar.run(vec![release(save)], 30, "released over the row");
    assert_eq!(*bar.ran.borrow(), ["Save"], "the row under the release runs once");
    assert!(Bar::lifted(&out).is_empty(), "no window stays above the palette");
}
