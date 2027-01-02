//! The `movable` flag of a window's spec (21.2): a window the spec fixes in place reaches the window host's record as
//! non-movable, where the macOS sync at the end of its pass reads it, and the default spec leaves every window movable.

use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Mount, Overlay, Props as _, Role, ShowContainer as _};
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::trial;
use craft_ui_test_kit::contract::PlainStyle;
use craft_ui_test_kit::windows::Windows;
use egui::{Response, Vec2, ViewportId};

/// A container mounted in an OS window of its own that opens as `spec`.
#[derive(craft_ui::contract::Component)]
#[component(container)]
struct Pane {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Pane {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: PaneStyleKey) -> PlainStyle {
        PlainStyle::min(Vec2::new(120.0, 60.0))
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Pane {}

/// The window a mount titled `title` opens as `spec`, after the frames have settled.
fn open_window(title: &'static str, spec: WindowSpec) -> (Windows, ViewportId) {
    let windows = Windows::new();
    let mut opened = None;
    for _ in 0..3 {
        let out = windows.frame(vec![], vec![], |ui| {
            Pane { common: Common::new(), props: ContainerProps::new().mount(Mount::viewport_with(Overlay::floating(), spec.clone())) }
                .label(title)
                .id_salt(title)
                .show(ui, |_, _| {});
        });
        opened = out.builders.iter().find(|(id, _)| *id != ViewportId::ROOT).map(|(id, _)| *id);
    }
    (windows, opened.expect("the window opens"))
}

/// A window whose spec fixes it in place is recorded as non-movable, where the end-of-pass sync reads the flag; the
/// default spec leaves the window movable.
#[trial]
fn a_window_whose_spec_fixes_it_in_place_is_recorded_as_not_movable() {
    let (windows, fixed) = open_window("fixed", WindowSpec::dialog().movable(false));
    assert!(!craft_ui::testing::windows::user_movable(&windows.ctx, fixed), "a window fixed in place by its spec is not movable");
    let (windows, default) = open_window("default", WindowSpec::dialog());
    assert!(craft_ui::testing::windows::user_movable(&windows.ctx, default), "the default spec leaves the window movable");
}
