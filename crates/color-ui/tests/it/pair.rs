//! `SwatchPair` wells take the theme's well shape (`shape.wells`): a round well is round to the pointer too. Focus
//! arrives at the active well, so a panel opening with the pair first activates no other well, and only focus moving
//! onto a well activates it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{Flow, Insets, Mixed, Proposal};
use craft_color_ui::ui::{PairWell, SwatchPair, SwatchPairOutput, SwatchPairStyle, Well};
use craft_theme::{Size, Srgba, ThemeId};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::primitives::MixedMark;
use craft_ui::runtime::env::{Direction, Overrides, with_env};
use craft_ui::style::Adjust;
use craft_ui::testing::pointer::{moved, press};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Ui, Vec2, vec2};

/// Where a click lands on the primary well in theme `theme`: at the well's middle and just inside the corner of its
/// square. Each is the well the click reached, if any.
fn clicks(theme: &str) -> [Option<Well>; 2] {
    let clicked = Rc::new(Cell::new(None));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Foreground colour", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Background colour", Srgba::rgb(1.0, 1.0, 1.0))];
        let shown = SwatchPair::<()>::new("Colours", wells, Bind::given(Well::Primary)).popover(false).show(ui);
        if shown.clicked.is_some() {
            seen.set(shown.clicked);
        }
    });
    fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).room(vec2(200.0, 200.0));
    fixture.settle();
    let well = fixture.by_role(Role::RADIO_BUTTON).first().expect("the primary well").rect;
    [well.center(), well.min + Vec2::splat(1.5)].map(|at| {
        clicked.set(None);
        fixture.click_at(at);
        fixture.settle();
        clicked.get()
    })
}

/// What the two pairs of the drag trial reported.
#[derive(Default)]
struct Log {
    first: Option<(Well, u8)>,
    second: Option<(Well, u8)>,
    over_second: Option<Well>,
}

/// A pair whose wells drag `first` and `first + 1`; it accepts every payload when `takes_all`, else only 2.
fn draggable(ui: &mut Ui, name: &'static str, first: u8, back: Mixed<Srgba>, takes_all: bool) -> SwatchPairOutput<u8> {
    let wells = [PairWell::new("Fore", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Back", back)];
    SwatchPair::<()>::new(name, wells, Bind::given(Well::Primary))
        .popover(false)
        .drags([Some(first), Some(first + 1)])
        .accepts(move |_, payload| takes_all || *payload == 2)
        .show(ui)
}

/// A point on the primary well that the secondary one does not cover, and the reverse.
fn in_primary(well: Rect) -> egui::Pos2 {
    well.min + well.size() * vec2(0.15, 0.5)
}

fn in_secondary(well: Rect) -> egui::Pos2 {
    well.min + well.size() * vec2(0.85, 0.5)
}

/// A well drags its payload past the slop and the well under the pointer takes it when `accepts` allows; a mixed well
/// drags nothing and takes nothing.
#[trial]
fn a_pair_well_drags_its_payload_and_takes_a_drop_a_mixed_well_does_neither() {
    let log = Rc::new(RefCell::new(Log::default()));
    let seen = log.clone();
    let mut fixture = Fixture::new(move |ui| {
        let first = draggable(ui, "First", 1, Mixed::Same(Srgba::WHITE), false);
        let second = draggable(ui, "Second", 3, Mixed::Mixed, true);
        let mut log = seen.borrow_mut();
        if first.dropped.is_some() {
            log.first = first.dropped;
        }
        if second.dropped.is_some() {
            log.second = second.dropped;
        }
        log.over_second = second.over;
    });
    fixture.room(vec2(240.0, 400.0));
    fixture.settle();
    let wells = fixture.by_role(Role::RADIO_BUTTON);
    let [a_primary, a_secondary, b_primary, b_secondary] = [0, 1, 2, 3].map(|i| wells[i].rect);
    let drag = |fixture: &mut Fixture, from: egui::Pos2, to: egui::Pos2| {
        *log.borrow_mut() = Log::default();
        fixture.drag_at(from, to - from);
    };

    drag(&mut fixture, in_primary(a_primary), in_secondary(a_secondary));
    assert_eq!(log.borrow().first, None, "payload 1 is refused by the pair that accepts only 2");

    drag(&mut fixture, in_secondary(a_secondary), in_primary(a_primary));
    assert_eq!(log.borrow().first, Some((Well::Primary, 2)), "the secondary well's payload lands on the primary one");

    drag(&mut fixture, in_primary(a_primary), in_primary(b_primary));
    assert_eq!(log.borrow().second, Some((Well::Primary, 1)), "the primary well's payload lands on the other pair's well");

    drag(&mut fixture, in_primary(a_primary), in_secondary(b_secondary));
    assert_eq!(log.borrow().second, None, "a mixed well takes no drop");

    *log.borrow_mut() = Log::default();
    let over = Cell::new(None);
    fixture.drag_at_pausing(in_primary(a_primary), in_primary(b_primary) - in_primary(a_primary), |_| over.set(log.borrow().over_second));
    assert_eq!(over.get(), Some(Well::Primary), "the well a payload is over is reported while it is held");

    drag(&mut fixture, in_secondary(b_secondary), in_primary(a_primary));
    assert_eq!(log.borrow().first, None, "a mixed well drags nothing");
    assert_eq!(log.borrow().over_second, None, "a mixed well starts no drag");
}

/// Adwaita's wells are round: a click in the corner of a well's square misses it. Pro's are square: it hits.
#[trial]
fn the_well_corner_follows_the_theme_well_shape() {
    assert_eq!(clicks("craft.adwaita"), [Some(Well::Primary), None], "round wells");
    assert_eq!(clicks("craft.pro"), [Some(Well::Primary), Some(Well::Primary)], "square wells");
}

/// A rest of the pointer on a well shows the well's label, and one on the Swap or Default button shows that button's
/// label: a host that names a well "Fill (X)" shows its key there.
#[trial]
fn a_rest_on_a_well_or_a_button_shows_its_label() {
    let mut fixture = Fixture::new(|ui| {
        let wells = [PairWell::new("Fill (X)", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke (X)", Srgba::rgb(1.0, 1.0, 1.0))];
        SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary))
            .swap_button("Swap (Shift+X)")
            .default_button("Default (D)")
            .popover(false)
            .show(ui);
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let wells = fixture.by_role(Role::RADIO_BUTTON);
    let swap = fixture.by_label("Swap (Shift+X)").expect("the Swap button").rect.center();
    let default = fixture.by_label("Default (D)").expect("the Default button").rect.center();
    let spots =
        [(in_primary(wells[0].rect), "Fill (X)"), (in_secondary(wells[1].rect), "Stroke (X)"), (swap, "Swap (Shift+X)"), (default, "Default (D)")];
    for (at, tip) in spots {
        fixture.frame(vec![moved(egui::pos2(199.0, 199.0))]);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|run| run.text == tip), "no {tip:?} before the rest");
        fixture.frame(vec![moved(at)]);
        fixture.advance(DELAY);
        fixture.settle();
        assert!(fixture.texts().iter().any(|run| run.text == tip), "a rest there shows {tip:?}");
    }
}

#[trial]
fn the_default_button_shows_the_hosts_colors_and_still_activates() {
    let front = Srgba::rgb(0.9, 0.1, 0.3);
    let back = Srgba::rgb(0.1, 0.7, 0.3);
    let activated = Rc::new(Cell::new(false));
    let seen = activated.clone();
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::WHITE), PairWell::new("Stroke", Srgba::BLACK)];
        let out = SwatchPair::new("Fill and Stroke", wells, Bind::given(Well::Primary))
            .default_button("Default")
            .default_button_colors([Some(front), Some(back)])
            .popover(false)
            .show(ui);
        if out.defaults {
            seen.set(true);
        }
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let button = fixture.by_label("Default").expect("the Default button");
    let shapes = fixture.frame_clipped_shapes();
    let placed = |color: Srgba| {
        shapes.iter().find_map(|(clip, shape)| match shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::from(color) && button.rect.contains_rect(rect.rect) => {
                let visible = rect.rect.intersect(*clip);
                visible.is_positive().then_some(rect.rect)
            }
            _ => None,
        })
    };
    let front_at = placed(front).expect("the front color is visible inside the default button");
    let back_at = placed(back).expect("the back color is visible inside the default button");
    assert!(front_at.min.x < back_at.min.x && front_at.min.y < back_at.min.y, "the front color is the top-left square");
    fixture.click_at(button.rect.center()).settle();
    assert!(activated.get(), "the default button still reports its command");
}

/// The presses of the default, preset and swap buttons that a pair reported.
type Presses = Rc<Cell<[bool; 3]>>;

/// A pair in a room `width` wide, with the default, preset and swap buttons that `buttons` asks for.
fn preset_pair(width: f32, buttons: [bool; 3], clicked: &Presses) -> Fixture {
    let clicked = Rc::clone(clicked);
    Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(0.2, 0.6, 0.4))];
        ui.allocate_ui(vec2(width, 200.0), |ui| {
            let mut pair = SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary));
            let [with_default, with_preset, with_swap] = buttons;
            if with_swap {
                pair = pair.swap_button("Swap");
            }
            if with_default {
                pair = pair.default_button("Default").default_button_colors([None, Some(Srgba::rgb(0.9, 0.1, 0.3))]);
            }
            if with_preset {
                pair = pair.preset_button("Plain", [Some(Srgba::WHITE), Some(Srgba::BLACK)]);
            }
            // `drags` makes a pair of another type, which keeps the button.
            let out = pair.drags([Some(1u8), None]).popover(false).fill_width(true).show(ui);
            let [defaults, preset, swap] = clicked.get();
            clicked.set([defaults || out.defaults, preset || out.preset, swap || out.swap]);
        });
    })
}

/// The preset button stands between the default and swap buttons, shows its own colors and reports its own press. The
/// wells and the pair's size are as without it, in a narrow, a full-size and a wide room.
#[trial]
fn a_preset_button_stands_after_the_default_one_and_moves_no_well() {
    let full = pair_in(200.0, 1.0).0.width();
    for direction in [Direction::Ltr, Direction::Rtl] {
        for width in [full * 0.6, full, full * 2.0] {
            let shown = |with_preset: bool, clicked: &Presses| {
                let mut fixture = preset_pair(width, [true, with_preset, true], clicked);
                fixture.direction(direction).room(vec2(200.0, 200.0)).settle();
                fixture
            };
            let clicked = Presses::default();
            let without = shown(false, &clicked);
            assert!(without.by_label("Plain").is_none(), "no preset button unless the host asks for one");
            let mut fixture = shown(true, &clicked);
            let ((pair, [fill, stroke, default, swap]), (alone, [alone_fill, alone_stroke, ..])) = (pair_rects(&fixture), pair_rects(&without));
            assert_eq!((pair, fill, stroke), (alone, alone_fill, alone_stroke), "{direction:?} at {width}: the wells stay");

            let preset = fixture.by_label("Plain").expect("the preset button").rect;
            let row = if direction == Direction::Rtl { [swap, preset, default] } else { [default, preset, swap] };
            assert!(row[0].right() <= row[1].left() + 0.01 && row[1].right() <= row[2].left() + 0.01, "{direction:?} at {width}: {row:?}");
            for button in row {
                assert!(button.is_positive() && pair.expand(0.01).contains_rect(button), "{direction:?} at {width}: {button:?} is in {pair:?}");
            }

            for color in [egui::Color32::WHITE, egui::Color32::BLACK] {
                let drawn = fixture.frame_clipped_shapes().iter().any(|(clip, shape)| match shape {
                    egui::Shape::Rect(rect) => rect.fill == color && preset.contains_rect(rect.rect) && rect.rect.intersect(*clip).is_positive(),
                    _ => false,
                });
                assert!(drawn, "{direction:?} at {width}: the preset's {color:?} is drawn inside its button");
            }
            assert_eq!(clicked.get(), [false; 3], "{direction:?} at {width}: nothing is reported before a press");
            for (button, pressed) in [(default, [true, false, false]), (preset, [false, true, false]), (swap, [false, false, true])] {
                clicked.set([false; 3]);
                fixture.click_at(button.center()).settle();
                assert_eq!(clicked.get(), pressed, "{direction:?} at {width}: a press is its own button's only");
            }
        }
    }
}

/// Without a default button the preset button stands at the start of the row over the wells, with or without a swap
/// button.
#[trial]
fn a_preset_button_without_a_default_one_stands_at_the_start() {
    for with_swap in [false, true] {
        let clicked = Presses::default();
        let mut fixture = preset_pair(60.0, [false, true, with_swap], &clicked);
        fixture.room(vec2(200.0, 200.0)).settle();
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is drawn")).rect;
        let (pair, preset, fill) = (rect("Fill and Stroke"), rect("Plain"), rect("Fill"));
        assert_eq!(preset.left(), pair.left(), "swap {with_swap}: the preset is at the pair's start");
        assert!(preset.top() >= pair.top() && preset.bottom() <= fill.top(), "swap {with_swap}: {preset:?} is over the well {fill:?}");
        fixture.click_at(preset.center()).settle();
        assert_eq!(clicked.get(), [false, true, false], "swap {with_swap}: the press is reported");
    }
}

/// Buttons wider than half the pair.
static WIDE_BUTTONS: Adjust<SwatchPairStyle> = Adjust::new("test.pair-wide-buttons", |style, _| style.buttons = style.well * 2.0);

/// A default and a swap button that an app enlarges past half the pair's width share it instead of overlapping.
#[trial]
fn enlarged_buttons_do_not_overlap() {
    let mut fixture = Fixture::new(|ui| {
        let wells = [PairWell::new("Fill", Srgba::WHITE), PairWell::new("Stroke", Srgba::BLACK)];
        with_env(
            ui,
            |scope| _ = scope.adjust(&WIDE_BUTTONS),
            |ui| {
                let pair = SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false);
                pair.swap_button("Swap").default_button("Default").show(ui);
            },
        );
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let (pair, [_, _, default, swap]) = pair_rects(&fixture);
    assert!(default.is_positive() && default.right() <= swap.left() + 0.01, "{default:?} ends before {swap:?}");
    assert!(pair.expand(0.01).contains_rect(default) && pair.expand(0.01).contains_rect(swap), "the buttons are in {pair:?}");
}

#[trial]
fn a_buttons_no_color_diagonal_mirrors_with_the_wells() {
    for (direction, preset) in [(Direction::Ltr, false), (Direction::Rtl, false), (Direction::Ltr, true), (Direction::Rtl, true)] {
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fill", Srgba::WHITE), PairWell::new("Stroke", Srgba::BLACK)];
            let pair = SwatchPair::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false);
            let colors = [None, Some(Srgba::WHITE)];
            let pair = if preset { pair.preset_button("Button", colors) } else { pair.default_button("Button").default_button_colors(colors) };
            pair.show(ui);
        });
        fixture.direction(direction).room(vec2(200.0, 200.0)).settle();
        let button = fixture.by_label("Button").expect("the button").rect;
        let shapes = fixture.frame_clipped_shapes();
        let diagonal = shapes.iter().find_map(|(_, shape)| match shape {
            egui::Shape::LineSegment { points, .. } if points.iter().all(|p| button.contains(*p)) => Some(*points),
            _ => None,
        });
        let [a, b] = diagonal.expect("the No Color glyph draws a diagonal inside the button");
        let slope = (a.x - b.x) * (a.y - b.y);
        assert!(if direction == Direction::Rtl { slope > 0.0 } else { slope < 0.0 }, "the diagonal follows the direction of the pair");
    }
}

/// A popover that opens with the pair as its first stop puts the focus on the active well, as Tab into the pair does:
/// the arrival makes no other well active (a Color panel opened over the Stroke chip leaves Stroke active).
#[trial]
fn a_popover_opening_on_the_pair_focuses_the_active_well_and_activates_none() {
    use craft_ui::buttons::Button;
    use craft_ui::popover::Popover;
    let activated = Rc::new(Cell::new(false));
    let seen = activated.clone();
    let mut open = false;
    let mut fixture = Fixture::new(move |ui| {
        let button = Button::new("Colours").show(ui).response;
        if button.clicked() {
            open = true;
        }
        let _ = Popover::new("Colours", Bind::bound(&mut open)).opened_by(&button).show(ui, |ui, _| {
            let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(0.0, 0.0, 0.0))];
            let shown = SwatchPair::<()>::new("Fill and stroke", wells, Bind::given(Well::Secondary)).show(ui);
            seen.set(seen.get() || !shown.choice.events.is_empty());
        });
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    let opener = fixture.by_label("Colours").expect("the opener");
    fixture.click(&opener).settle();
    let tree = fixture.tree();
    let focused = craft_ui::testing::access::focused_key(tree);
    assert_eq!(tree.role_of(focused), Some(Role::RADIO_BUTTON), "a well takes the focus");
    assert_eq!(tree.toggled_of(focused), Some(Mixed::Same(true)), "the focus arrives at the active well");
    assert!(!activated.get(), "the arrival activates no well");
}

/// A well that keeps the focus while the host makes the other one active (a Stroke chip clicked elsewhere) leaves the
/// host's choice; an arrow that moves the focus onto a well makes that well active.
#[trial]
fn the_host_activates_the_other_well_while_one_keeps_the_focus_and_an_arrow_activates() {
    let active = Rc::new(Cell::new(Well::Primary));
    let held = active.clone();
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(0.0, 0.0, 0.0))];
        let mut well = held.get();
        let _ = SwatchPair::<()>::new("Fill and stroke", wells, Bind::bound(&mut well)).show(ui);
        held.set(well);
    });
    fixture.room(vec2(400.0, 300.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let tree = fixture.tree();
    assert_eq!(tree.toggled_of(craft_ui::testing::access::focused_key(tree)), Some(Mixed::Same(true)), "Tab arrives at the active Fill well");
    active.set(Well::Secondary);
    fixture.settle();
    assert_eq!(active.get(), Well::Secondary, "the focused Fill well leaves the host's Stroke active");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(active.get(), Well::Secondary, "an arrow that keeps the focus on Fill changes nothing");
    fixture.key(Key::ArrowRight, Modifiers::NONE).key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(active.get(), Well::Primary, "the arrow onto Fill makes it active");
}

/// The rects of the pair, its two wells and its Default and Swap buttons with the pair laid out in a column `width`
/// wide at `pixels_per_point`.
fn pair_in(width: f32, pixels_per_point: f32) -> (Rect, [Rect; 4], Vec<Rect>) {
    let mut fixture = column_pair(width, false, &Rc::default());
    fixture.pixels_per_point(pixels_per_point).room(vec2(200.0, 200.0)).settle();
    let (pair, parts) = pair_rects(&fixture);
    (pair, parts, fixture.shape_bounds().to_vec())
}

/// A pair with both buttons in a column `width` wide, with `fill_width` as given; `clicked` gets the well a click
/// reached.
fn column_pair(width: f32, fill_width: bool, clicked: &Rc<Cell<Option<Well>>>) -> Fixture {
    let clicked = Rc::clone(clicked);
    Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(1.0, 1.0, 1.0))];
        ui.allocate_ui(vec2(width, 200.0), |ui| {
            let shown = SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary))
                .swap_button("Swap")
                .default_button("Default")
                .popover(false)
                .fill_width(fill_width)
                .show(ui);
            if shown.clicked.is_some() {
                clicked.set(shown.clicked);
            }
        });
    })
}

/// The rects of a [`column_pair`]'s pair and of its Fill and Stroke wells and Default and Swap buttons.
fn pair_rects(fixture: &Fixture) -> (Rect, [Rect; 4]) {
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is drawn")).rect;
    (rect("Fill and Stroke"), [rect("Fill"), rect("Stroke"), rect("Default"), rect("Swap")])
}

/// A pair that fills its width takes the whole of a room wider than its wells (a two-column tool rail): larger wells in
/// the same proportion reach both sides and take the pointer where they are drawn, and the buttons keep their size at
/// the two ends. Without `fill_width` the pair keeps its full size in the same room.
#[trial]
fn a_pair_that_fills_its_width_grows_its_wells_with_a_wider_room() {
    let full = pair_in(200.0, 1.0).0.width();
    let room = full * 1.5;
    for pixels_per_point in [1.0, 2.0] {
        let (kept, [kept_fill, kept_stroke, kept_button, _], _) = pair_in(room, pixels_per_point);
        assert!((kept.width() - full).abs() < 0.01, "without fill_width the pair {kept:?} keeps its full width {full}");

        let clicked = Rc::default();
        let mut fixture = column_pair(room, true, &clicked);
        fixture.pixels_per_point(pixels_per_point).room(vec2(200.0, 200.0)).settle();
        let (pair, [fill, stroke, default, swap]) = pair_rects(&fixture);
        assert!((pair.width() - room).abs() < 0.01, "at {pixels_per_point}x the pair {pair:?} takes the room {room}");
        let margin = kept_fill.left() - kept.left();
        assert!((fill.left() - pair.left() - margin).abs() < 0.01, "the Fill well {fill:?} reaches the start of {pair:?}");
        assert!((pair.right() - stroke.right() - margin).abs() < 0.01, "the Stroke well {stroke:?} reaches the end of {pair:?}");
        assert!((pair.bottom() - stroke.bottom() - margin).abs() < 0.01, "the pair {pair:?} is as tall as its wells need: {stroke:?}");
        for well in [fill, stroke] {
            assert!(well.width() > kept_fill.width() && (well.width() - well.height()).abs() < 0.01, "a larger square: {well:?}");
        }
        let offset = |fill: Rect, stroke: Rect| (stroke.min - fill.min) / fill.width();
        let (grown, kept) = (offset(fill, stroke), offset(kept_fill, kept_stroke));
        assert!((grown - kept).length() < 0.01, "the offset keeps its proportion to the wells: {grown:?} against {kept:?}");
        for button in [default, swap] {
            assert!((button.size() - kept_button.size()).length() < 0.01, "the button {button:?} keeps its size {kept_button:?}");
            assert!(button.bottom() <= fill.top(), "the button {button:?} is over the wells {fill:?}");
        }
        assert!((default.left() - pair.left()).abs() < 0.01 && (pair.right() - swap.right()).abs() < 0.01, "the buttons are at the two ends");

        // A point of the Stroke well past the width the pair has without `fill_width`.
        let beyond = stroke.max - Vec2::splat(1.5);
        assert!(beyond.x > pair.left() + full, "{beyond:?} is outside the full-size pair");
        fixture.click_at(beyond);
        fixture.settle();
        assert_eq!(clicked.get(), Some(Well::Secondary), "a click on the grown part of the Stroke well reaches it");
    }
}

/// A pair that fills its width still fits a room narrower than its wells, drawn as it is without `fill_width`.
#[trial]
fn a_pair_that_fills_its_width_shrinks_in_a_narrow_room() {
    let narrow = pair_in(200.0, 1.0).0.width() * 0.6;
    let mut fixture = column_pair(narrow, true, &Rc::default());
    fixture.room(vec2(200.0, 200.0)).settle();
    let (pair, parts, _) = pair_in(narrow, 1.0);
    assert_eq!(pair_rects(&fixture), (pair, parts), "the same pair with and without fill_width");
}

/// In a column sized from its content, a pair that fills its width under a wider row of chips takes the width the column
/// settles on, and the column is as tall as the grown pair and the chip under it need.
#[trial]
fn a_pair_that_fills_its_width_is_measured_at_the_width_a_content_column_settles_on() {
    use craft_color_ui::ui::{Paint, PaintChip};
    use craft_ui::layout_components::{Row, Stack};
    let full = pair_in(200.0, 1.0).0.width();
    let column = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&column);
    let mut fixture = Fixture::new(move |ui| {
        let shown = Stack::new().show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                for label in ["One", "Two", "Three", "Four"] {
                    PaintChip::new(label, Bind::given(Paint::None), Srgba::BLACK).show(ui);
                }
            });
            let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
            SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).fill_width(true).show(ui);
            PaintChip::new("Under", Bind::given(Paint::None), Srgba::BLACK).show(ui);
        });
        seen.set(shown.output.rect);
    });
    fixture.room(vec2(800.0, 800.0)).settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is drawn")).rect;
    let (pair, stroke, under, column) = (rect("Fill and Stroke"), rect("Stroke"), rect("Under"), column.get());
    assert!(pair.width() > full && (pair.right() - rect("Four").right()).abs() < 1.0, "the pair {pair:?} is as wide as the row over it");
    assert!(pair.expand(0.01).contains_rect(stroke), "the wells are inside the pair: {stroke:?} in {pair:?}");
    assert!(under.top() >= pair.bottom() && under.bottom() <= column.bottom(), "the chip {under:?} is under {pair:?}, inside {column:?}");
}

/// Two pairs that fill their width and share a row (`Sizing::FillWidth`) are as tall as the wells each draws in its
/// share of the row.
#[trial]
fn pairs_that_share_a_row_are_as_tall_as_their_wells() {
    use craft_ui::contract::{Props as _, Sizing};
    use craft_ui::layout_components::Row;
    let mut fixture = Fixture::new(|ui| {
        Row::new().fill_width().show(ui, |ui, _| {
            for label in ["First", "Second"] {
                let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
                let pair = SwatchPair::<()>::new(label, wells, Bind::given(Well::Primary)).popover(false).fill_width(true);
                pair.sizing(Sizing::FillWidth).show(ui);
            }
        });
    });
    fixture.room(vec2(400.0, 400.0)).settle();
    let wells = fixture.by_role(Role::RADIO_BUTTON);
    for (label, stroke) in [("First", wells[1].rect), ("Second", wells[3].rect)] {
        let pair = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is drawn")).rect;
        assert!(stroke.width() > 0.0 && pair.right() - stroke.right() < 2.0, "{label}: the wells {stroke:?} take the pair's share {pair:?}");
        assert!((pair.width() - pair.height()).abs() < 1.0, "{label}: without buttons the pair {pair:?} is as tall as it is wide");
    }
}

/// A pair shown in a wide, short rect grows only as far as its height allows, with the buttons at the wells' ends,
/// and measures as it draws.
#[trial]
fn a_pair_that_fills_its_width_fits_the_height_of_an_explicit_rect() {
    let (full, [full_fill, ..], _) = pair_in(200.0, 1.0);
    let size = vec2(full.width() * 2.0, full.height() * 1.25);
    let measured = Rc::new(Cell::new(Vec2::ZERO));
    let seen = Rc::clone(&measured);
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
        let rect = Rect::from_min_size(ui.cursor().min, size);
        let mut pair = SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary))
            .swap_button("Swap")
            .default_button("Default")
            .popover(false)
            .fill_width(true);
        seen.set(pair.measure_in(ui, Proposal::Size(size)));
        pair.show_at(ui, rect);
    });
    fixture.room(size * 2.0).settle();
    let (pair, [fill, stroke, default, swap]) = pair_rects(&fixture);
    for well in [fill, stroke] {
        assert!(pair.contains_rect(well), "the well {well:?} stays inside {pair:?}");
        assert!(well.is_positive() && well.width() > full_fill.width(), "the well {well:?} grows from {full_fill:?}");
    }
    assert!(default.left() == pair.left() && swap.right() < pair.right(), "the buttons follow the wells' width: {default:?} {swap:?}");
    assert!((swap.right() - stroke.right() - (fill.left() - default.left())).abs() < 0.01, "the buttons stay at the wells' ends");
    let margin = fill.left() - pair.left();
    let drawn = vec2(swap.right() - pair.left(), stroke.bottom() - pair.top() + margin);
    assert!((measured.get() - drawn).length() < 0.01, "measured {:?}, drawn {drawn:?}", measured.get());
}

/// A host that measures a pair that fills its width at a width, or in a size, gets the height the pair shows with there.
#[trial]
fn a_pair_that_fills_its_width_measures_as_it_shows() {
    let full = pair_in(200.0, 1.0).0.width();
    let room = full * 1.5;
    let measured = Rc::new(Cell::new([Vec2::ZERO; 2]));
    let seen = Rc::clone(&measured);
    let mut fixture = Fixture::new(move |ui| {
        let wells = || [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
        let pair = || SwatchPair::<()>::new("Fill and Stroke", wells(), Bind::given(Well::Primary)).popover(false).fill_width(true);
        seen.set([Proposal::Width(room), Proposal::Size(vec2(room, 190.0))].map(|proposal| pair().measure_in(ui, proposal)));
        ui.allocate_ui(vec2(room, 190.0), |ui| pair().show(ui));
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let shown = fixture.by_label("Fill and Stroke").expect("the pair is drawn").rect.size();
    assert!(shown.x > full, "the pair grows: {shown:?}");
    for size in measured.get() {
        assert!((size - shown).length() < 0.01, "measured {size:?}, shown {shown:?}");
    }
}

/// A two-column tool rail whose footer scrolls with the tools measures and shows as tall as the pair in its footer is at
/// the width it grows to, so the button after the pair shows whole above the bottom padding.
#[trial]
fn a_tool_rail_is_as_tall_as_the_grown_pair_in_its_footer() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Tracked;
    use craft_ui::docking::{DockGrid, DockSizes};
    use craft_ui::rails::{LastUsed, RailFooter, RailTool, ToolRail, ToolSlot};
    let width = DockGrid::rail(2).resolved(&DockSizes::of(Fixture::new(|_| {}).ctx())).width(2);
    let measured = Rc::new(Cell::new(Vec2::ZERO));
    let seen = Rc::clone(&measured);
    let tools = [RailTool::new(0_u8, "tool.move"), RailTool::new(1_u8, "tool.select")];
    let slots = Tracked::new((0_u32..).zip(tools).map(|(id, tool)| ToolSlot::new(id, vec![tool])).collect::<Vec<_>>());
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let rail = || ToolRail::new("Tools", &slots, &0, &last).footer_scrolls();
        let footer = |ui: &mut Ui, _: RailFooter| {
            let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
            SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).fill_width(true).show(ui);
            Button::new("Foot").show(ui);
        };
        seen.set(rail().measure_rail(ui, width, footer));
        rail().show_rail(ui, footer);
    });
    fixture.room(vec2(width, 800.0)).settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is drawn")).rect;
    let (rail, pair, foot, measured) = (rect("Tools"), rect("Fill and Stroke"), rect("Foot"), measured.get());
    assert!(pair.width() > pair_in(200.0, 1.0).0.width(), "the pair grows: {pair:?}");
    assert!(pair.bottom() <= foot.top() && foot.bottom() < rail.bottom(), "the button {foot:?} under {pair:?} shows whole in {rail:?}");
    assert!((measured.y - rail.height()).abs() < 1.0, "measured {measured:?}, shown {rail:?}");
}

/// In a room far wider than any rail the wells stop growing, and a round one is still a circle.
#[trial]
fn a_round_pair_in_a_very_wide_room_stops_growing_as_a_circle() {
    let shown = |room: f32| {
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::new("Stroke", Srgba::WHITE)];
            SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).fill_width(true).show(ui);
        });
        fixture.theme_id(ThemeId::parse("craft.adwaita").expect("a theme id")).room(vec2(room, room)).settle();
        let fill = fixture.by_label("Fill").expect("the Fill well").rect;
        let radius = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if (rect.rect.center() - fill.center()).length() < 0.5 => Some(f32::from(rect.corner_radius.nw)),
                _ => None,
            })
            .fold(0.0, f32::max);
        (fill, radius)
    };
    let ((wide, _), (wider, radius)) = (shown(2000.0), shown(4000.0));
    assert!((wide.width() - wider.width()).abs() < 0.01, "the wells stop growing: {wide:?} and {wider:?}");
    assert!(radius >= wider.width() / 2.0 - 0.5, "the Fill well {wider:?} is a circle: corners of {radius}");
}

/// Right to left, a pair that fills its width mirrors in it: the Fill well and the Default button at the right end.
#[trial]
fn a_pair_that_fills_its_width_mirrors_right_to_left() {
    let room = pair_in(200.0, 1.0).0.width() * 1.5;
    let mut fixture = column_pair(room, true, &Rc::default());
    fixture.direction(Direction::Rtl).room(vec2(200.0, 200.0)).settle();
    let (pair, [fill, stroke, default, swap]) = pair_rects(&fixture);
    assert!((pair.width() - room).abs() < 0.01, "the pair {pair:?} takes the room {room}");
    let margins = [pair.right() - fill.right(), stroke.left() - pair.left()];
    assert!((margins[0] - margins[1]).abs() < 0.01, "the wells reach both sides: {fill:?} {stroke:?} in {pair:?}");
    assert!(fill.right() > stroke.right() && default.left() > swap.right(), "Fill and Default are at the right: {fill:?} {default:?}");
}

/// A round well that grows with its room stays round: its fill's corners are half its drawn side.
#[trial]
fn a_round_well_that_grows_stays_round() {
    use craft_ui::style::UiTokens;
    let mut fixture = column_pair(pair_in(200.0, 1.0).0.width() * 1.5, true, &Rc::default());
    fixture.theme_id(ThemeId::parse("craft.adwaita").expect("a theme id")).room(vec2(200.0, 200.0)).settle();
    let (_, [fill, ..]) = pair_rects(&fixture);
    let on_the_well = |rect: Rect| rect.center().distance(fill.center()) < 0.5 && (rect.width() - fill.width()).abs() < 0.5;
    let faces: Vec<egui::epaint::RectShape> = flat(fixture.frame_shapes())
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if on_the_well(rect.rect) => Some(rect),
            _ => None,
        })
        .collect();
    assert!(!faces.is_empty(), "the Fill well is drawn");
    for face in &faces {
        assert_eq!(face.corner_radius, UiTokens::corner(fill.width() / 2.0), "{:?} is round", face.rect);
    }
}

/// A pair in a column narrower than its wells (a one-column tool rail) draws smaller wells, still offset, and keeps
/// them and its buttons inside the column; in a wide column it keeps its full size.
#[trial]
fn a_pair_in_a_narrow_column_fits_its_wells_and_buttons_inside_it() {
    for pixels_per_point in [1.0, 2.0] {
        let (wide, [wide_fill, ..], _) = pair_in(200.0, pixels_per_point);
        let narrow_width = wide.width() * 0.6;
        let (pair, parts, shapes) = pair_in(narrow_width, pixels_per_point);
        assert!(pair.width() <= narrow_width + 0.01, "at {pixels_per_point}x the pair {pair:?} fits in {narrow_width}");
        for part in parts {
            assert!(pair.expand(0.01).contains_rect(part), "at {pixels_per_point}x the part {part:?} is inside the pair {pair:?}");
        }
        let [fill, stroke, default, swap] = parts;
        assert!(fill.width() < wide_fill.width(), "the wells shrink: {fill:?} against {wide_fill:?}");
        assert!(stroke.min.x > fill.min.x && stroke.min.y > fill.min.y, "the Stroke well stays offset from the Fill well");
        assert!(!default.intersects(swap.shrink(0.01)), "the Default and Swap buttons do not overlap");
        // The buttons' glyphs shrink with the buttons.
        for button in [default, swap] {
            for shape in shapes.iter().filter(|shape| button.contains(shape.center())) {
                assert!(button.expand(0.5).contains_rect(*shape), "at {pixels_per_point}x a glyph {shape:?} stays inside its button {button:?}");
            }
        }
    }
}

/// The padding an app gives a pair, different on each side.
const AROUND: Insets = Insets::new(14.0, 6.0, 5.0, 3.0);
static SIDES: Adjust<SwatchPairStyle> = Adjust::new("test.pair-sides", |style, _| style.metrics.padding = AROUND);

/// A pair with a padding stands inside its column, and its wells and buttons inside the padding, whether it fills the
/// column's width or not. In a column wider by the padding they stand as they do without it.
#[trial]
fn a_padded_pair_fits_its_wells_and_buttons_inside_its_column() {
    fn shown(width: f32, fill_width: bool, direction: Direction, scope: fn(&mut Overrides)) -> (Rect, [Rect; 4]) {
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(1.0, 1.0, 1.0))];
            with_env(ui, scope, |ui| {
                ui.allocate_ui(vec2(width, 200.0), |ui| {
                    let pair = SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary));
                    pair.swap_button("Swap").default_button("Default").popover(false).fill_width(fill_width).show(ui);
                });
            });
        });
        fixture.room(vec2(200.0, 200.0)).direction(direction).settle();
        pair_rects(&fixture)
    }
    let padded = |scope: &mut Overrides| _ = scope.adjust(&SIDES);
    for (direction, fill_width) in [(Direction::Ltr, false), (Direction::Ltr, true), (Direction::Rtl, false), (Direction::Rtl, true)] {
        let inside = |pair: Rect| Flow::new(pair, direction == Direction::Rtl).inset(AROUND);
        for width in [48.0, 90.0] {
            let (pair, parts) = shown(width, fill_width, direction, padded);
            assert!(pair.width() <= width + 0.01, "{direction:?}, fill {fill_width}: the pair {pair:?} fits in {width}");
            for part in parts {
                let place = inside(pair);
                assert!(place.expand(0.01).contains_rect(part), "{direction:?}, fill {fill_width} at {width}: {part:?} is inside {place:?}");
            }
            let (pair, parts) = shown(width + 20.0, fill_width, direction, padded);
            let (plain, unpadded) = shown(width, fill_width, direction, |_| ());
            for (part, alone) in parts.into_iter().zip(unpadded) {
                let (at, want) = (part.translate(-inside(pair).min.to_vec2()), alone.translate(-plain.min.to_vec2()));
                let off = (at.min - want.min).abs().max((at.max - want.max).abs()).max_elem();
                assert!(off < 1.0, "{direction:?}, fill {fill_width} at {width}: {at:?} in the padding, {want:?} without it");
            }
        }
    }
}

/// A pair in a column narrower than its wells' edges draws nothing outside the column.
#[trial]
fn a_pair_narrower_than_its_wells_edges_draws_nothing_outside_it() {
    for pixels_per_point in [1.0, 2.0] {
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(1.0, 1.0, 1.0))];
            ui.allocate_ui(vec2(0.5, 200.0), |ui| {
                SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
            });
        });
        fixture.pixels_per_point(pixels_per_point).room(vec2(200.0, 200.0)).settle();
        let pair = fixture.by_label("Fill and Stroke").unwrap_or_else(|| panic!("the pair is drawn")).rect;
        for (shape, overshoot) in fixture.shape_bounds().iter().zip(fixture.shape_overshoot()) {
            let drawn = shape.expand(*overshoot);
            assert!(pair.expand(0.01).contains_rect(drawn), "at {pixels_per_point}x the shape {drawn:?} is inside the pair {pair:?}");
        }
    }
}

/// Each well is named by its own label, not the pair's: a screen reader, and a test, tells the two apart.
#[trial]
fn each_well_is_named_by_its_own_label() {
    let mut fixture = Fixture::new(|ui| {
        let wells = [PairWell::new("Fill", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Stroke", Srgba::rgb(1.0, 1.0, 1.0))];
        SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let wells = fixture.by_role(Role::RADIO_BUTTON);
    let names: Vec<Option<&str>> = wells.iter().map(|well| fixture.tree().name_of(well.node)).collect();
    assert_eq!(names, vec![Some("Fill"), Some("Stroke")], "the two wells are radio buttons named by their own labels, the primary first");
    let fill = fixture.by_label("Fill").expect("a node is named Fill");
    let stroke = fixture.by_label("Stroke").expect("a node is named Stroke");
    assert_eq!(fill.node, wells[0].node, "Fill names the primary well's radio button");
    assert_eq!(stroke.node, wells[1].node, "Stroke names the secondary well's radio button");
}

/// A ring well outlines its band whatever it shows: with No Color or a gradient in the Stroke ring, as with a color,
/// an outline runs round the well and another round its open middle, so the well stands out from the panel.
#[trial]
fn a_ring_well_of_no_color_or_a_gradient_is_outlined() {
    use craft_color_ui::ui::{GradientPreview, Paint};
    let gradient = GradientPreview::new(vec![(0.0, Srgba::rgb(0.2, 0.4, 0.8)), (1.0, Srgba::WHITE)]);
    for paint in [Paint::Solid(Srgba::rgb(0.2, 0.4, 0.8)), Paint::None, Paint::Gradient(gradient)] {
        let shown = paint.clone();
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::paint("Stroke", Mixed::Same(shown.clone())).ring(true)];
            SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
        });
        fixture.theme_id(ThemeId::parse("craft.pro").expect("a theme id")).room(vec2(200.0, 200.0)).settle();
        let stroke = fixture.by_label("Stroke").expect("the Stroke well").rect;
        let outlines: Vec<Rect> = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some(rect.rect),
                _ => None,
            })
            .filter(|rect| rect.center().distance(stroke.center()) < 0.5)
            .collect();
        let round_well = outlines.iter().any(|rect| rect.expand(0.01).contains_rect(stroke) && stroke.expand(4.0).contains_rect(*rect));
        let round_hole = outlines.iter().any(|rect| rect.width() > 0.0 && rect.width() < stroke.width() * 0.75);
        assert!(round_well, "{paint:?}: an outline runs round the Stroke well {stroke:?}: {outlines:?}");
        assert!(round_hole, "{paint:?}: an outline runs round the Stroke well's open middle: {outlines:?}");
    }
}

/// A round ring well's hole fill meets the innermost outline's inside edge with rounded, concentric corners, at
/// whole and fractional UI scales.
#[trial]
fn a_round_ring_well_fills_its_hole_with_concentric_corners() {
    for pixels_per_point in [1.0, 1.1, 1.3, 1.7] {
        round_ring_well_fills_its_hole_with_concentric_corners(pixels_per_point);
    }
}

fn round_ring_well_fills_its_hole_with_concentric_corners(pixels_per_point: f32) {
    use craft_color_ui::ui::Paint;
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::paint("Stroke", Mixed::Same(Paint::None)).ring(true)];
        SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
    });
    fixture.theme_id(ThemeId::parse("craft.adwaita").expect("a theme id")).pixels_per_point(pixels_per_point).room(vec2(200.0, 200.0)).settle();
    let stroke = fixture.by_label("Stroke").expect("the Stroke well").rect;
    let shapes = flat(fixture.frame_shapes());
    // The hole's fill is the only fill around the well's center that is narrower than the well.
    let fill = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 => Some(rect),
            _ => None,
        })
        .find(|rect| rect.rect.center().distance(stroke.center()) < 1.0 && rect.rect.width() < stroke.width() * 0.75)
        .expect("the Stroke well's open middle is filled");
    let outline = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some(rect),
            _ => None,
        })
        .filter(|rect| rect.rect.center().distance(fill.rect.center()) < 0.5)
        .min_by(|a, b| a.rect.width().total_cmp(&b.rect.width()))
        .expect("the Stroke well's hole has an outline");
    assert!(outline.rect.contains_rect(fill.rect), "the innermost outline {:?} encloses the fill {:?}", outline.rect, fill.rect);
    let inside = outline.rect.shrink(outline.stroke.width);
    assert!(
        (inside.min - fill.rect.min).abs().max_elem() < 0.01 && (inside.max - fill.rect.max).abs().max_elem() < 0.01,
        "the outline's inside edge {inside:?} meets the fill {:?}",
        fill.rect
    );
    let corners = |radius: egui::CornerRadius| [radius.nw, radius.ne, radius.sw, radius.se];
    for (fill_corner, outline_corner) in corners(fill.corner_radius).into_iter().zip(corners(outline.corner_radius)) {
        assert!(fill_corner > 0, "each fill corner is rounded: {:?}", fill.corner_radius);
        assert!(
            (f32::from(fill_corner) + outline.stroke.width - f32::from(outline_corner)).abs() <= 1.0,
            "the fill's corners {:?} are concentric with the outline's {:?} at stroke width {}",
            fill.corner_radius,
            outline.corner_radius,
            outline.stroke.width
        );
    }
}

/// The No Color diagonal of a ring well runs across its hole and is drawn after the hole's fill and the outlines, so
/// the whole line shows: in a pair's Stroke well, and in a ring chip.
#[trial]
fn a_no_color_ring_wells_diagonal_is_drawn_over_its_hole_and_outlines() {
    use craft_color_ui::ui::{Paint, PaintChip};
    let mut fixture = Fixture::new(move |ui| {
        let wells = [PairWell::new("Fill", Srgba::BLACK), PairWell::paint("Stroke", Mixed::Same(Paint::None)).ring(true)];
        SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
        PaintChip::new("Outline", Bind::given(Paint::None), Srgba::BLACK).ring(true).show(ui);
    });
    for theme in ["craft.pro", "craft.adwaita"] {
        fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).room(vec2(200.0, 200.0)).settle();
        for label in ["Stroke", "Outline"] {
            let well = fixture.by_label(label).unwrap_or_else(|| panic!("{theme}: the {label} well")).rect;
            let shapes = flat(fixture.frame_shapes());
            let in_well = |rect: Rect| rect.center().distance(well.center()) < 0.5 && well.expand(4.0).contains_rect(rect);
            let diagonal = shapes
                .iter()
                .position(|shape| match shape {
                    egui::Shape::Path(path) if path.points.len() == 2 => {
                        let line = Rect::from_points(&path.points);
                        in_well(line) && line.width() > well.width() * 0.5 && line.height() > well.height() * 0.5
                    }
                    _ => false,
                })
                .unwrap_or_else(|| panic!("{theme}: the {label} well has a diagonal across its middle"));
            let last_rect = shapes
                .iter()
                .rposition(|shape| matches!(shape, egui::Shape::Rect(rect) if in_well(rect.rect)))
                .unwrap_or_else(|| panic!("{theme}: the {label} well has a fill and outlines"));
            assert!(
                diagonal > last_rect,
                "{theme}: the {label} well's diagonal (shape {diagonal}) is drawn after its hole and outlines (last is {last_rect})"
            );
        }
    }
}

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<egui::Shape>) -> Vec<egui::Shape> {
    shapes.into_iter().flat_map(|shape| if let egui::Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// A pair whose wells are both mixed and show `mark`, the Stroke well a ring where `ring`, with `active` in front.
fn mixed_pair(mark: MixedMark, active: Well, ring: bool, framed: bool, width: f32) -> Fixture {
    Fixture::new(move |ui| {
        let well = |label: &'static str| PairWell::new(label, Mixed::<Srgba>::Mixed).mixed_mark(mark);
        ui.allocate_ui(vec2(width, 200.0), |ui| {
            SwatchPair::<()>::new("Fill and Stroke", [well("Fill"), well("Stroke").ring(ring)], Bind::given(active))
                .popover(false)
                .frame_active(framed)
                .show(ui);
        });
    })
}

/// The bounds of the back and the front well's mark, and how far the back one lies from what is drawn round the front
/// well: its fill, its outline, its frame and the gap. The back mark is inside the back well.
fn mixed_marks(fixture: &mut Fixture, front: Well, round: bool) -> ([Rect; 2], f32) {
    fixture.room(vec2(200.0, 200.0)).settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} well")).rect;
    let (fill, stroke) = (rect("Fill"), rect("Stroke"));
    let (front, back) = if front == Well::Primary { (fill, stroke) } else { (stroke, fill) };
    let shapes = flat(fixture.frame_shapes());
    let marks: Vec<Rect> = super::mixed_ring::all_marks(&shapes).into_iter().map(|(bounds, _)| bounds).collect();
    let &[behind, before] = marks.as_slice() else { panic!("a mark in each well: {marks:?}") };
    assert!(back.contains_rect(behind), "the back well {back:?} holds its mark {behind:?}");
    let cover = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.rect.center().distance(front.center()) < 0.5 => Some(rect.rect),
            _ => None,
        })
        .fold(front, Rect::union);
    let clear = if round {
        behind.distance_to_pos(front.center()) - cover.width() / 2.0
    } else {
        let apart = (behind.min - cover.max).max(cover.min - behind.max);
        apart.max_elem()
    };
    ([behind, before], clear)
}

/// The front well and the gap round it cover no part of the back well's mark, whichever well is in front, for a filled
/// and a ring well, in square and round wells, in both directions and at whole and fractional display scales.
#[trial]
fn the_front_well_leaves_the_back_wells_mixed_mark_whole() {
    for (theme, round) in [("craft.artcraft", false), ("craft.adwaita", true)] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            for (mark, scale) in [(MixedMark::Dash, 1.0), (MixedMark::Question, 1.25), (MixedMark::QuestionOnWhite, 2.0)] {
                for front in [Well::Primary, Well::Secondary] {
                    for ring in [false, true] {
                        let mut fixture = mixed_pair(mark, front, ring, false, 200.0);
                        fixture.theme_id(ThemeId::parse(theme).expect("a theme id")).direction(direction).pixels_per_point(scale);
                        let (marks, clear) = mixed_marks(&mut fixture, front, round);
                        let case = format!("{theme}, {direction:?}, {mark:?}, {front:?} in front, ring {ring}");
                        assert!(clear >= -0.01, "{case}: the front well covers {clear} of the back mark {:?}", marks[0]);
                    }
                }
            }
        }
    }
}

/// The back well's mark of a filled square pair is as large as the front one's.
#[trial]
fn the_back_wells_mixed_mark_keeps_its_size() {
    for mark in [MixedMark::Dash, MixedMark::Question] {
        let ([behind, before], _) = mixed_marks(&mut mixed_pair(mark, Well::Primary, false, false, 200.0), Well::Primary, false);
        assert!((behind.size() - before.size()).abs().max_elem() < 0.01, "{mark:?}: {behind:?} is as large as {before:?}");
    }
}

/// The back mark also clears the frame of an active front well, and in a column too narrow for the pair's full size it
/// shrinks to stay whole. It stays large enough to see beside the front mark.
#[trial]
fn a_back_wells_mixed_mark_clears_a_frame_and_fits_a_narrow_pair() {
    for mark in [MixedMark::Dash, MixedMark::Question] {
        for ring in [false, true] {
            for (framed, width, scale, direction) in [
                (true, 200.0, 1.0, Direction::Ltr),
                (true, 200.0, 1.25, Direction::Ltr),
                (true, 200.0, 1.25, Direction::Rtl),
                (false, 28.0, 1.0, Direction::Ltr),
            ] {
                let mut fixture = mixed_pair(mark, Well::Primary, ring, framed, width);
                fixture.density(Size::Compact).pixels_per_point(scale).direction(direction);
                let ([behind, before], clear) = mixed_marks(&mut fixture, Well::Primary, false);
                let case = format!("{mark:?}, ring {ring}, framed {framed}, {direction:?} at scale {scale}");
                assert!(clear >= -0.01, "{case}: the front well covers {clear} of {behind:?}");
                assert!(behind.size().max_elem() >= before.size().max_elem() / 3.0, "{case}: {behind:?} can be seen beside {before:?}");
            }
        }
    }
}

/// A back well with too little in view for a mark that can be read, or nothing, has it in its middle: under a wide gap,
/// and as a ring in a very narrow column, where the gap keeps its width and the open middle does not.
#[trial]
fn a_back_well_with_little_in_view_keeps_its_mark_in_its_middle() {
    for (sizes, ring, width) in [(r#"{"all":{"space.gap.tight":30}}"#, false, 200.0), ("{}", true, 16.0)] {
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes.as_bytes()).expect("the sizes parse"));
        let mut fixture = mixed_pair(MixedMark::Dash, Well::Primary, ring, false, width);
        // Fine pixels, so a sliver of the narrow ring's open middle is in view.
        fixture.root(root).density(Size::Compact).pixels_per_point(4.0);
        let ([behind, _], clear) = mixed_marks(&mut fixture, Well::Primary, false);
        let back = fixture.by_label("Stroke").expect("the Stroke well").rect;
        assert!(clear < 0.0, "ring {ring}: the front well covers the middle of the back one");
        assert!(behind.center().distance(back.center()) < 1.0, "ring {ring}: the mark {behind:?} is in the middle of {back:?}");
    }
}

/// A mixed well shows the dash unless `mixed_mark` asks for the question mark: with both wells mixed and only one asking
/// for it, the frame has one question mark, in that well, for either well asking, and in the middle of the front well.
#[trial]
fn a_mixed_pair_well_shows_the_mark_it_is_given() {
    for question in [Well::Primary, Well::Secondary] {
        let mut fixture = Fixture::new(move |ui| {
            let well = |label: &'static str, well: Well| {
                let mark = if well == question { MixedMark::Question } else { MixedMark::Dash };
                PairWell::new(label, Mixed::<Srgba>::Mixed).mixed_mark(mark)
            };
            let wells = [well("Fill", Well::Primary), well("Stroke", Well::Secondary)];
            SwatchPair::<()>::new("Fill and Stroke", wells, Bind::given(Well::Primary)).popover(false).show(ui);
        });
        fixture.room(vec2(200.0, 200.0)).settle();
        let wells = fixture.by_role(Role::RADIO_BUTTON);
        let asked = wells[if question == Well::Primary { 0 } else { 1 }].rect;
        let marks: Vec<egui::Pos2> = flat(fixture.frame_shapes())
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == "?" => Some(Rect::from_min_size(text.pos, text.galley.size()).center()),
                _ => None,
            })
            .collect();
        assert_eq!(marks.len(), 1, "{question:?}: one question mark, for the one well that asks for it");
        assert!(asked.contains(marks[0]), "{question:?}: the question mark is in its well");
        if question == Well::Primary {
            assert!(marks[0].distance(asked.center()) < 1.0, "the front well's question mark is in its middle");
        }
    }
}

/// A press moved off its well and let go over the other well or outside the pair reports that well as `released_away`
/// and is no click; a click, and a press let go elsewhere on its own well, report no release away. A well that drags a
/// payload reports its drop only.
#[trial]
fn a_press_released_off_its_well_reports_the_pressed_well() {
    for drags in [false, true] {
        let log = Rc::new(RefCell::new(Vec::new()));
        let seen = log.clone();
        let mut fixture = Fixture::new(move |ui| {
            let wells = [PairWell::new("Fore", Srgba::rgb(0.1, 0.3, 0.8)), PairWell::new("Back", Srgba::WHITE)];
            let pair = SwatchPair::<()>::new("Colours", wells, Bind::given(Well::Primary)).popover(false);
            let (clicked, away) = if drags {
                let out = pair.drags([Some(1u8), Some(2)]).show(ui);
                (out.clicked, out.released_away)
            } else {
                let out = pair.show(ui);
                (out.clicked, out.released_away)
            };
            if clicked.is_some() || away.is_some() {
                seen.borrow_mut().push((clicked, away));
            }
        });
        fixture.room(vec2(200.0, 200.0)).settle();
        let wells = fixture.by_role(Role::RADIO_BUTTON);
        let (primary, secondary) = (wells[0].rect, wells[1].rect);
        let outside = egui::pos2(190.0, 190.0);
        let mut drag = |from: egui::Pos2, to: egui::Pos2| {
            fixture.drag_at(from, to - from);
            std::mem::take(&mut *log.borrow_mut())
        };
        let away = |well| if drags { vec![] } else { vec![(None, Some(well))] };
        assert_eq!(drag(in_primary(primary), outside), away(Well::Primary));
        assert_eq!(drag(in_secondary(secondary), outside), away(Well::Secondary));
        assert_eq!(drag(in_primary(primary), in_secondary(secondary)), away(Well::Primary), "over the other well");
        // The wells overlap: there the pointer is on the front one, whichever well's square it is in.
        assert_eq!(drag(in_secondary(secondary), primary.intersect(secondary).center()), away(Well::Secondary), "under the front well");
        assert_eq!(drag(primary.lerp_inside(vec2(0.1, 0.1)), primary.lerp_inside(vec2(0.9, 0.9))), vec![], "on its own well");
        fixture.click_at(in_primary(primary));
        fixture.settle();
        assert_eq!(*log.borrow(), vec![(Some(Well::Primary), None)], "a click");
    }
}

/// A press on the shown part of a clipped well that ends where the clip hides the well is let go away from it.
#[trial]
fn a_press_released_on_the_clipped_part_of_its_well_is_released_away() {
    let (clip, away) = (Rc::new(Cell::new(Rect::EVERYTHING)), Rc::new(Cell::new(None)));
    let (shown, seen) = (clip.clone(), away.clone());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_clip_rect(shown.get().intersect(ui.clip_rect()));
        let wells = [PairWell::new("Fore", Srgba::BLACK), PairWell::new("Back", Srgba::WHITE)];
        let out = SwatchPair::<()>::new("Colours", wells, Bind::given(Well::Primary)).popover(false).show(ui);
        seen.set(seen.get().or(out.released_away));
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let well = fixture.by_role(Role::RADIO_BUTTON)[0].rect;
    let (from, to) = (well.lerp_inside(vec2(0.2, 0.1)), well.lerp_inside(vec2(0.2, 0.9)));
    fixture.drag_at(from, to - from);
    assert_eq!(away.get(), None, "the whole well shows");
    clip.set(Rect::everything_above(well.center().y));
    fixture.settle();
    fixture.drag_at(from, to - from);
    assert_eq!(away.get(), Some(Well::Primary), "the clip hides the well's lower half");
}

/// A payload drag whose well turns mixed on the way, and so offers its payload no more, still ends as a drag: no release
/// away.
#[trial]
fn a_payload_drag_that_turns_its_well_mixed_reports_no_release_away() {
    let (mixed, started, away) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (is_mixed, seen_start, seen_away) = (mixed.clone(), started.clone(), away.clone());
    let mut fixture = Fixture::new(move |ui| {
        let fore = if is_mixed.get() { Mixed::Mixed } else { Mixed::Same(Srgba::BLACK) };
        let wells = [PairWell::new("Fore", fore), PairWell::new("Back", Srgba::WHITE)];
        let pair = SwatchPair::<()>::new("Colours", wells, Bind::given(Well::Primary)).popover(false);
        let out = pair.drags([Some(1u8), None]).accepts(|_, _| true).show(ui);
        seen_start.set(seen_start.get() || out.over.is_some());
        seen_away.set(seen_away.get().or(out.released_away));
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let wells = fixture.by_role(Role::RADIO_BUTTON);
    let (from, over) = (in_primary(wells[0].rect), in_secondary(wells[1].rect));
    fixture.drag_hold_at(from, over - from);
    assert!(started.get(), "the payload is dragged over the other well");
    mixed.set(true);
    fixture.frame(vec![moved(egui::pos2(190.0, 190.0))]);
    fixture.release_at(egui::pos2(190.0, 190.0));
    assert_eq!(away.get(), None);
}

/// A press whose well turns mixed before it moves past slop drags no payload, so its release away is reported.
#[trial]
fn a_well_that_turns_mixed_before_its_drag_reports_its_release_away() {
    let (mixed, away) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(None)));
    let (is_mixed, seen) = (mixed.clone(), away.clone());
    let mut fixture = Fixture::new(move |ui| {
        let fore = if is_mixed.get() { Mixed::Mixed } else { Mixed::Same(Srgba::BLACK) };
        let wells = [PairWell::new("Fore", fore), PairWell::new("Back", Srgba::WHITE)];
        let out = SwatchPair::<()>::new("Colours", wells, Bind::given(Well::Primary)).popover(false).drags([Some(1u8), None]).show(ui);
        seen.set(seen.get().or(out.released_away));
    });
    fixture.room(vec2(200.0, 200.0)).settle();
    let from = in_primary(fixture.by_role(Role::RADIO_BUTTON)[0].rect);
    let outside = egui::pos2(190.0, 190.0);
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    mixed.set(true);
    fixture.frame(vec![moved(outside)]);
    fixture.release_at(outside);
    assert_eq!(away.get(), Some(Well::Primary));
}
