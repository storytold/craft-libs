//! Trials of the clip launcher: a sparse grid is one Tab stop whose arrows cross its holes, and an agent reaches a
//! track's stop button by its key.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::launcher::{ClipLauncher, ClipLauncherStyle, LauncherEvent, LauncherScene, LauncherSlot, LauncherTrack, SlotState};
use craft_behavior::{PartKey, PartRef};
use craft_theme::Srgba;
use craft_ui::contract::{Props as _, Role, Show as _};
use craft_ui::runtime::env::{Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::relations::{above, left_of};
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Key, Modifiers, vec2};

/// A change of a scope's settings.
type Change = fn(&mut Overrides);

/// The launcher's slot parts: `SLOT.at(position × scenes + column)`.
const SLOT: PartKey = PartKey::new("slot");
/// A track's stop button: `STOP.at(position)`.
const STOP: PartKey = PartKey::new("stop");

fn clip(key: u8, name: &'static str) -> Option<LauncherSlot<u8>> {
    Some(LauncherSlot {
        key,
        name: name.into(),
        mode: "Loop".into(),
        color: Srgba::rgb(0.10, 0.62, 0.58),
        muted: false,
        state: SlotState::Stopped,
        state_word: "stopped".into(),
        hint: "Launch".into(),
    })
}

/// Production's grid: track 0 holds clips A and B in scenes 0 and 1, track 2 holds A in scene 0 and a hole in scene 1;
/// track 1 holds no clips and has no row. The launcher's id is kept for the part reads.
fn rig() -> (Fixture, Rc<Cell<Id>>) {
    let id = Rc::new(Cell::new(Id::NULL));
    let owner = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        let scenes = [LauncherScene { name: "Bar 1".into(), hint: "Scene 1".into() }, LauncherScene { name: "Bar 5".into(), hint: "Scene 2".into() }];
        let first = [clip(0, "A"), clip(1, "B")];
        let third = [clip(2, "A"), None];
        let tracks = [
            LauncherTrack { id: 0, name: "Track 1".into(), playing: false, stop_hint: "Stop Track 1".into(), slots: &first },
            LauncherTrack { id: 2, name: "Track 3".into(), playing: false, stop_hint: "Stop Track 3".into(), slots: &third },
        ];
        let out = ClipLauncher::new("Clips", &scenes, &tracks).show(ui);
        owner.set(out.response.id);
    });
    fixture.room(vec2(640.0, 320.0)).settle();
    (fixture, id)
}

/// The launcher part that holds focus, `None` when focus is elsewhere.
fn focused_part(fixture: &Fixture, launcher: Id) -> Option<PartRef> {
    fixture.focused_stop().filter(|(owner, _)| *owner == launcher).and_then(|(_, part)| part)
}

/// The slots are one Tab stop: Right goes to the next clip of the row, Down crosses the hole under it to the clip of
/// the next row, Up goes back to the first row's clip that lines up, and one Tab leaves the grid. The hole builds no
/// part, so nothing in the walk can stop on it.
#[trial]
fn a_sparse_launcher_is_one_tab_stop_whose_arrows_skip_holes() {
    let (mut fixture, id) = rig();
    let launcher = id.get();
    // Track 0 (position 0) holds parts 0 and 1, track 2 (position 1) part 2; its hole would be part 3.
    let [first_a, first_b, third_a, hole] = [0, 1, 2, 3].map(|n| SLOT.at(n));
    assert!(fixture.part(launcher, hole).is_none(), "a hole builds no part");

    let start = fixture.part(launcher, first_a).expect("track 0's first clip has a part");
    fixture.access(AccessActionKind::Focus, &start);
    fixture.idle(2);
    assert_eq!(focused_part(&fixture, launcher), Some(first_a), "focus starts on track 0's first clip");

    for (key, to, what) in [
        (Key::ArrowRight, first_b, "Right goes to the next clip of the row"),
        (Key::ArrowDown, third_a, "Down crosses the hole under track 0's second clip to track 2's first"),
        (Key::ArrowUp, first_a, "Up goes back to the clip of track 0 that lines up"),
    ] {
        fixture.key(key, Modifiers::NONE);
        fixture.idle(2);
        assert_eq!(focused_part(&fixture, launcher), Some(to), "{what}");
    }

    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    // The scene keys and stop buttons are the launcher's own stops, so the Tab may land on one of them.
    let on_slot = focused_part(&fixture, launcher).is_some_and(|part| part.key == SLOT);
    assert!(!on_slot, "one Tab leaves the grid: {:?}", fixture.focused_stop());
}

/// A track's stop button is a button in the access tree under `<key>.<track>.stop`, so an agent finds it by key, and an
/// AccessKit Click on it stops that track and no other.
#[trial]
fn an_agent_finds_and_clicks_a_track_stop_button_by_its_key() {
    let stopped = Rc::new(RefCell::new(Vec::new()));
    let seen = stopped.clone();
    let mut fixture = Fixture::new(move |ui| {
        let scenes = [LauncherScene { name: "Bar 1".into(), hint: "Scene 1".into() }];
        let first = [clip(0, "A")];
        let third = [clip(2, "A")];
        let tracks = [
            LauncherTrack { id: 0, name: "Track 1".into(), playing: true, stop_hint: "Stop Track 1".into(), slots: &first },
            LauncherTrack { id: 2, name: "Track 3".into(), playing: true, stop_hint: "Stop Track 3".into(), slots: &third },
        ];
        let out = ClipLauncher::new("Clips", &scenes, &tracks).automation_key("perform").show(ui);
        seen.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
            LauncherEvent::StopTrack(track) => Some(track),
            _ => None,
        }));
    });
    fixture.room(vec2(640.0, 320.0)).settle();
    let nodes = fixture.tree().find_key("perform.0.stop");
    let node = *nodes.first().expect("track 0's stop button has an access node under its key");
    let target = fixture.target(node).expect("the stop button is a target");
    assert_eq!(fixture.tree().role_of(node), Some(Role::BUTTON), "the stop button is a button");
    fixture.access(AccessActionKind::Click, &target).settle();
    assert_eq!(*stopped.borrow(), vec![0], "the click stops track 0 alone");
}

static INSET: Adjust<ClipLauncherStyle> = Adjust::new("test.launcher-inset", |style, _| style.inset += 10.0);
static RING: Adjust<ClipLauncherStyle> = Adjust::new("test.launcher-ring", |style, _| style.ring += 5.0);
static NAME: Adjust<ClipLauncherStyle> = Adjust::new("test.launcher-name", |style, _| style.name_width += 30.0);

static CONTROL: Adjust<ClipLauncherStyle> = Adjust::new("test.launcher-control", |style, _| style.control *= 3.0);
static GLYPH: Adjust<ClipLauncherStyle> = Adjust::new("test.launcher-glyph", |style, _| style.glyph *= 6.0);

/// A header holds a stop button or a glyph an app enlarged: the stop buttons stand clear of each other inside the
/// launcher, and a track's name keeps its room before the slots.
#[trial]
fn a_header_holds_the_parts_an_app_enlarged() {
    let shown = |change: Change| {
        let place = Rc::new(Cell::new((Id::NULL, egui::Rect::NOTHING)));
        let owner = place.clone();
        let mut fixture = Fixture::new(move |ui| {
            let scenes = [LauncherScene { name: "Bar 1".into(), hint: "Scene 1".into() }];
            let (first, second) = ([clip(0, "A")], [clip(1, "B")]);
            let tracks = [
                LauncherTrack { id: 0, name: "Track 1".into(), playing: false, stop_hint: "Stop Track 1".into(), slots: &first },
                LauncherTrack { id: 1, name: "Track 2".into(), playing: false, stop_hint: "Stop Track 2".into(), slots: &second },
            ];
            let response = with_env(ui, change, |ui| ClipLauncher::new("Clips", &scenes, &tracks).show(ui)).response;
            owner.set((response.id, response.rect));
        });
        fixture.room(vec2(900.0, 600.0)).settle();
        let (id, launcher) = place.get();
        let part = |part: PartRef| fixture.part_rect(id, part).expect("the part is shown");
        let name = fixture.texts().iter().find(|text| text.text == "Track 1").expect("the track's name").rect;
        let slot = part(SLOT.at(0));
        (launcher, [part(STOP.at(0)), part(STOP.at(1))], slot.left() - name.left(), slot)
    };
    let (_, [stop, _], name_room, _) = shown(|_| {});
    let rows: [(&str, Change); 2] = [("control", |scope| _ = scope.adjust(&CONTROL)), ("glyph", |scope| _ = scope.adjust(&GLYPH))];
    for (name, change) in rows {
        let (launcher, [first, second], room, slot) = shown(change);
        assert!(first.height() > 2.0 * stop.height(), "{name}: the stop button grew: {first:?} from {stop:?}");
        assert!(above(first, second), "{name}: the stop buttons overlap: {first:?} {second:?}");
        assert!(launcher.expand(0.5).contains_rect(second), "{name}: {second:?} stands out of {launcher:?}");
        assert!(left_of(first, slot) && room > name_room - 0.5, "{name}: the name has {room}, not {name_room}");
    }
}

/// A slot grows with the insets, the ring and the room for its name, so the name and the mode keep their lines.
#[trial]
fn a_slot_holds_the_parts_an_app_enlarged() {
    let slot = |change: Change| {
        let id = Rc::new(Cell::new(Id::NULL));
        let owner = id.clone();
        let mut fixture = Fixture::new(move |ui| {
            let scenes = [LauncherScene { name: "Bar 1".into(), hint: "Scene 1".into() }];
            let slots = [clip(0, "A")];
            let tracks = [LauncherTrack { id: 0, name: "Track 1".into(), playing: false, stop_hint: "Stop Track 1".into(), slots: &slots }];
            owner.set(with_env(ui, change, |ui| ClipLauncher::new("Clips", &scenes, &tracks).show(ui)).response.id);
        });
        fixture.room(vec2(640.0, 320.0)).settle();
        fixture.part_rect(id.get(), SLOT.at(0)).expect("the slot").size()
    };
    let shared = slot(|_| {});
    let rows: [(&str, Change, egui::Vec2); 3] = [
        ("inset", |scope| _ = scope.adjust(&INSET), vec2(20.0, 20.0)),
        ("ring", |scope| _ = scope.adjust(&RING), vec2(10.0, 0.0)),
        ("name", |scope| _ = scope.adjust(&NAME), vec2(30.0, 0.0)),
    ];
    for (name, change, by) in rows {
        let grown = slot(change) - shared;
        assert!((grown - by).abs().max_elem() < 0.6, "{name}: {grown:?}, not {by:?}");
    }
}
