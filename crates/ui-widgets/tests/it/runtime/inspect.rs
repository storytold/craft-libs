//! Inspected regions: a region records its own components, hit areas and focus stops, names a node by its label, a
//! reader shown before it gets the record of the same pass, and the inspector numbers every stop.

use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Radio, RadioGroup};
use craft_ui::contract::{Bind, CommandSet, MemoProps, MemoView, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::InspectOverlay;
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::CommandRef;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use egui::{Id, Rect, Ui};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// What the latest real pass saw.
struct Seen {
    early: Option<Arc<Recorded>>,
    recorded: Option<Arc<Recorded>>,
    region: Rect,
    other: Rect,
}

#[trial]
fn a_region_records_its_own_elements_and_numbers_every_stop() {
    let key = Id::NULL.with("trial.inspect");
    let seen = Rc::new(RefCell::new(Seen { early: None, recorded: None, region: Rect::NOTHING, other: Rect::NOTHING }));
    let out = Rc::clone(&seen);
    let (mut snap, mut size) = (true, 1u8);
    let mut fixture = Fixture::new(move |ui| {
        let early = inspect::recorded(ui.ctx(), key);
        let (shown, recorded) = inspect::record(ui, key, |ui| {
            Stack::new().show(ui, |ui, _| {
                Button::new("Apply").show(ui);
                Checkbox::new(Bind::bound(&mut snap)).label("Snap to grid").show(ui);
                RadioGroup::new("Size", Bind::bound(&mut size)).show(ui, |ui, _| {
                    Radio::new(1u8).label("Small").show(ui);
                    Radio::new(2u8).label("Medium").show(ui);
                    Radio::new(3u8).label("Large").show(ui);
                });
            })
        });
        let other = Stack::new().show(ui, |ui, _| {
            Button::new("Elsewhere").show(ui);
        });
        if let Some(recorded) = &recorded {
            InspectOverlay::new(Arc::clone(recorded)).show_at(ui, shown.output.rect);
        }
        if recorded.is_some() {
            *out.borrow_mut() = Seen { early, recorded, region: shown.output.rect, other: other.output.rect };
        }
    });
    // AccessKit off, as in an app no screen reader reads: the record does not depend on it.
    fixture.ctx().disable_accesskit();
    // One frame: the reader shown before the region finds its record within it.
    fixture.frame(Vec::new());
    let seen = seen.borrow();
    let recorded = seen.recorded.as_deref().expect("the region ran");
    assert_eq!(seen.early.as_deref(), Some(recorded), "a reader shown before the region gets this pass's record");

    let elements = &recorded.elements;
    let inside = seen.region.expand(0.5);
    for element in elements.iter().filter(|element| element.rect.is_positive()) {
        assert!(inside.contains_rect(element.rect), "{} at {:?} lies in the region {:?}", element.component, element.rect, seen.region);
        assert!(!element.rect.intersects(seen.other.shrink(0.5)), "{} meets the stack outside the region", element.component);
    }
    let ids: HashSet<Id> = elements.iter().map(|element| element.id).collect();
    assert!(recorded.hits.iter().all(|hit| ids.contains(&hit.owner)), "the region's hit areas are its own components'");
    let components = |name: &str| elements.iter().filter(|element| element.part.is_none() && element.component == name).count();
    assert_eq!(components("Button"), 1, "the button outside the region is not recorded");
    let checkbox =
        elements.iter().find(|element| element.part.is_none() && element.component == "Checkbox").and_then(|element| element.facts.as_ref());
    assert_eq!(checkbox.and_then(|facts| facts.name.as_deref()), Some("Snap to grid"), "a node is named by the label that labels it: {checkbox:?}");

    // Every radio has its own number, and the numbers run 1..n in show order.
    let stops: Vec<(usize, &str)> = elements.iter().filter_map(|element| Some((element.stop?, element.component))).collect();
    let numbers: Vec<usize> = stops.iter().map(|(number, _)| *number).collect();
    assert_eq!(numbers, (1..=stops.len()).collect::<Vec<_>>(), "{stops:?}");
    assert_eq!(stops.iter().filter(|(_, component)| *component == "Radio").count(), 3, "{stops:?}");
    assert!(stops.iter().any(|(_, component)| *component == "Button") && stops.iter().any(|(_, component)| *component == "Checkbox"), "{stops:?}");

    // The drawing numbers each stop.
    let painted: HashSet<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
    for number in 1..=stops.len() {
        assert!(painted.contains(&number.to_string()), "badge {number} is painted");
    }
}

/// An inspected label records Click when it has one control to focus.
#[trial]
fn a_label_records_click_only_when_it_has_a_control_to_focus() {
    use craft_ui::display::Text;
    use craft_ui::form::Field;
    use craft_ui::runtime::memory::sub;
    use craft_ui::text::NumberField;

    let seen = Rc::new(RefCell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let ((readout, input), recorded) = inspect::record(ui, Id::NULL.with("trial.inspect.label_click"), |ui| {
            let readout = Field::new("Total").id_salt("total").show(ui, |ui, _| {
                Text::new("12").show(ui);
            });
            let input = Field::new("Quantity").id_salt("quantity").show(ui, |ui, _| {
                NumberField::new("Quantity", Bind::given(Some(12.0))).show(ui);
            });
            (readout.id, input.id)
        });
        if let Some(recorded) = recorded {
            *out.borrow_mut() = Some((readout, input, recorded));
        }
    });
    fixture.ctx().disable_accesskit();
    fixture.settle();

    let seen = seen.borrow();
    let (readout, input, recorded) = seen.as_ref().expect("the region ran");
    let label = |field| {
        let id = sub(field, "label");
        let element = recorded.elements.iter().find(|element| element.node() == id).expect("the label is recorded");
        element.facts.as_ref().expect("the label's facts are recorded")
    };
    let readout = label(*readout);
    assert!(!readout.actions.contains(&"click"), "the static value gives the label nothing to focus");
    assert!(!readout.interactive);
    let input = label(*input);
    assert!(input.actions.contains(&"click"), "the label can focus its one control");
    assert!(input.interactive);
}

/// The inspected region's rect and its record, as the latest real pass showed them.
type Drawn = (Rect, Arc<Recorded>);

/// Each Tab-order badge shows whole inside the drawing, in both directions: a badge on a stop at the region's edge
/// moves in until it fits, and on an axis where it already fits it stays on its stop's leading top corner.
#[trial]
fn every_badge_shows_whole_inside_the_region() {
    use craft_ui::runtime::env::Direction;
    use egui::{Shape, vec2};

    for direction in [Direction::Ltr, Direction::Rtl] {
        let key = Id::NULL.with("trial.inspect.badges");
        let seen: Rc<RefCell<Option<Drawn>>> = Rc::new(RefCell::new(None));
        let out = Rc::clone(&seen);
        let mut snap = true;
        let mut fixture = Fixture::new(move |ui| {
            let (shown, recorded) = inspect::record(ui, key, |ui| {
                Stack::new().show(ui, |ui, _| {
                    Button::new("Apply").show(ui);
                    Checkbox::new(Bind::bound(&mut snap)).label("Snap to grid").show(ui);
                })
            });
            if let Some(recorded) = recorded {
                InspectOverlay::new(Arc::clone(&recorded)).show_at(ui, shown.output.rect);
                *out.borrow_mut() = Some((shown.output.rect, recorded));
            }
        });
        fixture.room(vec2(400.0, 300.0)).direction(direction);
        fixture.ctx().disable_accesskit();
        fixture.settle();
        let shapes = fixture.frame_shapes();
        let seen = seen.borrow();
        let (region, recorded) = seen.as_ref().expect("the region ran");
        let mut stops: Vec<(usize, usize)> =
            recorded.elements.iter().enumerate().filter_map(|(index, element)| Some((element.stop?, index))).collect();
        stops.sort_unstable();
        assert!(stops.len() >= 2, "{direction:?}: the region has stops: {stops:?}");
        for (number, index) in stops {
            let text = fixture.texts().iter().find(|text| text.text == number.to_string()).cloned().expect("the badge's number is painted");
            // The badge's disc and ring, centred on its number; a circle's stroke lies outside its radius.
            let reach = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Circle(circle) if circle.center.distance(text.rect.center()) < 1.0 => Some(circle.radius + circle.stroke.width),
                    _ => None,
                })
                .fold(0.0_f32, f32::max);
            assert!(reach > 0.0, "{direction:?}: badge {number} has a disc round its number");
            let badge = Rect::from_center_size(text.rect.center(), vec2(2.0 * reach, 2.0 * reach));
            assert!(region.expand(0.05).contains_rect(badge), "{direction:?}: badge {number} at {badge:?} shows whole in the region {region:?}");
            assert!(region.expand(0.5).contains_rect(text.rect), "{direction:?}: badge {number}'s number at {:?} shows whole", text.rect);
            // Where the stop's corner leaves room for the whole badge, the badge stays on it.
            let stop = recorded.stop_rect(index).expect("the stop is recorded");
            let corner = if direction == Direction::Rtl { stop.right_top() } else { stop.left_top() };
            let room = region.shrink(reach);
            if (room.min.x..=room.max.x).contains(&corner.x) {
                assert!((badge.center().x - corner.x).abs() < 1.0, "{direction:?}: badge {number} stays on its stop across");
            }
            if (room.min.y..=room.max.y).contains(&corner.y) {
                assert!((badge.center().y - corner.y).abs() < 1.0, "{direction:?}: badge {number} stays on its stop down");
            }
        }
    }
}

/// The commands the command trial's buttons are bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "inspectTrial")]
#[non_exhaustive]
enum Bound {
    #[command(label = "Apply", modal = "always")]
    Apply,
    #[command(label = "Revert", modal = "always")]
    Revert,
}

#[trial]
fn an_element_records_the_command_it_is_bound_to_with_accesskit_off() {
    let key = Id::NULL.with("trial.inspect.command");
    let seen: Rc<RefCell<Option<Arc<Recorded>>>> = Rc::new(RefCell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record(ui, key, |ui| {
            Stack::new().show(ui, |ui, _| {
                Button::command(Bound::Apply).show(ui);
                Button::command(Bound::Revert).show(ui);
                Button::new("Plain").show(ui);
            })
        });
        if recorded.is_some() {
            *out.borrow_mut() = recorded;
        }
    });
    // AccessKit off: no node is built, and the record still carries each control's command.
    fixture.ctx().disable_accesskit();
    fixture.frame(Vec::new());
    let seen = seen.borrow();
    let recorded = seen.as_deref().expect("the region ran");
    let buttons: Vec<&inspect::Element> =
        recorded.elements.iter().filter(|element| element.part.is_none() && element.component == "Button").collect();
    assert_eq!(buttons.len(), 3, "the three buttons are recorded: {buttons:?}");
    let commands: Vec<Option<CommandRef>> = buttons.iter().map(|element| element.command.clone()).collect();
    assert_eq!(
        commands,
        vec![Some(CommandRef::from(Bound::Apply)), Some(CommandRef::from(Bound::Revert)), None],
        "each bound button records its own command, the plain one none"
    );
    // The rect a badge is placed at is the bound control's own.
    for (index, element) in recorded.elements.iter().enumerate().filter(|(_, element)| element.command.is_some()) {
        let rect = recorded.stop_rect(index).expect("the element is recorded");
        assert!(rect.is_positive() && element.rect.expand(0.5).contains_rect(rect), "{:?} lies on its control {:?}", rect, element.rect);
    }
}

/// Pointer-only parts have no access node or Tab stop, but consumers still need their original
/// geometry, not the larger minimum-size hit box, to relate a value to its drawn position.
#[trial]
fn pointer_only_thumb_bounds_match_paint_and_value_travel() {
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::testing::{Frames, pointer};
    use craft_ui::value_drag::Slider;
    use egui::{Pos2, Vec2};

    const FIELD: Rect = Rect { min: Pos2::new(30.0, 40.0), max: Pos2::new(250.0, 70.0) };
    let value = Rc::new(RefCell::new(0.0));
    let recorded = Rc::new(RefCell::new(None::<Arc<Recorded>>));
    let (shown_value, shown_record) = (Rc::clone(&value), Rc::clone(&recorded));
    let mut show = move |ui: &mut egui::Ui| {
        let (_, record) = inspect::record(ui, Id::NULL.with("thumb-bounds"), |ui| {
            Slider::new(Bind::bound(&mut *shown_value.borrow_mut()), 0.0..=100.0).step(1.0).label("Position").show_at(ui, FIELD);
        });
        if let Some(record) = record {
            *shown_record.borrow_mut() = Some(record);
        }
    };
    let mut frames = Frames::new();
    // Built-in mouse targets are 8 pt, smaller than the 12 pt knob. Use a genuine host
    // size override so the sensing core actually expands this part to a 32 pt target.
    let mut root = RootEnv::new();
    root.sizes = Arc::new(craft_theme::AppSizes::parse(br#"{ "all": { "size.hit.target": 32 } }"#).expect("valid enlarged hit target"));
    frames.root(root);
    frames.ctx.disable_accesskit();
    frames.idle(3, &mut show);
    let thumb = || {
        let record = recorded.borrow();
        let record = record.as_ref().expect("the region ran");
        let thumb =
            record.hits.iter().find(|hit| hit.part.is_some_and(|part| part.key == Slider::THUMB)).expect("a pointer-only thumb is recorded").clone();
        assert!(
            record.elements.iter().all(|element| element.id != thumb.owner || element.part != thumb.part),
            "the pointer-only thumb does not need a fabricated access node or Tab stop"
        );
        thumb
    };
    let start = thumb();
    assert!(start.rect.contains_rect(start.bounds), "the expanded hit target contains its original geometry");
    assert!(start.rect.width() > start.bounds.width(), "minimum hit size is not the drawn thumb width");
    assert!((start.bounds.left() - FIELD.left()).abs() < 0.01, "minimum thumb is flush with the track start");
    assert_eq!(start.bounds.height(), FIELD.height(), "the thumb's original sensing shape spans the track height");
    let shapes = frames.frame_shapes(&mut show);
    // Along::thumb_rect deliberately keeps the track's full height; Slider::paint draws the
    // smaller square knob at the same centre. The raw sensing width is exactly the painted
    // knob width, which determines value travel. Do not mistake the sensing height or the
    // larger shadow/expanded hit box for that width.
    assert!(
        shapes.iter().any(|shape| match shape {
            egui::Shape::Rect(rect) =>
                rect.rect.x_range() == start.bounds.x_range()
                    && rect.rect.center().y == start.bounds.center().y
                    && rect.rect.height() == rect.rect.width()
                    && rect.rect.height() < start.bounds.height(),
            _ => false,
        }),
        "the raw thumb width and centre identify the actual painted knob: raw={:?}, hit={:?}, shapes={:?}",
        start.bounds,
        start.rect,
        shapes
            .iter()
            .map(|shape| match shape {
                egui::Shape::Rect(rect) => format!("Rect box={:?} stroke={:?} kind={:?}", rect.rect, rect.stroke, rect.stroke_kind),
                other => format!("{:?} bounds={:?}", std::mem::discriminant(other), other.visual_bounding_rect()),
            })
            .collect::<Vec<_>>()
    );

    *value.borrow_mut() = 100.0;
    frames.idle(3, &mut show);
    let end = thumb();
    assert!((end.bounds.right() - FIELD.right()).abs() < 0.01, "maximum thumb is flush with the track end");
    assert_eq!(start.bounds.size(), end.bounds.size(), "only the thumb's position changes");
    let travel = end.bounds.center().x - start.bounds.center().x;
    for fraction in [0.0f32, 0.65, 1.0] {
        let at = start.bounds.center() + Vec2::new(travel * fraction, 0.0);
        pointer::click(&mut frames, at, &mut show);
        frames.idle(3, &mut show);
        assert!((*value.borrow() - f64::from(fraction) * 100.0).abs() < 1e-4, "the raw thumb centres delimit the real value travel at {fraction}");
        assert!((thumb().bounds.center().x - at.x).abs() < 0.01, "the clicked value is drawn at the same position");
    }
}

/// A kept inspected slider moves both the original thumb and its expanded hit area with the memo room.
#[trial]
fn a_replayed_inspection_moves_both_thumb_rectangles() {
    use craft_ui::contract::{MemoProps, MemoView};
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::runtime::inspect::HitArea;
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::{Frames, MemoRun, audit_replays, in_audit_run, last_frame_memo_runs};
    use craft_ui::value_drag::Slider;
    use egui::{pos2, vec2};
    use std::cell::Cell;

    #[derive(MemoProps)]
    struct InspectedThumb {}

    thread_local! {
        static AUDITED_HIT: Cell<bool> = const { Cell::new(false) };
    }

    fn key() -> Id {
        Id::NULL.with("trial.inspect.replayed-thumb")
    }

    fn thumb(record: &Recorded) -> &HitArea {
        record.hits.iter().find(|hit| hit.part.is_some_and(|part| part.key == Slider::THUMB)).expect("a pointer-only thumb")
    }

    fn show(_: &mut InspectedThumb, ui: &mut egui::Ui) {
        let (_, record) = inspect::record(ui, key(), |ui| {
            Slider::new(Bind::given(0.0), 0.0..=100.0).label("Position").show(ui);
        });
        if in_audit_run(ui.ctx())
            && let Some(record) = record
        {
            let hit = thumb(&record);
            AUDITED_HIT.set(hit.rect.width() > hit.bounds.width());
        }
    }

    let mut frames = Frames::new();
    let mut root = RootEnv::new();
    root.sizes = Arc::new(craft_theme::AppSizes::parse(br#"{ "all": { "size.hit.target": 32 } }"#).expect("valid enlarged hit target"));
    frames.root(root);
    frames.ctx.disable_accesskit();
    audit_replays(&frames.ctx, false);

    let draw = |frames: &mut Frames, y: f32| {
        let room = Rect::from_min_size(pos2(30.0, y), vec2(250.0, 80.0));
        let mut hit = None;
        frames.frame(vec![], |ui| {
            in_region(ui, room, |ui| MemoView::new("thumb", InspectedThumb {}, show).show(ui));
            hit = inspect::recorded(ui.ctx(), key()).map(|record| thumb(&record).clone());
        });
        hit.expect("the inspector recorded the thumb")
    };
    for _ in 0..3 {
        draw(&mut frames, 40.0);
    }
    let original = draw(&mut frames, 40.0);
    assert!(original.rect.width() > original.bounds.width(), "the hit area is larger than the original thumb");
    let moved = draw(&mut frames, 72.0);
    let runs = last_frame_memo_runs(&frames.ctx);
    assert!(runs.iter().any(|(name, _, run)| name.ends_with("InspectedThumb") && *run == MemoRun::Replayed), "the view replayed: {runs:?}");
    let shift = vec2(0.0, 32.0);
    assert_eq!(moved.owner, original.owner);
    assert_eq!(moved.part, original.part);
    assert_eq!(moved.bounds, original.bounds.translate(shift), "original geometry follows the view");
    assert_eq!(moved.rect, original.rect.translate(shift), "expanded hit geometry follows the view");

    // The audit compares that kept journal with a real run at the new place, including both hit rectangles.
    AUDITED_HIT.set(false);
    audit_replays(&frames.ctx, true);
    assert_eq!(draw(&mut frames, 72.0), moved, "the replay agrees with the real inspection at the new place");
    assert!(AUDITED_HIT.get(), "the audit compared a real record with an expanded thumb hit");
}

/// A generic component is recorded by its type's own name (`Select`, not its last generic argument), and a text
/// field's facts list the text AccessKit reads as its value.
#[trial]
fn a_region_names_generic_components_and_lists_text_values() {
    use craft_ui::contract::Entry;
    use craft_ui::pickers::Select;
    use craft_ui::text::TextField;
    let key = Id::NULL.with("trial.inspect.generic");
    let seen = Rc::new(RefCell::new(None));
    let out = Rc::clone(&seen);
    let (mut choice, mut text) = (String::from("one"), String::from("abc"));
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(String::from("one"), "One"), Entry::new(String::from("two"), "Two")];
        let (_, recorded) = inspect::record(ui, key, |ui| {
            Select::new("Pick", Bind::bound(&mut choice), &entries).show(ui);
            TextField::new("Name", Bind::bound(&mut text)).show(ui);
        });
        if recorded.is_some() {
            *out.borrow_mut() = recorded;
        }
    });
    fixture.settle();
    let seen = seen.borrow();
    let recorded = seen.as_deref().expect("the region ran");
    let names: Vec<&str> = recorded.elements.iter().map(|element| element.component).collect();
    assert!(names.contains(&"Select"), "the Select is recorded by its type's name: {names:?}");
    let field = recorded.elements.iter().find(|element| element.component == "TextField").expect("the field is recorded");
    let value = field.facts.as_ref().and_then(|facts| facts.value.as_deref());
    assert_eq!(value, Some("abc"), "the field's facts list its text as the value");
}

/// A view showing one button, as a panel shows its slots in a memoized grid, and a text field holding `text`.
#[derive(MemoProps)]
struct Grid {
    label: &'static str,
    text: &'static str,
}

fn grid(props: &mut Grid, ui: &mut Ui) {
    Button::new(props.label).show(ui);
    craft_ui::text::TextField::new("Name", Bind::given(props.text.to_owned())).show(ui);
    craft_ui::text::TextField::new("Password", Bind::given(String::from("never-inspect-this"))).masked().show(ui);
}

/// A recorded element and its index in the record.
type Found<'r> = Option<(usize, &'r inspect::Element)>;

/// What an inspected region records of a button in a memoized view and of a button beside it.
fn grid_and_footer(recorded: &Recorded) -> (Found<'_>, Found<'_>) {
    let named = |name: &str| {
        recorded.elements.iter().enumerate().find(|(_, element)| {
            element.part.is_none() && element.component == "Button" && element.facts.as_ref().and_then(|facts| facts.name.as_deref()) == Some(name)
        })
    };
    (named("Slot"), named("Footer"))
}

#[trial]
fn a_region_keeps_the_components_of_a_memoized_view_in_the_passes_it_replays() {
    let key = Id::NULL.with("trial.inspect.memo");
    let seen: Rc<RefCell<Option<Arc<Recorded>>>> = Rc::new(RefCell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record(ui, key, |ui| {
            Stack::new().show(ui, |ui, _| {
                MemoView::new("grid", Grid { label: "Slot", text: "abc" }, grid).show(ui);
                Button::new("Footer").show(ui);
            })
        });
        if recorded.is_some() {
            *out.borrow_mut() = recorded;
        }
    });
    let replayed =
        |fixture: &Fixture| last_frame_memo_runs(fixture.ctx()).iter().any(|(of, _, run)| of.contains("Grid") && *run == MemoRun::Replayed);
    let mut replays = 0;
    for frame in 0..8 {
        fixture.frame(Vec::new());
        replays += usize::from(replayed(&fixture));
        let seen = seen.borrow();
        let recorded = seen.as_deref().expect("the region ran");
        let (slot, footer) = grid_and_footer(recorded);
        let (slot_at, slot) = slot.unwrap_or_else(|| panic!("frame {frame}: the memoized view's button is recorded: {:?}", recorded.elements));
        let (footer_at, footer) = footer.unwrap_or_else(|| panic!("frame {frame}: the button beside the view is recorded"));
        assert!(slot_at < footer_at, "frame {frame}: the view's button is recorded before the one after it");
        assert_eq!(slot.depth, footer.depth, "frame {frame}: both sit in the same stack");
        assert!(slot.rect.is_positive() && slot.facts.as_ref().is_some_and(|facts| facts.interactive), "frame {frame}: {slot:?}");
        assert!(recorded.hits.iter().any(|hit| hit.owner == slot.id && hit.rect.is_positive()), "frame {frame}: the view's button has its hit area");
        assert!(slot.stop.is_some() && slot.stop < footer.stop, "frame {frame}: Tab order runs through both, the view's button first");
        let fields: Vec<_> = recorded.elements.iter().filter(|element| element.component == "TextField" && element.part.is_none()).collect();
        assert_eq!(fields.len(), 2, "frame {frame}: both text fields are recorded");
        let values: Vec<_> = fields.iter().map(|field| field.facts.as_ref().and_then(|facts| facts.value.as_deref())).collect();
        assert_eq!(values, [Some("abc"), None], "frame {frame}: replay keeps the displayed value and excludes the masked one");
    }
    assert!(replays > 0, "the view replayed in some of the passes");
}

/// Inspect the same displayed text as AccessKit, but not text from a masked editor.
#[trial]
fn a_region_exposes_displayed_text_but_not_masked_text() {
    use craft_ui::text::TextField;
    let key = Id::NULL.with("trial.inspect.masked");
    let seen = Rc::new(RefCell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record(ui, key, |ui| {
            TextField::new("Visible", Bind::given(String::from("shown"))).show(ui);
            TextField::new("Password", Bind::given(String::from("never-inspect-this"))).masked().show(ui);
        });
        if recorded.is_some() {
            *out.borrow_mut() = recorded;
        }
    });
    fixture.settle();
    let seen = seen.borrow();
    let Some(recorded) = seen.as_deref() else { panic!("the region did not run") };
    let fields: Vec<_> = recorded.elements.iter().filter(|element| element.component == "TextField" && element.part.is_none()).collect();
    assert_eq!(fields.len(), 2, "both fields are present: {fields:?}");
    let exposed: Vec<_> = fields.iter().map(|elem| elem.facts.as_ref().and_then(|facts| facts.value.as_deref())).collect();
    assert_eq!(exposed, [Some("shown"), None], "the masked field’s value stays absent");
}

/// A command's clipped hit geometry follows its registered clip
/// without changing the original sensing bounds.
#[trial]
fn a_command_hit_area_reports_only_the_portion_inside_its_clip() {
    use std::cell::Cell;

    let key = Id::NULL.with("trial.inspect.command_clip");
    let requested = Rc::new(Cell::new(None::<Rect>));
    let clip_for_frame = Rc::clone(&requested);

    let seen = Rc::new(RefCell::new(None::<(Arc<Recorded>, Rect)>));
    let out = Rc::clone(&seen);

    let mut fixture = Fixture::new(move |ui| {
        let outer = ui.clip_rect();

        if let Some(clip) = clip_for_frame.get() {
            ui.set_clip_rect(outer.intersect(clip));
        }

        let applied = ui.clip_rect();

        let (_, recorded) = inspect::record(ui, key, |ui| {
            Button::command(Bound::Apply).show(ui);
        });

        ui.set_clip_rect(outer);

        if let Some(recorded) = recorded {
            *out.borrow_mut() = Some((recorded, applied));
        }
    });

    fixture.ctx().disable_accesskit();
    fixture.settle();

    let command = CommandRef::from(Bound::Apply);

    let geometry = |recorded: &Recorded| {
        let element = recorded.elements.iter().find(|element| element.part.is_none() && element.command.as_ref() == Some(&command))?;

        let hit = recorded.hits.iter().find(|hit| hit.owner == element.id && hit.part.is_none())?;

        Some((hit.bounds, hit.rect, hit.clipped_rect()))
    };

    let (original_bounds, original, outer) = {
        let seen = seen.borrow();
        let (recorded, outer) = seen.as_ref().expect("the initial region ran");

        let (bounds, raw, clipped) = geometry(recorded).expect("the command has a hit area");

        assert!(raw.is_positive());
        assert!(outer.contains_rect(raw));
        assert_eq!(clipped, Some(raw));

        (bounds, raw, *outer)
    };

    // Cut through the middle of the command's hit rectangle.
    let mut clip = outer;
    clip.max.x = original.center().x;

    requested.set(Some(clip));
    fixture.settle();

    {
        let seen = seen.borrow();
        let (recorded, applied) = seen.as_ref().expect("the clipped region ran");

        let (bounds, raw, clipped) = geometry(recorded).expect("the partially visible command is recorded");

        let expected = raw.intersect(*applied);

        assert!(expected.is_positive());
        assert!(expected.width() < raw.width());

        println!(
            "CLIPPED_GEOMETRY | raw={raw:?} \
             actual={clipped:?} expected={expected:?}"
        );

        assert_eq!(clipped, Some(expected), "RECOVERY_OF_CLIPPED_GEOMETRY: hit extends beyond its clip",);

        assert_eq!(bounds, original_bounds);
        assert_eq!(raw, original);
        assert_eq!(recorded.command_hit_rects(fixture.ctx(), &command), vec![expected], "the command query returns the clipped rectangle",);
    }

    // Move the clip beyond the control entirely. A fully clipped
    // command must not report a positive clipped hit rectangle.
    let mut hidden = outer;
    hidden.min.x = original.max.x + 5.0;

    requested.set(Some(hidden));
    fixture.settle();

    let seen = seen.borrow();
    let (recorded, _) = seen.as_ref().expect("the hidden region ran");

    let hidden_geometry = geometry(recorded);

    assert!(recorded.command_hit_rects(fixture.ctx(), &command).is_empty(), "the command query excludes fully clipped hits",);

    println!("HIDDEN_GEOMETRY | {hidden_geometry:?}");

    assert!(hidden_geometry.is_none_or(|(_, _, clipped)| clipped.is_none()), "a fully clipped command must not offer a clipped hit rectangle",);
}

/// A settled command view may replay at a new place under
/// a different clip. Its hit rectangle must follow both.
#[trial]
fn a_replayed_command_hit_area_respects_the_new_clip() {
    use craft_ui::runtime::inspect::HitArea;
    use craft_ui::testing::layout::in_region;
    use craft_ui::testing::{Frames, audit_replays};
    use egui::{pos2, vec2};

    #[derive(MemoProps)]
    struct InspectedCommand {}

    fn key() -> Id {
        Id::NULL.with("trial.inspect.replayed-command-clip")
    }

    fn show(_: &mut InspectedCommand, ui: &mut Ui) {
        inspect::record(ui, key(), |ui| {
            Button::command(Bound::Apply).show(ui);
        });
    }

    fn command_hit(record: &Recorded) -> &HitArea {
        let command = CommandRef::from(Bound::Apply);

        let element = record
            .elements
            .iter()
            .find(|element| element.part.is_none() && element.command.as_ref() == Some(&command))
            .expect("the command is recorded");

        record.hits.iter().find(|hit| hit.owner == element.id && hit.part.is_none()).expect("the command has a hit area")
    }

    let mut frames = Frames::new();

    frames.ctx.disable_accesskit();
    audit_replays(&frames.ctx, false);

    let draw = |frames: &mut Frames, y: f32, bottom: Option<f32>| {
        let room = Rect::from_min_size(pos2(30.0, y), vec2(250.0, 80.0));

        let mut hit = None;
        let mut applied = Rect::NOTHING;

        frames.frame(vec![], |ui| {
            let outer = ui.clip_rect();
            let mut clip = outer;

            if let Some(bottom) = bottom {
                clip.max.y = clip.max.y.min(bottom);
            }

            ui.set_clip_rect(clip);
            applied = ui.clip_rect();

            in_region(ui, room, |ui| {
                MemoView::new("clipped-command", InspectedCommand {}, show).show(ui);
            });

            hit = inspect::recorded(ui.ctx(), key()).map(|record| command_hit(&record).clone());

            ui.set_clip_rect(outer);
        });

        (hit.expect("the inspection record exists"), applied)
    };

    // Establish a settled, fully visible view.
    for _ in 0..3 {
        draw(&mut frames, 40.0, None);
    }

    let (original, _) = draw(&mut frames, 40.0, None);

    assert_eq!(original.clipped_rect(), Some(original.rect),);

    let shift = vec2(0.0, 32.0);

    // The moved command crosses the new clipping boundary.
    let bottom = original.rect.center().y + shift.y;

    let (moved, clip) = draw(&mut frames, 72.0, Some(bottom));

    let runs = last_frame_memo_runs(&frames.ctx);

    println!("MEMO_RUNS | {runs:?}");

    assert!(
        runs.iter().any(|(name, _, run)| { name.ends_with("InspectedCommand") && *run == MemoRun::Replayed }),
        "the command view must actually replay: {runs:?}",
    );

    assert_eq!(moved.owner, original.owner);

    assert_eq!(moved.rect, original.rect.translate(shift), "raw geometry follows the view",);

    let expected = moved.rect.intersect(clip);

    assert!(expected.is_positive());
    assert!(expected.height() < moved.rect.height());

    println!(
        "REPLAY_GEOMETRY | raw={:?} \
         clipped={:?} expected={expected:?}",
        moved.rect,
        moved.clipped_rect(),
    );

    assert_eq!(moved.clipped_rect(), Some(expected), "REPLAY_CLIP: replay retained obsolete clipping geometry",);

    // Compare with a separately rendered view at the same
    // place and clip, without reusing the original context.
    let mut fresh = Frames::new();
    fresh.ctx.disable_accesskit();
    audit_replays(&fresh.ctx, false);

    let (rendered, rendered_clip) = draw(&mut fresh, 72.0, Some(bottom));

    assert_eq!(rendered_clip, clip, "both contexts use the same clipping boundary",);

    assert_eq!(rendered.bounds, moved.bounds, "replayed and freshly rendered sensing bounds agree",);

    assert_eq!(rendered.rect, moved.rect, "replayed and freshly rendered hit rectangles agree",);

    assert_eq!(rendered.clipped_rect(), Some(expected), "the fresh render respects the clipping boundary",);

    assert_eq!(rendered.clipped_rect(), moved.clipped_rect(), "replayed and freshly rendered clipped geometry agree",);
}

/// A region reading a control on a transformed layer receives
/// its raw and clipped hit geometry in the region's coordinates.
#[trial]
fn clipped_hit_geometry_follows_transformed_layers() {
    use craft_ui::runtime::inspect::HitArea;
    use egui::emath::TSTransform;
    use egui::{Area, LayerId, Order, pos2, vec2};

    fn render(scale: f32, local: bool, hidden: bool) -> (HitArea, Rect) {
        let seen = Rc::new(RefCell::new(None));
        let out = Rc::clone(&seen);

        let key = Id::NULL.with("trial.inspect.transformed");
        let area_id = Id::NULL.with("trial.inspect.transformed.area");

        let transform = TSTransform::new(vec2(120.0, 80.0), scale);

        let mut fixture = Fixture::new(move |ui| {
            let layer = LayerId::new(Order::Foreground, area_id);

            let mut applied = Rect::NOTHING;

            let mut show_area = |parent: &mut Ui| {
                parent.ctx().set_transform_layer(layer, transform);

                Area::new(area_id)
                    .order(Order::Foreground)
                    .fixed_pos(pos2(30.0, 40.0))
                    .constrain(false)
                    .fade_in(false)
                    .show(parent.ctx(), |ui| {
                        ui.set_clip_rect(Rect::from_min_max(
                            pos2(if hidden { 110.0 } else { 0.0 }, 0.0),
                            pos2(if hidden { 150.0 } else { 60.0 }, 200.0),
                        ));

                        applied = ui.clip_rect();

                        if local {
                            inspect::record(ui, key, |ui| {
                                Button::command(Bound::Apply).show(ui);
                            })
                            .1
                        } else {
                            Button::command(Bound::Apply).show(ui);
                            None
                        }
                    })
                    .inner
            };

            let recorded = if local {
                show_area(ui)
            } else {
                inspect::record(ui, key, |ui| {
                    show_area(ui);
                })
                .1
            };

            if let Some(recorded) = recorded {
                *out.borrow_mut() = Some((recorded, applied));
            }
        });

        fixture.ctx().disable_accesskit();
        fixture.settle();

        let seen = seen.borrow();

        let (recorded, clip) = seen.as_ref().expect("the transformed region ran");

        let command = CommandRef::from(Bound::Apply);

        let element = recorded
            .elements
            .iter()
            .find(|element| element.part.is_none() && element.command.as_ref() == Some(&command))
            .expect("the transformed command is recorded");

        let hit = recorded.hits.iter().find(|hit| hit.owner == element.id && hit.part.is_none()).expect("the transformed command has a hit area");

        let expected = hit.clipped_rect().map(|rect| if local { transform * rect } else { rect });

        let actual = recorded.command_hit_rects(fixture.ctx(), &command);

        match expected {
            Some(expected) => {
                assert_eq!(actual.len(), 1);
                assert_rect(actual[0], expected);
            }
            None => assert!(actual.is_empty()),
        }

        (hit.clone(), *clip)
    }

    fn assert_rect(actual: Rect, expected: Rect) {
        const TOLERANCE: f32 = 0.01;

        assert!(
            actual.min.distance(expected.min) < TOLERANCE && actual.max.distance(expected.max) < TOLERANCE,
            "TRANSFORMED_CLIP: actual={actual:?}, expected={expected:?}",
        );
    }

    for scale in [1.5, 2.0] {
        let transform = TSTransform::new(vec2(120.0, 80.0), scale);

        let (local, local_clip) = render(scale, true, false);
        let (parent, parent_clip) = render(scale, false, false);

        assert_eq!(local_clip, parent_clip);

        let expected_local = local.rect.intersect(local_clip);

        assert!(expected_local.is_positive());
        assert!(expected_local.width() < local.rect.width());

        assert_rect(local.clipped_rect().expect("local clipped hit"), expected_local);

        assert_rect(parent.bounds, transform * local.bounds);
        assert_rect(parent.rect, transform * local.rect);

        let expected_parent = transform * expected_local;

        println!(
            "TRANSFORMED_GEOMETRY | scale={scale} \
             local={expected_local:?} \
             parent={:?} expected={expected_parent:?}",
            parent.clipped_rect(),
        );

        assert_rect(parent.clipped_rect().expect("TRANSFORMED_CLIP: missing parent hit"), expected_parent);

        for local in [true, false] {
            let (hidden, _) = render(scale, local, true);

            assert!(hidden.clipped_rect().is_none(), "TRANSFORMED_CLIP: fully clipped hit must be absent",);
        }
    }
}

/// Controls with the same command id but different parameters
/// retain their own geometry.
#[trial]
fn command_hit_rects_distinguish_parameterised_bindings() {
    fn command(percent: u32) -> CommandRef {
        CommandRef::parse_key(&format!("trial.zoom {{\"percent\":{percent}}}")).expect("valid parameterised command")
    }

    let seen: Rc<RefCell<Option<Arc<Recorded>>>> = Rc::new(RefCell::new(None));

    let out = Rc::clone(&seen);

    let mut fixture = Fixture::new(move |ui| {
        let (_, recorded) = inspect::record(ui, Id::NULL.with("trial.inspect.parameters"), |ui| {
            Stack::new().show(ui, |ui, _| {
                Button::new("100%").command(command(100)).show(ui);
                Button::new("200%").command(command(200)).show(ui);
                Button::new("Reset").command(CommandRef::new("trial.reset")).show(ui);
            });
        });

        if let Some(recorded) = recorded {
            *out.borrow_mut() = Some(recorded);
        }
    });

    fixture.ctx().disable_accesskit();
    fixture.settle();

    let seen = seen.borrow();
    let recorded = seen.as_ref().expect("the region is recorded");

    let query = |command: &CommandRef| recorded.command_hit_rects(fixture.ctx(), command);

    let first = query(&command(100));
    let second = query(&command(200));

    assert_eq!(first.len(), 1, "COMMAND_PARAMETERS: only the 100% control matches",);

    assert_eq!(second.len(), 1, "COMMAND_PARAMETERS: only the 200% control matches",);

    assert!(!first[0].intersect(second[0]).is_positive(), "the two bindings have distinct hit geometry",);

    for (percent, actual) in [(100, first[0]), (200, second[0])] {
        let bound = command(percent);

        let element = recorded
            .elements
            .iter()
            .find(|element| element.part.is_none() && element.command.as_ref() == Some(&bound))
            .expect("the exact command is recorded");

        let hit = recorded.hits.iter().find(|hit| hit.owner == element.id && hit.part == element.part).expect("the command has a hit area");

        assert_eq!(Some(actual), hit.clipped_rect(), "the query returns this binding's own geometry",);
    }

    assert!(query(&command(300)).is_empty(), "COMMAND_PARAMETERS: unknown parameters do not match",);

    assert!(query(&CommandRef::new("trial.zoom")).is_empty(), "COMMAND_PARAMETERS: a bare id is not a parameter wildcard",);

    let reset = query(&CommandRef::new("trial.reset"));
    let empty = CommandRef::parse_key("trial.reset {}").expect("valid empty parameters");

    assert_eq!(reset.len(), 1);
    assert_eq!(query(&empty), reset, "null and empty parameters retain CommandRef equality",);
}
