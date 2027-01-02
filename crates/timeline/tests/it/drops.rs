//! `TimelineDropLayer` under another window of the app.

use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_timeline::ui::{DropBand, DropHover, DropPreview, Overlay, TimelineDropLayer, TimelineRow, TimelineView};
use craft_timeline::{FrameRate, SnapTargets, Tick, TimeFormat, TimeRange, TimeView, TrackId, TrackKind};
use craft_ui::contract::overlay::Overlay as Layer;
use craft_ui::contract::{Bind, ContainerProps, Mount, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::windows::WindowSpec;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::windows::Windows;
use egui::{Event, Pos2, Rect, Ui, Vec2, ViewportId, ViewportInfo};
use std::cell::Cell;
use std::sync::Arc;

/// A window that reports its whole place, `rect`.
fn at_rect(rect: Rect, focused: bool) -> ViewportInfo {
    ViewportInfo {
        focused: Some(focused),
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..ViewportInfo::default()
    }
}

/// An item dragged out of a floating bin shows no preview on the lanes under the bin, where they take no drop. Past the
/// bin the preview shows, and the drop lands.
#[trial]
fn lanes_under_another_window_show_no_drop_preview() {
    let shell = ShellInfo::default().os(Os::Linux).backend(Backend::X11).caps(Caps::native(Os::Linux));
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
    windows.root_info(at_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0)), true));
    let place = Rect::from_min_size(Pos2::new(100.0, 100.0), Vec2::splat(200.0));
    windows.child_info(at_rect(place, false));
    let (window, start) = (Cell::new(None::<ViewportId>), Cell::new(false));
    let (parts, landed) = (Cell::new(0), Cell::new(0));
    let frame = |events: Vec<Event>| {
        if let Some(window) = window.get() {
            windows.own_info(window, at_rect(place, false));
            windows.send(window, events);
        }
        let out = windows.frame(vec![], vec![], |ui: &mut Ui| {
            let props = ContainerProps::new().mount(Mount::viewport_with(Layer::floating(), WindowSpec::tool()));
            Slab::new(props).label("bin").id_salt("bin").show(ui, |ui, _| {
                if start.take() {
                    drag::start(ui.ctx(), egui::Id::unique("an item"), &Env::of(ui).view(), Arc::new(7_u32), Vec::new(), drag::DragPreview::None);
                }
            });
            let (overlay, targets) = (Overlay::default(), SnapTargets::new());
            let rule = |hover: &DropHover<'_, u32>| {
                let band = DropBand::new(TimeRange::new(hover.at, Tick::from_seconds_f64(1.0)), "band").track(hover.track?);
                Some(DropPreview::Bands(vec![band]))
            };
            let view = Bind::given(TimeView::new(Tick::ZERO, 24.0));
            let format = TimeFormat::timecode(FrameRate::FPS_29_97);
            let _ = TimelineView::new("Time", view, format, Tick::from_seconds_f64(30.0)).overlay(&overlay).show(ui, |ui, _| {
                let area = ui.available_rect_before_wrap();
                overlay.panes(area, area.left());
                let rows = [TimelineRow::new(TrackId(1), TrackKind::Video, area, area, area.left())];
                let out = TimelineDropLayer::new(&rule, area, &rows, &targets, &overlay).show_at(ui, area);
                landed.set(landed.get() + usize::from(out.drop.is_some()));
            });
            parts.set(overlay.drop_parts().len());
        });
        window.set(out.builders.iter().find(|(_, builder)| builder.title.as_deref() == Some("bin")).map(|(id, _)| *id));
    };
    let idle = || (0..5).for_each(|_| frame(vec![]));
    let local = |at: Pos2| at - place.min.to_vec2();
    let (pressed, over_bin, past_it) = (Pos2::new(200.0, 200.0), Pos2::new(220.0, 220.0), Pos2::new(500.0, 400.0));
    let drag_to = |at: Pos2| {
        frame(vec![moved(local(pressed))]);
        frame(vec![press(local(pressed))]);
        start.set(true);
        frame(vec![moved(local(at))]);
        idle();
        assert!(drag::active::<u32>(&windows.ctx).is_some(), "the drag runs");
    };
    idle();

    drag_to(over_bin);
    assert_eq!(parts.get(), 0, "the lanes under the bin show no preview");
    frame(vec![release(local(over_bin))]);
    for _ in 0..5 {
        frame(vec![]);
        assert_eq!(parts.get(), 0, "nor once the button went up over the bin");
    }
    assert_eq!(landed.get(), 0, "and take no drop there");

    drag_to(past_it);
    assert_eq!(parts.get(), 1, "past the bin the lanes show the preview");
    frame(vec![release(local(past_it))]);
    idle();
    assert_eq!(landed.get(), 1, "and take the drop");
}
