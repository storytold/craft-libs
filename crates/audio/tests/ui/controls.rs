//! Trials of the fader's scale labels.

use craft_audio::ui::controls::Fader;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Rect, Ui, Vec2};

const MARKS: &[f64] = &[-96.0, -60.0, -30.0, -18.0, -12.0, -6.0, 0.0, 6.0, 15.0];
const THIN: &[f64] = &[-96.0, -30.0, -12.0, 0.0, 15.0];

fn fader(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .thin_marks(THIN.to_vec())
        .floor_text("-∞".into())
        .show(ui)
        .into()
}

fn fader_with_unit(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0)
        .marks(MARKS.to_vec())
        .thin_marks(THIN.to_vec())
        .floor_text("-∞".into())
        .unit("dB".into())
        .show(ui)
        .into()
}

fn labels(height: f32) -> Vec<Rect> {
    labels_of(Story::new("fader", fader), height)
}

fn labels_of(story: Story, height: f32) -> Vec<Rect> {
    let mut fixture = Fixture::story(&story);
    fixture.room(Vec2::new(300.0, height)).settle();
    fixture.texts().iter().filter(|text| text.text == "-∞" || text.text.parse::<i32>().is_ok()).map(|text| text.rect).collect()
}

/// The unit caption over the scale leaves the scale as wide as without it, and the scale takes only the height under
/// the caption: no label is cut, dropped or pushed out of the room.
#[trial]
fn a_fader_unit_caption_keeps_the_scale_whole() {
    let plain = labels(400.0);
    let captioned = labels_of(Story::new("fader unit", fader_with_unit), 400.0);
    assert_eq!(captioned.len(), plain.len(), "the captioned fader shows the same labels");
    for (with, without) in captioned.iter().zip(&plain) {
        assert!(with.width() >= without.width() - 0.5, "a label is narrowed by the caption: {with:?} against {without:?}");
    }
    for height in [130.0, 400.0] {
        for label in labels_of(Story::new("fader unit", fader_with_unit), height) {
            assert!(label.max.y <= height + 0.5, "a label stands below the {height} room: the slider took the caption's height too: {label:?}");
        }
    }
}

/// The painted glyphs of the scale labels of a fader `height` tall: where their ink stands, not their lines.
fn label_glyphs(height: f32) -> Vec<Rect> {
    glyphs_of(Story::new("fader", fader), height)
}

fn glyphs_of(story: Story, height: f32) -> Vec<Rect> {
    let mut fixture = Fixture::story(&story);
    fixture.room(Vec2::new(300.0, height)).settle();
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => {
                let label = text.galley.text();
                (label == "-∞" || label.parse::<i32>().is_ok()).then(|| text.galley.mesh_bounds.translate(text.pos.to_vec2()))
            }
            _ => None,
        })
        .collect()
}

/// A short fader thins its marks until no two labels' glyphs overlap; their lines' leading may (a printed scale's
/// labels stand that close, as production's did).
#[trial]
fn a_short_fader_thins_its_marks_so_no_labels_overlap() {
    let tall = label_glyphs(900.0);
    let short = label_glyphs(180.0);
    assert!(short.len() < tall.len(), "the shorter track has fewer labels");
    for labels in [&tall, &short] {
        for (index, rect) in labels.iter().enumerate() {
            for other in &labels[index + 1..] {
                assert!(!rect.intersects(*other), "scale labels overlap: {rect:?} and {other:?}");
            }
        }
    }
}

/// At every height a fader's kept labels stand clear of each other: no two labels' glyphs touch, as production's
/// printed scale spaced them.
#[trial]
fn a_fader_scale_keeps_its_labels_clear_at_every_height() {
    for height in (120..=600).step_by(10) {
        let labels = label_glyphs(height as f32);
        for (index, rect) in labels.iter().enumerate() {
            for other in &labels[index + 1..] {
                assert!(!rect.intersects(*other), "at {height} two scale labels touch: {rect:?} and {other:?}");
            }
        }
    }
}

/// A fader given no thin list still drops the labels that would overlap one kept before it, as production's scale
/// did (K04: the master strip's -12 to -36 stood over each other).
#[trial]
fn a_short_fader_without_a_thin_list_drops_the_labels_that_would_overlap() {
    fn plain(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        Fader::new("Volume", data.bind("volume", 0.0), -96.0..=15.0).marks(MARKS.to_vec()).show(ui).into()
    }
    let tall = glyphs_of(Story::new("plain fader", plain), 900.0);
    let short = glyphs_of(Story::new("plain fader", plain), 180.0);
    assert!(short.len() < tall.len() && !short.is_empty(), "the shorter track keeps fewer labels: {} of {}", short.len(), tall.len());
    for (index, rect) in short.iter().enumerate() {
        for other in &short[index + 1..] {
            assert!(!rect.intersects(*other), "scale labels overlap: {rect:?} and {other:?}");
        }
    }
}

/// Two labels whose lines overlap only in their leading both stand: the fader keeps a label production's scale shows
/// where the lines, but not the glyphs, meet.
#[trial]
fn a_fader_keeps_labels_whose_lines_overlap_only_in_their_leading() {
    let close = (120..=600).step_by(10).find(|&height| {
        let lines = labels(height as f32);
        lines.iter().enumerate().any(|(index, rect)| lines[index + 1..].iter().any(|other| rect.intersects(*other)))
    });
    assert!(close.is_some(), "at some height two kept labels' lines overlap in their leading");
}

/// Where only some labels collide, the fader drops just those: it keeps the thin list and the other labels that still
/// fit, as production's scale showed its full list on a tall fader with one tight pair.
#[trial]
fn a_fader_thinned_by_overlap_keeps_the_thin_list_and_every_label_that_fits() {
    let all = labels(900.0).len();
    let partly = (120..=600).step_by(20).map(|height| labels(height as f32).len()).find(|count| *count < all);
    assert!(partly.is_some(), "some height in the sweep is too short for every label");
    assert!(
        (120..=600).step_by(20).any(|height| (THIN.len() + 1..all).contains(&labels(height as f32).len())),
        "some height keeps more labels than the thin list without keeping them all"
    );
    let short = labels(180.0);
    assert!(short.len() >= THIN.len(), "the thin list's labels are kept first");
}

/// Center and LFE keep their bound values and report the committed edits.
#[trial]
fn surround_fields_write_their_bindings_and_report_commits() {
    use craft_audio::ui::panner::SurroundPanner;
    use craft_behavior::Mixed;
    use craft_ui::contract::{Bind, Validity};
    use craft_ui::runtime::env::Message;
    use egui::{Key, Modifiers};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let center = Rc::new(RefCell::new(50.0));
    let lfe = Rc::new(RefCell::new(-20.0));
    let center_commit = Rc::new(Cell::new(None));
    let lfe_commit = Rc::new(Cell::new(None));
    let (c, l, cc, lc) = (center.clone(), lfe.clone(), center_commit.clone(), lfe_commit.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut c, mut l) = (c.borrow_mut(), l.borrow_mut());
        let out = SurroundPanner::new("Surround", Bind::given(Mixed::each([0.0, 0.0])))
            .center(Bind::bound(&mut *c).check(|value| if *value > 80.0 { Validity::Refuse(Message::new("Too high")) } else { Validity::Ok }))
            .lfe(Bind::bound(&mut *l))
            .show(ui);
        if out.center.is_some() {
            cc.set(out.center);
        }
        if out.lfe.is_some() {
            lc.set(out.lfe);
        }
    });
    fixture.settle();
    for (label, text) in [("Center", "30"), ("LFE", "-12")] {
        let target = fixture.by_label(label).expect("the field");
        fixture.click(&target).settle().key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    }
    assert_eq!(center_commit.get(), Some(*center.borrow()));
    assert_eq!(lfe_commit.get(), Some(*lfe.borrow()));
    assert!(*center.borrow() < 50.0 && *lfe.borrow() > -20.0);
    let before = *center.borrow();
    let target = fixture.by_label("Center").expect("the field");
    fixture.click(&target).settle().key(Key::A, Modifiers::COMMAND).type_text("99").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*center.borrow(), before, "the binding's check still refuses the edit");
}

/// A keyed parameter cell names its control with the key: a script finds the dial of a dial cell and the button of a
/// choice cell by key, each once, named by the cell's caption and hinted by its tooltip, and a click at the keyed
/// button steps the choice.
#[trial]
fn a_keyed_param_cell_is_found_and_driven_by_its_key() {
    use craft_audio::ui::controls::{ParamCell, ParamControl};
    use craft_ui::contract::Bind;
    use craft_ui::runtime::env::Label;
    use std::{cell::Cell, rc::Rc};
    let shape = Rc::new(Cell::new(0_usize));
    let bound = shape.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shapes: [Label; 3] = ["Sine".into(), "Square".into(), "Saw".into()];
        let mut drive = 0.3_f64;
        ParamCell::new("Drive", ParamControl::Dial(Bind::bound(&mut drive), 0.0..=1.0))
            .automation_key("plugin.drive")
            .tooltip("Drag to set the drive")
            .show(ui);
        let mut at = bound.get();
        ParamCell::new("Shape", ParamControl::Steps(Bind::bound(&mut at), &shapes))
            .automation_key("plugin.shape")
            .tooltip("Click for the next shape")
            .show(ui);
        bound.set(at);
    });
    fixture.settle();
    let tree = fixture.tree();
    for (key, label) in [("plugin.drive", "Drive"), ("plugin.shape", "Shape")] {
        let found = tree.find_key(key);
        assert_eq!(found.len(), 1, "one node carries {key}");
        let name = tree.name_of(found[0]).unwrap_or_default();
        assert!(name.starts_with(label), "{key} names the {label} cell's control: {name:?}");
        assert!(tree.hinted(found[0]), "the {label} cell's control carries the cell's tooltip");
    }
    let button = tree.find_key("plugin.shape").first().and_then(|node| tree.bounds_of(*node)).expect("the keyed button has bounds");
    fixture.click_at(button.center()).settle();
    assert_ne!(shape.get(), 0, "a click at the keyed button steps the choice");
}

/// The bounds of a dial cell's dial (keyed `key`) and of its caption (the other node named `caption`), the cell in
/// `layout`.
fn param_cell_parts(layout: craft_audio::ui::controls::ParamLayout, caption: &'static str) -> (egui::Rect, egui::Rect) {
    use craft_audio::ui::controls::{ParamCell, ParamControl};
    use craft_ui::contract::Bind;
    let mut fixture = Fixture::new(move |ui| {
        let mut attack = 0.3_f64;
        ParamCell::new(caption, ParamControl::Dial(Bind::bound(&mut attack), 0.0..=1.0))
            .automation_key("plugin.attack")
            .value_text("120 ms")
            .layout(layout)
            .show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    let dial = tree.find_key("plugin.attack").first().copied().expect("the keyed dial");
    let label = tree.keys().into_iter().find(|node| *node != dial && tree.name_of(*node) == Some(caption)).expect("the caption's node");
    (tree.bounds_of(dial).expect("the dial's bounds"), tree.bounds_of(label).expect("the caption's bounds"))
}

/// An instrument's knob panel names each knob under it, as production's did: under `ParamLayout::CaptionBelow` the
/// caption stands below the dial, and by default above it.
#[trial]
fn a_caption_below_param_cell_names_its_dial_under_it() {
    use craft_audio::ui::controls::ParamLayout;
    let (dial, caption) = param_cell_parts(ParamLayout::CaptionAbove, "Attack");
    assert!(caption.bottom() <= dial.top() + 0.5, "by default the caption stands over the dial: {caption:?} over {dial:?}");
    let (dial, caption) = param_cell_parts(ParamLayout::CaptionBelow, "Attack");
    assert!(caption.top() >= dial.bottom() - 0.5, "the caption stands under the dial: {caption:?} under {dial:?}");
}

/// In a strip's width both fields stand beside the square, each a text line high rather than a control high, so the
/// column stays near the square's height instead of pushing the strip's controls below down.
#[trial]
fn surround_fields_both_stand_beside_the_square_in_a_strip() {
    use craft_audio::ui::panner::SurroundPanner;
    use craft_behavior::Mixed;
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Bind, Show as _};
    let mut fixture = Fixture::new(|ui| {
        SurroundPanner::new("Surround", Bind::given(Mixed::each([0.0, 100.0]))).center(Bind::given(100.0)).lfe(Bind::given(-96.0)).show(ui);
        Button::new("Control").show(ui);
    });
    let room = 96.0;
    fixture.room(egui::vec2(room, 300.0)).settle();
    let square = fixture.by_label("Surround").expect("the square").rect;
    let control = fixture.by_label("Control").expect("the button").rect.height();
    // The square is at least a short plot, two control heights a side, as production's pad stood beside its fields.
    assert!(square.width() >= 2.0 * control - 0.5, "the square keeps a short plot's side, two controls of {control}: {square:?}");
    for label in ["Center", "LFE"] {
        let field = fixture.by_label(label).expect("the field").rect;
        assert!(field.left() >= square.right(), "{label} stands beside the square: {field:?}, square {square:?}");
        assert!(field.right() <= room + 0.5, "{label} keeps its room inside the strip's {room}: {field:?}");
        assert!(field.height() < control, "{label} stands a text line high, under a control's {control}: {field:?}");
    }
}

/// A panner with both fields in a strip `room` wide.
fn strip_panner(room: f32) -> Fixture {
    use craft_audio::ui::panner::SurroundPanner;
    use craft_behavior::Mixed;
    use craft_ui::contract::Bind;
    let mut fixture = Fixture::new(|ui| {
        SurroundPanner::new("Surround", Bind::given(Mixed::each([0.0, 100.0]))).center(Bind::given(100.0)).lfe(Bind::given(-96.0)).show(ui);
    });
    fixture.room(egui::vec2(room, 300.0)).settle();
    fixture
}

/// Each name sits on its field and the two pairs touch, as production's column stood: a rack row's height already
/// holds its tight gap, so the column ends near the square's foot instead of a gap per row below it.
#[trial]
fn surround_field_rows_touch_so_the_column_ends_near_the_square() {
    let fixture = strip_panner(96.0);
    let text = |label: &str| fixture.texts().iter().find(|text| text.text == label).expect("the name").rect;
    let field = |label: &str| fixture.by_label(label).expect("the field").rect;
    let rows = [text("Center"), field("Center"), text("LFE"), field("LFE")];
    for pair in rows.windows(2) {
        assert!(pair[1].top() <= pair[0].bottom() + 0.5, "a row stands a gap below the one over it: {:?} under {:?}", pair[1], pair[0]);
    }
}

/// The speakers are dots in the names' dim ink, not squares in the text's: production's room marks stood back from
/// the puck.
#[trial]
fn surround_speakers_are_dim_dots() {
    let mut fixture = strip_panner(96.0);
    let square = fixture.by_label("Surround").expect("the square").rect;
    let shapes = fixture.frame_shapes();
    let name_ink = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "Center" => {
                let color = text.galley.job.sections.first()?.format.color;
                Some(if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color })
            }
            _ => None,
        })
        .expect("the Center name");
    let dots = shapes
        .iter()
        .filter(|shape| matches!(shape, egui::Shape::Circle(circle) if square.contains(circle.center) && circle.fill == name_ink))
        .count();
    assert!(dots >= 5, "the five speakers are dots in the names' dim ink {name_ink:?}: {dots} found");
}

/// A console can protect its levels from stray clicks while letting a drag begin anywhere on the rail.
#[trial]
fn drag_only_faders_ignore_single_track_clicks_and_still_follow_drags() {
    use craft_ui::contract::Bind;
    use craft_ui::value_drag::TrackPress;
    use std::{cell::RefCell, rc::Rc};

    for drag_only in [false, true] {
        let volume = Rc::new(RefCell::new(0.0));
        let bound = Rc::clone(&volume);
        let mut fixture = Fixture::new(move |ui| {
            let mut value = bound.borrow_mut();
            let fader = Fader::new("Volume", Bind::bound(&mut *value), -96.0..=15.0).automation_key("volume");
            let fader = if drag_only { fader.track_press(TrackPress::DragOnly) } else { fader };
            fader.show(ui);
        });
        fixture.room(Vec2::new(300.0, 400.0)).settle();
        let node = *fixture.tree().find_key("volume.track").first().expect("the keyed track");
        let middle = fixture.target(node).expect("the track's bounds").center();
        let before = *volume.borrow();
        fixture.click_at(middle).settle();
        let clicked = *volume.borrow();
        if drag_only {
            assert_eq!(clicked, before, "a bare click must leave the level alone");
        } else {
            assert!(clicked < before, "the default fader still jumps to a track click");
        }
        fixture.drag_at(middle + Vec2::new(0.0, 42.0), Vec2::new(0.0, 24.0)).settle();
        assert!(*volume.borrow() < clicked, "a drag can start below the cap");
    }
}

/// A light click can drift on the rail or on the cap. Waiting before a fine drag still moves the cap.
#[trial]
fn desktop_fader_clicks_tolerate_drift_and_held_drags_keep_their_travel() {
    use craft_ui::contract::Bind;
    use craft_ui::testing::pointer;
    use craft_ui::value_drag::TrackPress;
    use std::{cell::RefCell, rc::Rc};

    let pull = |policy, key: &str, distance, held| {
        let value = Rc::new(RefCell::new(0.0));
        let bound = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut level = bound.borrow_mut();
            Fader::new("Volume", Bind::bound(&mut *level), -96.0..=15.0).track_press(policy).automation_key("volume").show(ui);
        });
        fixture.room(Vec2::new(300.0, 400.0)).settle();
        let node = *fixture.tree().find_key(key).first().expect("the keyed part");
        let target = fixture.target(node).expect("the part's bounds");
        let end = target.center() + Vec2::new(0.0, distance);
        fixture.press(&target);
        if held {
            fixture.advance(1.0).idle(1);
        }
        fixture.frame(vec![pointer::moved(end)]).release_at(end).settle();
        *value.borrow()
    };
    for key in ["volume.thumb", "volume.track"] {
        let desktop = TrackPress::DesktopDragOnly;
        let ordinary = TrackPress::DragOnly;
        assert_eq!(pull(desktop, key, 6.0, false), 0.0, "{key}: a brief drift must not set the level");
        let dragged = pull(ordinary, key, 8.0, false);
        assert!(dragged < 0.0, "{key}: an intentional drag lowers the level");
        assert_eq!(pull(desktop, key, 8.0, false), dragged, "{key}: count travel from the press");
    }
    let fine = pull(TrackPress::DragOnly, "volume.thumb", 5.0, false);
    assert!(fine < 0.0);
    assert_eq!(pull(TrackPress::DesktopDragOnly, "volume.thumb", 5.0, true), fine);
}

/// A script drags a fader from the middle of its keyed cap (`<key>.thumb`, L-222): the node is the part a press grabs,
/// not the slider with its scale labels beside the track, and it reads the fader's value.
#[trial]
fn a_drag_from_the_keyed_fader_node_moves_the_fader() {
    use craft_ui::contract::Bind;
    use std::{cell::RefCell, rc::Rc};
    let volume = Rc::new(RefCell::new(0.0));
    let bound = Rc::clone(&volume);
    let mut fixture = Fixture::new(move |ui| {
        let mut volume = bound.borrow_mut();
        Fader::new("Volume", Bind::bound(&mut *volume), -96.0..=15.0)
            .marks(MARKS.to_vec())
            .thin_marks(THIN.to_vec())
            .floor_text("-∞".into())
            .automation_key("volume")
            .show(ui);
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    let node = *fixture.tree().find_key("volume.thumb").first().expect("the keyed cap");
    let before = fixture.tree().value_of(node).map(str::to_owned);
    assert!(before.is_some(), "the keyed node reads the fader's value");
    let target = fixture.target(node).expect("the keyed cap's bounds");
    fixture.drag(&target, Vec2::new(0.0, 60.0)).settle();
    assert!(*volume.borrow() < 0.0, "a drag down from the keyed node lowers the fader");
    let node = *fixture.tree().find_key("volume.thumb").first().expect("the keyed cap");
    assert_ne!(fixture.tree().value_of(node).map(str::to_owned), before, "the keyed node reads the lowered value");
}

/// A script's double click on the keyed fader's cap (`<key>.thumb`) resets it, also for a host that gives the value and
/// applies the fader's edits. The injected double click sends the first release and the second press in one frame, as
/// a host's paced click does (`HostWindow::inject_click` with a count of two).
#[trial]
fn a_double_click_on_the_keyed_fader_resets_it_when_the_second_press_shares_a_frame() {
    use craft_ui::contract::Bind;
    use craft_ui::testing::pointer;
    use std::{cell::RefCell, rc::Rc};
    let volume = Rc::new(RefCell::new(-12.0));
    let bound = Rc::clone(&volume);
    let mut fixture = Fixture::new(move |ui| {
        let given = *bound.borrow();
        let out = Fader::new("Volume", Bind::given(given), -96.0..=15.0).reset(0.0).automation_key("volume").show(ui);
        if let Some(value) = out.events.iter().find_map(|event| match event {
            craft_behavior::EditEvent::Set { after, .. } | craft_behavior::EditEvent::Commit { after, .. } => Some(*after),
            _ => None,
        }) {
            *bound.borrow_mut() = value;
        }
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    let node = *fixture.tree().find_key("volume.thumb").first().expect("the keyed fader's cap");
    let at = fixture.target(node).expect("the cap's bounds").center();
    // A paced client's steps, a quarter second apart, the presses within the double-click time.
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).advance(0.25);
    fixture.frame(vec![pointer::release(at), pointer::press(at)]).advance(0.25).frame(vec![pointer::release(at)]).settle();
    assert_eq!(*volume.borrow(), 0.0, "the double click sets the fader's reset value");
}

/// The pan readout opens for typing with its value selected, by a click or a script's activation, so what is typed
/// replaces it; Enter applies the typed pan to the knob and ends the edit, as production's readout did.
#[trial]
fn enter_applies_a_typed_pan_that_replaced_the_selected_value() {
    use craft_audio::ui::controls::PanKnob;
    use craft_ui::contract::Bind;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    use std::{cell::Cell, rc::Rc};
    for by_script in [false, true] {
        let pan = Rc::new(Cell::new(30.0));
        let model = Rc::clone(&pan);
        let mut fixture = Fixture::new(move |ui| {
            let typed = PanKnob::new("Pan", Bind::given(model.get())).automation_key("pan").value_key("panValue").show(ui).typed;
            if let Some(value) = typed {
                model.set(value);
            }
        });
        fixture.settle();
        let node = *fixture.tree().find_key("panValue").first().expect("the keyed readout");
        let readout = fixture.target(node).expect("the readout's bounds");
        if by_script {
            fixture.access(AccessActionKind::Click, &readout).settle();
        } else {
            fixture.click(&readout).settle();
        }
        fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pan.get(), 7.0, "the typed pan replaced the selected value and Enter applied it (script: {by_script})");
        assert!(fixture.focused_stop().is_none(), "Enter ended the edit (script: {by_script})");
    }
}

/// A choice cell's button steps forward on a click and back on a secondary click, wrapping at both ends: every choice
/// comes round once before the start does, a secondary click on the first choice reaches the last, and a keyboard
/// activation steps forward as a click does. Each frame runs a second pass, which steps nothing of its own.
#[trial]
fn a_steps_cell_cycles_both_ways_and_wraps() {
    use craft_audio::ui::controls::{ParamCell, ParamControl};
    use craft_ui::contract::Bind;
    use craft_ui::runtime::env::Label;
    use craft_ui::testing::pointer;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};
    // Four choices, so a pass that stepped again (two steps a click) would come back to the start after two clicks.
    let choices: [Label; 4] = ["Sine".into(), "Square".into(), "Saw".into(), "Noise".into()];
    let count = choices.len();
    let start = 0usize;
    let index = Rc::new(RefCell::new(start));
    let bound = Rc::clone(&index);
    let mut fixture = Fixture::new(move |ui| {
        let mut index = bound.borrow_mut();
        ParamCell::new("Shape", ParamControl::Steps(Bind::bound(&mut *index), &choices)).show(ui);
        drop(index);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs every frame's pass again");
        }
    });
    fixture.idle(2);
    let button = fixture.by_label("Shape").expect("the cell's button");
    // Clicks stand apart by more than the double-click time, so each is a click of its own.
    let click = |fixture: &mut Fixture| {
        fixture.click(&button).idle(30);
        *index.borrow()
    };

    let at = button.center();
    let secondary_click = |fixture: &mut Fixture| {
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]).idle(30);
        *index.borrow()
    };

    // The keyboard goes first, while no click has moved focus: Tab reaches the cell's one stop.
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::Space, Modifiers::NONE).idle(2);
    let by_key = *index.borrow();
    assert_ne!(by_key, start, "a keyboard activation steps off the start");
    assert_eq!(secondary_click(&mut fixture), start, "a secondary click steps back to where the activation left");

    let last = secondary_click(&mut fixture);
    assert_ne!(last, start, "a secondary click on the first choice moves off it");
    assert_eq!(click(&mut fixture), start, "a click from the choice a secondary click reached comes back to the start");

    let mut seen = vec![start];
    for _ in 1..count {
        let next = click(&mut fixture);
        assert!(!seen.contains(&next), "each click reaches a choice not yet seen: {next} after {seen:?}");
        seen.push(next);
    }
    assert_eq!(seen[1], by_key, "a keyboard activation steps forward as a click does");
    assert_eq!(seen.last(), Some(&last), "the secondary click from the first choice reached the last one clicks come to");
    assert_eq!(click(&mut fixture), start, "the click after the last choice wraps to the start");
}

/// Tab onto a keyed fader focuses the node its key names, so a script that reads the focused node's key finds the
/// fader. Guards against a key that named only the cap, which never takes focus, so the focused node read unkeyed
/// (L-222).
#[trial]
fn tab_onto_a_keyed_fader_focuses_the_node_its_key_names() {
    use craft_ui::contract::Bind;
    use egui::{Key, Modifiers};
    let mut fixture = Fixture::new(|ui| {
        Fader::new("Volume", Bind::given(0.0), -96.0..=15.0).automation_key("volume").show(ui);
    });
    fixture.room(Vec2::new(300.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let tree = fixture.tree();
    assert_eq!(tree.key_of(tree.focused_key()), Some("volume"), "the focused node is the one the fader's key names");
}

#[trial]
fn audio_controls_expose_their_own_automation_nodes() {
    use craft_audio::ui::{controls::PanKnob, panner::SurroundPanner};
    use craft_behavior::Mixed;
    use craft_ui::contract::Bind;
    let mut fixture = Fixture::new(|ui| {
        Fader::new("Volume", Bind::given(0.0), -96.0..=15.0).automation_key("volume").show(ui);
        PanKnob::new("Pan", Bind::given(0.0)).automation_key("pan").show(ui);
        SurroundPanner::new("Surround", Bind::given(Mixed::each([0.0, 0.0])))
            .center(Bind::given(50.0))
            .lfe(Bind::given(-20.0))
            .automation_key("surround")
            .show(ui);
    });
    fixture.settle();
    for key in ["volume", "volume.thumb", "pan", "surround", "surround.center", "surround.lfe"] {
        assert_eq!(fixture.tree().find_key(key).len(), 1, "{key}");
    }
}

/// A stepped choice must resolve its requested face. An unregistered variant
/// silently falls back to an outlined secondary button.
#[trial]
fn filled_parameter_choices_show_a_readout_without_a_resting_outline() {
    use craft_audio::ui::controls::{ParamCell, ParamControl};
    use craft_ui::buttons::{Button, PushButtonLook};
    use craft_ui::contract::Bind;

    let mut fixture = Fixture::new(|ui| {
        let choices = ["Sine".into(), "Square".into()];
        ParamCell::new("Shape", ParamControl::Steps(Bind::given(0), &choices)).show(ui);
    });
    fixture.root_value(PushButtonLook::Filled).settle();
    let style = fixture.styles_of(std::any::type_name::<Button<'static>>()).into_iter().next().expect("a choice button");
    let face = style.looks.surface.as_ref().expect("a button face");
    assert!(face.fill.off.rest.egui().a() > 0, "retain a well behind the value");
    assert!(face.border.as_ref().is_none_or(|edge| edge.off.rest.egui().a() == 0), "no edge until hover or focus");
}
