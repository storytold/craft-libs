//! A clip lane shown on its own in a timeline view.

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::primitives::{PaintShape, StrokeWidth};
use craft_ui::style::DataColor;
use craft_ui::testing::{StoryData, StoryOutput, story};
use egui::{Ui, pos2};

use super::{ClipContent, ClipFill, ClipLane, ClipMenu, TimelineTool};
use crate::clock::FollowMode;
use crate::model::{ClipHandles, ClipId, ClipInfo, TrackId};
use crate::model::{ValueKey, ValueLineInfo};
use crate::rates::FrameRate;
use crate::time::{Tick, TimeRange, TimeView};
use crate::timecode::TimeFormat;
use crate::ui::view::stories::curve_row;
use crate::ui::{Overlay, TimelineView};
use craft_keymap::Mods;
use craft_ui::runtime::env::Label;

/// A clip named `name` on track 1, from `from` to `to` seconds.
fn clip(id: u64, name: &'static str, from: f64, to: f64) -> ClipInfo<'static> {
    ClipInfo {
        id: ClipId(id),
        track: TrackId(1),
        range: TimeRange::from_bounds(Tick::from_seconds_f64(from), Tick::from_seconds_f64(to)),
        name,
        label: None,
        enabled: true,
        source: None,
        ..Default::default()
    }
}

/// `clips` in a ten-second view, on a lane that `build` sets up (each time the view runs its body).
///
/// A `tall` lane fills a plain view, the room's whole height, so its clips have a name band over a picture; else it is
/// a control's height.
fn show_lane<'a>(
    ui: &mut Ui,
    data: &mut StoryData,
    clips: &'a [ClipInfo<'a>],
    tall: bool,
    build: impl Fn(ClipLane<'a>) -> ClipLane<'a>,
) -> StoryOutput {
    let view = data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let timeline = TimelineView::new("Timeline", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), Tick::from_seconds_f64(10.0));
    let timeline = if tall { timeline.plain() } else { timeline.strip() };
    timeline
        .show(ui, |ui, _| {
            let lane = build(ClipLane::new(clips));
            let lane = if tall { lane.sizing(Sizing::Fill) } else { lane };
            lane.show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// One four-second clip in a ten-second view, its lane filled as `fill` says.
fn lane(ui: &mut Ui, data: &mut StoryData, fill: ClipFill) -> StoryOutput {
    show_lane(ui, data, &[clip(1, "Clip", 0.0, 4.0)], false, |lane| lane.fill(fill))
}

#[story(ClipLane<'static>, covers = [Default])]
fn clip_lane(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Label)
}

/// The lane an inspector's header shows: the clip on the raised surface, not in its label colour.
#[story(ClipLane<'static>, covers = [])]
fn clip_lane_neutral(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Neutral)
}

/// A caption track's lane: the unlabelled caption in the caption clip colour.
#[story(ClipLane<'static>, covers = [])]
fn clip_lane_caption(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    lane(ui, data, ClipFill::Caption)
}

/// An audio clip at half gain with a fade at each end: the lane's gain and fade handles, and a host painter that draws
/// the gain line and the fade ramps through the squares the lane laid out.
#[story(ClipLane<'static>, covers = [], title = "Audio clip handles")]
fn clip_lane_handles(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let handles = ClipHandles::new(0.5, Tick::from_seconds_f64(1.0), Tick::from_seconds_f64(1.5));
    let audio = ClipInfo { handles: Some(handles), ..clip(1, "Audio", 1.0, 7.0) };
    let ramps = ClipContent::new(|painter, face, body, _| {
        let Some([gain, fade_in, fade_out]) = face.handles else { return };
        let picture = face.picture;
        let level = gain.center().y;
        // From silence at the clip's start up to the gain where the fade-in ends, along the gain, and down to silence
        // at the clip's end from where the fade-out starts.
        let ramp = PaintShape::Path(vec![picture.left_bottom(), pos2(fade_in.left(), level), pos2(fade_out.right(), level), picture.right_bottom()]);
        let ink = DataColor::new(painter.ink());
        painter.clipped(body, |painter| painter.with_draw(|draw| draw.stroke(&ramp, StrokeWidth::Thin, ink)));
    });
    show_lane(ui, data, std::slice::from_ref(&audio), false, |lane| lane.content(ramps.clone()))
}

/// A Selection lane whose tool swaps while modifiers are held, as a music editor's pointer tool has Stretch and Slip
/// as modifiers: Shift drags an edge as a rate stretch, Cmd/Ctrl+Alt slips a clip's media, and the cursor follows.
#[story(ClipLane<'static>, covers = [], title = "Modifier tools")]
fn clip_lane_modifier_tools(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let clips = [clip(1, "Verse", 0.5, 4.5), clip(2, "Chorus", 5.0, 8.0)];
    show_lane(ui, data, &clips, false, |lane| {
        lane.modifier_tool(Mods { cmd: true, alt: true, ..Mods::NONE }, TimelineTool::Slip).modifier_tool(Mods::SHIFT, TimelineTool::RateStretch)
    })
}

/// The tools that place and take clips, as a music arranger's playlist has them: Draw places a clip where it presses
/// on empty lane space and works a clip as the Selection tool does, Paint places one more per snap step along its drag,
/// Delete and Mute take the clip under the press and each clip the drag crosses. The lane reports the places and the
/// clips; the story's host lays nothing.
#[story(ClipLane<'static>, covers = [], title = "Draw, Paint, Delete and Mute tools")]
fn clip_lane_laying_tools(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    const TOOLS: [(&str, TimelineTool); 4] =
        [("Draw", TimelineTool::Draw), ("Paint", TimelineTool::Paint), ("Delete", TimelineTool::Delete), ("Mute", TimelineTool::Mute)];
    let tool = *data.choice("tool", TimelineTool::Draw, &TOOLS);
    let clips = [clip(1, "Verse", 0.5, 2.5), clip(2, "Chorus", 3.0, 5.0), clip(3, "Hit", 6.0, 7.0)];
    show_lane(ui, data, &clips, false, |lane| lane.tool(tool))
}

/// An automation editor's curve: a lane with no clips whose track line fills a plain view, with the view's level scale
/// named in the gutter at its start edge and the view's playhead drawn down the lane.
#[story(ClipLane<'static>, covers = [], title = "Curve with a level scale")]
fn clip_lane_level_scale(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let seconds = Tick::from_seconds_f64;
    let points = [(Tick::ZERO, 0.2), (seconds(2.0), 0.8), (seconds(5.0), 0.5), (seconds(9.0), 0.9)];
    let keys = [ValueKey::new(Tick::ZERO, 0.2), ValueKey::new(seconds(2.0), 0.8), ValueKey::new(seconds(5.0), 0.5), ValueKey::new(seconds(9.0), 0.9)];
    let levels: [(f32, Label); 5] =
        [(0.0, "-inf dB".into()), (0.25, "-18 dB".into()), (0.5, "-6 dB".into()), (0.75, "0 dB".into()), (1.0, "+6 dB".into())];
    let view = data.value("view", TimeView::new(Tick::ZERO, 40.0));
    let overlay = Overlay::default();
    curve_row(ui, |ui| {
        TimelineView::new("Automation", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
            .plain()
            .level_scale(&levels)
            .follow(FollowMode::None, false, seconds(3.0))
            .overlay(&overlay)
            .show(ui, |ui, _| {
                let line = ValueLineInfo::new(&points, &keys, "automation.curve").name("Volume");
                let out = ClipLane::new(&[]).track(TrackId(1)).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui);
                overlay.panes(out.time_area, out.time_area.left());
                out
            })
            .inner
            .map(StoryOutput::from)
            .unwrap_or_default()
    })
}

/// A music editor's tempo lane: a lane with no clips whose track line, the tempo, is drawn in the accent
/// (`LineInk::Accent`) rather than an automation lane's data ink.
#[story(ClipLane<'static>, covers = [], title = "Track line in the accent")]
fn clip_lane_accent_line(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let seconds = Tick::from_seconds_f64;
    let points = [(Tick::ZERO, 0.5), (seconds(4.0), 0.5), (seconds(6.0), 0.8), (seconds(10.0), 0.8)];
    let view = data.value("accentView", TimeView::new(Tick::ZERO, 40.0));
    TimelineView::new("Tempo", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
        .plain()
        .show(ui, |ui, _| {
            let line = ValueLineInfo::new(&points, &[], "tempo.line").name("Tempo").ink(crate::LineInk::Accent);
            ClipLane::new(&[]).track(TrackId(1)).tool(None).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// An automation editor's one curve, line and keys in the text colour (`LineInk::Text`): the editor shows no clip or
/// other lane for it to stand apart from.
#[story(ClipLane<'static>, covers = [], title = "Track line in the text colour")]
fn clip_lane_text_line(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let seconds = Tick::from_seconds_f64;
    let points = [(Tick::ZERO, 0.2), (seconds(3.0), 0.8), (seconds(7.0), 0.4)];
    let keys = [ValueKey::new(Tick::ZERO, 0.2), ValueKey::new(seconds(3.0), 0.8), ValueKey::new(seconds(7.0), 0.4)];
    let view = data.value("textView", TimeView::new(Tick::ZERO, 40.0));
    TimelineView::new("Automation", Bind::bound(view), TimeFormat::timecode(FrameRate::FPS_24), seconds(10.0))
        .plain()
        .show(ui, |ui, _| {
            let line = ValueLineInfo::new(&points, &keys, "automation.curve").name("Volume").ink(crate::LineInk::Text);
            ClipLane::new(&[]).track(TrackId(1)).lines(&|_| None, Some(line)).sizing(Sizing::Fill).show(ui)
        })
        .inner
        .map(StoryOutput::from)
        .unwrap_or_default()
}

/// A lane whose clips carry the host's hints: resting on a clip shows its hint as the clip's tooltip and in the hint
/// well; the second clip has none.
#[story(ClipLane<'static>, covers = [], title = "Clip hints")]
fn clip_lane_hints(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let clips = [clip(1, "Verse", 0.5, 4.5), clip(2, "Hit", 5.0, 6.0)];
    let hint = |id: ClipId| (id == ClipId(1)).then(|| Label::from("Double-click to open the pattern"));
    show_lane(ui, data, &clips, false, |lane| lane.hints(&hint))
}

/// A lane whose clips carry the menu arrow in their name band: a wide clip shows it at its band's end, and a clip too
/// narrow for it shows none.
#[story(ClipLane<'static>, covers = [], title = "Clip menu button")]
fn clip_lane_menu(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let clips = [clip(1, "Verse", 0.5, 4.5), clip(2, "Hit", 5.0, 5.1)];
    show_lane(ui, data, &clips, true, |lane| lane.clip_menu(ClipMenu::NameBand))
}
