//! A memoized view that replays reports the runs it cut as the fixture reads them in a run: the text each was cut
//! from, marked elided.

use craft_ui::contract::{Common, Component, Cx, MemoProps, MemoView, PaintUi, Props as _, Role, Show as _};
use craft_ui::primitives::{TextRun, Wrap};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, MemoRun, audit_replays, last_frame_memo_runs, trial};
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Rect, Response, Ui, Vec2};

/// A name too long for [`ROOM`], so its run is cut.
const NAME: &str = "Pathfinder and Transform";

/// A second name too long for [`ROOM`], painted outside the view, so its run is cut in every pass.
const OTHER: &str = "Navigator and Align";

/// The room each name paints in.
const ROOM: Vec2 = Vec2::new(60.0, 20.0);

/// Paints `text` cut at its end in its rect.
#[derive(craft_ui::contract::Component)]
struct Cut {
    #[common]
    common: Common,
    text: &'static str,
}

impl Component for Cut {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: CutStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().text(cx.rect, &TextRun::new(self.text).wrap(Wrap::Elide));
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A memoized view of the cut name.
#[derive(MemoProps)]
struct CutName {}

fn cut_name(_: &mut CutName, ui: &mut Ui) {
    let at = Rect::from_min_size(ui.cursor().min, ROOM);
    Cut { common: Common::new(), text: NAME }.id_salt("name").show_at(ui, at);
}

/// The painted texts the fixture reads, in name order: each with whether it reads as cut.
fn reads(frames: &Frames) -> Vec<(String, bool)> {
    let mut read: Vec<_> = frames.texts().iter().map(|text| (text.text.clone(), text.elided)).collect();
    read.sort();
    read
}

/// How the view came to paint in the last frame.
fn runs(frames: &Frames) -> Vec<MemoRun> {
    last_frame_memo_runs(&frames.ctx).into_iter().filter(|(name, _, _)| name.contains("cut")).map(|(_, _, run)| run).collect()
}

/// The view's cut run reads as the text it was cut from in a pass whose other cut runs ran: the replay notes its cut
/// run again for the pass.
#[trial]
fn a_replayed_view_reports_its_cut_run_as_the_text_it_was_cut_from() {
    let mut frames = Frames::new();
    // A replay audit would rerun the view instead of replaying it, so this test turns the audit off.
    audit_replays(&frames.ctx, false);
    let mut show = |ui: &mut Ui| {
        MemoView::new("cut", CutName {}, cut_name).show(ui);
        let at = Rect::from_min_size(ui.cursor().min, ROOM);
        Cut { common: Common::new(), text: OTHER }.id_salt("other").show_at(ui, at);
    };
    frames.frame(Vec::new(), &mut show);
    assert_eq!(runs(&frames), vec![MemoRun::Ran], "the view runs in its first frame");
    let ran = reads(&frames);
    assert_eq!(ran, vec![(OTHER.to_owned(), true), (NAME.to_owned(), true)], "a run reports each cut name as the text it was cut from");
    frames.idle(3, &mut show);
    assert_eq!(runs(&frames), vec![MemoRun::Replayed], "the view replays at rest");
    assert_eq!(reads(&frames), ran, "a replay reports the cut name as its run did");
}

/// Paints `text` cut at its end in its rect, `share` as opaque as it would be.
#[derive(craft_ui::contract::Component)]
#[component(unregistered)]
struct FadedCut {
    #[common]
    common: Common,
    text: &'static str,
    share: f32,
}

impl Component for FadedCut {
    const ROLE: Role = Role::LABEL;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: FadedCutStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        ui.draw().faded(self.share, |draw| {
            draw.text(cx.rect, &TextRun::new(self.text).wrap(Wrap::Elide));
        });
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// Names that cut to the same few characters in [`ROOM`], so their runs would share one cached galley.
const ALIKE: [&str; 3] = [NAME, "Pathfinder and Navigator", "Pathfinder and Layers"];

/// Shows `text` in the row `row` down from `origin`.
fn faded_cut(ui: &mut Ui, origin: egui::Pos2, row: usize, text: &'static str, share: f32) {
    let at = Rect::from_min_size(origin + Vec2::new(0.0, 2.0 * row as f32 * ROOM.y), ROOM);
    FadedCut { common: Common::new(), text, share }.id_salt(("faded", row)).show_at(ui, at);
}

/// A run faded to nothing leaves no shape, and a run faded in part is painted with a changed copy of its galley: the
/// runs cut to the same text beside them still read as their own full texts.
#[trial]
fn a_cut_run_keeps_its_text_beside_faded_runs_cut_to_the_same_text() {
    for shares in [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [0.5, 1.0, 0.0], [1.0, 0.5, 0.5]] {
        let mut frames = Frames::new();
        frames.idle(2, |ui: &mut Ui| {
            let origin = ui.cursor().min;
            for (row, (text, share)) in ALIKE.into_iter().zip(shares).enumerate() {
                faded_cut(ui, origin, row, text, share);
            }
        });
        let mut expected: Vec<_> = ALIKE.into_iter().zip(shares).filter(|(_, share)| *share > 0.0).map(|(text, _)| (text.to_owned(), true)).collect();
        expected.sort();
        assert_eq!(reads(&frames), expected, "shares {shares:?}");
    }
}

/// Runs cut to the same text on layers that egui stacks in another order than they were painted in, one of them on two
/// layers in turn: each reads as its own full text, at its own place.
#[trial]
fn cut_runs_on_layers_painted_out_of_order_keep_their_texts() {
    let mut frames = Frames::new();
    frames.idle(3, |ui: &mut Ui| {
        let origin = ui.cursor().min;
        let layer = |order, name| egui::LayerId::new(order, egui::Id::unique(name));
        let layers = [layer(egui::Order::Foreground, "cut-high"), layer(egui::Order::Middle, "cut-low"), layer(egui::Order::Foreground, "cut-high")];
        for (row, (text, layer)) in ALIKE.into_iter().zip(layers).enumerate() {
            ui.scope_builder(egui::UiBuilder::new().layer_id(layer), |ui| faded_cut(ui, origin, row, text, 1.0));
        }
    });
    let mut read: Vec<_> = frames.texts().iter().map(|text| (text.rect.top(), text.text.clone(), text.elided)).collect();
    read.sort_by(|a, b| a.0.total_cmp(&b.0));
    let read: Vec<_> = read.into_iter().map(|(_, text, elided)| (text, elided)).collect();
    assert_eq!(read, ALIKE.map(|text| (text.to_owned(), true)), "each cut run reads as the text it was cut from");
}

/// A view replayed on a Foreground layer and a live run under it on the background cut to the same text: each reads as
/// its own full text, though the replay notes its run before the live run is painted.
#[trial]
fn a_replayed_foreground_cut_run_keeps_its_text_apart_from_a_background_run() {
    // Both names cut to the same few characters in `ROOM`, so the two runs share one galley.
    const UNDER: &str = "Pathfinder and Navigator";
    let mut frames = Frames::new();
    audit_replays(&frames.ctx, false);
    let mut show = |ui: &mut Ui| {
        let origin = ui.cursor().min;
        let over = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("cut-over"));
        ui.scope_builder(egui::UiBuilder::new().layer_id(over), |ui| {
            MemoView::new("cut", CutName {}, cut_name).show(ui);
        });
        let at = Rect::from_min_size(origin + Vec2::new(0.0, 2.0 * ROOM.y), ROOM);
        Cut { common: Common::new(), text: UNDER }.id_salt("under").show_at(ui, at);
    };
    // The painted texts from the top down: the view's run first, then the run under it.
    let top_down = |frames: &Frames| {
        let mut read: Vec<_> = frames.texts().iter().map(|text| (text.rect.top(), text.text.clone(), text.elided)).collect();
        read.sort_by(|a, b| a.0.total_cmp(&b.0));
        read.into_iter().map(|(_, text, elided)| (text, elided)).collect::<Vec<_>>()
    };
    let expected = vec![(NAME.to_owned(), true), (UNDER.to_owned(), true)];
    frames.frame(Vec::new(), &mut show);
    frames.frame(Vec::new(), &mut show);
    assert_eq!(top_down(&frames), expected, "each cut run reads as the text it was cut from");
    frames.idle(3, &mut show);
    assert_eq!(runs(&frames), vec![MemoRun::Replayed], "the view replays at rest");
    assert_eq!(top_down(&frames), expected, "the replayed run and the live run under it keep their own texts");
}
