//! The font picker in a floating palette window: its list shows in a window of its own, and the name field keeps the keys.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use craft_font_manager::picker::FontPicker;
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

/// A family typed in the name field of a palette's font picker reaches the field letter by letter, with the list open in
/// its own window: no letter runs a tool's command. The window system gives the focus to a window that opens active.
#[trial]
fn a_family_typed_in_a_palettes_picker_stays_in_the_name_field() {
    const HACK: &[u8] = epaint_default_fonts::HACK_REGULAR;
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let place = Some(Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(300.0, 160.0)));
        windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        windows.root_info(ViewportInfo {
            focused: Some(false),
            inner_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
            ..ViewportInfo::default()
        });
        let tools = [("palettePicker.a", "A"), ("palettePicker.c", "C")].map(|(id, key)| {
            CommandDef::new(CommandRef::new(id), "Tool", Scope::app()).with_default(Binding::parse(key).expect("the trial's chord parses"))
        });
        windows.commands(CommandInput::new().catalog(AppCatalog::new(tools.into(), 1).expect("the trial's catalog is valid")));
        let catalog = catalog_of(&[HACK]);
        let (family, field, ran) = (RefCell::new(String::new()), Cell::new(Rect::NOTHING), Cell::new(0));
        let frame = || -> Out {
            let out = windows.frame(vec![], vec![], |ui| {
                let mount = Mount::viewport_with(Overlay::floating(), WindowSpec::tool());
                let palette = Floating { common: Common::new(), props: ContainerProps::new().mount(mount) }.label("palette");
                palette.show(ui, |ui, _| {
                    let mut family = family.borrow_mut();
                    field.set(FontPicker::new("Font family", Bind::bound(&mut family), &catalog).show(ui).edit.response.rect);
                });
            });
            ran.set(ran.get() + take_output(&windows.ctx).fired.len());
            out
        };
        let frames = |count: usize| (1..count).fold(frame(), |_, _| frame());
        let out = frames(4);
        let palette = out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("palette")).expect("the palette is open").0;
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
