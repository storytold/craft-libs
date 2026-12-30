//! Buttons: the stacked arrangement's height, the hover report of a click the pointer stays on, the press a button
//! reports as held (with its gesture, and the motion and wheel of a button that holds the pointer), the modifiers of an
//! activation, the compact group level, under which an inline button drops its label and keeps it as its name and
//! tooltip, the room a button keeps for its widest text, the chord a command button shows (also for a command whose keys
//! the app runs itself), and a picture in the leading icon's place.

use craft_behavior::{GesturePhase, IconId, PartKey};
use craft_host::target::Os;
use craft_keymap::Mods;
use craft_theme::ControlSize;
use craft_theme::Size;
use craft_theme::Variant;
use craft_ui::buttons::{
    Arrangement, Button, ButtonChord, CommandSearch, ControlPlace, GroupLevel, IconButton, PushButtonLook, SplitButton, SplitMenu,
    SplitMenuEnablement, SwitchMeaning, SwitchTones, TextToggleLook, ToggleButton,
};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, CommandSet, Entry, Hover, PopupKind, Props as _, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::display::Picture;
use craft_ui::list::ThumbAspect;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::pickers::ComboBox;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, CommandRef, CommandState, Commands as _, Dispatch, Scope};
use craft_ui::runtime::env::{Env, InBar, in_room, with_env};
use craft_ui::runtime::frame::take_output;
use craft_ui::style::StyleCx;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::pictures::sample_picture;
use craft_ui::testing::pointer::{moved, press, release, wheel, window_blurred};
use craft_ui::testing::{Fixture, Frames, trial};
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) mod detail_wrapping {
    use super::{Button, Cell, Fixture, Frames, IconId, Key, Modifiers, Rc, Rect, vec2};
    use craft_behavior::Proposal;
    use craft_ui::contract::{LeastWidth, Props as _, Role, Show as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::{Target, focus::AccessActionKind, trial};

    const DETAIL: &str = "Learn the essential tools. Choose a skill to see the tutorials for that skill.";

    fn wrapped_detail(fixture: &mut Fixture, title: &str) -> Target {
        let shapes = fixture.frame_shapes();
        let detail = shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == DETAIL => Some(text),
                _ => None,
            })
            .expect("the whole detail paints");
        let button = fixture.by_label(title).expect("the button is named");
        assert!(detail.galley.rows.len() > 1, "the detail wraps across lines");
        assert!(button.rect.expand(0.5).contains_rect(detail.visual_bounding_rect()), "the detail fits inside the button");
        button
    }

    #[trial]
    fn a_button_detail_stays_on_one_line_without_the_opt_in() {
        let mut fixture = Fixture::new(|ui| {
            Button::new("Quick guide").detail(DETAIL).sizing(Sizing::FillWidth).show(ui);
        });
        fixture.room(vec2(172.0, 220.0)).settle();
        let rows = fixture.frame_shapes().iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == DETAIL => Some(text.galley.rows.len()),
            _ => None,
        });
        assert_eq!(rows, Some(1), "ordinary button detail remains a single line");
    }

    #[trial]
    fn a_wrapped_button_detail_fits_its_face_and_keeps_one_activation_target() {
        const TITLE: &str = "Quick guide";
        let activations = Rc::new(Cell::new(0));
        let seen = Rc::clone(&activations);
        let mut fixture = Fixture::new(move |ui| {
            let button = Button::new(TITLE).icon(IconId::new("copy")).detail(DETAIL).wrap_detail(true).sizing(Sizing::FillWidth);
            if button.show(ui).clicked() {
                seen.set(seen.get() + 1);
            }
        });
        fixture.room(vec2(172.0, 220.0)).settle();
        let button = wrapped_detail(&mut fixture, TITLE);
        assert_eq!(fixture.tree().description_of(button.node), Some(DETAIL));
        assert_eq!(fixture.by_role(Role::BUTTON).len(), 1);

        fixture.click(&button).settle();
        assert_eq!(activations.get(), 1);
        fixture.access(AccessActionKind::Focus, &button);
        assert_eq!(fixture.tree().focused_key(), button.node);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(activations.get(), 2, "clicking and pressing Enter each activate the button once");
    }

    #[trial]
    fn a_wrapped_button_detail_measures_at_an_explicit_width() {
        let width = 134.0;
        for proposal in [Proposal::Width(width), Proposal::Size(vec2(width, 100.0))] {
            let mut fixture = Fixture::new(move |ui| {
                let mut button = Button::new("Quick guide").detail(DETAIL).wrap_detail(true);
                let height = button.measure_in(ui, proposal).y;
                let room = Rect::from_min_size(ui.cursor().min, vec2(width, height));
                button.show_at(ui, room);
            });
            fixture.room(vec2(440.0, 220.0)).settle();
            wrapped_detail(&mut fixture, "Quick guide");
        }
    }

    #[trial]
    fn a_wrapped_button_detail_keeps_explicit_unbounded_queries_unwrapped() {
        let sizes = |width| {
            let mut frames = Frames::new();
            let mut out = [egui::Vec2::ZERO; 4];
            frames.idle(1, |ui| {
                let room = Rect::from_min_size(ui.cursor().min, vec2(width, 380.0));
                Stack::new().fill().show_at(ui, room, |ui, _| {
                    let mut button = Button::new("Quick guide").detail(DETAIL).wrap_detail(true);
                    out = [Proposal::Ideal, Proposal::Width(f32::INFINITY), Proposal::Size(vec2(f32::INFINITY, 300.0)), Proposal::Width(width)]
                        .map(|proposal| button.measure_in(ui, proposal));
                });
            });
            out
        };
        let narrow = sizes(134.0);
        let wide = sizes(580.0);
        assert_eq!(narrow[..3], wide[..3], "the unbounded queries are independent of their parent");
        assert!(narrow[3].y > narrow[0].y, "the explicit finite width wraps the caption");
    }

    #[trial]
    fn a_wrapped_button_detail_measures_its_minimum_height_at_its_style_width_floor() {
        let mut frames = Frames::new();
        frames.idle(1, |ui| {
            let mut button = Button::new("Quick guide").detail(DETAIL).wrap_detail(true).least_width(LeastWidth::SideMenu);
            let minimum = button.measure_in(ui, Proposal::Min);
            let at_width = button.measure_in(ui, Proposal::Width(minimum.x));
            assert!((minimum.y - at_width.y).abs() < 0.5, "the minimum height follows the returned width: {minimum:?}, {at_width:?}");
        });
    }

    #[trial]
    fn a_wrapped_button_detail_measures_its_minimum_height_at_its_reserved_title_width() {
        let mut frames = Frames::new();
        frames.idle(1, |ui| {
            let mut button = Button::new("I").detail(DETAIL).wrap_detail(true).room_for("WWWWWWWWW");
            let minimum = button.measure_in(ui, Proposal::Min);
            let at_width = button.measure_in(ui, Proposal::Width(minimum.x));
            assert!((minimum.y - at_width.y).abs() < 0.5, "the caption uses the reserved width: {minimum:?}, {at_width:?}");
        });
    }
}

/// The button kinds that take an arrangement.
#[derive(Clone, Copy, Debug)]
enum Kind {
    Button,
    Toggle,
    Split,
}

/// A pointer's second click carries its press count, while a key counts once and a pass without input counts none.
#[trial]
fn a_double_click_on_a_toggle_button_reports_two_clicks_and_a_key_one() {
    let mut frames = Frames::new();
    let mut on = false;
    let rect = Rect::from_min_size(pos2(100.0, 100.0), vec2(120.0, 30.0));
    let mut frame = |events: Vec<Event>| {
        let seen = RefCell::new(Vec::new());
        frames.frame(events, |ui| {
            let out = ToggleButton::new("Bold", Bind::bound(&mut on)).show_at(ui, rect);
            seen.borrow_mut().push(out.clicks);
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the trial checks activation in a second pass");
            }
        });
        seen.into_inner()
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    let at = rect.center();
    frame(vec![moved(at)]);
    frame(vec![press(at)]);
    let first = frame(vec![release(at)]);
    frame(vec![press(at)]);
    let second = frame(vec![release(at)]);
    assert_eq!(first[0], 1, "the first release is one click: {first:?}");
    assert_eq!(second[0], 2, "the next release carries the double click: {second:?}");
    assert_eq!(first[1], 0, "a second pass has no activation input: {first:?}");
    assert_eq!(second[1], 0, "a second pass does not replay the double click: {second:?}");

    frame(vec![key_press(Key::Tab, Modifiers::NONE)]);
    let key = frame(vec![key_press(Key::Space, Modifiers::NONE)]);
    assert_eq!(key[0], first[0], "Space reports a single activation: {key:?}");
    assert_eq!(key[1], 0, "the key is applied only in its input pass: {key:?}");
    let idle = frame(vec![]);
    assert!(idle.iter().all(|&clicks| clicks == 0), "a pass without activation reports no click: {idle:?}");
}

/// One stacked control of `kind` with `label` at `size`, shown alone: its rect and the rects of the label lines it
/// paints, in paint order.
fn stacked(kind: Kind, label: &'static str, size: ControlSize) -> (Rect, Vec<Rect>) {
    let at = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let icon = IconId::new("copy");
        let id = match kind {
            Kind::Button => Button::new(label).icon(icon).arrangement(Arrangement::Stacked).size(size).show(ui).response.id,
            Kind::Toggle => {
                let mut on = false;
                ToggleButton::new(label, Bind::bound(&mut on)).icon(icon).arrangement(Arrangement::Stacked).size(size).show(ui).response.id
            }
            Kind::Split => {
                let entries = [Entry::new(0u8, "Keep source formatting"), Entry::new(1u8, "Keep text only")];
                SplitButton::new(label, &entries)
                    .icon(icon)
                    .arrow_label("Paste options")
                    .arrangement(Arrangement::Stacked)
                    .size(size)
                    .show(ui)
                    .response
                    .id
            }
        };
        seen.set(id);
    });
    fixture.settle();
    // The control's node bounds both of a split button's parts.
    let control = fixture.node_of(at.get()).expect("the control is in the access tree").rect;
    let lines = fixture.texts().iter().filter(|run| !run.text.trim().is_empty()).map(|run| (run.text.clone(), run.rect));
    let lines: Vec<(String, Rect)> = lines.collect();
    for (text, _) in &lines {
        assert!(label.contains(text.as_str()), "{kind:?} paints only its label's lines: {text:?} is not part of {label:?}");
    }
    (control, lines.into_iter().map(|(_, rect)| rect).collect())
}

#[trial]
fn a_stacked_label_stays_inside_the_stacked_height_in_every_density() {
    for kind in [Kind::Button, Kind::Toggle, Kind::Split] {
        for size in [ControlSize::Sm, ControlSize::Md] {
            let (one, one_lines) = stacked(kind, "Paste", size);
            let (two, two_lines) = stacked(kind, "Insert page break", size);
            assert_eq!(one_lines.len(), 1, "{kind:?} at {size:?}: a short label keeps one line");
            assert_eq!(two_lines.len(), 2, "{kind:?} at {size:?}: a long label breaks into two lines");
            for (control, lines) in [(one, &one_lines), (two, &two_lines)] {
                for line in lines.iter() {
                    assert!(control.expand(0.5).contains_rect(*line), "{kind:?} at {size:?}: the line {line:?} lies inside {control:?}");
                }
                // The icon sits above the label: at least a line's height of the control lies over the first line.
                let first = lines[0];
                assert!(
                    first.min.y - control.min.y >= first.height(),
                    "{kind:?} at {size:?}: the icon is above the label ({first:?} in {control:?})"
                );
            }
            assert!(two_lines[1].min.y >= two_lines[0].max.y - 0.5, "{kind:?} at {size:?}: the second line is under the first");
            assert!(two.height() > one.height() + 0.5, "{kind:?} at {size:?}: two lines make a taller control ({two:?} against {one:?})");
        }
    }
}

/// A stacked label breaks where it names its break (`"Page\nNumber"`), whatever its length, and each part shows
/// whole on its own line: the line break is not elided into the first line.
#[trial]
fn a_stacked_label_breaks_at_its_own_line_break() {
    for kind in [Kind::Button, Kind::Toggle, Kind::Split] {
        let (control, lines) = stacked(kind, "Page\nNumber", ControlSize::Md);
        assert_eq!(lines.len(), 2, "{kind:?}: the label breaks at its newline");
        assert!(lines[1].min.y >= lines[0].max.y - 0.5, "{kind:?}: the second part is under the first");
        for line in &lines {
            assert!(control.expand(0.5).contains_rect(*line), "{kind:?}: the line {line:?} lies inside {control:?}");
        }
    }
}

/// In a ribbon, stacked buttons share one height whether their labels take one line or two, and lay out from their
/// tops, so their icons and first lines sit on one line across the row, as the ribbon's large buttons did.
#[trial]
fn a_ribbons_stacked_buttons_share_one_height_and_one_first_line() {
    let ids = Rc::new(RefCell::new(Vec::<Id>::new()));
    let seen = Rc::clone(&ids);
    let mut fixture = Fixture::new(move |ui| {
        in_ribbon(ui, |ui| {
            let one = Button::new("Pictures").icon(IconId::new("copy")).arrangement(Arrangement::Stacked).show(ui).response.id;
            let two = Button::new("Page\nNumber").icon(IconId::new("copy")).arrangement(Arrangement::Stacked).show(ui).response.id;
            *seen.borrow_mut() = vec![one, two];
        });
    });
    fixture.settle();
    let rects: Vec<Rect> = ids.borrow().iter().filter_map(|id| fixture.node_of(*id).map(|node| node.rect)).collect();
    assert_eq!(rects.len(), 2, "both buttons show");
    assert!((rects[0].height() - rects[1].height()).abs() < 0.5, "one height for one and two lines: {rects:?}");
    let top = |text: &str| fixture.texts().iter().find(|run| run.text == text).map_or(f32::NAN, |run| run.rect.min.y);
    let (one, two) = (top("Pictures") - rects[0].min.y, top("Page") - rects[1].min.y);
    assert!((one - two).abs() < 0.5, "the first lines sit as far under each top: {one} against {two}");
}

/// A fixture showing one toggle, the hover reports of each pass of a frame, and a switch that reruns the next
/// frame's pass.
struct HoverTrial {
    fixture: Fixture,
    reports: Rc<RefCell<Vec<Hover>>>,
    rerun: Rc<Cell<bool>>,
}

impl HoverTrial {
    fn new() -> Self {
        let reports = Rc::new(RefCell::new(Vec::new()));
        let rerun = Rc::new(Cell::new(false));
        let on = Rc::new(Cell::new(false));
        let (seen, again) = (Rc::clone(&reports), Rc::clone(&rerun));
        let mut fixture = Fixture::new(move |ui| {
            let mut value = on.get();
            let shown = ToggleButton::new("Snap to grid", Bind::bound(&mut value)).icon(IconId::new("eye")).show(ui);
            on.set(value);
            seen.borrow_mut().push(shown.hover);
            if again.get() && ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("the trial reruns the pass");
            }
        });
        fixture.settle();
        HoverTrial { fixture, reports, rerun }
    }

    /// One frame with `events`; the reports of its passes, first pass first.
    fn frame(&mut self, events: Vec<Event>) -> Vec<Hover> {
        self.reports.borrow_mut().clear();
        self.fixture.frame(events);
        self.reports.borrow().clone()
    }

    /// [`HoverTrial::frame`], its pass run twice.
    fn frame_twice(&mut self, events: Vec<Event>) -> Vec<Hover> {
        self.rerun.set(true);
        let reports = self.frame(events);
        self.rerun.set(false);
        assert_eq!(self.fixture.passes(), 2, "the frame ran a second pass");
        reports
    }
}

/// An icon button whose work starts under the focus keeps its box and the focus, and takes no press until the work ends.
#[trial]
fn a_loading_icon_button_keeps_its_box_and_the_focus_and_takes_no_press() {
    let (loading, presses) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
    let (state, count) = (Rc::clone(&loading), Rc::clone(&presses));
    let mut fixture = Fixture::new(move |ui| {
        if IconButton::new(IconId::new("refresh")).label("Refresh").loading(state.get()).show(ui).clicked() {
            count.set(count.get() + 1);
        }
    });
    fixture.settle();
    let press = |fixture: &mut Fixture| {
        fixture.key(Key::Space, Modifiers::NONE).settle();
        let button = fixture.by_label("Refresh").expect("the button keeps its name");
        fixture.click(&button).settle();
        button.rect
    };
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let focused = |fixture: &Fixture| fixture.tree().name_of(craft_ui::testing::access::focused_key(fixture.tree())).map(str::to_owned);
    assert_eq!(focused(&fixture).as_deref(), Some("Refresh"));
    let idle = press(&mut fixture);
    assert_eq!(presses.replace(0), 2, "the Space bar and a click");
    loading.set(true);
    fixture.idle(2).settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Refresh"), "the keyboard keeps its place");
    assert_eq!(press(&mut fixture), idle, "the spinner stands in the glyph's box");
    assert_eq!(presses.get(), 0, "the work already runs");
    loading.set(false);
    fixture.idle(2).settle();
    let button = fixture.by_label("Refresh").expect("the button");
    fixture.click(&button).settle();
    assert_eq!(presses.get(), 1, "it answers again after");
}

/// The spinner stands where the glyph stood, before the arrow of a button that shows one beside it.
#[trial]
fn the_spinner_of_a_loading_menu_button_leaves_its_arrow_free() {
    use craft_ui::buttons::PopupMark;
    let at = Rc::new(Cell::new(Id::NULL));
    let id = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let button = IconButton::new(IconId::new("refresh")).label("Refresh").popup(PopupKind::Menu).popup_mark(PopupMark::Beside);
        id.set(button.loading(true).show(ui).response.id);
    });
    fixture.settle();
    let spinner = fixture.part_rect(at.get(), PartKey::new("spinner")).expect("the spinner's part");
    let shapes = fixture.frame_shapes();
    let drawn = shapes.iter().filter(|shape| !matches!(shape, egui::Shape::Rect(_) | egui::Shape::Noop)).map(egui::Shape::visual_bounding_rect);
    let arrow = drawn.filter(|bounds| bounds.is_positive()).max_by(|a, b| a.center().x.total_cmp(&b.center().x)).expect("the arrow");
    assert!(arrow.width() < spinner.width(), "{arrow:?} is the arrow, not the spinner {spinner:?}");
    assert!(spinner.right() <= arrow.left() + 1.0, "{spinner:?} and {arrow:?}");
}

/// Only the previous hover and click state survives a pass. A one-pass report needs no separate slot per button.
#[trial]
fn a_button_reports_hover_without_storing_the_report_between_passes() {
    use craft_ui::testing::memory::{slot_records_at, sub};

    let last = Rc::new(Cell::new(None));
    let out = last.clone();
    let mut fixture = Fixture::new(move |ui| {
        let shown = Button::new("Play").show(ui);
        out.set(Some((shown.response.id, shown.hover)));
    });
    fixture.settle();
    let (id, idle) = last.get().expect("the button ran");
    let report = sub(id, "hover");
    assert_eq!(idle, Hover::default());
    assert_eq!(slot_records_at(fixture.ctx(), report), 0, "an idle button keeps no report slot");

    let button = fixture.by_label("Play").expect("the button is in the access tree").center();
    fixture.frame(vec![moved(button)]);
    assert!(last.get().expect("the pointer entered").1.over);
    fixture.frame(Vec::new());
    let stayed = last.get().expect("the pointer stayed").1;
    assert!(stayed.over && !stayed.entered);
    assert_eq!(slot_records_at(fixture.ctx(), report), 0, "entering the button keeps no report slot");
}

#[trial]
fn a_click_holds_until_the_pointer_leaves() {
    let mut trial = HoverTrial::new();
    let toggle = trial.fixture.by_label("Snap to grid").expect("the toggle is in the access tree").center();
    let away = Pos2::new(390.0, 290.0);

    let entered = trial.frame_twice(vec![moved(toggle)]);
    assert!(entered[0].over && entered[0].entered && !entered[0].clicked, "the pointer enters the toggle: {:?}", entered[0]);
    assert!(entered[1].over && !entered[1].entered, "a second pass applies no input of its own: {:?}", entered[1]);

    let pressed = trial.frame(vec![press(toggle)]);
    assert!(pressed.iter().all(|hover| hover.over && !hover.clicked), "a press is not a click yet: {pressed:?}");

    let clicked = trial.frame_twice(vec![release(toggle)]);
    assert!(clicked.iter().all(|hover| hover.over && hover.clicked), "the click shows in both passes of its frame: {clicked:?}");

    let staying = trial.frame(Vec::new());
    assert!(staying.iter().all(|hover| hover.over && hover.clicked && !hover.entered), "the click holds while the pointer stays: {staying:?}");

    let left = trial.frame(vec![moved(away)]);
    assert!(!left[0].over && left[0].left && !left[0].clicked, "leaving drops the click: {:?}", left[0]);

    let back = trial.frame(vec![moved(toggle)]);
    assert!(back[0].over && back[0].entered && !back[0].clicked, "coming back is an entry, not the old click: {:?}", back[0]);
}

/// The command the compact split button's main part is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "buttonsTrial")]
#[non_exhaustive]
enum TraceCommand {
    #[command(label = "Trace", default = "Cmd+Alt+T", modal = "always")]
    Trace,
}

/// The labelled inline button the compact trial shows.
fn save(ui: &mut Ui) -> Response {
    Button::new("Save").icon(IconId::new("save")).show(ui).response
}

/// The labelled split button the compact trial shows: its main part runs `TraceCommand::Trace`.
fn trace(ui: &mut Ui) -> Response {
    let entries = [Entry::new(0u8, "Black and white"), Entry::new(1u8, "Colour")];
    SplitButton::command(TraceCommand::Trace, SplitMenu::Entries(&entries))
        .icon(IconId::new("image"))
        .arrow_label("Tracing presets")
        .show(ui)
        .response
}

/// Shows `show` under `level`.
fn at_level(ui: &mut Ui, level: GroupLevel, show: fn(&mut Ui) -> Response) -> Response {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(level);
        },
        show,
    )
}

/// What a control named `name` shows alone, inside a compact group or not.
struct Shown {
    width: f32,
    /// Whether its label is painted.
    painted: bool,
    /// Whether its name is in the access tree.
    named: bool,
    /// The lines the pointer's rest on its main part adds.
    tooltip: Vec<String>,
}

fn shown(name: &str, show: fn(&mut Ui) -> Response, compact: bool) -> Shown {
    let at = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::clone(&at);
    let mut fixture = Fixture::new(move |ui| {
        let response = if compact { at_level(ui, GroupLevel::Compact, show) } else { show(ui) };
        seen.set(response.id);
    });
    fixture.command_state(TraceCommand::Trace, CommandState::new());
    fixture.settle();
    let painted = fixture.texts().iter().any(|run| run.text == name);
    let named = fixture.by_label(name).is_some();
    // The control's node bounds both of a split button's parts.
    let rect = fixture.node_of(at.get()).expect("the control is in the access tree").rect;
    let before: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    // The main part is at the start, the arrow at the end.
    fixture.frame(vec![moved(Pos2::new(rect.min.x + rect.width() * 0.25, rect.center().y))]);
    fixture.advance(DELAY);
    fixture.settle();
    let added = fixture.texts().iter().map(|run| run.text.clone()).filter(|text| !before.contains(text));
    let tooltip = added.flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>()).filter(|line| !line.is_empty()).collect();
    Shown { width: rect.width(), painted, named, tooltip }
}

#[trial]
fn an_inline_button_drops_its_label_under_a_compact_group_and_names_itself_by_tooltip() {
    type Case<'a> = (&'a str, fn(&mut Ui) -> Response);
    let cases: [Case; 2] = [("Save", save), ("Trace", trace)];
    for (name, show) in cases {
        let full = shown(name, show, false);
        let compact = shown(name, show, true);
        assert!(full.painted, "{name} paints its label at full size");
        assert!(!compact.painted, "{name} paints no label in a compact group");
        assert!(compact.width < full.width - 0.5, "{name} is narrower in a compact group: {} against {}", compact.width, full.width);
        assert!(compact.named, "{name} keeps its label as its accessible name");
        assert!(
            compact.tooltip.iter().any(|line| line.starts_with(name)),
            "{name} shows its label as its tooltip in a compact group: {:?}",
            compact.tooltip
        );
    }

    // The level changes between two passes of one frame: the second pass measures at the new level.
    let compact = Rc::new(Cell::new(false));
    let switch = Rc::new(Cell::new(false));
    let widths = Rc::new(RefCell::new(Vec::new()));
    let (level, flip, seen) = (Rc::clone(&compact), Rc::clone(&switch), Rc::clone(&widths));
    let mut fixture = Fixture::new(move |ui| {
        let at = if level.get() { GroupLevel::Compact } else { GroupLevel::Full };
        seen.borrow_mut().push(at_level(ui, at, save).rect.width());
        if flip.get() && ui.ctx().current_pass_index() == 0 {
            flip.set(false);
            level.set(true);
            ui.ctx().request_discard("the trial changes the level between passes");
        }
    });
    fixture.settle();
    widths.borrow_mut().clear();
    switch.set(true);
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    let passes = widths.borrow().clone();
    let settled = shown("Save", save, true).width;
    assert!(passes[1] < passes[0] - 0.5, "the full-size measurement is not reused at the compact level: {passes:?}");
    assert!((passes[1] - settled).abs() < 0.5, "the second pass measures as a settled compact button does: {passes:?} against {settled}");
}

#[trial]
fn a_button_with_room_for_its_widest_text_keeps_one_width_whatever_its_label() {
    let widths = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&widths);
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = Vec::new();
        for label in ["1%", "500%"] {
            shown.push(Button::new(label).room_for("500%").id_salt(label).show(ui).response.rect.width());
        }
        shown.push(Button::new("1%").id_salt("no room").show(ui).response.rect.width());
        *seen.borrow_mut() = shown;
    });
    fixture.settle();
    let widths = widths.borrow().clone();
    let (least, most, alone) = (widths[0], widths[1], widths[2]);
    assert!((least - most).abs() < 0.5, "1% and 500% with room for 500% are equally wide: {least} against {most}");
    assert!(alone < least - 0.5, "1% without the room is narrower: {alone} against {least}");
}

#[trial]
fn a_click_on_a_buttons_picture_activates_the_button_which_stays_one_access_node() {
    let at = Rc::new(Cell::new(Id::NULL));
    let clicks = Rc::new(Cell::new(0));
    let (seen, counted) = (Rc::clone(&at), Rc::clone(&clicks));
    let mut fixture = Fixture::new(move |ui| {
        let image = || sample_picture(3, [96, 48]);
        let shown = Button::new("Equation")
            .picture(ThumbAspect::new(2, 1), Picture::new("Rendered equation", 3, image))
            .arrangement(Arrangement::Stacked)
            .show(ui);
        seen.set(shown.response.id);
        if shown.clicked() {
            counted.set(counted.get() + 1);
        }
    });
    fixture.settle();
    let button = fixture.node_of(at.get()).expect("the button is in the access tree");
    let picture = fixture.part_rect(at.get(), PartKey::new("picture")).expect("the button declares its picture's part");
    assert!(button.rect.contains_rect(picture), "the picture {picture:?} lies inside the button {:?}", button.rect);
    assert!(picture.width() > picture.height() + 0.5, "the picture's box is its aspect times as wide as high: {picture:?}");

    fixture.click_at(picture.center());
    assert!(clicks.get() > 0, "a click inside the picture activates the button");
    let tree = fixture.tree();
    let mut pending = vec![(button.node, 0)];
    while let Some((key, depth)) = pending.pop() {
        pending.extend(tree.children_of(key).into_iter().map(|child| (child, depth + 1)));
    }
    // The child `Ui` the button shows its picture in is a generic container, which screen readers pass over.
    assert!(tree.seen_children_of(button.node).is_empty(), "a screen reader finds no node under the button");
    assert!(fixture.by_role(Role::IMAGE).is_empty(), "the picture is not a node of its own");
}

/// The surface of the first style of `type_name` resolved when `show` runs alone, and the width of the control
/// named `name`.
fn seen(type_name: &str, name: &str, show: impl Fn(&mut Ui) + 'static) -> (Option<craft_ui::style::SurfaceLook>, f32) {
    let mut fixture = Fixture::new(move |ui| show(ui));
    fixture.settle();
    let style = fixture.styles_of(type_name).into_iter().next().expect("the control resolved its style");
    (style.looks.surface.clone(), fixture.by_label(name).expect("the control").rect.width())
}

/// A stacked push or split button is a tile: where a one-line button of the same variant is a capsule, the stacked
/// face's corners stay tighter, so its round ends never cut into the icon and label lines between them.
#[trial]
fn a_stacked_buttons_corners_stay_tighter_than_a_capsules() {
    let corner = |look: Option<craft_ui::style::SurfaceLook>| f32::from(look.expect("the button has a surface").radius.nw);
    let button = std::any::type_name::<Button<'static>>();
    let (inline, _) = seen(button, "Create Handouts", |ui| {
        let _ = Button::new("Create Handouts").icon(IconId::new("copy")).show(ui);
    });
    let (tile, _) = seen(button, "Create Handouts", |ui| {
        let _ = Button::new("Create Handouts").icon(IconId::new("copy")).arrangement(Arrangement::Stacked).show(ui);
    });
    assert!(corner(tile) < corner(inline), "a stacked button's corners are tighter than the capsule's");
    let split = std::any::type_name::<SplitButton<'static, usize>>();
    let (inline, _) = seen(split, "Paste", |ui| {
        let _ = SplitButton::new("Paste", &[Entry::new(1_usize, "Keep text only")]).show(ui);
    });
    let (tile, _) = seen(split, "Paste", |ui| {
        let _ = SplitButton::new("Paste", &[Entry::new(1_usize, "Keep text only")]).arrangement(Arrangement::Stacked).show(ui);
    });
    assert!(corner(tile) < corner(inline), "a stacked split button's corners are tighter than the capsule's");
}

/// A filled split button shows a line between its parts whatever its look draws round it; a flat one shows none.
#[trial]
fn a_filled_split_button_shows_the_line_between_its_parts() {
    let lines = |variant: Variant| {
        let mut fixture = Fixture::new(move |ui| {
            let filled = |overrides: &mut craft_ui::runtime::env::Overrides| {
                overrides.values.set(PushButtonLook::Filled);
            };
            with_env(ui, filled, |ui| {
                let _ = SplitButton::new("Paste", &[Entry::new(1_usize, "Keep text only")]).variant(variant).show(ui);
            });
        });
        fixture.settle();
        let button = fixture.by_label("Paste").expect("the button").rect;
        let shapes = fixture.frame_shapes();
        let seen = |line: &[egui::Pos2; 2], stroke: &egui::Stroke| {
            line[0].x == line[1].x && line[0].x > button.left() && stroke.width > 0.0 && stroke.color.a() > 0
        };
        shapes.iter().filter(|shape| matches!(shape, egui::Shape::LineSegment { points, stroke } if seen(points, stroke))).count()
    };
    assert!(lines(Variant::PRIMARY) > 0, "on the accent fill");
    assert_eq!(lines(Variant::GHOST), 0, "a flat button has no line");
}

/// A round icon button's surface is a circle on its square: its corner reaches half its side, where a square one keeps
/// tighter control corners.
#[trial]
fn a_round_icon_buttons_surface_is_a_circle_on_its_square() {
    use craft_ui::buttons::IconButtonShape;
    let icon = std::any::type_name::<IconButton<'static>>();
    let corner = |shape: IconButtonShape| {
        let (look, side) = seen(icon, "Close", move |ui| {
            let _ = IconButton::new(IconId::new("close")).label("Close").size(ControlSize::Md).shape(shape).show(ui);
        });
        (f32::from(look.expect("the icon button has a surface").radius.nw), side)
    };
    let (round, side) = corner(IconButtonShape::Round);
    let (square, _) = corner(IconButtonShape::Square);
    assert!(round >= side / 2.0 - 0.5, "a round button's corner reaches half its side: {round} against {side}");
    assert!(square < round, "a square button keeps tighter corners: {square} against {round}");
}

/// An icon button aligned to an edge of a wide rect paints its glyph, or its spinner while it loads, with a popup's mark
/// and a marked command's dot in the square at that edge, in both reading directions; one with no alignment keeps its
/// glyph at the middle.
#[trial]
fn an_aligned_icon_button_keeps_its_glyph_and_marker_in_the_end_square() {
    use craft_ui::buttons::PopupMark;
    use craft_ui::primitives::HAlign;
    use craft_ui::runtime::env::Direction;

    for direction in [Direction::Ltr, Direction::Rtl] {
        let painted = |align: Option<HAlign>, loading: bool, mark: Option<PopupMark>| {
            let mut fixture = Fixture::new(move |ui| {
                let at = Rect::from_min_size(ui.max_rect().min, vec2(200.0, 24.0));
                let button = IconButton::command(IconId::new("list"), CommandRef::new("trial.open")).label("Open").loading(loading);
                let button = if let Some(align) = align { button.align(align) } else { button };
                let button = if let Some(mark) = mark { button.popup(PopupKind::Menu).popup_mark(mark) } else { button };
                button.show_at(ui, at);
            });
            fixture.command_state(CommandRef::new("trial.open"), CommandState::new().marked(true));
            fixture.direction(direction).room(vec2(300.0, 100.0)).settle();
            let button = fixture.by_label("Open").expect("the button").rect;
            let shapes = fixture.frame_shapes();
            assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Circle(_))), "the marker paints");
            let bounds = shapes.iter().map(egui::Shape::visual_bounding_rect).filter(|rect| rect.is_positive()).reduce(|all, rect| all.union(rect));
            (button, bounds.expect("the glyph paints"))
        };
        let plain = [(false, None), (true, None), (false, Some(PopupMark::Menu)), (false, Some(PopupMark::ToolGroup))];
        for (align, (loading, mark)) in [HAlign::Start, HAlign::End].into_iter().flat_map(|align| plain.map(|with| (align, with))) {
            let (button, glyph) = painted(Some(align), loading, mark);
            let from = if direction.is_rtl() == (align == HAlign::End) { button.left() } else { button.right() - button.height() };
            let square = Rect::from_min_size(pos2(from, button.top()), Vec2::splat(button.height()));
            assert!(
                square.expand(0.5).contains_rect(glyph),
                "{direction:?} {align:?}, loading {loading}, {mark:?}: the glyph and marks {glyph:?} sit in the square {square:?}"
            );
        }
        for align in [None, Some(HAlign::Center)] {
            let (button, glyph) = painted(align, false, None);
            let off = (glyph.center().x - button.center().x).abs();
            assert!(off < button.height() / 2.0, "{direction:?} {align:?}: {glyph:?} is at the middle of {button:?}");
        }
    }
}

/// The tooltip of an icon button aligned to an edge of a wide rect hangs from the square its glyph stands in, for a
/// pointer resting at the other edge as for the keyboard, in both reading directions; one with no alignment keeps its
/// tooltip at the button's start.
#[trial]
fn an_aligned_icon_buttons_tooltip_hangs_from_its_glyphs_square() {
    use craft_ui::primitives::HAlign;
    use craft_ui::runtime::env::Direction;

    let button = Rect::from_min_size(pos2(200.0, 50.0), vec2(200.0, 24.0));
    for direction in [Direction::Ltr, Direction::Rtl] {
        let tip = |align: Option<HAlign>, keyboard: bool| {
            let mut fixture = Fixture::new(move |ui| {
                let shown = IconButton::new(IconId::new("list")).label("Open");
                let shown = if let Some(align) = align { shown.align(align) } else { shown };
                let _ = shown.show_at(ui, button);
            });
            fixture.window(vec2(600.0, 300.0)).direction(direction).settle();
            if keyboard {
                fixture.key(Key::Tab, Modifiers::NONE);
            } else {
                // The edge across from the glyph.
                let left = direction.is_rtl() == (align == Some(HAlign::Start));
                let x = if left { button.left() + 2.0 } else { button.right() - 2.0 };
                fixture.frame(vec![moved(pos2(x, button.center().y))]);
            }
            fixture.advance(DELAY).settle();
            fixture.by_role(Role::TOOLTIP).first().expect("the tooltip shows").rect
        };
        let start = |rect: Rect| if direction.is_rtl() { rect.right() } else { rect.left() };
        let inward = if direction.is_rtl() { -1.0 } else { 1.0 };
        let last = start(button) + inward * (button.width() - button.height());
        for (align, from) in [(None, start(button)), (Some(HAlign::Start), start(button)), (Some(HAlign::End), last)] {
            for keyboard in [false, true] {
                let tip = tip(align, keyboard);
                assert!((start(tip) - from).abs() < 1.0, "{direction:?} {align:?}, keyboard {keyboard}: {tip:?} starts at {from}");
                assert!(tip.top() >= button.bottom() - 0.5, "{direction:?} {align:?}, keyboard {keyboard}: {tip:?} is under {button:?}");
            }
        }
    }
}

/// Where the clip hides the glyph of an end-aligned icon button, its tooltip stays under the part that shows, at the
/// button's start.
#[trial]
fn an_aligned_icon_buttons_tooltip_stays_with_the_part_a_clip_leaves() {
    use craft_ui::primitives::HAlign;

    let button = Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 24.0));
    let shown = Rect::from_min_max(button.min, button.center_bottom());
    let mut fixture = Fixture::new(move |ui| {
        ui.set_clip_rect(shown);
        let _ = IconButton::new(IconId::new("list")).label("Open").align(HAlign::End).show_at(ui, button);
    });
    fixture.window(vec2(600.0, 300.0)).settle();
    fixture.frame(vec![moved(shown.center())]).advance(DELAY).settle();
    let tip = fixture.by_role(Role::TOOLTIP).first().expect("the tooltip shows").rect;
    assert!((tip.left() - button.left()).abs() < 1.0, "{tip:?} starts with the part {shown:?} of {button:?}");
}

/// A menu open over the glyph of a wide icon button keeps the button's tooltip hidden: the button is no row of that menu.
#[trial]
fn a_menu_over_an_aligned_icon_buttons_glyph_keeps_its_tooltip_hidden() {
    use craft_ui::primitives::HAlign;

    let button = Rect::from_min_size(pos2(50.0, 80.0), vec2(400.0, 24.0));
    let opener = Rect::from_min_size(button.right_top() - vec2(24.0, 24.0), Vec2::splat(24.0));
    let mut fixture = Fixture::new(move |ui| {
        let _ = IconButton::new(IconId::new("list")).label("Open").align(HAlign::End).show_at(ui, button);
        let more = IconButton::new(IconId::new("more")).label("More").popup(PopupKind::Menu).show_at(ui, opener);
        Menu::new("More").opened_by(&more.response, Trigger::Press).show(ui, |ui, _| {
            for row in ["First", "Second", "Third"] {
                MenuItem::new(row).show(ui);
            }
        });
    });
    fixture.window(vec2(800.0, 400.0)).settle();
    let rest = |fixture: &mut Fixture| {
        fixture.frame(vec![moved(button.left_center() + vec2(4.0, 0.0))]).advance(DELAY).settle();
        fixture.by_role(Role::TOOLTIP).len()
    };
    assert_eq!(rest(&mut fixture), 1, "the tooltip shows with no menu open");
    fixture.click_at(opener.center()).settle();
    let row = fixture.by_label("First").expect("the menu is open").rect;
    let glyph = button.right_center() - vec2(button.height() / 2.0, 0.0);
    assert!(row.x_range().contains(glyph.x) && !row.contains(button.center()), "the menu {row:?} covers the glyph at {glyph:?} only");
    assert_eq!(rest(&mut fixture), 0, "the open menu keeps the tooltip hidden");
}

/// A glyph-shaped icon button at the end of a line ends where its glyph does, at the line's edge, is as high as a square
/// one and draws no fill under the pointer unless it is on. Over a picture it keeps the square with its scrim.
#[trial]
fn a_glyph_icon_button_is_as_wide_as_its_glyph_and_draws_no_fill() {
    use craft_ui::buttons::IconButtonShape;
    let shown = |shape: IconButtonShape, variant: Option<Variant>, on: bool| {
        let rect = Rc::new(Cell::new(Rect::NOTHING));
        let at = Rc::clone(&rect);
        let mut fixture = Fixture::new(move |ui| {
            let button = IconButton::new(IconId::new("refresh")).label("Refresh").shape(shape).selected(on);
            let button = if let Some(variant) = variant { button.variant(variant) } else { button };
            at.set(button.show(ui).response.rect);
        });
        fixture.settle();
        let fills = |shapes: Vec<egui::Shape>| {
            shapes.iter().filter(|shape| matches!(shape, egui::Shape::Rect(fill) if fill.fill.a() > 0 && fill.rect == rect.get())).count()
        };
        let hovered = fills(fixture.frame_shapes_with(vec![egui::Event::PointerMoved(rect.get().center())]));
        let hovered = hovered.max(fills(fixture.settle().frame_shapes()));
        (rect.get().size(), hovered)
    };
    let (square, square_fills) = shown(IconButtonShape::Square, None, false);
    let (glyph, glyph_fills) = shown(IconButtonShape::Glyph, None, false);
    assert!(glyph.x < square.x && glyph.y == square.y, "{glyph:?} against {square:?}");
    assert!(square_fills > 0 && glyph_fills == 0, "{square_fills} and {glyph_fills} fills under the pointer");
    let (_, fills) = shown(IconButtonShape::Glyph, None, true);
    assert!(fills > 0, "the plate its ink reads on while it is on");
    let (over, fills) = shown(IconButtonShape::Glyph, Some(IconButton::OVER_PICTURE), false);
    assert!(over.x == over.y && fills > 0, "{over:?} with {fills} fills");
}

/// Shows `show` where a ribbon group shows its content.
fn in_ribbon(ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
    with_env(
        ui,
        |overrides| {
            overrides.values.set(ControlPlace::Ribbon);
        },
        show,
    );
}

/// An icon-only toggle with a trailing icon has room for both icons and the gap between them in every place: side by side,
/// and one over the other.
#[trial]
fn an_icon_only_toggle_has_room_for_its_trailing_icon() {
    let places = [
        ControlPlace::Standard,
        ControlPlace::Ribbon,
        ControlPlace::SideMenu,
        ControlPlace::CallToAction,
        ControlPlace::PageAction,
        ControlPlace::OverPicture,
        ControlPlace::Rack,
        ControlPlace::PageCommit,
    ];
    for (density, place) in [Size::Compact, Size::Comfortable].into_iter().flat_map(|density| places.map(|place| (density, place))) {
        for arrangement in [Arrangement::Inline, Arrangement::Stacked] {
            let mut fixture = Fixture::new(move |ui| {
                let set = |scope: &mut craft_ui::runtime::env::Overrides| {
                    scope.values.set(place);
                };
                with_env(ui, set, |ui| {
                    let toggle = ToggleButton::new("Bold", Bind::given(false)).icon(IconId::new("plus")).trailing_icon(IconId::new("check"));
                    toggle.icon_only().arrangement(arrangement).show(ui);
                });
            });
            fixture.density(density).settle();
            let shown = fixture.by_label("Bold").expect("the toggle is shown").rect;
            let (room, wanted) = StyleCx::with_root(fixture.ctx(), |cx| match arrangement {
                Arrangement::Stacked => (shown.height(), cx.tokens.size.icon.lg + cx.control().gap + cx.glyph()),
                _ => (shown.width(), 2.0 * cx.glyph() + cx.control().gap),
            });
            // A stacked face in a ribbon also keeps the room of its label's lines.
            let roomier = place == ControlPlace::Ribbon && arrangement == Arrangement::Stacked;
            assert!(room + 0.5 >= wanted && (roomier || room <= wanted + 0.5), "{density:?}, {place:?}, {arrangement:?}: {room} for {wanted}");
        }
    }
}

/// A stacked button or toggle takes the control corners: the capsule an inline button may take, stretched over an
/// icon and two label lines, drew a pressed ribbon pen as an oval.
#[trial]
fn a_stacked_buttons_surface_keeps_control_corners_and_never_turns_oval() {
    let corner = |type_name: &'static str, stacked: bool| {
        let arrangement = if stacked { Arrangement::Stacked } else { Arrangement::Inline };
        let mut fixture = Fixture::new(move |ui| {
            in_ribbon(ui, |ui| {
                let mut on = true;
                let _ = ToggleButton::new("Red Pen", Bind::bound(&mut on)).icon(IconId::new("copy")).arrangement(arrangement).show(ui);
                let _ = Button::new("Pictures").icon(IconId::new("copy")).arrangement(arrangement).show(ui);
            });
        });
        fixture.settle();
        let style = fixture.styles_of(type_name).into_iter().next().expect("the control resolved its style");
        let surface = style.looks.surface.clone().expect("the control has a surface");
        let label = if type_name.contains("Toggle") { "Red Pen" } else { "Pictures" };
        (f32::from(surface.radius.nw), fixture.by_label(label).expect("the control").rect)
    };
    for type_name in [std::any::type_name::<ToggleButton<'static>>(), std::any::type_name::<Button<'static>>()] {
        let (radius, rect) = corner(type_name, true);
        assert!(radius < rect.height() / 4.0, "{type_name}: a stacked face's corners stay small against its height {rect:?}: {radius}");
        let (inline, _) = corner(type_name, false);
        assert!(radius <= inline, "{type_name}: a stacked face is never rounder than an inline one: {radius} against {inline}");
    }
}

/// In a ribbon a push or split button that asks for no variant is flat at rest: it draws the ghost surface, and its
/// sides take the control's padding, so it is narrower than a ghost button elsewhere. Anywhere else a button keeps its
/// outlined default, and in a ribbon a variant it asks for stays.
#[trial]
fn a_ribbons_buttons_are_flat_at_rest_unless_they_ask_for_a_variant() {
    let button = std::any::type_name::<Button<'static>>();
    let (ribbon, narrow) = seen(button, "Copy", |ui| {
        in_ribbon(ui, |ui| {
            let _ = Button::new("Copy").show(ui);
        });
    });
    let (ghost, wide) = seen(button, "Copy", |ui| {
        let _ = Button::new("Copy").variant(Variant::GHOST).show(ui);
    });
    let (standard, _) = seen(button, "Copy", |ui| {
        let _ = Button::new("Copy").show(ui);
    });
    let (primary, _) = seen(button, "Copy", |ui| {
        in_ribbon(ui, |ui| {
            let _ = Button::new("Copy").variant(Variant::PRIMARY).show(ui);
        });
    });
    assert!(ghost.is_some(), "a button has a surface");
    assert_eq!(ribbon, ghost, "a ribbon button draws the ghost surface");
    let flat = ribbon.clone().expect("a ribbon button has a surface");
    assert_ne!(standard, ghost, "outside a ribbon the default look stays");
    assert_ne!(primary, ghost, "a variant asked for in a ribbon stays");
    assert!(narrow < wide - 0.5, "a ribbon's flat button sits close: {narrow} against {wide}");

    let split = std::any::type_name::<SplitButton<'static, usize>>();
    let (ribbon, narrow) = seen(split, "Paste", |ui| {
        let entries = [Entry::new(1_usize, "Keep text only")];
        in_ribbon(ui, |ui| {
            let _ = SplitButton::new("Paste", &entries).show(ui);
        });
    });
    let (ghost, wide) = seen(split, "Paste", |ui| {
        let entries = [Entry::new(1_usize, "Keep text only")];
        let _ = SplitButton::new("Paste", &entries).variant(Variant::GHOST).show(ui);
    });
    assert_eq!(ribbon, ghost, "a ribbon split button draws the ghost surface");
    assert!(narrow < wide - 0.5, "a ribbon's flat split button sits close: {narrow} against {wide}");

    // A labelled toggle is flat at rest too, as the ribbon's push buttons are: no surface kind and no edge until the
    // pointer is over it, and the on plate while on. A ghost toggle outside a ribbon keeps its raised, outlined edge,
    // so the ribbon toggle is checked against the ribbon's flat push button, not against it.
    let toggle = std::any::type_name::<ToggleButton<'static>>();
    let (ribbon, narrow) = seen(toggle, "Track Changes", |ui| {
        in_ribbon(ui, |ui| {
            let mut on = false;
            let _ = ToggleButton::new("Track Changes", Bind::bound(&mut on)).show(ui);
        });
    });
    let (_, wide) = seen(toggle, "Track Changes", |ui| {
        let mut on = false;
        let _ = ToggleButton::new("Track Changes", Bind::bound(&mut on)).variant(Variant::GHOST).show(ui);
    });
    let (standard, _) = seen(toggle, "Track Changes", |ui| {
        let mut on = false;
        let _ = ToggleButton::new("Track Changes", Bind::bound(&mut on)).show(ui);
    });
    let ribbon = ribbon.expect("a ribbon toggle has a surface");
    assert_eq!(ribbon.kind, flat.kind, "a ribbon toggle draws no surface kind at rest, as a ribbon button");
    assert_eq!(ribbon.fill.off, flat.fill.off, "a ribbon toggle's fill while off is a ribbon button's");
    let edge = ribbon.border.as_ref().map(|border| border.off.rest);
    assert!(edge.is_none() || edge == Some(ribbon.fill.off.rest), "a ribbon toggle shows no edge at rest: {edge:?}");
    assert!(ribbon.fill.on.is_some(), "a ribbon toggle shows the on plate while on");
    // A toggle's style has one variant (`ToggleButtonStyle` lists only `SECONDARY`), so a ghost toggle outside a ribbon
    // draws that same outlined look: the default is checked by its edge, not against the ghost toggle.
    let outlined = standard.clone().expect("a toggle has a surface");
    let standard_edge = outlined.border.as_ref().map(|border| border.off.rest);
    assert!(
        standard_edge.is_some_and(|edge| edge != outlined.fill.off.rest),
        "outside a ribbon a toggle keeps its outlined default: {standard_edge:?}"
    );
    assert_ne!(Some(ribbon), standard, "a ribbon toggle is not the outlined default");
    assert!(narrow < wide - 0.5, "a ribbon's flat toggle sits close: {narrow} against {wide}");
}

/// A toggle that says what it switches lights in its own tone only where the app asks for that (`SwitchTones::Status`):
/// there Mute, Solo and Record each fill apart from each other and from a plain toggle while on; elsewhere the meaning
/// changes nothing.
#[trial]
fn a_switchs_meaning_lights_its_own_tone_only_under_the_status_look() {
    let toggle = std::any::type_name::<ToggleButton<'static>>();
    let on_fill = |meaning: Option<SwitchMeaning>, status: bool| {
        let (surface, _) = seen(toggle, "M", move |ui| {
            let show = |ui: &mut Ui| {
                let mut on = true;
                let face = ToggleButton::new("M", Bind::bound(&mut on));
                let _ = match meaning {
                    Some(meaning) => face.meaning(meaning),
                    None => face,
                }
                .show(ui);
            };
            if status {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(SwitchTones::Status);
                    },
                    show,
                );
            } else {
                show(ui);
            }
        });
        surface.expect("a toggle has a surface").fill.on
    };
    let plain = on_fill(None, true);
    assert!(plain.is_some(), "a toggle shows an on plate");
    let [mute, solo, record] = [SwitchMeaning::Mute, SwitchMeaning::Solo, SwitchMeaning::Record].map(|meaning| on_fill(Some(meaning), true));
    for (name, lit) in [("Mute", &mute), ("Solo", &solo), ("Record", &record)] {
        assert_ne!(*lit, plain, "{name} lights apart from a plain toggle under the status look");
    }
    assert!(mute != solo && solo != record && mute != record, "each meaning lights its own tone");
    assert_eq!(on_fill(Some(SwitchMeaning::Mute), false), on_fill(None, false), "without the status look a meaning changes nothing");
}

/// The record dot stays in its recording tone at rest. Arming a solid switch moves that
/// tone to a distinct plate instead of telling the two states apart by colour alone.
#[trial]
fn a_solid_record_switch_moves_its_status_tone_from_the_dot_to_the_tile() {
    use craft_theme::{Contrast, Mode, Rgba};
    use craft_ui::buttons::ActiveLook;
    use craft_ui::testing::style::tokens;

    for mode in [Mode::Dark, Mode::Light] {
        let mut fixture = Fixture::new(|ui| {
            let _ = ToggleButton::new("Record", Bind::given(true))
                .icon(IconId::new("circle_filled"))
                .icon_only()
                .meaning(SwitchMeaning::Record)
                .active_look(ActiveLook::Solid)
                .show(ui);
        });
        fixture.root_value(SwitchTones::Status);
        fixture.theme(mode, Contrast::Standard).settle();
        let style = fixture.styles_of(std::any::type_name::<ToggleButton<'static>>()).into_iter().next().expect("the toggle style");
        let glyph = &style.looks.icons.first().expect("the record dot").color;
        let plate = &style.looks.surface.as_ref().expect("the record button").fill;
        let armed = plate.on.as_ref().expect("the active tile").rest;
        assert_eq!(Rgba(armed.egui().to_array()), tokens(mode, Contrast::Standard).color.status.bad.solid);
        assert_eq!(glyph.off.rest, armed);
        assert_ne!(plate.off.rest, armed);
        assert_ne!(glyph.on.as_ref().expect("the armed glyph").rest, armed);
    }
}

/// Under the status look a labelled switch that says what it switches is a small filled tile at rest: a fill with no
/// edge, and narrower than the same toggle without its meaning, so a strip's M, S and R sit in a tight row.
#[trial]
fn a_status_switch_is_a_small_filled_tile_at_rest() {
    let toggle = std::any::type_name::<ToggleButton<'static>>();
    let face = |meaning: Option<SwitchMeaning>| {
        seen(toggle, "M", move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(SwitchTones::Status);
                },
                |ui| {
                    let mut on = false;
                    let face = ToggleButton::new("M", Bind::bound(&mut on));
                    let _ = match meaning {
                        Some(meaning) => face.meaning(meaning),
                        None => face,
                    }
                    .show(ui);
                },
            );
        })
    };
    let (tile, tile_width) = face(Some(SwitchMeaning::Mute));
    let (_, plain_width) = face(None);
    let tile = tile.expect("a toggle has a surface");
    assert!(tile.border.as_ref().is_none_or(|edge| edge.off.rest.egui().a() == 0), "a status switch shows no edge at rest");
    assert!(tile.fill.off.rest.egui().a() > 0, "a status switch is filled at rest");
    assert!(tile_width < plain_width - 0.5, "a status switch is a tile, narrower than a plain toggle: {tile_width} against {plain_width}");
}

/// Under an app's `PushButtonLook::Filled` a push or split button that asks for no variant draws the filled tile: a fill
/// apart from the outline's clear rest, no edge at rest and one under the pointer. A variant it asks for stays, the
/// outline included, and a ribbon keeps its flat look.
#[trial]
fn an_apps_filled_look_fills_its_default_push_buttons() {
    let filled = |ui: &mut Ui, show: &dyn Fn(&mut Ui)| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(PushButtonLook::Filled);
            },
            show,
        )
    };
    let button = std::any::type_name::<Button<'static>>();
    let (tile, _) = seen(button, "Cancel", move |ui| {
        filled(ui, &|ui| {
            let _ = Button::new("Cancel").show(ui);
        })
    });
    let (outline, _) = seen(button, "Cancel", |ui| {
        let _ = Button::new("Cancel").show(ui);
    });
    let (primary, _) = seen(button, "Cancel", move |ui| {
        filled(ui, &|ui| {
            let _ = Button::new("Cancel").variant(Variant::PRIMARY).show(ui);
        })
    });
    let (plain_primary, _) = seen(button, "Cancel", |ui| {
        let _ = Button::new("Cancel").variant(Variant::PRIMARY).show(ui);
    });
    let (ribbon, _) = seen(button, "Cancel", move |ui| {
        filled(ui, &|ui| {
            in_ribbon(ui, |ui| {
                let _ = Button::new("Cancel").show(ui);
            })
        })
    });
    let (ghost, _) = seen(button, "Cancel", |ui| {
        let _ = Button::new("Cancel").variant(Variant::GHOST).show(ui);
    });
    let (asked, _) = seen(button, "Cancel", move |ui| {
        filled(ui, &|ui| {
            let _ = Button::new("Cancel").variant(Variant::SECONDARY).show(ui);
        })
    });
    assert_eq!(asked, outline, "a button that asks for the outline keeps it");
    let (tile, outline) = (tile.expect("a filled button has a surface"), outline.expect("a button has a surface"));
    assert_ne!(tile.fill.off.rest, outline.fill.off.rest, "a filled button rests on a fill of its own");
    let edge = tile.border.as_ref().expect("a filled button is edged by state").off;
    assert_eq!(edge.rest.egui().a(), 0, "a filled button shows no edge at rest");
    assert!(edge.hover.egui().a() > 0 && edge.pressed.egui().a() > 0, "a filled button is edged under the pointer and the press");
    assert_eq!(primary, plain_primary, "a variant asked for stays");
    assert_eq!(ribbon, ghost, "a ribbon's button stays flat");

    let split = std::any::type_name::<SplitButton<'static, usize>>();
    let (split_tile, _) = seen(split, "Paste", move |ui| {
        filled(ui, &|ui| {
            let entries = [Entry::new(1_usize, "Keep text only")];
            let _ = SplitButton::new("Paste", &entries).show(ui);
        })
    });
    assert_eq!(split_tile.map(|look| look.fill.off.rest), Some(tile.fill.off.rest), "a split button takes the same tile");
}

/// In a ribbon a combo box is as wide as its widest option and its chevron, not a field length.
#[trial]
fn a_ribbons_combo_box_is_as_wide_as_its_options() {
    let width = |ribbon: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let options = [Entry::new("8".to_owned(), "8"), Entry::new("72".to_owned(), "72")];
            let mut size = "11".to_owned();
            let mut show = |ui: &mut Ui| {
                let _ = ComboBox::new("Font Size", Bind::bound(&mut size), &options).show(ui);
            };
            if ribbon {
                in_ribbon(ui, show);
            } else {
                show(ui);
            }
        });
        fixture.settle();
        fixture.by_label("Font Size").expect("the combo box").rect.width()
    };
    let (ribbon, standard) = (width(true), width(false));
    assert!(ribbon < standard / 2.0, "the ribbon's combo box fits two digits and its chevron: {ribbon} against {standard}");
}

#[trial]
fn a_bars_combo_box_is_as_wide_as_its_options() {
    use craft_ui::bars::{Bar, BarKind};
    use craft_ui::style::SurfaceKind;

    #[derive(Clone, Copy)]
    enum Placement {
        Standard,
        InBarEnv,
        CompactOptIn,
        FloatingBar,
    }

    let width = |kind: Placement| {
        let mut fixture = Fixture::new(move |ui| {
            let options = [Entry::new("8".to_owned(), "8"), Entry::new("72".to_owned(), "72")];
            let mut size = "11".to_owned();
            let mut show = |ui: &mut Ui| {
                let mut cb = ComboBox::new("Font Size", Bind::bound(&mut size), &options);
                if matches!(kind, Placement::CompactOptIn) {
                    cb = cb.compact(true);
                }
                let _ = cb.show(ui);
            };
            match kind {
                Placement::Standard | Placement::CompactOptIn => show(ui),
                Placement::InBarEnv => {
                    with_env(
                        ui,
                        |overrides| {
                            overrides.values.set(craft_ui::contract::InBar(true));
                        },
                        show,
                    );
                }
                Placement::FloatingBar => {
                    let _ = Bar::new("Floating Bar", BarKind::Tool).surface(SurfaceKind::Floating).show(ui, |ui, _| {
                        show(ui);
                    });
                }
            }
        });
        fixture.settle();
        fixture.by_label("Font Size").expect("the combo box").rect.width()
    };
    let standard = width(Placement::Standard);
    let in_bar = width(Placement::InBarEnv);
    let opt_in = width(Placement::CompactOptIn);
    let floating_bar = width(Placement::FloatingBar);
    assert!(in_bar < standard / 2.0, "the bar's combo box fits two digits and its chevron: {in_bar} against {standard}");
    assert!((in_bar - opt_in).abs() < 0.5, "opt-in compact combo box matches in_bar: {opt_in} against {in_bar}");
    assert!((in_bar - floating_bar).abs() < 0.5, "floating bar combo box matches in_bar: {floating_bar} against {in_bar}");
}

#[trial]
fn a_nested_in_room_inside_a_bar_does_not_reuse_the_bars_compact_style() {
    use craft_ui::bars::{Bar, BarKind};
    use craft_ui::style::SurfaceKind;

    let mut standard_fixture = Fixture::new(|ui| {
        let options = [Entry::new("8".to_owned(), "8"), Entry::new("72".to_owned(), "72")];
        let mut size = "11".to_owned();
        let _ = ComboBox::new("Standard Size", Bind::bound(&mut size), &options).show(ui);
    });
    standard_fixture.settle();
    let standard = standard_fixture.by_label("Standard Size").expect("the standard combo box").rect.width();

    let seen_keys = Rc::new(Cell::new(None));
    let seen_in_bar = Rc::new(Cell::new(true));
    let keys_out = Rc::clone(&seen_keys);
    let in_bar_out = Rc::clone(&seen_in_bar);

    let mut fixture = Fixture::new(move |ui| {
        let options = [Entry::new("8".to_owned(), "8"), Entry::new("72".to_owned(), "72")];
        let mut bar_size = "11".to_owned();
        let mut room_size = "11".to_owned();
        let _ = Bar::new("Toolbar", BarKind::Tool).surface(SurfaceKind::Floating).show(ui, |ui, _| {
            let bar_key = Env::of(ui).key;
            // Warm the style cache with the bar's compact InBar(true) entry first.
            let _ = ComboBox::new("Bar Size", Bind::bound(&mut bar_size), &options).show(ui);
            in_room(ui, Rect::from_min_size(pos2(0.0, 60.0), vec2(400.0, 80.0)), |ui| {
                let room_env = Env::of(ui);
                in_bar_out.set(room_env.get::<InBar>().0);
                keys_out.set(Some((bar_key, room_env.key)));
                let _ = ComboBox::new("Room Size", Bind::bound(&mut room_size), &options).show(ui);
            });
        });
    });
    fixture.room(vec2(500.0, 200.0));
    fixture.settle();

    let bar_width = fixture.by_label("Bar Size").expect("the bar combo box").rect.width();
    let room_width = fixture.by_label("Room Size").expect("the nested room combo box").rect.width();
    let (bar_key, room_key) = seen_keys.get().expect("keys recorded");

    assert!(!seen_in_bar.get(), "nested in_room resets InBar to false");
    assert_ne!(bar_key, room_key, "nested in_room derives a new EnvKey when resetting InBar");
    assert!(bar_width < standard / 2.0, "the bar's combo box is compact: {bar_width} against {standard}");
    assert!(
        (room_width - standard).abs() < 0.5,
        "combo box in a nested in_room uses standard width rather than the bar's warmed compact style: {room_width} against {standard}"
    );
}

/// A page's side menu (`ControlPlace::SideMenu`) shows its buttons as rows of places: the label in the large body role
/// and padded above and below, so a row is taller and wider than the same ghost button elsewhere. A stacked button
/// there keeps its own look.
#[trial]
fn a_side_menus_buttons_are_taller_rows_with_the_large_body_label() {
    let rect = |side: bool, arrangement: Arrangement| {
        let mut fixture = Fixture::new(move |ui| {
            let show = |ui: &mut Ui| {
                let _ = Button::new("Print").icon(IconId::new("print")).variant(Variant::GHOST).arrangement(arrangement).show(ui);
            };
            if side {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ControlPlace::SideMenu);
                    },
                    show,
                );
            } else {
                show(ui);
            }
        });
        fixture.settle();
        fixture.by_label("Print").expect("the button").rect
    };
    let (menu, plain) = (rect(true, Arrangement::Inline), rect(false, Arrangement::Inline));
    assert!(menu.height() > plain.height() + 8.0, "a side menu's row is padded as a list row: {} against {}", menu.height(), plain.height());
    assert!(menu.width() > plain.width() + 4.0, "its label is in the larger role: {} against {}", menu.width(), plain.width());
    let (menu, plain) = (rect(true, Arrangement::Stacked), rect(false, Arrangement::Stacked));
    assert_eq!(menu.size(), plain.size(), "a stacked button keeps its own look in a side menu");
}

/// The row of the page shown in a side menu (`selected`) keeps a band, as WordCraft's File menu marks its current page:
/// the brand surface's ink laid thinly over it, a step stronger than the hover's, never the panel's opaque state fill
/// (which drew a light band with dark text over the brand rail). A selected ghost button elsewhere keeps its own look.
#[trial]
fn a_side_menus_selected_row_shows_a_band_over_the_brand() {
    let button = std::any::type_name::<Button<'static>>();
    let (menu, _) = seen(button, "Info", |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::SideMenu);
            },
            |ui| {
                let _ = Button::new("Info").variant(Variant::GHOST).selected(true).show(ui);
            },
        );
    });
    let (plain, _) = seen(button, "Info", |ui| {
        let _ = Button::new("Info").variant(Variant::GHOST).selected(true).show(ui);
    });
    let fill = menu.expect("a side menu's row has a surface").fill;
    let on = fill.on.expect("a side menu's row has an on look");
    let (rest, hover, shown) = (fill.off.rest.egui(), fill.off.hover.egui(), on.rest.egui());
    assert_eq!(rest.a(), 0, "a row at rest shows the brand surface");
    assert!(hover.a() > 0 && hover.a() < 64, "the hover band is the ink laid thinly over the brand: {hover:?}");
    assert!(shown.a() > hover.a() && shown.a() < 96, "the shown page's band is a step above the hover's: {shown:?}");
    assert_eq!(on.hover, on.rest, "the shown page's row keeps its band under the pointer");
    assert!(plain.expect("a ghost button has a surface").fill.on.is_none(), "a selected ghost button elsewhere keeps its look");
}

/// A selected row in a side menu (`ControlPlace::SideMenu`) paints a narrow rounded vertical selection pill along its
/// leading edge (left in LTR, right in RTL) using a color that clears non-text contrast on both chrome and brand rails.
/// Unselected side-menu rows and selected ghost buttons outside a side menu paint no such pill.
#[trial]
fn a_side_menus_selected_row_paints_a_leading_indicator_pill() {
    use craft_i18n::Direction;
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, non_text_contrast_min};
    use craft_ui::layout_components::Stack;
    use craft_ui::style::SurfaceKind;
    use craft_ui::testing::style::tokens;

    let find_pill = |surface: SurfaceKind, side: bool, selected: bool, direction: Direction| {
        let mut fixture = Fixture::new(move |ui| {
            let show = |ui: &mut Ui| {
                let _ = Button::new("Info").variant(Variant::GHOST).selected(selected).show(ui);
            };
            let stand = |ui: &mut Ui| {
                let _ = Stack::new().surface(surface).show(ui, |ui, _| show(ui));
            };
            if side {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ControlPlace::SideMenu);
                    },
                    stand,
                );
            } else {
                stand(ui);
            }
        });
        fixture.direction(direction).theme(Mode::Light, Contrast::Standard).settle();
        let row = fixture.by_label("Info").expect("the button").rect;
        let pills: Vec<(Rect, egui::Color32)> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect_shape)
                    if rect_shape.fill.a() > 0
                        && rect_shape.rect.width() > 0.0
                        && rect_shape.rect.width() < row.height() * 0.5
                        && rect_shape.rect.height() > rect_shape.rect.width()
                        && rect_shape.rect.height() < row.height()
                        && rect_shape.rect.top() > row.top()
                        && rect_shape.rect.bottom() < row.bottom() =>
                {
                    Some((rect_shape.rect, rect_shape.fill))
                }
                _ => None,
            })
            .collect();
        (row, pills)
    };

    let min_contrast = non_text_contrast_min(Contrast::Standard);
    let light_tokens = tokens(Mode::Light, Contrast::Standard);

    let (ltr_row, ltr_pills) = find_pill(SurfaceKind::Chrome, true, true, Direction::Ltr);
    assert_eq!(ltr_pills.len(), 1, "selected SideMenu row paints one leading pill in LTR: {ltr_pills:?}");
    let (ltr_pill, ltr_color) = ltr_pills[0];
    assert!((ltr_pill.left() - ltr_row.left()).abs() < 1.0, "LTR pill sits on the left edge: {ltr_pill:?} vs {ltr_row:?}");
    assert_eq!(Rgba(ltr_color.to_array()), light_tokens.color.accent.indicator, "neutral chrome pill uses the theme's accent.indicator token");

    let (rtl_row, rtl_pills) = find_pill(SurfaceKind::Chrome, true, true, Direction::Rtl);
    assert_eq!(rtl_pills.len(), 1, "selected SideMenu row paints one leading pill in RTL: {rtl_pills:?}");
    let (rtl_pill, _) = rtl_pills[0];
    assert!((rtl_pill.right() - rtl_row.right()).abs() < 1.0, "RTL pill sits on the right edge: {rtl_pill:?} vs {rtl_row:?}");

    let (_, brand_pills) = find_pill(SurfaceKind::Brand, true, true, Direction::Ltr);
    assert_eq!(brand_pills.len(), 1, "selected SideMenu row paints one leading pill on brand: {brand_pills:?}");
    let (_, brand_color) = brand_pills[0];
    assert_ne!(
        Rgba(brand_color.to_array()),
        light_tokens.color.accent.indicator,
        "brand rail switches away from accent.indicator to readable contrast ink"
    );
    assert!(
        contrast_ratio(Rgba(brand_color.to_array()), light_tokens.color.accent.fill) >= min_contrast,
        "brand pill clears non-text contrast: {brand_color:?}"
    );

    let (_, unselected) = find_pill(SurfaceKind::Chrome, true, false, Direction::Ltr);
    assert!(unselected.is_empty(), "unselected SideMenu row paints no pill: {unselected:?}");

    let (_, outside) = find_pill(SurfaceKind::Chrome, false, true, Direction::Ltr);
    assert!(outside.is_empty(), "selected button outside SideMenu paints no pill: {outside:?}");
}

/// A side menu's row shows its icon at the standard icon side, larger than a control's small one, as WordCraft's File
/// rail reads by its page icons; a ghost button elsewhere keeps the control's icon.
#[trial]
fn a_side_menus_row_shows_the_standard_icon() {
    let icon_side = |side: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let show = |ui: &mut Ui| {
                let _ = Button::new("Print").icon(IconId::new("print")).variant(Variant::GHOST).show(ui);
            };
            if side {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ControlPlace::SideMenu);
                    },
                    show,
                );
            } else {
                show(ui);
            }
        });
        fixture.settle();
        let style = fixture.styles_of(std::any::type_name::<Button<'static>>()).into_iter().next().expect("the button resolved its style");
        style.looks.icons.first().expect("a button has an icon look").side
    };
    let (menu, plain) = (icon_side(true), icon_side(false));
    assert!(menu > plain, "a side menu's icon is the standard one: {menu} against {plain}");
}

/// A side-menu `Button` measures with the same large icon side it paints (`style.icon.side`), so a content-sized row
/// and a side-menu column grown to its widest row both paint their labels whole without eliding (#7812).
#[trial]
fn a_side_menus_button_measures_room_for_its_large_icon_without_eliding_its_label() {
    use craft_ui::contract::{LeastWidth, Sizing};
    use craft_ui::layout_components::Stack;
    use craft_ui::primitives::HAlign;

    let mut frames = Frames::new();
    frames.idle(2, |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(ControlPlace::SideMenu);
            },
            |ui| {
                let _ = Button::new("Print").icon(IconId::new("print")).variant(Variant::GHOST).align(HAlign::Start).show(ui);
                let _ = Stack::new().least_width(LeastWidth::SideMenu).show(ui, |ui, _| {
                    for label in ["Home", "Pin folder to Home…", "Send logs to support"] {
                        let _ = Button::new(label)
                            .icon(IconId::new("print"))
                            .variant(Variant::GHOST)
                            .sizing(Sizing::FillWidth)
                            .align(HAlign::Start)
                            .show(ui);
                    }
                });
            },
        );
    });
    let painted: Vec<(String, bool)> = frames.texts().iter().map(|text| (text.text.clone(), text.elided)).collect();
    assert_eq!(painted.len(), 4, "every side-menu row painted its label: {painted:?}");
    for expected in ["Print", "Home", "Pin folder to Home…", "Send logs to support"] {
        assert!(
            painted.iter().any(|(text, elided)| text == expected && !elided),
            "side-menu label {expected:?} painted whole without eliding: {painted:?}"
        );
    }
}

/// An icon-only button in a side menu (WordCraft's Back arrow on the File rail) reads in the menu's ink, as a `Button`
/// row's icon does, not in the dark ghost ink that vanished on the brand surface; elsewhere it keeps its own ink. A side
/// menu reads in the ink of the surface it stands on: on a chrome rail (DeckCraft's File rail) that ink still reads
/// as text on the chrome.
#[trial]
fn a_side_menus_icon_button_reads_in_the_menus_ink() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, text_contrast_min};
    use craft_ui::layout_components::Stack;
    use craft_ui::style::SurfaceKind;
    use craft_ui::testing::style::tokens;

    // The button's rest icon ink in `mode`, inside a side menu when `side`, the menu standing on `surface` when given.
    let rest = |surface: Option<SurfaceKind>, side: bool, icon_only: bool, mode: Mode| {
        let mut fixture = Fixture::new(move |ui| {
            let show = |ui: &mut Ui| {
                if icon_only {
                    let _ = IconButton::new(IconId::new("print")).label("Back").show(ui);
                } else {
                    let _ = Button::new("Print").icon(IconId::new("print")).variant(Variant::GHOST).show(ui);
                }
            };
            let stand = |ui: &mut Ui| match surface {
                Some(kind) => {
                    let _ = Stack::new().surface(kind).show(ui, |ui, _| show(ui));
                }
                None => show(ui),
            };
            if side {
                with_env(
                    ui,
                    |overrides| {
                        overrides.values.set(ControlPlace::SideMenu);
                    },
                    stand,
                );
            } else {
                stand(ui);
            }
        });
        fixture.theme(mode, Contrast::Standard).settle();
        let kind = if icon_only { std::any::type_name::<IconButton<'static>>() } else { std::any::type_name::<Button<'static>>() };
        let style = fixture.styles_of(kind).into_iter().next().expect("the button resolved its style");
        style.looks.icons.first().expect("the button has an icon look").color.off.rest.egui()
    };
    let brand = Some(SurfaceKind::Brand);
    assert_eq!(rest(brand, true, true, Mode::Light), rest(brand, true, false, Mode::Light), "the icon button takes the ink of the menu's rows");
    assert_ne!(rest(brand, true, true, Mode::Light), rest(None, false, true, Mode::Light), "outside a side menu it keeps its own ink");

    let chrome = Some(SurfaceKind::Chrome);
    for mode in [Mode::Light, Mode::Dark] {
        let ink = rest(chrome, true, true, mode);
        assert_eq!(ink, rest(chrome, true, false, mode), "on a chrome rail the icon button takes the ink of the menu's rows in {mode:?}");
        let ratio = contrast_ratio(Rgba(ink.to_array()), tokens(mode, Contrast::Standard).color.surface.chrome);
        assert!(ratio >= text_contrast_min(Contrast::Standard), "a side menu on chrome reads at {ratio:.2} in {mode:?}");
    }
}

/// The command the arrow trial's split button is bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "splitTrial", scope = "splitTrial")]
#[non_exhaustive]
enum SplitCommand {
    #[command(label = "Trace")]
    Trace,
    #[command(label = "Alternative")]
    Alternative,
}

/// Independently available menus must not inherit a disabled main command, enable that action, or escape a disabled
/// parent. Body menus declare availability and keep each row's own command eligibility.
#[trial]
fn an_independent_split_menu_keeps_its_actions_reachable_without_enabling_the_main_command() {
    for body in [false, true] {
        let state = Rc::new(Cell::new((false, true, true, true)));
        let settings = Rc::clone(&state);
        let actions = Rc::new(Cell::new((0, 0)));
        let fired = Rc::clone(&actions);
        let mut fixture = Fixture::new(move |ui| {
            let (main, menu, parent, independent) = settings.get();
            craft_ui::layout_components::Stack::new().enabled(parent).command_scope(SplitCommand::SCOPE).show(ui, |ui, scope| {
                while let Some((command, _)) = scope.take_command::<SplitCommand>() {
                    let (main, alternate) = fired.get();
                    fired.set(match command {
                        SplitCommand::Trace => (main + 1, alternate),
                        SplitCommand::Alternative => (main, alternate + 1),
                    });
                }
                scope.publish(SplitCommand::Trace, CommandState::new().enabled(main));
                scope.publish(SplitCommand::Alternative, CommandState::new().enabled(menu));
                let entries = [Entry::new(0u8, "Unavailable").enabled(false), Entry::new(1, "Alternative").enabled(menu)];
                let menu = if body {
                    SplitMenu::Body(Box::new(|ui, _| {
                        MenuItem::command(SplitCommand::Trace).show(ui);
                        MenuItem::command(SplitCommand::Alternative).show(ui);
                    }))
                } else {
                    SplitMenu::Entries(&entries)
                };
                let out = SplitButton::command(SplitCommand::Trace, menu)
                    .menu_enablement(if independent { SplitMenuEnablement::Independent } else { SplitMenuEnablement::FollowCommand })
                    .body_menu_available(settings.get().1)
                    .icon(IconId::new("copy"))
                    .arrangement(if body { Arrangement::Stacked } else { Arrangement::Inline })
                    .arrow_label("Trace options")
                    .show(ui);
                if out.chosen.is_some() {
                    let (main, alternate) = fired.get();
                    fired.set((main, alternate + 1));
                }
                assert!(!out.activated || main, "an unavailable main command never reports activation");
            });
        });
        fixture.settle();
        let arrow = fixture.by_label("Trace options").expect("the menu part");
        let split = fixture.by_label("Trace").expect("the split");
        assert!(
            !fixture.tree().declares_key(split.node, craft_ui::testing::access::Declared::Click),
            "a split whose main command is unavailable offers assistive technology no Click"
        );
        assert!(fixture.tree().declares_key(arrow.node, craft_ui::testing::access::Declared::Click), "the available arrow still offers Click");
        let main = split.rect;
        let main_at = if body { pos2(main.center().x, (main.top() + arrow.rect.top()) / 2.0) } else { main.left_center() + vec2(2.0, 0.0) };
        fixture.click_at(main_at).settle();
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Space, Modifiers::NONE).settle();
        assert_eq!(actions.get().0, 0, "neither pointer nor keyboard enables the main command");
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert!(!fixture.by_role(Role::MENU).is_empty(), "Down reaches the independent menu");
        // The body's unavailable row shares the split's own name, so it is looked up among the menu's rows.
        let disabled = if body {
            fixture.by_role(Role::MENU_ITEM).into_iter().find(|row| fixture.tree().name_of(row.node) == Some("Trace"))
        } else {
            fixture.by_label("Unavailable")
        };
        let disabled = disabled.expect("the unavailable row");
        assert!(fixture.tree().is_disabled_key(disabled.node), "each menu row retains its own eligibility");
        let alternate = fixture.by_label("Alternative").expect("the available alternative");
        fixture.click(&alternate).settle();
        assert!(actions.get().1 > 0, "the available alternative runs");
        assert_eq!(actions.get().0, 0, "choosing an alternative never runs the main command");
        let before = actions.get();

        state.set((true, false, true, true));
        fixture.settle();
        let arrow = fixture.by_label("Trace options").expect("the unavailable menu part");
        assert!(fixture.tree().is_disabled_key(arrow.node), "an unavailable menu reports disabled even with an enabled main");
        fixture.click(&arrow).settle();
        assert!(fixture.by_role(Role::MENU).is_empty(), "an unavailable menu stays closed");
        assert_eq!(actions.get(), before, "the unavailable arrow cannot run the main action");

        state.set((false, true, false, true));
        fixture.settle();
        let arrow = fixture.by_label("Trace options").expect("the disabled parent's menu part");
        assert!(fixture.tree().is_disabled_key(arrow.node), "parent disabling reaches the independent menu");
        fixture.click(&arrow).key(Key::ArrowDown, Modifiers::ALT).settle();
        assert!(fixture.by_role(Role::MENU).is_empty(), "a disabled parent prevents opening");

        state.set((false, true, true, false));
        fixture.settle();
        let arrow = fixture.by_label("Trace options").expect("the default menu part");
        assert!(fixture.tree().is_disabled_key(arrow.node), "the default policy still follows the main command");
        fixture.click(&arrow).settle();
        assert!(fixture.by_role(Role::MENU).is_empty(), "the default policy stays unchanged");
    }
}

/// The names of the buttons `fixture` shows, in tree order.
fn button_names(fixture: &Fixture) -> Vec<String> {
    fixture.by_role(Role::BUTTON).into_iter().filter_map(|target| fixture.tree().name_of(target.node).map(str::to_owned)).collect()
}

/// A split button's arrow part without its own label is named after the main part's label, so the two parts never
/// share one name and a lookup by name finds each of them.
#[trial]
fn a_split_buttons_arrow_is_named_after_its_label() {
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0u8, "Keep Text Only")];
        let _ = SplitButton::new("Paste", &entries).show(ui);
    });
    fixture.settle();
    let names = button_names(&fixture);
    assert_eq!(names.iter().filter(|name| *name == "Paste").count(), 1, "one part is the label: {names:?}");
    assert!(names.iter().any(|name| name.starts_with("Paste") && name != "Paste"), "the arrow is named after the label: {names:?}");
}

/// A stacked label's own line break ("Effect\nOptions") shows two lines and is read as one: the name has no break.
#[trial]
fn a_stacked_labels_line_break_reads_as_a_space() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Button::new("Effect\nOptions").arrangement(Arrangement::Stacked).show(ui);
    });
    fixture.settle();
    assert_eq!(button_names(&fixture), ["Effect Options"]);
}

/// A click on a split button's arrow opens its menu and never runs the action, read from the output or bound as a
/// command; a click on the main part runs it.
#[trial]
fn a_split_buttons_arrow_never_runs_its_action() {
    let ran = Rc::new(Cell::new(0));
    let count = Rc::clone(&ran);
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "For all apps")];
        if SplitButton::new("Install", &entries).arrow_label("Install options").show(ui).activated {
            count.set(count.get() + 1);
        }
    });
    fixture.settle();
    let arrow = fixture.by_label("Install options").expect("the arrow part");
    fixture.click(&arrow).settle();
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the arrow opened the menu");
    assert_eq!(ran.get(), 0, "the arrow's click is not the action's");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    let main = fixture.by_label("Install").expect("the split button");
    fixture.click_at(Pos2::new(main.rect.left() + 4.0, main.rect.center().y)).settle();
    assert_eq!(ran.get(), 1, "the main part runs the action");

    let fired = Rc::new(Cell::new(0));
    let count = Rc::clone(&fired);
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::layout_components::Stack::new().command_scope(SplitCommand::SCOPE).show(ui, |ui, scope| {
            while scope.take_command::<SplitCommand>().is_some() {
                count.set(count.get() + 1);
            }
            scope.publish(SplitCommand::Trace, CommandState::new());
            let entries = [Entry::new(0u8, "Colour")];
            let _ = SplitButton::command(SplitCommand::Trace, SplitMenu::Entries(&entries)).arrow_label("Tracing presets").show(ui);
        });
    });
    fixture.settle();
    let arrow = fixture.by_label("Tracing presets").expect("the arrow part");
    fixture.click(&arrow).settle();
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the arrow opened the menu");
    assert_eq!(fired.get(), 0, "the arrow's click does not fire the command");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    let main = fixture.by_label("Trace").expect("the split button");
    fixture.click_at(Pos2::new(main.rect.left() + 4.0, main.rect.center().y)).settle();
    assert_eq!(fired.get(), 1, "the main part fires it");
}

/// A stacked split routes its icon to the action and both label lines and the chevron to its menu.
#[trial]
fn a_stacked_splits_icon_runs_its_action_and_its_label_and_chevron_open_the_menu() {
    let ran = Rc::new(Cell::new(0));
    let count = Rc::clone(&ran);
    let label = "Page\nNumber";
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Page number options")];
        if SplitButton::new(label, &entries)
            .icon(IconId::new("copy"))
            .arrangement(Arrangement::Stacked)
            .arrow_label("Number options")
            .show(ui)
            .activated
        {
            count.set(count.get() + 1);
        }
    });
    fixture.settle();
    let main = fixture.by_label("Page Number").expect("the stacked split").rect;
    let arrow = fixture.by_label("Number options").expect("the menu part").rect;
    let lines: Vec<_> = fixture.texts().iter().filter(|run| label.lines().any(|line| line == run.text.as_str())).map(|run| run.rect).collect();
    let first = lines.first().expect("the first label line");
    let last = lines.last().expect("the last label line");
    assert!(last.top() > first.top(), "the label has two separate lines");
    let icon = pos2(main.center().x, (main.top() + first.top()) / 2.0);
    let chevron = fixture
        .shape_bounds()
        .iter()
        .find(|shape| {
            arrow.contains_rect(**shape) && shape.left() > last.right() && shape.center().y >= last.top() && shape.center().y <= last.bottom()
        })
        .expect("the chevron is painted after the last label line")
        .center();
    fixture.click_at(icon).settle();
    assert!(ran.get() > 0, "a click on the icon runs the action");
    assert!(fixture.by_role(Role::MENU).is_empty(), "the icon does not open the menu");
    let after_icon = ran.get();
    for at in [first.center(), last.center(), chevron] {
        fixture.click_at(at).settle();
        assert!(!fixture.by_role(Role::MENU).is_empty(), "each label line and the chevron open the menu");
        assert_eq!(ran.get(), after_icon, "the menu part never runs the action");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
}

/// A split button's body that closes itself (a colour palette's swatch pick) closes the split's menu layer: before,
/// the close reached only the inline menu inside the layer, which stayed open around an empty body. Opened again, the
/// body shows its rows.
#[trial]
fn a_split_bodys_request_close_closes_the_menu_layer_and_it_opens_again_with_its_body() {
    let picked = Rc::new(Cell::new(0));
    let count = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let count = Rc::clone(&count);
        let _ = SplitButton::<u8>::body("Shading", move |ui, cx| {
            if craft_ui::contract::clicked(&Button::new("Red").show(ui).response) {
                count.set(count.get() + 1);
                cx.request_close();
            }
        })
        .arrow_label("Shading colours")
        .show(ui);
    });
    fixture.settle();
    let open_menu = |fixture: &mut Fixture| {
        let arrow = fixture.by_label("Shading colours").expect("the arrow part");
        fixture.click(&arrow).settle();
        assert!(!fixture.by_role(Role::MENU).is_empty(), "the arrow opened the menu");
    };
    open_menu(&mut fixture);
    let swatch = fixture.by_label("Red").expect("the body's swatch is shown");
    fixture.click(&swatch).settle();
    assert_eq!(picked.get(), 1, "the swatch ran once");
    assert!(fixture.by_role(Role::MENU).is_empty(), "the body's close closed the menu");
    // An arrow click on a layer left open around an empty body would only close it: the layer itself must have closed
    // for the click to open the menu with its body.
    open_menu(&mut fixture);
    assert!(fixture.by_label("Red").is_some(), "opened again, the menu shows its body");
}

/// An app icon with an accent part, named for this test.
const ACCENT_ICON_NAME: &str = "zz_item4_accent_icon";
static ACCENT_ICONS: craft_ui::primitives::AppIcons = craft_ui::primitives::AppIcons::new(
    "buttons-test-accent",
    None,
    &[(
        ACCENT_ICON_NAME,
        br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="10" height="18" fill="black"/><rect class="accent" x="15" y="3" width="6" height="18" fill="black"/></svg>"##,
    )],
);

/// The tints of the textured quads a button with the accent icon paints, in paint order, inside a stack of `surface`.
fn accent_icon_tints(surface: craft_ui::style::SurfaceKind) -> Vec<egui::Color32> {
    accent_icon_tints_in(None, surface)
}

/// As `accent_icon_tints`, with the stack of `surface` nested inside a stack of `outer`.
fn accent_icon_tints_in(outer: Option<craft_ui::style::SurfaceKind>, surface: craft_ui::style::SurfaceKind) -> Vec<egui::Color32> {
    craft_ui::primitives::register_app_icons(&ACCENT_ICONS);
    let mut fixture = Fixture::new(move |ui| {
        let inner = |ui: &mut egui::Ui| {
            let _ = craft_ui::layout_components::Stack::new().surface(surface).show(ui, |ui, _| {
                let _ = Button::new("Pen").icon(IconId::new(ACCENT_ICON_NAME)).variant(Variant::GHOST).show(ui);
            });
        };
        match outer {
            Some(outer) => {
                let _ = craft_ui::layout_components::Stack::new().surface(outer).show(ui, |ui, _| inner(ui));
            }
            None => inner(ui),
        }
    });
    fixture.settle();
    fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if shape.texture_id() != egui::TextureId::default() => Some(rect.fill),
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => mesh.vertices.first().map(|vertex| vertex.color),
            _ => None,
        })
        .collect()
}

/// An app icon on a brand or scrim surface paints its accent parts in the ink of accent fills, as its plain parts:
/// the accent colour would vanish on the brand fill. On a panel the accent parts keep their own colour.
#[trial]
fn an_icons_accent_parts_on_a_brand_surface_paint_in_the_icons_ink() {
    let brand = accent_icon_tints(craft_ui::style::SurfaceKind::Brand);
    let panel = accent_icon_tints(craft_ui::style::SurfaceKind::Panel);
    assert!(brand.len() >= 2 && panel.len() >= 2, "the icon paints an ink and an accent layer: {brand:?} {panel:?}");
    let (ink, accent) = (brand.len() - 2, brand.len() - 1);
    assert_eq!(brand[ink], brand[accent], "on the brand fill the accent parts read in the icon's ink: {brand:?}");
    let (ink, accent) = (panel.len() - 2, panel.len() - 1);
    assert_ne!(panel[ink], panel[accent], "on a panel the accent parts keep the accent colour: {panel:?}");
}

/// A panel nested inside a brand stack sets its own ink: the icon's accent parts keep the accent colour on it, not the
/// strong-fill ink of the rail around it.
#[trial]
fn an_icons_accent_parts_on_a_panel_inside_a_brand_surface_keep_the_accent_colour() {
    let tints = accent_icon_tints_in(Some(craft_ui::style::SurfaceKind::Brand), craft_ui::style::SurfaceKind::Panel);
    assert!(tints.len() >= 2, "the icon paints an ink and an accent layer: {tints:?}");
    let (ink, accent) = (tints.len() - 2, tints.len() - 1);
    assert_ne!(tints[ink], tints[accent], "on a panel inside a brand stack the accent parts keep the accent colour: {tints:?}");
}

/// What a button reported of its press in the first pass of one frame.
#[derive(Clone, Copy, Debug)]
struct Pressed {
    held: bool,
    gesture: Option<GesturePhase>,
    drag_delta: Vec2,
    wheel: Vec2,
}

/// Runs a button through idle frames, then one frame per step of `steps` (given the button's centre and a point far
/// off it), and returns what the first pass of each of those frames reported; a frame's input reaches only that pass.
/// `holds` makes it a button that holds the pointer.
fn pressed_per_frame(holds: bool, steps: impl FnOnce(Pos2, Pos2) -> Vec<Vec<Event>>) -> Vec<Pressed> {
    let (seen, rect) = (Cell::new(None::<Pressed>), Cell::new(Rect::NOTHING));
    let mut show = |ui: &mut Ui| {
        let button = Button::new("Hold");
        let out = (if holds { button.holds_pointer() } else { button }).show(ui);
        if ui.ctx().current_pass_index() == 0 {
            seen.set(Some(Pressed { held: out.held, gesture: out.gesture, drag_delta: out.drag_delta, wheel: out.wheel }));
        }
        rect.set(out.rect);
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let at = rect.get().center();
    let far = at + vec2(300.0, 300.0);
    steps(at, far)
        .into_iter()
        .filter_map(|events| {
            seen.set(None);
            frames.frame(events, &mut show);
            seen.get()
        })
        .collect()
}

/// A push button that is a drag source keeps its click: a click with no travel activates it and starts no session, and
/// a drag past the slop starts one session and activates nothing.
#[trial]
fn a_drag_source_push_button_clicks_and_drags() {
    let rect = Cell::new(Rect::NOTHING);
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = Button::new("Drums").drag_source(5_u32, craft_ui::contract::DragPreview::None).show(ui);
        rect.set(out.rect);
        seen.borrow_mut().push((out.clicks, out.drag_started(), craft_ui::runtime::drag::active::<u32>(ui.ctx()).map(|v| *v)));
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let at = rect.get().center();
    seen.borrow_mut().clear();
    for events in [vec![moved(at)], vec![press(at)], vec![release(at)], vec![]] {
        frames.frame(events, &mut show);
    }
    assert!(seen.borrow().iter().any(|(clicks, ..)| *clicks == 1), "a click activates the button: {:?}", seen.borrow());
    assert!(seen.borrow().iter().all(|(_, started, payload)| !started && payload.is_none()), "a click starts no session");
    seen.borrow_mut().clear();
    let far = at + vec2(60.0, 0.0);
    for events in [vec![moved(at)], vec![press(at)], vec![moved(far)]] {
        frames.frame(events, &mut show);
    }
    assert_eq!(seen.borrow().iter().filter(|(_, started, _)| *started).count(), 1, "a drag starts one session");
    assert!(seen.borrow().iter().any(|(_, _, payload)| *payload == Some(5)), "the session carries the payload");
    frames.frame(vec![release(far)], &mut show);
    frames.frame(vec![], &mut show);
    assert!(seen.borrow().iter().all(|(clicks, ..)| *clicks == 0), "a drag activates nothing: {:?}", seen.borrow());
}

/// `ButtonOutput::held` of each frame of `steps` for a button that does not hold the pointer.
fn held_per_frame(steps: impl FnOnce(Pos2, Pos2) -> Vec<Vec<Event>>) -> Vec<bool> {
    pressed_per_frame(false, steps).iter().map(|pressed| pressed.held).collect()
}

#[trial]
fn a_drag_source_button_starts_one_session_per_drag_and_a_click_starts_none() {
    let rect = Cell::new(Rect::NOTHING);
    let seen = RefCell::new(Vec::new());
    let mut show = |ui: &mut Ui| {
        let out = IconButton::new(IconId::new("copy")).label("Drag source").drag_source(17_u32, craft_ui::contract::DragPreview::None).show(ui);
        rect.set(out.rect);
        seen.borrow_mut().push((out.clicks, out.drag_started(), craft_ui::runtime::drag::active::<u32>(ui.ctx()).map(|v| *v)));
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise a second pass");
        }
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let at = rect.get().center();
    let far = at + vec2(60.0, 0.0);
    seen.borrow_mut().clear();
    for events in [
        vec![moved(at)],
        vec![press(at)],
        vec![release(at)],
        vec![key_press(Key::Enter, Modifiers::NONE)],
        vec![key_press(Key::Space, Modifiers::NONE)],
        vec![craft_ui::testing::pointer::secondary(at, true)],
        vec![moved(far)],
        vec![craft_ui::testing::pointer::secondary(far, false)],
    ] {
        frames.frame(events, &mut show);
    }
    assert!(seen.borrow().iter().all(|(clicks, started, payload)| *clicks == 0 && !started && payload.is_none()));
    for _ in 0..2 {
        seen.borrow_mut().clear();
        for events in [vec![moved(at)], vec![press(at)], vec![moved(far)]] {
            frames.frame(events, &mut show);
        }
        assert!(seen.borrow().iter().any(|(_, started, payload)| *started && *payload == Some(17)));
        assert_eq!(seen.borrow().iter().filter(|(_, started, _)| *started).count(), 1);
        frames.frame(vec![release(far)], &mut show);
        frames.frame(vec![], &mut show);
    }
}

#[trial]
fn a_held_button_reports_its_press_until_the_release_or_a_cancel() {
    assert_eq!(held_per_frame(|at, _| vec![vec![], vec![moved(at)]]), [false, false], "an idle button is not held");
    assert_eq!(held_per_frame(|at, _| vec![vec![moved(at)], vec![press(at)]]), [false, true], "a press holds it");
    assert_eq!(
        held_per_frame(|at, far| vec![vec![moved(at)], vec![press(at)], vec![moved(far)]]),
        [false, true, true],
        "the pointer leaving the button does not end the press"
    );
    assert_eq!(
        held_per_frame(|at, far| vec![vec![moved(at)], vec![press(at)], vec![moved(far)], vec![release(far)]]),
        [false, true, true, false],
        "the release ends it"
    );
    assert_eq!(
        held_per_frame(|at, _| vec![vec![moved(at)], vec![press(at)], vec![key_press(Key::Escape, Modifiers::NONE)]]),
        [false, true, false],
        "Escape cancels it"
    );
    assert_eq!(
        held_per_frame(|at, _| vec![vec![moved(at)], vec![press(at)], vec![window_blurred()]]),
        [false, true, false],
        "losing the window's focus cancels it"
    );
    let by_key = held_per_frame(|_, _| vec![vec![key_press(Key::Tab, Modifiers::NONE)], vec![key_press(Key::Space, Modifiers::NONE)], vec![]]);
    assert_eq!(by_key, [false, false, false], "a key activation never holds the button");

    // The press as a gesture, and the motion of a button that holds the pointer.
    let dragged = pressed_per_frame(true, |at, far| vec![vec![moved(at)], vec![press(at)], vec![moved(far)], vec![], vec![release(far)]]);
    let gestures: Vec<_> = dragged.iter().map(|pressed| pressed.gesture).collect();
    assert_eq!(
        gestures,
        [None, Some(GesturePhase::Begin), Some(GesturePhase::Update), Some(GesturePhase::Update), Some(GesturePhase::Commit)],
        "the press begins in its pass, runs while held and commits at the release"
    );
    let moving: Vec<_> = dragged.iter().map(|pressed| pressed.drag_delta != Vec2::ZERO).collect();
    assert_eq!(moving, [false, false, true, false, false], "a held button reports motion only in a pass the pointer moved in: {dragged:?}");
    assert!(dragged[2].drag_delta.x > 0.0 && dragged[2].drag_delta.y > 0.0, "the motion runs the way the pointer went: {dragged:?}");
    let plain = pressed_per_frame(false, |at, far| vec![vec![moved(at)], vec![press(at)], vec![moved(far)]]);
    assert!(plain.iter().all(|pressed| pressed.drag_delta == Vec2::ZERO), "a button that does not hold the pointer reports no motion: {plain:?}");
    for (cancel, how) in [(key_press(Key::Escape, Modifiers::NONE), "Escape"), (window_blurred(), "losing the window's focus")] {
        let cancelled = pressed_per_frame(true, |at, _| vec![vec![moved(at)], vec![press(at)], vec![cancel]]);
        assert_eq!(cancelled.last().and_then(|pressed| pressed.gesture), Some(GesturePhase::Cancel), "{how} cancels the gesture: {cancelled:?}");
    }

    // The wheel reaches a button that holds the pointer only while it is held, also once the pointer has left it.
    let turned = pressed_per_frame(true, |at, far| {
        vec![vec![moved(at)], vec![wheel(-40.0)], vec![press(at)], vec![wheel(-40.0)], vec![moved(far)], vec![wheel(-40.0)], vec![release(far)]]
    });
    let turning: Vec<_> = turned.iter().map(|pressed| pressed.wheel != Vec2::ZERO).collect();
    assert_eq!(turning, [false, false, false, true, false, true, false], "every wheel turn during the press reaches the held button: {turned:?}");
    let plain = pressed_per_frame(false, |at, _| vec![vec![moved(at)], vec![press(at)], vec![wheel(-40.0)]]);
    assert!(plain.iter().all(|pressed| pressed.wheel == Vec2::ZERO), "a button that does not hold the pointer takes no wheel: {plain:?}");
}

/// A pad takes the wheel only while it is held: at rest, a wheel turn over it scrolls what is around it.
#[trial]
fn the_wheel_over_an_idle_hold_pad_goes_to_what_is_around_it() {
    let around = Id::unique("around the pad");
    let (rect, scrolled) = (Cell::new(Rect::NOTHING), Cell::new(Vec2::ZERO));
    let mut show = |ui: &mut Ui| {
        let ctx = ui.ctx().clone();
        craft_ui::testing::wheel::register(&ctx, craft_behavior::WheelTaker::new(around, ui.max_rect()).vertical(true));
        if let Some(by) = craft_ui::testing::wheel::take(&ctx, around) {
            scrolled.set(scrolled.get() + by);
        }
        rect.set(Button::new("Move").holds_pointer().show(ui).rect);
    };
    let mut frames = Frames::new();
    frames.idle(3, &mut show);
    let at = rect.get().center();
    frames.frame(vec![moved(at)], &mut show);
    frames.frame(vec![wheel(-40.0)], &mut show);
    frames.idle(1, &mut show);
    assert!(scrolled.get().y < 0.0, "the region around the idle pad takes the wheel: {:?}", scrolled.get());
}

/// Alt+click is the suite's second action on a button, so a toggle reports the modifiers of the click that activated
/// it; a key activation without modifiers reports none.
#[trial]
fn an_alt_click_on_a_toggle_button_reports_alt_and_a_key_activation_reports_none() {
    let mut frames = Frames::new();
    let mut on = false;
    let rect = Rect::from_min_size(pos2(100.0, 100.0), vec2(120.0, 30.0));
    let mut frame = |events: Vec<Event>| {
        let seen = Cell::new(None);
        frames.frame(events, |ui| {
            let out = ToggleButton::new("Bold", Bind::bound(&mut on)).show_at(ui, rect);
            if ui.ctx().current_pass_index() == 0 {
                seen.set(Some((out.clicks, out.mods)));
            }
        });
        seen.get()
    };
    for _ in 0..3 {
        frame(vec![]);
    }
    let at = rect.center();
    let alt_button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
    frame(vec![moved(at)]);
    frame(vec![alt_button(true)]);
    let clicked = frame(vec![alt_button(false)]);
    assert!(clicked.is_some_and(|(clicks, mods)| clicks > 0 && mods.alt), "an Alt+click activates with Alt: {clicked:?}");

    frame(vec![key_press(Key::Tab, Modifiers::NONE)]);
    let keyed = frame(vec![key_press(Key::Space, Modifiers::NONE)]);
    assert_eq!(keyed, Some((1, Mods::NONE)), "Space activates once with no modifiers");
}

/// The catalog of the chord trial: one command with a default chord, one without.
fn catalog() -> AppCatalog {
    let bound =
        CommandDef::new(CommandRef::new("trial.bound"), "Bound", Scope::app()).with_default(Binding::parse("F7").expect("the trial's chord parses"));
    let plain = CommandDef::new(CommandRef::new("trial.plain"), "Plain", Scope::app());
    AppCatalog::new(vec![bound, plain], 1).expect("the trial's catalog is valid")
}

/// A command button of `command` with `chord` in a room `width` wide: the texts it painted, joined in paint order and
/// split to (text, elided), and the button's width.
fn command_shown(command: &str, chord: ButtonChord, width: f32) -> (Vec<(String, bool)>, f32) {
    let button_width = Cell::new(0.0);
    let mut show = |ui: &mut Ui| {
        let room = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 40.0));
        button_width.set(in_region(ui, room, |ui| Button::command(CommandRef::new(command)).chord(chord).show(ui).rect.width()));
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog()));
    frames.idle(3, &mut show);
    (frames.texts().iter().map(|text| (text.text.clone(), text.elided)).collect(), button_width.get())
}

/// The catalog of the display-only trial: `trial.mark` on J, whose keys the app runs itself with `own`.
fn mark_catalog(own: bool) -> AppCatalog {
    let mark =
        CommandDef::new(CommandRef::new("trial.mark"), "Mark", Scope::app()).with_default(Binding::parse("J").expect("the trial's chord parses"));
    let mark = if own { mark.with_dispatch(Dispatch::App) } else { mark };
    AppCatalog::new(vec![mark], 1).expect("the trial's catalog is valid")
}

/// A command button for `trial.mark` with its chord trailing in a wide room: the texts it painted, the commands the
/// board fired on a press of J, and whether egui's input still held that press, with the catalog marking the command as
/// the app's with `own`.
fn mark_shown_and_pressed(own: bool) -> (Vec<(String, bool)>, Vec<String>, bool) {
    let kept = Cell::new(false);
    let mut show = |ui: &mut Ui| {
        let room = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 40.0));
        in_region(ui, room, |ui| Button::command(CommandRef::new("trial.mark")).chord(ButtonChord::Trailing).show(ui));
        let pressed = ui.input(|input| input.key_pressed(Key::J));
        kept.set(kept.get() || pressed);
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(mark_catalog(own)));
    frames.idle(3, &mut show);
    frames.frame(vec![key_press(Key::J, Modifiers::NONE)], &mut show);
    let texts = frames.texts().iter().map(|text| (text.text.clone(), text.elided)).collect();
    let fired = take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect();
    frames.frame(vec![key_release(Key::J, Modifiers::NONE)], &mut show);
    (texts, fired, kept.get())
}

/// A command whose keys the app runs itself still shows its chord on a bound button, and a press of the key fires
/// nothing on the board: the key stays in egui's input, for the app's own key handling. A binding the keymap runs fires.
#[trial]
fn a_command_the_app_runs_itself_shows_its_chord_and_its_key_fires_nothing() {
    let (texts, fired, kept) = mark_shown_and_pressed(true);
    assert!(texts.iter().any(|(text, _)| text == "J"), "the chord shows on the button: {texts:?}");
    assert!(fired.is_empty(), "the board runs nothing for it: {fired:?}");
    assert!(kept, "the key stays in egui's input, which the app reads");

    let (texts, fired, _) = mark_shown_and_pressed(false);
    assert!(texts.iter().any(|(text, _)| text == "J"), "a bound command shows its chord too: {texts:?}");
    assert_eq!(fired, ["trial.mark"], "the same key fires the command when the keymap runs it");
    // This case's press stays in egui's input as the app's does: the key stage leaves every press a shortcut may match
    // to egui, and routing withdraws only a focused component's held ones. So `kept` separates the two cases not at
    // all; the fired list does.
}

#[trial]
fn a_command_button_shows_its_chord_until_the_room_is_short() {
    // PLAN: assumes a command button hugs its content in the room, so the width of the chordless button is a room that
    // fits the label and not the chord.
    let (wide, _) = command_shown("trial.bound", ButtonChord::Trailing, 400.0);
    let all: String = wide.iter().map(|(text, _)| text.as_str()).collect();
    let (label, chord) = (all.find("Bound"), all.find("F7"));
    assert!(label.is_some() && chord.is_some(), "the label and the chord show in a wide room: {wide:?}");
    assert!(label < chord, "the chord follows the label: {all:?}");

    let (_, label_width) = command_shown("trial.bound", ButtonChord::Hidden, 400.0);
    let (short, _) = command_shown("trial.bound", ButtonChord::Trailing, label_width);
    assert!(short.iter().all(|(text, _)| !text.contains("F7")), "a short room drops the chord: {short:?}");
    assert!(short.iter().any(|(text, elided)| text.contains("Bound") && !elided), "before it elides the label: {short:?}");

    let (plain_chord, _) = command_shown("trial.plain", ButtonChord::Trailing, 400.0);
    let (plain_hidden, _) = command_shown("trial.plain", ButtonChord::Hidden, 400.0);
    assert_eq!(plain_chord, plain_hidden, "a command with no chord shows none");
}

/// The command-search opener's chord part is named by the chord spoken, the name its `Kbd` face gives itself, not by
/// the command's label.
#[trial]
fn a_command_search_chord_part_is_named_by_its_chord_spoken() {
    // Not a Ctrl+Alt+F-key: Linux reserves those for its virtual consoles, so the keymap would drop the default and the
    // opener would show no chord.
    let find = CommandDef::new(CommandRef::new("demo.find"), "Find", Scope::app())
        .with_default(Binding::parse("Cmd+Alt+K").expect("the trial's chord parses"));
    let catalog = AppCatalog::new(vec![find], 1).expect("the trial's catalog is valid");
    let mut fixture = Fixture::new(|ui| {
        CommandSearch::new(CommandRef::new("demo.find"), "Search commands").show(ui);
    });
    fixture.os(Os::Linux).commands(CommandInput::new().catalog(catalog));
    fixture.settle();
    let opener = fixture.by_label("Search commands").expect("the opener is named by its placeholder");
    let chord = fixture.by_label("Ctrl+Alt+K").expect("a node is named by the opener's chord spoken");
    assert!(opener.rect.contains(chord.rect.center()), "the chord's node is the opener's chord part: {:?} in {:?}", chord.rect, opener.rect);
    assert!(fixture.by_label("Find").is_none(), "no node is named by the command's label");
}

/// A toggle button says whether it is pressed both ways: on is pressed and off is not pressed, bound to a value or
/// given a shared one (a mode of several objects), where a button with no toggle has no pressed state. Guards against
/// an off toggle reading as a plain button.
#[trial]
fn a_toggle_button_reports_pressed_on_and_off() {
    use craft_behavior::Mixed;
    use craft_ui::testing::access::NodeKey;
    for on in [true, false] {
        let ids = Rc::new(Cell::new((Id::NULL, Id::NULL, Id::NULL)));
        let seen = ids.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = on;
            let toggle = ToggleButton::new("Snap to grid", Bind::bound(&mut value)).show(ui).response.id;
            let shared = ToggleButton::new("Unite", Bind::given(Mixed::Same(on))).show(ui).response.id;
            seen.set((toggle, shared, Button::new("Save").show(ui).response.id));
        });
        fixture.settle();
        let (toggle, shared, plain) = ids.get();
        let tree = fixture.tree();
        assert_eq!(tree.toggled_of(NodeKey::of(toggle)), Some(Mixed::Same(on)), "a toggle that is {on}");
        assert_eq!(tree.toggled_of(NodeKey::of(shared)), Some(Mixed::Same(on)), "a toggle given {on}");
        assert_eq!(tree.toggled_of(NodeKey::of(plain)), None, "a plain button has no pressed state");
    }
}

/// An icon-only toggle button in a field with no label text (a dialog's custom row with an empty label), beside an egui
/// check box in an `egui::Grid`, keeps the name its own label gives it.
#[trial]
fn an_icon_only_toggle_in_a_field_without_label_text_keeps_its_name() {
    let mut fixture = Fixture::new(|ui| {
        craft_ui::form::Field::new("").show(ui, |ui, _| {
            egui::Grid::new("inks").num_columns(2).show(ui, |ui| {
                let mut print = true;
                ui.add(egui::Checkbox::without_text(&mut print));
                let _ = ToggleButton::new("Convert Cyan to process", Bind::given(false)).icon(IconId::new("eye")).icon_only().show(ui);
                ui.end_row();
            });
        });
    });
    fixture.settle();
    let toggle = fixture.by_label("Convert Cyan to process").expect("the toggle keeps its name");
    assert!(fixture.by_role(Role::BUTTON).iter().any(|button| button.node == toggle.node), "the named node is the toggle button");
}

/// A menu button given the row its menu picked reads as a combo box named by its label, with that row as its value; a
/// menu button without one stays a button with no value.
#[trial]
fn a_menu_button_with_a_choice_reads_as_a_combo_box_valued_by_it() {
    let mut fixture = Fixture::new(|ui| {
        let align = IconButton::new(IconId::new("align_edge_left")).label("Align To").popup(PopupKind::Menu).choice("Align to Artboard").show(ui);
        Menu::new("Align To").opened_by(&align.response, Trigger::Press).show(ui, |ui, _| {
            MenuItem::new("Align to Artboard").check(true).show(ui);
        });
        IconButton::new(IconId::new("more")).label("More").popup(PopupKind::Menu).show(ui);
    });
    fixture.settle();
    let align = fixture.by_label("Align To").expect("the choice button is in the access tree");
    let more = fixture.by_label("More").expect("the plain menu button is in the access tree");
    let tree = fixture.tree();
    assert_eq!(tree.role_of(align.node), Some(Role::COMBO_BOX), "a button with a choice is a combo box");
    assert_eq!(tree.value_of(align.node), Some("Align to Artboard"), "its value is the choice");
    assert_eq!(tree.expanded_of(align.node), Some(false), "its menu is closed");
    assert_eq!(tree.role_of(more.node), Some(Role::BUTTON), "a menu button without a choice stays a button");
    assert_eq!(tree.value_of(more.node), None, "and has no value");
    fixture.click_at(align.center()).settle();
    assert_eq!(fixture.tree().expanded_of(align.node), Some(true), "it reports its menu open");
}

/// The fill colours painted inside `within`.
fn fills_in(shapes: &[egui::Shape], within: Rect) -> Vec<egui::Color32> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && within.expand(2.0).contains_rect(rect.rect) => Some(rect.fill),
            _ => None,
        })
        .collect()
}

/// A toolbar can give each icon its own neutral face without changing the pitch or the on mark.
#[trial]
fn a_filled_icon_key_keeps_its_target_and_distinguishes_the_selected_key() {
    use craft_ui::buttons::{ActiveLook, FILLED};
    let paint = |variant, selected| {
        let mut frames = Frames::new();
        let rect = Cell::new(Rect::NOTHING);
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ActiveLook::Solid);
                },
                |ui| {
                    let out = IconButton::new(IconId::new("play")).label("Play").variant(variant).selected(selected).show(ui);
                    rect.set(out.response.rect);
                },
            );
        };
        let _ = frames.frame_shapes(&mut show);
        let shapes = frames.frame_shapes(&mut show);
        (rect.get(), fills_in(&shapes, rect.get()))
    };
    let (ghost, bare) = paint(Variant::GHOST, false);
    let (button, off) = paint(FILLED, false);
    let (active, on) = paint(FILLED, true);
    assert_eq!(ghost, button);
    assert_eq!(active, button);
    assert!(!off.is_empty() && off != bare, "a resting key keeps its own face");
    assert_ne!(off, on, "the on colour still marks the selected key");
}

/// An app's labelled toggles may show on in their own look (`TextToggleLook`) while its icon toggles keep the scope's
/// `ActiveLook`: in one panel, the labelled toggle's on plate follows the value and the icon toggle's does not.
#[trial]
fn a_labelled_toggle_takes_its_own_on_look_while_an_icon_toggle_keeps_the_scopes() {
    let paint = |own: Option<TextToggleLook>| {
        let mut frames = Frames::new();
        let rects = RefCell::new((Rect::NOTHING, Rect::NOTHING));
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(craft_ui::buttons::ActiveLook::Pressed);
                    if let Some(own) = own {
                        overrides.values.set(own);
                    }
                },
                |ui| {
                    let icon = ToggleButton::new("Bold", Bind::given(true)).icon(IconId::new("text_bold")).icon_only().id_salt("icon").show(ui);
                    let text = ToggleButton::new("Left", Bind::given(true)).id_salt("text").show(ui);
                    *rects.borrow_mut() = (icon.response.rect, text.response.rect);
                },
            );
        };
        let _ = frames.frame_shapes(&mut show);
        let shapes = frames.frame_shapes(&mut show);
        let (icon, text) = *rects.borrow();
        (fills_in(&shapes, icon), fills_in(&shapes, text))
    };
    let (icon_shared, text_shared) = paint(None);
    let (icon_own, text_own) = paint(Some(TextToggleLook::new(craft_ui::buttons::ActiveLook::Solid)));
    assert!(!text_own.is_empty() && !icon_own.is_empty(), "both toggles paint an on plate");
    assert_ne!(text_own, text_shared, "the labelled toggle shows on in its own look");
    assert_eq!(icon_own, icon_shared, "the icon toggle keeps the scope's on look");
}

/// A segment that shows its label is a labelled toggle: picked, it wears the app's `TextToggleLook` where the app names
/// one, while a segment that shows an icon keeps the scope's `ActiveLook` (FilmCraft's caption Align and Position).
#[trial]
fn a_picked_text_segment_takes_the_labelled_toggle_look_while_an_icon_segment_keeps_the_scopes() {
    use craft_ui::choice::Segmented;
    use craft_ui::contract::Entry;
    let paint = |own: Option<TextToggleLook>| {
        let mut frames = Frames::new();
        let rects = RefCell::new((Rect::NOTHING, Rect::NOTHING));
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(craft_ui::buttons::ActiveLook::Pressed);
                    if let Some(own) = own {
                        overrides.values.set(own);
                    }
                },
                |ui| {
                    let texts = [Entry::new(0u8, "L"), Entry::new(1u8, "C")];
                    let icons = [Entry::new(0u8, "Bold").icon(IconId::new("text_bold")), Entry::new(1u8, "Italic").icon(IconId::new("text_italic"))];
                    let text = Segmented::new("Align", Bind::given(0u8), &texts).show(ui);
                    let icon = Segmented::new("Style", Bind::given(0u8), &icons).show(ui);
                    *rects.borrow_mut() = (icon.response.rect, text.response.rect);
                },
            );
        };
        let _ = frames.frame_shapes(&mut show);
        let shapes = frames.frame_shapes(&mut show);
        let (icon, text) = *rects.borrow();
        (fills_in(&shapes, icon), fills_in(&shapes, text))
    };
    let (icon_shared, text_shared) = paint(None);
    let (icon_own, text_own) = paint(Some(TextToggleLook::new(craft_ui::buttons::ActiveLook::Solid)));
    assert!(!text_own.is_empty() && !icon_own.is_empty(), "both strips paint their picked segment");
    assert_ne!(text_own, text_shared, "the picked text segment wears the labelled toggle look");
    assert_eq!(icon_own, icon_shared, "the picked icon segment keeps the scope's on look");
}

/// An app whose labelled toggles are flat while off (`TextToggleLook::flat`): an off labelled toggle paints no plate or
/// edge, where a secondary one paints its face, and an on one keeps its on plate.
#[trial]
fn a_flat_labelled_toggle_paints_no_face_while_off_and_its_plate_while_on() {
    let paint = |look: TextToggleLook, on: bool| {
        let mut frames = Frames::new();
        let rect = RefCell::new(Rect::NOTHING);
        let mut show = |ui: &mut Ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| *rect.borrow_mut() = ToggleButton::new("Solo", Bind::given(on)).show(ui).response.rect,
            );
        };
        let _ = frames.frame_shapes(&mut show);
        let shapes = frames.frame_shapes(&mut show);
        let within = rect.borrow().expand(2.0);
        shapes
            .iter()
            .filter(|shape| match shape {
                egui::Shape::Rect(r) => within.contains_rect(r.rect) && (r.fill.a() > 0 || (r.stroke.width > 0.0 && r.stroke.color.a() > 0)),
                _ => false,
            })
            .count()
    };
    let solid = TextToggleLook::new(craft_ui::buttons::ActiveLook::Solid);
    assert!(paint(solid, false) > 0, "a secondary labelled toggle paints its face while off");
    assert_eq!(paint(solid.flat(), false), 0, "a flat one paints its label alone while off");
    assert!(paint(solid.flat(), true) > 0, "a flat one paints its on plate while on");
}

/// A filled off tile stays visible without boxing each label. Selection must still read separately.
#[trial]
fn a_filled_text_toggle_uses_its_face_for_separation_and_preserves_the_on_colour() {
    let toggle = std::any::type_name::<ToggleButton<'static>>();
    let paint = |look| {
        let (surface, _) = seen(toggle, "Snap", move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    let _ = ToggleButton::new("Snap", Bind::given(false)).show(ui);
                },
            );
        });
        surface.expect("a toggle face")
    };
    let look = TextToggleLook::new(craft_ui::buttons::ActiveLook::Solid);
    let (outline, filled) = (paint(look), paint(look.filled()));
    assert_ne!(outline.fill.off.rest, filled.fill.off.rest);
    assert_eq!(outline.fill.on, filled.fill.on);
    assert_ne!(filled.fill.off.rest, filled.fill.on.expect("selected face").rest);
    assert!(filled.border.as_ref().is_none_or(|edge| edge.off.rest.egui().a() == 0));
}

// A prominent picker value uses the requested type for the button's measure and its painted face.
#[trial]
fn a_picker_buttons_prominent_value_measures_and_paints_at_its_own_size() {
    use craft_ui::buttons::ButtonFrame;
    use craft_ui::primitives::HAlign;
    use craft_ui::style::TypeRole;
    let measure = |prominent| {
        let mut fixture = Fixture::new(move |ui| {
            let button = Button::new("Current selection").frame(ButtonFrame::Dropdown).align(HAlign::End);
            let button = if prominent { button.text_role(TypeRole::Heading) } else { button };
            button.show(ui);
        });
        fixture.settle();
        let Some(button) = fixture.by_label("Current selection") else { panic!("the button keeps its name") };
        let Some(run) = fixture.texts().iter().find(|run| run.text == "Current selection") else { panic!("the complete value is painted") };
        (button.rect.width(), run.rect.width())
    };
    let (width, painted) = measure(false);
    let (larger, text) = measure(true);
    assert!(larger > width && text > painted, "the face and the text grow together");
}

/// The colour the first vertex of the text run `label` is painted in.
fn label_ink(shapes: &[egui::Shape], label: &str) -> Option<egui::Color32> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Vec(inner) => label_ink(inner, label),
        egui::Shape::Text(text) if text.galley.job.text == label => {
            text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next()
        }
        _ => None,
    })
}

/// A button in the muted text ink (a bypassed effect's slot) reads apart from a normal button and from a disabled
/// one, in a dark and a light theme, keeps that ink under the pointer, and still activates.
#[trial]
fn a_muted_ink_button_reads_set_aside_and_still_activates() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::buttons::{ButtonFrame, PushButtonLook};
    use craft_ui::style::TextInk;
    // A ghost face, and an effect slot's dropdown box in an app whose push buttons are filled (FilmCraft).
    for (mode, slot) in [(Mode::Dark, false), (Mode::Light, false), (Mode::Dark, true), (Mode::Light, true)] {
        let at = Rc::new(Cell::new(Id::NULL));
        let clicks = Rc::new(Cell::new(0));
        let (seen, counted) = (Rc::clone(&at), Rc::clone(&clicks));
        let mut fixture = Fixture::new(move |ui| {
            let face = |label: &'static str| {
                if slot { Button::new(label).frame(ButtonFrame::Dropdown) } else { Button::new(label).variant(Variant::GHOST) }
            };
            with_env(
                ui,
                |overrides| {
                    if slot {
                        overrides.values.set(PushButtonLook::Filled);
                    }
                },
                |ui| {
                    face("Reverb").show(ui);
                    let muted = face("Delay").ink(TextInk::Muted).show(ui);
                    face("Chorus").enabled(false).show(ui);
                    seen.set(muted.response.id);
                    if muted.clicked() {
                        counted.set(counted.get() + 1);
                    }
                },
            );
        });
        fixture.theme(mode, Contrast::Standard).settle();
        let shapes = fixture.frame_shapes();
        let ink = |label| label_ink(&shapes, label).expect("the label is painted");
        let (normal, muted, disabled) = (ink("Reverb"), ink("Delay"), ink("Chorus"));
        assert_ne!(muted, normal, "{mode:?}: the muted label reads apart from a normal one");
        assert_ne!(muted, disabled, "{mode:?}: the muted label is not the disabled ink");

        let rect = fixture.node_of(at.get()).expect("the muted button is in the access tree").rect;
        fixture.frame(vec![moved(rect.center())]).settle();
        let hovered = label_ink(&fixture.frame_shapes(), "Delay").expect("the label is painted");
        assert_ne!(hovered, normal, "{mode:?}: under the pointer the muted label keeps its ink");
        fixture.click_at(rect.center());
        assert!(clicks.get() > 0, "{mode:?}: a muted button still activates");
    }
}

/// A header's quick action (`GlyphRole::Header`) draws its glyph at the icon size, not a control's glyph size, on a
/// square of that glyph with a control's padding round it, a tight gap wider so neighbours an item gap apart stand 38
/// points apart, as FilmCraft's header did.
#[trial]
fn a_header_icon_button_draws_the_icon_size_on_a_padded_square() {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING, 0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32)));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let tokens = Env::of(ui).tokens.tokens().clone();
        let plain = IconButton::new(IconId::new("search")).label("Plain").show(ui).rect;
        let header = IconButton::new(IconId::new("search")).label("Header").glyphs(craft_ui::style::GlyphRole::Header).show(ui).rect;
        held.set((plain, header, tokens.size.icon.md, tokens.space.pad.control, tokens.size.icon.glyph_md, tokens.space.gap.tight));
    });
    fixture.room(vec2(400.0, 200.0)).settle();
    let (plain, header, icon, pad, glyph, tight) = seen.get();
    let sides: Vec<f32> = fixture
        .styles_of(std::any::type_name::<IconButton<'static>>())
        .iter()
        .flat_map(|seen| seen.looks.icons.iter().map(|icon| icon.side))
        .collect();
    assert!(sides.iter().any(|side| (side - icon).abs() <= 0.01), "the header button's glyph is the icon size {icon}: {sides:?}");
    assert!(icon > glyph, "the icon size is larger than a control's glyph: {icon} vs {glyph}");
    let side = icon + 2.0 * pad;
    assert!(
        (header.width() - side - tight).abs() <= 0.5 && (header.height() - side).abs() <= 0.5,
        "the header button is {side} high and a tight gap wider: {header:?}"
    );
    assert!(plain.width() > 0.0, "the plain button shows beside it: {plain:?}");
}

/// The rect of a button labelled "Export" shown in `place`.
fn placed_button(place: ControlPlace) -> Rect {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(place);
            },
            |ui| Button::new("Export").show(ui),
        );
    });
    fixture.settle();
    fixture.by_label("Export").expect("the button").rect
}

/// A page's commit button (`ControlPlace::PageCommit`, FilmCraft's Export page) stands a control and the control pad
/// high and wider than a standard button; elsewhere a button keeps its standard size.
#[trial]
fn a_page_commit_button_is_taller_than_a_standard_one() {
    let standard = placed_button(ControlPlace::Standard);
    let commit = placed_button(ControlPlace::PageCommit);
    assert!(commit.height() >= standard.height() + 4.0, "taller: {commit:?} against {standard:?}");
    assert!(commit.width() >= standard.width(), "no narrower: {commit:?} against {standard:?}");
}

/// A read-out button reports the figure it shows as its node's value (`Button::value`), as a read-out field does, so a
/// script reading a mixer strip's peak finds the level on the button it clicks to reset it; a plain button reports none.
/// Guards against a button that could carry no value (L-223).
#[trial]
fn a_read_out_button_reports_its_value() {
    let mut fixture = Fixture::new(|ui| {
        let _ = Button::new("Peak").value("-3.0 dB").automation_key("peak").show(ui);
        let _ = Button::new("Reset").automation_key("reset").show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    let node = |key: &str| *tree.find_key(key).first().unwrap_or_else(|| panic!("{key} is shown"));
    assert_eq!(tree.role_of(node("peak")), Some(Role::BUTTON), "the read-out stays a button");
    assert_eq!(tree.value_of(node("peak")), Some("-3.0 dB"), "the read-out reports its figure");
    assert_eq!(tree.value_of(node("reset")), None, "a plain button reports no value");
}

/// A tinted button's source colour is a separate mark. Its selection stays visible over the tint
/// while leaving the hit target and the label alone in either direction.
#[trial]
fn a_tinted_button_keeps_its_leading_stripe_and_selected_edge() {
    use craft_i18n::Direction;
    use craft_theme::Rgba;
    use craft_ui::style::DataColor;
    use egui::{Color32, Shape};

    let stripe = Color32::from_rgb(221, 157, 71);
    let tint = Color32::from_rgb(84, 56, 42);
    for direction in [Direction::Ltr, Direction::Rtl] {
        let shown = |selected: bool| {
            let mut fixture = Fixture::new(move |ui| {
                Button::new("Bass").tint(Rgba::rgb(84, 56, 42)).stripe(DataColor::new(stripe)).selected(selected).show(ui);
            });
            fixture.direction(direction).settle();
            let shapes = fixture.frame_shapes();
            let mark = shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Rect(r) if r.fill == stripe => Some(r.rect),
                    _ => None,
                })
                .expect("the colour stripe");
            let label = shapes
                .iter()
                .find_map(|shape| match shape {
                    Shape::Text(t) if t.galley.text() == "Bass" => Some(t.visual_bounding_rect()),
                    _ => None,
                })
                .expect("the channel label");
            let (at, face) = shapes
                .iter()
                .enumerate()
                .find_map(|(at, shape)| match shape {
                    Shape::Rect(r) if r.fill == tint => Some((at, r.rect)),
                    _ => None,
                })
                .expect("the tint");
            assert!(face.contains_rect(mark) && mark.height() > mark.width());
            assert!(if direction == Direction::Ltr { mark.right() <= label.left() } else { mark.left() >= label.right() });
            let outlined = shapes
                .iter()
                .skip(at + 1)
                .any(|shape| matches!(shape, Shape::Rect(r) if r.rect == face && r.stroke.width > 0.0 && r.stroke.color.a() > 0));
            assert_eq!(outlined, selected);
            (face, mark, label)
        };
        assert_eq!(shown(false), shown(true));
    }
}

#[trial]
fn profile_split_button_waits_for_dwell_on_each_half() {
    use craft_ui::runtime::motion::{ControlMotion, Transition};
    const CURVE: Transition = Transition::new(100, [20, 0, 80, 100]);
    static PROFILE: ControlMotion = ControlMotion::new(CURVE, CURVE).with_delays(300, 300);
    for arrow in [false, true] {
        let mut root = craft_ui::runtime::env::RootEnv::default().motion(craft_behavior::MotionMode::Full);
        root.control_motion = Some(&PROFILE);
        let mut fixture = Fixture::new(|ui| {
            let _ = SplitButton::new("Export", &[Entry::new(0_u8, "PNG")]).show(ui);
        });
        fixture.root(root).settle();
        let rect = fixture.by_label("Export").expect("split button").rect;
        let at = if arrow { rect.right_center() - vec2(6.0, 0.0) } else { rect.left_center() + vec2(6.0, 0.0) };
        let fills = |shapes: Vec<egui::Shape>| {
            shapes
                .into_iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(r) if r.rect.contains(at) && r.rect.width() < rect.width() - 2.0 && r.fill.a() > 0 => Some(r.fill),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let rest = fills(fixture.frame_shapes());
        fixture.frame(vec![moved(at)]).advance(0.1);
        assert_eq!(fills(fixture.frame_shapes()), rest, "hover flashed before dwell, arrow={arrow}");
        fixture.advance(0.5);
        assert_ne!(fills(fixture.frame_shapes()), rest, "hover did not appear, arrow={arrow}");
    }
}
