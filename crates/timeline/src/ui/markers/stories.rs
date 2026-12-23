//! Stories of the marker strip and the Marker dialog.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Show as _, ShowContainer as _, clicked};
use craft_ui::dialog::{DialogStack, StackDialog as _};
use craft_ui::runtime::env::{Label, with_env};
use craft_ui::testing::{Drive, Fixture, StoryData, StoryOutput, story};
use egui::Ui;

use super::{MarkerDialog, MarkerDraft, MarkerFields, MarkerGestures, MarkerNames, MarkerStrip};
use crate::clips::SnapTargets;
use crate::interchange::MarkerKind;
use crate::markers::{Marker, MarkerColor, MarkerId};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::TimelineView;

/// The strip's zoom, in points per second.
const POINTS_PER_SECOND: f64 = 40.0;

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

fn point() -> Marker {
    Marker {
        id: MarkerId(1),
        start: seconds(3.0),
        duration: Tick::ZERO,
        name: "Intro".into(),
        comment: "Cut on the downbeat".into(),
        color: MarkerColor(2),
        custom: None,
    }
}

fn range() -> Marker {
    Marker {
        id: MarkerId(2),
        start: seconds(8.0),
        duration: seconds(4.0),
        name: "Swell".into(),
        comment: "Strings rise".into(),
        color: MarkerColor(8),
        custom: None,
    }
}

/// The view a story starts from.
fn start_view() -> TimeView {
    TimeView::new(Tick::ZERO, POINTS_PER_SECOND)
}

/// Shows the strip `show` makes inside a strip timeline view over `view`, which publishes the time axis the strip reads.
/// `show` builds the strip and shows it on every run of the view's body.
fn in_view<R>(ui: &mut Ui, view: &mut TimeView, mut show: impl FnMut(&mut Ui) -> R) -> StoryOutput
where
    StoryOutput: From<R>,
{
    TimelineView::new("Timeline", Bind::bound(view), format(), seconds(16.0))
        .strip()
        .show(ui, |ui, _| show(ui))
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

#[story(MarkerStrip<'static>, covers = [Default])]
fn point_and_range_markers(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let markers = [point(), range()];
    let mut view = *data.value("view", start_view());
    let shown = in_view(ui, &mut view, |ui| MarkerStrip::new("Markers", &markers).bin().show(ui));
    *data.value("view", start_view()) = view;
    shown
}

/// Three point markers under [`MarkerGestures::Point`]: a drag moves a marker, Alt held during it frees it from the snap
/// to the others, no drag sets a length and Cmd-click deletes nothing.
#[story(MarkerStrip<'static>, covers = [], title = "Point markers")]
fn point_markers(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let at = |id, start, name: &str| Marker { id: MarkerId(id), start: seconds(start), name: name.into(), ..point() };
    let markers = [at(1, 2.0, "Verse"), at(3, 6.0, "Chorus"), at(4, 11.0, "Bridge")];
    let mut targets = SnapTargets::new();
    targets.extend(markers.iter().map(|marker| marker.start));
    let mut view = *data.value("view", start_view());
    let shown = in_view(ui, &mut view, |ui| MarkerStrip::new("Markers", &markers).gestures(MarkerGestures::Point).snap(&targets).show(ui));
    *data.value("view", start_view()) = view;
    shown
}

/// A fixed marker among draggable ones: the first flag, a project's own flag at the start, takes no drag, while its
/// click, double click and context still report.
#[story(MarkerStrip<'static>, covers = [], title = "Fixed marker")]
fn fixed_marker(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let start = Marker { id: MarkerId(5), start: Tick::ZERO, name: "Song start".into(), ..point() };
    let markers = [start, point(), range()];
    let fixed = [MarkerId(5)];
    let mut view = *data.value("view", start_view());
    let shown = in_view(ui, &mut view, |ui| MarkerStrip::new("Markers", &markers).fixed(&fixed).show(ui));
    *data.value("view", start_view()) = view;
    shown
}

/// No clip of the story's lane has a line of its own.
fn no_clip_line<'a>(_: crate::ClipId) -> Option<crate::ValueLineInfo<'a>> {
    None
}

/// [`MarkerRow::OverLane`](super::MarkerRow::OverLane): a music editor's signature flags over its tempo lane, one row
/// with the lane's line; the strip is shown at the lane's rect after the lane.
#[story(MarkerStrip<'static>, covers = [], title = "Over a value lane")]
fn over_a_value_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let at = |id, start, name: &str| Marker { id: MarkerId(id), start: seconds(start), name: name.into(), ..point() };
    let markers = [at(1, 0.0, "4/4"), at(2, 8.0, "3/4")];
    let trace = [(Tick::ZERO, 0.3), (seconds(6.0), 0.3), (seconds(10.0), 0.7), (seconds(16.0), 0.7)];
    let mut view = *data.value("view", start_view());
    let shown = in_view(ui, &mut view, |ui| {
        let line = crate::ValueLineInfo::new(&trace, &[], "tempo.line").name("Tempo").trace(&trace).ink(crate::LineInk::Accent);
        let lane = crate::ui::ClipLane::new(&[]).track(crate::TrackId(0)).tool(None).lines(&no_clip_line, Some(line)).show(ui);
        MarkerStrip::new("Time signatures", &markers).gestures(MarkerGestures::Point).row(super::MarkerRow::OverLane).show_at(ui, lane.response.rect)
    });
    *data.value("view", start_view()) = view;
    shown
}

/// The strip under [`MarkerNames::Tooltip`]: flags only, each name in its flag's tooltip.
#[story(MarkerStrip<'static>, covers = [], title = "Names in tooltips")]
fn names_in_tooltips(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let markers = [point(), range()];
    let mut view = *data.value("view", start_view());
    let shown = with_env(
        ui,
        |overrides| {
            overrides.values.set(MarkerNames::Tooltip);
        },
        |ui| in_view(ui, &mut view, |ui| MarkerStrip::new("Markers", &markers).show(ui)),
    );
    *data.value("view", start_view()) = view;
    shown
}

#[story(MarkerDialog, covers = [Default], drive = Drive::Never)]
fn dialog_on_a_range_marker(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let dialog = data.value("dialog", MarkerDialog::new(&range(), format()));
    let _ = dialog.show(ui, &DialogStack::default());
    StoryOutput::default()
}

/// The story's link rule: an `http` or `https` address opens as typed.
fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    (text.starts_with("https://") || text.starts_with("http://")).then(|| text.to_owned())
}

/// The Review fields on `marker`, owned by a sequence, with the story's link rule.
fn review(marker: &Marker) -> MarkerDialog {
    MarkerDialog::new(marker, format()).fields(MarkerFields::Review).owner(Label::from("Sequence 01")).link_rule(web_address).automation_key("marker")
}

/// The label of the button that opens a Review story's dialog.
const OPEN: &str = "Open marker";

/// The dialog `build` makes, closed until the button opens it; an answer closes it and the next open starts afresh.
fn opened_from_a_button(ui: &mut Ui, data: &mut StoryData, build: impl Fn() -> MarkerDialog) -> StoryOutput {
    let (open, dialog) = data.value("review", (false, build()));
    if clicked(&Button::new(OPEN).show(ui)) {
        *open = true;
    }
    if *open && dialog.show(ui, &DialogStack::default()).is_some() {
        *open = false;
        *dialog = build();
    }
    StoryOutput::default()
}

/// Opens a Review story's dialog from its button.
fn open(fixture: &mut Fixture) {
    if let Some(button) = fixture.by_label(OPEN) {
        fixture.click(&button).idle(4);
    }
}

#[story(MarkerDialog, covers = [], drive = Drive::Custom(open), title = "Review point marker")]
fn review_point_marker(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    opened_from_a_button(ui, data, || {
        let draft = MarkerDraft { author: "Editor".into(), ..MarkerDialog::new(&point(), format()).draft_value().clone() };
        review(&point()).draft(draft)
    })
}

#[story(MarkerDialog, covers = [], drive = Drive::Custom(open), title = "Review range Web Link with an address")]
fn review_range_web_link(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    opened_from_a_button(ui, data, || {
        let draft = MarkerDraft {
            kind: MarkerKind::WebLink,
            url: "https://example.com/notes".into(),
            ..MarkerDialog::new(&range(), format()).draft_value().clone()
        };
        review(&range()).draft(draft).custom_colors(vec![(Label::from("Brand Red"), [200, 40, 40]), (Label::from("Sky"), [60, 150, 230])])
    })
}

#[story(MarkerDialog, covers = [], drive = Drive::Custom(open), title = "Review invalid address")]
fn review_invalid_address(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    opened_from_a_button(ui, data, || {
        let draft = MarkerDraft { url: "notes on the shared drive".into(), ..MarkerDialog::new(&point(), format()).draft_value().clone() };
        review(&point()).draft(draft)
    })
}

#[story(MarkerDialog, covers = [], drive = Drive::Custom(open), title = "Review at the first marker")]
fn review_at_the_first_marker(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    opened_from_a_button(ui, data, || review(&point()).neighbours(false, true))
}
