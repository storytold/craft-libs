//! A memoized view that replays reports the runs it cut as the fixture reads them in a run: the text each was cut
//! from, marked elided.

use craft_ui::contract::{Common, Component, Cx, MemoProps, MemoView, PaintUi, Props as _, Role, Show as _};
use craft_ui::primitives::{TextRun, Wrap};
use craft_ui::style::StyleCx;
use craft_ui::testing::{Frames, MemoRun, last_frame_memo_runs, trial};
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
