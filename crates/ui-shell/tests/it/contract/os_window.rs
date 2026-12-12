//! A container in an OS window: its placement reports follow the window's facts, and a modal's strips over the title
//! bar stand for the platform's hit test.

use craft_host::target::{Caps, ShellInfo};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::windows::{WindowHit, WindowHost};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::shell::{Caption, CaptionFamily, Captions, Frame, Title, TitleBar};
use craft_ui::testing::layout::Block;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use craft_ui::testing::windows::NoWindows;
use craft_ui_test_kit::windows::Windows;
use craft_window::policy::{Decision, Desktop, DesktopKind};
use egui::{Align2, Pos2, Rect, Vec2, ViewportCommand, ViewportId, vec2};
use std::cell::Cell;
use std::sync::Arc;

/// With the platform answering the hit test (a sink installed), the strips a modal shows over the title bar join the
/// window's exclusive list as drag areas, as the bar's band does: the bar beside the dialog still moves the window,
/// through the platform.
#[trial]
fn a_modals_strip_stands_for_the_hit_sink() {
    let shell = ShellInfo::default();
    let shell = shell.clone().caps(shell.caps.union(Caps::OS_RESIZES_UNDECORATED));
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let host = WindowHost::of(&windows.ctx);
    let _sink = host.install_hit_sink(ViewportId::ROOT);
    let (bar, dialog) = (Cell::new(Rect::NOTHING), Cell::new(Rect::NOTHING));
    let at = Pos2::new(300.0, 4.0);
    let frame = |events: Vec<egui::Event>| {
        windows
            .frame(events, vec![], |ui| {
                bar.set(TitleBar::new().show_titled(ui, Title::new("Landscape.psd"), |_, _| {}, |_, _| {}).response.rect);
                let mut open = true;
                let shown = Dialog::new("Grid options")
                    .first_place(at, Align2::LEFT_TOP)
                    .opened(Bind::bound(&mut open))
                    .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                    .show(ui, |ui, _| {
                        Block::new(Vec2::new(120.0, 40.0)).show(ui);
                    });
                dialog.set(shown.output.response.rect);
            })
            .commands
    };
    // The strips read the last complete pass: the first publishes the bar's drag areas, the second shows the strips.
    frame(vec![]);
    frame(vec![]);
    assert!(dialog.get().intersects(bar.get()) && dialog.get().left() > bar.get().left(), "the dialog lies over the bar");
    let beside = Pos2::new((bar.get().left() + dialog.get().left()) / 2.0, bar.get().center().y);
    let regions = host.caption_regions(ViewportId::ROOT).expect("the bar registered its parts");
    assert_eq!(regions.hit(beside), Some(WindowHit::Move), "the strip beside the dialog is a drag area for the sink: {regions:?}");
    let mut sent = Vec::new();
    for events in [vec![moved(beside)], vec![press(beside)], vec![moved(beside + vec2(20.0, 0.0))], vec![release(beside + vec2(20.0, 0.0))]] {
        sent.extend(frame(events));
    }
    assert!(sent.iter().all(|(_, command)| *command != ViewportCommand::StartDrag), "the platform moves the window, not the app: {sent:?}");
}

/// photocraft: Edit › Preferences, a dialog in an OS window of its own in a window the app frames, did not move by its
/// title row: on Windows the platform answers the hit test there (a sink installed), and the sink had no drag area for
/// the title row, so a press on it was a plain click.
#[trial]
fn a_dialog_in_its_own_window_moves_it_by_its_title_row() {
    let shell = ShellInfo::default();
    let shell = shell.clone().caps(shell.caps.union(Caps::OS_RESIZES_UNDECORATED));
    let layout = craft_window::Layout { left: vec![], right: vec![Caption::Minimize, Caption::Maximize, Caption::Close] };
    let frame = Frame::Integrated(Captions { family: CaptionFamily::Windows, layout });
    let desktop = Desktop { kind: DesktopKind::Other, ssd: None, gtk_theme: None, icon_theme: None };
    let windows = Windows::with(InstallSpec::new(shell, Arc::new(NoWindows)).frame(Decision { frame, overridden: None, desktop }));
    let rect = Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(640.0, 480.0));
    windows.child_info(egui::ViewportInfo {
        inner_rect: Some(rect),
        outer_rect: Some(rect),
        native_pixels_per_point: Some(1.0),
        ..Default::default()
    });
    let title = Cell::new(Rect::NOTHING);
    let frame = |events: Vec<egui::Event>| {
        windows.frame(vec![], events, |ui| {
            let mut open = true;
            let shown = Dialog::new("Preferences")
                .resizable(true)
                .opened(Bind::bound(&mut open))
                .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
                .viewport()
                .show(ui, |ui, _| {
                    Block::new(Vec2::new(300.0, 200.0)).show(ui);
                });
            let rect = shown.output.response.rect;
            title.set(Rect::from_min_size(rect.min, vec2(rect.width(), 40.0)));
        })
    };
    let child = frame(vec![]).builders.iter().map(|(id, _)| *id).find(|id| *id != ViewportId::ROOT).expect("the dialog opened a window");
    let host = WindowHost::of(&windows.ctx);
    let _sink = host.install_hit_sink(child);
    for _ in 0..4 {
        frame(vec![]);
    }
    let regions = host.caption_regions(child).expect("the dialog's window registered its parts");
    let on_title = Pos2::new(title.get().center().x + 60.0, title.get().top() + 16.0);
    assert_eq!(regions.hit(on_title), Some(WindowHit::Move), "the title row is a drag area for the sink at {on_title:?}: {regions:?}");
    // The close action at the row's end keeps its press: the platform does not move the window from it.
    let on_close = Pos2::new(title.get().right() - 20.0, title.get().top() + 16.0);
    assert_eq!(regions.hit(on_close), None, "the close action is no drag area at {on_close:?}: {regions:?}");
    // The window's whole top strip moves it, as a title bar does (photocraft#22763): coming in from the top edge, and
    // from the start edge beside the title, the first thing past the edge's resize zone is a drag area, with no dead
    // padding between them.
    let past_edge = |from: Pos2, step: Vec2| {
        (0..80).map(|i| from + step * i as f32).find(|at| !matches!(regions.hit(*at), Some(WindowHit::Resize(_)))).map(|at| (at, regions.hit(at)))
    };
    let down = past_edge(Pos2::new(title.get().center().x, title.get().top() + 0.5), vec2(0.0, 1.0));
    let (below_edge, hit) = down.expect("the top edge's resize zone ends");
    assert_eq!(hit, Some(WindowHit::Move), "right under the top edge's resize zone the window moves, at {below_edge:?}: {regions:?}");
    let band = regions.moves.iter().find(|band| band.contains(below_edge)).expect("the drag area under the top edge");
    let across = past_edge(Pos2::new(title.get().left() + 0.5, band.center().y), vec2(1.0, 0.0));
    let (beside_edge, hit) = across.expect("the start edge's resize zone ends");
    assert_eq!(hit, Some(WindowHit::Move), "right beside the start edge's resize zone the window moves, at {beside_edge:?}: {regions:?}");
}
