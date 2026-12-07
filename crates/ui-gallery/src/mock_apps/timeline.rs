//! Scene B, full-frame panels with a timeline (FilmCraft, EffectCraft, SoundCraft): effect controls with keyframes,
//! program viewer, project browser, the timeline panel and the audio meters tile the window, with no free canvas.
//!
//! Everything is a library component: the timeline, keyframe lanes, transport and frame preview come from
//! `craft_timeline::ui`, the meters, tiles, table, panels and fields from `craft_ui`. The scene draws nothing itself. It
//! needs the gallery's `timeline` feature; without it the scene is empty.

use craft_ui::contract::ShowContainer as _;
use craft_ui::layout_components::Stack;
use egui::Ui;

/// Shows the scene in the room `ui` gives it.
pub fn show(ui: &mut Ui) {
    #[cfg(feature = "timeline")]
    Stack::new().fill().show(ui, |ui, cx| {
        use craft_ui::contract::Remember as _;
        body(ui, cx.keep::<scene::State>());
    });
    #[cfg(not(feature = "timeline"))]
    Stack::new().fill().show(ui, |_, _| {});
}

#[cfg(feature = "timeline")]
use scene::body;

#[cfg(feature = "timeline")]
mod scene {
    use craft_behavior::dock::SplitSize;
    use craft_behavior::{Axis, ColumnKey, ColumnWidth, Selection, SelectionModel as _, keyed};
    use craft_timeline::ui::{
        AnimationToggle, FramePreview, KeyframeId, KeyframeInterpolation, KeyframeLane, KeyframeMark, KeyframeNavigator, MediaControls, Timeline,
        TimelineEdit, TimelineView, TransportBar, TransportButton,
    };
    use craft_timeline::{
        ClipEdit, ClipId, ClipInfo, FrameRate, Marker, MarkerColor, MarkerId, Tick, TimeFormat, TimeRange, TimeView, TimelineModel, TrackId,
        TrackInfo, TrackKind,
    };
    use craft_ui::buttons::ToggleButton;
    use craft_ui::choice::{Checkbox, Segmented};
    use craft_ui::contract::Entry;
    use craft_ui::contract::{Bind, ColumnSpec, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, SizeLimits};
    use craft_ui::display::Text;
    use craft_ui::docking::tree::FrameRules;
    use craft_ui::docking::{SplitArea, SplitFramesCx as _};
    use craft_ui::form::{Field, FieldGroup, SliderField};
    use craft_ui::layout_components::{Row, Stack};
    use craft_ui::list::ListRow;
    use craft_ui::meter::{LevelMeter, MeterOrientation};
    use craft_ui::runtime::env::Env;
    use craft_ui::sections::Panel;
    use craft_ui::table::Table;
    use craft_ui::tile_grid::Tile;
    use egui::{Rect, Ui, Vec2, vec2};
    use std::borrow::Cow;

    const SEQUENCE_SECONDS: f64 = 30.0;
    /// The seconds the timeline shows when the scene starts.
    const SHOWN_SECONDS: f64 = 32.0;
    const RATE: FrameRate = FrameRate::FPS_29_97;

    const V1: TrackId = TrackId(1);
    const V2: TrackId = TrackId(2);
    const A1: TrackId = TrackId(3);
    const A2: TrackId = TrackId(4);

    const NAME: ColumnKey = ColumnKey::new("name");
    const KIND: ColumnKey = ColumnKey::new("kind");

    /// The level the meters show, in dB: a steady mock signal, so idle frames change nothing.
    const METER_LEVELS: [(f32, f32, f32); 2] = [(-14.0, -18.0, -8.0), (-20.0, -23.0, -12.0)];
    const METER_SIZE: Vec2 = vec2(14.0, 120.0);

    fn secs(s: f64) -> Tick {
        Tick::from_seconds_f64(s)
    }

    fn span(from: f64, to: f64) -> TimeRange {
        TimeRange::from_bounds(secs(from), secs(to))
    }

    #[derive(Clone)]
    struct TrackData {
        id: TrackId,
        kind: TrackKind,
        name: &'static str,
        muted: bool,
    }

    #[derive(Clone)]
    struct ClipData {
        id: ClipId,
        track: TrackId,
        range: TimeRange,
        name: &'static str,
        label: u8,
        enabled: bool,
    }

    /// The mock sequence the timeline panel reads: V2 and V1 over A1 and A2, one clip selected and one disabled, a
    /// marker, In and Out, the playhead.
    #[derive(Clone)]
    struct Sequence {
        tracks: Vec<TrackData>,
        clips: Vec<ClipData>,
        markers: Vec<Marker>,
        selection: Selection<ClipId>,
        view: TimeView,
        playhead: Tick,
        header_width: Option<ColumnWidth>,
        divider: Option<f32>,
    }

    impl Sequence {
        fn sample() -> Self {
            let track = |id, kind, name| TrackData { id, kind, name, muted: false };
            let clip =
                |id: u64, track, name, from, to, label: u8, enabled| ClipData { id: ClipId(id), track, range: span(from, to), name, label, enabled };
            Sequence {
                tracks: vec![
                    track(V2, TrackKind::Video, "V2"),
                    track(V1, TrackKind::Video, "V1"),
                    track(A1, TrackKind::Audio, "A1"),
                    track(A2, TrackKind::Audio, "A2"),
                ],
                clips: vec![
                    clip(1, V1, "Interview A-cam", 0.0, 12.0, 1, true),
                    clip(2, V1, "City b-roll", 12.0, 26.0, 5, true),
                    clip(3, V2, "Title card", 2.0, 9.0, 7, true),
                    clip(4, V2, "Logo sting", 14.0, 20.0, 3, false),
                    clip(5, A1, "Voice-over", 0.0, 22.0, 2, true),
                    clip(6, A2, "Music bed", 1.0, 29.0, 10, true),
                ],
                markers: vec![Marker {
                    id: MarkerId(1),
                    start: secs(12.0),
                    duration: Tick::ZERO,
                    name: "Check this cut".into(),
                    comment: String::new(),
                    color: MarkerColor(0),
                }],
                selection: Selection::single(ClipId(2)),
                view: TimeView::new(Tick::ZERO, 24.0),
                playhead: secs(5.0),
                header_width: None,
                divider: None,
            }
        }

        fn apply(&mut self, edit: &TimelineEdit) {
            match edit {
                TimelineEdit::Playhead(event) => {
                    if let Some(&t) = event.value() {
                        self.playhead = t.clamp(Tick::ZERO, secs(SEQUENCE_SECONDS));
                    }
                }
                TimelineEdit::Select { change, .. } => self.selection.apply(change.clone()),
                TimelineEdit::HeaderWidth(event) => self.header_width = event.value().copied(),
                TimelineEdit::Divider(event) => self.divider = event.value().copied(),
                TimelineEdit::Clip(event) => {
                    if let Some(ClipEdit::Move { clips, delta, .. }) = event.value() {
                        for id in clips {
                            if let Some(clip) = self.clips.iter_mut().find(|c| c.id == *id) {
                                clip.range.start = (clip.range.start + *delta).max(Tick::ZERO);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    impl TimelineModel for Sequence {
        fn duration(&self) -> Tick {
            secs(SEQUENCE_SECONDS)
        }

        fn format(&self) -> TimeFormat {
            TimeFormat::timecode(RATE).drop_frame(true)
        }

        fn playhead(&self) -> Tick {
            self.playhead
        }

        fn view(&mut self) -> &mut TimeView {
            &mut self.view
        }

        fn tracks(&self) -> Vec<TrackInfo<'_>> {
            self.tracks
                .iter()
                .map(|t| {
                    let audio = t.kind == TrackKind::Audio;
                    TrackInfo {
                        id: t.id,
                        kind: t.kind,
                        name: t.name,
                        height: None,
                        depth: 0,
                        label: None,
                        locked: Some(false),
                        targeted: Some(true),
                        sync_lock: None,
                        enabled: Some(true),
                        muted: audio.then_some(t.muted),
                        solo: audio.then_some(false),
                    }
                })
                .collect()
        }

        fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
            self.clips
                .iter()
                .filter(|c| c.track == track && c.range.overlaps(&visible))
                .map(|c| ClipInfo {
                    id: c.id,
                    track: c.track,
                    range: c.range,
                    name: c.name,
                    label: Some(MarkerColor(c.label)),
                    enabled: c.enabled,
                    source: Some(span((c.range.start.seconds() - 3.0).max(0.0), c.range.end().seconds() + 3.0)),
                })
                .collect()
        }

        fn selection(&self) -> &[ClipId] {
            &self.selection.items
        }

        fn markers(&self) -> &[Marker] {
            &self.markers
        }

        fn edit_points(&self) -> Vec<Tick> {
            let mut points: Vec<Tick> = self.clips.iter().flat_map(|c| [c.range.start, c.range.end()]).collect();
            points.sort();
            points.dedup();
            points
        }

        fn in_out(&self) -> (Option<Tick>, Option<Tick>) {
            (Some(secs(2.0)), Some(secs(22.0)))
        }
    }

    /// How the project browser shows the media.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    enum BrowserView {
        #[default]
        Thumbnails,
        List,
    }

    /// The mock project media: name, kind, duration label, offline.
    const MEDIA: [(&str, &str, &str, bool); 6] = [
        ("Interview A-cam", "Video", "00:12", false),
        ("City b-roll", "Video", "00:14", false),
        ("Title card", "Graphic", "00:07", false),
        ("Logo sting", "Video", "00:06", true),
        ("Voice-over", "Audio", "00:22", false),
        ("Music bed", "Audio", "00:28", false),
    ];

    /// What the scene keeps between frames.
    #[derive(Clone)]
    pub(super) struct State {
        sequence: Sequence,
        fitted: bool,
        rows: SplitSize,
        top_left: SplitSize,
        top_right: SplitSize,
        bottom: SplitSize,
        playing: bool,
        looping: bool,
        browser_view: BrowserView,
        media: Selection<u64>,
        scale: f64,
        rotation: f64,
        opacity: f64,
        effect_on: bool,
        animated: bool,
        keys: Vec<KeyframeMark>,
        key_selection: Selection<KeyframeId>,
        faders: [f64; 2],
        mute: [bool; 2],
    }

    impl Default for State {
        fn default() -> Self {
            let key = |id: u64, at: f64, interpolation| KeyframeMark::new(KeyframeId::new(id), secs(at), interpolation);
            State {
                sequence: Sequence::sample(),
                fitted: false,
                rows: SplitSize::Ratio(0.58),
                top_left: SplitSize::Ratio(0.28),
                top_right: SplitSize::Ratio(0.62),
                bottom: SplitSize::Ratio(0.82),
                playing: false,
                looping: false,
                browser_view: BrowserView::Thumbnails,
                media: Selection::single(1),
                scale: 100.0,
                rotation: 0.0,
                opacity: 80.0,
                effect_on: true,
                animated: true,
                keys: vec![
                    key(1, 1.0, KeyframeInterpolation::Linear),
                    key(2, 6.0, KeyframeInterpolation::Hold),
                    key(3, 11.0, KeyframeInterpolation::Bezier),
                ],
                key_selection: Selection::single(KeyframeId::new(2)),
                faders: [70.0, 55.0],
                mute: [false, true],
            }
        }
    }

    /// Two bodies along `axis` in `rect` with a divider whose drag moves `share`.
    fn split(ui: &mut Ui, rect: Rect, axis: Axis, salt: &'static str, share: &mut SplitSize, body: &mut dyn FnMut(&mut Ui, usize, Rect)) {
        let least = Env::of(ui).tokens.size.control.md * 4.0;
        let limits = move |_: &usize| SizeLimits::at_least(Vec2::splat(least));
        let area = SplitArea::pair(salt, axis, (0usize, 1usize), *share, FrameRules::new(&limits), u128::from(least.to_bits()))
            .id_salt(("timeline.scene", salt))
            .show_at(ui, rect, |ui, frames| {
                for (at, rect) in frames.group_frames::<usize>() {
                    body(ui, at, rect);
                }
            });
        for event in area.output.pair_size() {
            if let Some(next) = event.value() {
                *share = *next;
            }
        }
    }

    /// The scene: the top row of effect controls, viewer and project, the bottom row of timeline and meters.
    pub(super) fn body(ui: &mut Ui, state: &mut State) {
        let rect = ui.max_rect();
        let mut rows = state.rows;
        split(ui, rect, Axis::Y, "rows", &mut rows, &mut |ui, at, rect| {
            if at == 0 {
                let mut left = state.top_left;
                split(ui, rect, Axis::X, "top-left", &mut left, &mut |ui, at, rect| {
                    if at == 0 {
                        effect_controls(ui, rect, state);
                    } else {
                        let mut right = state.top_right;
                        split(ui, rect, Axis::X, "top-right", &mut right, &mut |ui, at, rect| {
                            if at == 0 {
                                viewer(ui, rect, state);
                            } else {
                                browser(ui, rect, state);
                            }
                        });
                        state.top_right = right;
                    }
                });
                state.top_left = left;
            } else {
                let mut bottom = state.bottom;
                split(ui, rect, Axis::X, "bottom", &mut bottom, &mut |ui, at, rect| {
                    if at == 0 {
                        timeline(ui, rect, state);
                    } else {
                        meters(ui, rect, state);
                    }
                });
                state.bottom = bottom;
            }
        });
        state.rows = rows;
    }

    fn timeline(ui: &mut Ui, rect: Rect, state: &mut State) {
        let sequence = &mut state.sequence;
        if !state.fitted {
            sequence.view = TimeView::fit(span(0.0, SHOWN_SECONDS), rect.width(), 0.0);
            state.fitted = true;
        }
        let (header_width, divider) = (sequence.header_width, sequence.divider);
        let mut panel = Timeline::new("Timeline", &mut *sequence).follow(craft_timeline::FollowMode::Page, state.playing);
        if let Some(width) = header_width {
            panel = panel.header_width(width);
        }
        if let Some(share) = divider {
            panel = panel.divider(share);
        }
        let out = panel.show_at(ui, rect);
        for edit in &out.edits {
            sequence.apply(edit);
        }
    }

    fn viewer(ui: &mut Ui, rect: Rect, state: &mut State) {
        let playhead = state.sequence.playhead.seconds();
        Panel::new("Program").titled().framed().show_at(ui, rect, |ui, _| {
            Stack::new().fill().show(ui, |ui, _| {
                FramePreview::new("Program frame", None).status("Sequence 01 \u{b7} 00:00:05:00").show(ui);
                let out = TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(state.playing).looping(state.looping).show(ui);
                match out.pressed {
                    Some(TransportButton::PlayStop) => state.playing = !state.playing,
                    Some(TransportButton::Loop) => state.looping = !state.looping,
                    _ => {}
                }
                MediaControls::new("Program position", playhead, SEQUENCE_SECONDS).show(ui);
            });
        });
    }

    fn browser(ui: &mut Ui, rect: Rect, state: &mut State) {
        Panel::new("Project").titled().framed().show_at(ui, rect, |ui, _| {
            let views = [Entry::new(BrowserView::Thumbnails, "Thumbnails"), Entry::new(BrowserView::List, "List")];
            Stack::new().fill().show(ui, |ui, _| {
                Segmented::new("Browser view", Bind::bound(&mut state.browser_view), &views).show(ui);
                match state.browser_view {
                    BrowserView::Thumbnails => {
                        Row::new().show(ui, |ui, _| {
                            for (at, (name, _, length, offline)) in MEDIA.iter().enumerate() {
                                let id = at as u64 + 1;
                                Tile::new(*name).detail(*length).selected(state.media.items.contains(&id)).enabled(!offline).show(ui);
                            }
                        });
                    }
                    BrowserView::List => media_list(ui, state),
                }
            });
        });
    }

    fn media_list(ui: &mut Ui, state: &mut State) {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(KIND, "Type", ColumnWidth::Controls(4.0))];
        let ids: Vec<u64> = (1..=MEDIA.len() as u64).collect();
        let source = keyed(&ids, |id| *id).with_text(|id| Cow::Borrowed(MEDIA[*id as usize - 1].0));
        Table::new("Media", columns)
            .select(SelectMode::Single)
            .selection(Bind::bound(&mut state.media))
            .show_items(ui, &source, &mut |id, icx| ListRow::new(MEDIA[*id as usize - 1].0).cells(icx.cells()));
    }

    fn effect_controls(ui: &mut Ui, rect: Rect, state: &mut State) {
        Panel::new("Effect Controls").titled().framed().show_at(ui, rect, |ui, _| {
            Stack::new().fill().show(ui, |ui, _| {
                FieldGroup::new("Motion").show(ui, |ui, _| {
                    SliderField::new("Scale", Bind::bound(&mut state.scale), 0.0..=400.0).show(ui);
                    SliderField::new("Rotation", Bind::bound(&mut state.rotation), -180.0..=180.0).show(ui);
                    Field::new("Enabled").show(ui, |ui, _| {
                        Checkbox::new(Bind::bound(&mut state.effect_on)).label("Motion on").show(ui);
                    });
                });
                FieldGroup::new("Opacity").show(ui, |ui, _| {
                    SliderField::new("Opacity", Bind::bound(&mut state.opacity), 0.0..=100.0).show(ui);
                });
                keyframes(ui, state);
            });
        });
    }

    /// The opacity property's keys: the stopwatch and the navigator on one line, the lane under them in a strip pane
    /// that shares the sequence's time view, so the keys line up with the timeline panel.
    fn keyframes(ui: &mut Ui, state: &mut State) {
        let sequence = &mut state.sequence;
        let (format, end, playhead) = (sequence.format(), sequence.duration(), sequence.playhead);
        let before = state.keys.iter().any(|k| k.time < playhead);
        let after = state.keys.iter().any(|k| k.time > playhead);
        let at = state.keys.iter().any(|k| k.time == playhead);
        let mut moved_to = None;
        Row::new().show(ui, |ui, _| {
            AnimationToggle::new(Bind::bound(&mut state.animated)).label("Animate opacity").show(ui);
            let navigator = KeyframeNavigator::new("Opacity keyframes", before, after, at).animated(state.animated).show(ui);
            if navigator.previous {
                moved_to = state.keys.iter().rev().find(|k| k.time < playhead).map(|k| k.time);
            } else if navigator.next {
                moved_to = state.keys.iter().find(|k| k.time > playhead).map(|k| k.time);
            }
        });
        if let Some(time) = moved_to {
            sequence.playhead = time;
        }
        let (keys, selection) = (state.keys.clone(), state.key_selection.clone());
        let lane = TimelineView::new("Keyframe time", Bind::bound(&mut sequence.view), format, end)
            .strip()
            .show(ui, |ui, _| KeyframeLane::new("Opacity", &keys, &selection).playhead(playhead).show(ui))
            .inner;
        if let Some(lane) = lane {
            if let Some(change) = lane.select {
                state.key_selection.apply(change);
            }
            if let Some(&delta) = lane.delta.as_ref().and_then(|event| event.landed()) {
                for key in state.keys.iter_mut().filter(|k| state.key_selection.items.contains(&k.id)) {
                    key.time = (key.time + delta).max(Tick::ZERO);
                }
            }
        }
    }

    fn meters(ui: &mut Ui, rect: Rect, state: &mut State) {
        Panel::new("Audio Meters").titled().framed().show_at(ui, rect, |ui, _| {
            Stack::new().fill().show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    for (side, (level, rms, hold)) in ["Left", "Right"].into_iter().zip(METER_LEVELS) {
                        LevelMeter::new(format!("Master {side}"), METER_SIZE)
                            .orientation(MeterOrientation::Vertical)
                            .level_db(level)
                            .rms_db(rms)
                            .hold_db(hold)
                            .show(ui);
                    }
                });
                for (at, name) in ["A1", "A2"].into_iter().enumerate() {
                    Row::new().show(ui, |ui, _| {
                        Text::new(name).show(ui);
                        ToggleButton::new(format!("Mute {name}"), Bind::bound(&mut state.mute[at])).show(ui);
                        craft_ui::value_drag::Slider::new(Bind::bound(&mut state.faders[at]), 0.0..=100.0).label(format!("Fader {name}")).show(ui);
                    });
                }
            });
        });
    }
}
