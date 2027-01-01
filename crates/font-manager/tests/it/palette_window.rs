//! The font picker in a floating palette window: its list shows in a window of its own, and the name field keeps the keys.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_behavior::Preview;
use craft_font_manager::picker::{FilterLayout, FontFilters, FontPicker, FontPickerSettings, FontScript};
use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_ui::contract::{Bind, Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandRef, Scope};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::{Out, Windows};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, ViewportCommand, ViewportId, ViewportInfo};

use super::picker::catalog_of;

/// More frames than the app waits for a focus on its way between two of its windows.
const PAST_THE_WAIT: usize = 40;

/// A floating palette in a window of its own.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Floating {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Floating {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = egui::Response;

    fn style(_: &StyleCx<'_>, _: FloatingStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(240.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

impl Container for Floating {}

impl Floating {
    fn palette() -> Self {
        let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::tool());
        Floating { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("palette")
    }
}

/// The main window and a focused palette window of an app on `os`.
fn palette_windows(os: Os) -> Windows {
    let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    let place = Some(Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 160.0)));
    windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
    windows.root_info(ViewportInfo {
        focused: Some(false),
        inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
        ..ViewportInfo::default()
    });
    windows
}

/// The window the frame `out` shows the palette in.
fn palette_of(out: &Out) -> ViewportId {
    out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("palette")).expect("the palette is open").0
}

/// The Script menu of a palette's font list shows in a window of its own, over the list's window. While it is open, a
/// pointer that the window system reports to the list's window too previews none of the families under the menu. The
/// family under the pointer previews once the menu has closed, and its preview ends when the menu opens over it.
#[trial]
fn a_filter_menus_window_over_a_palettes_font_list_keeps_the_pointer() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let windows = palette_windows(os);
        let catalog = catalog_of(&[epaint_default_fonts::HACK_REGULAR]);
        let served: Vec<String> = (1..=12).map(|n| format!("Served {n:02}")).collect();
        let held = RefCell::new(("Hack".to_owned(), FontPickerSettings::default(), FontFilters::default()));
        let (field, preview) = (Cell::new(Rect::NOTHING), RefCell::new(None::<String>));
        let frames = |count: usize| -> Out {
            let frame = || {
                windows.frame(vec![], vec![], |ui| {
                    Floating::palette().show(ui, |ui, _| {
                        let (family, settings, filters) = &mut *held.borrow_mut();
                        let out = FontPicker::new("Font family", Bind::bound(family), &catalog)
                            .settings(Bind::bound(settings))
                            .filters(Bind::bound(filters))
                            .filter_layout(FilterLayout::Toolbar)
                            .served(&served)
                            .scripts(&FontScript::ALL)
                            .show(ui);
                        field.set(out.edit.response.rect);
                        match out.preview {
                            Preview::Shows(family) => *preview.borrow_mut() = Some(family),
                            Preview::Ended => *preview.borrow_mut() = None,
                            _ => {}
                        }
                    });
                })
            };
            (1..count).fold(frame(), |_, _| frame())
        };
        let palette = palette_of(&frames(4));
        windows.focus(palette);
        let click = |window: ViewportId, at: Pos2| {
            for event in [moved(at), press(at), release(at)] {
                windows.send(window, vec![event]);
                frames(1);
            }
            frames(PAST_THE_WAIT)
        };
        // The list's window and the menu's, in the order they opened.
        let popups = |out: &Out| -> Vec<ViewportId> {
            out.builders.iter().map(|(id, _)| *id).filter(|id| ![ViewportId::ROOT, palette].contains(id)).collect()
        };
        let text_at = |out: &Out, window: ViewportId, name: &str| {
            let (_, texts) = out.texts.iter().rev().find(|(id, _)| *id == window)?;
            texts.iter().find(|shown| shown.text == name && shown.visible_bounds.is_positive()).map(|shown| shown.visible_bounds.center())
        };
        click(palette, field.get().left_center() + Vec2::new(30.0, 0.0));
        windows.send(palette, vec![key_press(Key::ArrowDown, Modifiers::ALT)]);
        let out = frames(PAST_THE_WAIT);
        let [list] = popups(&out)[..] else { panic!("{os:?}: the list has a window of its own") };
        let out = click(list, text_at(&out, list, "All Scripts").expect("the Script menu's button"));
        let [_, menu] = popups(&out)[..] else { panic!("{os:?}: the menu has a window of its own") };
        let place = |window: ViewportId| windows.facts(window).inner_rect.expect("the window's place");
        let (over, origin) = (place(menu), place(list).min.to_vec2());
        let covered: Vec<(&String, Pos2)> = served
            .iter()
            .filter_map(|name| Some((name, Pos2::new(over.center().x - origin.x, text_at(&out, list, name)?.y))))
            .filter(|(_, at)| over.contains(*at + origin))
            .collect();
        assert!(covered.len() > 1, "{os:?}: the menu lies over several families");
        for (name, at) in &covered {
            windows.send(list, vec![moved(*at)]);
            frames(3);
            assert_eq!(*preview.borrow(), None, "{os:?}: the pointer is on the menu, over {name}");
        }
        let out = click(menu, text_at(&out, menu, "All Scripts").expect("the option the menu opened on"));
        assert_eq!(popups(&out), [list], "{os:?}: the pick closes the menu");
        let (name, at) = covered.last().expect("a covered family");
        windows.send(list, vec![moved(*at + Vec2::new(1.0, 0.0))]);
        frames(3);
        assert_eq!(preview.borrow().as_ref(), Some(*name), "{os:?}: the family under the pointer previews");

        // The pointer is back on the family before the menu's window shows.
        let button = text_at(&out, list, "All Scripts").expect("the Script menu's button");
        for event in [moved(button), press(button)] {
            windows.send(list, vec![event]);
            frames(1);
        }
        windows.send(list, vec![release(button), moved(*at)]);
        frames(1);
        assert_eq!(preview.borrow().as_ref(), Some(*name), "{os:?}: the family under the pointer previews");
        assert_eq!(popups(&frames(PAST_THE_WAIT)).len(), 2, "{os:?}: the click opens the menu over the pointer");
        assert_eq!(*preview.borrow(), None, "{os:?}: the preview ends under the menu");
    }
}

/// A family typed in the name field of a palette's font picker reaches the field letter by letter, with the list open in
/// its own window: no letter runs a tool's command. The window system gives the focus to a window that opens active.
#[trial]
fn a_family_typed_in_a_palettes_picker_stays_in_the_name_field() {
    const HACK: &[u8] = epaint_default_fonts::HACK_REGULAR;
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let windows = palette_windows(os);
        let tools = [("palettePicker.a", "A"), ("palettePicker.c", "C")].map(|(id, key)| {
            CommandDef::new(CommandRef::new(id), "Tool", Scope::app()).with_default(Binding::parse(key).expect("the trial's chord parses"))
        });
        windows.commands(CommandInput::new().catalog(AppCatalog::new(tools.into(), 1).expect("the trial's catalog is valid")));
        let catalog = catalog_of(&[HACK]);
        let (family, field, ran) = (RefCell::new(String::new()), Cell::new(Rect::NOTHING), Cell::new(0));
        let frame = || -> Out {
            let out = windows.frame(vec![], vec![], |ui| {
                Floating::palette().show(ui, |ui, _| {
                    let mut family = family.borrow_mut();
                    field.set(FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui).edit.response.rect);
                });
            });
            ran.set(ran.get() + take_output(&windows.ctx).fired.len());
            out
        };
        let frames = |count: usize| (1..count).fold(frame(), |_, _| frame());
        let palette = palette_of(&frames(4));
        let mut focused = palette;
        windows.focus(palette);
        frames(PAST_THE_WAIT);
        // What the window system does with the focus in the frames after `events` reach the window that has it.
        let mut send = |events: Vec<Event>| {
            windows.send(focused, events);
            let mut popup = None;
            for _ in 0..3 {
                let out = frame();
                popup = out.builders.iter().find(|(id, _)| ![ViewportId::ROOT, palette].contains(id)).map(|(id, builder)| (*id, builder.active));
                let asked = out.commands.iter().rev().find(|(_, command)| *command == ViewportCommand::Focus).map(|(id, _)| *id);
                // The focus stays in a window until the app asks for it elsewhere or the window closes.
                let kept = if out.builders.iter().any(|(id, _)| *id == focused) { focused } else { palette };
                focused = match popup {
                    Some((id, active)) if active != Some(false) => id,
                    _ => asked.unwrap_or(kept),
                };
                windows.focus(focused);
            }
            popup.map(|(id, _)| id)
        };
        let at = field.get().left_center() + Vec2::new(30.0, 0.0);
        for event in [moved(at), press(at), release(at)] {
            send(vec![event]);
        }
        let mut list = None;
        for (key, letter) in [(Key::H, "h"), (Key::A, "a"), (Key::C, "c"), (Key::K, "k")] {
            list = send(vec![key_press(key, Modifiers::NONE), text(letter)]);
        }
        assert!(list.is_some(), "{os:?}: the list stays open");
        assert_eq!(ran.get(), 0, "{os:?}: no letter ran a command");
        let out = frame();
        let (_, shown) = out.texts.iter().rev().find(|(id, _)| *id == palette).expect("the palette paints its field");
        let typed: Vec<_> = shown.iter().map(|text| text.text.as_str()).filter(|text| *text == "hack").collect();
        assert_eq!(typed, ["hack"], "{os:?}: the field shows every letter: {shown:?}");
    }
}
