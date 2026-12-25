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
        ClipEdit, ClipId, ClipInfo, FollowMode, FrameRate, Marker, MarkerColor, MarkerId, Tick, TimeFormat, TimeRange, TimeView, TimelineModel,
        TrackId, TrackInfo, TrackKind,
    };
    use craft_ui::buttons::ToggleButton;
    use craft_ui::choice::{Checkbox, Segmented};
    use craft_ui::contract::{
        Bind, ColumnSpec, Entry, MemoProps, MemoView, PlainData, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _,
        SizeLimits, Tracked,
    };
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
    use craft_ui::tile_grid::{Tile, TileGrid};
    use egui::{Rect, Ui, Vec2, vec2};
    use std::borrow::Cow;

    const SEQUENCE_SECONDS: f64 = 30.0;
    /// The zoom the scene opens at, in points per second: about 32 s across the timeline panel of a 1280 pt room. A
    /// fixed value, not a fit in the timeline's first run: a fit there would change the view after the Effect
    /// Controls strip showed it, and the strip would ease its zoom over the frames after.
    const OPEN_ZOOM: f64 = 32.0;
    const RATE: FrameRate = FrameRate::FPS_29_97;

    const V1: TrackId = TrackId(1);
    const V2: TrackId = TrackId(2);
    const A1: TrackId = TrackId(3);
    const A2: TrackId = TrackId(4);

    const NAME: ColumnKey = ColumnKey::new("name");
    const KIND: ColumnKey = ColumnKey::new("kind");

    /// The level the meters show, in dB: a steady mock signal, so idle frames change nothing.
    const METER_LEVELS: [(f32, f32, f32); 2] = [(-14.0, -18.0, -8.0), (-20.0, -23.0, -12.0)];
    /// The size of a level meter's bar: the room the mock mixer gives each channel.
    const METER_SIZE: Vec2 = vec2(14.0, 120.0);

    fn secs(s: f64) -> Tick {
        Tick::from_seconds_f64(s)
    }

    fn span(from: f64, to: f64) -> TimeRange {
        TimeRange::from_bounds(secs(from), secs(to))
    }

    #[derive(Clone, PlainData)]
    struct TrackData {
        #[plain_data(assume = "a plain value type of the timeline crate")]
        id: TrackId,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        kind: TrackKind,
        name: &'static str,
        muted: bool,
    }

    #[derive(Clone, PlainData)]
    struct ClipData {
        #[plain_data(assume = "a plain value type of the timeline crate")]
        id: ClipId,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        track: TrackId,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        range: TimeRange,
        name: &'static str,
        label: u8,
        enabled: bool,
    }

    /// The mock sequence's clips: V2 and V1 over A1 and A2, one clip selected and one disabled, a marker, and the
    /// timeline panel's header width and divider.
    #[derive(Clone, PlainData)]
    struct Sequence {
        tracks: Vec<TrackData>,
        clips: Vec<ClipData>,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        markers: Vec<Marker>,
        #[plain_data(assume = "a selection of plain ids")]
        selection: Selection<ClipId>,
        #[plain_data(assume = "a plain value type of the behavior crate")]
        header_width: Option<ColumnWidth>,
        divider: Option<f32>,
    }

    /// Where the sequence is shown: the playhead and the visible time. Kept apart from the clips, so moving the playhead
    /// doesn't rerun the views that read only the clips.
    #[derive(Clone, PartialEq, PlainData)]
    struct Clock {
        #[plain_data(assume = "a plain value type of the timeline crate")]
        playhead: Tick,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        view: TimeView,
    }

    #[derive(Clone, PlainData)]
    struct Transport {
        playing: bool,
        looping: bool,
    }

    /// How the project browser shows the media.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PlainData)]
    enum BrowserView {
        #[default]
        Thumbnails,
        List,
    }

    #[derive(Clone, PlainData)]
    struct Browser {
        view: BrowserView,
        media: Selection<u64>,
    }

    #[derive(Clone, PlainData)]
    struct Effects {
        scale: f64,
        rotation: f64,
        opacity: f64,
        effect_on: bool,
        animated: bool,
        #[plain_data(assume = "a plain value type of the timeline crate")]
        keys: Vec<KeyframeMark>,
        #[plain_data(assume = "a selection of plain ids")]
        key_selection: Selection<KeyframeId>,
    }

    #[derive(Clone, PlainData)]
    struct Mixer {
        faders: [f64; 2],
        mute: [bool; 2],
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
                    custom: None,
                }],
                selection: Selection::single(ClipId(2)),
                header_width: None,
                divider: None,
            }
        }

        /// Whether the edit changes the clips (not the playhead).
        fn changes(edit: &TimelineEdit) -> bool {
            match edit {
                TimelineEdit::Select { .. } => true,
                TimelineEdit::HeaderWidth(event) => event.value().is_some(),
                TimelineEdit::Divider(event) => event.value().is_some(),
                TimelineEdit::Clip(event) => matches!(event.value(), Some(ClipEdit::Move { .. })),
                _ => false,
            }
        }

        fn apply(&mut self, edit: &TimelineEdit) {
            match edit {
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

    /// The model the timeline panel reads: the clips, and the playhead and view the panel may move.
    struct Model<'a> {
        sequence: &'a Sequence,
        playhead: Tick,
        view: TimeView,
    }

    impl TimelineModel for Model<'_> {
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
            self.sequence
                .tracks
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
                        source_patch: None,
                        actions: &[],
                        detail: None,
                        custom: None,
                    }
                })
                .collect()
        }

        fn clips(&self, track: TrackId, visible: TimeRange) -> Vec<ClipInfo<'_>> {
            self.sequence
                .clips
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
                    copy: false,
                    custom: None,
                    handles: None,
                })
                .collect()
        }

        fn selection(&self) -> &[ClipId] {
            &self.sequence.selection.items
        }

        fn markers(&self) -> &[Marker] {
            &self.sequence.markers
        }

        fn edit_points(&self) -> Vec<Tick> {
            let mut points: Vec<Tick> = self.sequence.clips.iter().flat_map(|c| [c.range.start, c.range.end()]).collect();
            points.sort();
            points.dedup();
            points
        }

        fn in_out(&self) -> (Option<Tick>, Option<Tick>) {
            (Some(secs(2.0)), Some(secs(22.0)))
        }
    }

    /// The mock project media: file name, kind, duration label, offline.
    const MEDIA: [(&str, &str, &str, bool); 6] = [
        ("A001_interview.mov", "Video", "00:12", false),
        ("A002_broll.mov", "Video", "00:14", false),
        ("T001_title.png", "Graphic", "00:07", false),
        ("T002_sting.mov", "Video", "00:06", true),
        ("S001_voice.wav", "Audio", "00:22", false),
        ("S002_music.wav", "Audio", "00:28", false),
    ];

    /// What the scene keeps between frames: one tracked value per thing a panel reads, so a change reruns only the
    /// panels that read it, and the split shares.
    #[derive(Clone)]
    pub(super) struct State {
        sequence: Tracked<Sequence>,
        clock: Tracked<Clock>,
        transport: Tracked<Transport>,
        browser: Tracked<Browser>,
        effects: Tracked<Effects>,
        mixer: Tracked<Mixer>,
        rows: SplitSize,
        top_left: SplitSize,
        top_right: SplitSize,
        bottom: SplitSize,
    }

    impl Default for State {
        fn default() -> Self {
            let key = |id: u64, at: f64, interpolation| KeyframeMark::new(KeyframeId::new(id), secs(at), interpolation);
            State {
                sequence: Tracked::new(Sequence::sample()),
                clock: Tracked::new(Clock { playhead: secs(5.0), view: TimeView::new(Tick::ZERO, OPEN_ZOOM) }),
                transport: Tracked::new(Transport { playing: false, looping: false }),
                browser: Tracked::new(Browser { view: BrowserView::Thumbnails, media: Selection::single(1) }),
                effects: Tracked::new(Effects {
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
                }),
                mixer: Tracked::new(Mixer { faders: [70.0, 55.0], mute: [false, true] }),
                rows: SplitSize::Ratio(0.58),
                top_left: SplitSize::Ratio(0.28),
                top_right: SplitSize::Ratio(0.62),
                bottom: SplitSize::Ratio(0.82),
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

    /// The scene: the top row of effect controls, viewer and project, the bottom row of timeline and meters. Each
    /// panel is a memoized view over the tracked values it reads.
    pub(super) fn body(ui: &mut Ui, state: &mut State) {
        let rect = ui.max_rect();
        let mut rows = state.rows;
        split(ui, rect, Axis::Y, "rows", &mut rows, &mut |ui, at, rect| {
            if at == 0 {
                let mut left = state.top_left;
                split(ui, rect, Axis::X, "top-left", &mut left, &mut |ui, at, rect| {
                    if at == 0 {
                        Panel::new("Effect Controls").titled().framed().show_at(ui, rect, |ui, _| {
                            let props = EffectsProps { effects: &mut state.effects, clock: &mut state.clock };
                            let _ = MemoView::new("effects", props, effects_view).show(ui);
                        });
                    } else {
                        let mut right = state.top_right;
                        split(ui, rect, Axis::X, "top-right", &mut right, &mut |ui, at, rect| {
                            if at == 0 {
                                Panel::new("Program").titled().framed().show_at(ui, rect, |ui, _| {
                                    let props = ProgramProps { clock: &state.clock, transport: &mut state.transport };
                                    let _ = MemoView::new("program", props, program_view).show(ui);
                                });
                            } else {
                                Panel::new("Project").titled().framed().show_at(ui, rect, |ui, _| {
                                    let _ = MemoView::new("project", ProjectProps { browser: &mut state.browser }, project_view).show(ui);
                                });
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
                        Stack::new().fill().show_at(ui, rect, |ui, _| {
                            let props = TimelineProps { sequence: &mut state.sequence, clock: &mut state.clock, transport: &state.transport };
                            let _ = MemoView::new("timeline", props, timeline_view).show(ui);
                        });
                    } else {
                        Panel::new("Audio Meters").titled().framed().show_at(ui, rect, |ui, _| {
                            let _ = MemoView::new("meters", MetersProps { mixer: &mut state.mixer }, meters_view).show(ui);
                        });
                    }
                });
                state.bottom = bottom;
            }
        });
        state.rows = rows;
    }

    #[derive(MemoProps)]
    struct TimelineProps<'a> {
        sequence: &'a mut Tracked<Sequence>,
        clock: &'a mut Tracked<Clock>,
        transport: &'a Tracked<Transport>,
    }

    /// The timeline panel: it reads the clips, the playhead, the view and whether playback runs.
    fn timeline_view(props: &mut TimelineProps<'_>, ui: &mut Ui) {
        let (playhead, view, playing) = (props.clock.playhead, props.clock.view, props.transport.playing);
        let mut model = Model { sequence: props.sequence, playhead, view };
        let mut panel = Timeline::new("Timeline", &mut model).follow(FollowMode::Page, playing);
        if let Some(width) = props.sequence.header_width {
            panel = panel.header_width(width);
        }
        if let Some(share) = props.sequence.divider {
            panel = panel.divider(share);
        }
        let out = panel.show(ui);
        let panned = model.view;
        for edit in &out.edits {
            if let TimelineEdit::Playhead(event) = edit {
                if let Some(&time) = event.value() {
                    let time = time.clamp(Tick::ZERO, secs(SEQUENCE_SECONDS));
                    if time != props.clock.playhead {
                        props.clock.edit(|clock| clock.playhead = time);
                    }
                }
            } else if Sequence::changes(edit) {
                props.sequence.edit(|sequence| sequence.apply(edit));
            }
        }
        if panned != props.clock.view {
            props.clock.edit(|clock| clock.view = panned);
        }
    }

    #[derive(MemoProps)]
    struct ProgramProps<'a> {
        clock: &'a Tracked<Clock>,
        transport: &'a mut Tracked<Transport>,
    }

    /// The viewer: the frame, the transport row and the position controls; it reads the playhead and the transport.
    fn program_view(props: &mut ProgramProps<'_>, ui: &mut Ui) {
        let playhead = props.clock.playhead.seconds();
        let (playing, looping) = (props.transport.playing, props.transport.looping);
        Stack::new().fill().show(ui, |ui, _| {
            FramePreview::new("Program frame", None).status("Sequence 01 \u{b7} 00:00:05:00").show(ui);
            let out = TransportBar::new("Program transport", &TransportButton::PROGRAM).playing(playing).looping(looping).show(ui);
            match out.pressed {
                Some(TransportButton::PlayStop) => props.transport.edit(|transport| transport.playing = !playing),
                Some(TransportButton::Loop) => props.transport.edit(|transport| transport.looping = !looping),
                _ => {}
            }
            let _ = MediaControls::new("Program position", playhead, SEQUENCE_SECONDS).show(ui);
        });
    }

    #[derive(MemoProps)]
    struct ProjectProps<'a> {
        browser: &'a mut Tracked<Browser>,
    }

    /// The project browser: thumbnails or the list of the media; it reads the view mode and the selected media.
    fn project_view(props: &mut ProjectProps<'_>, ui: &mut Ui) {
        let views = [Entry::new(BrowserView::Thumbnails, "Thumbnails"), Entry::new(BrowserView::List, "List")];
        let (mut mode, mut media) = (props.browser.view, props.browser.media.clone());
        Stack::new().fill().show(ui, |ui, _| {
            Segmented::new("Browser view", Bind::bound(&mut mode), &views).show(ui);
            match mode {
                BrowserView::Thumbnails => {
                    let ids: Vec<u64> = (1..=MEDIA.len() as u64).collect();
                    let source = keyed(&ids, |id| *id);
                    let _ = TileGrid::new("Media tiles").selection(Bind::bound(&mut media)).show_items(ui, &source, &mut |id, _| {
                        let (name, _, length, offline) = MEDIA[*id as usize - 1];
                        Tile::new(name).detail(length).enabled(!offline)
                    });
                }
                BrowserView::List => {
                    let columns =
                        vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(KIND, "Type", ColumnWidth::Controls(4.0))];
                    let ids: Vec<u64> = (1..=MEDIA.len() as u64).collect();
                    let source = keyed(&ids, |id| *id).with_text(|id| Cow::Borrowed(MEDIA[*id as usize - 1].0));
                    Table::new("Media", columns).select(SelectMode::Single).selection(Bind::bound(&mut media)).show_items(
                        ui,
                        &source,
                        &mut |id, icx| ListRow::new(MEDIA[*id as usize - 1].0).cells(icx.cells()),
                    );
                }
            }
        });
        if mode != props.browser.view {
            props.browser.edit(|browser| browser.view = mode);
        }
        if media != props.browser.media {
            props.browser.edit(|browser| browser.media = media);
        }
    }

    #[derive(MemoProps)]
    struct EffectsProps<'a> {
        effects: &'a mut Tracked<Effects>,
        clock: &'a mut Tracked<Clock>,
    }

    /// Effect Controls: the motion and opacity fields, and the opacity keys with their navigator and a lane in a strip
    /// pane over the sequence's time view, so the keys line up in time with the timeline panel. It reads the effect
    /// values, the playhead and the view.
    fn effects_view(props: &mut EffectsProps<'_>, ui: &mut Ui) {
        let mut values: Effects = (**props.effects).clone();
        let (mut view, mut playhead) = (props.clock.view, props.clock.playhead);
        let moved_from = playhead;
        let format = TimeFormat::timecode(RATE).drop_frame(true);
        Stack::new().fill().show(ui, |ui, _| {
            FieldGroup::new("Motion").show(ui, |ui, _| {
                SliderField::new("Scale", Bind::bound(&mut values.scale), 0.0..=400.0).show(ui);
                SliderField::new("Rotation", Bind::bound(&mut values.rotation), -180.0..=180.0).show(ui);
                Field::new("Enabled").show(ui, |ui, _| {
                    Checkbox::new(Bind::bound(&mut values.effect_on)).label("Motion on").show(ui);
                });
            });
            FieldGroup::new("Opacity").show(ui, |ui, _| {
                SliderField::new("Opacity", Bind::bound(&mut values.opacity), 0.0..=100.0).show(ui);
            });
            let before = values.keys.iter().any(|k| k.time < playhead);
            let after = values.keys.iter().any(|k| k.time > playhead);
            let at = values.keys.iter().any(|k| k.time == playhead);
            Row::new().show(ui, |ui, _| {
                AnimationToggle::new(Bind::bound(&mut values.animated)).label("Animate opacity").show(ui);
                let navigator = KeyframeNavigator::new("Opacity keyframes", before, after, at).animated(values.animated).show(ui);
                if navigator.previous {
                    playhead = values.keys.iter().rev().find(|k| k.time < playhead).map_or(playhead, |k| k.time);
                } else if navigator.next {
                    playhead = values.keys.iter().find(|k| k.time > playhead).map_or(playhead, |k| k.time);
                }
            });
            let (keys, selection) = (values.keys.clone(), values.key_selection.clone());
            let lane = TimelineView::new("Keyframe time", Bind::bound(&mut view), format, secs(SEQUENCE_SECONDS))
                .strip()
                .show(ui, |ui, _| KeyframeLane::new("Opacity", &keys, &selection).playhead(playhead).show(ui))
                .inner;
            if let Some(lane) = lane {
                if let Some(change) = lane.select {
                    values.key_selection.apply(change);
                }
                if let Some(&delta) = lane.delta.as_ref().and_then(|event| event.landed()) {
                    let selected = values.key_selection.items.clone();
                    for key in values.keys.iter_mut().filter(|k| selected.contains(&k.id)) {
                        key.time = (key.time + delta).max(Tick::ZERO);
                    }
                }
            }
        });
        let changed = values.scale != props.effects.scale
            || values.rotation != props.effects.rotation
            || values.opacity != props.effects.opacity
            || values.effect_on != props.effects.effect_on
            || values.animated != props.effects.animated
            || values.keys != props.effects.keys
            || values.key_selection != props.effects.key_selection;
        if changed {
            props.effects.edit(|effects| *effects = values);
        }
        if playhead != moved_from {
            props.clock.edit(|clock| clock.playhead = playhead);
        }
        if view != props.clock.view {
            props.clock.edit(|clock| clock.view = view);
        }
    }

    #[derive(MemoProps)]
    struct MetersProps<'a> {
        mixer: &'a mut Tracked<Mixer>,
    }

    /// The meters and the per-track faders and mutes; it reads the mixer.
    fn meters_view(props: &mut MetersProps<'_>, ui: &mut Ui) {
        let (mut faders, mut mute) = (props.mixer.faders, props.mixer.mute);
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
                    ToggleButton::new(format!("Mute {name}"), Bind::bound(&mut mute[at])).show(ui);
                    craft_ui::value_drag::Slider::new(Bind::bound(&mut faders[at]), 0.0..=100.0).label(format!("Fader {name}")).show(ui);
                });
            }
        });
        if faders != props.mixer.faders || mute != props.mixer.mute {
            props.mixer.edit(|mixer| {
                mixer.faders = faders;
                mixer.mute = mute;
            });
        }
    }
}
