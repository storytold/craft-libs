//! A `Bar` too short for its members: it lays out under right-to-left as the mirror of left-to-right, and its end
//! region shares the members' line; a member that fills takes the room the bar leaves; a rule before a member the bar
//! hides is not drawn, and a settled bar replays it so; a button label elides no further than its readable least.

use craft_behavior::IconId;
use craft_behavior::geometry::Constraint;
use craft_i18n::Direction;
use craft_theme::Size;
use craft_ui::bars::{Bar, BarItem, BarItems, BarKind, ConstraintFields, ItemDisplay};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::{Checkbox, Segmented};
use craft_ui::contract::{Bind, Entry, MemoProps, MemoView, Props as _, Role, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Divider, Elide, Text};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::commands::EditCommands;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::pointer;
use craft_ui::testing::{Fixture, Frames, MemoRun, last_frame_memo_runs, last_pass_memo_runs, trial};
use craft_ui::value_drag::Slider;
use egui::{Pos2, Rect, Shape, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const SLACK: f32 = 0.5;
const ROOM: Vec2 = Vec2::new(400.0, 80.0);
const NAMES: &[&str] = &["Style", "Width", "Height", "Undo"];

/// An options bar with the Style, Width and Height cells, a rule and a text item strip, in `direction`.
fn options_bar(direction: Direction) -> Fixture {
    let mut fixture = Fixture::new(|ui| {
        let mut constraint = Constraint::Free;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            ConstraintFields::new(Bind::bound(&mut constraint)).show(ui);
            Divider::vertical().show(ui);
            let items = [EditCommands::Undo, EditCommands::Redo].map(|command| BarItem::new(command).display(ItemDisplay::Text));
            BarItems::new(items.to_vec()).label("Edit").show(ui);
        });
    });
    fixture.direction(direction).room(ROOM).settle();
    fixture
}

fn rects(fixture: &Fixture) -> Vec<Option<Rect>> {
    NAMES.iter().map(|name| fixture.by_label(name).map(|target| target.rect)).collect()
}

#[trial]
fn a_bar_too_short_for_its_members_lays_out_under_rtl_as_the_mirror_of_ltr() {
    let (ltr, rtl) = (rects(&options_bar(Direction::Ltr)), rects(&options_bar(Direction::Rtl)));
    for ((name, a), b) in NAMES.iter().zip(&ltr).zip(&rtl) {
        let (Some(a), Some(b)) = (a, b) else { panic!("{name}: shown in one direction only: {a:?} / {b:?}") };
        let mirror = (ROOM.x - a.max.x, ROOM.x - a.min.x);
        assert!(
            (b.min.x - mirror.0).abs() <= SLACK && (b.max.x - mirror.1).abs() <= SLACK,
            "{name} at {a:?} under left-to-right is at {b:?} under right-to-left, not at x {mirror:?}"
        );
    }
}

/// The centre lines of a body member and of the cancel button in an options bar `width` wide with a commit and a
/// cancel button, a select and four buttons.
fn centre_lines(width: f32) -> (f32, f32) {
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0u8, "Normal"), Entry::new(1, "Fixed Ratio")];
        Bar::new("Options", BarKind::Options).commit_cancel("Commit", "Cancel").show(ui, |ui, _| {
            Field::new("Style").show(ui, |ui, _| Select::new("Style", Bind::given(0u8), &entries).show(ui));
            for at in 0..4 {
                Button::new(format!("Button {at}")).show(ui);
            }
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    let centre = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("no {name}")).rect.center().y;
    (centre("Button 0"), centre("Cancel"))
}

#[trial]
fn the_end_region_shares_the_line_of_the_members_whether_the_bar_overflows_or_not() {
    for width in [900.0, 300.0] {
        let (member, cancel) = centre_lines(width);
        assert!((member - cancel).abs() <= SLACK, "at {width}: the members' centre line is {member}, the cancel button's {cancel}");
    }
}

/// The rects of a seek slider that fills and of the readout after it in a tool bar `width` wide.
fn filled(width: f32) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let (mut slider, mut readout) = (Rect::NOTHING, Rect::NOTHING);
        Bar::new("Media", BarKind::Tool).show(ui, |ui, _| {
            IconButton::new(IconId::new("play")).label("Play").show(ui);
            slider = Slider::new(Bind::given(2.0), 0.0..=10.0).sizing(Sizing::FillWidth).label("Seek").show(ui).response.rect;
            readout = Text::new("0:12.50").show(ui).rect;
        });
        out.set((slider, readout));
    });
    fixture.room(Vec2::new(width, 160.0)).settle();
    seen.get()
}

#[trial]
fn a_member_that_fills_takes_the_room_its_bar_leaves() {
    let (narrow, wide) = (filled(400.0), filled(700.0));
    let grown = 300.0 - SLACK;
    assert!(wide.0.width() - narrow.0.width() >= grown, "the seek slider grew from {:?} to {:?} in a 300 pt wider bar", narrow.0, wide.0);
    assert!(
        (700.0 - wide.1.max.x - (400.0 - narrow.1.max.x)).abs() <= SLACK,
        "the readout keeps its place at the bar's end: {:?} / {:?}",
        narrow.1,
        wide.1
    );
}

/// A row that fills a bar takes all the room its bar leaves, though the bar's members can scroll.
#[trial]
fn a_row_that_fills_a_bar_takes_all_the_room_the_bar_leaves() {
    let row = |width: f32| {
        let seen = Rc::new(Cell::new(Rect::NOTHING));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            Bar::new("Media", BarKind::Tool).show(ui, |ui, _| {
                let row = Row::new().fill_width().show(ui, |ui, _| {
                    Button::new("Export the selected frames").show(ui);
                });
                out.set(row.output.rect);
            });
        });
        fixture.room(Vec2::new(width, 160.0)).settle();
        seen.get()
    };
    let (narrow, wide) = (row(400.0), row(700.0));
    assert!(wide.width() - narrow.width() >= 300.0 - SLACK, "the row grew from {narrow:?} to {wide:?} in a 300 pt wider bar");
}

/// The rects of a button and of the button inside the field after it, in an options bar `width` wide.
fn button_and_field(width: f32) -> [Rect; 2] {
    let labels = ["Match the first selected object", "Reset every value to its default"];
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            Button::new(labels[0]).show(ui);
            Field::new("Values").show(ui, |ui, _| Button::new(labels[1]).show(ui));
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    labels.map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("no {label}")).rect)
}

/// A field in a bar that has its width keeps its content's width when the bar is too short: the button before it
/// narrows to leave it that.
#[trial]
fn a_field_in_a_short_bar_keeps_its_width_and_the_button_before_it_narrows() {
    let [wide_button, wide_inner] = button_and_field(900.0);
    let width = wide_inner.right() - wide_button.width() / 8.0;
    let [button, inner] = button_and_field(width);
    assert!(button.width() < wide_button.width() - SLACK, "the button kept its width {}", button.width());
    assert!((inner.width() - wide_inner.width()).abs() <= SLACK, "the field's button went from {} to {}", wide_inner.width(), inner.width());
}

/// An options bar `width` wide with eight buttons, and the clicks each button reported.
fn buttons(width: f32) -> (Fixture, Rc<Cell<[u32; 8]>>) {
    let clicks = Rc::new(Cell::new([0u32; 8]));
    let seen = Rc::clone(&clicks);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            for at in 0..8 {
                if Button::new(format!("Button {at}")).show(ui).clicked() {
                    let mut counts = seen.get();
                    counts[at] += 1;
                    seen.set(counts);
                }
            }
        });
    });
    fixture.room(Vec2::new(width, 80.0)).settle();
    (fixture, clicks)
}

#[trial]
fn a_member_the_bar_shows_in_part_is_not_shown_until_it_is_whole() {
    let mut checked = 0;
    for width in (200..=420).step_by(9) {
        let width = width as f32;
        let (fixture, _) = buttons(width);
        // A button that starts well inside the bar and ends past it.
        let straddles = (0..8).find_map(|at| {
            let rect = fixture.by_label(&format!("Button {at}"))?.rect;
            (rect.min.x + 2.0 < width - 20.0 && rect.max.x > width).then_some((at, rect))
        });
        let Some((at, rect)) = straddles else { continue };
        let (mut fixture, clicks) = buttons(width);
        fixture.click_at(egui::pos2(rect.min.x + 2.0, rect.center().y));
        assert_eq!(clicks.get()[at], 0, "at {width}: Button {at} at {rect:?}, shown in part, took a click");
        let node = fixture.by_label(&format!("Button {at}")).expect("the button shown in part").node;
        let bounds = fixture.platform_tree().bounds_of(node).expect("the platform gets the button's bounds");
        assert!(!bounds.is_positive(), "at {width}: Button {at}, shown in part, has bounds {bounds:?} a hit test finds");
        let first = fixture.by_label("Button 0").expect("the first button");
        fixture.click(&first);
        assert_eq!(clicks.get()[0], 1, "at {width}: the first button, shown whole, took no click");
        checked += 1;
    }
    assert!(checked > 0, "no width put a button across the bar's end");
}

/// The radio buttons of an options bar `width` wide whose body holds a select and a segmented control the end region
/// repeats, each with the bounds of its node as the platform gets them.
fn radio_bounds(width: f32) -> Vec<(String, Rect)> {
    let mut fixture = Fixture::new(|ui| {
        let themes = [Entry::new(0u8, "Theme A"), Entry::new(1, "Theme B")];
        let modes = [Entry::new(0u8, "Light"), Entry::new(1, "Dark"), Entry::new(2, "System")];
        Bar::new("Appearance", BarKind::Options)
            .trailing(|ui, _| {
                Field::new("Workspace").show(ui, |ui, _| Segmented::new("Workspace", Bind::given(0u8), &modes).show(ui));
            })
            .show(ui, |ui, _| {
                Field::new("Theme").show(ui, |ui, _| Select::new("Theme", Bind::given(0u8), &themes).show(ui));
                Field::new("Mode").show(ui, |ui, _| Segmented::new("Mode", Bind::given(1u8), &modes).show(ui));
            });
    });
    fixture.density(Size::Compact).room(Vec2::new(width, 80.0)).settle();
    let tree = fixture.platform_tree();
    tree.with_role(Role::RADIO_BUTTON)
        .into_iter()
        .filter_map(|node| Some((tree.name_of(node).unwrap_or_default().to_owned(), tree.bounds_of(node)?)))
        .collect()
}

/// A member the bar hides in whole or in part has no bounds over a control of the end region, where a hit test by
/// assistive technology would find the hidden member.
#[trial]
fn a_member_the_bar_hides_has_no_bounds_over_the_end_region() {
    for width in (300..=520).step_by(20) {
        let width = width as f32;
        let radios = radio_bounds(width);
        assert!(radios.len() >= 6, "at {width}: both segmented controls report their radio buttons: {radios:?}");
        for (at, (name, rect)) in radios.iter().enumerate() {
            for (other, other_rect) in &radios[at + 1..] {
                let overlap = rect.intersect(*other_rect);
                assert!(
                    overlap.width() <= 0.0 || overlap.height() <= 0.0,
                    "at {width}: the bounds of {name} {rect:?} and {other} {other_rect:?} overlap"
                );
            }
        }
    }
}

/// A bar `width` wide holding an icon button, a rule and a second icon button; `rects` gets the parts of the two
/// buttons the bar shows (their interact rects). Icon buttons keep their width, so nothing in the line narrows to
/// make room.
fn rule_bar(ui: &mut Ui, width: f32, rects: &std::cell::Cell<(Rect, Rect)>) {
    in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 80.0)), |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let first = IconButton::new(IconId::new("plus")).label("First").show(ui).interact_rect;
            Divider::vertical().show(ui);
            let second = IconButton::new(IconId::new("minus")).label("Second").show(ui).interact_rect;
            rects.set((first, second));
        });
    });
}

/// Whether `shapes` draw anything between the two buttons of `rects`: the rule, there being nothing else.
fn draws_rule(shapes: &[Shape], (first, second): (Rect, Rect)) -> bool {
    let between = Rect::from_min_max(Pos2::new(first.max.x, first.min.y - 4.0), Pos2::new(second.min.x, first.max.y + 4.0));
    shapes.iter().map(Shape::visual_bounding_rect).any(|bounds| bounds.is_positive() && between.contains_rect(bounds))
}

/// The shapes a bar `width` wide paints once settled, and its buttons' rects.
fn rule_bar_shapes(width: f32) -> (Vec<Shape>, (Rect, Rect)) {
    let rects = std::cell::Cell::new((Rect::NOTHING, Rect::NOTHING));
    let mut frames = Frames::new();
    frames.idle(4, |ui| rule_bar(ui, width, &rects));
    let shapes = frames.frame_shapes(|ui| rule_bar(ui, width, &rects));
    (shapes, rects.get())
}

/// A width at which the bar's view ends inside the second button of `rects`, as a wide bar lays it out.
fn cutting_width((_, second): (Rect, Rect)) -> f32 {
    (second.min.x + second.max.x) / 2.0
}

#[trial]
fn a_rule_before_a_member_the_bar_hides_is_not_drawn() {
    let (shown, rects) = rule_bar_shapes(900.0);
    assert!(draws_rule(&shown, rects), "with both buttons whole the rule between them is drawn");
    let (cut, (_, hidden)) = rule_bar_shapes(cutting_width(rects));
    assert!(!hidden.is_positive(), "the second button shows at {hidden:?} in a bar that ends inside it");
    assert!(!draws_rule(&cut, rects), "the rule before the hidden button is drawn");
}

#[trial]
fn a_bar_rule_paints_between_the_members_of_a_transformed_layer() {
    let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let scene = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 80.0)), |ui| {
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                let visible = ui.clip_rect();
                let at = Pos2::new(visible.left() + 20.0, visible.center().y);
                let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("transformed members"));
                let transform = egui::emath::TSTransform::new(Vec2::new(120.0, 0.0) - at.to_vec2() * 0.5, 1.5);
                ui.ctx().set_transform_layer(layer, transform);
                ui.ctx().set_sublayer(ui.layer_id(), layer);
                ui.scope_builder(egui::UiBuilder::new().layer_id(layer), |ui| {
                    ui.set_clip_rect(transform.inverse() * visible);
                    let first = IconButton::new(IconId::new("plus")).label("First").show(ui).interact_rect;
                    Divider::vertical().show(ui);
                    let second = IconButton::new(IconId::new("minus")).label("Second").show(ui).interact_rect;
                    rects.set((transform * first, transform * second));
                });
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, scene);
    let shapes = frames.frame_shapes(scene);
    let (first, second) = rects.get();
    assert!(first.is_positive() && second.is_positive(), "both transformed members are visible");
    let rules = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points: [top, bottom], .. } if top.x == bottom.x => Some((*top, *bottom)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        rules
            .iter()
            .any(|(top, bottom)| { top.x > first.right() && top.x < second.left() && top.y < first.center().y && bottom.y > first.center().y }),
        "the divider paints between the transformed members {first:?} and {second:?}, vertical lines: {rules:?}"
    );
}

#[trial]
fn a_transformed_bar_rule_still_paints_when_its_memoized_section_moves() {
    let left = Rc::new(Cell::new(0.0));
    let bar_left = Rc::clone(&left);
    let mut fixture = Fixture::new(move |ui| {
        let room = Rect::from_min_size(Pos2::new(bar_left.get(), 0.0), Vec2::new(500.0, 80.0));
        in_region(ui, room, |ui| {
            ui.set_clip_rect(room);
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                IconButton::new(IconId::new("plus")).label("First").show(ui);
                MemoView::new("divider section", (), |_, ui| {
                    let layer = egui::LayerId::new(ui.layer_id().order, ui.scope_id().with("rule layer"));
                    // The rule's local clip lies outside the memo's clip in the parent layer.
                    let transform = egui::emath::TSTransform::from_translation(Vec2::new(-1000.0, 0.0));
                    ui.ctx().set_transform_layer(layer, transform);
                    ui.ctx().set_sublayer(ui.layer_id(), layer);
                    let to_local = transform.inverse();
                    let room = to_local * ui.available_rect_before_wrap();
                    // The bar paints the deferred rule after the memo closes. The child adds no paint or hit targets.
                    let mut child = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(room).invisible());
                    child.set_clip_rect(to_local * ui.clip_rect());
                    Divider::vertical().show(&mut child);
                    ui.advance_cursor_after_rect(transform * child.min_rect());
                })
                .show(ui);
                IconButton::new(IconId::new("minus")).label("Second").show(ui);
            });
        });
    });
    fixture.room(Vec2::new(600.0, 80.0));
    fixture.ctx().disable_accesskit();
    fixture.settle();
    let rule_x = |fixture: &mut Fixture| {
        fixture.frame_clipped_shapes().iter().find_map(|(clip, shape)| match shape {
            Shape::LineSegment { points: [top, bottom], .. }
                if top.x == bottom.x && top.y < bottom.y && clip.is_positive() && clip.intersects(shape.visual_bounding_rect()) =>
            {
                Some(top.x)
            }
            _ => None,
        })
    };
    let before = rule_x(&mut fixture).expect("the divider paints at its original placement");
    left.set(40.0);
    let after = rule_x(&mut fixture).expect("the divider still paints after the move");
    assert!(after > before, "the divider moves right with its section");
    assert!(last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Ran), "the divider section reruns after moving");

    assert!(rule_x(&mut fixture).is_some(), "the divider still paints in place");
    assert!(last_pass_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Ran), "the divider section reruns in place");
}

/// A view holding the rule bar `width` wide.
#[derive(MemoProps)]
struct RuleBar {
    width: f32,
}

fn rule_bar_view(props: &mut RuleBar, ui: &mut Ui) {
    rule_bar(ui, props.width, &Cell::new((Rect::NOTHING, Rect::NOTHING)));
}

/// A settled memoized view holding a bar that did not draw a rule before a member it hides replays the bar without the
/// rule.
#[trial]
fn a_settled_bar_replays_without_the_rule_before_a_member_it_hides() {
    let (_, wide) = rule_bar_shapes(900.0);
    let width = cutting_width(wide);
    let scene = |ui: &mut Ui| {
        MemoView::new("bar", RuleBar { width }, rule_bar_view).show(ui);
    };
    let runs = |frames: &Frames| last_frame_memo_runs(&frames.ctx).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count();
    let mut frames = Frames::new();
    frames.frame(vec![], scene);
    assert!(runs(&frames) > 0, "the first frame runs the view");
    frames.idle(30, scene);
    for frame in 0..4 {
        let shapes = frames.frame_shapes(scene);
        assert_eq!(runs(&frames), 0, "settled frame {frame} ran the view");
        assert!(!draws_rule(&shapes, wide), "settled frame {frame} replays a rule the run did not draw");
    }
}

/// A bar too short for its members knows it overflows from the content it measured in its first frame: a wheel turned
/// over it in the next frame scrolls the button it hides into view.
#[trial]
fn a_bar_too_short_for_its_members_takes_the_wheel_from_its_first_frame() {
    let (_, wide) = rule_bar_shapes(900.0);
    let width = cutting_width(wide);
    let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
    let scene = |ui: &mut Ui| rule_bar(ui, width, &rects);
    let mut frames = Frames::new();
    frames.frame(vec![pointer::moved(Pos2::new(width / 2.0, 40.0))], scene);
    let hidden = rects.get().1;
    assert!(!hidden.is_positive(), "the first frame shows the second button at {hidden:?} in a bar that ends inside it");
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(-40.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    };
    frames.frame(vec![wheel], scene);
    frames.idle(2, scene);
    let shown = rects.get().1;
    assert!(shown.is_positive(), "the wheel in the second frame left the second button out of the bar");
}

/// A bar `width` wide holding an icon button, a rule, a labelled checkbox, a rule and a second icon button; `rects`
/// gets the first button's and the checkbox's rects.
fn labelled_rule_bar(ui: &mut Ui, width: f32, rects: &std::cell::Cell<(Rect, Rect)>) {
    in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 80.0)), |ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let first = IconButton::new(IconId::new("plus")).label("First").show(ui).rect;
            Divider::vertical().show(ui);
            let checkbox = Checkbox::new(Bind::given(false)).label("Snap").show(ui).response.rect;
            Divider::vertical().show(ui);
            IconButton::new(IconId::new("minus")).label("Last").show(ui);
            rects.set((first, checkbox));
        });
    });
}

/// The rule before a labelled control the bar shows is drawn, though a member after it is hidden.
#[trial]
fn a_rule_before_a_labelled_control_the_bar_shows_is_drawn() {
    let shapes_at = |width: f32| {
        let rects = std::cell::Cell::new((Rect::NOTHING, Rect::NOTHING));
        let mut frames = Frames::new();
        frames.idle(4, |ui| labelled_rule_bar(ui, width, &rects));
        let shapes = frames.frame_shapes(|ui| labelled_rule_bar(ui, width, &rects));
        (shapes, rects.get())
    };
    let (shown, rects) = shapes_at(900.0);
    assert!(draws_rule(&shown, rects), "with every member whole the rule before the checkbox is drawn");
    let mut wide = Fixture::new(|ui| labelled_rule_bar(ui, 900.0, &std::cell::Cell::new((Rect::NOTHING, Rect::NOTHING))));
    wide.room(Vec2::new(900.0, 80.0)).settle();
    let last = wide.by_label("Last").expect("the last button").rect;
    let (cut, (_, checkbox)) = shapes_at(last.center().x);
    assert!(checkbox.is_positive() && checkbox.max.x < last.min.x, "the checkbox shows at {checkbox:?}");
    assert!(draws_rule(&cut, rects), "the rule before the shown checkbox is not drawn when the last button is hidden");
}

const VIEW_BUTTONS: &[&str] = &["Actual Pixels", "Fit Screen", "Fill Screen"];

/// The text each label of `VIEW_BUTTONS` in a bar `width` wide shows once settled before its ellipsis, for each label
/// shown cut, with the whole label.
fn cut_labels(width: f32) -> Vec<(String, &'static str)> {
    let scene = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 80.0)), |ui| {
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                for label in VIEW_BUTTONS {
                    Button::new(*label).show(ui);
                }
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, scene);
    let mut cut = Vec::new();
    for shape in frames.frame_shapes(scene) {
        let Shape::Text(text) = shape else { continue };
        let Some(kept) = text.galley.job.text.strip_suffix('…') else { continue };
        if let Some(label) = VIEW_BUTTONS.iter().find(|label| label.starts_with(kept)) {
            cut.push((kept.to_owned(), *label));
        }
    }
    cut
}

/// A bar too short for its buttons narrows their labels to their readable least, never to the ellipsis alone, and
/// scrolls past that.
#[trial]
fn a_button_label_in_a_bar_elides_no_further_than_its_readable_least() {
    let mut elided = 0;
    for width in (80..=400).step_by(8) {
        for (kept, label) in cut_labels(width as f32) {
            elided += 1;
            let readable: String = label.chars().take(TextRun::READABLE_CHARACTERS).collect();
            assert!(kept.starts_with(readable.trim_end()), "at {width}: {label:?} keeps {kept:?} before its ellipsis");
        }
    }
    assert!(elided > 0, "no width elided a label");
}

const PATH: &str = "/~/WWMM_2024.psd";

/// What the path of a bar `width` wide shows once settled, when it shows cut.
fn cut_path(width: f32) -> Option<String> {
    let scene = |ui: &mut Ui| {
        in_region(ui, Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 80.0)), |ui| {
            Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
                Button::new("Open").show(ui);
                Text::new(PATH).elide(Elide::Path).show(ui);
            });
        });
    };
    let mut frames = Frames::new();
    frames.idle(4, scene);
    frames.frame_shapes(scene).into_iter().find_map(|shape| match shape {
        Shape::Text(text) if text.galley.job.text.contains('…') => Some(text.galley.job.text.clone()),
        _ => None,
    })
}

/// A path whose folders are narrow and whose name is wide narrows to its readable least too: it keeps the name whole
/// after the ellipsis, or the first characters of the name before it, never fewer.
#[trial]
fn a_path_in_a_bar_elides_no_further_than_its_readable_least() {
    let name = PATH.rsplit('/').next().unwrap_or_default();
    let readable: String = name.chars().take(TextRun::READABLE_CHARACTERS).collect();
    let mut elided = 0;
    for width in (60..=300).step_by(4) {
        let Some(cut) = cut_path(width as f32) else { continue };
        elided += 1;
        assert!(cut.ends_with(name) || cut.starts_with(&readable), "at {width}: the path shows {cut:?}");
    }
    assert!(elided > 0, "no width elided the path");
}

/// The last member and the cancel button of an options bar of `members` buttons in `direction`, its end group after
/// the members or at the bar's end.
fn member_and_cancel(direction: Direction, members: usize, after: bool) -> (Rect, Rect) {
    let mut fixture = Fixture::new(move |ui| {
        let bar = Bar::new("Options", BarKind::Options).commit_cancel("Commit", "Cancel");
        let bar = if after { bar.end_after_members() } else { bar };
        bar.show(ui, |ui, _| {
            for at in 0..members {
                Button::new(format!("Button {at}")).show(ui);
            }
        });
    });
    fixture.direction(direction).room(ROOM).settle();
    let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("no {name}")).rect;
    (rect(&format!("Button {}", members - 1)), rect("Cancel"))
}

#[trial]
fn an_end_group_follows_the_members_only_where_the_bar_asks_and_both_fit() {
    let (member, cancel) = member_and_cancel(Direction::Ltr, 2, true);
    let gap = cancel.min.x - member.max.x;
    assert!(gap >= 0.0 && gap < cancel.width(), "the end group follows the last member: {member:?} {cancel:?}");
    let (rtl_member, rtl_cancel) = member_and_cancel(Direction::Rtl, 2, true);
    let rtl_gap = rtl_member.min.x - rtl_cancel.max.x;
    assert!((gap - rtl_gap).abs() <= SLACK, "right to left mirrors the gap: {gap} / {rtl_gap}");
    let (_, pinned) = member_and_cancel(Direction::Ltr, 2, false);
    assert!(pinned.min.x > cancel.max.x + cancel.width(), "a bar that does not ask keeps the group at its end");
    // Members that do not fit scroll before a group at the bar's end, asked or not.
    assert_eq!(member_and_cancel(Direction::Ltr, 12, true).1, member_and_cancel(Direction::Ltr, 12, false).1);
}
