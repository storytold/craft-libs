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

fn labels(height: f32) -> Vec<Rect> {
    let mut fixture = Fixture::story(&Story::new("fader", fader));
    fixture.room(Vec2::new(300.0, height)).settle();
    fixture.texts().iter().filter(|text| text.text == "-∞" || text.text.parse::<i32>().is_ok()).map(|text| text.rect).collect()
}

#[trial]
fn a_short_fader_thins_its_marks_so_no_labels_overlap() {
    let tall = labels(900.0);
    let short = labels(180.0);
    assert!(short.len() < tall.len(), "the shorter track has fewer labels");
    for labels in [&tall, &short] {
        for (index, rect) in labels.iter().enumerate() {
            for other in &labels[index + 1..] {
                assert!(!rect.intersects(*other), "scale labels overlap: {rect:?} and {other:?}");
            }
        }
    }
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

/// A script drags a fader from the middle of its keyed node, as production keyed the cap: the node is the part a press
/// grabs, not the slider with its scale labels beside the track.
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
    let node = *fixture.tree().find_key("volume").first().expect("the keyed fader");
    let target = fixture.target(node).expect("the keyed fader's bounds");
    fixture.drag(&target, Vec2::new(0.0, 60.0)).settle();
    assert!(*volume.borrow() < 0.0, "a drag down from the keyed node lowers the fader");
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
    for key in ["volume", "pan", "surround", "surround.center", "surround.lfe"] {
        assert_eq!(fixture.tree().find_key(key).len(), 1, "{key}");
    }
}
