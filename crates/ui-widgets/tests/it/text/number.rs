//! The number field's own logic: stepping, the range on typed values, presets and the label scrub across a pointer warp.

use craft_host::{AppInfo, Host};
use craft_ui::contract::{Bind, Entry, FieldLayout, GlyphLabel, InsideLabel, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::Field;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{click, drag};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::{FieldLook, NumberField, NumberPick, PopupSliderEscape};
use egui::{Event, Key, Modifiers, Pos2, Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::ops::RangeInclusive;
use std::sync::Arc;

const START: f64 = 10.0;

#[trial]
fn numeric_only_inline_affixes_preserve_caret_input_without_restoring_deleted_text() {
    use craft_behavior::{AccessAction, AccessData, NumberCodec};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;
    use egui::accesskit::{ActionRequest, NodeId, Role as AccessRole, TextPosition, TextSelection, TreeId};
    use std::rc::Rc;

    for policy in 0..3 {
        for paste in [false, true] {
            for edit in 0..4 {
                let value = Rc::new(Cell::new(Some(1.0)));
                let shown = value.clone();
                let mut fixture = Fixture::new(move |ui| {
                    let mut now = shown.get();
                    let field = NumberField::new("Area", Bind::bound(&mut now)).unit("m2").numeric_only(policy == 1);
                    let field = if policy == 2 { field.codec(NumberCodec::default().numeric_only()) } else { field };
                    field.show(ui);
                    shown.set(now);
                });
                fixture.root_value(NumberLook::Inline);
                fixture.settle();
                let field = fixture.by_label("Area").expect("the inline number field");
                let run = fixture
                    .tree()
                    .children_of(field.node)
                    .into_iter()
                    .find(|node| fixture.tree().role_of(*node) == Some(Role::Node(AccessRole::TextRun)))
                    .expect("the field's accessible text run");
                let (anchor, focus) = match edit {
                    0 => (1, 1),
                    1 => (1, 4),
                    2 => (0, 1),
                    _ => (1, 2),
                };
                let selection = TextSelection {
                    anchor: TextPosition { node: NodeId(run.raw()), character_index: anchor },
                    focus: TextPosition { node: NodeId(run.raw()), character_index: focus },
                };
                fixture
                    .frame(vec![Event::AccessKitActionRequest(ActionRequest {
                        action: AccessAction::SetTextSelection,
                        target_tree: TreeId::ROOT,
                        target_node: NodeId(field.node.raw()),
                        data: Some(AccessData::SetTextSelection(selection)),
                    })])
                    .settle();
                let tree = fixture.tree();
                let selected = tree.update().nodes.iter().find(|(id, _)| id.0 == field.node.raw()).unwrap().1.text_selection().unwrap();
                assert_eq!((selected.anchor.character_index, selected.focus.character_index), (anchor, focus));
                assert_eq!(value.get(), Some(1.0), "placing a caret or selection must not step the field");
                if edit != 0 {
                    fixture.key(Key::Backspace, Modifiers::NONE).settle();
                }
                if edit == 3 {
                    assert_eq!(
                        fixture.tree().value_of(field.node),
                        Some("1m2"),
                        "deleting the separator preserves the remaining unit without restoring whitespace"
                    );
                    assert_eq!(value.get(), Some(1.0));
                }
                if edit < 2 {
                    let input = if policy == 0 { "3" } else { "a3" };
                    if paste {
                        fixture.frame(vec![Event::Paste(input.into())]).settle();
                    } else {
                        fixture.type_text(input).settle();
                    }
                    assert!(!fixture.tree().value_of(field.node).unwrap_or_default().contains('a'));
                    if edit == 1 {
                        assert_eq!(fixture.tree().value_of(field.node), Some("13"), "a deleted suffix stays absent from the draft");
                    }
                }
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                assert_eq!(
                    value.get(),
                    if edit == 2 {
                        None
                    } else if edit == 3 {
                        Some(1.0)
                    } else {
                        Some(13.0)
                    },
                    "the unit's digit is never numeric input: policy={policy}, paste={paste}, edit={edit}"
                );
            }
        }
    }
}

#[trial]
fn numeric_only_draft_does_not_mistake_input_digits_for_a_unit_without_its_separator() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;

    let value = std::rc::Rc::new(Cell::new(Some(1.0)));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        NumberField::new("Count", Bind::bound(&mut now)).unit("2").numeric_only(true).show(ui);
        shown.set(now);
    });
    fixture.root_value(NumberLook::Inline);
    fixture.settle();
    let field = fixture.by_label("Count").expect("the inline number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("12").settle();
    assert_eq!(fixture.tree().value_of(field.node), Some("12"), "an all-digit affix without its separator cannot identify formatting");
}

#[trial]
fn display_clamped_relative_text_uses_the_stored_run_start() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (initial, input, expected) in [(0.0, "+5", 5.0), (1000.0, "*0.5", 500.0), (100.0, "+5", 105.0)] {
        for clamp in [false, true] {
            let value = Rc::new(Cell::new(Some(initial)));
            let shown = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = shown.get();
                NumberField::new("Length", Bind::bound(&mut now)).range(1.0..=500.0).clamp_display(clamp).show(ui);
                shown.set(now);
            });
            fixture.settle();
            let field = fixture.by_label("Length").expect("the number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(input).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(expected), "initial={initial}, input={input}, clamp={clamp}");
        }
    }
}

#[trial]
fn strict_number_display_clamped_scrubs_start_at_the_visible_bound_and_cancel_to_the_stored_value() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (initial, travel, bounded) in [(1000.0, -10.0, 490.0), (-100.0, 10.0, 11.0)] {
        for clamp in [false, true] {
            for cancel in [false, true] {
                let value = Rc::new(Cell::new(Some(initial)));
                let events = Rc::new(RefCell::new(Vec::new()));
                let (shown, seen) = (value.clone(), events.clone());
                let mut fixture = Fixture::new(move |ui| {
                    Field::new("Length").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                        let mut now = shown.get();
                        let out = NumberField::new("Length", Bind::bound(&mut now))
                            .range(1.0..=500.0)
                            .step(1.0)
                            .clamp_display(clamp)
                            .scrub_by_label()
                            .show(ui);
                        shown.set(now);
                        seen.borrow_mut().extend(out.edit.events);
                    });
                });
                fixture.settle();
                let label = fixture.by_role(Role::LABEL).first().expect("the scrub label").center();
                fixture.drag_hold_at(label, Vec2::new(travel, 0.0)).settle();
                let expected = if clamp { bounded } else { initial.clamp(1.0, 500.0) };
                assert_eq!(value.get(), Some(expected), "the first inward movement uses the visible origin only when opted in");
                if cancel {
                    fixture.key(Key::Escape, Modifiers::NONE).settle();
                    assert_eq!(value.get(), Some(initial), "Escape restores the actual stored value");
                }
                fixture.release_at(label + Vec2::new(travel, 0.0)).settle();
                if !cancel {
                    assert!(
                        events.borrow().iter().any(|event| matches!(event,
                            EditEvent::Commit { before: Mixed::Same(Some(before)), after: Some(after), .. }
                                if *before == initial && *after == expected
                        )),
                        "Undo's before value is stored, not the display bound: {:?}",
                        events.borrow()
                    );
                }
            }
        }
    }
}

#[trial]
fn strict_number_named_presets_honor_the_effective_codec_policy() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use craft_ui::text::NamedOr;
    use std::rc::Rc;

    for policy in 0..3 {
        let value = Rc::new(RefCell::new(NamedOr::Number(5.0)));
        let shown = value.clone();
        let presets = vec![Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics")];
        let mut fixture = Fixture::new(move |ui| {
            let mut now = shown.borrow_mut();
            let field = NumberField::named("Kerning", Bind::bound(&mut *now)).presets(&presets).numeric_only(policy == 1);
            let field = if policy == 2 { field.codec(NumberCodec::default().numeric_only()) } else { field };
            field.show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Kerning").expect("the named number");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("metrics").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(
            *value.borrow(),
            if policy == 0 { NamedOr::Named(Metrics) } else { NamedOr::Number(5.0) },
            "a supplied strict codec cannot reopen preset-name typing"
        );
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("13").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), NamedOr::Number(13.0), "all policies still accept numbers");
    }
}

/// A number field of a fixed id, driven frame by frame.
struct Rig {
    frames: Frames,
    value: RefCell<Option<f64>>,
    rect: Cell<Rect>,
    picked: Cell<Option<NumberPick>>,
    range: Option<RangeInclusive<f64>>,
    presets: Vec<Entry<NumberPick>>,
    looks: Looks,
}

/// How the rig's field writes and steps its value.
#[derive(Clone, Copy, Default)]
struct Looks {
    /// The field writes whole numbers (`fixed_decimals(0)`).
    whole: bool,
    /// An arrow step keeps the value's decimals (`step_keeps_decimals`).
    keeps: bool,
    /// Shift nudges the value by the fine step.
    shift_fine: bool,
}

impl Rig {
    fn new(start: f64, range: Option<RangeInclusive<f64>>) -> Rig {
        let mut rig = Rig {
            frames: Frames::new(),
            value: RefCell::new(Some(start)),
            rect: Cell::new(Rect::NOTHING),
            picked: Cell::new(None),
            range,
            presets: Vec::new(),
            looks: Looks::default(),
        };
        rig.idle(3);
        rig
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, value, rect, picked, range, presets, looks } = self;
        frames.frame(events, |ui| show(ui, value, rect, picked, range, presets, *looks));
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn focus(&mut self) {
        let Rig { frames, value, rect, picked, range, presets, looks } = self;
        let at = rect.get().center();
        click(frames, at, &mut |ui| show(ui, value, rect, picked, range, presets, *looks));
        self.idle(2);
    }

    fn drag(&mut self, by: Vec2) {
        let Rig { frames, value, rect, picked, range, presets, looks } = self;
        let from = rect.get().center();
        drag(frames, from, by, &mut |ui| show(ui, value, rect, picked, range, presets, *looks));
        self.idle(2);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![key_press(key, modifiers)]);
        self.idle(3);
    }

    fn value(&self) -> Option<f64> {
        *self.value.borrow()
    }
}

fn show(
    ui: &mut Ui,
    value: &RefCell<Option<f64>>,
    rect: &Cell<Rect>,
    picked: &Cell<Option<NumberPick>>,
    range: &Option<RangeInclusive<f64>>,
    presets: &[Entry<NumberPick>],
    looks: Looks,
) {
    let mut guard = value.borrow_mut();
    let mut field = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").shift_fine_arrows(looks.shift_fine);
    if let Some(range) = range {
        field = field.range(range.clone());
    }
    if !presets.is_empty() {
        field = field.presets(presets);
    }
    if looks.whole {
        field = field.fixed_decimals(0);
    }
    if looks.keeps {
        field = field.step_keeps_decimals();
    }
    let out = field.show(ui);
    rect.set(out.response.rect);
    if out.preset.is_some() {
        picked.set(out.preset);
    }
}

/// The window losing focus while a value is typed keeps the draft and commits nothing; back in the window, typing
/// goes on from the draft. The draft is a sum, which applies only on commit (a plain number applies as typed), so
/// the value tells whether the blur committed it.
#[trial]
fn a_window_blur_mid_typing_keeps_the_typed_draft() {
    let mut rig = Rig::new(5.0, None);
    rig.focus();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.frame(vec![Event::Text("1+1".into())]);
    rig.idle(1);
    rig.frame(vec![Event::WindowFocused(false)]);
    rig.idle(2);
    assert_eq!(rig.value(), Some(5.0), "the blur commits nothing");
    assert!(rig.frames.texts().iter().any(|text| text.text == "1+1"), "the field still shows the typed draft");
    rig.frame(vec![Event::WindowFocused(true)]);
    rig.idle(1);
    rig.frame(vec![Event::Text("0".into())]);
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.value(), Some(11.0), "typing went on from the draft");
}

/// An arrow goes to the next multiple of the step in its direction, Shift moves ten steps, and the range holds.
#[trial]
fn arrows_step_to_the_next_multiple_and_stay_in_range() {
    let mut rig = Rig::new(5.1, Some(0.0..=7.0));
    rig.focus();
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(5.0), "down from 5.1 goes to 5");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(7.0), "up reaches the end of the range");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(7.0), "up at the end stays there");
    rig.key(Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(rig.value(), Some(0.0), "Shift moves ten steps and stops at the start of the range");
}

#[trial]
fn shift_can_fine_tune_a_number_without_changing_the_page_step() {
    let mut rig = Rig::new(START, None);
    rig.looks.shift_fine = true;
    rig.looks.keeps = true;
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::SHIFT);
    let fine = rig.value().unwrap() - START;
    rig.key(Key::ArrowDown, Modifiers::ALT);
    assert_eq!(rig.value(), Some(START), "Alt reverses the Shift step");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    let plain = rig.value().unwrap() - START;
    assert!(fine > 0.0 && fine < plain);
    rig.key(Key::PageUp, Modifiers::NONE);
    assert!(rig.value().unwrap() - (START + plain) > plain);
    rig.key(Key::PageDown, Modifiers::NONE);
    rig.key(Key::ArrowDown, Modifiers::SHIFT);
    assert!((rig.value().unwrap() - START - (plain - fine)).abs() < 1e-9);
}

#[trial]
fn fine_number_arrows_leave_horizontal_commands_to_the_caret_and_step_vertically_by_a_page() {
    use craft_host::target::Os;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let value = Rc::new(Cell::new(110.25));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = shown.get();
            NumberField::named("Tempo", Bind::bound(&mut now)).step(1.0).fixed_decimals(3).step_keeps_decimals().shift_fine_arrows(true).show(ui);
            shown.set(now);
        });
        fixture.os(os).settle();
        let field = fixture.by_label("Tempo").expect("the tempo field");
        fixture.click(&field).settle();
        let start = value.get();
        fixture.key(Key::ArrowLeft, Modifiers::COMMAND).settle();
        assert_eq!(value.get(), start, "{os:?} horizontal caret motion");
        fixture.key(Key::PageUp, Modifiers::NONE).settle();
        let page = value.get();
        assert!(page > start);
        fixture.key(Key::ArrowDown, Modifiers::COMMAND).settle();
        assert_eq!(value.get(), start, "{os:?} command down reverses one page");
        fixture.key(Key::ArrowUp, Modifiers::COMMAND).settle();
        assert_eq!(value.get(), page, "{os:?} command up moves one page");
    }
}

#[trial]
fn proportional_field_wheel_preserves_fractional_turns_and_each_events_shift_state() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(50.0_f64));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        with_env(
            ui,
            |env| env.wheel = Some(WheelScope::Free),
            |ui| {
                NumberField::named("Speed", Bind::bound(&mut now)).range(0.0..=100.0).step(1.0).fixed_decimals(3).proportional_wheel().show(ui);
            },
        );
        shown.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Speed").expect("the speed field");
    fixture.frame(vec![Event::PointerMoved(field.center())]);
    let wheel = |y, modifiers| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, y),
        modifiers,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    let base = value.get();
    fixture.frame(vec![wheel(0.25, Modifiers::NONE)]);
    let quarter = value.get() - base;
    assert!(quarter > 0.0 && quarter < 1.0);
    fixture.frame(vec![wheel(1.0, Modifiers::SHIFT), wheel(1.0, Modifiers::NONE)]);
    let mixed = value.get();
    assert!((mixed - base - quarter * 5.4).abs() < 1e-9);
    fixture.idle(4);
    assert_eq!(value.get(), mixed);
}

/// The wheel over a field without the focus announces the value it left once, when its gesture ends; a focused field's
/// value is read from its own node.
#[trial]
fn a_wheel_gesture_on_an_unfocused_field_announces_the_final_value_once() {
    use craft_ui::contract::Validity;
    use craft_ui::runtime::env::{Message, WheelScope, with_env};
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::access::NodeKey;
    use craft_ui::testing::focus::set_value;
    use craft_ui::testing::pointer::{moved, part_rect_of_node, press, release, wheel_lines};
    use craft_ui::text::StepArrows;
    #[derive(Clone, Copy, Debug, PartialEq, craft_ui::contract::MemoProps)]
    enum Case {
        /// The field names itself.
        Named,
        /// The field has no name of its own and sits in a labeled row.
        InRow,
        Focused,
        /// The binding refuses every value over 50.
        Refused,
        Fixed,
        Blank,
        /// Assistive technology sets the value, which focuses the field.
        AccessSet,
        StepButton,
    }
    for case in [Case::Named, Case::InRow, Case::Focused, Case::Refused, Case::Fixed, Case::Blank, Case::AccessSet, Case::StepButton] {
        let (value, field) = (Cell::new(50.0_f64), Cell::new((egui::Id::NULL, Rect::NOTHING)));
        let mut show = |ui: &mut Ui| {
            let mut now = value.get();
            with_env(
                ui,
                |env| env.wheel = Some(WheelScope::Free),
                |ui| {
                    let mut number = |ui: &mut Ui, name: &'static str| {
                        let binding = Bind::bound(&mut now).check_with(case, |&case, &value| match case {
                            Case::Refused if value > 50.0 => Validity::Refuse(Message::new("Too fast")),
                            Case::Fixed => Validity::Fix(50.0),
                            Case::Blank => Validity::Fix(f64::INFINITY),
                            _ => Validity::Ok,
                        });
                        let mut number = NumberField::named(name, binding).range(0.0..=100.0).step(1.0).unit("rpm");
                        if case == Case::StepButton {
                            number = number.step_arrows(StepArrows::Leading);
                        }
                        let out = number.show(ui);
                        field.set((out.edit.response.id, out.edit.response.rect));
                    };
                    if case == Case::InRow {
                        Field::new("Speed").show(ui, |ui, _| number(ui, ""));
                    } else {
                        number(ui, "Speed");
                    }
                },
            );
            value.set(now);
        };
        let mut frames = Frames::new();
        frames.idle(2, &mut show);
        if case == Case::Focused {
            request(&frames.ctx, FocusTarget::Id(field.get().0));
        }
        frames.frame(vec![moved(field.get().1.center())], &mut show);
        frames.idle(2, &mut show);
        take_output(&frames.ctx);
        let mut said = Vec::new();
        for _ in 0..2 {
            frames.frame(vec![wheel_lines(1.0)], &mut show);
            said.extend(take_output(&frames.ctx).announcements);
        }
        assert_eq!(said, Vec::<String>::new(), "{case:?}: nothing while the gesture runs");
        if case == Case::StepButton {
            let node = NodeKey::of(field.get().0).into();
            let up = part_rect_of_node(&frames.ctx, node, NumberField::STEP_UP).expect("the up step button").center();
            frames.frame(vec![moved(up)], &mut show);
            frames.frame(vec![press(up)], &mut show);
            said.extend(take_output(&frames.ctx).announcements);
            assert_eq!(said, ["Speed 52 rpm"], "the press ends and announces the wheel run immediately");
            frames.frame(vec![release(up)], &mut show);
        } else if case == Case::AccessSet {
            frames.frame(vec![set_value(field.get().0, 75.0)], &mut show);
        } else if case != Case::Blank {
            // The pass that ends the first gesture starts the next one.
            frames.advance(craft_behavior::GESTURE_GAP * 2.0);
            frames.frame(vec![wheel_lines(1.0)], &mut show);
        }
        said.extend(take_output(&frames.ctx).announcements);
        frames.advance(craft_behavior::GESTURE_GAP * 2.0);
        for _ in 0..3 {
            frames.frame(Vec::new(), &mut show);
            said.extend(take_output(&frames.ctx).announcements);
        }
        let (left, expected): (f64, &[&str]) = match case {
            Case::Named | Case::InRow => (53.0, &["Speed 52 rpm", "Speed 53 rpm"]),
            Case::Focused => (53.0, &[]),
            Case::Refused | Case::Fixed => (50.0, &[]),
            Case::Blank => (f64::INFINITY, &["Speed —"]),
            Case::AccessSet => (75.0, &[]),
            Case::StepButton => (53.0, &["Speed 52 rpm"]),
        };
        assert_eq!(value.get(), left, "{case:?}: the value the gesture left");
        assert_eq!(said, expected, "{case:?}: after the gesture");
    }
}

/// Left and Right move the caret in the text, with or without Shift, and leave the value alone; Up and Down step it.
#[trial]
fn horizontal_arrows_move_the_caret_and_leave_the_value() {
    let mut rig = Rig::new(2360.0, None);
    rig.focus();
    for (key, modifiers) in [
        (Key::ArrowLeft, Modifiers::NONE),
        (Key::ArrowRight, Modifiers::NONE),
        (Key::ArrowLeft, Modifiers::SHIFT),
        (Key::ArrowRight, Modifiers::SHIFT),
    ] {
        rig.key(key, modifiers);
        assert_eq!(rig.value(), Some(2360.0), "{key:?} with {modifiers:?} leaves the value");
    }
    rig.key(Key::End, Modifiers::NONE);
    rig.key(Key::ArrowLeft, Modifiers::NONE);
    rig.frame(vec![Event::Text("9".into())]);
    rig.key(Key::Enter, Modifiers::NONE);
    assert_eq!(rig.value(), Some(23690.0), "Left put the caret before the last digit");
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(23691.0), "Up still steps");
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(23690.0), "Down still steps");
}

/// An AccessKit Increment or Decrement on the field steps its value by one step.
#[trial]
fn access_increment_and_decrement_step_the_value() {
    let value = std::rc::Rc::new(Cell::new(10.0));
    let host = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut current = Some(host.get());
        NumberField::new("Size", Bind::bound(&mut current)).id_salt("size").show(ui);
        if let Some(current) = current {
            host.set(current);
        }
    });
    fixture.settle();
    let target = fixture.by_label("Size").expect("the number field");
    fixture.access(AccessActionKind::Increment, &target).settle();
    assert_eq!(value.get(), 11.0, "Increment steps up");
    fixture.access(AccessActionKind::Decrement, &target).settle();
    fixture.access(AccessActionKind::Decrement, &target).settle();
    assert_eq!(value.get(), 9.0, "Decrement steps down");
}

/// A host that keeps an f32 fraction and binds it as a percent hands the field 50.99999904632568 for 51%. The arrows
/// treat that as 51, so each one moves a whole step after the value goes back through f32.
#[trial]
fn arrows_step_a_percent_that_round_trips_through_f32() {
    let fraction = std::rc::Rc::new(Cell::new(0.51_f32));
    let host = std::rc::Rc::clone(&fraction);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut percent = Some(f64::from(host.get()) * 100.0);
        NumberField::new("Opacity", Bind::bound(&mut percent)).range(0.0..=100.0).step(1.0).id_salt("opacity").show(ui);
        if let Some(percent) = percent {
            host.set((percent / 100.0) as f32);
        }
    });
    fixture.settle();
    let target = fixture.by_label("Opacity").expect("the percent field");
    fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.52, "up from 51% goes to 52%");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.53, "up again goes to 53%");
    fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.5, "down three times goes to 50%");
    fraction.set(0.49);
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fraction.get(), 0.48, "down from 49%, stored a hair above it, goes to 48%");
}

/// A step of 0.1 widened from an f32 has its multiples at one decimal, so 0.3 is on one and up goes to 0.4.
#[trial]
fn arrows_step_by_a_step_widened_from_an_f32() {
    let value = std::rc::Rc::new(Cell::new(Some(0.3)));
    let held = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Gain", Bind::bound(&mut now)).step(f64::from(0.1_f32)).commit_decimals(1).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Gain").expect("the field");
    fixture.click(&field).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(0.4), "up from 0.3 goes to 0.4");
}

/// 512.02 kept in an f32 and shown as a percent is 51202.001953125, which a field that commits nine decimals could keep
/// as typed, but is the f32 rounding of 51202: down moves a whole step from it.
#[trial]
fn arrows_step_a_percent_whose_f32_rounding_has_few_decimals() {
    let value = std::rc::Rc::new(Cell::new(Some(f64::from(512.02_f32) * 100.0)));
    let held = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Zoom", Bind::bound(&mut now)).step(1.0).max_decimals(9).commit_decimals(9).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Zoom").expect("the field");
    fixture.click(&field).key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(51_201.0), "down from 51202.001953125 goes to 51201");
}

/// A large f64 value a quarter of a step off the grid still goes to the next multiple in the direction of the move.
#[trial]
fn arrows_step_a_large_value_off_the_grid_to_the_next_multiple() {
    let mut rig = Rig::new(10_000_000.25, None);
    rig.focus();
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(10_000_000.0), "down from a quarter past a multiple goes to that multiple");
    let mut rig = Rig::new(9_999_999.75, None);
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(10_000_000.0), "up from a quarter below a multiple goes to that multiple");
}

/// A typed value a millionth below a multiple of the step is off the grid: up goes to that multiple, not past it.
#[trial]
fn arrows_step_a_typed_value_next_to_a_multiple_to_it() {
    let value = std::rc::Rc::new(Cell::new(Some(0.0)));
    let held = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Angle", Bind::bound(&mut now)).step(0.1).max_decimals(11).commit_decimals(11).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Angle").expect("the field");
    for (typed, key, expected) in [
        ("35.299999", Key::ArrowUp, 35.3),
        ("35.300001", Key::ArrowDown, 35.3),
        // Eleven decimals, as many as the field commits.
        ("35.29999999999", Key::ArrowUp, 35.3),
        ("35.3", Key::ArrowUp, 35.4),
    ] {
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), typed.parse().ok(), "the field keeps the typed {typed}");
        fixture.click(&field).key(key, Modifiers::NONE).settle();
        let stepped = value.get().expect("a number");
        assert!((stepped - expected).abs() < 1e-9, "{key:?} from {typed}: {stepped}, expected {expected}");
    }
}

/// A field sized to its content over a range has room for every decimal it shows, also when it commits fewer.
#[trial]
fn a_content_sized_field_has_room_for_the_decimals_it_shows() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::Fixture;
    let width = |fixed: bool, shown: usize, commit: usize| {
        let mut fixture = Fixture::new(move |ui| {
            let field = NumberField::new("Ratio", Bind::given(Some(0.264))).range(0.0..=1.0).sizing(Sizing::Content).commit_decimals(commit);
            let field = if fixed { field.fixed_decimals(shown) } else { field.display_max_decimals(shown) };
            field.show(ui);
        });
        fixture.settle();
        fixture.by_label("Ratio").expect("the field").rect.width()
    };
    for fixed in [false, true] {
        let room = width(fixed, 3, 3);
        assert!(width(fixed, 1, 1) < room, "positive control: more decimals take more room, fixed={fixed}");
        assert!((width(fixed, 3, 1) - room).abs() < 0.5, "a field that commits one decimal has room for the three it shows, fixed={fixed}");
    }
}

/// A field whose steps keep the value's decimals adds or takes away exactly the step from the value as it is, Shift ten
/// steps, and stops silently at an end of the range.
#[trial]
fn arrows_on_a_field_that_keeps_decimals_step_from_the_value_as_it_is() {
    let mut rig = Rig::new(2.5, Some(0.0..=14.0));
    rig.looks.keeps = true;
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(3.5), "up from 2.5 keeps the half");
    rig.key(Key::ArrowDown, Modifiers::NONE);
    rig.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(rig.value(), Some(1.5), "down from 3.5 keeps the half");
    rig.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(rig.value(), Some(11.5), "Shift adds ten steps to the value as it is");
    rig.key(Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(rig.value(), Some(14.0), "a step past the end stops there");
}

/// A drag on a field that is not in edit scrubs it; once a click has put it in edit, a drag is the text's.
#[trial]
fn a_drag_scrubs_a_field_not_in_edit_and_is_the_text_s_in_edit() {
    let mut rig = Rig::new(START, None);
    rig.drag(Vec2::new(30.0, 0.0));
    let scrubbed = rig.value().unwrap_or_default();
    assert!(scrubbed > START, "a drag to the right on the field raised the value");
    rig.focus();
    rig.drag(Vec2::new(30.0, 0.0));
    assert_eq!(rig.value(), Some(scrubbed), "a drag in edit leaves the value");
}

/// Alt steps a tenth where the field's decimals show it, and a whole step on a whole-number field.
#[trial]
fn a_fine_step_moves_only_as_far_as_the_decimals_show() {
    let mut rig = Rig::new(5.0, None);
    rig.focus();
    rig.key(Key::ArrowUp, Modifiers::ALT);
    let fine = rig.value().unwrap_or_default() - 5.0;
    let mut whole = Rig::new(5.0, None);
    whole.looks.whole = true;
    whole.focus();
    whole.key(Key::ArrowUp, Modifiers::ALT);
    let plain = whole.value().unwrap_or_default() - 5.0;
    assert!(fine > 0.0 && fine < 1.0, "Alt moves a share of the step on a field with decimals");
    assert_eq!(plain, 1.0, "a whole-number field takes the plain step");
}

/// A field of `kind` (plain without one) under `host`'s locale, with `text` typed over its value and committed.
fn typed(host: Option<Arc<Host>>, kind: Option<UnitKind>, text: &str) -> Option<f64> {
    typed_with(host, text, |field| match kind {
        Some(kind) => field.unit_kind(kind),
        None => field,
    })
}

/// A field set up by `configure` under `host`'s locale, with `text` typed over its value and committed.
fn typed_with(host: Option<Arc<Host>>, text: &str, configure: impl for<'a> Fn(NumberField<'a>) -> NumberField<'a>) -> Option<f64> {
    typed_with_states(host, text, configure).1
}

/// The bound model after typing but before Enter, and after the commit, through the same real field fixture.
fn typed_with_states(
    host: Option<Arc<Host>>,
    text: &str,
    configure: impl for<'a> Fn(NumberField<'a>) -> NumberField<'a>,
) -> (Option<f64>, Option<f64>) {
    let mut frames = Frames::new();
    if let Some(host) = host {
        frames.host(host);
    }
    let value = RefCell::new(Some(START));
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let field = configure(NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size"));
        at.set(field.show(ui).response.rect.center());
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    let before_enter = *value.borrow();
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (before_enter, value.into_inner())
}

/// A custom grammar can opt into previewing a complete expression. It may read relative input too,
/// but that still needs the starting value and must wait for the end of the edit.
#[trial]
fn live_expressions_respect_the_reader_and_commit_policy() {
    use craft_behavior::{NumberCodec, Reader};
    let codec = NumberCodec::default().parse_with(|text| Reader::new().read(text, Some(START)).ok());
    let draft = "128/2";
    let waiting = (Some(START), Some(64.0));
    assert_eq!(typed_with_states(None, draft, |field| field.codec(codec.clone())), waiting);
    assert_eq!(typed_with_states(None, draft, |field| field.live_expressions()), waiting);
    for (text, expected) in [("42", 42.0), (draft, 64.0), ("2*(3+4)", 14.0)] {
        assert_eq!(
            typed_with_states(None, text, |field| field.codec(codec.clone()).live_expressions()),
            (Some(expected), Some(expected)),
            "{text} previews before Enter"
        );
    }
    for (text, expected) in [("+4", 14.0), ("*2", 20.0), ("/2", 5.0), ("×2", 20.0), ("÷2", 5.0)] {
        assert_eq!(
            typed_with_states(None, text, |field| field.codec(codec.clone()).live_expressions()),
            (Some(START), Some(expected)),
            "{text} waits for Enter"
        );
    }
    assert_eq!(typed_with_states(None, draft, |field| field.codec(codec.clone()).live_expressions().commit_typed(true)), waiting);
    assert_eq!(
        typed_with_states(None, draft, |field| field.codec(codec.clone()).live_expressions().range(0.0..=50.0)),
        (Some(50.0), Some(50.0)),
        "the preview uses the field's bounds"
    );
}

/// A parser of the host's own reads the shown number too, also where the field's reader takes a bare number in another
/// unit.
#[trial]
fn a_custom_parser_reads_the_shown_number_typed_again() {
    use craft_behavior::{NumberCodec, Reader};
    let codec = NumberCodec::new(Reader::new().bare(0.5), 2).parse_with(|text| text.parse::<f64>().ok().map(|number| number * 2.0));
    for (text, expected) in [("10.0", 20.0), ("7", 14.0)] {
        let (_, committed) = typed_with_states(None, text, |field| field.codec(codec.clone()));
        assert_eq!(committed, Some(expected), "{text}");
    }
}

/// A sign printed by the field says nothing about how its custom parser treats a leading plus.
#[trial]
fn live_expressions_keep_relative_sums_pending_on_signed_fields() {
    use craft_behavior::{NumberCodec, Reader};
    let codec = NumberCodec::default().parse_with(|text| match text.strip_suffix("px²") {
        Some(number) => number.parse().ok(),
        None => Reader::new().unit("px", 1.0).read(text, Some(START)).ok(),
    });
    for written in [false, true] {
        let typed = |text: &str, live: bool| {
            typed_with_states(None, text, |field| {
                let field = field.codec(codec.clone());
                let field = if written { field.explicit_plus() } else { field.leading_plus_absolute(true) };
                if live { field.live_expressions() } else { field }
            })
        };
        for text in ["+4", "+4px", "+4px²"] {
            assert_eq!(typed(text, true), typed(text, false), "{text} keeps its existing preview");
        }
        for (text, expected) in [("+(2+3)", 15.0), ("  +2*3", 16.0), ("+2×3", 16.0), ("+8÷2", 14.0), ("+2x3", 16.0)] {
            assert_eq!(typed(text, true), (Some(START), Some(expected)), "{text} waits for Enter");
        }
        assert_eq!(typed("128/2", true), (Some(64.0), Some(64.0)));
    }
}

#[trial]
fn live_expressions_keep_the_draft_and_end_the_edit_once() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for key in [Key::Enter, Key::Escape] {
        let value = Rc::new(Cell::new(Some(START)));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown, seen) = (value.clone(), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = shown.get();
            let codec = NumberCodec::default().parse_with(|text| {
                if !text.contains('/') {
                    return text.parse().ok();
                }
                let (a, b) = text.split_once('/')?;
                Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?)
            });
            let out = NumberField::new("Scale", Bind::bound(&mut now)).codec(codec).live_expressions().show(ui);
            seen.borrow_mut().extend(out.edit.events.iter().map(step_name));
            shown.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Scale").expect("the scale field");
        fixture.click(&field).settle();
        let focus = fixture.focused().expect("the field took focus");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("128/").settle();
        assert_eq!(value.get(), Some(START), "the quotient has no divisor yet");
        fixture.type_text("0").settle();
        assert_eq!(value.get(), Some(START), "nonfinite input must not reach the binding");
        fixture.key(Key::Backspace, Modifiers::NONE).type_text("2").settle();
        assert_eq!(value.get(), Some(64.0), "the preview follows the corrected expression");
        assert_eq!(fixture.focused(), Some(focus));
        assert!(fixture.texts().iter().any(|text| text.text == "128/2"));
        fixture.key(key, Modifiers::NONE).settle();
        let (expected, end) = if key == Key::Enter { (64.0, "commit") } else { (START, "cancel") };
        assert_eq!(value.get(), Some(expected));
        let ends: Vec<_> = events.borrow().iter().copied().filter(|e| matches!(*e, "commit" | "cancel")).collect();
        assert_eq!(ends, [end]);
    }
}

#[trial]
fn an_absolute_plus_field_keeps_expressions_and_relative_products() {
    assert_eq!(typed_with_states(None, "+4", |field| field), (Some(START), Some(14.0)), "relative addition waits for Enter");
    assert_eq!(
        typed_with_states(None, "+4", |field| field.leading_plus_absolute(true)),
        (Some(4.0), Some(4.0)),
        "absolute plus applies before Enter"
    );
    assert_eq!(typed_with(None, "+4", |field| field), Some(14.0), "ordinary fields retain relative addition");
    for (text, expected) in [("+4", 4.0), ("10+5", 15.0), ("2*3", 6.0), ("70-3", 67.0), ("100/4", 25.0), ("*2", 20.0), ("/2", 5.0)] {
        assert_eq!(typed_with(None, text, |field| field.leading_plus_absolute(true)), Some(expected), "{text}");
    }
}

/// Under a decimal-comma locale the comma is the decimal separator.
#[trial]
fn a_localised_decimal_types_in() {
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("de"));
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build());
    assert_eq!(typed(Some(host), None, "12,5"), Some(12.5));
}

/// A field that truncates typed values cuts them toward zero to its committed decimals, and keeps a value already at
/// that precision.
#[trial]
fn a_truncating_field_cuts_a_typed_value_toward_zero_and_keeps_one_at_the_precision() {
    for (text, decimals, want) in [
        ("2.5", 0, 2.0),
        ("-2.5", 0, -2.0),
        ("1.159", 2, 1.15),
        ("1.15", 2, 1.15),
        ("-1.15", 2, -1.15),
        ("0.29", 2, 0.29),
        ("1.2345678919", 9, 1.234567891),
    ] {
        let committed = typed_with(Some(region_host("en")), text, |field| field.truncate_typed().commit_decimals(decimals));
        assert_eq!(committed, Some(want), "{text} at {decimals} decimals");
    }
}

/// A commit precision whose decimal scale overflows keeps the typed value, and 23 decimals still round.
#[trial]
fn a_typed_value_keeps_its_value_when_commit_precision_overflows() {
    for decimals in [308, 309] {
        let committed = typed_with(Some(region_host("en")), "2", |field| field.range(0.0..=10.0).commit_decimals(decimals));
        assert_eq!(committed, Some(2.0), "2 at {decimals} decimals");
    }

    let committed = typed_with(Some(region_host("en")), "0.000000000000000000000016", |field| field.range(0.0..=10.0).commit_decimals(23))
        .expect("committed value");
    assert!((committed - 2e-23).abs() < 1e-38, "1.6e-23 at 23 decimals: {committed}");
}

/// A whole-only field over 1 to 100 under `host`'s locale, with `text` typed over 50 and committed with Tab: the value
/// kept and the range alert the commit reported.
fn whole_typed(host: Option<Arc<Host>>, text: &str) -> (Option<f64>, Option<craft_ui::text::RangeAlert>) {
    whole_entered(host, text, false, true, false)
}

/// [`whole_typed`] with the text arriving as keystrokes (`paste` false) or as a paste, into a whole-only field or a
/// plain one over the same range, one that refuses a typed decimal separator or not.
fn whole_entered(host: Option<Arc<Host>>, text: &str, paste: bool, whole: bool, refuse: bool) -> (Option<f64>, Option<craft_ui::text::RangeAlert>) {
    let mut frames = Frames::new();
    if let Some(host) = host {
        frames.host(host);
    }
    let value = RefCell::new(Some(50.0));
    let alert = RefCell::new(None);
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let out = NumberField::new("Opacity", Bind::bound(&mut *guard))
            .id_salt("opacity")
            .range(1.0..=100.0)
            .whole_only(whole)
            .refuse_typed_decimal(refuse)
            .show(ui);
        at.set(out.response.rect.center());
        if out.out_of_range.is_some() {
            *alert.borrow_mut() = out.out_of_range.clone();
        }
        // Where Tab takes the focus, so the field commits.
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![if paste { Event::Paste(text.into()) } else { Event::Text(text.into()) }], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (value.into_inner(), alert.into_inner())
}

/// The output says a step ran in the pass of an arrow key, and not for typed text, its commit or an idle pass.
#[trial]
fn the_output_tells_a_step_from_typed_text() {
    let mut frames = Frames::new();
    let value = RefCell::new(Some(50.0));
    let steps = Cell::new(0);
    let at = Cell::new(Pos2::ZERO);
    let id = Cell::new(egui::Id::NULL);
    let mut show = |ui: &mut Ui| {
        let out = NumberField::new("Opacity", Bind::bound(&mut *value.borrow_mut())).show(ui);
        at.set(out.response.rect.center());
        id.set(out.response.id);
        steps.set(steps.get() + usize::from(out.stepped));
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text("60".into())], &mut show);
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    assert_eq!((*value.borrow(), steps.get()), (Some(60.0), 0), "typing and Enter are no step");
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    assert_eq!(*value.borrow(), Some(61.0));
    assert!(steps.get() > 0, "the arrow key is a step");
    steps.set(0);
    let set = craft_ui::testing::focus::set_value(id.get(), 30.0);
    frames.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE), set], &mut show);
    frames.idle(3, &mut show);
    assert_eq!((*value.borrow(), steps.get()), (Some(30.0), 0), "a value set whole after a step in the same pass is no step");
}

/// A host whose number format is the region `tag`'s, whatever the machine's region is.
fn region_host(tag: &str) -> Arc<Host> {
    // English is the source language, not a catalog: one catalog loaded, the format set apart.
    let (i18n, problems) = craft_i18n::I18n::from_owned(
        [(
            "de".to_owned(),
            String::new(),
            "@id	trial.save	Speichern
"
            .to_owned(),
        )],
        &["de"],
    );
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag(tag));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// A field that takes whole numbers only rounds a typed fraction to the nearest whole number, half up, and reports it
/// as it reports a value past the range, written with the locale's decimal symbol; a zero fraction or a trailing
/// separator is a whole number and reports nothing. A fraction past the range is held to its end.
#[trial]
fn a_whole_only_field_rounds_a_typed_fraction_and_reports_it() {
    let comma = region_host("de");
    for (text, kept) in [
        ("12,3", 12.0),
        ("12,4", 12.0),
        ("12,5", 13.0),
        ("12,7", 13.0),
        ("1,5", 2.0),
        ("99,5", 100.0),
        ("50,01", 50.0),
        ("0,4", 1.0),
        ("150,5", 100.0),
    ] {
        let (value, alert) = whole_typed(Some(Arc::clone(&comma)), text);
        assert_eq!(value, Some(kept), "{text}");
        let alert = alert.unwrap_or_else(|| panic!("{text} is reported"));
        assert!(alert.whole && alert.kept == kept && alert.typed != kept, "{text}: {alert:?}");
    }
    for (text, kept) in [("50,0", 50.0), ("50,00", 50.0), ("12,", 12.0)] {
        assert_eq!(whole_typed(Some(Arc::clone(&comma)), text), (Some(kept), None), "{text} is a whole number");
    }
    for (text, kept) in [("12.3", 12.0), ("12.7", 13.0)] {
        let (value, alert) = whole_typed(Some(region_host("en")), text);
        assert_eq!(value, Some(kept), "{text} under a decimal point");
        assert!(alert.is_some(), "{text} is reported");
    }
    assert_eq!(whole_typed(Some(region_host("en")), "42"), (Some(42.0), None), "a whole number in range reports nothing");
}

/// A whole-only field with a fractional range end commits the last whole number inside that end, also where the field
/// keeps exact ends for its steps. A range with no whole number in it holds the entry to its own ends.
#[trial]
fn a_whole_only_field_commits_a_whole_number_at_a_fractional_range_end() {
    use craft_ui::testing::Fixture;

    let committed = |range: RangeInclusive<f64>, text: &str, exact: bool| {
        let value = std::rc::Rc::new(Cell::new(Some(*range.start())));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Amount", Bind::bound(&mut now)).range(range.clone()).whole_only(true);
            let field = if exact { field.stored_offsets(Some(0)) } else { field };
            field.show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Amount").expect("the field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
        value.get().expect("the committed value")
    };
    for exact in [false, true] {
        assert_eq!(committed(0.0..=100.6, "101", exact), 100.0, "past the high end, exact={exact}");
        assert_eq!(committed(0.0..=100.6, "100.55", exact), 100.0, "rounded past the high end, exact={exact}");
        assert_eq!(committed(-20.4..=0.0, "-21", exact), -20.0, "past the low end, exact={exact}");
        let zero = committed(-0.4..=5.0, "-3", exact);
        assert!(zero == 0.0 && zero.is_sign_positive(), "a low end above -1 commits 0, exact={exact}: {zero:?}");
        assert_eq!(committed(0.2..=0.8, "3", exact), 0.8, "no whole number to hold, exact={exact}");
        // A low end just above a whole number leaves that number out.
        assert_eq!(committed(1.0f64.next_up()..=1.8, "3", exact), 1.8, "no whole number above one, exact={exact}");
        assert_eq!(committed(f64::EPSILON..=0.8, "3", exact), 0.8, "no whole number above zero, exact={exact}");
        assert_eq!(committed(f64::EPSILON..=5.6, "-3", exact), 1.0, "past a low end just above zero, exact={exact}");
    }
}

/// A field that refuses a typed decimal separator ignores ".", "," and the Arabic "\u{66b}": "5.5" typed is 55, with
/// nothing to report. A pasted "33,6" still reads whole and rounds to 34 with the alert, and a field that does not
/// refuse it keeps the separator it is typed. The refusal is the option's, not `whole_only`'s: a fractional field that
/// opts in drops the typed separator too.
#[trial]
fn a_field_that_refuses_a_typed_decimal_ignores_it() {
    for (tag, text, kept) in
        [("en", "5.5", 55.0), ("de", "5,5", 55.0), ("de", "5.5", 55.0), ("en", "5,5", 55.0), ("en", "7.", 7.0), ("ar-EG", "5\u{66b}5", 55.0)]
    {
        assert_eq!(whole_entered(Some(region_host(tag)), text, false, true, true), (Some(kept), None), "{text} typed under {tag}");
    }
    let (value, alert) = whole_entered(Some(region_host("de")), "33,6", true, true, true);
    assert_eq!(value, Some(34.0), "a pasted fraction rounds");
    assert!(alert.is_some_and(|alert| alert.whole && alert.kept == 34.0), "and is reported");
    assert_eq!(whole_entered(Some(region_host("en")), "5.5", false, false, false).0, Some(5.5), "a fractional field takes the point");
    // The refusal is the option's, not whole_only's: a fractional field that opts in drops the typed point too.
    for (tag, text) in [("en", "5.5"), ("de", "5,5")] {
        assert_eq!(
            whole_entered(Some(region_host(tag)), text, false, false, true),
            (Some(55.0), None),
            "{text} typed into a fractional field under {tag}"
        );
    }
}

/// Whole-only alone does not refuse the typed separator: "5.5" typed reaches the commit, rounds to 6 and is reported,
/// and a pasted "12,5" rounds to 13 with the alert too.
#[trial]
fn a_plain_whole_only_field_still_takes_a_typed_decimal() {
    let (value, alert) = whole_entered(Some(region_host("en")), "5.5", false, true, false);
    assert_eq!(value, Some(6.0));
    assert!(alert.is_some_and(|alert| alert.whole && alert.typed == 5.5 && alert.kept == 6.0));
    // A pasted fraction rounds in a whole-only field that does not refuse the separator either.
    let (value, alert) = whole_entered(Some(region_host("de")), "12,5", true, true, false);
    assert_eq!(value, Some(13.0), "a pasted fraction rounds");
    assert!(alert.is_some_and(|alert| alert.whole && alert.typed == 12.5 && alert.kept == 13.0), "and is reported");
}

/// A field over 1 to 100 set up by `field`, with `text` typed over 50 and committed with Tab: the value kept and the
/// range alert the commit reported.
fn typed_alert(
    text: &str,
    field: impl for<'a> Fn(NumberField<'a, Option<f64>>) -> NumberField<'a, Option<f64>>,
) -> (Option<f64>, Option<craft_ui::text::RangeAlert>) {
    let mut frames = Frames::new();
    frames.host(region_host("en"));
    let value = RefCell::new(Some(50.0));
    let alert = RefCell::new(None);
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let out = field(NumberField::new("Opacity", Bind::bound(&mut *guard)).id_salt("opacity").range(1.0..=100.0)).show(ui);
        at.set(out.response.rect.center());
        if out.out_of_range.is_some() {
            *alert.borrow_mut() = out.out_of_range.clone();
        }
        // Where Tab takes the focus, so the field commits.
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Tab, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (value.into_inner(), alert.into_inner())
}

/// The range alert asks for a whole number only when the field keeps whole numbers: a field that keeps hundredths
/// and shows none (`display_max_decimals(0)`) takes 12.25 as typed and reports 150.25 as past the range, not as a
/// fraction, and so does a field that keeps none of its own (`max_decimals(0)`) but shows two.
#[trial]
fn the_range_alert_asks_for_a_whole_number_only_where_the_field_keeps_whole_numbers() {
    fn shows_none(field: NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> {
        field.step(0.01).display_max_decimals(0)
    }
    fn shows_two(field: NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> {
        field.max_decimals(0).display_max_decimals(2)
    }
    type Setup = for<'a> fn(NumberField<'a, Option<f64>>) -> NumberField<'a, Option<f64>>;
    for (name, field) in [("shows none", shows_none as Setup), ("shows two", shows_two as Setup)] {
        assert_eq!(typed_alert("12.25", field), (Some(12.25), None), "a field that {name} keeps a typed fraction");
        let (value, alert) = typed_alert("150.25", field);
        assert_eq!(value, Some(100.0), "a field that {name} holds a typed value to its range");
        assert!(alert.is_some_and(|alert| !alert.whole && alert.kept == 100.0), "a field that {name} asks for no whole number");
    }
    let (_, alert) = typed_alert("150.25", |field| field.max_decimals(0));
    assert!(alert.is_some_and(|alert| alert.whole), "a field that keeps and shows no decimals still asks for a whole number");
}

/// A field over 0 to 100 with a popup slider.
fn with_slider(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
    NumberField::new("Opacity", data.bind("value", Some(50.0))).range(0.0..=100.0).popup_slider(0.0..=100.0).show(ui).into()
}

/// Pressing the popup slider's chevron and dragging moves the value at once, and the release closes the slider.
#[trial]
fn a_drag_from_the_slider_chevron_moves_the_value_and_its_release_closes_the_slider() {
    use craft_ui::contract::Role;
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider", with_slider));
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(30.0, 0.0));
    fixture.settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the press opened the slider");
    assert!(fixture.data().value("value", Some(50.0)).is_some_and(|value| value > 50.0), "the drag moved the value at once");
    fixture.release_at(chevron + Vec2::new(30.0, 0.0));
    fixture.settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "the release closed the slider");
}

/// Enter commits the chevron-owned scrub while its pointer is still down; later movement and release cannot edit it again.
#[trial]
fn enter_closing_a_popup_slider_commits_its_held_chevron_scrub_once() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let value = Rc::new(Cell::new(Some(50.0)));
    let proposed = Rc::new(Cell::new(None::<f64>));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, latest, seen) = (value.clone(), proposed.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let out = NumberField::new("Opacity", Bind::bound(&mut now).policy(craft_behavior::EditPolicy::OnCommit))
            .range(0.0..=100.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_close_on_enter(true)
            .show(ui);
        shown.set(now);
        for event in &out.edit.events {
            if let craft_behavior::EditEvent::Update { value: Some(value), .. } = event {
                latest.set(Some(*value));
            }
        }
        seen.borrow_mut().extend(out.edit.events.iter().map(step_name));
    });
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the slider chevron");
    let by = Vec2::new(30.0, 0.0);
    fixture.drag_hold_at(chevron.center(), by).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the held chevron drag opened the slider");
    let held = proposed.get().expect("the held scrub proposed a preview value");
    assert!(held > 50.0, "the held chevron scrub previewed a larger value: {held}");
    assert_eq!(value.get(), Some(50.0), "OnCommit kept the consumer's value unchanged during the held scrub");

    events.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "Enter closed the popup slider");
    assert!(fixture.focused().is_some(), "the field's text receives focus after Enter");
    assert_eq!(value.get(), Some(held), "OnCommit wrote the current preview on Enter");
    assert_eq!(events.borrow().iter().filter(|event| **event == "commit").count(), 1, "the active scrub committed once");
    assert_eq!(events.borrow().last().copied(), Some("commit"), "the commit is the gesture's terminal event");

    events.borrow_mut().clear();
    let after = chevron.center() + by + Vec2::new(40.0, 16.0);
    fixture.frame(vec![Event::PointerMoved(after)]).settle();
    fixture.release_at(after);
    assert!(events.borrow().is_empty(), "later pointer movement and release did not edit a committed scrub");
    assert_eq!(value.get(), Some(held), "later pointer movement and release kept the committed value");
}

/// Where a drag of the popup slider's arrow far to the right leaves a field at `start` in `range` whose popup slider has
/// `track`, with whether the passes of the drag and then those of an arrow key report `NumberOutput::arrow_dragged`.
fn arrow_drag(start: f64, range: std::ops::RangeInclusive<f64>, track: std::ops::RangeInclusive<f64>) -> (f64, bool, bool) {
    arrow_drag_of(start, range, track, |field| field)
}

/// [`arrow_drag`] of a field that `set_up` changes.
fn arrow_drag_of(
    start: f64,
    range: std::ops::RangeInclusive<f64>,
    track: std::ops::RangeInclusive<f64>,
    set_up: fn(NumberField<'_>) -> NumberField<'_>,
) -> (f64, bool, bool) {
    use std::rc::Rc;
    let (value, dragged) = (Rc::new(RefCell::new(start)), Rc::new(Cell::new(false)));
    let (shown, seen) = (Rc::clone(&value), Rc::clone(&dragged));
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = Some(*shown.borrow());
        let field = NumberField::new("Offset", Bind::bound(&mut held)).range(range.clone()).step(1.0).fixed_decimals(0);
        let out = set_up(field.popup_slider(track.clone())).show(ui);
        *shown.borrow_mut() = held.expect("a value");
        seen.set(seen.get() || out.arrow_dragged);
    });
    fixture.settle();
    let arrow = fixture.by_role(craft_ui::contract::Role::BUTTON).first().expect("the popup arrow").center();
    fixture.drag_hold_at(arrow, egui::vec2(400.0, 0.0));
    let (at, by_drag) = (*value.borrow(), dragged.get());
    fixture.release_at(arrow + egui::vec2(400.0, 0.0)).settle();
    assert_eq!(*value.borrow(), at, "the release keeps the value of the drag");
    dragged.set(false);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    (at, by_drag, dragged.get())
}

/// A drag of the popup slider's arrow ends on the track where rounding would leave it, and reports itself apart from a
/// step of the keys. The field's own range comes first: a track outside it takes the value nowhere past the range.
#[trial]
fn a_drag_of_the_slider_arrow_stays_on_the_track_within_the_range() {
    assert_eq!(arrow_drag(1.0, -10.0..=10.0, 0.6..=1.9), (1.9, true, false), "1.9 would round to 2");
    assert_eq!(arrow_drag(5.0, 0.0..=10.0, 20.0..=30.0), (10.0, true, false), "the range ends before the track");

    // Points shown in inches. The least value and the track's end are the same number of inches, not of points.
    let inches: fn(NumberField<'_>) -> NumberField<'_> =
        |field| field.lengths(craft_ui::runtime::env::LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0)).stored_offsets(None);
    let low = 10.0_f64.next_up();
    assert_eq!(low * (1.0 / 72.0), 10.0 * (1.0 / 72.0), "CONTROL: the unit does not tell the two apart");
    assert_eq!(arrow_drag_of(15.0, low..=20.0, 0.0..=10.0, inches), (low, true, false), "the track ends before the range");
}

/// How the popup slider is closed after a click near its track's end raised the value.
#[derive(Clone, Copy, Debug)]
enum SliderClose {
    Escape,
    Enter,
    Outside,
}

/// A field over 0 to 100 whose popup slider is one edit (`PopupSliderEscape::Restore`).
fn with_restoring_slider(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
    NumberField::new("Opacity", data.bind("value", Some(50.0)))
        .range(0.0..=100.0)
        .popup_slider(0.0..=100.0)
        .popup_slider_escape(PopupSliderEscape::Restore)
        .show(ui)
        .into()
}

/// With `PopupSliderEscape::Restore`, a click on the chevron opens the slider and a click on its track sets the
/// value and leaves it open; Escape then closes it and puts back the value from before it opened, Enter and a press
/// outside close it and keep the value.
#[trial]
fn a_restoring_popup_slider_keeps_its_value_on_enter_or_outside_and_escape_puts_back_the_value_before_it_opened() {
    use craft_ui::contract::Role;
    for close in [SliderClose::Escape, SliderClose::Enter, SliderClose::Outside] {
        let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_restoring", with_restoring_slider));
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
        fixture.click_at(egui::pos2(track.left() + track.width() * 0.9, track.center().y)).settle();
        let set = fixture.data().value("value", Some(50.0)).expect("a value");
        assert!(set > 50.0, "{close:?}: the track click raised the value: {set}");
        assert!(!fixture.by_role(Role::SLIDER).is_empty(), "{close:?}: the slider stays open after a track click");
        match close {
            SliderClose::Escape => fixture.key(egui::Key::Escape, egui::Modifiers::NONE),
            SliderClose::Enter => fixture.key(egui::Key::Enter, egui::Modifiers::NONE),
            SliderClose::Outside => fixture.click_at(egui::pos2(track.left() - 200.0, track.bottom() + 200.0)),
        };
        fixture.settle();
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "{close:?} closes the slider");
        let after = *fixture.data().value("value", Some(50.0));
        match close {
            SliderClose::Escape => assert_eq!(after, Some(50.0), "Escape puts back the value from before the slider opened"),
            SliderClose::Enter | SliderClose::Outside => assert_eq!(after, Some(set), "{close:?} keeps the slider's value"),
        }
    }
}

/// A restoring popup slider's value is rounded to the commit decimals, so a key goes past a stop that they round back to
/// the value: Left from 0.2 by 0.06 passes 0.18 and gives 0.12, which one decimal keeps as 0.1. A stop right where the
/// rounding changes counts: ten steps of 0.03 from 0.2 begin at 0.25 and end at 0.52. From the start of a range at 0.22,
/// 0.23 rounds to 0.2, which the range holds to 0.22, so Right goes on to a stop that gives 0.3. From a start at 0.23, ten
/// steps begin at 0.25 and end at 0.34. A host that keeps one decimal of a value committed with two rounds twice: 0.345
/// gives 0.35 and then 0.4, so ten steps from 0.3 begin there and end at 0.435, which gives 0.44 and then 0.4.
#[trial]
fn a_key_on_a_restoring_popup_slider_goes_past_a_stop_the_commit_decimals_round_back() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    for (start, low, step, twice, key, modifiers, expected) in [
        (0.2, 0.0, 0.06, false, Key::ArrowLeft, Modifiers::NONE, 0.1),
        (0.2, 0.04, 0.03, false, Key::ArrowRight, Modifiers::SHIFT, 0.5),
        (0.22, 0.22, 0.01, false, Key::ArrowRight, Modifiers::NONE, 0.3),
        (0.23, 0.23, 0.01, false, Key::ArrowRight, Modifiers::SHIFT, 0.3),
        (0.3, 0.005, 0.01, true, Key::ArrowRight, Modifiers::SHIFT, 0.4),
    ] {
        let value = std::rc::Rc::new(std::cell::Cell::new(Some(start)));
        let held = std::rc::Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Offset", craft_ui::contract::Bind::bound(&mut now))
                .range(low..=1.0)
                .step(step)
                .commit_decimals(if twice { 2 } else { 1 })
                .popup_slider(low..=1.0)
                .popup_slider_escape(PopupSliderEscape::Restore);
            let field = if twice { field.stored_offsets(Some(1)) } else { field };
            field.show(ui);
            held.set(if twice { now.map(|now| (now * 10.0).round() / 10.0) } else { now });
        });
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let slider = *fixture.by_role(Role::SLIDER).first().expect("the click opened the slider");
        fixture.access(AccessActionKind::Focus, &slider).settle();
        fixture.key(key, modifiers).settle();
        assert_eq!(value.get(), Some(expected), "{key:?} with {modifiers:?} from {start} by {step}");
    }
}

/// The commit decimals count the unit the field shows: Right from 0 pt by 0.3 in passes the stop that whole inches round
/// back to 0 and gives one inch, 72 pt. A popup slider with a wider range than its field goes past a stop that the field
/// holds back to its own start: Right from 0.22 passes 0.23 and gives 0.3.
#[trial]
fn a_key_on_a_restoring_popup_slider_goes_by_what_the_field_keeps() {
    use craft_ui::contract::{Bind, Role};
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::focus::AccessActionKind;
    for (length, start, expected) in [(true, 0.0, 72.0), (false, 0.22, 0.3)] {
        let value = std::rc::Rc::new(Cell::new(Some(start)));
        let held = std::rc::Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Offset", Bind::bound(&mut now)).popup_slider_escape(PopupSliderEscape::Restore);
            let field = if length {
                let field = field.lengths(LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0)).step(0.3).commit_decimals(0);
                field.range(0.0..=144.0).popup_slider(0.0..=144.0)
            } else {
                field.step(0.01).commit_decimals(1).range(0.22..=1.0).popup_slider(0.0..=1.0)
            };
            field.show(ui);
            held.set(now);
        });
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let slider = *fixture.by_role(Role::SLIDER).first().expect("the click opened the slider");
        fixture.access(AccessActionKind::Focus, &slider).settle();
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        let stepped = value.get().expect("a number");
        assert!((stepped - expected).abs() < 1e-9, "Right from {start}: {stepped}, expected {expected}");
    }
}

/// With `PopupSliderEscape::Restore`, Escape pressed while a drag on the slider's track is still held cancels the
/// whole edit too: the slider takes the key for its drag, and the field still puts back the value from before the
/// slider opened and closes it.
#[trial]
fn escape_during_a_held_track_drag_puts_back_the_value_before_the_restoring_slider_opened() {
    use craft_ui::contract::Role;
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_restoring", with_restoring_slider));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.left() + track.width() * 0.6, track.center().y);
    let by = Vec2::new(track.width() * 0.3, 0.0);
    fixture.drag_hold_at(from, by);
    fixture.settle();
    let held = fixture.data().value("value", Some(50.0)).expect("a value");
    assert!(held > 50.0, "the held drag raised the value: {held}");
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    fixture.settle();
    fixture.release_at(from + by);
    fixture.settle();
    assert_eq!(*fixture.data().value("value", Some(50.0)), Some(50.0), "Escape puts back the value from before the slider opened");
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "Escape closes the slider");
}

/// With `PopupSliderEscape::Restore`, a drag the slider cancels for another reason than Escape (the window lost focus)
/// puts back the value from before the slider opened too, and the release does not bring it back.
#[trial]
fn a_restoring_popup_slider_puts_back_the_value_when_the_slider_cancels_its_drag_for_another_reason() {
    use craft_ui::contract::Role;
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_restoring", with_restoring_slider));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.left() + track.width() * 0.6, track.center().y);
    let by = Vec2::new(track.width() * 0.3, 0.0);
    fixture.drag_hold_at(from, by);
    fixture.settle();
    let held = fixture.data().value("value", Some(50.0)).expect("a value");
    assert!(held > 50.0, "the held drag raised the value: {held}");
    fixture.frame(vec![Event::WindowFocused(false)]).settle();
    assert_eq!(*fixture.data().value("value", Some(50.0)), Some(50.0), "the cancelled drag puts back the value from before the slider opened");
    fixture.release_at(from + by);
    fixture.settle();
    assert_eq!(*fixture.data().value("value", Some(50.0)), Some(50.0), "the release keeps the value put back");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(*fixture.data().value("value", Some(50.0)), Some(50.0), "Enter has no cancelled value to commit");
}

/// With `PopupSliderEscape::Restore`, a close queued from outside (a command, a modal) ends the slider's edit with a
/// commit of its last value, as Enter does.
#[trial]
fn a_restoring_popup_slider_closed_by_a_queued_request_commits_its_value() {
    use craft_ui::contract::Role;
    let value = std::rc::Rc::new(Cell::new(Some(50.0)));
    let events = std::rc::Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (value.clone(), events.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut now = shown.get();
        let out = NumberField::new("Opacity", Bind::bound(&mut now))
            .range(0.0..=100.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui);
        shown.set(now);
        seen.borrow_mut().extend(out.edit.events.iter().map(step_name));
    });
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    fixture.click_at(egui::pos2(track.left() + track.width() * 0.9, track.center().y)).settle();
    let set = value.get().unwrap_or_default();
    assert!(set > 50.0, "the track click raised the value: {set}");
    events.borrow_mut().clear();
    craft_ui::runtime::overlay::close_popups(fixture.ctx());
    fixture.settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "the queued close closes the slider");
    assert_eq!(value.get(), Some(set), "the value stays");
    assert_eq!(events.borrow().last().copied(), Some("commit"), "the edit ends with a commit: {:?}", events.borrow());
}

#[trial]
fn a_whole_restoring_popup_slider_commits_when_its_bounds_disappear() {
    use craft_ui::contract::Role;

    let value = std::rc::Rc::new(Cell::new(Some(2.0)));
    let empty = std::rc::Rc::new(Cell::new(false));
    let events = std::rc::Rc::new(RefCell::new(Vec::new()));
    let (shown, lost_bounds, seen) = (value.clone(), empty.clone(), events.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut now = shown.get();
        let range = if lost_bounds.get() { 0.2..=0.8 } else { 0.0..=10.0 };
        let out = NumberField::new("Opacity", Bind::bound(&mut now))
            .range(0.0..=10.0)
            .popup_slider(range)
            .whole_only(true)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui);
        shown.set(now);
        seen.borrow_mut().extend(out.edit.events.iter().map(step_name));
    });
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    fixture.click_at(egui::pos2(track.left() + track.width() * 0.6, track.center().y)).settle();
    let proposed = value.get();
    assert!(proposed.is_some_and(|value| value > 2.0));
    events.borrow_mut().clear();
    empty.set(true);
    craft_ui::runtime::overlay::close_popups(fixture.ctx());
    fixture.settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty());
    assert_eq!(value.get(), proposed);
    assert_eq!(events.borrow().as_slice(), ["commit"], "the outstanding slider proposal commits once");
}

/// A restoring popup slider rounds to the field's commit decimals, so a percent field of whole numbers stores the whole
/// number it shows.
#[trial]
fn a_restoring_popup_slider_rounds_to_the_commit_decimals() {
    use craft_ui::contract::Role;
    fn whole_percent(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Opacity", data.bind("value", Some(50.0)))
            .range(1.0..=100.0)
            .commit_decimals(0)
            .popup_slider(1.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_whole", whole_percent));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    fixture.click_at(egui::pos2(track.left() + track.width() * 0.9, track.center().y)).settle();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    let stored: f64 = fixture.data().value("value", Some(50.0)).expect("a value");
    assert!(stored > 50.0 && stored.fract() == 0.0, "the track click stores a whole number: {stored}");
}

/// A drag along a restoring popup slider of whole numbers runs to where it is released: each step lands on a whole
/// number the field stores, and the field's rounding does not end the drag after its first step.
#[trial]
fn a_drag_along_a_restoring_whole_number_popup_slider_follows_the_pointer() {
    use craft_ui::contract::Role;
    fn whole_percent(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Opacity", data.bind("value", Some(10.0)))
            .range(1.0..=100.0)
            .commit_decimals(0)
            .popup_slider(1.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_whole_drag", whole_percent));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.left() + track.width() * 0.23, track.center().y);
    fixture.drag_hold_at(from, Vec2::new(track.width() * 0.5, 0.0));
    fixture.settle();
    let held: f64 = fixture.data().value("value", Some(10.0)).expect("a value");
    assert!(held > 60.0 && held.fract() == 0.0, "the drag carried the value past the track's middle, in whole numbers: {held}");
    fixture.release_at(from + Vec2::new(track.width() * 0.5, 0.0));
    fixture.settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the slider stays open after the drag");
}

/// A restoring popup slider with a step whose stops lie on the commit decimals keeps snapping a drag to the step.
#[trial]
fn a_drag_along_a_restoring_popup_slider_with_a_step_lands_on_the_step() {
    use craft_ui::contract::Role;
    fn tens(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Opacity", data.bind("value", Some(10.0)))
            .range(0.0..=100.0)
            .commit_decimals(0)
            .step(10.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_step_drag", tens));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.left() + track.width() * 0.23, track.center().y);
    fixture.drag_hold_at(from, Vec2::new(track.width() * 0.5, 0.0));
    fixture.settle();
    let held: f64 = fixture.data().value("value", Some(10.0)).expect("a value");
    assert!(held > 50.0 && (held / 10.0).fract() == 0.0, "the drag moved the value along the step's stops: {held}");
}

/// A restoring popup slider of whole numbers whose step has stops between whole numbers (2.5) keeps landing on whole
/// numbers under a drag: a stop the field would round away would read as the host changing the value and end the drag
/// after its first step.
#[trial]
fn a_drag_along_a_restoring_popup_slider_with_a_fractional_step_follows_the_pointer() {
    use craft_ui::contract::Role;
    fn stepped(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Spacing", data.bind("value", Some(10.0)))
            .range(0.0..=100.0)
            .step(2.5)
            .commit_decimals(0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_fraction_step_drag", stepped));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.left() + track.width() * 0.23, track.center().y);
    fixture.drag_hold_at(from, Vec2::new(track.width() * 0.5, 0.0));
    fixture.settle();
    let held: f64 = fixture.data().value("value", Some(10.0)).expect("a value");
    assert!(held > 60.0 && held.fract() == 0.0, "the drag carried the value past the track's middle, in whole numbers: {held}");
}

/// A restoring popup slider whose step has a stop off the commit decimals keeps the pointer on those decimals: with a
/// step of zero (no stops) or an end off the whole numbers, a drag that sweeps towards the end and back still runs, in
/// whole numbers, and ends where the pointer is.
#[trial]
fn a_restoring_popup_slider_with_a_step_off_the_commit_decimals_follows_the_pointer() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer;
    fn field(ui: &mut Ui, data: &mut craft_ui::testing::StoryData, step: f64, end: f64) -> craft_ui::testing::StoryOutput {
        NumberField::new("Opacity", data.bind("value", Some(10.0)))
            .range(0.0..=100.0)
            .commit_decimals(0)
            .step(step)
            .popup_slider(0.0..=end)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    type Show = fn(&mut Ui, &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput;
    let cases: [(f64, f64, Show); 2] = [(0.0, 100.0, |ui, data| field(ui, data, 0.0, 100.0)), (10.0, 99.5, |ui, data| field(ui, data, 10.0, 99.5))];
    for (step, end, show) in cases {
        let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_off_grid_step", show));
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
        let at = |fraction: f32| egui::pos2(track.left() + track.width() * fraction, track.center().y);
        fixture.drag_hold_at(at(0.23), at(0.85) - at(0.23));
        // Through the last stops before the end, where a step's stop can lie off the whole numbers, and back.
        for hundredth in 86..=93 {
            fixture.frame(vec![pointer::moved(at(hundredth as f32 / 100.0))]);
        }
        fixture.frame(vec![pointer::moved(at(0.5))]);
        fixture.settle();
        let held: f64 = fixture.data().value("value", Some(10.0)).expect("a value");
        assert!(
            (30.0..70.0).contains(&held) && held.fract() == 0.0,
            "step {step} to {end}: the drag still followed the pointer back to the middle, in whole numbers: {held}"
        );
    }
}

/// A restoring popup slider whose step is so large that the step snapping keeps a value near a stop as it is keeps
/// the pointer on the commit decimals: a drag that grabs the thumb off a whole number, returns to where it started and
/// moves on still runs.
#[trial]
fn a_restoring_popup_slider_with_a_huge_step_keeps_the_drag_on_the_commit_decimals() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer;
    fn field(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Offset", data.bind("value", Some(0.25)))
            .range(-1e9..=1e9)
            .commit_decimals(0)
            .step(1e9)
            .popup_slider(-1e9..=1e9)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_huge_step", field));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let thumb = track.center();
    let away = Vec2::new(track.width() * 0.3, 0.0);
    fixture.drag_hold_at(thumb, away);
    fixture.frame(vec![pointer::moved(thumb)]);
    fixture.frame(vec![pointer::moved(thumb)]);
    fixture.frame(vec![pointer::moved(thumb + away)]);
    fixture.settle();
    let held: f64 = fixture.data().value("value", Some(0.25)).expect("a value");
    assert!(held > 1.0 && held.fract() == 0.0, "the drag ran on past its origin, in whole numbers: {held}");
}

/// A restoring popup slider with a step keeps landing on the step's stops: the commit decimals' grid does not
/// replace them.
#[trial]
fn a_restoring_stepped_popup_slider_lands_on_its_steps() {
    use craft_ui::contract::Role;
    fn stepped(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Spacing", data.bind("value", Some(50.0)))
            .range(0.0..=100.0)
            .step(5.0)
            .commit_decimals(0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_stepped_drag", stepped));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.center().x, track.center().y);
    // Drags of several lengths, so some end between two steps.
    let held: Vec<f64> = [0.07, 0.13, 0.19, 0.27, 0.33]
        .iter()
        .map(|share| {
            let by = Vec2::new(-track.width() * share, 0.0);
            fixture.drag_hold_at(from, by);
            fixture.settle();
            let held: f64 = fixture.data().value("value", Some(50.0)).expect("a value");
            fixture.release_at(from + by);
            fixture.settle();
            held
        })
        .collect();
    assert!(held.iter().all(|value| value % 5.0 == 0.0), "every drag lands on a step of 5: {held:?}");
    assert!(held.windows(2).all(|pair| pair[1] < pair[0]), "longer drags land further down: {held:?}");
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the slider stays open after the drag");
}

/// A restoring popup slider whose step and range lie on the commit decimals keeps its stops on a large range too: the
/// rounding of the farthest stop in the last place is not a distance from the decimals.
#[trial]
fn a_restoring_stepped_popup_slider_keeps_its_steps_on_a_large_range() {
    use craft_ui::contract::Role;
    fn stepped(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Size", data.bind("value", Some(10_000.0)))
            .range(0.0..=20_000.0)
            .step(1.0)
            .commit_decimals(2)
            .popup_slider(0.0..=20_000.0)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_slider_large_range_drag", stepped));
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
    fixture.click(&chevron).settle();
    let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
    let from = egui::pos2(track.center().x, track.center().y);
    fixture.drag_hold_at(from, Vec2::new(track.width() * 0.2137, 0.0));
    fixture.settle();
    let held: f64 = fixture.data().value("value", Some(10_000.0)).expect("a value");
    assert!(held > 10_000.0 && held.fract() == 0.0, "the drag landed on a whole-number stop of the step: {held}");
}

/// The rounding of a stop the slider computes is no distance from the decimals on a range of a billion, whether the
/// range starts at zero or crosses it: exact stops stay the slider's.
#[trial]
fn a_restoring_stepped_popup_slider_keeps_its_steps_on_a_range_of_a_billion() {
    use craft_ui::contract::Role;
    fn from_zero(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Size", data.bind("value", Some(5e8)))
            .range(0.0..=1e9)
            .step(5.0)
            .commit_decimals(0)
            .popup_slider(0.0..=1e9)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    fn across_zero(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
        NumberField::new("Size", data.bind("value", Some(0.0)))
            .range(-1e9..=1e9)
            .step(5.0)
            .commit_decimals(0)
            .popup_slider(-1e9..=1e9)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .show(ui)
            .into()
    }
    for (name, first) in [("number_slider_billion_from_zero", 5e8), ("number_slider_billion_across_zero", 0.0)] {
        let story = if first == 0.0 { across_zero } else { from_zero };
        let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new(name, story));
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the click opened the slider").rect;
        let from = egui::pos2(track.center().x, track.center().y);
        let held: Vec<f64> = [0.07, 0.13, 0.19]
            .iter()
            .map(|share| {
                let by = Vec2::new(track.width() * share, 0.0);
                fixture.drag_hold_at(from, by);
                fixture.settle();
                let held: f64 = fixture.data().value("value", Some(first)).expect("a value");
                fixture.release_at(from + by);
                fixture.settle();
                held
            })
            .collect();
        assert!(held.iter().all(|value| value % 5.0 == 0.0), "{name}: every drag lands on a step of 5: {held:?}");
    }
}

/// A glyph label inside the field is a scrub handle at the field's start: it lies before the text without
/// overlapping it, and a drag on it scrubs the value, in edit too.
#[trial]
fn an_inside_glyph_label_scrubs_the_field_in_edit_too() {
    let value = std::rc::Rc::new(Cell::new(Some(START)));
    let id = std::rc::Rc::new(Cell::new(None));
    let (shown, seen) = (value.clone(), id.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("W"))).layout(FieldLayout::Inside).scrub(true);
        Field::new("Width").side(side).show(ui, |ui, _| {
            let mut now = shown.get();
            let out = NumberField::new("Width", Bind::bound(&mut now)).id_salt("width").scrub_by_label().show(ui);
            shown.set(now);
            seen.set(Some(out.response.id));
        });
    });
    fixture.settle();
    let field = id.get().unwrap_or_else(|| panic!("the field ran"));
    let glyph = fixture.part_rect(field, InsideLabel::PART).unwrap_or_else(|| panic!("the field declares the inside label's slot"));
    let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let number = painted("10").unwrap_or_else(|| panic!("the field shows its value"));
    let mark = painted("W").unwrap_or_else(|| panic!("the field shows the glyph"));
    assert!(glyph.contains_rect(mark), "the glyph is painted in its slot: {mark:?} {glyph:?}");
    assert!(glyph.max.x <= number.min.x, "the glyph lies before the value without overlap: {glyph:?} {number:?}");
    let target = fixture.by_label("Width").unwrap_or_else(|| panic!("the label names the field"));
    fixture.click(&target);
    assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == field), "a click puts the field in edit");
    fixture.drag_at(glyph.center(), Vec2::new(30.0, 0.0));
    fixture.idle(2);
    assert!(value.get().unwrap_or_default() > START, "a drag on the glyph in edit raised the value");
}

/// The one name of `named_field`'s values, tied to its presets row.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics;

impl craft_ui::text::NumberName for Metrics {
    fn id(self) -> u32 {
        METRICS_ROW
    }

    fn from_id(id: u32) -> Option<Self> {
        (id == METRICS_ROW).then_some(Metrics)
    }
}

const METRICS_ROW: u32 = 7;

/// A field that holds a name shows its presets row's label as its text, and typing the name over a number commits the
/// name (kerning's Metrics).
#[trial]
fn a_named_value_shows_its_row_label_and_the_typed_name_commits_it() {
    use craft_ui::text::NamedOr;
    let value = std::rc::Rc::new(RefCell::new(NamedOr::Named(Metrics)));
    let (held, id) = (value.clone(), std::rc::Rc::new(Cell::new(egui::Id::NULL)));
    let shown_id = id.clone();
    let presets = vec![Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics"), Entry::new(NumberPick::Number(25.0), "25")];
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let field = NumberField::named("Kerning", Bind::bound(&mut *guard)).id_salt("kerning").presets(&presets);
        shown_id.set(field.show(ui).response.id);
    });
    fixture.settle();
    assert_eq!(fixture.tree().value(id.get()), Some("Metrics"), "a named value shows its row's label");
    *value.borrow_mut() = NamedOr::Number(5.0);
    fixture.settle();
    let field = fixture.by_label("Kerning").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("metrics").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), NamedOr::Named(Metrics), "the typed name commits the name");
}

/// The fields [`a_whole_percent_field_takes_a_typed_key_only_if_its_draft_keeps_it`] types into.
#[derive(Clone, Copy, Debug)]
enum KeyField {
    /// Whole-percent typing on the field's own codec.
    WholePercent,
    /// Whole-percent typing with an absolute leading plus.
    AbsoluteWholePercent,
    /// Whole-percent typing on a zoom codec that takes no sign.
    Zoom,
    /// Whole-percent typing on a zoom codec that takes a minus.
    SignedZoom,
    /// Whole-percent typing on a field with a named preset.
    Named,
    /// A field with a named preset and no whole-percent typing.
    NamedOpen,
}

/// `key` typed over the whole text of a `kind` field showing 25, in the English number format whatever the machine's
/// region is: whether the pass refused it, and the text before and after.
fn key_over(kind: KeyField, key: &str) -> (bool, String, String) {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::runtime::frame;
    use craft_ui::text::NamedOr;
    let id = std::rc::Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let mut number = Some(25.0);
    let mut named = NamedOr::<Metrics>::Number(25.0);
    let presets = vec![Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics"), Entry::new(NumberPick::Number(50.0), "50")];
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let zoom = |signed: bool| {
            let codec = NumberCodec::new(Reader::new(), 0).zoom_typing();
            if signed { codec.signed_zoom() } else { codec }
        };
        let plain = NumberField::new("Share", Bind::bound(&mut number)).id_salt("share");
        let words = NumberField::named("Share", Bind::bound(&mut named)).id_salt("share").presets(&presets);
        let shown = match kind {
            KeyField::WholePercent => plain.whole_percent_typing(true).show(ui).response.id,
            KeyField::AbsoluteWholePercent => plain.leading_plus_absolute(true).whole_percent_typing(true).show(ui).response.id,
            KeyField::Zoom => plain.codec(zoom(false)).whole_percent_typing(true).show(ui).response.id,
            KeyField::SignedZoom => plain.codec(zoom(true)).whole_percent_typing(true).show(ui).response.id,
            KeyField::Named => words.whole_percent_typing(true).show(ui).response.id,
            KeyField::NamedOpen => words.show(ui).response.id,
        };
        shown_id.set(shown);
    });
    fixture.host(region_host("en")).settle();
    let field = fixture.by_label("Share").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    let before = fixture.tree().value(id.get()).unwrap_or_default().to_owned();
    frame::take_output(fixture.ctx());
    fixture.type_text(key).settle();
    let refused = frame::take_output(fixture.ctx()).refused;
    (refused, before, fixture.tree().value(id.get()).unwrap_or_default().to_owned())
}

/// A whole-percent field takes a typed key only if the field's own rule keeps it in the draft too: what it takes
/// replaces the selection, and what it refuses leaves the text and goes silently, with no refusal for the app to play
/// an alert for. Over a zoom codec `%` and an unsigned `-` are refused rather than typed over the selection and then
/// dropped; a signed zoom keeps its `-`; a named preset's letters are refused under whole-percent typing and still
/// typed without it (photocraft#17610).
#[trial]
fn a_whole_percent_field_takes_a_typed_key_only_if_its_draft_keeps_it() {
    use KeyField::{AbsoluteWholePercent, Named, NamedOpen, SignedZoom, WholePercent, Zoom};
    let rows: [(KeyField, &str, bool); 19] = [
        (WholePercent, "7", true),
        (WholePercent, "+", false),
        (AbsoluteWholePercent, "+", true),
        (AbsoluteWholePercent, "+7", true),
        (AbsoluteWholePercent, ".", true),
        (AbsoluteWholePercent, ",", false),
        (WholePercent, "-", true),
        (WholePercent, "%", true),
        (WholePercent, ".", true),
        (WholePercent, ",", false),
        (WholePercent, "a", false),
        (Zoom, "5", true),
        (Zoom, "%", false),
        (Zoom, "-", false),
        (Zoom, ".", true),
        (SignedZoom, "-", true),
        (Named, "5", true),
        (Named, "m", false),
        (NamedOpen, "m", true),
    ];
    for (kind, key, taken) in rows {
        let (refused, before, after) = key_over(kind, key);
        if taken {
            assert!(!refused, "{kind:?} {key:?}: a taken key is no refusal");
            assert_eq!(after, key, "{kind:?} {key:?}: the key replaces the selection");
        } else {
            assert!(!refused, "{kind:?} {key:?}: the refused key goes without an alert");
            assert_eq!(after, before, "{kind:?} {key:?}: the refused key leaves the text");
        }
    }
}

/// A value the binding's check calls an error stays: the commit goes through, the field reads invalid and its row shows
/// the message.
#[trial]
fn a_value_the_check_calls_an_error_commits_and_shows_invalid_with_its_message() {
    use craft_ui::contract::{ShowContainer as _, Validity};
    use craft_ui::form::Field;
    use craft_ui::runtime::env::Message;
    const TOO_MANY: &str = "Enter a number from 1 to 10";
    let value = std::rc::Rc::new(RefCell::new(Some(START)));
    let (held, id) = (value.clone(), std::rc::Rc::new(Cell::new(egui::Id::NULL)));
    let shown_id = id.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let check = |count: &Option<f64>| match count {
            Some(n) if *n > 10.0 => Validity::Error(Message::new(TOO_MANY)),
            _ => Validity::Ok,
        };
        let shown = *held.borrow();
        let out = Field::new("Number").show(ui, |ui, _| NumberField::new("Number", Bind::given(shown).check(check)).id_salt("number").show(ui)).inner;
        if let Some(out) = out {
            shown_id.set(out.response.id);
            if let Some(typed) = out.value().copied() {
                *held.borrow_mut() = typed;
            }
        }
    });
    fixture.settle();
    assert!(!fixture.tree().invalid(id.get()), "a value in range reads valid");
    let field = fixture.by_label("Number").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(12.0), "the commit went through");
    assert!(fixture.tree().invalid(id.get()), "the field reads invalid");
    assert!(fixture.texts().iter().any(|text| text.text == TOO_MANY), "the row shows the message");
}

/// A field's unit keeps its place at the end of the value area, apart from the number, which centres in the room
/// before it: two fields of one range end their units at the same place whether they show "5" or "100", so a column
/// of fields lines its units up. Guards against the unit following the number's end.
#[trial]
fn the_unit_keeps_its_place_at_the_end_of_the_field() {
    use craft_ui::testing::Fixture;
    let boxes: std::rc::Rc<RefCell<Vec<Rect>>> = std::rc::Rc::default();
    let b = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut v = b.borrow_mut();
        v.clear();
        for (at, value) in [5.0, 100.0].into_iter().enumerate() {
            let mut shown = Some(value);
            let field = NumberField::new("N", Bind::bound(&mut shown)).range(0.0..=100.0).unit_kind(UnitKind::Points).id_salt(at);
            v.push(field.show(ui).response.rect);
        }
    });
    fixture.settle();
    fixture.idle(3);
    let texts = fixture.texts();
    let ends: Vec<f32> = boxes
        .borrow()
        .iter()
        .zip(["5", "100"])
        .map(|(field, shown)| {
            let number = texts.iter().find(|text| field.contains_rect(text.rect) && text.text == shown).expect("the number is painted");
            let unit = texts.iter().find(|text| field.contains_rect(text.rect) && text.text != shown).expect("the unit is painted");
            assert!(unit.rect.left() > number.rect.right(), "the unit {:?} stands apart from {shown}", unit.text);
            assert!(number.rect.center().x < field.center().x, "{shown} centres in the room before the unit");
            field.right() - unit.rect.right()
        })
        .collect();
    assert!((ends[0] - ends[1]).abs() < 0.5, "the units end at one place from the field's end: {ends:?}");
}

/// A field's digits sit on its centre line at both control sizes when the text row is taller than the part (here
/// egui's own fonts, far larger than the field's; on a Mac, the OS interface face's tall row in a small field): the
/// row is centred on the part, not allocated from the part's top. The side label follows the digits' baseline, so
/// this keeps it level too.
#[trial]
fn the_digits_sit_on_the_field_centre_line() {
    use craft_theme::ControlSize;
    use craft_ui::testing::Fixture;
    let boxes: std::rc::Rc<RefCell<Vec<Rect>>> = std::rc::Rc::default();
    let b = boxes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut v = b.borrow_mut();
        v.clear();
        for (at, size) in [ControlSize::Sm, ControlSize::Md].into_iter().enumerate() {
            v.push(NumberField::new("N", Bind::bound(&mut Some(100.0))).size(size).id_salt(at).show(ui).response.rect);
        }
    });
    fixture.ctx().all_styles_mut(|style| style.text_styles.values_mut().for_each(|font| font.size *= 3.0));
    fixture.settle();
    fixture.idle(3);
    for field in boxes.borrow().iter() {
        let digits = fixture.texts().iter().find(|text| field.intersects(text.rect) && text.text == "100").expect("the digits are painted");
        let off = digits.rect.center().y - field.center().y;
        assert!(off.abs() <= 0.5, "the digits sit {off} pt off the centre line of {field:?}");
    }
}

/// A typed value past the range commits the range's end and reports it in that pass only, for Enter, Tab and a focus
/// loss to another control's press; arrows, the wheel and a scrub that run into the end never report it.
#[trial]
fn a_typed_value_past_the_range_commits_the_end_and_reports_it_once() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(50.0)));
    let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
    let (held, seen) = (value.clone(), alerts.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Amount", Bind::bound(&mut now))
            .id_salt("amount")
            .range(0.0..=100.0)
            .unit_kind(UnitKind::Percent)
            .commit_decimals(0)
            .show(ui);
        held.set(now);
        seen.borrow_mut().extend(out.out_of_range.clone());
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    });
    fixture.settle();
    let amount = fixture.by_label("Amount").expect("the field");
    let other = fixture.by_label("Other").expect("the other field");
    let type_over = |fixture: &mut Fixture, text: &str| {
        fixture.click(&amount).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    };

    type_over(&mut fixture, "250");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(100.0), "a typed value past the end commits the end");
    {
        let alerts = alerts.borrow();
        assert_eq!(alerts.len(), 1, "Enter reports it in one pass: {alerts:?}");
        let alert = &alerts[0];
        assert_eq!((alert.typed, alert.kept, alert.range.clone()), (250.0, 100.0, 0.0..=100.0));
        assert!(alert.whole, "the field commits whole numbers");
        assert_eq!(alert.unit, None, "the field sets no unit label of its own");
        assert_eq!(alert.unit_kind, Some(UnitKind::Percent));
    }

    type_over(&mut fixture, "-5");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(0.0), "Tab commits the start");
    assert_eq!(alerts.borrow().len(), 2, "Tab reports it");
    assert_eq!(alerts.borrow()[1].typed, -5.0);

    type_over(&mut fixture, "300");
    fixture.click(&other).settle();
    assert_eq!(value.get(), Some(100.0), "a press on another control commits the end");
    assert_eq!(alerts.borrow().len(), 3, "the focus loss reports it");

    type_over(&mut fixture, "95");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    fixture.key(Key::PageUp, Modifiers::NONE).key(Key::PageUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(100.0), "Page Up runs into the end");
    fixture.frame(vec![moved(amount.rect.center())]);
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    fixture.settle();
    fixture.click(&other).settle();
    fixture.drag_at(amount.rect.center(), Vec2::new(60.0, 0.0));
    fixture.settle();
    assert_eq!(alerts.borrow().len(), 3, "a value in range, keys, the wheel and a scrub report nothing: {:?}", alerts.borrow());
}

/// A field where a typed fraction is an invalid entry (photocraft#26903) cuts it toward zero and reports it as one,
/// not as a number past the range; a number past the range is clamped and reported as before, fraction or not.
#[trial]
fn a_field_with_invalid_fractions_cuts_a_fraction_and_reports_an_invalid_entry() {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::testing::Fixture;
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;

    type Seen = Rc<RefCell<Vec<RangeAlert>>>;
    type Ran = (Vec<RangeAlert>, Vec<RangeAlert>, Option<f64>);
    let run_with = |typed: &str, range: RangeInclusive<f64>, lengths: Option<LengthUnits>, own_codec: bool| -> Ran {
        let value = Rc::new(Cell::new(Some(*range.start())));
        let (ranges, invalids): (Seen, Seen) = Default::default();
        let (held, range_seen, invalid_seen) = (value.clone(), ranges.clone(), invalids.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            // The trial reads its own dot-separator reader, so "50.6" is a number wherever it runs.
            let field = NumberField::new("Amount", Bind::bound(&mut now)).id_salt("amount");
            let field = if let Some(lengths) = lengths { field.lengths(lengths) } else { field };
            let field = if own_codec { field.codec(NumberCodec::new(Reader::new(), 0)) } else { field };
            let out = field.range(range.clone()).invalid_fractions().show(ui);
            held.set(now);
            range_seen.borrow_mut().extend(out.out_of_range.clone());
            invalid_seen.borrow_mut().extend(out.invalid_entry.clone());
            // Where the focus goes to commit the field.
            NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        let other = fixture.by_label("Other").expect("the other field");
        fixture.click(&amount).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
        fixture.click(&other).settle();
        (ranges.borrow().clone(), invalids.borrow().clone(), value.get())
    };
    let run_in = |typed: &str, range: RangeInclusive<f64>, lengths: Option<LengthUnits>| run_with(typed, range, lengths, true);
    let run = |typed: &str| run_in(typed, -100.0..=100.0, None);

    for (typed, cut) in [("50.6", 50.0), ("-2.5", -2.0)] {
        let (ranges, invalids, kept) = run(typed);
        assert_eq!(kept, Some(cut), "{typed} is cut toward zero");
        assert!(ranges.is_empty(), "{typed} is no number past the range");
        assert_eq!(invalids.len(), 1, "{typed} is one invalid entry");
        assert_eq!((invalids[0].kept, invalids[0].whole), (cut, true), "the entry names the kept value and whole numbers");
        assert_ne!(invalids[0].typed, invalids[0].kept, "and the fraction typed");
    }
    let (ranges, invalids, kept) = run("150.5");
    assert_eq!(kept, Some(100.0), "a number past the range takes the nearest end");
    assert_eq!((ranges.len(), invalids.len()), (1, 0), "with the range report alone");
    // Also in a range that holds no whole number, where cutting first would land on the other end.
    let (ranges, invalids, kept) = run_in("1.9", 1.2..=1.8, None);
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(1.8), 1, 0), "a fraction past the range takes the end it passed");
    let (ranges, invalids, kept) = run_in("0.45", 0.2..=0.4, None);
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(0.4), 1, 0), "also where rounding it would pass the other end");
    let (ranges, invalids, kept) = run("60");
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(60.0), 0, 0), "a whole number in range commits silently");
    // The field's own codec reads a bare number as the shown unit, whatever unit its lengths name for bare numbers:
    // nothing was converted, so the fraction is an invalid entry here too.
    let bare_elsewhere = LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0).bare_in(UnitKind::Millimetres);
    let (ranges, invalids, kept) = run_in("12.5", 1.0..=100.0, Some(bare_elsewhere));
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(12.0), 0, 1), "a fraction the field's own codec read unconverted is cut and reported");
    // So does the length reader where the unit named for bare numbers is no length: it reads them as shown. A bare
    // unit it does convert rounds quietly: 2 mm at 72 pixels to the inch is 5.7 px. (The field starts at 1, so the
    // typed number must differ from it to be an edit.)
    let no_length = LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, 72.0).bare_in(UnitKind::Percent);
    let (ranges, invalids, kept) = run_with("12.5", 1.0..=100.0, Some(no_length), false);
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(12.0), 0, 1), "a fraction the length reader read unconverted is cut and reported");
    let (ranges, invalids, kept) = run_with("2", 1.0..=100.0, Some(bare_elsewhere), false);
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(6.0), 0, 0), "a converted bare number rounds with no report");
    // An expression's whole result is no fraction for the rounding error its arithmetic leaves.
    let (ranges, invalids, kept) = run("0.29*100");
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(29.0), 0, 0), "0.29*100 is 29, with no report");
    // A fraction typed after a number so large that its rounding error is as large is still a fraction.
    let (ranges, invalids, kept) = run_in("281474976710656.5", -1e15..=1e15, None);
    assert_eq!((kept, ranges.len(), invalids.len()), (Some(281_474_976_710_656.0), 0, 1), "a half typed after 2^48 is cut and reported");
}

/// A whole-number field that promises to keep its value (photocraft#12501's Opacity): a typed fraction is not
/// committed - the field keeps the value it held and the range alert answers the typing, as an out-of-range
/// number's does. The same field without the promise rounds the fraction to the nearest whole and says nothing,
/// as it has always done; an out-of-range number is taken to the nearest end rounded or not, promise or none.
#[trial]
fn a_field_that_keeps_on_rounding_answers_a_fraction_by_keeping_its_value() {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::testing::Fixture;
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;

    let run = |keeps: bool, typed: &str| -> (Vec<RangeAlert>, Option<f64>) {
        let value = Rc::new(Cell::new(Some(40.0)));
        let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
        let (held, seen) = (value.clone(), alerts.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            // The trial reads its own dot-separator reader, so "50.6" is a number wherever it runs.
            let mut field = NumberField::new("Amount", Bind::bound(&mut now))
                .id_salt("amount")
                .range(1.0..=100.0)
                .commit_decimals(0)
                .codec(NumberCodec::new(Reader::new(), 0));
            if keeps {
                field = field.keeps_on_rounding(true);
            }
            let out = field.show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range.clone());
            // Where the focus goes to commit the field.
            NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        let other = fixture.by_label("Other").expect("the other field");
        fixture.click(&amount).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
        fixture.click(&other).settle();
        (alerts.borrow().clone(), value.get())
    };

    let (seen, kept) = run(true, "50.6");
    assert_eq!(kept, Some(40.0), "a fraction keeps the value the field held");
    assert_eq!(seen.len(), 1, "and one alert answers it");
    assert_eq!(
        (seen[0].typed, seen[0].kept, seen[0].whole),
        (50.6, 40.0, true),
        "the alert names the typed number, the kept value and whole numbers"
    );
    let (seen, clamped) = run(true, "150");
    assert_eq!(clamped, Some(100.0), "a promise to keep keeps only its fractions: an out-of-range number takes the nearest end");
    assert_eq!(seen.len(), 1, "with its alert as before");
    let (seen, rounded) = run(false, "50.6");
    assert_eq!(rounded, Some(51.0), "without the promise the field still rounds the fraction");
    assert!(seen.is_empty(), "and stays silent, as it has always been");
}

/// A draft that is no number owes no range alert, though "150" was typed over the field before it: text over it,
/// text and the key that leaves in one pass. A number typed again after the refused text owes the alert again. In
/// every case the field holds a value in its range.
#[trial]
fn a_draft_that_is_no_number_owes_no_range_alert() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::input::text;
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;

    /// A step run after the typing: it gets the fixture and a way to type text.
    type Step<'a> = &'a dyn Fn(&mut Fixture, &dyn Fn(&mut Fixture, &str));

    /// Types "150" over the field without leaving it, then runs `then`; returns the alerts and the value after.
    fn after_150(then: Step<'_>) -> (usize, Option<f64>) {
        let value = Rc::new(Cell::new(Some(50.0)));
        let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
        let (held, seen) = (value.clone(), alerts.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Amount", Bind::bound(&mut now)).id_salt("amount").range(0.0..=100.0).commit_decimals(0).show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range.clone());
            // Where Tab takes the focus, so the field commits.
            NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        let type_over = |fixture: &mut Fixture, typed: &str| {
            fixture.click(&amount).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
        };
        type_over(&mut fixture, "150");
        then(&mut fixture, &type_over);
        fixture.settle();
        let count = alerts.borrow().len();
        (count, value.get())
    }

    let tab = |fixture: &mut Fixture| {
        fixture.key(Key::Tab, Modifiers::NONE);
    };
    let cases: [(&str, Step<'_>, usize); 4] = [
        (
            "text typed over it, then Tab",
            &|fixture: &mut Fixture, type_over: &dyn Fn(&mut Fixture, &str)| {
                type_over(fixture, "abc");
                tab(fixture);
            },
            0,
        ),
        (
            "text, then the number again, then Tab",
            &|fixture: &mut Fixture, type_over: &dyn Fn(&mut Fixture, &str)| {
                type_over(fixture, "abc");
                type_over(fixture, "150");
                tab(fixture);
            },
            1,
        ),
        (
            "Select All, text and Enter in one pass",
            &|fixture: &mut Fixture, _: &dyn Fn(&mut Fixture, &str)| {
                fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), text("abc"), key_press(Key::Enter, Modifiers::NONE)]);
            },
            0,
        ),
        (
            "Select All, text and Tab in one pass",
            &|fixture: &mut Fixture, _: &dyn Fn(&mut Fixture, &str)| {
                fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), text("abc"), key_press(Key::Tab, Modifiers::NONE)]);
            },
            0,
        ),
    ];
    for (case, then, owed) in cases {
        let (alerts, value) = after_150(then);
        assert_eq!(alerts, owed, "{case}: the range alerts reported");
        assert!(value.is_some_and(|value| (0.0..=100.0).contains(&value)), "{case}: the field holds a value in its range: {value:?}");
    }
}

/// Text that is no number reports `invalid` from the keystroke that makes it so, before any Enter, and in the passes
/// after it while the text stays, with the value still the last number applied; a number typed again clears it, an
/// Enter over the text reports both `rejected` and `invalid`, and leaving the field clears it.
#[trial]
fn a_draft_that_is_no_number_reports_invalid_before_enter() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let value = Rc::new(Cell::new(Some(50.0)));
    let (invalid, rejected) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
    let (held, seen_invalid, seen_rejected) = (value.clone(), invalid.clone(), rejected.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Amount", Bind::bound(&mut now)).id_salt("amount").range(0.0..=100.0).show(ui);
        held.set(now);
        seen_invalid.set(out.invalid);
        seen_rejected.set(out.rejected);
        NumberField::new("Other", Bind::bound(&mut Some(1.0))).id_salt("other").show(ui);
    });
    fixture.settle();
    assert!(!invalid.get(), "a field not in edit reports no invalid text");
    let amount = fixture.by_label("Amount").expect("the field");
    let other = fixture.by_label("Other").expect("the other field");
    fixture.click(&amount).settle();
    let type_over = |fixture: &mut Fixture, typed: &str| {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed);
    };

    type_over(&mut fixture, "12");
    assert_eq!(value.get(), Some(12.0), "a typed number applies as it is typed");
    assert!(!invalid.get(), "a typed number is no invalid text");

    type_over(&mut fixture, "abc");
    assert!(invalid.get(), "the keystroke that leaves no number reports it, before any Enter");
    assert_eq!(value.get(), Some(12.0), "the value stays the last number applied");
    assert!(!rejected.get(), "typing alone refuses nothing");
    fixture.settle();
    assert!(invalid.get(), "the passes after it report it while the text stays");

    type_over(&mut fixture, "7");
    assert!(!invalid.get(), "a number typed again clears it");
    assert_eq!(value.get(), Some(7.0));

    type_over(&mut fixture, "abc");
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
    assert!(rejected.get(), "Enter over the text refuses it");
    assert!(invalid.get(), "the refused text stays and is still no number");
    fixture.settle();
    assert!(!rejected.get(), "the refusal is reported only in the Enter pass");
    assert!(invalid.get(), "the refused draft is still invalid after Enter");

    fixture.click(&other).settle();
    assert!(!invalid.get(), "leaving the field drops the text and clears it");
}

/// A `*2` draft reports `invalid` and Enter rejects it when the run starts blank, even after a number is typed.
/// The same draft is valid when the run starts with a number.
#[trial]
fn a_relative_draft_uses_the_blank_run_start_to_report_invalid() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let begin_edit = |start: Option<f64>| {
        let value = Rc::new(Cell::new(start));
        let (invalid, rejected) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (held, seen_invalid, seen_rejected) = (value.clone(), invalid.clone(), rejected.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Amount", Bind::bound(&mut now)).id_salt("amount").range(0.0..=100.0).show(ui);
            held.set(now);
            seen_invalid.set(out.invalid);
            seen_rejected.set(out.rejected);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        fixture.click(&amount).settle();
        (fixture, value, invalid, rejected)
    };

    let (mut fixture, value, invalid, rejected) = begin_edit(None);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12");
    assert_eq!(value.get(), Some(12.0), "a typed number applies as it is typed");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("*2");
    assert!(invalid.get(), "the relative draft has no starting operand");
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]);
    assert!(rejected.get(), "Enter rejects the relative draft");

    let (mut fixture, _, invalid, _) = begin_edit(Some(5.0));
    fixture.key(Key::A, Modifiers::COMMAND).type_text("*2");
    assert!(!invalid.get(), "the relative draft has a starting operand");
}

/// The name of an edit event's step.
fn step_name<V>(event: &craft_behavior::EditEvent<V>) -> &'static str {
    use craft_behavior::EditEvent;
    match event {
        EditEvent::Begin { .. } => "begin",
        EditEvent::Update { .. } => "update",
        EditEvent::Commit { .. } => "commit",
        EditEvent::Cancel { .. } => "cancel",
        EditEvent::Set { .. } => "set",
        _ => "other",
    }
}

#[trial]
fn stored_precision_offsets_keep_off_grid_range_ends() {
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;

    let (low, high) = (1.116, 1.234);
    for (endpoint, direction) in [(low, -1.0), (high, 1.0)] {
        for lengths in [None, Some(LengthUnits::new(UnitKind::Inches, UnitKind::Pixels, 30.0))] {
            let value = Rc::new(Cell::new(Some(endpoint)));
            let held = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                    let mut now = held.get();
                    let value = Bind::bound(&mut now);
                    let (field, step, range) = match lengths {
                        Some(lengths) => (NumberField::length("Size", value, lengths), 0.30, high..=low),
                        None => (NumberField::new("Size", value), 0.01, low..=high),
                    };
                    field.range(range).step(step).stored_offsets(Some(2)).scrub_by_label().show(ui);
                    held.set(now);
                });
            });
            fixture.settle();
            let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the field");
            fixture.click(&field).settle();
            fixture.frame(vec![moved(field.rect.center())]);
            fixture.frame(vec![wheel_lines(direction)]).settle();
            assert_eq!(value.get(), Some(endpoint), "an outward notch holds the endpoint");

            fixture.frame(vec![wheel_lines(-direction)]).settle();
            let inward = value.get().expect("the inward value");
            assert!(low < inward && inward < high, "an inward notch moves into the range: {inward}");
            fixture.frame(vec![wheel_lines(3.0 * direction)]).settle();
            assert_eq!(value.get(), Some(endpoint), "a wheel offset clamped at the endpoint holds the exact bound");

            fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
            let label = fixture.by_role(Role::LABEL).first().expect("the scrub label").center();
            fixture.drag_at(label, Vec2::new(direction * 30.0, 0.0)).settle();
            assert_eq!(value.get(), Some(endpoint), "an outward scrub holds the endpoint");
            fixture.drag_at(label, Vec2::new(-direction * 30.0, 0.0)).settle();
            let opposite = if direction > 0.0 { low } else { high };
            assert_eq!(value.get(), Some(opposite), "a scrub across the range holds the other exact endpoint");
        }
    }
}

/// With `truncate_scrubbed` and `stored_offsets`, a scrub cuts toward its start at the stored decimals in both
/// directions, and a scrub to a bound stores the exact endpoint.
#[trial]
fn stored_precision_scrubs_truncate_toward_the_start() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let (low, high) = (0.976, 1.024);
    for (direction, inward, endpoint) in [(-1.0, 0.99, low), (1.0, 1.01, high)] {
        let value = Rc::new(Cell::new(Some(1.0)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let mut now = held.get();
                NumberField::new("Size", Bind::bound(&mut now))
                    .range(low..=high)
                    .scrub_by_label()
                    .scrub_step(0.0001)
                    .scrub_decimals(2)
                    .truncate_scrubbed()
                    .stored_offsets(Some(2))
                    .show(ui);
                held.set(now);
            });
        });
        fixture.settle();
        let label = fixture.by_role(Role::LABEL).first().expect("the scrub label").center();
        fixture.drag_at(label, Vec2::new(direction * 60.0, 0.0)).settle();
        assert_eq!(value.get(), Some(1.0), "a partial step truncates toward the start");
        fixture.drag_at(label, Vec2::new(direction * 160.0, 0.0)).settle();
        assert_eq!(value.get(), Some(inward), "a step and a fraction move by one step");
        fixture.drag_at(label, Vec2::new(direction * 300.0, 0.0)).settle();
        assert_eq!(value.get(), Some(endpoint), "a scrub to the bound keeps the exact endpoint");
    }
}

/// Wheel notches over a field are one edit gesture, one undo step: Begin, then Updates, and one Commit when the
/// wheel gesture ends. A value written from outside while the run is open cancels it, and the end then commits
/// nothing. A notch in the pass whose gap ends a run begins the next run.
#[trial]
fn a_wheel_run_on_a_field_is_one_edit_gesture() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(Some(START)));
    let steps: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (held, seen) = (value.clone(), steps.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let out = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(0.0..=100.0).show(ui);
        for event in &out.edit.events {
            seen.borrow_mut().push(step_name(event));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.frame(vec![moved(field.rect.center())]);
    steps.borrow_mut().clear();
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    assert_ne!(*value.borrow(), Some(START), "the notches moved the value");
    {
        let steps = steps.borrow();
        assert!(steps.len() >= 2 && steps[0] == "begin", "the first notch begins the run: {steps:?}");
        assert!(steps[1..].iter().all(|step| *step == "update"), "later notches update it, nothing commits yet: {steps:?}");
    }
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    {
        let steps = steps.borrow();
        assert_eq!(steps.iter().filter(|step| **step == "begin").count(), 1, "one run: {steps:?}");
        assert_eq!(steps.iter().filter(|step| **step == "commit").count(), 1, "the gesture's end commits once: {steps:?}");
        assert_eq!(steps.last(), Some(&"commit"), "{steps:?}");
        assert!(!steps.contains(&"set"), "no notch is a one-shot set: {steps:?}");
    }

    steps.borrow_mut().clear();
    for _ in 0..2 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    *value.borrow_mut() = Some(77.0);
    fixture.idle(2);
    assert!(steps.borrow().contains(&"cancel"), "a value written from outside cancels the run: {:?}", steps.borrow());
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert!(!steps.borrow().contains(&"commit"), "the end commits no cancelled run: {:?}", steps.borrow());
    assert_eq!(*value.borrow(), Some(77.0), "the outside value stays");

    // The pass that sees the gap end one run also carries the next notch: the first run commits, the notch begins
    // the second.
    steps.borrow_mut().clear();
    for _ in 0..2 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    fixture.advance(GESTURE_GAP * 2.0).frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let gestures: Vec<&str> = steps.borrow().iter().copied().filter(|step| matches!(*step, "begin" | "commit")).collect();
    assert_eq!(gestures, ["begin", "commit", "begin", "commit"], "two edit gestures, the first committed: {:?}", steps.borrow());
}

/// The split face drops its text after focus leaves. The next drag must reach the scrub again.
#[trial]
fn a_split_field_scrubs_again_after_typing_focus_left_for_another_field() {
    use craft_behavior::Axis;
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberFace;
    use std::rc::Rc;

    let value = Rc::new(Cell::new(Some(START)));
    let shown = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut sample = shown.get();
        NumberField::new("Tempo", Bind::bound(&mut sample))
            .range(1.0..=999.0)
            .fixed_decimals(3)
            .face(NumberFace::SplitFraction)
            .scrub_axis(Axis::Y)
            .desktop_scrub()
            .show(ui);
        shown.set(sample);
        NumberField::new("Level", Bind::given(Some(START))).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Tempo").expect("the split field").rect.center();
    let away = fixture.by_label("Level").expect("another field").rect.center();
    fixture.click_at(field).settle();
    let editing = fixture.focused().expect("click entered text edit");
    fixture.click_at(away).settle();
    assert_ne!(fixture.focused(), Some(editing));
    assert_eq!(value.get(), Some(START));
    fixture.drag_at(field, Vec2::new(0.0, -16.0)).settle();
    assert!(value.get().is_some_and(|next| next > START), "the drag after blur should change the value");
}

/// A readout is a display you drag, as the settings dials are: with a vertical scrub axis, upward travel raises the
/// value by the scrub step per point and sideways travel moves nothing; the drag is one edit gesture that commits once,
/// on release; and the press that started it leaves no text edit behind, so typed digits change nothing.
#[trial]
fn a_readout_scrubs_up_by_half_a_step_a_point_and_commits_once_on_release() {
    use craft_behavior::Axis;
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberFace;
    use std::rc::Rc;
    const RATE: f64 = 0.5;
    const TRAVEL: f32 = 24.0;
    let value = Rc::new(RefCell::new(Some(START)));
    let steps: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (held, seen) = (value.clone(), steps.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let out = NumberField::new("Buffer", Bind::bound(&mut *guard))
            .id_salt("buffer")
            .range(0.0..=1000.0)
            .face(NumberFace::Readout)
            .scrub_axis(Axis::Y)
            .scrub_step(RATE)
            .show(ui);
        for event in &out.edit.events {
            seen.borrow_mut().push(step_name(event));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Buffer").expect("the readout");
    let from = field.rect.center();

    fixture.drag_at(from, Vec2::new(TRAVEL * 2.0, 0.0)).settle();
    assert_eq!(*value.borrow(), Some(START), "sideways travel moved a vertical scrub");

    steps.borrow_mut().clear();
    fixture.drag_hold_at(from, Vec2::new(0.0, -TRAVEL));
    let raised = value.borrow().unwrap_or(START) - START;
    assert!(raised > 0.0, "upward travel did not raise the value");
    assert!(raised <= f64::from(TRAVEL) * RATE + RATE, "the value rose {raised} over {TRAVEL} points, more than the scrub step a point");
    assert!(!steps.borrow().contains(&"commit"), "the drag committed before its release: {:?}", steps.borrow());
    fixture.release_at(from - Vec2::new(0.0, TRAVEL)).settle();
    {
        let steps = steps.borrow();
        assert_eq!(steps.iter().filter(|step| **step == "begin").count(), 1, "one gesture: {steps:?}");
        assert_eq!(steps.iter().filter(|step| **step == "commit").count(), 1, "the release commits once: {steps:?}");
        assert_eq!(steps.last(), Some(&"commit"), "{steps:?}");
    }

    let after = *value.borrow();
    fixture.type_text("5").settle();
    assert_eq!(*value.borrow(), after, "typing reached a readout as text");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), after, "a typed draft committed on a readout");
}

/// The split face paints its two runs at rest and hands the room to the text part once a click focuses it: typed digits
/// commit, and with the focus gone the two runs are painted again. A focused readout steps on Up.
#[trial]
fn a_split_field_edits_after_a_click_and_paints_its_runs_again_when_focus_leaves_and_a_readout_steps_on_up() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberFace;
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(Some(120.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        NumberField::new("Tempo", Bind::bound(&mut *guard))
            .id_salt("tempo")
            .range(20.0..=999.999)
            .fixed_decimals(3)
            .face(NumberFace::SplitFraction)
            .show(ui);
        Button::new("Elsewhere").show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Tempo").expect("the split field");
    fixture.click(&field).settle();
    fixture.type_text("77").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(77.0), "digits typed after a click did not commit");
    let elsewhere = fixture.by_label("Elsewhere").expect("the other control");
    fixture.click(&elsewhere).settle();
    let runs: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(runs.iter().any(|text| text == ".000"), "the fraction run is not painted again: {runs:?}");
    assert!(!runs.iter().any(|text| text == "77.000"), "the plain text stays after focus left: {runs:?}");

    let level = Rc::new(RefCell::new(Some(START)));
    let held = level.clone();
    let mut readout = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        NumberField::new("Buffer", Bind::bound(&mut *guard)).id_salt("buffer").range(0.0..=1000.0).face(NumberFace::Readout).show(ui);
    });
    readout.settle();
    readout.key(Key::Tab, Modifiers::NONE).settle();
    readout.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(level.borrow().unwrap_or(START) > START, "Up did not step a focused readout");
}

/// A host write can change the origin of an offset without changing the displayed number.
#[trial]
fn stored_precision_wheel_runs_detect_host_changes_below_display_precision() {
    use craft_behavior::{CancelReason, EditEvent, GESTURE_GAP};
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::wheel_lines;
    use std::rc::Rc;

    for places in [None, Some(5)] {
        let value = Rc::new(Cell::new(Some(12.34567)));
        let host_changed = Rc::new(Cell::new(false));
        let (held, seen) = (value.clone(), host_changed.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Size", Bind::bound(&mut now)).step(0.1).max_decimals(2).stored_offsets(places).show(ui);
            held.set(now);
            if out.edit.events.iter().any(|event| matches!(event, EditEvent::Cancel { reason: CancelReason::HostChanged, .. })) {
                seen.set(true);
            }
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.frame(vec![wheel_lines(1.0)]);
        assert!((value.get().expect("a wheel proposal") - 12.44567).abs() < 1e-12);
        fixture.idle(1);
        assert!(!host_changed.get(), "the field accepts its own write");
        if places.is_some() {
            value.set(Some(12.445671));
            fixture.idle(1);
            assert!(!host_changed.get(), "a write-back equal to the proposal at the stored precision keeps the run");
        }
        value.set(Some(12.446));
        fixture.idle(1);
        assert!(host_changed.get(), "an external write hidden by display rounding cancels the run with places={places:?}");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(value.get(), Some(12.446));
        fixture.frame(vec![wheel_lines(1.0)]);
        assert!((value.get().expect("the fresh wheel proposal") - 12.546).abs() < 1e-12);
    }
}

/// An arrow over a typed sum applies the sum first and steps from it, and the field keeps focus.
#[trial]
fn arrow_keys_step_from_a_typed_sum() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(100.0)));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (held, seen) = (value.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").range(0.0..=1000.0).show(ui);
        held.set(now);
        seen.set(out.response.id);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5+5").settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(11.0), "Arrow Up applies 5+5 and steps from 10");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(10.0), "Arrow Down steps back");
    assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == id.get()), "the field keeps focus");

    let mut rig = Rig::new(3.0, None);
    rig.focus();
    rig.key(Key::A, Modifiers::COMMAND);
    rig.frame(vec![Event::Text("abc".into())]);
    rig.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(rig.value(), Some(3.0), "an invalid draft cannot be stepped");
    assert!(rig.frames.texts().iter().any(|text| text.text == "abc"), "the invalid draft stays visible");
}

/// A whole-number field with a slider waits to decide a draft until the next value step.
#[trial]
fn whole_rejection_fields_commit_the_draft_before_value_steps() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;

    for by_key in [true, false] {
        for (draft, expected, alert) in [("25", 26.0, None), ("25.5", 51.0, Some(25.5)), ("abc", 50.0, None)] {
            let value = Rc::new(Cell::new(Some(50.0)));
            let alerts = Rc::new(RefCell::new(Vec::new()));
            let (held, reported) = (value.clone(), alerts.clone());
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                let out = NumberField::new("Whole", Bind::bound(&mut now))
                    .range(0.0..=100.0)
                    .step(1.0)
                    .popup_slider(0.0..=100.0)
                    .whole_only(true)
                    .reject_fractional_typing(true)
                    .show(ui);
                held.set(now);
                reported.borrow_mut().extend(out.out_of_range);
            });
            fixture.host(region_host("en-US")).settle();
            let field = fixture.by_label("Whole").expect("the whole-number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(draft).settle();
            assert_eq!(value.get(), Some(50.0), "the draft waits before a step");
            if by_key {
                fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            } else {
                fixture.frame(vec![moved(field.rect.center())]);
                fixture.frame(vec![wheel_lines(1.0)]);
                fixture.advance(GESTURE_GAP * 2.0).idle(3);
            }
            assert_eq!(value.get(), Some(expected), "draft {draft}, arrow {by_key}");
            assert_eq!(alerts.borrow().iter().map(|a| a.typed).collect::<Vec<_>>(), alert.into_iter().collect::<Vec<_>>());
        }
    }
}

/// A field that keeps typed numbers until it commits (`commit_typed`) applies the typed draft before a wheel notch,
/// and before a plain Down on a field with presets, as it does before an arrow on a plain field: the step starts
/// from the typed value, not from the value applied before the typing.
#[trial]
fn a_wheel_notch_and_a_presets_field_step_from_a_typed_draft() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;
    let rig = |presets: Vec<Entry<NumberPick>>| {
        let value = Rc::new(Cell::new(Some(100.0)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let mut field = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").range(0.0..=1000.0).commit_typed(true);
            if !presets.is_empty() {
                field = field.presets(&presets);
            }
            let _ = field.show(ui);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50").settle();
        assert_eq!(value.get(), Some(100.0), "the typed 50 waits in the draft");
        (fixture, field, value)
    };
    // Closer to the typed 50 than to the 100 applied before it, and moved from it.
    let from_typed = |value: Option<f64>| value.is_some_and(|value| value != 50.0 && (value - 50.0).abs() < (value - 100.0).abs());

    let (mut fixture, field, value) = rig(Vec::new());
    fixture.frame(vec![moved(field.rect.center())]);
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert!(from_typed(value.get()), "the notch steps from the typed 50: {:?}", value.get());

    let presets = vec![Entry::new(NumberPick::Number(25.0), "25"), Entry::new(NumberPick::Number(200.0), "200")];
    let (mut fixture, _, value) = rig(presets);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(from_typed(value.get()), "Down steps from the typed 50: {:?}", value.get());
}

/// On a field that keeps typed numbers until it commits (`commit_typed`), every step source applies the typed draft
/// first, as the arrow keys do: a press on a step half and an AccessKit Increment step from the typed value. A draft
/// that does not parse stays, and neither they nor a wheel notch change the value under it.
#[trial]
fn step_halves_and_access_steps_apply_a_typed_draft_and_refuse_an_invalid_one() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
    use craft_ui::text::StepArrows;
    use std::rc::Rc;
    let rig = |typed: &str| {
        let value = Rc::new(Cell::new(Some(100.0)));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (held, shown_id) = (value.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Size", Bind::bound(&mut now))
                .id_salt("size")
                .range(0.0..=1000.0)
                .commit_typed(true)
                .step_arrows(StepArrows::Leading)
                .show(ui);
            shown_id.set(out.response.id);
            held.set(now);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        assert_eq!(value.get(), Some(100.0), "the typed text waits in the draft");
        let up = fixture.part_rect(id.get(), NumberField::STEP_UP).expect("the up step half").center();
        (fixture, field, up, value)
    };
    // Closer to the typed 50 than to the 100 applied before it, and moved from it.
    let from_typed = |value: Option<f64>| value.is_some_and(|value| value != 50.0 && (value - 50.0).abs() < (value - 100.0).abs());

    let (mut fixture, _, up, value) = rig("50");
    fixture.frame(vec![moved(up)]);
    fixture.frame(vec![press(up)]);
    fixture.frame(vec![release(up)]).settle();
    assert!(from_typed(value.get()), "the up half steps from the typed 50: {:?}", value.get());

    let (mut fixture, field, _, value) = rig("50");
    fixture.access(AccessActionKind::Increment, &field).settle();
    assert!(from_typed(value.get()), "an AccessKit Increment steps from the typed 50: {:?}", value.get());

    let (mut fixture, field, up, value) = rig("abc");
    fixture.frame(vec![moved(up)]);
    fixture.frame(vec![press(up)]);
    fixture.frame(vec![release(up)]).settle();
    assert_eq!(value.get(), Some(100.0), "the up half does not step under an invalid draft");
    fixture.access(AccessActionKind::Increment, &field).settle();
    assert_eq!(value.get(), Some(100.0), "an AccessKit Increment does not step under an invalid draft");
    fixture.frame(vec![moved(field.rect.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), Some(100.0), "a wheel notch does not step under an invalid draft");
    assert!(fixture.texts().iter().any(|text| text.text == "abc"), "the invalid draft stays");
}

/// The inline scrub underline follows the installed face's descent, not the bottom of its line box.
#[trial]
fn an_inline_scrub_underline_sits_at_the_fonts_descent() {
    use craft_ui::testing::{Fixture, pointer};
    use egui::Shape;
    let mut fixture = Fixture::new(|ui| {
        NumberField::new("Size", Bind::given(Some(10.0))).look(FieldLook::Inline).show(ui);
    });
    fixture.settle();
    // Give the installed test face a generous line gap in memory. Its existing font bytes remain the fixture; the gap
    // makes the line-box bottom observably different from the baseline plus descent.
    let mut definitions = fixture.ctx().fonts(|fonts| fonts.definitions().clone());
    let name = definitions.families.get(&egui::FontFamily::Proportional).and_then(|names| names.first()).expect("a proportional face").clone();
    let face = definitions.font_data.get_mut(&name).expect("the leading face");
    let data = std::sync::Arc::make_mut(face);
    let mut bytes = data.bytes().to_vec();
    let tables = usize::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    let offset = |tag: &[u8; 4]| {
        (0..tables).find_map(|i| {
            let at = 12 + i * 16;
            (&bytes[at..at + 4] == tag).then(|| u32::from_be_bytes(bytes[at + 8..at + 12].try_into().expect("offset")) as usize)
        })
    };
    let head = offset(b"head").expect("font head");
    let hhea = offset(b"hhea").expect("font horizontal metrics");
    let os2 = offset(b"OS/2");
    let em = u16::from_be_bytes([bytes[head + 18], bytes[head + 19]]).min(i16::MAX as u16) as i16;
    bytes[hhea + 8..hhea + 10].copy_from_slice(&em.to_be_bytes());
    if let Some(os2) = os2 {
        bytes[os2 + 72..os2 + 74].copy_from_slice(&em.to_be_bytes());
    }
    data.font = std::sync::Arc::new(bytes);
    fixture.ctx().set_fonts(definitions);
    fixture.settle();
    let field = fixture.by_label("Size").expect("the inline field is accessible");
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(field.center())]);
    let text = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.text().contains("10") => Some(text),
            _ => None,
        })
        .expect("the value is painted");
    let row = text.galley.rows.first().expect("the value has a row");
    let glyph = row.row.glyphs.first().expect("the value has glyphs");
    let font = &text.galley.job.sections.first().expect("the run has a format").format.font_id;
    let descent = craft_ui::testing::text::font_descent(fixture.ctx(), font).expect("the face has vertical metrics");
    let baseline = text.pos.y + row.pos.y + glyph.pos.y;
    let bounds = text.galley.rect.translate(text.pos.to_vec2());
    assert!((bounds.bottom() - baseline - descent).abs() > 0.5, "the fixture separates the line bottom from the font descent");
    let underline = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::LineSegment { points: [a, b], .. }
                if (a.x - bounds.left()).abs() < 1.0 && (b.x - bounds.right()).abs() < 1.0 && (a.y - b.y).abs() < 0.5 =>
            {
                Some(a.y)
            }
            _ => None,
        })
        .expect("hover paints the value underline");
    assert!(descent > 0.0, "the face descends below its baseline");
    assert!((underline - baseline - descent).abs() < 0.5, "underline {underline}, baseline {baseline}, descent {descent}");
}

#[trial]
fn an_inline_field_opens_with_its_value_selected_and_leaves_its_edit_on_enter() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(10.0)));
    let rerun = Rc::new(Cell::new(false));
    let (held, asks) = (value.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).look(FieldLook::Inline).show(ui);
        held.set(now);
        if asks.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the step's frame runs twice");
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the inline field");
    fixture.drag_at(field.center(), Vec2::new(30.0, 0.0)).settle();
    let scrubbed = value.get().expect("a value");
    assert!(scrubbed > 10.0, "a drag scrubs the idle field");
    assert!(fixture.focused_stop().is_none(), "scrubbing does not enter edit");
    let field = fixture.by_label("Size").expect("the scrubbed field");
    fixture.advance(1.0).click(&field).settle();
    fixture.type_text("2+3").settle();
    assert_eq!(value.get(), Some(scrubbed), "typing replaces the selected value without applying the draft");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(5.0), "Enter applies the replacement");
    assert!(fixture.focused_stop().is_none(), "Enter leaves the edit, as a hot number does");
    let field = fixture.by_label("Size").expect("the applied field");
    fixture.advance(1.0).click(&field).settle();
    fixture.type_text("4").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(4.0), "a click back in selects the whole value again, so typing replaces it");
    let field = fixture.by_label("Size").expect("the retyped field");
    fixture.advance(1.0).click(&field).settle();
    rerun.set(true);
    fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE)]);
    assert_eq!(fixture.passes(), 2, "the step's frame ran twice");
    rerun.set(false);
    fixture.settle();
    assert_eq!(value.get(), Some(5.0), "an arrow applies its step immediately");
    fixture.type_text("7").settle();
    assert_eq!(value.get(), Some(5.0), "a typed number waits for Enter");
    fixture.type_text("+1").settle();
    assert_eq!(value.get(), Some(5.0), "the typed sum waits for Enter");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(8.0), "typing replaced the selected stepped value");
}

/// An inline field in a window in the background that a host drives (a control channel) has the focus only on the
/// frames that carry the input: Left moves the caret from the end of the clicked value instead of stepping it, Backspace
/// takes the digit before the caret, nothing applies before Enter, and a click still selects the whole value.
#[trial]
fn an_inline_field_in_a_background_window_keeps_its_caret_keys_and_selection_between_inputs() {
    use craft_ui::testing::{Fixture, pointer};
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(125.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).look(FieldLook::Inline).fixed_decimals(0).show(ui);
        held.set(now);
    });
    fixture.settle();
    let background = |fixture: &mut Fixture| {
        fixture.frame(vec![pointer::window_blurred()]);
        fixture.idle(4);
        fixture.frame(vec![Event::WindowFocused(true)]);
    };
    let field = fixture.by_label("Size").expect("the inline field");
    fixture.click(&field);
    background(&mut fixture);
    for key in [Key::ArrowLeft, Key::ArrowLeft, Key::Backspace] {
        fixture.key(key, Modifiers::NONE);
        background(&mut fixture);
        assert_eq!(value.get(), Some(125.0), "nothing applies before Enter ({key:?})");
    }
    fixture.type_text("7");
    background(&mut fixture);
    assert_eq!(value.get(), Some(125.0), "the typed digit waits for Enter");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(725.0), "125 with its first digit replaced");

    // An inline field leaves its edit on Enter, so the next click starts one.
    let field = fixture.by_label("Size").expect("the edited field");
    fixture.advance(1.0).click(&field);
    background(&mut fixture);
    fixture.type_text("7");
    background(&mut fixture);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(7.0), "the click selected the whole value, so typing replaced it");
}

/// A drag on the popup slider of a field whose app applies each update, as the Layers panel's Opacity does, runs each
/// drag frame once: an edit of a given value reruns the frame only when something read it earlier in the frame.
#[trial]
fn a_popup_slider_drag_on_a_given_value_runs_one_pass_a_frame() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::moved;
    let model = std::rc::Rc::new(Cell::new(50.0));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let out = NumberField::new("Opacity", Bind::given(Some(host.get()))).range(0.0..=100.0).popup_slider(0.0..=100.0).show(ui);
        if let Some(value) = out.edit.events.value().copied().flatten() {
            host.set(value);
        }
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(10.0, 0.0));
    fixture.settle();
    let before = model.get();
    let mut passes = Vec::new();
    for step in 1..=6 {
        fixture.frame(vec![moved(chevron + Vec2::new(10.0 + 5.0 * step as f32, 0.0))]);
        passes.push(fixture.passes());
    }
    assert!(model.get() > before, "the drag moved the app's value");
    assert!(passes.iter().all(|&n| n == 1), "slider drag frames ran {passes:?} passes");
}

#[trial]
fn a_whole_only_popup_slider_drags_in_whole_units_without_a_step() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::moved;

    for whole_only in [true, false] {
        let model = std::rc::Rc::new(Cell::new(50.0));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let field = NumberField::new("Opacity", Bind::given(Some(host.get()))).range(0.0..=100.0).popup_slider(0.0..=100.0);
            let field = field.whole_only(whole_only);
            if let Some(value) = field.show(ui).edit.events.value().copied().flatten() {
                host.set(value);
            }
        });
        fixture.settle();
        let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
        fixture.drag_hold_at(chevron, Vec2::new(10.0, 0.0)).settle();
        let before = model.get();
        let mut fractional = false;
        for shift in [15.3, 20.7, 25.4, 31.2, 37.8] {
            fixture.frame(vec![moved(chevron + Vec2::new(shift, 0.0))]);
            fractional |= model.get().fract() != 0.0;
        }
        assert!(model.get() > before, "the pointer moved the slider");
        assert_eq!(fractional, !whole_only, "dragging on the chevron uses the same precision as the popup");
        fixture.release_at(chevron + Vec2::new(37.8, 0.0)).settle();

        fixture.click_at(chevron).settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the click opened the popup");
        let before = model.get();
        let mut fractional = false;
        for share in [0.23, 0.31, 0.41] {
            fixture.click_at(egui::pos2(slider.rect.left() + share * slider.rect.width(), slider.rect.center().y)).settle();
            fractional |= model.get().fract() != 0.0;
        }
        assert_ne!(model.get(), before, "clicking the track moved the slider");
        assert_eq!(fractional, !whole_only, "clicking the popup track follows the field's whole-number policy");
    }
}

#[trial]
fn a_whole_popup_length_steps_by_whole_shown_units_with_or_without_a_valid_step() {
    use craft_ui::runtime::env::LengthUnits;

    let lengths = LengthUnits::new(UnitKind::Points, UnitKind::Inches, 72.0);
    for (step, expected) in [(None, 216.0), (Some(1.5), 216.0), (Some(2.0), 288.0)] {
        let model = std::rc::Rc::new(RefCell::new(Some(144.0)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut held = host.borrow_mut();
            let mut field =
                NumberField::length("Depth", Bind::bound(&mut *held), lengths).range(0.0..=720.0).popup_slider(0.0..=720.0).whole_only(true);
            if let Some(step) = step {
                field = field.step(step);
            }
            field.show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Depth").expect("the length field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(*model.borrow(), Some(expected), "ArrowUp, step {step:?}");
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(*model.borrow(), Some(144.0), "ArrowDown, step {step:?}");
    }
}

#[trial]
fn a_whole_popup_field_can_opt_into_keeping_decimal_keyboard_steps() {
    for (keeps, expected) in [(true, 3.5), (false, 3.0)] {
        let model = std::rc::Rc::new(RefCell::new(Some(2.5)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut held = host.borrow_mut();
            let field = NumberField::new("Depth", Bind::bound(&mut *held)).range(0.0..=10.0).popup_slider(0.0..=10.0).step(1.0).whole_only(true);
            let field = if keeps { field.step_keeps_decimals() } else { field };
            field.show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Depth").expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(*model.borrow(), Some(expected), "keep decimals={keeps}");
    }
}

#[trial]
fn a_whole_only_popup_field_moves_by_whole_units_with_alt_wheel() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::{moved, wheel_lines};

    for whole_only in [true, false] {
        let model = std::rc::Rc::new(Cell::new(2.0));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let field = NumberField::new("Depth", Bind::given(Some(host.get()))).range(0.0..=5.0).popup_slider(0.0..=5.0);
            if let Some(value) = field.step(1.0).whole_only(whole_only).show(ui).edit.events.value().copied().flatten() {
                host.set(value);
            }
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the field");
        fixture.click(&field).settle();
        let mut wheel = wheel_lines(1.0);
        if let egui::Event::MouseWheel { modifiers, .. } = &mut wheel {
            *modifiers = Modifiers::ALT;
        }
        fixture.hold(Modifiers::ALT).frame(vec![moved(field.center()), wheel]).advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        let delta = model.get() - 2.0;
        if whole_only {
            assert_eq!(delta, 1.0, "Alt+wheel steps by a whole unit");
        } else {
            assert!(delta > 0.0 && delta < 1.0, "Alt+wheel retains fine stepping: {delta}");
        }
    }
}

#[trial]
fn whole_popup_wheel_uses_whole_steps_unless_preserving_decimals() {
    use craft_ui::testing::pointer::{moved, wheel_lines};

    for (whole, whole_steps, keeps, step, start, modifiers, expected) in [
        (true, false, false, 0.1, 2.0, Modifiers::NONE, 3.0),
        (true, false, false, 0.1, 2.0, Modifiers::SHIFT, 12.0),
        (true, true, false, 0.1, 2.0, Modifiers::NONE, 3.0),
        (true, false, false, 2.0, 2.0, Modifiers::NONE, 4.0),
        (false, false, false, 0.1, 2.0, Modifiers::NONE, 2.1),
        (true, true, true, 1.0, 2.5, Modifiers::NONE, 3.5),
    ] {
        let model = std::rc::Rc::new(RefCell::new(Some(start)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut held = host.borrow_mut();
            let field = NumberField::new("Depth", Bind::bound(&mut *held)).range(0.0..=20.0).popup_slider(0.0..=20.0).step(step).whole_only(whole);
            let field = if whole_steps { field.whole_steps() } else { field };
            let field = if keeps { field.step_keeps_decimals() } else { field };
            field.show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Depth").expect("the field");
        fixture.click(&field).settle();
        let mut wheel = wheel_lines(1.0);
        if let egui::Event::MouseWheel { modifiers: event_modifiers, .. } = &mut wheel {
            *event_modifiers = modifiers;
        }
        fixture.hold(modifiers).frame(vec![moved(field.center()), wheel]).advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        assert_eq!(*model.borrow(), Some(expected), "whole={whole}, whole_steps={whole_steps}, keeps={keeps}, step={step}, {modifiers:?}");
    }
}

/// A whole-only popup steps by a whole step of its own, so a fractional field step must not scale the arrow step.
#[trial]
fn a_whole_popup_adds_the_arrow_step_over_a_fractional_field_step() {
    let model = std::rc::Rc::new(RefCell::new(Some(10.0)));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = host.borrow_mut();
        let field = NumberField::new("Depth", Bind::bound(&mut *held)).range(0.0..=20.0).popup_slider(0.0..=20.0);
        field.step(0.5).arrow_step(2.0).whole_only(true).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Depth").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*model.borrow(), Some(12.0));
}

#[trial]
fn a_custom_stepper_keeps_fractional_wheel_steps_in_a_whole_popup() {
    use craft_ui::testing::pointer::{moved, wheel_lines};

    for by_wheel in [false, true] {
        let model = std::rc::Rc::new(RefCell::new(Some(2.0)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut held = host.borrow_mut();
            NumberField::new("Depth", Bind::bound(&mut *held))
                .range(0.0..=10.0)
                .popup_slider(0.0..=10.0)
                .stepper(|from, direction, scale| from + 0.25 * f64::from(direction) * scale)
                .whole_only(true)
                .show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Depth").expect("the field");
        fixture.click(&field).settle();
        if by_wheel {
            fixture.frame(vec![moved(field.center()), wheel_lines(1.0)]).advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        } else {
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        }
        assert_eq!(*model.borrow(), Some(2.25), "custom stepping by wheel={by_wheel}");
    }
}

#[trial]
fn a_whole_popup_chevron_drag_honors_the_fields_fractional_bounds() {
    use craft_ui::contract::Role;

    let model = std::rc::Rc::new(RefCell::new(Some(2.0)));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = host.borrow_mut();
        NumberField::new("Depth", Bind::bound(&mut *held)).range(1.5..=4.5).popup_slider(0.0..=10.0).whole_only(true).show(ui);
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_at(chevron, Vec2::new(29.0, 0.0)).settle();
    assert_eq!(*model.borrow(), Some(2.0), "a short drag uses the narrower two-unit slider span");
    fixture.drag_at(chevron, Vec2::new(500.0, 0.0)).settle();
    assert_eq!(*model.borrow(), Some(4.0), "the chevron stops at the last whole value in the field");
}

#[trial]
fn whole_length_popup_slider_and_scrub_reach_a_converted_endpoint() {
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::LengthUnits;

    let lengths = LengthUnits::new(UnitKind::Centimetres, UnitKind::Inches, 72.0);
    let model = std::rc::Rc::new(Cell::new(0.0));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let field = NumberField::length("Depth", Bind::given(Some(host.get())), lengths).range(0.0..=25.4).popup_slider(0.0..=25.4);
        if let Some(value) = field.whole_only(true).show(ui).edit.events.value().copied().flatten() {
            host.set(value);
        }
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_at(chevron, Vec2::new(500.0, 0.0)).settle();
    assert!((model.get() - 25.4).abs() < 1e-9, "the scrub reaches ten inches: {}", model.get());

    model.set(0.0);
    fixture.settle().click_at(chevron).settle();
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().expect("the click opened the popup");
    fixture.click_at(egui::pos2(slider.rect.right() - 1.0, slider.rect.center().y)).settle();
    assert!((model.get() - 25.4).abs() < 1e-9, "the popup slider reaches ten inches: {}", model.get());
}

#[trial]
fn a_reversed_fractional_popup_slider_decreases_when_dragged_right() {
    use craft_ui::contract::Role;
    let story = craft_ui::testing::Story::new("reversed_popup_slider", |ui, data| {
        let (min, max) = (0.0, 100.0);
        NumberField::new("Opacity", data.bind("value", Some(50.0))).range(min..=max).popup_slider(max..=min).show(ui).into()
    });
    let mut fixture = craft_ui::testing::Fixture::story(&story);
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_at(chevron, Vec2::new(30.0, 0.0)).settle();
    assert!(fixture.data().value("value", Some(50.0)).is_some_and(|value| value < 50.0));
}

/// The wheel over a field's open presets list scrolls the list, though the field keeps focus after Enter: the focused
/// field's share of the wheel stops at a popup opened above it.
#[trial]
fn the_wheel_over_an_open_presets_list_scrolls_the_list_while_the_field_keeps_focus() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let value = std::rc::Rc::new(Cell::new(Some(START)));
    let held = value.clone();
    let presets: Vec<Entry<NumberPick>> = (1..=60).map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n} px"))).collect();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("500").key(Key::Enter, Modifiers::NONE).settle();
    let focus = fixture.focused_stop();
    assert!(focus.is_some(), "the field keeps focus after Enter");
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the presets chevron").center();
    fixture.click_at(chevron).settle();
    assert_eq!(fixture.focused_stop(), focus, "opening the list leaves focus on the field");
    let first_row = |fixture: &Fixture| fixture.by_label("1 px").map(|row| row.rect);
    let before = first_row(&fixture).expect("the list is open");
    let committed = value.get();
    fixture.frame(vec![moved(before.center())]);
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(-1.0)]);
    }
    fixture.settle();
    assert!(first_row(&fixture).is_none_or(|row| row.top() < before.top()), "the list scrolled");
    assert_eq!(value.get(), committed, "the field's value stays");
}

/// Alt+Down opens a field's presets for the keyboard, Enter picks the one the lead is on and the field keeps focus,
/// and Escape closes the list again with the draft and the focus left as they were.
#[trial]
fn alt_down_opens_the_presets_enter_picks_without_the_dialog_and_escape_returns() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(START)));
    let picked: Rc<Cell<Option<NumberPick>>> = Rc::default();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (held, pick, seen) = (value.clone(), picked.clone(), id.clone());
    let presets = vec![Entry::new(NumberPick::Number(12.0), "12 px"), Entry::new(NumberPick::Number(24.0), "24 px")];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
        seen.set(out.response.id);
        if out.preset.is_some() {
            pick.set(out.preset);
        }
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let focus = fixture.focused_stop();
    assert!(focus.is_some(), "Tab puts the field in focus");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(matches!(picked.take(), Some(NumberPick::Number(n)) if n == 12.0), "Enter picks the first preset, the lead of an unchosen list");
    assert!(fixture.by_label("12 px").is_none(), "and closes the list");
    assert_eq!(fixture.focused_stop(), focus, "the field has the focus again");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets over a draft");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("12 px").is_none(), "Escape closes the list");
    assert!(picked.take().is_none(), "and picks nothing");
    assert_eq!(fixture.tree().value(id.get()), Some("5"), "the draft stays in the field");
    assert_eq!(fixture.focused_stop(), focus, "and the field keeps the focus");
}

/// A disabled preset cannot be picked from the keyboard: Down from the lead passes over it, and Enter never picks it.
#[trial]
fn the_keyboard_cannot_pick_a_disabled_preset() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(24.0)));
    let picked: Rc<RefCell<Vec<NumberPick>>> = Rc::default();
    let (held, pick) = (value.clone(), picked.clone());
    let presets = vec![
        Entry::new(NumberPick::Number(24.0), "24 px"),
        Entry::new(NumberPick::Number(12.0), "12 px").enabled(false),
        Entry::new(NumberPick::Number(36.0), "36 px"),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
        pick.borrow_mut().extend(out.preset);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(fixture.focused_stop().is_some(), "Tab puts the field in focus");

    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets, the lead on the held 24 px");
    fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    let picks = picked.borrow().clone();
    assert!(!picks.iter().any(|pick| matches!(pick, NumberPick::Number(n) if *n == 12.0)), "the disabled 12 px is never picked: {picks:?}");
    assert_ne!(value.get(), Some(12.0), "the field never takes the disabled preset's value");
    assert!(picks.iter().any(|pick| matches!(pick, NumberPick::Number(n) if *n == 36.0)), "Down reaches the next enabled preset, 36 px: {picks:?}");
}

/// A held value that is a disabled preset gives the list no lead on it: the list opens on an enabled row, and Enter picks it.
#[trial]
fn a_held_disabled_preset_does_not_take_the_lead() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(Some(12.0)));
    let picked: Rc<RefCell<Vec<NumberPick>>> = Rc::default();
    let (held, pick) = (value.clone(), picked.clone());
    let presets = vec![
        Entry::new(NumberPick::Number(24.0), "24 px"),
        Entry::new(NumberPick::Number(12.0), "12 px").enabled(false),
        Entry::new(NumberPick::Number(36.0), "36 px"),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).show(ui);
        held.set(now);
        pick.borrow_mut().extend(out.preset);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_label("12 px").is_some(), "Alt+Down opens the presets");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let picks = picked.borrow().clone();
    assert!(fixture.by_label("12 px").is_none(), "Enter closes the list, as the lead is on an enabled row: {picks:?}");
    assert!(picks.iter().any(|pick| matches!(pick, NumberPick::Number(n) if *n == 24.0)), "Enter picks the first enabled preset, 24 px: {picks:?}");
    assert!(!picks.iter().any(|pick| matches!(pick, NumberPick::Number(n) if *n == 12.0)), "the disabled 12 px is never picked: {picks:?}");
}

/// Preset hover neither changes the field nor reports an edit. Cancellation and activation end it once.
#[trial]
fn preset_hover_is_reversible_and_does_not_edit_the_number() {
    use craft_behavior::Preview;
    use craft_ui::contract::{Role, Validity};
    use craft_ui::display::Text;
    use craft_ui::runtime::env::Message;
    use craft_ui::runtime::frame::take_output;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let visible = Rc::new(Cell::new(true));
    let enabled = Rc::new(Cell::new(true));
    let read_only = Rc::new(Cell::new(false));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let value = Rc::new(Cell::new(Some(START)));
    let owner = Rc::new(Cell::new(None));
    let (shown, opted_in, locked, log, held, id) =
        (visible.clone(), enabled.clone(), read_only.clone(), reports.clone(), value.clone(), owner.clone());
    let small = NumberPick::Number(12.0);
    let largest = 18.0;
    let accepted = 16.0;
    let refused = 15.0;
    let raw_large = NumberPick::Number(24.0);
    let presets = [
        Entry::new(small, "Small preset"),
        Entry::new(NumberPick::Number(14.0), "Unavailable preset").enabled(false),
        Entry::new(NumberPick::Number(refused), "Refused preset"),
        Entry::new(raw_large, "Large preset"),
    ];
    let mut fixture = Fixture::new(move |ui| {
        if shown.get() {
            let mut now = held.get();
            let binding = Bind::bound(&mut now).check_with((largest, accepted, refused), |&(cap, fixed, refused), &value| {
                if value == Some(cap) {
                    Validity::Fix(Some(fixed))
                } else if value == Some(refused) {
                    Validity::Refuse(Message::new("Refused preset"))
                } else {
                    Validity::Ok
                }
            });
            let out = NumberField::new("Size", binding)
                .range(1.0..=largest)
                .presets(&presets)
                .preview_presets(opted_in.get())
                .read_only(locked.get())
                .show(ui);
            held.set(now);
            id.set(Some(out.response.id));
            if out.preset_preview != Preview::Unchanged || out.preset.is_some() || !out.edit.events.is_empty() {
                log.borrow_mut().push((out.preset_preview, out.preset, out.edit.events.len()));
            }
        }
        Text::new("Outside the field").show(ui);
    });
    fixture.room(Vec2::new(500.0, 500.0)).settle();
    let open = |fixture: &mut Fixture| {
        let chevron = fixture.by_role(Role::BUTTON).first().expect("the presets chevron").center();
        fixture.click_at(chevron).settle();
    };
    let hover = |fixture: &mut Fixture, label| {
        let row = fixture.by_label(label).expect("the target is visible").center();
        fixture.frame(vec![Event::PointerMoved(row)]).settle();
    };
    let take = || std::mem::take(&mut *reports.borrow_mut());
    let outside = fixture.ctx().content_rect().center();
    open(&mut fixture);
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    hover(&mut fixture, "Unavailable preset");
    assert_eq!(take(), [(Preview::Ended, None, 0)], "a disabled row cannot preview");
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)], "re-entering the row previews it again");
    hover(&mut fixture, "Refused preset");
    assert_eq!(take(), [(Preview::Ended, None, 0)], "the binding's check can refuse the hovered value");
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    fixture.frame(vec![Event::PointerMoved(outside)]).settle();
    assert_eq!(take(), [(Preview::Ended, None, 0)], "leaving the popup ends the preview even before it closes");
    hover(&mut fixture, "Large preset");
    let corrected = NumberPick::Number(accepted);
    assert_eq!(take(), [(Preview::Shows(corrected), None, 0)]);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(take(), [(Preview::Ended, None, 0)]);
    assert_eq!(value.get(), Some(START));

    open(&mut fixture);
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    fixture.click_at(outside).settle();
    assert_eq!(take(), [(Preview::Ended, None, 0)], "a dismissal reports no edit");

    open(&mut fixture);
    hover(&mut fixture, "Large preset");
    assert_eq!(take(), [(Preview::Shows(corrected), None, 0)]);
    let row = fixture.by_label("Large preset").expect("the row to commit");
    fixture.click(&row).settle();
    assert_eq!(take(), [(Preview::Ended, Some(raw_large), 1)], "the chosen preset commits once");
    assert_eq!(value.get(), Some(accepted), "activation writes the same value the preview reported");
    assert!(take_output(fixture.ctx()).ended_previews.is_empty(), "an explicit end disarms the removal watch");

    open(&mut fixture);
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    read_only.set(true);
    fixture.settle();
    assert_eq!(take(), [(Preview::Ended, None, 0)], "a read-only field ends its existing preview");
    read_only.set(false);
    if fixture.by_label("Small preset").is_none() {
        open(&mut fixture);
    }
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    enabled.set(false);
    fixture.settle();
    assert_eq!(take(), [(Preview::Ended, None, 0)], "a reused field can turn off hover preview");
    hover(&mut fixture, "Large preset");
    assert!(take().is_empty(), "without preview the rows only act on picks");
    enabled.set(true);
    hover(&mut fixture, "Small preset");
    assert_eq!(take(), [(Preview::Shows(small), None, 0)]);
    visible.set(false);
    fixture.settle();
    fixture.advance(1.0);
    fixture.idle(3);
    let ended = take_output(fixture.ctx()).ended_previews;
    assert_eq!(ended.iter().filter(|ended| Some(**ended) == owner.get()).count(), 1, "eviction ends the field's preview once: {ended:?}");
}

/// A percent field shows one decimal and its sign right after the number ("100.0%"), not the sign apart at the end of
/// the field.
#[trial]
fn a_percent_field_reads_one_decimal_then_the_sign() {
    let mut fixture = craft_ui::testing::Fixture::new(|ui| {
        NumberField::new("Scale", Bind::bound(&mut Some(100.0f64))).unit_kind(UnitKind::Percent).range(1.0..=1000.0).show(ui);
    });
    fixture.settle();
    let painted = |text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
    let number = painted("100.0")
        .unwrap_or_else(|| panic!("the value shows one decimal: {:?}", fixture.texts().iter().map(|r| r.text.clone()).collect::<Vec<_>>()));
    let sign = painted("%").unwrap_or_else(|| panic!("the field shows the sign"));
    assert!(sign.min.x - number.max.x <= 5.0, "the sign follows the number closely: {number:?} {sign:?}");
}

/// The number a slider field paints, and the field's and slider's targets.
fn slider_number(fixture: &craft_ui::testing::Fixture) -> (String, craft_ui::testing::Target, craft_ui::testing::Target) {
    use craft_ui::runtime::access::Role;
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().unwrap_or_else(|| panic!("the slider field shows its number field"));
    let slider = fixture.by_role(Role::SLIDER).into_iter().next().unwrap_or_else(|| panic!("the slider field shows its slider"));
    let texts = fixture.texts();
    let number = texts.iter().find(|run| field.rect.contains(run.rect.center()) && run.text.starts_with(|c: char| c.is_ascii_digit()));
    let number = number.unwrap_or_else(|| panic!("the field shows its value: {:?}", texts.iter().map(|r| r.text.to_string()).collect::<Vec<_>>()));
    (number.text.to_string(), field, slider)
}

/// A slider field over a percent shows its percent look by default, at most one decimal: with a step of a hundredth
/// it shows "66.7" over 66.7, and with `field_decimals(FieldDecimals::Step)` the two decimals its step needs, "66.70".
/// With a step of 1 it shows "67", and a drag and a typed value land on whole steps.
#[trial]
fn a_slider_fields_step_decimals_win_over_the_percent_look_and_keep_the_snap() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let shown = |step: f64, decimals: FieldDecimals| {
        let value = Rc::new(Cell::new(66.7_f64));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Saturation", Bind::bound(&mut now), 0.0..=100.0)
                .step(step)
                .unit_kind(UnitKind::Percent)
                .field_decimals(decimals)
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        (fixture, value)
    };
    // The percent look shows the decimals the field commits, up to one: a step of 1 commits none, so the look alone
    // already reads "67" there. A step of a hundredth commits two, past the look's one: that is where the step's
    // decimals have to win over the look.
    let (look, _) = shown(0.01, FieldDecimals::Look);
    assert_eq!(slider_number(&look).0, "66.7", "by default a percent keeps the look's one decimal");
    let (fine, _) = shown(0.01, FieldDecimals::Step);
    assert_eq!(slider_number(&fine).0, "66.70", "the step's two decimals win over the percent look");

    let (mut fixture, value) = shown(1.0, FieldDecimals::Step);
    let (number, field, slider) = slider_number(&fixture);
    assert_eq!(number, "67", "a step of 1 shows whole numbers");

    fixture.drag_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.3, 0.0), Vec2::new(slider.rect.width() * 0.137, 0.0));
    fixture.settle();
    let dragged = value.get();
    assert!((dragged - 66.7).abs() > 0.5, "the drag moved the value: {dragged}");
    assert_eq!(dragged, dragged.round(), "a drag lands on a whole step");
    assert_eq!(slider_number(&fixture).0, format!("{dragged}"), "and the field shows it whole");

    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("40.4");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), 40.0, "a typed value snaps to the step");
}

/// A slider field whose number field shows fewer decimals than its step needs still scrubs by the step: over a step of
/// a hundredth, with `FieldDecimals::Fixed(0)` the field shows "50" and a 40-point drag on it moves the value by 0.4,
/// not by nothing.
#[trial]
fn a_slider_fields_scrub_keeps_the_steps_decimals_where_the_field_shows_fewer() {
    use craft_ui::form::{FieldDecimals, SliderField};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(Cell::new(50.0_f64));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        SliderField::new("Saturation", Bind::bound(&mut now), 0.0..=100.0).step(0.01).field_decimals(FieldDecimals::Fixed(0)).show(ui);
        held.set(now);
    });
    fixture.settle();
    let (number, field, _) = slider_number(&fixture);
    assert_eq!(number, "50", "the field shows whole numbers over a step of a hundredth");
    fixture.drag_at(field.center(), Vec2::new(-40.0, 0.0));
    fixture.settle();
    let dragged = value.get();
    assert!((dragged - 49.6).abs() < 1e-9, "a 40-point drag on the field moves the value by 40 hundredths: {dragged}");
    assert_ne!(dragged, dragged.round(), "the value keeps the step's hundredth, not a whole number");
}

/// A per-point drag rate changes the distance, not the written precision of the field's value.
#[trial]
fn a_slider_fields_scrub_rate_does_not_set_its_value_precision() {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::form::SliderField;
    use craft_ui::testing::Fixture;
    use craft_ui::value_drag::{DragModifier, DragModifiers};
    use std::rc::Rc;

    let drag = |modifiers: Modifiers, distance: f32| {
        let value = Rc::new(Cell::new(0.0_f64));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            SliderField::new("Exposure", Bind::bound(&mut now), -5.0..=5.0)
                .step(0.01)
                .number_codec(NumberCodec::new(Reader::new(), 2))
                .scrub_step(10.0 / 257.0)
                .pointer_modifiers(DragModifiers::new(Some(DragModifier::Shift), None))
                .show(ui);
            held.set(now);
        });
        fixture.settle();
        let (_, field, _) = slider_number(&fixture);
        fixture.hold(modifiers).drag_at(field.center(), Vec2::new(distance, 0.0)).settle();
        value.get()
    };
    let plain = drag(Modifiers::NONE, 40.0);
    let fine = drag(Modifiers::SHIFT, 40.0);
    assert!((plain - 1.56).abs() < 1e-9, "the per-point rate moves the plain drag to 1.56: {plain}");
    assert!((fine - 0.16).abs() < 1e-9, "Shift uses a tenth of the rate, rounded to the field's hundredths: {fine}");
    assert_eq!(drag(Modifiers::NONE, -250.0), -5.0, "the drag still clamps at the range end");
}

/// A percent field whose committed values carry no decimals (`commit_decimals(0)`, a paint bar's Opacity) shows none,
/// "10%"; one that sets no decimals of its own keeps the one-decimal look, "10.0%".
#[trial]
fn a_percent_field_shows_the_decimals_its_caller_commits() {
    let shown = |commit: Option<usize>| {
        let mut value = Some(10.0f64);
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let field = NumberField::new("Opacity", Bind::bound(&mut value)).unit_kind(UnitKind::Percent).range(0.0..=100.0);
            let _ = match commit {
                Some(decimals) => field.commit_decimals(decimals).show(ui),
                None => field.show(ui),
            };
        });
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    };
    let whole = shown(Some(0));
    assert!(whole.iter().any(|text| text == "10") && !whole.iter().any(|text| text == "10.0"), "commit_decimals(0) shows 10%: {whole:?}");
    let default = shown(None);
    assert!(default.iter().any(|text| text == "10.0"), "with no decimals set the field shows 10.0%: {default:?}");
}

/// A floor label is displayed at rest while editing still uses and commits the numeric value.
#[trial]
fn floor_text_keeps_the_underlying_number_editable() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(-96.0_f64));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        NumberField::named("Level", Bind::bound(&mut *value)).range(-96.0..=15.0).floor_text("floor").show(ui);
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text.contains("floor")), "the floor is shown");
    let field = fixture.by_label("Level").expect("level field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("-12").key(Key::Enter, Modifiers::NONE).settle();
    assert!(*value.borrow() > -96.0, "typing commits a number above the floor");
    assert!(!fixture.texts().iter().any(|text| text.text.contains("floor")), "the floor label leaves when the value rises");
}

/// How many times Enter in a focused number field, after a typed 12, reached the scope's default action, and the value
/// it committed, under the root's `NumberEnter`; how many times a second Enter there, with no edit under way, did; and
/// how many times Enter in a plain text field beside it did.
fn enter_reaches_the_default(enter: craft_ui::text::NumberEnter) -> (u32, Option<f64>, u32, u32) {
    use craft_ui::text::TextField;
    let value = std::rc::Rc::new(RefCell::new(Some(START)));
    let defaults = std::rc::Rc::new(Cell::new(0u32));
    let (held, seen) = (value.clone(), defaults.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let shown = *held.borrow();
        if let Some(typed) = NumberField::new("Number", Bind::given(shown)).id_salt("number").show(ui).value().copied() {
            *held.borrow_mut() = typed;
        }
        TextField::new("Name", Bind::given(String::from("a"))).id_salt("name").show(ui);
        if craft_ui::testing::focus::take_submit(ui.ctx()) {
            seen.set(seen.get() + 1);
        }
    });
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.values.set(enter);
    fixture.root(root).settle();
    let number = fixture.by_label("Number").expect("the number field");
    fixture.click(&number).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    let from_number = defaults.get();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let again = defaults.get() - from_number;
    let name = fixture.by_label("Name").expect("the text field");
    fixture.click(&name).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let committed = *value.borrow();
    (from_number, committed, again, defaults.get() - from_number - again)
}

/// board-q151: with the root's `NumberEnter::Commits` (an app whose windows never close on Enter), Enter in a focused
/// number field commits the typed value and never reaches the scope's default action; by default it goes on to it.
/// Under `NumberEnter::EndsEdit` (LoopCraft q238: production's fields gave up their edit on Enter) the Enter that
/// commits is the field's and the next one reaches the default action. Enter in a plain text field reaches it always.
#[trial]
fn the_roots_number_enter_decides_whether_a_number_fields_enter_reaches_the_default_action() {
    use craft_ui::text::NumberEnter;
    let (number, committed, again, text) = enter_reaches_the_default(NumberEnter::Commits);
    assert_eq!((number, committed, again), (0, Some(12.0), 0), "Commits: Enter commits 12 and leaves the default action alone");
    assert!(text > 0, "Commits: Enter in a plain text field still reaches the default action");
    let (number, committed, again, text) = enter_reaches_the_default(NumberEnter::DefaultAction);
    assert!(number > 0 && committed == Some(12.0), "by default Enter commits and goes on to the default action: {number} {committed:?}");
    assert!(again > 0 && text > 0, "by default every Enter reaches the default action");
    let (number, committed, again, text) = enter_reaches_the_default(NumberEnter::EndsEdit);
    assert_eq!((number, committed), (0, Some(12.0)), "EndsEdit: the Enter that commits 12 is the field's");
    assert!(again > 0, "EndsEdit: an Enter with no edit under way reaches the default action");
    assert!(text > 0, "EndsEdit: Enter in a plain text field reaches the default action");
}

#[trial]
fn changing_a_number_fields_edit_target_clears_the_old_draft_with_equal_values() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for expression in ["10+", "9+9"] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_target, shown_values, shown_id) = (target.clone(), values.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            shown_id.set(out.response.id);
            model.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(expression).settle();
        assert!(fixture.texts().iter().any(|text| text.text == expression));
        assert_eq!(values[0].get(), Some(START));

        let stable = id.get();
        target.set(1);
        fixture.settle();
        assert_eq!(id.get(), stable);
        assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == stable));
        assert!(!fixture.texts().iter().any(|text| text.text == expression));
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)));

        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)));
    }
}

/// A side-label scrub stays canceled under its press when the edit target changes to one with the same given value.
#[trial]
fn changing_a_number_fields_edit_target_keeps_its_caption_scrub_canceled_until_release() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label is shown");
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0));
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the caption scrubs the first target");
    events.borrow_mut().clear();

    target.set(1);
    fixture.settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the target change cancels the scrub");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. } | EditEvent::Commit { .. })),
        "the target change proposes and commits nothing"
    );
    events.borrow_mut().clear();
    let end = label + Vec2::new(80.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(end)]).settle();
    assert!(events.borrow().is_empty(), "further movement emits nothing");
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the release emits nothing");

    fixture.drag_at(label, Vec2::new(40.0, 0.0));
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a new press can scrub the new target");
}

/// A held caption press stays blocked as its arena moves before and after a target switch.
#[trial]
fn a_remapped_caption_press_cannot_scrub_a_new_edit_target() {
    use craft_behavior::{CanvasTransform, EditEvent};
    use craft_ui::contract::{ContainerProps, Role};
    use craft_ui::testing::Fixture;
    use craft_ui_test_kit::body::Slab;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let offset = Rc::new(Cell::new(Vec2::new(18.0, 7.0)));
    let to_screen = Rc::new(Cell::new(egui::emath::TSTransform::IDENTITY));
    let shown_to_screen = to_screen.clone();
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_offset, shown_events) = (target.clone(), offset.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let props = ContainerProps::new().arena(true).transform(CanvasTransform::new(0.75, shown_offset.get()));
        Slab::new(props).id_salt("canvas").show(ui, |ui, _| {
            shown_to_screen.set(ui.ctx().layer_transform_to_global(ui.layer_id()).unwrap_or(egui::emath::TSTransform::IDENTITY));
            Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let out =
                    NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
                shown_events.borrow_mut().extend(out.edit.events);
            });
        });
    });
    fixture.settle();
    let mut label = fixture.by_role(Role::LABEL).first().cloned().expect("the transformed side label is shown");
    // Access node bounds are local to the body layer; pointer input uses screen coordinates.
    label.rect = to_screen.get() * label.rect;
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "the held caption press has not started a scrub");

    offset.set(Vec2::new(28.0, 7.0));
    target.set(1);
    fixture.frame(Vec::new()).settle();
    assert!(events.borrow().is_empty(), "switching targets under the held caption emits nothing");
    // Move the arena again so retaining the blocked press also compares remapped coordinates.
    offset.set(Vec2::new(38.0, 7.0));
    fixture.frame(Vec::new()).settle();
    let end = label.center() + Vec2::new(80.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(end)]).settle();
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the remapped carried caption press emits no scrub events on the new target");

    let label = fixture.by_role(Role::LABEL).first().map(|label| label.center()).expect("the moved side label is shown");
    fixture.drag_at(to_screen.get() * label, Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh caption press scrubs the new target");
}

/// A slider-chevron drag stays canceled through release after its edit target changes.
#[trial]
fn changing_a_number_fields_edit_target_blocks_its_slider_chevron_scrub_until_release() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for read_only_on_switch in [false, true] {
        let target = Rc::new(Cell::new(0));
        let read_only = Rc::new(Cell::new(false));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, shown_read_only, shown_values, shown_events) = (target.clone(), read_only.clone(), values.clone(), events.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let mut value = shown_values[current].get();
            let out = NumberField::new("Size", Bind::bound(&mut value))
                .id_salt("size")
                .edit_target(current)
                .range(0.0..=100.0)
                .popup_slider(0.0..=100.0)
                .read_only(shown_read_only.get())
                .show(ui);
            shown_values[current].set(value);
            shown_events.borrow_mut().extend(out.edit.events);
        });
        fixture.settle();
        let chevron = fixture.by_role(Role::BUTTON).first().expect("the slider chevron").center();
        fixture.drag_hold_at(chevron, Vec2::new(20.0, 0.0)).settle();
        assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the chevron scrubs the old target");
        assert_ne!(values[0].get(), Some(START), "the old binding receives the chevron drag");
        events.borrow_mut().clear();

        // Match the last proposal so value resolution cannot cancel for a changed host value and mark the gesture
        // dead before the edit-target switch handles the carried part press.
        let next_value = values[0].get();
        values[1].set(next_value);
        target.set(1);
        read_only.set(read_only_on_switch);
        fixture.frame(Vec::new()).settle();
        assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the target change cancels the chevron scrub");
        assert!(
            !events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Commit { .. })),
            "the target change emits no Begin, Update, or Commit for the carried chevron press"
        );
        read_only.set(false);
        for step in 1..=4 {
            fixture.frame(vec![Event::PointerMoved(chevron + Vec2::new(20.0 + 5.0 * step as f32, 0.0))]).settle();
        }
        fixture.release_at(chevron + Vec2::new(40.0, 0.0)).settle();
        assert_eq!(values[1].get(), next_value, "the carried chevron drag leaves the new binding unchanged");
        assert!(
            !events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Commit { .. })),
            "the carried chevron drag emits no Begin, Update, or Commit on the new target"
        );
    }
}

/// A body click from the old target is absent from the new target's returned edit response.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_held_body_click_in_the_edit_response() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_clicks) = (target.clone(), clicks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).show(ui);
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_clicks.borrow_mut().push(out.edit.response.clicked());
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.press(&field).settle();
    target.set(1);
    fixture.frame(Vec::new()).settle();
    clicks.borrow_mut().clear();
    fixture.release(&field).settle();
    assert!(!clicks.borrow().is_empty(), "the release returns an edit response");
    assert!(!clicks.borrow().iter().any(|clicked| *clicked), "the old body press's release reports no click on the new target");
}

/// A root press outside the text widget, held across a switch, reports no click on the new target.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_held_root_press_outside_the_text() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_clicks) = (target.clone(), clicks.clone());
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).show(ui);
        shown_id.set(out.response.id);
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_clicks.borrow_mut().push(out.edit.response.clicked());
        }
    });
    fixture.settle();
    let root = fixture.ctx().read_response(id.get()).expect("the field's root response").rect;
    let widget = craft_ui::testing::text::widget_id(id.get(), super::kit::TEXT);
    let text = fixture.ctx().read_response(widget).expect("the text widget's response").rect;
    let edge = [
        egui::pos2(root.left() + 1.0, root.center().y),
        egui::pos2(root.right() - 1.0, root.center().y),
        egui::pos2(root.center().x, root.top() + 1.0),
        egui::pos2(root.center().x, root.bottom() - 1.0),
    ]
    .into_iter()
    .find(|point| !text.contains(*point))
    .unwrap_or_else(|| panic!("the root {root:?} has a point outside the text widget {text:?}"));
    fixture.frame(vec![Event::PointerMoved(edge)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(edge)]).settle();
    target.set(1);
    fixture.frame(Vec::new()).settle();
    clicks.borrow_mut().clear();
    fixture.release_at(edge).settle();
    assert!(!clicks.borrow().is_empty(), "the release returns an edit response");
    assert!(!clicks.borrow().iter().any(|clicked| *clicked), "the old root press's release reports no click on the new target");
    fixture.frame(vec![craft_ui::testing::pointer::press(edge)]).settle();
    clicks.borrow_mut().clear();
    fixture.release_at(edge).settle();
    assert!(clicks.borrow().iter().any(|clicked| *clicked), "a fresh root press clicks the new target");
}

/// A press in already focused text cannot open the next target's presets.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_held_text_preset_click() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, press};
    use craft_ui::text::PresetClick;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let shown_target = target.clone();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let presets: Vec<Entry<NumberPick>> = [8, 12, 18].map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n}"))).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::given(Some(START)))
            .id_salt("size")
            .edit_target(shown_target.get())
            .presets(&presets)
            .preset_click(PresetClick::OpensList)
            .show(ui);
        shown_id.set(out.response.id);
    });
    fixture.in_room(craft_ui::testing::Room::Window).settle();
    let widget = craft_ui::testing::text::widget_id(id.get(), super::kit::TEXT);
    fixture.ctx().memory_mut(|memory| memory.request_focus(widget));
    fixture.frame(Vec::new()).settle();
    assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == id.get()), "the field is focused before the text press");
    let text = fixture.texts().iter().find(|text| text.text == "10").expect("the editable value").rect.center();
    fixture.frame(vec![moved(text)]);
    fixture.frame(vec![press(text)]).settle();
    assert!(fixture.by_label("12").is_none(), "pressing inside focused text leaves presets closed");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    fixture.release_at(text).settle();
    assert!(fixture.by_label("12").is_none(), "the old text press's release cannot open presets on the new target");
}

/// A wheel gesture that began on the old target edits nothing on the new target; the next gesture does.
#[trial]
fn changing_a_number_fields_edit_target_ignores_the_rest_of_a_running_wheel_gesture() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let steps: Rc<RefCell<Vec<(i32, &'static str)>>> = Rc::default();
    let (shown_target, seen) = (target.clone(), steps.clone());
    let mut fixture = Fixture::new(move |ui| {
        let value = if shown_target.get() == 0 { START } else { 50.0 };
        let out = NumberField::new("Size", Bind::given(Some(value))).id_salt("size").range(0.0..=100.0).edit_target(shown_target.get()).show(ui);
        for event in &out.edit.events {
            seen.borrow_mut().push((shown_target.get(), step_name(event)));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.frame(vec![moved(field.rect.center())]);
    steps.borrow_mut().clear();
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.frame(vec![wheel_lines(1.0)]);
    target.set(1);
    fixture.frame(Vec::new());
    for _ in 0..3 {
        fixture.frame(vec![wheel_lines(1.0)]);
    }
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let new_target: Vec<&str> = steps.borrow().iter().filter(|(target, _)| *target == 1).map(|(_, step)| *step).collect();
    assert!(
        !new_target.iter().any(|step| matches!(*step, "begin" | "update" | "commit" | "set")),
        "the old wheel gesture edits nothing on the new target: {:?}",
        steps.borrow()
    );
    steps.borrow_mut().clear();
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let fresh: Vec<&str> = steps.borrow().iter().map(|(_, step)| *step).filter(|step| matches!(*step, "begin" | "commit")).collect();
    assert_eq!(fresh, ["begin", "commit"], "a fresh wheel gesture edits the new target: {:?}", steps.borrow());
}

/// A field hidden for a pass that returns with a new edit target ignores momentum that resumes the old swipe.
#[trial]
fn a_number_field_returning_with_a_new_edit_target_ignores_the_rest_of_a_running_wheel_gesture() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::moved;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let shown = Rc::new(Cell::new(true));
    let steps: Rc<RefCell<Vec<(i32, &'static str)>>> = Rc::default();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown_target, shown_field, seen, shown_id) = (target.clone(), shown.clone(), steps.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        if !shown_field.get() {
            return;
        }
        let value = if shown_target.get() == 0 { START } else { 50.0 };
        let out = NumberField::new("Size", Bind::given(Some(value))).id_salt("size").range(0.0..=100.0).edit_target(shown_target.get()).show(ui);
        shown_id.set(out.response.id);
        for event in &out.edit.events {
            seen.borrow_mut().push((shown_target.get(), step_name(event)));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    fixture.frame(vec![moved(field.rect.center())]);
    steps.borrow_mut().clear();
    // A trackpad swipe that ends on the device, then momentum that resumes it within the gesture gap.
    let swipe = |dy: f32, phase: egui::TouchPhase, source: egui::MouseWheelSource| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, dy),
        phase,
        modifiers: Modifiers::NONE,
        source,
    };
    fixture.frame(vec![swipe(40.0, egui::TouchPhase::Start, egui::MouseWheelSource::Trackpad)]);
    fixture.frame(vec![swipe(40.0, egui::TouchPhase::Move, egui::MouseWheelSource::Trackpad)]);
    fixture.frame(vec![swipe(0.0, egui::TouchPhase::End, egui::MouseWheelSource::Trackpad)]);
    assert!(steps.borrow().iter().any(|(target, step)| *target == 0 && *step == "update"), "the swipe edits the old target: {:?}", steps.borrow());
    shown.set(false);
    fixture.frame(Vec::new());
    target.set(1);
    shown.set(true);
    // The app gives the returning field focus again without a press, which would end the swipe.
    let widget = craft_ui::testing::text::widget_id(id.get(), super::kit::TEXT);
    fixture.ctx().memory_mut(|memory| memory.request_focus(widget));
    fixture.frame(Vec::new());
    for _ in 0..3 {
        fixture.frame(vec![swipe(40.0, egui::TouchPhase::Move, egui::MouseWheelSource::Momentum)]);
    }
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    let new_target: Vec<&str> = steps.borrow().iter().filter(|(target, _)| *target == 1).map(|(_, step)| *step).collect();
    assert!(
        !new_target.iter().any(|step| matches!(*step, "begin" | "update" | "commit" | "set")),
        "the old wheel gesture edits nothing on the returning field's new target: {:?}",
        steps.borrow()
    );
}

/// A fresh text press can open presets even when it shares a frame with an old target's release.
#[trial]
fn changing_a_number_fields_edit_target_allows_a_text_press_after_a_release_in_the_same_frame() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, press, release};
    use craft_ui::text::PresetClick;
    use std::rc::Rc;

    for (carry_old_press, complete_fresh_click) in [(false, false), (true, false), (true, true)] {
        let target = Rc::new(Cell::new(0));
        let shown_target = target.clone();
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let shown_id = id.clone();
        let presets: Vec<Entry<NumberPick>> = [8, 12, 18].map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n}"))).to_vec();
        let mut fixture = Fixture::new(move |ui| {
            let out = NumberField::new("Size", Bind::given(Some(START)))
                .id_salt("size")
                .edit_target(shown_target.get())
                .presets(&presets)
                .preset_click(PresetClick::OpensList)
                .show(ui);
            shown_id.set(out.response.id);
        });
        fixture.in_room(craft_ui::testing::Room::Window).settle();
        let widget = craft_ui::testing::text::widget_id(id.get(), super::kit::TEXT);
        fixture.ctx().memory_mut(|memory| memory.request_focus(widget));
        fixture.frame(Vec::new()).settle();
        let text = fixture.texts().iter().find(|text| text.text == "10").expect("the editable value").rect.center();
        fixture.frame(vec![moved(text)]);
        if carry_old_press {
            fixture.frame(vec![press(text)]).settle();
            target.set(1);
            fixture.frame(Vec::new()).settle();
            if complete_fresh_click {
                fixture.frame(vec![release(text), press(text), release(text)]).settle();
                assert!(fixture.by_label("12").is_some(), "a fresh text click completed in the old release's frame opens the new target's presets");
            } else {
                fixture.frame(vec![release(text), press(text)]).settle();
                assert!(fixture.by_label("12").is_none(), "the old text release leaves the new target's presets closed");
                assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the fresh text press is held after the old release");
            }
        } else {
            fixture.frame(vec![press(text)]).settle();
        }
        if !complete_fresh_click {
            fixture.release_at(text).settle();
            assert!(
                fixture.by_label("12").is_some(),
                "the fresh text click opens presets, including after an old target's release in its press frame"
            );
        }
    }
}

/// A step arrow's old press cannot publish a click or step the next target.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_held_step_arrow_click() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, press};
    use craft_ui::text::StepArrows;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = [Rc::new(Cell::new(Some(START))), Rc::new(Cell::new(Some(START)))];
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let (shown_target, shown_values, shown_clicks) = (target.clone(), values.clone(), clicks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let value = &shown_values[shown_target.get()];
        let mut now = value.get();
        let out =
            NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").edit_target(shown_target.get()).step_arrows(StepArrows::Leading).show(ui);
        shown_id.set(out.response.id);
        value.set(now);
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_clicks.borrow_mut().push(out.edit.response.clicked());
        }
    });
    fixture.settle();
    let arrow = fixture.part_rect(id.get(), NumberField::STEP_UP).expect("the up step arrow").center();
    fixture.frame(vec![moved(arrow)]);
    fixture.frame(vec![press(arrow)]);
    assert!(values[0].get().is_some_and(|value| value > START), "the arrow press steps the old target");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    fixture.advance(craft_behavior::HoldRepeat::DELAY).idle(1);
    assert_eq!(values[1].get(), Some(START), "the held arrow cannot repeat on the new target after the hold delay");
    fixture.advance(3.0 * craft_behavior::HoldRepeat::INTERVAL).idle(1);
    assert_eq!(values[1].get(), Some(START), "the held arrow cannot repeat on the new target at later intervals");
    clicks.borrow_mut().clear();
    fixture.release_at(arrow).settle();
    assert!(!clicks.borrow().is_empty(), "the arrow release returns an edit response");
    assert_eq!(values[1].get(), Some(START), "the old arrow press does not step the new target");
    assert!(!clicks.borrow().iter().any(|clicked| *clicked), "the old arrow press's release reports no click on the new target");
}

/// Hiding a held scrub's chevron before the target switch keeps the old press blocked when it returns.
#[trial]
fn a_temporarily_hidden_slider_chevron_cannot_scrub_a_new_number_target() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let chevron_visible = Rc::new(Cell::new(true));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let (shown_target, shown_chevron, shown_values) = (target.clone(), chevron_visible.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let mut field = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).range(0.0..=100.0);
        if shown_chevron.get() {
            field = field.popup_slider(0.0..=100.0);
        }
        field.show(ui);
        shown_values[current].set(value);
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the slider chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(20.0, 0.0)).settle();
    let next_value = values[0].get();
    assert_ne!(next_value, Some(START), "the chevron scrubs the old binding");
    // Keep value resolution from independently canceling the carried gesture for a different host value.
    values[1].set(next_value);
    let max_passes = fixture.ctx().options(|options| options.max_passes);
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    chevron_visible.set(false);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "the chevron is hidden for one pass before the switch");
    assert!(fixture.by_role(Role::BUTTON).is_empty(), "the chevron is absent before the switch");
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the old chevron press is still held before the switch");
    target.set(1);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "the target switches in one pass while the chevron stays hidden");
    assert!(fixture.by_role(Role::BUTTON).is_empty(), "the chevron is absent during the switch");
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the old chevron press is still held");
    fixture.ctx().options_mut(|options| options.max_passes = max_passes);
    chevron_visible.set(true);
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(chevron + Vec2::new(20.0 + 5.0 * step as f32, 0.0))]).settle();
        assert_eq!(values[1].get(), next_value, "the returning chevron cannot carry the old drag into the new binding");
    }
    fixture.release_at(chevron + Vec2::new(40.0, 0.0)).settle();
    assert_eq!(values[1].get(), next_value, "releasing the returning chevron leaves the new binding unchanged");
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the returned slider chevron").center();
    fixture.drag_at(chevron, Vec2::new(20.0, 0.0)).settle();
    assert_ne!(values[1].get(), next_value, "a fresh chevron press can scrub the new binding after release");
}

/// Rendering and switching an idle number field leaves scrub-block memory absent.
#[trial]
fn an_idle_number_field_allocates_no_scrub_block_memory() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::memory::{slot_records_at, sub};
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let id = Rc::new(Cell::new(None));
    let (shown_target, shown_id) = (target.clone(), id.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).show(ui);
        shown_id.set(Some(out.response.id));
    });
    fixture.settle();
    let blocked_id = sub(id.get().expect("the number field ran"), "scrub_blocked");
    assert_eq!(slot_records_at(fixture.ctx(), blocked_id), 0, "an idle number field stores no scrub-block slot");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    assert_eq!(slot_records_at(fixture.ctx(), blocked_id), 0, "an unpressed target switch stores no scrub-block slot");
    let field = fixture.by_label("Size").expect("the number field");
    fixture.drag_at(field.center(), Vec2::new(40.0, 0.0)).settle();
    assert_eq!(slot_records_at(fixture.ctx(), blocked_id), 0, "a scrub without a target switch stores no scrub-block slot");
}

/// Pressing a control without a scrub leaves scrub tracking absent.
#[trial]
fn a_pressed_button_allocates_no_scrub_seen_memory() {
    use craft_ui::buttons::Button;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::memory::{slot_records_at, sub};
    use std::rc::Rc;

    let id = Rc::new(Cell::new(None));
    let shown_id = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = Button::new("Apply").id_salt("apply").show(ui);
        shown_id.set(Some(out.id));
    });
    fixture.settle();
    let button = fixture.by_label("Apply").expect("the button is shown");
    fixture.press(&button).settle();
    let seen_id = sub(id.get().expect("the button ran"), "scrub_seen");
    assert_eq!(slot_records_at(fixture.ctx(), seen_id), 0, "a pressed button stores no scrub_seen slot");
    fixture.release(&button).settle();
    assert_eq!(slot_records_at(fixture.ctx(), seen_id), 0, "a released button stores no scrub_seen slot");
}

/// Switching targets reloads the binding before display or input, and an increment steps from the new target's value.
#[trial]
fn changing_a_number_fields_edit_target_reloads_its_value_before_input() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for increment in [false, true] {
        let target = Rc::new(Cell::new(0));
        let events = Rc::new(RefCell::new(Vec::new()));
        let shown = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let shown_id = id.clone();
        let (shown_target, shown_events, shown_values) = (target.clone(), events.clone(), shown.clone());
        let mut fixture = Fixture::new(move |ui| {
            Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let out =
                    NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
                shown_id.set(out.response.id);
                // The row also measures its child before the text step can reload the new edit target.
                if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                    shown_values.borrow_mut().push((out.edit.shown, out.edit.events.clone()));
                    shown_events.borrow_mut().extend(out.edit.events);
                }
            });
        });
        fixture.record_paint().settle();
        let field = fixture.by_label("Size").expect("the number field is shown");
        fixture.click(&field).settle();
        let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label is shown");
        fixture.drag_hold_at(label, Vec2::new(40.0, 0.0));
        assert!(
            events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value != START)),
            "the scrub previews a different value on the first target"
        );
        if increment {
            craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id.get()));
            fixture.frame(Vec::new());
            assert!(fixture.focused().is_some(), "the field receives keyboard input while the caption press stays held");
        }
        events.borrow_mut().clear();
        shown.borrow_mut().clear();

        target.set(1);
        fixture.frame(if increment { vec![key_press(Key::ArrowUp, Modifiers::NONE)] } else { Vec::new() });
        let shown = shown.borrow();
        let (value, _) = shown.first().expect("the switch frame runs the field outside measurement");
        let expected = if increment { START + 1.0 } else { START };
        assert!(matches!(value, Some(Mixed::Same(value)) if **value == Some(expected)), "the first real pass uses the new target's value");
        if increment {
            assert!(
                events.borrow().iter().any(|event| matches!(
                    event,
                    EditEvent::Set { before: Mixed::Same(Some(before)), after: Some(after), .. }
                        if *before == START && *after == START + 1.0
                )),
                "the switch-frame arrow steps from the new target's binding while the caption press stays held"
            );
        } else {
            assert!(fixture.texts().iter().any(|text| text.text == START.to_string()), "the switch frame displays the new target's value");
        }
        drop(shown);
        fixture.release_at(label + Vec2::new(40.0, 0.0)).settle();
        if increment {
            // Click the field before stepping the new target again.
            fixture.click(&field).settle();
            events.borrow_mut().clear();
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            assert!(
                events.borrow().iter().any(|event| matches!(
                    event,
                    EditEvent::Set { before: Mixed::Same(Some(before)), after: Some(after), .. }
                        if *before == START && *after == START + 1.0
                )),
                "the later arrow steps from the new target's binding"
            );
        }
    }
}

/// Escape restores a held caption scrub only while the field still edits the same target.
#[trial]
fn escape_during_a_number_fields_edit_target_switch_does_not_restore_the_old_value() {
    use craft_behavior::{CancelReason, EditEvent, Mixed};
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    const NEXT: f64 = 75.0;
    for switch in [true, false] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(NEXT))]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let shown = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, shown_values, shown_events, shown_results) = (target.clone(), values.clone(), events.clone(), shown.clone());
        let mut fixture = Fixture::new(move |ui| {
            Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let current = shown_target.get();
                let mut value = shown_values[current].get();
                let out = NumberField::new("Size", Bind::bound(&mut value))
                    .id_salt("size")
                    .edit_target(current)
                    .fixed_decimals(0)
                    .scrub_by_label()
                    .show(ui);
                shown_values[current].set(value);
                if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                    shown_results.borrow_mut().push(out.edit.shown);
                    shown_events.borrow_mut().extend(out.edit.events);
                }
            });
        });
        fixture.settle();
        let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label is shown");
        fixture.drag_hold_at(label, Vec2::new(40.0, 0.0));
        assert_ne!(values[0].get(), Some(START), "the held caption scrub previews a different value on the old binding");
        assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the caption starts a scrub");
        let preview = values[0].get();
        events.borrow_mut().clear();
        shown.borrow_mut().clear();

        fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        craft_ui::runtime::edit::cancel_all(fixture.ctx(), CancelReason::Escape);
        target.set(usize::from(switch));
        fixture.frame(Vec::new());
        assert_eq!(fixture.passes(), 1, "Escape and the optional target switch are checked in one pass");
        assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the caption press stays held during cancellation");
        let expected = if switch { NEXT } else { START };
        assert!(
            matches!(shown.borrow().first(), Some(Some(Mixed::Same(value))) if **value == Some(expected)),
            "Escape shows the current target's value in the cancellation pass"
        );
        if switch {
            let field = fixture.by_label("Size").expect("the number field is shown");
            assert_eq!(fixture.tree().value_of(field.node), Some("75"), "Escape exposes the new target's value in the cancellation pass");
        }
        let events = events.borrow();
        assert_eq!(events.len(), 1, "cancellation reports exactly one event");
        let EditEvent::Cancel { reason, before, .. } = &events[0] else { panic!("the scrub reports a cancellation") };
        assert_eq!(*reason, CancelReason::Escape, "the queued cancellation keeps its Escape reason");
        if switch {
            assert!(before.is_none(), "Escape during a target switch reports no restoration from the old target");
            assert_eq!(values[0].get(), preview, "switching targets leaves the old binding unchanged");
            assert_eq!(values[1].get(), Some(NEXT), "the old scrub cannot restore into the new binding");
        } else {
            assert_eq!(*before, Some(Mixed::Same(Some(START))), "Escape on the same target keeps its restoration");
            assert_eq!(values[0].get(), Some(START), "Escape on the same target restores the value from before the scrub");
        }
    }
}

/// An unfocused derived field rebuilds its resting text when a caption scrub's edit target changes.
#[trial]
fn changing_a_derived_number_fields_edit_target_reloads_its_resting_text() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START)))
                .id_salt("size")
                .edit_target(shown_target.get())
                .unit_kind(UnitKind::Points)
                .fixed_decimals(0)
                .derived(true)
                .scrub_by_label()
                .show(ui);
            shown_id.set(out.response.id);
            if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                shown_events.borrow_mut().extend(out.edit.events);
            }
        });
    });
    fixture.record_paint().settle();
    let field = fixture.by_label("Size").expect("the number field is shown");
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label is shown");
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0));
    assert!(fixture.focused_stop().is_none_or(|(stop, _)| stop != id.get()), "the caption scrub leaves the field unfocused");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value != START)),
        "the caption scrub previews a different value"
    );
    let preview = fixture.tree().value_of(field.node).expect("the preview has an accessibility value").to_owned();
    assert_ne!(preview, "(10 pt)", "the resting text shows the scrub preview");
    assert!(fixture.texts().iter().any(|text| text.text == preview), "the unfocused field paints its resting preview");

    target.set(1);
    fixture.frame(Vec::new());
    assert!(fixture.texts().iter().any(|text| text.text == "(10 pt)"), "the switch frame paints the new target's resting text");
    assert_eq!(fixture.tree().value_of(field.node), Some("(10 pt)"), "the switch frame exposes the new target's resting text");
    fixture.release_at(label + Vec2::new(40.0, 0.0)).settle();
}

/// A caption press begun on the old target cannot start a scrub after the edit target changes.
#[trial]
fn changing_a_number_fields_edit_target_blocks_its_pending_caption_scrub_until_release() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label is shown");
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "a press below the drag threshold starts no gesture");

    target.set(1);
    fixture.frame(Vec::new());
    assert!(events.borrow().is_empty(), "switching targets with a pending press starts no gesture");
    let end = label.center() + Vec2::new(80.0, 0.0);
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(label.center() + Vec2::new(20.0 * step as f32, 0.0))]).settle();
        assert!(events.borrow().is_empty(), "crossing the drag threshold after the switch emits nothing");
    }
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the old press's release emits nothing");

    fixture.drag_at(label.center(), Vec2::new(40.0, 0.0));
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "a fresh press begins a scrub");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh press previews a value");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh press commits the scrub");
}

/// A repeated raw down cannot turn a held caption press into a fresh press on a different target.
#[trial]
fn a_repeated_caption_down_cannot_scrub_a_new_number_target() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::press;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let current = shown_target.get();
            let mut value = shown_values[current].get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).scrub_by_label().show(ui);
            shown_values[current].set(value);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label");
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "the held caption press has not started a scrub");

    target.set(1);
    fixture.frame(vec![press(label.center())]).settle();
    let end = label.center() + Vec2::new(80.0, 0.0);
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(label.center() + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    assert!(events.borrow().is_empty(), "a repeated down keeps the carried caption press blocked on the new target");
    assert_eq!(values[1].get(), Some(START), "the repeated down cannot change the new binding");
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the repeated down's carried release commits nothing");

    fixture.drag_at(label.center(), Vec2::new(40.0, 0.0)).settle();
    assert_ne!(values[1].get(), Some(START), "a fresh caption press still scrubs the new binding");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh caption press still commits");
}

/// A caption drag that releases in the switch pass stays blocked until its queued release is delivered.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_caption_drag_with_a_queued_release() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, release};
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label is shown");
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "the pending caption press starts no gesture");

    target.set(1);
    let end = label.center() + Vec2::new(80.0, 0.0);
    fixture.frame(vec![moved(end), release(end)]);
    assert!(!fixture.ctx().input(|input| input.pointer.primary_down()), "the caption button is up in the switch frame");
    assert!(events.borrow().is_empty(), "the old caption drag with a queued release starts no scrub on the new target");
    fixture.settle();
    assert!(events.borrow().is_empty(), "the queued caption release commits nothing on the new target");

    fixture.drag_at(label.center(), Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh caption press scrubs after the queued release");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh caption press commits after the queued release");
}

/// A side caption retains its old press while the switch pass disables scrubbing.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_temporarily_disabled_caption_scrub() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::ScrubDrags;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.root_value(ScrubDrags::FieldAndLabel).settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label is shown");
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "the pending caption press starts no gesture");

    target.set(1);
    fixture.root_value(ScrubDrags::Off).frame(Vec::new()).settle();
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the caption press stays held while scrubbing is disabled");
    assert!(events.borrow().is_empty(), "switching targets while caption scrubbing is disabled starts no gesture");
    fixture.root_value(ScrubDrags::FieldAndLabel);
    let end = label.center() + Vec2::new(80.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(end)]).settle();
    assert!(events.borrow().is_empty(), "enabling caption scrubbing cannot carry the old press into the new target");
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the carried caption release emits nothing after scrubbing is enabled");

    fixture.drag_at(label.center(), Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh caption press scrubs after scrubbing is enabled");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })),
        "a fresh caption press commits after scrubbing is enabled"
    );
}

/// A caption release in the switch frame leaves a new body press free to scrub.
#[trial]
fn changing_a_number_fields_edit_target_allows_a_body_press_after_a_caption_release_in_the_same_frame() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::{moved, press, release};
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_events) = (target.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label is shown");
    let field = fixture.by_label("Size").expect("the number field");
    fixture.press(&label).settle();
    assert!(events.borrow().is_empty(), "the pending caption press starts no gesture");

    target.set(1);
    fixture.frame(vec![release(label.center()), moved(field.center()), press(field.center())]);
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the new body press holds the button in the switch frame");
    assert!(events.borrow().is_empty(), "the caption release and new body press start no gesture before movement");
    for step in 1..=4 {
        fixture.frame(vec![moved(field.center() + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })),
        "the fresh body press scrubs after the caption release in the switch frame"
    );
    fixture.release_at(field.center() + Vec2::new(80.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the fresh body press commits its scrub");
}

/// A field-body press stays blocked through the text adapter's pointer handoff until release.
#[trial]
fn changing_a_number_fields_edit_target_blocks_its_pending_body_scrub_until_release() {
    use craft_behavior::EditEvent;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        shown_values[current].set(value);
        shown_events.borrow_mut().extend(out.edit.events);
        NumberField::new("Other", Bind::given(Some(START))).show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    assert!(fixture.focused().is_none(), "the body press starts on an unfocused field");
    fixture.press(&field).settle();
    assert!(fixture.focused().is_some(), "the pending body press gives the text part focus");
    assert!(events.borrow().is_empty(), "the body press below the threshold starts no edit");

    target.set(1);
    fixture.frame(Vec::new()).settle();
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(field.center() + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    fixture.release_at(field.center() + Vec2::new(80.0, 0.0)).settle();
    assert_eq!(values[1].get(), Some(START), "the carried body press leaves the new binding unchanged");
    assert!(events.borrow().is_empty(), "the carried body press emits no edit or commit");

    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("23").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "keyboard typing works after the carried body press ends");
    let other = fixture.by_label("Other").expect("another focusable field");
    fixture.click(&other).settle();
    events.borrow_mut().clear();
    fixture.drag_at(field.center(), Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh body press scrubs the new binding");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh body press commits its scrub");
    assert_eq!(values[0].get(), Some(START), "body input leaves the previous binding unchanged");
}

/// A canceled body press from the previous target cannot revert typing kept on window blur for the new target.
#[trial]
fn a_blocked_body_press_losing_window_focus_keeps_the_new_number_targets_typed_draft() {
    use craft_behavior::EditEvent;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::window_blurred;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        shown_values[current].set(value);
        shown_events.borrow_mut().extend(out.edit.events);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.press(&field).settle();
    target.set(1);
    fixture.frame(Vec::new()).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("23").settle();
    assert_eq!(values[1].get(), Some(23.0), "typing previews on the new target while the old body press stays held");
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the old body press is held until window focus is lost");
    events.borrow_mut().clear();

    fixture.frame(vec![window_blurred()]).settle();
    assert_eq!(values[1].get(), Some(23.0), "the old body's focus-lost cancel must keep the new target's typed draft instead of reverting it");
    assert!(fixture.texts().iter().any(|text| text.text == "23"), "window blur keeps the new target's visible draft");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. } | EditEvent::Commit { .. })),
        "the old body's focus-lost cancel neither cancels nor commits the new typing gesture"
    );
    assert_eq!(values[0].get(), Some(START), "typing and window blur leave the old target unchanged");
    fixture.frame(vec![Event::WindowFocused(true)]).settle();
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. } | EditEvent::Commit { .. })),
        "window refocus leaves the kept draft open"
    );
    events.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "the kept draft can still be committed after window focus returns");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { after: Some(value), .. } if *value == 23.0)),
        "Enter commits the kept typing gesture"
    );
}

/// A blocked body press keeps keyboard focus on the field after the target changes and the pointer moves.
#[trial]
fn a_blocked_body_press_keeps_focus_and_typing_reaches_the_new_number_target() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let (shown_target, shown_values) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        shown_values[current].set(value);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    assert!(fixture.focused().is_none(), "the body press starts on an unfocused field");
    fixture.press(&field).settle();
    let focus = fixture.focused().expect("the pending body press focuses the editor");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(field.center() + Vec2::new(20.0 * step as f32, 0.0))]).settle();
        assert_eq!(fixture.focused(), Some(focus), "a blocked body press keeps the editor focused after movement");
    }
    assert_eq!(values[1].get(), Some(START), "the blocked body press cannot scrub the new target");
    fixture.release_at(field.center() + Vec2::new(80.0, 0.0)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("23").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "typing without refocusing reaches the new target after the blocked body press moves");
    assert_eq!(values[0].get(), Some(START), "typing leaves the old target unchanged");
}

/// A new press retires the previous scrub key even when each input batch ends with the button down.
#[trial]
fn repeated_release_and_press_batches_keep_a_number_fields_scrub_seen_bounded() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::memory::scrub_seen_presses;
    use craft_ui::testing::pointer::{press, release};
    use std::rc::Rc;

    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").scrub_by_label().show(ui);
            shown_id.set(out.response.id);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label");
    fixture.press(&label).settle();
    assert!(scrub_seen_presses(fixture.ctx(), id.get()) > 0, "the held caption press is tracked");
    for _ in 0..32 {
        fixture.frame(vec![release(label.center()), press(label.center())]).settle();
        assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "each batch ends with the button down");
        let count = scrub_seen_presses(fixture.ctx(), id.get());
        assert!(count <= 2, "repeated release-and-press batches keep scrub_seen bounded to the reported and held presses: {count}");
    }
    fixture.release(&label).settle();
    assert_eq!(scrub_seen_presses(fixture.ctx(), id.get()), 0, "releasing the final press retires all scrub_seen keys");
}

/// A middle-button press from the old target stays blocked through movement and release.
#[trial]
fn changing_a_number_fields_edit_target_blocks_its_middle_button_scrubs_until_release() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for caption in [false, true] {
        for dragging in [false, true] {
            let target = Rc::new(Cell::new(0));
            let events = Rc::new(RefCell::new(Vec::new()));
            let (shown_target, shown_events) = (target.clone(), events.clone());
            let mut fixture = Fixture::new(move |ui| {
                Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                    let out =
                        NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
                    shown_events.borrow_mut().extend(out.edit.events);
                });
            });
            fixture.settle();
            let start = if caption {
                fixture.by_role(Role::LABEL).first().expect("the side label").center()
            } else {
                fixture.by_label("Size").expect("the number field").center()
            };
            let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
            fixture.frame(vec![Event::PointerMoved(start), button(start, true)]).settle();
            if dragging {
                for step in 1..=2 {
                    fixture.frame(vec![Event::PointerMoved(start + Vec2::new(20.0 * step as f32, 0.0))]).settle();
                }
                assert!(
                    events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })),
                    "the middle-button press scrubs the first target"
                );
            }
            events.borrow_mut().clear();
            target.set(1);
            fixture.frame(Vec::new()).settle();
            assert!(
                !events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Commit { .. })),
                "switching targets carries no middle-button edit into the new target"
            );
            events.borrow_mut().clear();
            for step in 3..=5 {
                fixture.frame(vec![Event::PointerMoved(start + Vec2::new(20.0 * step as f32, 0.0))]).settle();
                assert!(events.borrow().is_empty(), "the carried middle-button press emits nothing while held");
            }
            let end = start + Vec2::new(100.0, 0.0);
            fixture.frame(vec![button(end, false)]).settle();
            assert!(events.borrow().is_empty(), "the carried middle-button release emits nothing");

            fixture.frame(vec![Event::PointerMoved(start), button(start, true)]).settle();
            for step in 1..=2 {
                fixture.frame(vec![Event::PointerMoved(start + Vec2::new(20.0 * step as f32, 0.0))]).settle();
            }
            fixture.frame(vec![button(start + Vec2::new(40.0, 0.0), false)]).settle();
            assert!(
                events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })),
                "a fresh middle-button press commits a scrub on the new target"
            );
        }
    }
}

/// A press outside the field leaves switch-frame typing live on the new binding.
#[trial]
fn changing_a_number_fields_edit_target_keeps_typing_live_with_an_unrelated_press() {
    use craft_behavior::{EditEvent, Sense};
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let outside = Rect::from_min_size(Pos2::new(300.0, 180.0), Vec2::splat(40.0));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        shown_values[current].set(value);
        shown_events.borrow_mut().extend(out.edit.events);
        craft_ui::testing::focus::press_shape(ui, outside, Sense::DRAG | Sense::KEEP_FOCUS, egui::Id::unique("outside"));
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("10").settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "typing opens the first target's gesture");
    fixture.type_text("+").settle();
    assert!(fixture.texts().iter().any(|text| text.text == "10+"), "the first target has an open typing edit");
    assert_eq!(values[0].get(), Some(START), "the incomplete expression leaves the old binding unchanged");
    let focused = fixture.focused();
    fixture
        .frame(vec![
            Event::PointerMoved(outside.center()),
            Event::PointerButton { pos: outside.center(), button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        ])
        .settle();
    assert!(focused.is_some(), "the typing field holds keyboard focus");
    assert_eq!(fixture.focused(), focused, "the unrelated press leaves the field focused");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })),
        "the unrelated press leaves the typing gesture open"
    );
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the unrelated primary press stays held");
    events.borrow_mut().clear();

    target.set(1);
    fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), Event::Text("23".into())]);
    assert_eq!(values[1].get(), Some(23.0), "switch-frame typing updates the new binding while an unrelated press stays held");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value == 23.0)),
        "switch-frame typing emits a live update on the new target"
    );
    assert_eq!(values[0].get(), Some(START), "switch-frame typing leaves the old binding unchanged");
    fixture.release_at(outside.center()).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "the new target keeps the typed value after release and commit");
}

/// A held body scrub stays blocked when the switch pass disables its source and a later pass enables it again.
#[trial]
fn changing_a_number_fields_edit_target_blocks_a_temporarily_disabled_body_scrub() {
    use craft_behavior::EditEvent;
    use craft_ui::runtime::env::ScrubDrags;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let out = NumberField::new("Size", Bind::given(shown_values[current].get())).id_salt("size").edit_target(current).show(ui);
        if let Some(value) = out.edit.events.committed() {
            shown_values[current].set(*value);
        }
        shown_events.borrow_mut().extend(out.edit.events);
        NumberField::new("Other", Bind::given(Some(START))).show(ui);
    });
    fixture.root_value(ScrubDrags::FieldAndLabel).settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.drag_hold_at(field.center(), Vec2::new(40.0, 0.0)).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value != START)),
        "the old target has a running body scrub"
    );
    assert_eq!(values[0].get(), Some(START), "the host keeps the given value unchanged until commit");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })),
        "the old scrub is still running before the target switch"
    );
    events.borrow_mut().clear();

    target.set(1);
    fixture.root_value(ScrubDrags::LabelOnly).frame(Vec::new());
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the body press stays held while its scrub source is disabled");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the switch cancels the old scrub");
    events.borrow_mut().clear();
    fixture.root_value(ScrubDrags::FieldAndLabel);
    let end = field.center() + Vec2::new(80.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(end)]).settle();
    assert!(events.borrow().is_empty(), "enabling body scrubbing cannot carry the old drag into the new target");
    fixture.release_at(end).settle();
    assert!(events.borrow().is_empty(), "the carried scrub emits nothing through release");
    assert_eq!(values[1].get(), Some(START), "the carried scrub leaves the new target unchanged");

    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("23").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "keyboard typing works after release");
    let other = fixture.by_label("Other").expect("another focusable field");
    fixture.click(&other).settle();
    events.borrow_mut().clear();
    fixture.drag_at(field.center(), Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh body press scrubs the new target");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh body press commits its scrub");
}

/// A second press from one input batch belongs to the new target, even when distance resets its click count.
#[trial]
fn a_second_caption_press_from_one_batch_scrubs_the_new_number_target() {
    use craft_behavior::EditEvent;

    for apart in [false, true] {
        let mut frames = Frames::new();
        frames.still_clock();
        let target = Cell::new(0);
        let values = [Cell::new(Some(START)), Cell::new(Some(START))];
        let events = RefCell::new(Vec::new());
        let presses = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            Field::new("Long numeric size caption").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let current = target.get();
                let mut value = values[current].get();
                let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).scrub_by_label().show(ui);
                values[current].set(value);
                if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                    events.borrow_mut().extend(out.edit.events);
                    if let Some(press) = craft_ui::runtime::pointer::press_state(ui.ctx()).press {
                        presses.borrow_mut().push(press);
                    }
                }
            });
        };
        for _ in 0..3 {
            frames.frame(Vec::new(), &mut show);
        }
        let caption = frames.texts().iter().find(|run| run.text == "Long numeric size caption").expect("the scrub caption").rect;
        let first = Pos2::new(caption.min.x + 2.0, caption.center().y);
        let second = first + Vec2::new(if apart { 60.0 } else { 0.0 }, 0.0);
        assert!(caption.contains(second), "both presses land inside the caption");
        frames.frame(vec![Event::PointerMoved(first)], &mut show);
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frames.frame(vec![button(first, true), button(first, false), Event::PointerMoved(second), button(second, true)], &mut show);
        target.set(1);
        events.borrow_mut().clear();
        frames.frame(Vec::new(), &mut show);
        let delivered = presses.borrow();
        assert_eq!(delivered.len(), 2, "the batch delivers its two presses in consecutive passes");
        assert_eq!(delivered[0].time, delivered[1].time, "the batch's presses share a timestamp");
        if apart {
            assert_eq!(delivered[0].clicks, delivered[1].clicks, "distance resets the second press's click count");
        } else {
            assert!(delivered[1].clicks > delivered[0].clicks, "the second nearby press continues the click run");
        }
        drop(delivered);
        for step in 1..=4 {
            frames.frame(vec![Event::PointerMoved(second + Vec2::new(20.0 * step as f32, 0.0))], &mut show);
        }
        assert_eq!(values[0].get(), Some(START), "the second press leaves the previous target unchanged");
        assert_ne!(values[1].get(), Some(START), "the second press in one batch scrubs the new target");
        frames.frame(vec![button(second + Vec2::new(80.0, 0.0), false)], &mut show);
        frames.frame(Vec::new(), &mut show);
        assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the second press commits its fresh scrub");
    }
}

/// Reloading a narrower value reruns layout before the shared column can retain the old preview's width.
#[trial]
fn switching_number_targets_shrinks_a_shared_content_column_in_the_same_frame() {
    use craft_ui::contract::Sizing;
    use craft_ui::layout::ColumnGroup;
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let discards = Rc::new(Cell::new(0));
    let (shown_target, shown_discards) = (target.clone(), discards.clone());
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().show(ui, |ui, _| {
            ColumnGroup::scope(ui, "number widths", |ui, _| {
                NumberField::new("Size", Bind::given(Some(1.0)))
                    .id_salt("size")
                    .edit_target(shown_target.get())
                    .fixed_decimals(0)
                    .sizing(Sizing::Content)
                    .show(ui);
                NumberField::new("Peer", Bind::given(Some(2.0))).fixed_decimals(0).sizing(Sizing::Content).show(ui);
            });
        });
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_discards.set(shown_discards.get() + ui.ctx().output(|output| output.request_discard_reasons.len()));
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the shared-column number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("1000000000000").settle();
    let preview = fixture.by_label("Size").expect("the wide preview");
    let peer = fixture.by_label("Peer").expect("the shared-column peer");
    assert!(preview.rect.width() > field.rect.width(), "the wide preview grows the column");
    assert_eq!(preview.rect.width(), peer.rect.width(), "the peer shares the wide preview's column");
    fixture.idle(3);

    target.set(1);
    discards.set(0);
    fixture.frame(Vec::new());
    assert!(discards.get() > 0, "reloading a narrower value in a shared column requests a discarded pass");
    let switched = fixture.by_label("Size").expect("the reloaded number field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("1"), "the switch reloads the narrower binding");
    assert!(switched.rect.width() < preview.rect.width(), "the shared column shrinks in the target-switch frame");
    let peer = fixture.by_label("Peer").expect("the resized shared-column peer");
    assert!(peer.rect.width() < preview.rect.width(), "the peer also shrinks in the target-switch frame");
}

/// Reloading a target restores the content width in the same frame as its longer value.
#[trial]
fn changing_a_number_fields_edit_target_remeasures_its_content_width() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let shown_target = target.clone();
    let mut fixture = Fixture::new(move |ui| {
        NumberField::new("Size", Bind::given(Some(1e12)))
            .id_salt("size")
            .edit_target(shown_target.get())
            .fixed_decimals(0)
            .sizing(Sizing::Content)
            .show(ui);
    });
    fixture.record_paint().settle();
    let field = fixture.by_label("Size").expect("the content-sized number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("1").settle();
    let preview = fixture.by_label("Size").expect("the short preview");
    assert_eq!(fixture.tree().value_of(preview.node), Some("1"), "typing previews the short value");
    assert!(preview.rect.width() < field.rect.width(), "the short preview takes less room than the binding");

    target.set(1);
    fixture.frame(Vec::new());
    let switched = fixture.by_label("Size").expect("the reloaded number field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("1000000000000"), "the switch frame exposes the longer binding");
    assert!(switched.rect.width() > preview.rect.width(), "the switch frame remeasures the longer binding's content width");
    let painted = fixture.texts().iter().find(|run| run.text == "1000000000000").expect("the longer binding is painted");
    assert!(switched.rect.contains_rect(painted.rect), "the switch-frame field contains the longer value's painted text");
}

/// A size-changing target switch on the last allowed pass schedules another frame for layout.
#[trial]
fn switching_number_targets_requests_a_repaint_when_the_pass_budget_is_exhausted() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let target = Rc::new(Cell::new(0));
    let shown_target = target.clone();
    let repaints = Arc::new(AtomicUsize::new(0));
    let shown_repaints = repaints.clone();
    let mut fixture = Fixture::new(move |ui| {
        let switching = shown_target.get() == 1;
        if switching {
            assert_eq!(ui.ctx().current_pass_index(), 0, "the switch runs in the only allowed pass");
            assert_eq!(shown_repaints.load(Ordering::Relaxed), 0, "no earlier control requested the switch-frame repaint");
        }
        NumberField::new("Size", Bind::given(Some(1e12)))
            .id_salt("size")
            .edit_target(shown_target.get())
            .fixed_decimals(0)
            .sizing(Sizing::Content)
            .show(ui);
        if switching {
            assert!(shown_repaints.load(Ordering::Relaxed) > 0, "a size-changing target switch requests a repaint when no layout pass remains");
        }
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the content-sized number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("1").settle();
    let preview = fixture.by_label("Size").expect("the short preview");
    assert_eq!(fixture.tree().value_of(preview.node), Some("1"), "the old target has a short preview");
    assert!(preview.rect.width() < field.rect.width(), "the preview needs less width than the binding");
    fixture.idle(3);
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    // Count only immediate requests during the field, excluding the editor's delayed caret wakeups and end hooks.
    fixture.ctx().set_request_repaint_callback(move |request| {
        if request.delay.is_zero() {
            repaints.fetch_add(1, Ordering::Relaxed);
        }
    });
    target.set(1);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "the switch exhausts the pass budget");
    assert_eq!(fixture.repaint_delay(), Some(std::time::Duration::ZERO), "layout resumes in an immediate repaint");
    let switched = fixture.by_label("Size").expect("the reloaded number field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("1000000000000"), "the last pass reloads the longer binding");
}

/// A stack narrower than either value's minimum still reruns when the reloaded value needs more width.
#[trial]
fn a_number_field_in_a_narrow_stack_discards_a_pass_when_the_targets_natural_width_changes() {
    use craft_ui::contract::Sizing;
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let discards = Rc::new(Cell::new(0));
    let (shown_target, shown_discards) = (target.clone(), discards.clone());
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(ui.cursor().min, Vec2::new(1.0, 100.0));
        Stack::new().show_at(ui, rect, |ui, _| {
            NumberField::new("Size", Bind::given(Some(1e12)))
                .id_salt("size")
                .edit_target(shown_target.get())
                .fixed_decimals(0)
                .sizing(Sizing::Content)
                .show(ui);
        });
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_discards.set(shown_discards.get() + ui.ctx().output(|output| output.request_discard_reasons.len()));
        }
    });
    fixture.record_paint().settle();
    let field = fixture.by_label("Size").expect("the number field in a narrow stack");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("111111").settle();
    let preview = fixture.by_label("Size").expect("the shorter preview");
    assert_eq!(fixture.tree().value_of(preview.node), Some("111111"), "typing previews the shorter value");
    assert!(preview.rect.width() > 1.0, "the preview's minimum width exceeds the stack's room");
    assert!(preview.rect.width() < field.rect.width(), "the binding needs more width than the preview");
    fixture.idle(3);
    assert_eq!(fixture.passes(), 1, "the narrow-stack preview has settled");

    target.set(1);
    discards.set(0);
    fixture.frame(Vec::new());
    // The stack clips the wider value, so check the layout rerun rather than requiring its text to be painted.
    assert!(discards.get() > 0, "reloading a wider value beyond the stack's room requests a discarded pass");
    let switched = fixture.by_label("Size").expect("the reloaded number field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("1000000000000"), "the switch frame reloads the longer binding");
    assert!(switched.rect.width() > preview.rect.width(), "the switch frame grows beyond the old value's minimum width");
}

/// A fixed rectangle keeps its placement when a target switch reloads a wider value.
#[trial]
fn a_number_field_at_a_fixed_rect_switches_targets_without_discarding_a_pass() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let discards = Rc::new(Cell::new(0));
    let (shown_target, shown_discards) = (target.clone(), discards.clone());
    let mut fixture = Fixture::new(move |ui| {
        let rect = Rect::from_min_size(ui.cursor().min, Vec2::new(300.0, 40.0));
        NumberField::new("Size", Bind::given(Some(1e12)))
            .id_salt("size")
            .edit_target(shown_target.get())
            .fixed_decimals(0)
            .sizing(Sizing::Content)
            .show_at(ui, rect);
        if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
            shown_discards.set(shown_discards.get() + ui.ctx().output(|output| output.request_discard_reasons.len()));
        }
    });
    fixture.record_paint().settle();
    let field = fixture.by_label("Size").expect("the number field at a fixed rectangle");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("1").settle();
    assert_eq!(fixture.tree().value_of(field.node), Some("1"), "typing previews the short value");
    fixture.idle(3);
    assert_eq!(fixture.passes(), 1, "the fixed-rectangle preview has settled");

    target.set(1);
    discards.set(0);
    fixture.frame(Vec::new());
    assert_eq!(discards.get(), 0, "reloading a wider value at a fixed rectangle requests no discarded pass");
    assert_eq!(fixture.passes(), 1, "reloading a wider value at a fixed rectangle needs no discarded pass");
    let switched = fixture.by_label("Size").expect("the reloaded number field");
    assert_eq!(fixture.tree().value_of(switched.node), Some("1000000000000"), "the target switch reloads the longer binding");
    assert_eq!(switched.rect, field.rect, "the fixed-rectangle field keeps its placement");
    let painted = fixture.texts().iter().find(|run| run.text == "1000000000000").expect("the longer binding is painted");
    assert!(switched.rect.contains_rect(painted.rect), "the fixed rectangle contains the reloaded value's painted text");
}

/// A mixed target gets its own generated placeholder when its parts replace a numeric scrub preview.
#[trial]
fn changing_a_number_fields_edit_target_recomputes_its_mixed_placeholder() {
    use craft_behavior::Mixed;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for mixed_word in [false, true] {
        let target = Rc::new(Cell::new(0));
        let shown_target = target.clone();
        let mut fixture = Fixture::new(move |ui| {
            Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
                let value = if shown_target.get() == 0 { Mixed::Same(Some(START)) } else { Mixed::Mixed };
                NumberField::new("Size", Bind::given(value))
                    .id_salt("size")
                    .edit_target(shown_target.get())
                    .automatic(true)
                    .mixed_word(mixed_word)
                    .scrub_by_label()
                    .show(ui);
            });
        });
        fixture.record_paint().settle();
        let field = fixture.by_label("Size").expect("the number field");
        let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
        fixture.drag_hold_at(label, Vec2::new(40.0, 0.0)).settle();
        assert_ne!(fixture.tree().value_of(field.node), Some("10"), "the caption creates a numeric preview");

        target.set(1);
        fixture.frame(Vec::new());
        let expected = if mixed_word { "Mixed" } else { "\u{2014}" };
        assert!(fixture.texts().iter().any(|run| run.text == expected), "the switch frame paints the mixed target's placeholder");
        assert!(!fixture.texts().iter().any(|run| run.text == "Auto"), "the mixed target does not paint the automatic placeholder");
        fixture.release_at(label + Vec2::new(40.0, 0.0)).settle();
    }
}

/// A pending caption press blocks only scrubbing after a target switch, so typing still previews on the binding.
#[trial]
fn typing_reaches_the_new_number_edit_target_while_an_old_caption_press_is_pending() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let model = &shown_values[shown_target.get()];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_id.set(out.response.id);
            model.set(value);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).settle();
    let text_id = fixture.focused().expect("the field's text part has keyboard focus");
    let label = fixture.by_role(Role::LABEL).first().cloned().expect("the side label");
    fixture.press(&label).settle();
    craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id.get()));
    fixture.frame(Vec::new());
    assert_eq!(fixture.focused(), Some(text_id), "the field's text part receives focus while the caption press stays held");
    assert!(events.borrow().is_empty(), "the held press below the drag threshold starts no gesture");
    events.borrow_mut().clear();

    target.set(1);
    fixture.frame(Vec::new());
    fixture.key(Key::A, Modifiers::COMMAND).type_text("23").settle();
    assert_eq!(values[0].get(), Some(START), "typing leaves the previous target alone");
    assert_eq!(values[1].get(), Some(23.0), "typing previews on the new binding before release or Enter");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value == 23.0)),
        "typing emits a live update while the caption button stays down"
    );
    events.borrow_mut().clear();
    fixture.release_at(label.center()).settle();
    assert!(!events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the old caption release does not commit typing");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(23.0), "Enter retains the new target's typed value");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "Enter commits the typing run");
}

/// A running caption scrub blocks only its carried press after a target switch; keyboard previews stay live.
#[trial]
fn typing_reaches_the_new_number_target_in_the_switch_and_release_passes_of_a_held_caption_scrub() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let pass_values = Rc::new(RefCell::new(Vec::new()));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let (shown_id, shown_pass_values) = (id.clone(), pass_values.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let current = shown_target.get();
            let mut value = shown_values[current].get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).scrub_by_label().show(ui);
            shown_id.set(out.response.id);
            shown_values[current].set(value);
            shown_events.borrow_mut().extend(out.edit.events);
            if current == 1 && !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                shown_pass_values.borrow_mut().push(value);
            }
        });
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).settle();
    let text_id = fixture.focused().expect("the text part has keyboard focus");
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    let release = label + Vec2::new(40.0, 0.0);
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the old caption scrub previews a value");
    craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id.get()));
    fixture.frame(Vec::new());
    assert_eq!(fixture.focused(), Some(text_id), "the text part receives focus during the caption scrub");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })),
        "the caption scrub remains running before the switch"
    );
    let previous = values[0].get();
    values[1].set(previous);
    events.borrow_mut().clear();

    target.set(1);
    fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), Event::Text("23".into())]);
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the caption press stays held during the switch");
    assert_eq!(pass_values.borrow().first().copied(), Some(Some(23.0)), "switch-pass typing previews on the new binding while the old scrub is held");
    assert_eq!(values[1].get(), Some(23.0), "the new binding receives the switch-pass preview live");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the switch cancels the old scrub");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value == 23.0)),
        "switch-pass typing emits a live update while the old caption press is held"
    );
    let typing = events
        .borrow()
        .iter()
        .find_map(|event| match event {
            EditEvent::Update { id, value: Some(value), .. } if *value == 23.0 => Some(*id),
            _ => None,
        })
        .expect("the switch-pass update names its typing gesture");
    events.borrow_mut().clear();
    pass_values.borrow_mut().clear();

    fixture.frame(vec![
        Event::PointerButton { pos: release, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        key_press(Key::A, Modifiers::COMMAND),
        Event::Text("37".into()),
    ]);
    assert_eq!(pass_values.borrow().first().copied(), Some(Some(37.0)), "release-pass typing previews on the new binding before the gesture gate");
    assert_eq!(values[1].get(), Some(37.0), "the new binding receives the release-pass preview live");
    assert_eq!(values[0].get(), previous, "both keyboard previews leave the old binding unchanged");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { id, value: Some(value), .. } if *value == 37.0 && *id == typing)),
        "release-pass typing continues the switch-pass typing gesture"
    );
    assert!(!events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the old caption release does not commit typing");
    events.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { id, after: Some(value), .. } if *value == 37.0 && *id == typing)),
        "Enter commits the same typing gesture"
    );
}

/// Releasing an old caption scrub during a target switch lets typing update the new binding in that pass.
#[trial]
fn typing_reaches_the_new_number_edit_target_when_the_old_caption_scrub_releases() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let switched_values = Rc::new(RefCell::new(Vec::new()));
    let shown_switched_values = switched_values.clone();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let model = &shown_values[shown_target.get()];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            shown_id.set(out.response.id);
            model.set(value);
            shown_events.borrow_mut().extend(out.edit.events);
            if shown_target.get() == 1 && !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                shown_switched_values.borrow_mut().push(value);
            }
        });
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).settle();
    let text_id = fixture.focused().expect("the field's text part has keyboard focus");
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    let release = label + Vec2::new(40.0, 0.0);
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the old caption scrub previews a value");
    craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id.get()));
    fixture.frame(Vec::new());
    assert_eq!(fixture.focused(), Some(text_id), "the text part receives focus during the caption scrub");
    let previous = values[0].get();
    events.borrow_mut().clear();

    target.set(1);
    fixture.frame(vec![
        Event::PointerButton { pos: release, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        key_press(Key::A, Modifiers::COMMAND),
        Event::Text("23".into()),
    ]);
    assert_eq!(switched_values.borrow().first().copied(), Some(Some(23.0)), "typing updates the new binding in the old scrub's release pass");
    assert_eq!(values[1].get(), Some(23.0), "the new binding retains the release-pass typing");
    assert_eq!(values[0].get(), previous, "release-pass typing leaves the previous target alone");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value == 23.0)),
        "release-pass typing emits a live update for the new target"
    );
    assert!(!events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the old caption release does not commit the new draft");
    events.borrow_mut().clear();
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).settle();
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { after: Some(value), .. } if *value == 23.0)),
        "Enter commits the new target's draft"
    );
}

/// Disabling caption scrubbing during a target switch leaves typing live under the old scrub's held press.
#[trial]
fn typing_reaches_the_new_number_edit_target_when_caption_scrubbing_is_disabled() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::ScrubDrags;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let switched_values = Rc::new(RefCell::new(Vec::new()));
    let shown_switched_values = switched_values.clone();
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let shown_id = id.clone();
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let current = shown_target.get();
            let mut value = shown_values[current].get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).scrub_by_label().show(ui);
            shown_id.set(out.response.id);
            shown_values[current].set(value);
            shown_events.borrow_mut().extend(out.edit.events);
            if current == 1 && !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                shown_switched_values.borrow_mut().push(value);
            }
        });
    });
    fixture.root_value(ScrubDrags::FieldAndLabel).settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).settle();
    let text_id = fixture.focused().expect("the text part has keyboard focus");
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the old caption scrub previews a value");
    craft_ui::runtime::focus::request(fixture.ctx(), craft_ui::runtime::focus::FocusTarget::Id(id.get()));
    fixture.frame(Vec::new());
    assert_eq!(fixture.focused(), Some(text_id), "the text part receives focus during the caption scrub");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })),
        "the caption scrub remains running before the switch"
    );
    let previous = values[0].get();
    values[1].set(previous);
    events.borrow_mut().clear();

    target.set(1);
    fixture.root_value(ScrubDrags::Off).frame(vec![key_press(Key::A, Modifiers::COMMAND), Event::Text("23".into())]);
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the old caption press stays held in the switch pass");
    assert_eq!(switched_values.borrow().first().copied(), Some(Some(23.0)), "disabling caption scrubbing keeps switch-pass typing live");
    assert_eq!(values[1].get(), Some(23.0), "the new binding receives the keyboard preview");
    assert_eq!(values[0].get(), previous, "typing leaves the previous binding unchanged");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the switch cancels the old scrub");
    assert!(
        events.borrow().iter().any(|event| matches!(event, EditEvent::Update { value: Some(value), .. } if *value == 23.0)),
        "switch-pass typing emits a live update for the new target"
    );
}

/// A caption press delivered before a discarded pass stays blocked when the rerun switches targets.
#[trial]
fn changing_a_number_fields_edit_target_on_a_rerun_blocks_the_old_caption_press() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let switch_on_rerun = Rc::new(Cell::new(false));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_switch, shown_events) = (target.clone(), switch_on_rerun.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let out = NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            if !ui.is_sizing_pass() && !craft_ui::testing::is_measuring(ui.ctx()) {
                shown_events.borrow_mut().extend(out.edit.events);
                if shown_switch.replace(false) {
                    shown_target.set(1);
                    ui.ctx().request_discard("the target switches on the rerun after the caption press is delivered");
                }
            }
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    fixture.frame(vec![Event::PointerMoved(label)]);
    events.borrow_mut().clear();
    switch_on_rerun.set(true);
    fixture.frame(vec![Event::PointerButton { pos: label, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    assert!(fixture.passes() > 1, "the press frame reruns with the new edit target");
    assert_eq!(target.get(), 1, "the rerun shows the new target");
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(label + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    assert!(events.borrow().is_empty(), "the caption press delivered before the rerun starts no scrub on the new target");
    fixture.release_at(label + Vec2::new(80.0, 0.0)).settle();
    assert!(events.borrow().is_empty(), "the caption press delivered before the rerun commits nothing on release");
    fixture.drag_at(label, Vec2::new(40.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "a fresh caption press scrubs after the rerun");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh caption press commits after the rerun");
}

/// A caption press first sensed in the switch frame starts a scrub on the new target.
#[trial]
fn a_fresh_caption_press_in_the_target_switch_frame_scrubs_the_new_number_target() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let model = &shown_values[shown_target.get()];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
            model.set(value);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("23").settle();
    assert_eq!(values[0].get(), Some(23.0), "typing previews on the previous target");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the previous target has an open typing edit");
    assert!(!events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "typing remains uncommitted");
    // Equal bindings keep the typing edit open until the edit target changes.
    values[1].set(values[0].get());
    events.borrow_mut().clear();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    fixture.frame(vec![Event::PointerMoved(label)]);
    target.set(1);
    fixture.frame(vec![Event::PointerButton { pos: label, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the target switch cancels the open typing edit");
    events.borrow_mut().clear();
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(label + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    assert_eq!(values[0].get(), Some(23.0), "the fresh press leaves the previous target alone");
    assert_ne!(values[1].get(), Some(23.0), "the fresh press scrubs the new binding");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "the fresh press begins a scrub");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the fresh press previews a value");
    fixture.release_at(label + Vec2::new(80.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the fresh press commits the scrub");
}

/// A fresh caption press can scrub a different binding when the switch cancels an open typing edit.
#[trial]
fn a_fresh_caption_press_scrubs_a_different_number_target_after_typing() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::testing::pointer::press;
    use std::rc::Rc;

    const NEXT: f64 = 50.0;
    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(NEXT))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let current = shown_target.get();
            let mut value = shown_values[current].get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).scrub_by_label().show(ui);
            shown_values[current].set(value);
            shown_events.borrow_mut().extend(out.edit.events);
        });
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("23").settle();
    assert_eq!(values[0].get(), Some(23.0), "typing previews on the old binding");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the old target has an open typing edit");
    assert!(
        !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. })),
        "the typing edit remains open before the switch"
    );
    assert_ne!(values[0].get(), values[1].get(), "the new binding differs from the open typing preview");
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label");
    fixture.frame(vec![Event::PointerMoved(label)]);
    events.borrow_mut().clear();

    target.set(1);
    fixture.frame(vec![press(label)]);
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the switch cancels the old typing edit");
    events.borrow_mut().clear();
    for step in 1..=4 {
        fixture.frame(vec![Event::PointerMoved(label + Vec2::new(20.0 * step as f32, 0.0))]).settle();
    }
    assert_ne!(values[1].get(), Some(NEXT), "the first fresh caption drag scrubs the different binding after an open typing edit");
    assert_eq!(values[0].get(), Some(23.0), "the fresh caption drag leaves the old binding unchanged");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Begin { .. })), "the first fresh drag begins a scrub");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Update { .. })), "the first fresh drag previews a value");
    fixture.release_at(label + Vec2::new(80.0, 0.0)).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the first fresh drag commits its scrub");
}

/// A target switch restores the caption's hit region and paint together when a wide scrub preview compressed its gap.
#[trial]
fn switching_number_targets_keeps_the_inside_caption_hit_region_aligned_with_paint() {
    use craft_ui::contract::Sizing;
    use craft_ui::testing::{Fixture, layout::in_region};
    use craft_ui::text::StepArrows;
    use std::rc::Rc;

    let mut compressed = false;
    for width in (64..=160).step_by(8) {
        let target = Rc::new(Cell::new(0));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_target, shown_id) = (target.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            let rect = Rect::from_min_size(ui.next_widget_position(), Vec2::new(width as f32, 40.0));
            in_region(ui, rect, |ui| {
                let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("W"))).layout(FieldLayout::Inside).scrub(true);
                Field::new("Width").side(side).show(ui, |ui, _| {
                    let out = NumberField::new("Width", Bind::given(Some(START)))
                        .id_salt("width")
                        .edit_target(shown_target.get())
                        .sizing(Sizing::FillWidth)
                        .step_arrows(StepArrows::Leading)
                        .step(1e12)
                        .fixed_decimals(0)
                        .scrub_by_label()
                        .show(ui);
                    shown_id.set(out.response.id);
                });
            });
        });
        fixture.record_paint().settle();
        let initial = fixture.part_rect(id.get(), InsideLabel::PART).expect("the inside caption's hit region");
        fixture.drag_hold_at(initial.center(), Vec2::new(40.0, 0.0)).settle();
        let preview = fixture.part_rect(id.get(), InsideLabel::PART).expect("the preview caption's hit region");
        if initial.center().distance(preview.center()) <= 0.5 {
            fixture.release_at(initial.center() + Vec2::new(40.0, 0.0));
            continue;
        }
        compressed = true;
        target.set(1);
        fixture.frame(Vec::new());
        let painted = fixture.texts().iter().find(|run| run.text == "W").map(|run| run.rect).expect("the switch-frame caption is painted");
        let field = fixture.by_label("Width").expect("the switch-frame field has an accessibility node");
        assert_eq!(fixture.tree().value_of(field.node), Some("10"), "accessibility exposes the new target's value");
        // The next pass moves the switch frame's registered shapes into the record part_rect reads.
        let max_passes = fixture.ctx().options(|options| options.max_passes);
        fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        fixture.frame(Vec::new());
        fixture.ctx().options_mut(|options| options.max_passes = max_passes);
        let hit = fixture.part_rect(id.get(), InsideLabel::PART).expect("the switch-frame caption's hit region");
        assert!(hit.contains_rect(painted), "the switch-frame hit region contains its painted caption: {hit:?} {painted:?}");
        assert!(hit.center().distance(initial.center()) < 0.5, "the switch-frame hit region restores the new value's caption placement");
        fixture.release_at(initial.center() + Vec2::new(40.0, 0.0)).settle();
    }
    assert!(compressed, "a narrow field moves the caption when a wide preview removes its gap");
}

/// A canceled caption scrub stops hiding the pointer while its press stays held after the edit target changes.
#[trial]
fn changing_a_number_fields_edit_target_stops_hiding_its_caption_scrub_cursor() {
    use craft_behavior::{Cursor, PaintedCursor};
    use craft_ui::contract::Role;
    use craft_ui::runtime::cursor;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let shown_target = target.clone();
    let mut fixture = Fixture::new(move |ui| {
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            NumberField::new("Size", Bind::given(Some(START))).id_salt("size").edit_target(shown_target.get()).scrub_by_label().show(ui);
        });
    });
    fixture.settle();
    let label = fixture.by_role(Role::LABEL).first().map(|target| target.center()).expect("the side label is shown");
    let hidden = Some(Cursor::Painted(PaintedCursor::Hidden));
    fixture.drag_hold_at(label, Vec2::new(40.0, 0.0));
    assert_eq!(cursor::current(fixture.ctx()), hidden, "the running scrub hides the pointer");

    target.set(1);
    fixture.frame(Vec::new());
    assert_ne!(cursor::current(fixture.ctx()), hidden, "the canceled scrub leaves the pointer visible while held");
    fixture.settle();
    assert_ne!(cursor::current(fixture.ctx()), hidden, "the pointer stays visible after the held press settles");
    let end = label + Vec2::new(80.0, 0.0);
    fixture.frame(vec![Event::PointerMoved(end)]).settle();
    assert_ne!(cursor::current(fixture.ctx()), hidden, "further held movement leaves the pointer visible");
    fixture.release_at(end).settle();
}

/// The editor's Undo and Redo belong to the object being edited, even when the next object has the same value.
#[trial]
fn changing_a_number_fields_edit_target_discards_the_old_objects_undo_history() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0));
    let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
    let (shown_target, shown_values) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let model = &shown_values[current];
        let mut value = model.get();
        NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
        model.set(value);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
    assert!(fixture.texts().iter().any(|text| text.text == "9+9"));
    // Advance the fixture's manual clock so the editor seals this typing group in its history.
    fixture.advance(2.0).settle();
    fixture.type_text("+1").advance(2.0).settle();
    assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"));
    target.set(1);
    fixture.settle();
    assert!(!fixture.texts().iter().any(|text| text.text == "9+9"));

    for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
        fixture.key(Key::Z, modifiers).settle();
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("9+9")), "Undo and Redo cannot restore another object's draft");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "neither object adopts the old draft");
    }
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)), "the new object still accepts a fresh edit");
}

/// The app's Undo puts back the value a committed edit replaced. That is a host write, so it ends the field's typed
/// history: refocused, Undo and Redo in the field cannot bring the reverted text back, and Enter commits nothing of it.
#[trial]
fn an_app_undo_then_refocus_cannot_reapply_the_reverted_value() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let model = Rc::new(Cell::new(Some(20.0)));
    let shown = model.clone();
    let mut other = Some(5.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shown.get();
        NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").show(ui);
        shown.set(value);
        // Somewhere for Tab to take the focus.
        NumberField::new("Other", Bind::bound(&mut other)).id_salt("other").show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("9+9").advance(2.0).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(model.get(), Some(18.0), "the focus loss commits the sum");
    // The app's Undo takes the commit back.
    model.set(Some(20.0));
    fixture.advance(2.0).settle();
    fixture.click(&field).settle();
    for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT] {
        fixture.key(Key::Z, modifiers).settle();
        assert!(
            !fixture.texts().iter().any(|text| text.text == "18" || text.text.starts_with("9+9")),
            "the field's Undo and Redo do not bring back the reverted value ({modifiers:?})"
        );
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(model.get(), Some(20.0), "the app's Undo stands");
}

/// Reappearing after a hidden pass forgets the old object's editor history and composition, even for equal values.
#[trial]
fn a_hidden_number_field_discards_the_old_objects_history_when_switching_targets() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for composing in [false, true] {
        let visible = Rc::new(Cell::new(true));
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let (shown_visible, shown_target, shown_values, shown_id) = (visible.clone(), target.clone(), values.clone(), id.clone());
        let mut fixture = Fixture::new(move |ui| {
            if !shown_visible.get() {
                return;
            }
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            let out = NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            shown_id.set(out.response.id);
            model.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("9+9").settle();
        // Seal separate typing groups using only the fixture's manual clock.
        fixture.advance(2.0).settle();
        fixture.type_text("+1").advance(2.0).settle();
        assert!(fixture.texts().iter().any(|text| text.text == "9+9+1"));
        if composing {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "99".into(), active_range_chars: None })]).settle();
            assert!(fixture.texts().iter().any(|text| text.text.contains("99")), "A has a live composition");
        }
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)));

        let stable = id.get();
        visible.set(false);
        fixture.idle(1);
        assert!(fixture.by_label("Size").is_none(), "the field is hidden for a pass");
        target.set(1);
        visible.set(true);
        fixture.settle();
        let field = fixture.by_label("Size").expect("the reappearing number field");
        assert_eq!(id.get(), stable, "the same widget edits B");
        fixture.click(&field).settle();
        assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == stable), "B can be refocused");
        assert!(!fixture.texts().iter().any(|text| text.text.starts_with("9+9") || text.text.contains("99")));
        if composing {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("99".into()))]).settle();
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "Enter cannot adopt A's draft or composition");

        for modifiers in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT, Modifiers::COMMAND] {
            fixture.key(Key::Z, modifiers).settle();
            assert!(
                !fixture.texts().iter().any(|text| text.text.starts_with("9+9") || text.text.contains("99")),
                "Undo and Redo cannot restore A's draft"
            );
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "neither object adopts A's draft");
        }
        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(13.0)), "B still accepts fresh input");
    }
}

/// A composition begun for one object cannot commit into another object through the same field.
#[trial]
fn changing_a_number_fields_edit_target_discards_the_old_objects_composition() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (leave, queued) in [(false, true), (false, false), (true, false)] {
        let target = Rc::new(Cell::new(0));
        let values = Rc::new([Cell::new(Some(START)), Cell::new(Some(START))]);
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut other = String::new();
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let model = &shown_values[current];
            let mut value = model.get();
            NumberField::new("Size", Bind::bound(&mut value)).id_salt("size").edit_target(current).show(ui);
            model.set(value);
            craft_ui::text::TextField::new("Other", Bind::bound(&mut other)).show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).settle();
        fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "99".into(), active_range_chars: None })]).settle();
        assert!(fixture.texts().iter().any(|text| text.text.contains("99")), "the old object has a live preedit");
        target.set(1);
        if queued {
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Preedit { text: "88".into(), active_range_chars: None })]).settle();
            assert!(!fixture.texts().iter().any(|text| text.text.contains("88")), "preedit queued in the switch frame belongs to the old target");
        }
        if leave {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
        } else {
            fixture.settle();
            fixture.frame(vec![Event::Ime(egui::ImeEvent::Commit("99".into()))]).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
        assert_eq!((values[0].get(), values[1].get()), (Some(START), Some(START)), "the old composition cannot reach the new target (leave={leave})");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("13").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values[1].get(), Some(13.0), "the new target still accepts fresh input");
    }
}

/// Opt-in float channels use the ordinary number field, including focus, stepping, scrubbing and accessibility.
type ExactNumber = (craft_ui::testing::Fixture, std::rc::Rc<RefCell<Option<f64>>>, std::rc::Rc<Cell<Option<egui::Id>>>);

fn exact_number(start: f32) -> ExactNumber {
    let value = std::rc::Rc::new(RefCell::new(Some(f64::from(start))));
    let owner = std::rc::Rc::new(Cell::new(None));
    let shown = std::rc::Rc::clone(&value);
    let field_owner = std::rc::Rc::clone(&owner);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let field = NumberField::new("Exact", Bind::bound(&mut *held))
            .round_trip_f32(true)
            .sizing(craft_ui::contract::Sizing::Content)
            .step(1.0)
            .snap_typed(true)
            .commit_decimals(0)
            .fixed_decimals(0)
            .id_salt("exact");
        field_owner.set(Some(field.show(ui).response.id));
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    (fixture, value, owner)
}

#[trial]
fn exact_float_focus_and_typed_edits_do_not_snap_or_round_components() {
    let tiny = 1e-8_f32;
    let (mut fixture, value, _) = exact_number(tiny);
    let target = fixture.by_label("Exact").expect("the exact field");
    fixture.click(&target).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(f64::from(tiny)), "focus and blur retain every component bit");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("-").settle();
    assert_eq!(*value.borrow(), Some(f64::from(tiny)), "a partial draft retains the last finite component");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    for (text, expected) in [("0.1234567", 0.1234567_f32), ("2.5", 2.5), ("-0.25", -0.25)] {
        fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(expected)), "{text}");
    }
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text(&"9".repeat(100)).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(-0.25), "an overflowing draft never replaces a finite component");

    // All digits remain in the editor and accessibility value when the number cell scrolls them.
    for number in [f32::MIN, f32::MAX, f32::from_bits(1)] {
        let (mut fixture, value, _) = exact_number(number);
        let field = fixture.by_label("Exact").expect("the exact field");
        let ordinary = fixture.by_label("Other").expect("the ordinary number cell");
        let text = number.to_string();
        assert!(field.rect.width() <= ordinary.rect.width(), "exact text keeps the ordinary number-cell width");
        assert_eq!(fixture.tree().value_of(field.node), Some(text.as_str()), "accessibility retains every exact digit");
        fixture.click(&field).key(Key::Home, Modifiers::NONE).key(Key::End, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(number)), "moving through the long text changes no bits");
        fixture.key(Key::Backspace, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
        let shortened = text[..text.len() - 1].parse::<f32>().expect("removing the last digit leaves a finite number");
        assert_eq!(*value.borrow(), Some(f64::from(shortened)), "End reaches the last digit of the scrolling editor");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&text).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), Some(f64::from(number)), "typing the complete spelling restores every component bit");
    }

    // Picas stored and Points shown have an exact scale of 12, but shortest-f32 display text still loses a bit
    // when parsed and divided. Neither focus/blur nor committing that unchanged text is a stored-value edit.
    let stored = f64::from(1.5000002_f32);
    let value = std::rc::Rc::new(RefCell::new(Some(stored)));
    let host = std::rc::Rc::clone(&value);
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut held = host.borrow_mut();
        let lengths = craft_ui::runtime::env::LengthUnits::new(UnitKind::Picas, UnitKind::Points, 72.0);
        NumberField::length("Exact length", Bind::bound(&mut *held), lengths).round_trip_f32(true).show(ui);
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    let target = fixture.by_label("Exact length").expect("the scaled exact field");
    fixture.click(&target).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(stored), "focus and blur preserve the original stored f32 across a length scale");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("18.000004").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(stored), "unchanged shortest shown text maps to the original stored f32");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("21").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(1.75), "a changed shown value still edits the stored value");
    fixture.click(&target).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), None, "empty text still clears an optional exact length");
}

#[trial]
fn exact_float_steps_wheel_scrub_and_accessibility_keep_the_fractional_origin() {
    use craft_ui::testing::focus::{AccessActionKind, set_value};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    let origin = 0.1234567_f32;
    let (mut fixture, value, owner) = exact_number(origin);
    let target = fixture.by_label("Exact").expect("the exact field");
    fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(f64::from((f64::from(origin) + 1.0) as f32)));
    fixture.access(AccessActionKind::Decrement, &target).settle();
    let back = value.borrow().expect("a number") as f32;
    assert!((back - origin).abs() < 1e-7, "stepping back retains the fraction within f32 arithmetic");
    fixture.frame(vec![set_value(owner.get().expect("the field owner"), f64::from(origin))]).settle();
    fixture.frame(vec![moved(target.rect.center()), wheel_lines(1.0)]).settle();
    assert_eq!(*value.borrow(), Some(f64::from((f64::from(origin) + 1.0) as f32)), "a wheel notch adds a step instead of snapping to a grid");
    for invalid in [f64::NAN, f64::INFINITY, f64::MAX] {
        let before = *value.borrow();
        fixture.frame(vec![set_value(owner.get().expect("the field owner"), invalid)]).settle();
        assert_eq!(*value.borrow(), before, "a non-finite float set is refused");
    }
    let (mut zero, zero_value, _) = exact_number(0.0);
    let (mut fractional, fractional_value, _) = exact_number(origin);
    let a = zero.by_label("Exact").expect("the zero field").rect.center();
    let b = fractional.by_label("Exact").expect("the fractional field").rect.center();
    zero.drag_at(a, Vec2::new(30.0, 0.0)).settle();
    fractional.drag_at(b, Vec2::new(30.0, 0.0)).settle();
    let delta = fractional_value.borrow().expect("fractional number") - zero_value.borrow().expect("zero number");
    assert!((delta - f64::from(origin)).abs() < 2e-6, "scrubbing is relative to the unrounded component");
    assert_ne!(*zero_value.borrow(), Some(0.0), "the drag actually scrubs");
}

#[trial]
fn exact_float_checks_draft_range_before_rounding() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::RangeAlert;
    use std::rc::Rc;
    for (maximum, input, inside, whole, expected) in
        [(0.1, "0.1", true, false, 0.1), (10.0, "10.0000001", false, false, 10.0), (10.4, "10.45", false, true, 10.0)]
    {
        let initial = Some(0.0625);
        let value = Rc::new(Cell::new(initial));
        let alerts: Rc<RefCell<Vec<RangeAlert>>> = Rc::default();
        let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Amount", Bind::bound(&mut now))
                .range(0.0..=maximum)
                .round_trip_f32(true)
                .commit_outside_range()
                .whole_only(whole)
                .show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range);
        });
        fixture.settle();
        let amount = fixture.by_label("Amount").expect("the field");
        fixture.click(&amount).key(Key::A, Modifiers::COMMAND).type_text(input).settle();
        assert_eq!(value.get() != initial, inside, "live value for {input}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let committed = value.get().expect("the committed value");
        assert!(committed <= maximum && (expected - committed).abs() < 1e-7, "committed {input} to {committed}");
        let alerts = alerts.borrow();
        assert_eq!(alerts.len(), usize::from(!inside), "alerts for {input}: {alerts:?}");
        if let Some(alert) = alerts.first() {
            assert_eq!(alert.typed, input.parse::<f64>().expect("a decimal input"));
        }
    }
}

#[trial]
fn exact_float_scaled_draft_commits_the_range_endpoint() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    let start = Some(f64::from(0.02_f32));
    let maximum = f64::from(0.03_f32);
    let value = Rc::new(Cell::new(start));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let lengths = LengthUnits::new(UnitKind::Inches, UnitKind::Points, 72.0);
        NumberField::length("Length", Bind::bound(&mut now), lengths).range(0.0..=maximum).round_trip_f32(true).commit_outside_range().show(ui);
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Length").expect("the field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("2.15999996").settle();
    assert_eq!(value.get(), start, "the draft exceeds the upper bound in points");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(maximum));
}

#[trial]
fn exact_float_writes_stay_inside_a_nonrepresentable_range_endpoint() {
    use craft_ui::testing::Fixture;
    use craft_ui::testing::focus::set_value;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::rc::Rc;
    let value = Rc::new(RefCell::new(Some(0.05)));
    let held = Rc::clone(&value);
    let owner = Rc::new(Cell::new(None));
    let field_owner = Rc::clone(&owner);
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        let out = NumberField::new("Bounded exact", Bind::bound(&mut *now)).range(0.0..=0.1).step(1.0).round_trip_f32(true).show(ui);
        field_owner.set(Some(out.response.id));
        let mut other = Some(0.0);
        NumberField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    for action in 0..5 {
        *value.borrow_mut() = Some(0.05);
        fixture.settle();
        let target = fixture.by_label("Bounded exact").expect("the bounded field");
        match action {
            0 => {
                fixture.frame(vec![set_value(owner.get().unwrap(), 0.1)]).settle();
            }
            1 => {
                fixture.click(&target).key(Key::ArrowUp, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
            }
            2 => {
                // A plain wheel belongs to the focused field; the previous Tab focused Other.
                fixture.click(&target).frame(vec![moved(target.rect.center()), wheel_lines(1.0)]).settle();
            }
            3 => {
                fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("0.1").key(Key::Tab, Modifiers::NONE).settle();
            }
            _ => {
                fixture.drag_at(target.rect.center(), Vec2::new(30.0, 0.0)).settle();
            }
        }
        let actual = value.borrow().expect("a finite component");
        assert!((0.0..=0.1).contains(&actual), "input route {action} escaped the configured range: {actual}");
        assert_eq!(actual, f64::from(actual as f32), "input route {action}: the in-range value remains exactly representable as f32");
        assert!(actual > 0.05, "input route {action} really changed the value");
    }

    for (range, held) in [(1e39..=2e39, 1e39), (-2e39..=-1e39, -1e39)] {
        for exact in [false, true] {
            let value = Rc::new(RefCell::new(None::<f64>));
            let host = Rc::clone(&value);
            let range = range.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = host.borrow_mut();
                NumberField::new("Outside f32", Bind::bound(&mut *now)).range(range.clone()).round_trip_f32(exact).show(ui);
                let mut other = None::<f64>;
                NumberField::new("Other", Bind::bound(&mut other)).show(ui);
            });
            fixture.settle();
            let field = fixture.by_label("Outside f32").expect("the field with no representable f32 in its range");
            fixture.click(&field).type_text("1").key(Key::Tab, Modifiers::NONE).settle();
            if exact {
                assert_eq!(*value.borrow(), None, "typed exact input must refuse an unrepresentable interval");
            } else {
                assert_eq!(*value.borrow(), Some(held), "default f64 range holding remains unchanged");
            }
        }
    }
}

/// A click on the text of a font size box (`PresetClick::OpensList`) opens its presets list, by pointer and by an
/// accessibility click alike; a plain field with presets keeps the click for the caret.
#[trial]
fn a_click_on_the_text_opens_the_presets_list_when_the_field_asks_for_it() {
    use craft_ui::testing::Fixture;
    use craft_ui::text::PresetClick;
    let open_after_click = |preset_click: PresetClick| {
        let presets: Vec<Entry<NumberPick>> = [8, 12, 18].map(|n| Entry::new(NumberPick::Number(f64::from(n)), format!("{n}"))).to_vec();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = Some(START);
            NumberField::new("Size", Bind::bound(&mut now)).id_salt("size").presets(&presets).preset_click(preset_click).show(ui);
        });
        fixture.in_room(craft_ui::testing::Room::Window);
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        fixture.by_label("12").is_some()
    };
    assert!(!open_after_click(PresetClick::Caret), "a plain field keeps a click on its text for the caret");
    assert!(open_after_click(PresetClick::OpensList), "a font size box opens its list on a click on its text");
}

/// Preset names must not reopen the alphabet when the host explicitly requests numeric insertion.
#[trial]
fn numeric_only_named_fields_filter_letters_and_leave_default_name_typing_available() {
    use craft_ui::text::NamedOr;
    for strict in [false, true] {
        let value = std::rc::Rc::new(RefCell::new(NamedOr::Number(5.0)));
        let held = value.clone();
        let presets = vec![Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics")];
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut guard = held.borrow_mut();
            NumberField::named("Kerning", Bind::bound(&mut *guard)).presets(&presets).numeric_only(strict).show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Kerning").unwrap();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("a13").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), NamedOr::Number(if strict { 13.0 } else { 5.0 }));
        if !strict {
            let field = fixture.by_label("Kerning").unwrap();
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("metrics").key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(*value.borrow(), NamedOr::Named(Metrics), "the default field still accepts named presets");
        }
    }
}

fn rejected_whole_number_typing(mixed: bool) {
    use craft_behavior::Mixed;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    {
        let values = Rc::new(Cell::new(if mixed { [20.0, 80.0] } else { [50.5, 50.5] }));
        let events = Rc::new(RefCell::new(Vec::new()));
        let alerts = Rc::new(RefCell::new(Vec::new()));
        let (shown_values, seen, reported) = (values.clone(), events.clone(), alerts.clone());
        let mut fixture = Fixture::new(move |ui| {
            let before = shown_values.get();
            let value = if before[0] == before[1] { Mixed::Same(Some(before[0])) } else { Mixed::Mixed };
            let out = NumberField::new("Whole", Bind::given(value)).round_trip_f32(true).whole_only(true).reject_fractional_typing(true).show(ui);
            for event in &out.edit.events {
                if let Some(value) = event.landed().copied().flatten() {
                    shown_values.set([value, value]);
                }
            }
            seen.borrow_mut().extend(out.edit.events);
            reported.borrow_mut().extend(out.out_of_range);
        });
        fixture.settle();
        let field = fixture.by_label("Whole").expect("the whole-number field");
        fixture.click(&field).settle();
        // Retyping the same spelling opens a real typing run; focus/Enter alone need not parse anything.
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50.5").settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values.get(), if mixed { [51.0, 51.0] } else { [50.5, 50.5] }, "mixed input rounds the actual draft, never its placeholder");
        if mixed {
            assert!(events.borrow().iter().filter_map(|event| event.value()).all(|value| *value == Some(51.0)));
        } else {
            assert!(events.borrow().iter().all(|event| event.value().is_none()), "rejection sends no value edit: {:?}", events.borrow());
        }
        let alerts = alerts.borrow();
        assert_eq!(alerts.len(), 1, "the fractional commit reports once, mixed={mixed}");
        assert_eq!(alerts[0].typed, 50.5);
    }
}

#[trial]
fn rejected_whole_number_typing_does_not_commit_a_mixed_placeholder() {
    rejected_whole_number_typing(true);
}

#[trial]
fn rejected_whole_number_typing_reports_unchanged_fractions() {
    rejected_whole_number_typing(false);
}

#[trial]
fn rejected_whole_number_typing_checks_fractions_smaller_than_f32_precision() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let value = Rc::new(RefCell::new(Some(25.0)));
    let alerts = Rc::new(RefCell::new(Vec::new()));
    let (shown, reported) = (value.clone(), alerts.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Whole", Bind::bound(&mut *shown.borrow_mut()))
            .round_trip_f32(true)
            .whole_only(true)
            .reject_fractional_typing(true)
            .show(ui);
        reported.borrow_mut().extend(out.out_of_range);
    });
    fixture.host(region_host("en-US")).settle();
    let field = fixture.by_label("Whole").expect("the whole-number field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("50.0000001").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*value.borrow(), Some(25.0));
    let alerts = alerts.borrow();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].typed, 50.0000001);
}

/// An f32 field of whole numbers reports a typed fraction that the nearest f32 rounds away, as it reports 50.5, and not
/// the rounding error of an expression.
#[trial]
fn a_whole_f32_field_reports_a_fraction_smaller_than_f32_precision() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let overflow = "9".repeat(60);
    let cases = [
        // (commit_outside_range, reject_fractional_typing, typed, committed, reported)
        (false, false, "50.0000001", 50.0, Some(50.0000001)),
        (true, false, "50.0000001", 50.0, Some(50.0000001)),
        (true, true, "50.0000001", 25.0, Some(50.0000001)),
        (true, false, "99.99999999", 100.0, Some(99.99999999)),
        (false, false, "50", 50.0, None),
        (true, false, "50", 50.0, None),
        (false, false, "0.29*100", 29.0, None),
        (true, false, "0.29*100", 29.0, None),
        (false, false, overflow.as_str(), 25.0, None),
    ];
    for (outside_waits, rejects, typed, committed, reported) in cases {
        let case = format!("{typed}, commit_outside_range {outside_waits}, rejecting {rejects}");
        let value = Rc::new(Cell::new(Some(25.0)));
        let alerts = Rc::new(RefCell::new(Vec::new()));
        let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Whole", Bind::bound(&mut now)).range(0.0..=100.0).round_trip_f32(true).whole_only(true);
            let field = if outside_waits { field.commit_outside_range() } else { field };
            let out = field.reject_fractional_typing(rejects).show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range);
        });
        fixture.host(region_host("en-US")).settle();
        let field = fixture.by_label("Whole").expect("the whole-number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(committed), "{case}");
        let typed: Vec<f64> = alerts.borrow().iter().map(|alert| alert.typed).collect();
        assert_eq!(typed, reported.into_iter().collect::<Vec<_>>(), "the alerts for {case}");
    }
}

/// A fraction that the nearest f32 rounds away waits for the commit like any other fraction, and is cut, not rounded up,
/// where a fraction is an invalid entry.
#[trial]
fn a_whole_f32_field_holds_back_and_cuts_a_fraction_smaller_than_f32_precision() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (invalid, committed) in [(false, 50.0), (true, 49.0)] {
        let value = Rc::new(Cell::new(Some(25.0)));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Whole", Bind::bound(&mut now)).round_trip_f32(true).whole_only(true).commit_fractions(true);
            let field = if invalid { field.invalid_fractions() } else { field };
            field.show(ui);
            held.set(now);
        });
        fixture.host(region_host("en-US")).settle();
        let field = fixture.by_label("Whole").expect("the whole-number field");
        // Pasted in one frame, so no whole number of the draft applies on the way.
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).frame(vec![Event::Paste("49.99999999".into())]).settle();
        assert_eq!(value.get(), Some(25.0), "the draft waits for the commit, invalid {invalid}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(committed), "the commit, invalid {invalid}");
    }
}

/// A `+` that the codec reads as a sign does not hide a typed fraction, and a share of the starting value counts by its
/// f32, as an expression does.
#[trial]
fn a_whole_f32_field_reads_the_codecs_sign_and_share_before_it_checks_a_fraction() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let cases = [
        (NumberCodec::default().absolute_plus(), "+50.0000001", 50.0, Some(50.0000001)),
        (NumberCodec::default().absolute_plus(), "+50", 50.0, None),
        (NumberCodec::default().share_of_start(), "49.99999999%", 50.0, None),
        (NumberCodec::default().share_of_start(), "49.99999999", 49.0, Some(49.99999999)),
        // A word that only the host's second parser reads is no typed decimal.
        (NumberCodec::default().or_parse(|text| (text == "Auto").then_some(49.99999999)), "Auto", 50.0, None),
        (NumberCodec::default().absolute_plus().or_parse(|text| (text == "+Auto").then_some(49.99999999)), "+Auto", 50.0, None),
    ];
    for (codec, typed, committed, reported) in cases {
        let value = Rc::new(Cell::new(Some(100.0)));
        let alerts = Rc::new(RefCell::new(Vec::new()));
        let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::new("Whole", Bind::bound(&mut now)).codec(codec.clone()).round_trip_f32(true).whole_only(true);
            let out = field.invalid_fractions().show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.invalid_entry.map(|entry| entry.typed));
        });
        fixture.host(region_host("en-US")).settle();
        let field = fixture.by_label("Whole").expect("the whole-number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(committed), "{typed}");
        assert_eq!(*alerts.borrow(), reported.into_iter().collect::<Vec<f64>>(), "the alerts for {typed}");
    }
}

#[trial]
fn a_whole_f32_field_preserves_the_fraction_of_a_recovered_leading_number() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let leading = NumberCodec::default().keeps_leading_number();
    let cases = [
        (NumberCodec::default().strict_decimal(), "49.99999999,0", 49.0, Some(49.99999999)),
        (leading.clone(), "49.99999999 trailing + 2", 49.0, Some(49.99999999)),
        (leading.or_parse(|text| (text == "49.99999999 trailing + 2").then_some(49.99999999)), "49.99999999 trailing + 2", 50.0, None),
        (NumberCodec::default().strict_decimal().parse_with(|_| Some(49.99999999)), "49.99999999,0", 50.0, None),
    ];
    for (codec, typed, committed, invalid) in cases {
        for outside_waits in [false, true] {
            let codec = codec.clone();
            let value = Rc::new(Cell::new(Some(25.0)));
            let alerts = Rc::new(RefCell::new(Vec::new()));
            let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                let field =
                    NumberField::new("Whole", Bind::bound(&mut now)).codec(codec.clone()).range(0.0..=100.0).round_trip_f32(true).invalid_fractions();
                let field = if outside_waits { field.commit_outside_range() } else { field };
                let out = field.show(ui);
                held.set(now);
                seen.borrow_mut().extend(out.invalid_entry.map(|entry| entry.typed));
            });
            fixture.host(region_host("en-US")).settle();
            let field = fixture.by_label("Whole").expect("the whole-number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).frame(vec![Event::Paste(typed.into())]);
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(committed), "{typed:?}, deferred range check {outside_waits}");
            assert_eq!(*alerts.borrow(), invalid.into_iter().collect::<Vec<_>>(), "{typed:?}, deferred range check {outside_waits}");
        }
    }
}

#[trial]
fn a_whole_f32_field_preserves_a_recovered_fraction_after_unary_plus() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    for (start, committed, reported) in [(None, 49.0, 49.99999999), (Some(0.0), 50.0, 50.0)] {
        for outside_waits in [false, true] {
            let value = Rc::new(Cell::new(start));
            let alerts = Rc::new(RefCell::new(Vec::new()));
            let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                let field = NumberField::new("Whole", Bind::bound(&mut now))
                    .codec(NumberCodec::default().strict_decimal())
                    .range(0.0..=100.0)
                    .round_trip_f32(true)
                    .invalid_fractions();
                let field = if outside_waits { field.commit_outside_range() } else { field };
                let out = field.show(ui);
                held.set(now);
                seen.borrow_mut().extend(out.invalid_entry.map(|entry| entry.typed));
            });
            fixture.host(region_host("en-US")).settle();
            let field = fixture.by_label("Whole").expect("the whole-number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).frame(vec![Event::Paste("+49.99999999,0".into())]);
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(committed), "start {start:?}, deferred range check {outside_waits}");
            assert_eq!(alerts.borrow().as_slice(), &[reported], "the alerts for start {start:?}, deferred range check {outside_waits}");
        }
    }
}

/// The value that stands in for text that is no number does not replace the field's own unchanged text, which the
/// codec's parser refuses.
#[trial]
fn a_codec_fallback_does_not_replace_the_unchanged_f32_spelling() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    // (the reader's factor for a bare number, start, typed, rejects fractions, committed, reported)
    let cases = [
        (1.0, 50.0, "50", true, 50.0, None),
        (1.0, 50.0, "50", false, 50.0, None),
        (1.0, 0.5, "0.5", true, 0.5, Some(0.5)),
        (1.0, 50.0, "51", true, 7.0, None),
        (0.5, 51.0, "51", true, 51.0, None),
    ];
    for (bare, start, typed, rejects, committed, reported) in cases {
        let codec = NumberCodec::new(craft_behavior::Reader::new().bare(bare), 3);
        let codec = codec.parse_with(|text| text.strip_prefix("raw:")?.parse().ok()).unreadable_as(7.0);
        let value = Rc::new(Cell::new(Some(start)));
        let alerts = Rc::new(RefCell::new(Vec::new()));
        let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let out = NumberField::new("Exact", Bind::bound(&mut now))
                .codec(codec.clone())
                .round_trip_f32(true)
                .whole_only(rejects)
                .reject_fractional_typing(rejects)
                .show(ui);
            held.set(now);
            seen.borrow_mut().extend(out.out_of_range);
        });
        fixture.host(region_host("en-US")).settle();
        let field = fixture.by_label("Exact").expect("the f32 field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(committed), "{typed} over {start}, rejecting {rejects}");
        let typed_alerts: Vec<f64> = alerts.borrow().iter().map(|alert| alert.typed).collect();
        assert_eq!(typed_alerts, reported.into_iter().collect::<Vec<_>>(), "the alerts for {typed} over {start}, rejecting {rejects}");
    }
}

/// The unchanged text of a field that holds its unit is checked as the number it shows, also where the codec's reader
/// converts that unit.
#[trial]
fn the_unchanged_text_with_a_converted_unit_reports_no_fraction() {
    use craft_behavior::{NumberCodec, Reader};
    use craft_ui::testing::Fixture;
    use craft_ui::text::NumberLook;
    use std::rc::Rc;

    let codec = NumberCodec::new(Reader::new().unit("px", 0.5), 3).parse_with(|text| text.strip_prefix("raw:")?.parse().ok());
    let value = Rc::new(Cell::new(Some(51.0)));
    let alerts = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&value), Rc::clone(&alerts));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let field = NumberField::new("Exact", Bind::bound(&mut now)).unit("px").codec(codec.clone()).round_trip_f32(true);
        let out = field.whole_only(true).reject_fractional_typing(true).show(ui);
        held.set(now);
        seen.borrow_mut().extend(out.out_of_range.map(|alert| alert.typed));
    });
    fixture.root_value(NumberLook::Inline);
    fixture.host(region_host("en-US")).settle();
    let field = fixture.by_label("Exact").expect("the f32 field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("51 px").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(51.0), "the value stays");
    assert_eq!(*alerts.borrow(), Vec::<f64>::new(), "51 px is no typed fraction");
}

#[trial]
fn a_custom_codec_keeps_the_unchanged_f32_spelling() {
    use craft_behavior::NumberCodec;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let cases = [(0.5, "0.5", "0.6", false, None), (50.0, "50", "51", true, None), (0.5, "0.5", "0.6", true, Some(0.5))];
    for (start, spelling, different, reject_fractional, expected_alert) in cases {
        let codec = NumberCodec::default().parse_with(|text| text.strip_prefix("raw:")?.parse().ok());
        let mut value = Some(start);
        let alerts = Rc::new(RefCell::new(Vec::new()));
        let reported = Rc::clone(&alerts);
        let mut fixture = Fixture::new(move |ui| {
            let out = NumberField::new("Exact", Bind::bound(&mut value))
                .look(FieldLook::Inline)
                .codec(codec.clone())
                .round_trip_f32(true)
                .whole_only(reject_fractional)
                .reject_fractional_typing(reject_fractional)
                .show(ui);
            reported.borrow_mut().extend(out.out_of_range);
        });
        fixture.host(region_host("en-US")).settle();
        let field = fixture.by_label("Exact").expect("the f32 field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(spelling).settle();
        assert!(fixture.focused_stop().is_some());
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(fixture.focused_stop().is_none(), "retyping {spelling} finishes without a custom parse");
        let attempts: Vec<_> = alerts.borrow().iter().map(|alert| alert.typed).collect();
        assert_eq!(attempts, expected_alert.into_iter().collect::<Vec<_>>(), "alerts for {spelling}, rejecting={reject_fractional}");
        let field = fixture.by_label("Exact").expect("the committed f32 field");
        fixture.advance(1.0).click(&field).key(Key::A, Modifiers::COMMAND).type_text(different).key(Key::Enter, Modifiers::NONE).settle();
        assert!(fixture.focused_stop().is_some(), "different plain text is rejected by the custom parser");
    }
}

/// A letter-refusing field drops letters from typed and pasted text but keeps `+ - * /`, so typed arithmetic still reads.
#[trial]
fn refuse_letters_keeps_typed_and_pasted_arithmetic_and_drops_letters() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;
    for paste in [false, true] {
        for (typed, draft, expected) in [("100/2", "100/2", 50.0), ("10+5", "10+5", 15.0), ("3*4", "3*4", 12.0), ("q1a0/b2", "10/2", 5.0)] {
            let value = Rc::new(Cell::new(Some(START)));
            let shown = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = shown.get();
                NumberField::new("Opacity", Bind::bound(&mut now)).range(0.0..=1000.0).refuse_letters(true).show(ui);
                shown.set(now);
            });
            fixture.settle();
            let field = fixture.by_label("Opacity").expect("the number field");
            fixture.click(&field).key(Key::A, Modifiers::COMMAND).settle();
            if paste {
                fixture.frame(vec![Event::Paste(typed.into())]).settle();
            } else {
                fixture.type_text(typed).settle();
            }
            assert_eq!(fixture.tree().value_of(field.node), Some(draft), "{typed:?}, paste {paste}");
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(expected), "{typed:?}, paste {paste}");
        }
    }
}

/// A field over 0 to 100 with a popup slider whose Up and Down step from typed text, over a bound `f64`, which holds
/// no blank value.
fn stepping_from_typed(ui: &mut Ui, data: &mut craft_ui::testing::StoryData) -> craft_ui::testing::StoryOutput {
    NumberField::named("Opacity", data.bind("value", 51.0_f64)).range(0.0..=100.0).popup_slider(0.0..=100.0).step_from_typed().show(ui).into()
}

/// The settled `stepping_from_typed` story with its field focused, and the field.
fn focused_stepping_from_typed() -> (craft_ui::testing::Fixture, craft_ui::testing::Target) {
    use craft_ui::contract::Role;
    let mut fixture = craft_ui::testing::Fixture::story(&craft_ui::testing::Story::new("number_step_from_typed", stepping_from_typed));
    fixture.settle();
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
    fixture.click(&field).settle();
    (fixture, field)
}

/// `step_from_typed` steps an emptied field from blank even when the bound value cannot be blank: the empty draft is
/// no value of an `f64`, but it is not text that is no number either.
#[trial]
fn up_over_an_emptied_field_steps_from_blank_on_a_value_that_cannot_be_blank() {
    let (mut fixture, _) = focused_stepping_from_typed();
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let stepped = *fixture.data().value("value", 51.0_f64);
    assert!(stepped > 0.0 && stepped < 51.0, "Up over the empty field steps from blank, not from the applied 51: {stepped}");
}

/// A typed number applies as it is typed; text that is no number typed over it, then an Up that cannot go past the
/// range's end, keeps the typed number rather than putting back the value from before the typing.
#[trial]
fn up_at_the_range_end_over_text_that_is_no_number_keeps_the_typed_number() {
    let (mut fixture, _) = focused_stepping_from_typed();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("100").settle();
    assert_eq!(*fixture.data().value("value", 51.0_f64), 100.0, "the typed 100 applies as it is typed");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("abc").settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(*fixture.data().value("value", 51.0_f64), 100.0, "Up at the range's end keeps the typed 100");
}

/// Two Up presses in one pass over an emptied field step from blank once: the second steps on from the value the first
/// set, as two presses in two passes do.
#[trial]
fn two_ups_in_one_pass_over_an_emptied_field_step_twice() {
    let emptied_then = |ups: usize| {
        let (mut fixture, _) = focused_stepping_from_typed();
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
        fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE); ups]).settle();
        *fixture.data().value("value", 51.0_f64)
    };
    let (once, twice) = (emptied_then(1), emptied_then(2));
    assert!(twice > once, "the second Up of the pass steps on from the first's value: once {once}, twice {twice}");
}

/// A field over 0.1 to 1296 under `host`'s locale, reading the decimal mark strictly or not, with `text` typed over 30
/// and committed with Enter: the value kept and the invalid-entry reports of every pass.
fn strict_entered(host: Arc<Host>, text: &str, strict: bool) -> (Option<f64>, Vec<craft_ui::text::RangeAlert>) {
    let mut frames = Frames::new();
    frames.host(host);
    let value = RefCell::new(Some(30.0));
    let reports = RefCell::new(Vec::new());
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let field = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(0.1..=1296.0);
        let out = if strict { field.strict_decimal() } else { field }.show(ui);
        at.set(out.response.rect.center());
        reports.borrow_mut().extend(out.invalid_entry);
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (value.into_inner(), reports.into_inner())
}

/// A field over 0.1 to 1296 under a decimal-comma host, strict and cancelling a rejected Enter or not, with `text`
/// typed over 30 and committed with Enter: the value kept and the invalid-entry reports of every pass.
fn rejected_entered(text: &str, cancels: bool) -> (Option<f64>, Vec<craft_ui::text::RangeAlert>) {
    let mut frames = Frames::new();
    frames.host(region_host("de"));
    let value = RefCell::new(Some(30.0));
    let reports = RefCell::new(Vec::new());
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut Ui| {
        let mut guard = value.borrow_mut();
        let field = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(0.1..=1296.0).strict_decimal();
        let out = if cancels { field.cancel_rejected_submit() } else { field }.show(ui);
        at.set(out.response.rect.center());
        reports.borrow_mut().extend(out.invalid_entry);
    };
    frames.idle(3, &mut show);
    click(&mut frames, at.get(), &mut show);
    frames.frame(vec![key_press(Key::A, Modifiers::COMMAND)], &mut show);
    frames.frame(vec![Event::Text(text.into())], &mut show);
    frames.idle(1, &mut show);
    frames.frame(vec![key_press(Key::Enter, Modifiers::NONE)], &mut show);
    frames.idle(3, &mut show);
    (value.into_inner(), reports.into_inner())
}

/// A field that reads the decimal mark strictly takes the other mark for no digit group under a decimal comma: "12.345"
/// and "0.004" commit the number in front of the mark, held to the range, and Enter reports each once with the field's
/// range. The comma still reads, and a decimal point keeps its own mark (PhotoCraft #17865).
#[trial]
fn a_strict_decimal_field_reports_text_with_the_other_mark_on_enter() {
    for (text, kept) in [("0.004", 0.1), ("12.345", 12.0)] {
        let (value, reports) = strict_entered(region_host("de"), text, true);
        assert_eq!(value, Some(kept), "{text}: the number in front of the mark, held to the range");
        assert_eq!(reports.len(), 1, "{text}: one report, in the pass Enter committed: {reports:?}");
        assert!(reports[0].range.contains(&reports[0].kept), "{text}: {:?}", reports[0]);
    }
    let (lenient, _) = strict_entered(region_host("de"), "12.345", false);
    assert_ne!(lenient, Some(30.0), "without the option the dot reads as a digit group");
    for (tag, text) in [("de", "12,5"), ("en", "12.5")] {
        let (value, reports) = strict_entered(region_host(tag), text, true);
        assert_eq!(value, Some(12.5), "{text} under {tag}");
        assert!(reports.is_empty(), "{text} under {tag} is a number: {reports:?}");
    }
}

/// A strict field that cancels a rejected Enter reports text that is no number as an invalid entry once, over its
/// range, and keeps its value; without the cancel it reports nothing, as before (PhotoCraft #17865).
#[trial]
fn a_strict_field_that_cancels_a_rejected_enter_reports_text_that_is_no_number() {
    let (value, reports) = rejected_entered("abc", true);
    assert_eq!(value, Some(30.0), "the value stays");
    assert_eq!(reports.len(), 1, "one report, in the pass Enter was refused: {reports:?}");
    assert!(reports[0].range.contains(&30.0) && reports[0].kept == 30.0, "the report names the range and the value kept: {:?}", reports[0]);
    let (_, reports) = rejected_entered("abc", false);
    assert!(reports.is_empty(), "a field that keeps the rejected draft reports nothing: {reports:?}");
}

#[trial]
fn whole_popup_keys_preserve_additive_steps() {
    for mode in 0..3 {
        let model = std::rc::Rc::new(Cell::new(Some(3.0)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut value = host.get();
            let field = NumberField::new("Amount", Bind::bound(&mut value)).range(0.0..=10.0).popup_slider(0.0..=10.0).step(2.0).whole_only(true);
            match mode {
                0 => field,
                1 => field.dialog_step_keys(),
                _ => field.bar_steps(),
            }
            .show(ui);
            host.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Amount").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(model.get(), Some(if mode == 0 { 4.0 } else { 5.0 }), "mode {mode}");
    }
}

#[trial]
fn whole_popup_reversed_chevron_scrubs_in_whole_shown_units_with_stored_offsets() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::moved;

    let model = std::rc::Rc::new(Cell::new(Some(50.0)));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut value = host.get();
        NumberField::new("Amount", Bind::bound(&mut value))
            .range(0.0..=100.0)
            .popup_slider(RangeInclusive::new(100.0, 0.0))
            .whole_only(true)
            .stored_offsets(Some(2))
            .show(ui);
        host.set(value);
    });
    fixture.settle();
    let chevron = fixture.by_role(Role::BUTTON).first().expect("the chevron").center();
    fixture.drag_hold_at(chevron, Vec2::new(10.0, 0.0)).settle();
    for shift in [15.3, 20.7, 25.4] {
        fixture.frame(vec![moved(chevron + Vec2::new(shift, 0.0))]).settle();
        let value = model.get().expect("the scrubbed value");
        assert!(value < 50.0, "a rightward drag decreases the reversed range");
        assert_eq!(value.fract(), 0.0, "stored offsets preserve whole shown values");
    }
    fixture.release_at(chevron + Vec2::new(25.4, 0.0)).settle();
}

#[trial]
fn whole_popup_losing_its_bounds_settles_the_active_edit() {
    use craft_behavior::{CancelReason, EditEvent};
    use craft_ui::contract::Role;

    for restores in [false, true] {
        let model = std::rc::Rc::new(Cell::new(Some(50.0)));
        let narrow = std::rc::Rc::new(Cell::new(false));
        let events = std::rc::Rc::new(RefCell::new(Vec::new()));
        let (host, host_narrow, host_events) = (model.clone(), narrow.clone(), events.clone());
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut value = host.get();
            let range = if host_narrow.get() { 20.2..=20.8 } else { 0.0..=100.0 };
            let escape = if restores { PopupSliderEscape::Restore } else { PopupSliderEscape::KeepLast };
            let edit = NumberField::new("Amount", Bind::bound(&mut value))
                .range(0.0..=100.0)
                .popup_slider(range)
                .whole_only(true)
                .popup_slider_escape(escape)
                .show(ui)
                .edit;
            host_events.borrow_mut().extend(edit.events.iter().cloned());
            host.set(value);
        });
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        fixture.click(&chevron).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the popup slider").rect;
        let from = egui::pos2(track.left() + track.width() * 0.6, track.center().y);
        let by = Vec2::new(track.width() * 0.25, 0.0);
        fixture.drag_hold_at(from, by).settle();
        let held = model.get();
        assert!(held.is_some_and(|value| value > 50.0));
        let id = events
            .borrow()
            .iter()
            .find_map(|event| match event {
                EditEvent::Begin { id, .. } => Some(*id),
                _ => None,
            })
            .expect("the number field started the popup edit");

        narrow.set(true);
        if restores {
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        } else {
            fixture.frame(Vec::new()).settle();
        }
        fixture.release_at(from + by).settle();
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "the popup closed");
        assert_eq!(model.get(), if restores { Some(50.0) } else { held });
        let events = events.borrow();
        let terminal: Vec<_> = events
            .iter()
            .filter(|event| matches!(event, EditEvent::Commit { id: gesture, .. } | EditEvent::Cancel { id: gesture, .. } if *gesture == id))
            .collect();
        assert_eq!(terminal.len(), 1, "the field settles its popup edit once");
        if restores {
            assert!(matches!(terminal[0], EditEvent::Cancel { reason: CancelReason::Escape, .. }));
        } else {
            assert!(matches!(terminal[0], EditEvent::Commit { .. }));
        }
    }
}

#[trial]
fn whole_popup_rejects_disjoint_bounds_close_to_the_same_integer() {
    use craft_ui::contract::Role;

    let mut fixture = craft_ui::testing::Fixture::new(|ui| {
        NumberField::new("Amount", Bind::given(Some(3.0)))
            .range(2.0f64.next_up()..=10.0)
            .popup_slider(0.0..=2.0f64.next_down())
            .whole_only(true)
            .show(ui);
    });
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the popup chevron");
    fixture.click(&chevron).settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "disjoint ranges do not expose a slider");
}

#[trial]
fn whole_popup_wheel_keeps_converted_steps_with_coarse_stored_offsets() {
    use craft_ui::runtime::env::LengthUnits;
    use craft_ui::testing::pointer::{moved, wheel_lines};

    for start in [0.0, 30_000.0] {
        let model = std::rc::Rc::new(Cell::new(Some(start)));
        let host = model.clone();
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut value = host.get();
            NumberField::length("Amount", Bind::bound(&mut value), LengthUnits::new(UnitKind::Inches, UnitKind::Points, 72.0))
                .range(start..=start + 10.0)
                .popup_slider(start..=start + 10.0)
                .whole_only(true)
                .step(7.2)
                .stored_offsets(Some(1))
                .show(ui);
            host.set(value);
        });
        fixture.settle();
        let field = fixture.by_label("Amount").expect("the field");
        fixture.click(&field).settle();
        fixture.frame(vec![moved(field.center())]);
        fixture.frame(vec![wheel_lines(1.0)]).settle();
        let shown_delta = (model.get().expect("stepped value") - start) * 72.0;
        assert!((shown_delta - 1.0).abs() < 1e-9, "from {start} in, a wheel notch advances one shown point: {shown_delta}");
    }
}

#[trial]
fn whole_popup_losing_its_bounds_on_enter_selects_the_field_text() {
    use craft_ui::contract::Role;

    let model = std::rc::Rc::new(Cell::new(Some(50.0)));
    let narrow = std::rc::Rc::new(Cell::new(false));
    let (host, host_narrow) = (model.clone(), narrow.clone());
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut value = host.get();
        let range = if host_narrow.get() { 20.2..=20.8 } else { 0.0..=100.0 };
        NumberField::new("Amount", Bind::bound(&mut value))
            .range(0.0..=100.0)
            .popup_slider(range)
            .whole_only(true)
            .popup_slider_escape(PopupSliderEscape::Restore)
            .popup_slider_close_on_enter(true)
            .show(ui);
        host.set(value);
    });
    fixture.settle();
    let chevron = *fixture.by_role(Role::BUTTON).first().expect("the popup chevron");
    fixture.click(&chevron).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the slider opened");
    narrow.set(true);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "Enter closed the slider");
    fixture.type_text("7").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(model.get(), Some(7.0), "typing replaces the selected text");
}

#[trial]
fn whole_field_without_a_popup_can_scrub_to_fractional_bounds() {
    let model = std::rc::Rc::new(Cell::new(Some(0.5)));
    let host = model.clone();
    let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
        let mut value = host.get();
        NumberField::new("Amount", Bind::bound(&mut value)).range(0.2..=0.8).whole_only(true).show(ui);
        host.set(value);
    });
    fixture.settle();
    let field = fixture.by_label("Amount").expect("the field");
    fixture.drag_at(field.center(), Vec2::new(30.0, 0.0)).settle();
    assert_eq!(model.get(), Some(0.8), "the scrub keeps the configured upper bound");
}

/// A popup slider taken away during its drag commits the drag once and closes. Once the field has a slider again it is
/// closed, and no pass reports an edit of the slider until it makes one.
#[trial]
fn a_popup_slider_removed_during_its_drag_commits_it_and_comes_back_closed() {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;

    // A press on the arrow of an open popup closes it and still drags the value.
    for (restores, by_arrow, opened) in
        [(false, false, true), (true, false, true), (false, true, false), (true, true, false), (false, true, true), (true, true, true)]
    {
        let model = std::rc::Rc::new(Cell::new(Some(50.0)));
        let (removed, slid) = (std::rc::Rc::new(Cell::new(false)), std::rc::Rc::new(Cell::new(false)));
        let ends = std::rc::Rc::new(RefCell::new(Vec::new()));
        let (host, host_removed, host_slid, host_ends) = (model.clone(), removed.clone(), slid.clone(), ends.clone());
        let mut fixture = craft_ui::testing::Fixture::new(move |ui| {
            let mut value = host.get();
            let escape = if restores { PopupSliderEscape::Restore } else { PopupSliderEscape::KeepLast };
            let field = NumberField::new("Amount", Bind::bound(&mut value)).range(0.0..=100.0).popup_slider_escape(escape);
            let field = if host_removed.get() { field } else { field.popup_slider(0.0..=100.0) };
            let shown = field.show(ui);
            assert!(!shown.slid || !shown.edit.events.is_empty(), "a pass without an edit reports no slider edit, restores={restores}");
            host_slid.set(host_slid.get() || shown.slid);
            let ended = |event: &&EditEvent<_>| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. });
            host_ends.borrow_mut().extend(shown.edit.events.iter().filter(ended).map(|event| (event.clone(), shown.slid)));
            host.set(value);
        });
        fixture.settle();
        let chevron = *fixture.by_role(Role::BUTTON).first().expect("the chevron");
        if opened {
            fixture.click(&chevron).settle();
        }
        let (from, by) = if by_arrow {
            (chevron.center(), Vec2::new(30.0, 0.0))
        } else {
            let track = fixture.by_role(Role::SLIDER).first().expect("the popup slider").rect;
            (track.center(), Vec2::new(track.width() * 0.25, 0.0))
        };
        let case = format!("restores={restores}, by arrow={by_arrow}, opened={opened}");
        fixture.drag_hold_at(from, by).settle();
        assert_eq!(slid.get(), !by_arrow, "a drag of the arrow is the field's own scrub, {case}");
        let held = model.get();
        assert!(held.is_some_and(|value| value > 50.0), "the drag moved the value, {case}");
        assert!(ends.borrow().is_empty(), "the drag still runs, {case}");

        removed.set(true);
        fixture.frame(Vec::new()).settle();
        fixture.release_at(from + by).settle();
        assert!(
            matches!(ends.borrow().as_slice(), [(EditEvent::Commit { .. }, slid)] if *slid != by_arrow),
            "the drag commits once, {case}: {:?}",
            ends.borrow()
        );
        assert_eq!(model.get(), held, "the dragged value stays, {case}");
        slid.set(false);
        fixture.frame(Vec::new()).settle();
        assert!(!slid.get(), "a field without a slider reports none of its edits, {case}");
        removed.set(false);
        fixture.frame(Vec::new()).settle();
        assert!(fixture.by_role(Role::SLIDER).is_empty(), "the slider comes back closed, {case}");
        assert!(!slid.get(), "the slider that is back made no edit, {case}");
    }
}

// A popup child owns a separate drag; the field's target cancellation must retire it as well.
fn number_popup_target_switch(equal: bool, restoring: bool, release_on_switch: bool) {
    use craft_behavior::EditEvent;
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0usize));
    let values = Rc::new([Cell::new(Some(50.0)), Cell::new(Some(23.0))]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_values, shown_events) = (target.clone(), values.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let escape = if restoring { PopupSliderEscape::Restore } else { PopupSliderEscape::KeepLast };
        let edit = NumberField::new("Amount", Bind::bound(&mut value))
            .id_salt("amount")
            .range(0.0..=100.0)
            .step(1.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(escape)
            .edit_target(current)
            .show(ui)
            .edit;
        shown_values[current].set(value);
        shown_events.borrow_mut().extend(edit.events);
    });
    fixture.settle();
    let arrow = fixture.by_label("Slider").expect("the popup's actual arrow");
    fixture.click(&arrow).settle();
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the actual popup slider");
    let from = slider.center();
    let by = Vec2::new(slider.rect.width() / 10.0, 0.0);
    fixture.drag_hold_at(from, by).settle();
    let first = values[0].get().expect("the original binding");
    assert!(first > 50.0, "a real held popup drag edits its original target");
    fixture.frame(vec![Event::PointerMoved(from + by * 1.5)]).settle();
    let before = values[0].get().unwrap();
    assert!(before > first, "the unchanged target continues the same held gesture");
    assert!(fixture.ctx().input(|input| input.pointer.primary_down()), "the real press remains held at the switch");
    let next = if equal { before } else { 23.0 };
    values[1].set(Some(next));
    events.borrow_mut().clear();
    target.set(1);
    let end = from + by * 2.0;
    let mut input = vec![Event::PointerMoved(end)];
    if release_on_switch {
        input.push(Event::PointerButton { pos: end, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    }
    fixture.frame(input).settle();
    let switched = values[1].get();
    if !release_on_switch {
        fixture.frame(vec![Event::PointerMoved(from + by * 2.5)]).settle();
        fixture.release_at(from + by * 2.5).settle();
    }
    assert_eq!(switched, Some(next), "the old popup gesture cannot write into the new binding in the switch pass");
    assert_eq!(values[1].get(), Some(next), "the carried movement and release cannot change the new binding");
    assert_eq!(values[0].get(), Some(before), "retiring the popup never restores or rewrites its old target");
    assert!(
        !events
            .borrow()
            .iter()
            .any(|event| matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. } | EditEvent::Commit { .. } | EditEvent::Set { .. })),
        "the carried popup gesture emits no proposal or commit on the new target"
    );
    if fixture.by_role(Role::SLIDER).is_empty() {
        let arrow = fixture.by_label("Slider").expect("the new target's popup arrow");
        fixture.click(&arrow).settle();
    }
    let slider = *fixture.by_role(Role::SLIDER).first().expect("a popup can open on the new target");
    fixture.drag(&slider, Vec2::new(-slider.rect.width() / 10.0, 0.0)).settle();
    assert_ne!(values[1].get(), Some(next), "a fresh popup drag edits the new target");
    assert_eq!(values[0].get(), Some(before), "the fresh gesture belongs only to the new target");
}

#[trial]
fn number_popup_held_drag_retires_on_an_equal_value_edit_target_change() {
    number_popup_target_switch(true, false, false);
}

#[trial]
fn restoring_number_popup_held_drag_retires_on_an_equal_value_edit_target_change() {
    number_popup_target_switch(true, true, false);
}

#[trial]
fn number_popup_release_retires_on_an_equal_value_edit_target_change() {
    for restoring in [false, true] {
        number_popup_target_switch(true, restoring, true);
    }
}

#[trial]
fn number_popup_held_drag_retires_on_a_different_value_edit_target_change() {
    for restoring in [false, true] {
        number_popup_target_switch(false, restoring, false);
    }
}

// A closed popup has nothing to retire: an opening asked for in the switch pass belongs to the new target.
fn closed_number_popup_opens_on_switch(restoring: bool, by_press: bool, opened_before: bool) {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let case = format!("restoring {restoring}, by press {by_press}, opened before {opened_before}");
    let target = Rc::new(Cell::new(0usize));
    let values = Rc::new([Cell::new(Some(50.0)), Cell::new(Some(23.0))]);
    let (shown_target, shown_values) = (target.clone(), values.clone());
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let mut value = shown_values[current].get();
        let escape = if restoring { PopupSliderEscape::Restore } else { PopupSliderEscape::KeepLast };
        NumberField::new("Amount", Bind::bound(&mut value))
            .id_salt("amount")
            .range(0.0..=100.0)
            .step(1.0)
            .popup_slider(0.0..=100.0)
            .popup_slider_escape(escape)
            .edit_target(current)
            .show(ui);
        shown_values[current].set(value);
    });
    fixture.settle();
    let arrow = fixture.by_label("Slider").expect("the popup's actual arrow");
    if opened_before {
        fixture.click(&arrow).settle();
        let slider = *fixture.by_role(Role::SLIDER).first().expect("the old target's slider");
        fixture.drag(&slider, Vec2::new(slider.rect.width() / 10.0, 0.0)).settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "{case}: the popup is closed before the switch");
    let before = values[0].get();
    fixture.frame(vec![Event::PointerMoved(arrow.center())]);
    target.set(1);
    if by_press {
        let button =
            |pressed| Event::PointerButton { pos: arrow.center(), button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        fixture.frame(vec![button(true)]).frame(vec![button(false)]).settle();
    } else {
        fixture.access(AccessActionKind::Expand, &arrow).settle();
    }
    let slider = *fixture.by_role(Role::SLIDER).first().unwrap_or_else(|| panic!("{case}: the opening asked for in the switch pass holds"));
    assert_eq!(values[1].get(), Some(23.0), "{case}: opening does not edit the new target");
    fixture.drag(&slider, Vec2::new(slider.rect.width() / 10.0, 0.0)).settle();
    let dragged = values[1].get().expect("the new binding");
    assert!(dragged > 23.0, "{case}: the opened slider edits the new target");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(values[1].get(), Some(if restoring { 23.0 } else { dragged }), "{case}: Escape restores only the new target's own value");
    assert_eq!(values[0].get(), before, "{case}: the old target keeps its value");
}

#[trial]
fn open_number_popup_closes_on_an_edit_target_change() {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let target = Rc::new(Cell::new(0usize));
    let shown_target = target.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = Some(50.0);
        NumberField::new("Amount", Bind::bound(&mut value))
            .id_salt("amount")
            .range(0.0..=100.0)
            .popup_slider(0.0..=100.0)
            .edit_target(shown_target.get())
            .show(ui);
    });
    fixture.settle();
    let arrow = fixture.by_label("Slider").expect("the popup's actual arrow");
    fixture.click(&arrow).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "the arrow opens the old target's slider");
    target.set(1);
    fixture.frame(Vec::new()).settle();
    assert!(fixture.by_role(Role::SLIDER).is_empty(), "the target change closes the old target's slider");
    fixture.click(&arrow).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "one click on the arrow opens the new target's slider");
}

#[trial]
fn closed_number_popup_keeps_an_opening_from_the_edit_target_change() {
    for restoring in [false, true] {
        for by_press in [false, true] {
            for opened_before in [false, true] {
                closed_number_popup_opens_on_switch(restoring, by_press, opened_before);
            }
        }
    }
}

// Original synthetic popup readouts: a caller's explicit display policy wins; otherwise typing precision stays visible.
fn typing_precision_popup_readout(under_thumb: bool) {
    use craft_ui::contract::Role;
    use craft_ui::testing::Fixture;
    use craft_ui::text::PopupSliderPlace;
    for explicit in [Some(2), None] {
        let value = std::rc::Rc::new(RefCell::new(Some(12.345)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = held.borrow_mut();
            let field = NumberField::new("Amount", Bind::bound(&mut *current))
                .range(0.0..=100.0)
                .typing_decimals(3)
                .popup_slider(0.0..=100.0)
                .popup_slider_place(if under_thumb { PopupSliderPlace::UnderThumb } else { PopupSliderPlace::FieldAligned });
            let field = match explicit {
                Some(places) => field.display_max_decimals(places),
                None => field,
            };
            field.show(ui);
        });
        fixture.room(Vec2::new(1000.0, 800.0)).settle();
        let expected = if explicit.is_some() { "12.35" } else { "12.345" };
        assert!(fixture.texts().iter().any(|run| run.text == expected), "positive control: the field paints the configured precision");
        let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the native number field");
        assert_eq!(fixture.tree().value_of(field.node), Some(expected), "the field exposes its displayed value");
        let arrow = *fixture.by_role(Role::BUTTON).first().expect("the popup arrow");
        fixture.click(&arrow).settle();
        let slider = *fixture.by_role(Role::SLIDER).first().expect("positive control: the native popup opened");
        assert_eq!(
            fixture.tree().value_of(slider.node),
            Some(expected),
            "popup value text matches the field: under_thumb={under_thumb}, explicit={explicit:?}"
        );
        assert_eq!(*value.borrow(), Some(12.345), "opening the readout does not change the stored value");
    }
}

#[trial]
fn typing_precision_popup_readout_tracks_field_precision() {
    typing_precision_popup_readout(false);
}

#[trial]
fn typing_precision_under_thumb_readout_tracks_field_precision() {
    typing_precision_popup_readout(true);
}

/// A toolbar can give back the empty space beside a split value without trading away its step
/// targets, the widest localized number, or text entry. Exercise the same actions by pointer and key.
#[trial]
fn toolbar_split_fraction_fits_both_runs_and_keeps_the_step_targets_and_edit() {
    use craft_theme::{Contrast, Mode, Size, TextSize};
    use craft_ui::contract::Sizing;
    use craft_ui::testing::Fixture;
    use craft_ui::text::{NumberFace, StepArrows};
    use std::rc::Rc;

    for (mode, contrast, density, text_size, scale, locale, point) in [
        (Mode::Dark, Contrast::Standard, Size::Comfortable, TextSize::Small, 1.0, "en", '.'),
        (Mode::Light, Contrast::Standard, Size::Compact, TextSize::Small, 1.5, "de", ','),
        (Mode::Dark, Contrast::High, Size::Comfortable, TextSize::Large, 2.0, "de", ','),
    ] {
        let measure = |face| {
            let value = Rc::new(Cell::new(999.999_f64));
            let bound = value.clone();
            let id = Rc::new(Cell::new(egui::Id::NULL));
            let seen = id.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = bound.get();
                let out = NumberField::named("Tempo", Bind::bound(&mut now))
                    .look(FieldLook::Quiet)
                    .face(face)
                    .sizing(Sizing::Content)
                    .range(20.0..=999.999)
                    .fixed_decimals(3)
                    .step(1.0)
                    .step_keeps_decimals()
                    .shift_fine_arrows(true)
                    .desktop_scrub()
                    .step_arrows(StepArrows::Trailing)
                    .show(ui);
                bound.set(now);
                seen.set(out.response.id);
            });
            fixture.host(region_host(locale)).theme(mode, contrast).density(density).text_size(text_size).pixels_per_point(scale).settle();
            let field = fixture.by_label("Tempo").expect("the tempo field").rect;
            let up = fixture.part_rect(id.get(), NumberField::STEP_UP).expect("increment");
            let down = fixture.part_rect(id.get(), NumberField::STEP_DOWN).expect("decrement");
            (fixture, value, field, up, down)
        };
        let (_, _, plain, old_up, old_down) = measure(NumberFace::SplitFraction);
        let (mut fixture, value, field, up, down) = measure(NumberFace::ToolbarSplitFraction);
        assert!(field.width() < plain.width(), "{locale}: {field:?} against {plain:?}");
        assert!(field.height() >= plain.height());
        for (hit, old) in [(up, old_up), (down, old_down)] {
            assert!(hit.width() + 0.5 >= old.width() && hit.height() + 0.5 >= old.height());
        }
        for text in ["999".to_owned(), format!("{point}999")] {
            let run = fixture.texts().iter().find(|run| run.text == text).expect("a localized split run");
            assert!(
                !run.elided && run.rect.left() + 0.5 >= field.left() && run.rect.right() <= up.left() + 0.5,
                "{text}: {:?} in {field:?}",
                run.rect
            );
        }
        fixture.click_at(field.center()).settle();
        fixture.type_text(&format!("77{point}5")).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), 77.5);
        let edited = fixture.by_label("Tempo").expect("the edited field").rect;
        assert!((edited.width() - field.width()).abs() <= 0.5, "editing moved the controls");
        fixture.click_at(up.center()).settle();
        assert_eq!(value.get(), 78.5);
        fixture.click_at(down.center()).settle();
        assert_eq!(value.get(), 77.5);
        fixture.click_at(field.center()).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(value.get(), 78.5);
        fixture.key(Key::ArrowDown, Modifiers::SHIFT).settle();
        let fine = value.get();
        assert!(fine > 77.5 && fine < 78.5);
    }
}

/// Horizontal and upward movement on a diagonal count in the same edit.
#[trial]
fn a_number_scrub_can_add_both_axes_and_commit_once() {
    use craft_ui::testing::Fixture;
    use std::rc::Rc;

    let value = Rc::new(RefCell::new(Some(100.0)));
    let steps: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let (held, seen) = (value.clone(), steps.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = held.borrow_mut();
        let out = NumberField::new("Width", Bind::bound(&mut *guard)).scrub_both_axes().range(0.0..=1000.0).scrub_step(1.0).show(ui);
        for event in &out.edit.events {
            seen.borrow_mut().push(step_name(event));
        }
    });
    fixture.settle();
    let from = fixture.by_label("Width").expect("width field").rect.center();
    let delta = Vec2::new(20.0, -20.0);
    fixture.drag_hold_at(from, delta);
    assert_eq!(*value.borrow(), Some(140.0), "right and upward travel add");
    assert!(!steps.borrow().contains(&"commit"));
    fixture.release_at(from + delta).settle();
    assert_eq!(*value.borrow(), Some(140.0));
    assert_eq!(steps.borrow().iter().filter(|step| **step == "begin").count(), 1);
    assert_eq!(steps.borrow().iter().filter(|step| **step == "commit").count(), 1);
}
