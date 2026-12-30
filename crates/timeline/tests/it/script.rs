//! The lined script through its input: the one geometry its rows, candles, marks and thumbnails share, the margin
//! drag, select on press, drags held while the rows shrink, the take scroll and the Alt lasso.

use std::cell::RefCell;
use std::rc::Rc;

use craft_timeline::ui::{
    LinedScript, ScriptEditor, ScriptEvent, ScriptField, ScriptMarkInfo, ScriptRowInfo, ScriptSelection, ScriptSetupInfo, ScriptTakeInfo, ScriptView,
};
use craft_ui::contract::{Bind, CommandSet, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::testing::access::Declared;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Modifiers, Pos2, Rect, Vec2, pos2, vec2};

/// A row that wraps in every room the trials use.
const LONG: &str = "The rain does not let up all night; she keeps the lamp lit by the window and counts the cars that pass \
                    below until the street goes quiet and the last bus turns the corner at the end of the road.";

/// What a trial keeps between passes, shared with its fixture.
type Shared<T> = Rc<RefCell<T>>;

struct Take {
    id: u64,
    first: usize,
    last: usize,
    marks: Vec<ScriptMarkInfo>,
    timing: bool,
}

struct Setup {
    id: u64,
    anchor: usize,
    takes: Vec<Take>,
    x: Option<f32>,
    lane: Option<usize>,
}

/// An editor the caller keeps open over a row's text: the row, the text and whether it asks for the focus, which it
/// does until a pass shows it.
struct Edit {
    row: usize,
    text: String,
    focus: bool,
}

/// The caller's document: rows (text and page label), setups, the selected rows, the view, the take scroll, the
/// selected take and an open editor.
#[derive(Default)]
struct Doc {
    rows: Vec<(&'static str, Option<&'static str>)>,
    setups: Vec<Setup>,
    selected: Option<(usize, usize)>,
    view: ScriptView,
    take_scroll: f32,
    take: Option<u64>,
    edit: Option<Edit>,
    /// The script takes no edits.
    read_only: bool,
    /// The rows' scroll, when the caller binds it.
    rows_scroll: Option<f32>,
}

impl Doc {
    fn of(rows: &[&'static str]) -> Doc {
        Doc { rows: rows.iter().map(|text| (*text, None)).collect(), ..Doc::default() }
    }

    fn setup(mut self, id: u64, anchor: usize, takes: Vec<Take>) -> Doc {
        self.setups.push(Setup { id, anchor, takes, x: None, lane: None });
        self
    }

    /// The last setup stands in `lane`, at the stored share `x` of the width when given.
    fn placed(mut self, lane: usize, x: Option<f32>) -> Doc {
        if let Some(setup) = self.setups.last_mut() {
            (setup.lane, setup.x) = (Some(lane), x);
        }
        self
    }
}

fn take(id: u64, first: usize, last: usize, marks: &[(u64, usize)]) -> Take {
    Take { id, first, last, marks: marks.iter().map(|(mark, row)| ScriptMarkInfo::new(*mark, *row)).collect(), timing: false }
}

/// The caller's id of row `at`, which the row keys carry.
fn row_id(at: usize) -> u64 {
    100 + at as u64
}

/// A host's command scoped around the script, bound to an arrow the script does not act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "host", scope = "trial.script")]
#[non_exhaustive]
pub enum HostCommand {
    #[command(label = "Step Forward", default = "Shift+Right")]
    StepForward,
}

/// A script keyed `script` over `doc` in a room `room`: every frame runs a second pass with no input, the events of
/// every pass are kept, and a `Margins` event is applied to the view as the host does.
fn script(doc: Doc, room: Vec2) -> (Fixture, Shared<Doc>, Shared<Vec<ScriptEvent>>) {
    host(doc, room, None)
}

/// `script`, inside a stack whose command scope runs `HostCommand`, counting its runs in `runs` when given.
fn host(doc: Doc, room: Vec2, runs: Option<Shared<usize>>) -> (Fixture, Shared<Doc>, Shared<Vec<ScriptEvent>>) {
    let doc = Rc::new(RefCell::new(doc));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (doc.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a second pass applies only its own input");
        }
        match &runs {
            Some(runs) => {
                let room = ui.max_rect();
                Stack::new().sizing(Sizing::Fill).command_scope(<HostCommand as CommandSet>::SCOPE).show_at(ui, room, |ui, cx| {
                    while cx.take_command::<HostCommand>().is_some() {
                        *runs.borrow_mut() += 1;
                    }
                    show(ui, &mut shown.borrow_mut(), &seen);
                });
            }
            None => show(ui, &mut shown.borrow_mut(), &seen),
        }
    });
    fixture.room(room);
    fixture.settle();
    (fixture, doc, events)
}

/// One pass of the script over `doc`, as the host shows it.
fn show(ui: &mut egui::Ui, doc: &mut Doc, seen: &Shared<Vec<ScriptEvent>>) {
    let mut take_scroll = doc.take_scroll;
    let (reported, edited) = {
        let rows: Vec<ScriptRowInfo<'_>> =
            doc.rows.iter().enumerate().map(|(at, (text, page))| ScriptRowInfo::new(row_id(at), text).page(*page)).collect();
        let setups: Vec<ScriptSetupInfo<'_>> = doc
            .setups
            .iter()
            .map(|setup| {
                let takes = setup
                    .takes
                    .iter()
                    .map(|take| ScriptTakeInfo::new(take.id, take.first, take.last, take.id.to_string()).marks(&take.marks).timing(take.timing));
                let info = ScriptSetupInfo::new(setup.id, setup.anchor, takes.collect()).caption(format!("Setup {}", setup.id)).x(setup.x);
                match setup.lane {
                    Some(lane) => info.lane(lane),
                    None => info,
                }
            })
            .collect();
        let selection = ScriptSelection::default().rows(doc.selected).take(doc.take);
        let editor = doc.edit.as_mut().map(|edit| ScriptEditor::new(edit.row, ScriptField::Text, Bind::bound(&mut edit.text)).focus(edit.focus));
        let rows_scroll = match &mut doc.rows_scroll {
            Some(scroll) => Bind::bound(scroll),
            None => Bind::kept().reset(0.0),
        };
        let out = LinedScript::new("Script", &rows, &setups, &selection, Bind::bound(&mut take_scroll))
            .rows_scroll(rows_scroll)
            .view(doc.view)
            .editor(editor)
            .automation_key("script")
            .read_only(doc.read_only)
            .show(ui);
        (out.events, out.editor.is_some())
    };
    if edited && let Some(edit) = &mut doc.edit {
        edit.focus = false;
    }
    doc.take_scroll = take_scroll;
    for event in &reported {
        if let ScriptEvent::Margins(margins) = event {
            doc.view = doc.view.margins(*margins);
        }
    }
    seen.borrow_mut().extend(reported);
}

/// The bounds of the node keyed `key`, when the latest tree has it.
fn rect(fixture: &Fixture, key: &str) -> Option<Rect> {
    let tree = fixture.tree();
    let node = *tree.find_key(key).first()?;
    tree.bounds_of(node)
}

/// The bounds of the node keyed `key`, which the trial needs.
fn must(fixture: &Fixture, key: &str) -> Rect {
    rect(fixture, key).unwrap_or_else(|| panic!("{key} has a node with bounds"))
}

/// The node keyed `key` as a target pressed at `at`.
fn target_at(fixture: &Fixture, key: &str, at: Pos2) -> Target {
    let node = *fixture.tree().find_key(key).first().unwrap_or_else(|| panic!("{key} has a node"));
    Target { node, rect: Rect::from_center_size(at, Vec2::ZERO) }
}

fn has(fixture: &Fixture, key: &str) -> bool {
    !fixture.tree().find_key(key).is_empty()
}

/// How many candle segments of `take` have a node.
fn candles(fixture: &Fixture, take: u64) -> usize {
    let tree = fixture.tree();
    let prefix = format!("script.take.{take}.line.");
    tree.keys().into_iter().filter(|node| tree.key_of(*node).is_some_and(|key| key.starts_with(&prefix))).count()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.5
}

fn same_rect(a: Rect, b: Rect) -> bool {
    near(a.left(), b.left()) && near(a.right(), b.right()) && near(a.top(), b.top()) && near(a.bottom(), b.bottom())
}

/// Parts, paint and a host's drop target share one geometry: in a take over a wrapped first row, a take of one row and
/// a take under leading blank rows, each candle segment spans its row, the ends sit on the coverage's ends, the take
/// number hangs between its thumbnail and its first row, and a mark is centred on its candle and its row.
#[trial]
fn rows_candles_and_marks_share_one_row_geometry() {
    struct Shape {
        doc: Doc,
        setup: u64,
        take: u64,
        rows: (usize, usize),
        mark: (u64, usize),
    }
    let shapes = [
        Shape {
            doc: Doc::of(&[LONG, "Short.", "Another."]).setup(1, 0, vec![take(1, 0, 1, &[(50, 0)])]),
            setup: 1,
            take: 1,
            rows: (0, 1),
            mark: (50, 0),
        },
        Shape {
            doc: Doc::of(&["One.", "Two.", "Three."]).setup(2, 1, vec![take(2, 1, 1, &[(51, 1)])]),
            setup: 2,
            take: 2,
            rows: (1, 1),
            mark: (51, 1),
        },
        Shape {
            doc: Doc::of(&["", "", "", "INT. HOUSE - DAY", "She waits."]).setup(3, 3, vec![take(3, 3, 4, &[(52, 4)])]),
            setup: 3,
            take: 3,
            rows: (3, 4),
            mark: (52, 4),
        },
    ];
    for (shape, Shape { doc, setup, take, rows: (first, last), mark: (mark, mark_row) }) in shapes.into_iter().enumerate() {
        let (fixture, _, _) = script(doc, vec2(900.0, 500.0));
        let line = |row: usize| must(&fixture, &format!("script.line.{}", row_id(row)));
        let candle = |row: usize| must(&fixture, &format!("script.take.{take}.line.{}", row_id(row)));
        for row in first..=last {
            let (segment, line) = (candle(row), line(row));
            assert!(near(segment.top(), line.top()) && near(segment.height(), line.height()), "shape {shape}: the candle at row {row} spans the row");
        }
        let top = must(&fixture, &format!("script.take.{take}.topHandle"));
        let bottom = must(&fixture, &format!("script.take.{take}.bottomHandle"));
        assert!(near(top.center().y, line(first).top()), "shape {shape}: the top handle sits on the first row's top");
        assert!(near(bottom.center().y, line(last).bottom()), "shape {shape}: the bottom handle sits on the last row's bottom");
        let number = must(&fixture, &format!("script.take.{take}.metadata"));
        let thumbnail = must(&fixture, &format!("script.slate.{setup}.thumbnail"));
        assert!(number.top() >= thumbnail.bottom() - 0.5, "shape {shape}: the take number lies below its thumbnail");
        assert!(number.bottom() <= line(first).top() + 0.5, "shape {shape}: the take number lies above the first row");
        let marked = must(&fixture, &format!("script.mark.{mark}"));
        assert!(near(marked.center().y, line(mark_row).center().y), "shape {shape}: the mark is centred on its row");
        assert!(near(marked.center().x, candle(mark_row).center().x), "shape {shape}: the mark is centred on its candle");
        if shape == 0 {
            assert!(line(0).height() > line(1).height(), "the long first row wraps, so its candle is taller than a one-line row's");
        }
    }
}

/// A setup in a lane stands beside the text column whatever setups come before it: lanes 0 and 1 lie right of the
/// text, side by side and apart, lane 0 nearer the text, a setup in the same lane further down stands over the first,
/// and a stored centre still wins over the lane.
#[trial]
fn setups_in_lanes_stand_beside_the_text_and_a_stored_x_wins() {
    let doc = Doc::of(&["One.", "Two.", "Three.", "Four.", "Five.", "Six."])
        .setup(1, 0, vec![take(1, 0, 1, &[])])
        .placed(0, None)
        .setup(2, 2, vec![take(2, 2, 3, &[])])
        .placed(1, None)
        .setup(3, 4, vec![take(3, 4, 5, &[])])
        .placed(0, None);
    let (fixture, _, _) = script(doc, vec2(900.0, 500.0));
    let thumbnail = |setup: u64| must(&fixture, &format!("script.slate.{setup}.thumbnail"));
    let wrap = must(&fixture, "script.margin.right").center().x;
    let (first, second, third) = (thumbnail(1), thumbnail(2), thumbnail(3));
    assert!(first.left() > wrap, "lane 0 stands right of the text column's edge");
    assert!(second.left() > first.right(), "lane 1 stands right of lane 0, apart from it");
    assert!(near(third.center().x, first.center().x), "a later setup in lane 0 stands in lane 0, not after the setups before it");

    let stored = Doc::of(&["One.", "Two.", "Three."]).setup(1, 0, vec![take(1, 0, 1, &[])]).placed(0, Some(0.05));
    let (fixture, _, _) = script(stored, vec2(900.0, 500.0));
    let placed = must(&fixture, "script.slate.1.thumbnail");
    assert!(placed.right() < first.left(), "a stored centre near the left edge wins over lane 0");
}

/// The setups are placed from the wrap margin the room gives, never the live one: a wrap-margin drag moves the page
/// label with it and reflows the text, and every thumbnail and candle stays where it was. A click on the margin's
/// caret with no drag changes nothing.
#[trial]
fn moving_a_margin_reflows_text_but_never_moves_setups() {
    let mut doc = Doc::of(&["One.", "Two.", LONG]).setup(1, 0, vec![take(1, 0, 1, &[])]);
    doc.rows[0].1 = Some("1");
    let (mut fixture, doc, events) = script(doc, vec2(900.0, 500.0));
    let keys = ["script.slate.1.thumbnail".to_owned(), format!("script.take.1.line.{}", row_id(0)), format!("script.take.1.line.{}", row_id(1))];
    let placed: Vec<Rect> = keys.iter().map(|key| must(&fixture, key)).collect();
    let page = must(&fixture, &format!("script.page.{}", row_id(0)));
    let long = must(&fixture, &format!("script.line.{}", row_id(2)));
    let caret = must(&fixture, "script.margin.right");

    fixture.click_at(caret.center()).settle();
    assert!(!events.borrow().iter().any(|event| matches!(event, ScriptEvent::Margins(_))), "a click with no drag moves no margin");

    fixture.drag_at(caret.center(), vec2(-120.0, 0.0)).settle();
    assert!(doc.borrow().view.margins.wrap.is_some(), "the drag's release reported the wrap margin");
    assert!(must(&fixture, &format!("script.page.{}", row_id(0))).left() < page.left(), "the page label moves with the wrap margin");
    assert!(must(&fixture, &format!("script.line.{}", row_id(2))).height() > long.height(), "a narrower text column makes a long row taller");
    for (key, before) in keys.iter().zip(placed) {
        assert!(same_rect(must(&fixture, key), before), "{key} stays where it was");
    }
}

/// A Shift press on a wrapped row extends the caller's selection to it at the press, with the press's modifiers:
/// neither a slip of the pointer before the release nor letting Shift go first changes what it reported.
#[trial]
fn a_shift_press_extends_rows_with_a_slip_or_an_early_shift_release() {
    for shift_first in [false, true] {
        let mut doc = Doc::of(&["One.", "Two.", LONG, "Four."]);
        doc.selected = Some((0, 0));
        let (mut fixture, _, events) = script(doc, vec2(900.0, 500.0));
        let key = format!("script.line.{}", row_id(2));
        let line = must(&fixture, &key);
        // In the text, on the row's last wrapped line, left of any take column.
        let at = pos2(line.left() + line.width() * 0.3, line.top() + line.height() * 0.8);
        let extended = ScriptEvent::SelectRows { anchor: 0, focus: 2 };

        let pressed = target_at(&fixture, &key, at);
        fixture.hold(Modifiers::SHIFT).press(&pressed);
        assert_eq!(*events.borrow(), vec![extended.clone()], "shift first {shift_first}: the press extends the rows, once");
        let release = if shift_first {
            fixture.hold(Modifiers::NONE).frame(Vec::new());
            at
        } else {
            let slipped = at + vec2(3.0, 2.0);
            fixture.frame(vec![pointer::moved(slipped)]);
            slipped
        };
        fixture.release_at(release).hold(Modifiers::NONE).settle();
        let selects: Vec<ScriptEvent> = events.borrow().iter().filter(|event| matches!(event, ScriptEvent::SelectRows { .. })).cloned().collect();
        assert_eq!(selects, vec![extended], "shift first {shift_first}: the release reports no other selection");
        assert!(!events.borrow().contains(&ScriptEvent::ClearRows), "shift first {shift_first}: the row took the press, not the body");
    }
}

/// A thumbnail drag, an edge drag and a mark drag held while the caller's rows shrink below the dragged row: the passes
/// after go on, and the release reports a row inside the rows that are left.
#[trial]
fn a_held_drag_stays_inside_rows_that_shrink() {
    #[derive(Clone, Copy, Debug)]
    enum Held {
        Thumbnail,
        Edge,
        Mark,
    }
    for held in [Held::Thumbnail, Held::Edge, Held::Mark] {
        let doc = Doc::of(&["Line 1.", "Line 2.", "Line 3.", "Line 4.", "Line 5.", "Line 6.", "Line 7.", "Line 8."]).setup(
            1,
            2,
            vec![take(1, 2, 6, &[(50, 5)])],
        );
        let (mut fixture, doc, events) = script(doc, vec2(900.0, 500.0));
        let step = must(&fixture, &format!("script.line.{}", row_id(3))).height();
        let (from, by, mods) = match held {
            Held::Thumbnail => (must(&fixture, "script.slate.1.thumbnail").center(), vec2(0.0, 3.0 * step), Modifiers::NONE),
            Held::Edge => (must(&fixture, "script.take.1.bottomHandle").center(), vec2(0.0, step), Modifiers::COMMAND),
            Held::Mark => (must(&fixture, "script.mark.50").center(), vec2(0.0, step), Modifiers::COMMAND),
        };
        fixture.hold(mods).drag_hold_at(from, by);
        let left = 3;
        doc.borrow_mut().rows.truncate(left);
        fixture.idle(2);
        let end = from + by + vec2(0.0, step);
        fixture.frame(vec![pointer::moved(end)]);
        fixture.release_at(end).hold(Modifiers::NONE).settle();

        let events = events.borrow();
        let rows: Vec<usize> = events
            .iter()
            .filter_map(|event| match event {
                ScriptEvent::SelectRows { focus: row, .. }
                | ScriptEvent::Edge { row, .. }
                | ScriptEvent::Mark { row, .. }
                | ScriptEvent::Setup { row, .. }
                | ScriptEvent::ClickTake { row, .. } => Some(*row),
                _ => None,
            })
            .collect();
        assert!(rows.iter().all(|row| *row < left), "{held:?}: no event names a row past the last: {events:?}");
        let released = events.iter().any(|event| match (held, event) {
            (Held::Thumbnail, ScriptEvent::Setup { setup: 1, row, .. }) => *row < left,
            (Held::Edge, ScriptEvent::Edge { take: 1, top: false, row }) => *row < left,
            (Held::Mark, ScriptEvent::Mark { take: 1, mark: 50, row }) => *row < left,
            _ => false,
        });
        assert!(released, "{held:?}: the release reports the drag at a row inside the rows: {events:?}");
    }
}

/// The take columns a take scroll moves out of the body declare no candle, end or mark node, and a mark on a row
/// outside its take's coverage declares none.
#[trial]
fn parts_left_of_the_take_scroll_have_no_node_and_marks_outside_coverage_have_none() {
    let mut doc = Doc::of(&["One.", "Two.", "Three.", "Four.", "Five.", "Six."]);
    for id in 1..=12 {
        let marks: &[(u64, usize)] = match id {
            1 => &[(70, 0)],
            2 => &[(60, 1), (61, 3)],
            _ => &[],
        };
        doc = doc.setup(id, 0, vec![take(id, 0, 1, marks)]);
    }
    let (mut fixture, doc, _) = script(doc, vec2(600.0, 500.0));
    assert!(candles(&fixture, 1) > 0 && has(&fixture, "script.take.1.topHandle") && has(&fixture, "script.mark.70"), "the first take starts in view");
    assert!(has(&fixture, "script.mark.60"), "a mark inside its take's coverage has a node");
    assert!(!has(&fixture, "script.mark.61"), "a mark outside its take's coverage has none");

    let bar = must(&fixture, "script.takeScroll");
    fixture.drag_at(pos2(bar.left() + 4.0, bar.center().y), vec2(bar.width(), 0.0)).settle();
    assert!(doc.borrow().take_scroll > 0.0, "the scroll bar drag scrolled the take columns");
    assert_eq!(candles(&fixture, 1), 0, "the scrolled-out take declares no candle");
    assert!(!has(&fixture, "script.take.1.topHandle") && !has(&fixture, "script.take.1.bottomHandle"), "nor its ends");
    assert!(!has(&fixture, "script.mark.70"), "nor its marks");
    assert!(candles(&fixture, 12) > 0, "the last take scrolled into view declares its candles");

    // Assistive technology sets the bar's number, which stops at the last column.
    let node = fixture.tree().find_key("script.takeScroll")[0];
    let most = *fixture.tree().numeric_of(node).expect("the bar has a range").range.end();
    for (asked, expected) in [(0.0, 0.0), (most / 2.0, most / 2.0), (most * 3.0, most)] {
        let bar = target_at(&fixture, "script.takeScroll", bar.center());
        fixture.access(AccessActionKind::SetValue(asked), &bar).settle();
        let scroll = doc.borrow().take_scroll;
        assert!((f64::from(scroll) - expected).abs() < 0.01, "{asked}: {scroll}, expected {expected}");
    }
    let before = doc.borrow().take_scroll;
    let shown = fixture.tree().numeric_of(node).and_then(|number| number.value).expect("the bar has a position");
    let bar = target_at(&fixture, "script.takeScroll", bar.center());
    fixture.access(AccessActionKind::SetValue(shown), &bar).settle();
    assert_eq!(doc.borrow().take_scroll, before);
    doc.borrow_mut().read_only = true;
    fixture.settle();
    assert!(fixture.tree().numeric_of(node).is_some());
    assert!(!fixture.tree().declares_key(node, Declared::SetValue));
}

/// An editor the caller opens over a row shows its field keyed under that row and over it, takes the focus in the
/// pass it opens, and types into the caller's text.
#[trial]
fn an_open_editor_has_a_keyed_node_over_its_row_and_takes_typing() {
    let mut doc = Doc::of(&["One.", "Two.", "Three."]);
    doc.edit = Some(Edit { row: 1, text: String::from("Two."), focus: true });
    let (mut fixture, doc, _) = script(doc, vec2(600.0, 400.0));
    let field = must(&fixture, &format!("script.line.{}.edit", row_id(1)));
    let row = must(&fixture, &format!("script.line.{}", row_id(1)));
    assert!(row.expand(0.5).contains_rect(field), "the field lies over its row: {field:?} in {row:?}");
    fixture.type_text(" More").settle();
    let text = doc.borrow().edit.as_ref().map(|edit| edit.text.clone()).unwrap_or_default();
    assert!(text.contains("More") && text.contains("Two."), "the typing went into the caller's text: {text:?}");
}

/// With the script focused and a take selected, an arrow the script does not act on (Shift+Right) runs the command
/// scoped around it, while Alt+Up still moves the take's top end.
#[trial]
fn arrows_the_script_leaves_reach_a_scoped_command_and_alt_up_moves_the_take() {
    let mut doc = Doc::of(&["One.", "Two.", "Three."]).setup(1, 1, vec![take(1, 1, 2, &[])]);
    doc.take = Some(1);
    let runs = Rc::new(RefCell::new(0));
    let (mut fixture, _, events) = host(doc, vec2(700.0, 400.0), Some(runs.clone()));
    let canvas = must(&fixture, "script.emptyCanvas");
    fixture.click_at(pos2(canvas.center().x, canvas.bottom() - 4.0)).settle();
    assert!(fixture.focused().is_some(), "the press focused the script");
    fixture.key(egui::Key::ArrowRight, Modifiers::SHIFT).settle();
    assert_eq!(*runs.borrow(), 1, "Shift+Right ran the scoped command");
    events.borrow_mut().clear();
    fixture.key(egui::Key::ArrowUp, Modifiers::ALT).settle();
    let events = events.borrow();
    assert!(
        events.iter().any(|event| matches!(event, ScriptEvent::Edge { take: 1, top: true, row: 0 })),
        "Alt+Up moved the take's top end a row up: {events:?}"
    );
    assert_eq!(*runs.borrow(), 1, "and ran no command");
}

/// An AccessKit click on a part is a press there: it picks the part in its own pass and focuses the script, so an
/// arrow the script leaves runs the command scoped around it next.
#[trial]
fn an_access_click_on_a_part_picks_it_and_focuses_the_script() {
    let doc = Doc::of(&["One.", "Two.", "Three."]).setup(1, 1, vec![take(1, 1, 2, &[])]);
    let runs = Rc::new(RefCell::new(0));
    let (mut fixture, _, events) = host(doc, vec2(700.0, 400.0), Some(runs.clone()));
    assert!(fixture.focused().is_none(), "nothing holds the focus before the click");
    let thumbnail = target_at(&fixture, "script.slate.1.thumbnail", must(&fixture, "script.slate.1.thumbnail").center());
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &thumbnail).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, ScriptEvent::ClickSetup { setup: 1, .. })), "the click picked the setup");
    assert!(fixture.focused().is_some(), "the click focused the script");
    fixture.key(egui::Key::ArrowRight, Modifiers::SHIFT).settle();
    assert_eq!(*runs.borrow(), 1, "Shift+Right ran the scoped command");
}

/// An app command the app binds in the scope around the script (Shift+Left in `trial.script`) runs from the focused
/// script, as a command of that scope does: the binding's scope is around the focus, though the command's is the app's.
#[trial]
fn an_app_command_bound_in_the_scope_around_the_script_takes_an_arrow_it_leaves() {
    use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
    const BACK: &str = "trialApp.back";
    let doc = Doc::of(&["One.", "Two.", "Three."]);
    let (mut fixture, _, _) = host(doc, vec2(700.0, 400.0), Some(Rc::new(RefCell::new(0))));
    let binding = Binding::parse("trial.script: Shift+Left").expect("the trial's binding parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(BACK, "Back", Scope::app()).with_default(binding)], 1).expect("the trial's catalog is taken");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    let canvas = must(&fixture, "script.emptyCanvas");
    fixture.click_at(pos2(canvas.center().x, canvas.bottom() - 4.0)).settle();
    assert!(fixture.focused().is_some(), "the press focused the script");
    let _ = craft_ui::runtime::frame::take_output(fixture.ctx());
    fixture.key(egui::Key::ArrowLeft, Modifiers::SHIFT).settle();
    let fired = craft_ui::runtime::frame::take_output(fixture.ctx()).fired;
    assert!(fired.iter().any(|fired| fired.command.id == BACK), "Shift+Left ran the app's command: {fired:?}");
}

/// An AccessKit click on the open editor goes to its field: the field keeps the focus and the typing, and no row
/// under it is picked.
#[trial]
fn an_access_click_on_the_open_editor_stays_in_its_field() {
    let mut doc = Doc::of(&["One.", "Two.", "Three."]);
    doc.edit = Some(Edit { row: 1, text: String::from("Two."), focus: true });
    let (mut fixture, doc, events) = script(doc, vec2(600.0, 400.0));
    let key = format!("script.line.{}.edit", row_id(1));
    let field = target_at(&fixture, &key, must(&fixture, &key).center());
    events.borrow_mut().clear();
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &field).settle();
    assert!(events.borrow().is_empty(), "the click picked nothing under the field: {:?}", events.borrow());
    fixture.type_text(" More").settle();
    let text = doc.borrow().edit.as_ref().map(|edit| edit.text.clone()).unwrap_or_default();
    assert!(text.contains("More"), "the field kept the focus and the typing: {text:?}");
}

/// A take whose rows are being timed makes each candle row one button that times its row: a click on the row, on its
/// mark too, and an AccessKit click report `TimeRow`, never a pick, a cue or an open; the take has no ends or marks to
/// press, a Cmd drag down its candle moves nothing, and each row is named for the mark it records. Another take keeps
/// its parts.
#[trial]
fn a_take_being_timed_times_the_clicked_row_and_offers_nothing_else() {
    let mut timed = take(1, 1, 3, &[(70, 2)]);
    timed.timing = true;
    let doc = Doc::of(&["One.", "Two.", "Three.", "Four.", "Five."]).setup(1, 0, vec![timed, take(2, 1, 3, &[(80, 2)])]);
    let (mut fixture, _, events) = script(doc, vec2(700.0, 500.0));
    assert!(!has(&fixture, "script.take.1.topHandle") && !has(&fixture, "script.take.1.bottomHandle"), "the timed take has no ends");
    assert!(!has(&fixture, "script.mark.70"), "nor a mark to press");
    assert!(has(&fixture, "script.take.2.topHandle") && has(&fixture, "script.mark.80"), "the other take keeps its parts");

    let key = format!("script.take.1.line.{}", row_id(2));
    let node = *fixture.tree().find_key(&key).first().unwrap_or_else(|| panic!("{key} has a node"));
    let name = fixture.tree().name_of(node).unwrap_or_default().to_owned();
    assert!(name.starts_with("Record script mark on row 3"), "the row is named for the mark it records: {name:?}");

    let row = must(&fixture, &key);
    events.borrow_mut().clear();
    // Two clicks in a row: the second is a double click on a take that is not being timed.
    fixture.click_at(row.center()).click_at(row.center()).settle();
    {
        let events = events.borrow();
        assert!(events.iter().any(|event| matches!(event, ScriptEvent::TimeRow { take: 1, row: 2 })), "the click timed the row: {events:?}");
        assert!(
            !events.iter().any(|event| matches!(
                event,
                ScriptEvent::ClickTake { .. } | ScriptEvent::ClickMark { .. } | ScriptEvent::OpenTake { .. } | ScriptEvent::OpenMark { .. }
            )),
            "and picked, cued or opened nothing: {events:?}"
        );
    }

    events.borrow_mut().clear();
    let first = must(&fixture, &format!("script.take.1.line.{}", row_id(1)));
    fixture.hold(Modifiers::COMMAND).drag_at(first.center(), vec2(0.0, row.center().y - first.center().y));
    fixture.hold(Modifiers::NONE).settle();
    assert!(
        !events.borrow().iter().any(|event| matches!(event, ScriptEvent::Edge { .. } | ScriptEvent::Mark { .. } | ScriptEvent::Lasso { .. })),
        "a drag down the timed candle moved nothing: {:?}",
        events.borrow()
    );

    events.borrow_mut().clear();
    let target = target_at(&fixture, &key, row.center());
    fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &target).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, ScriptEvent::TimeRow { take: 1, row: 2 })), "an AccessKit click timed it too");
}

/// A take's end lies over a thumbnail that covers it: a Cmd drag from where the two overlap moves the end, not the
/// setup.
#[trial]
fn a_take_end_under_a_thumbnail_takes_the_drag() {
    let doc = Doc::of(&["One.", "Two.", "Three.", "Four.", "Five."]).setup(1, 4, vec![take(1, 2, 4, &[])]);
    let (mut fixture, _, events) = script(doc, vec2(700.0, 500.0));
    let end = must(&fixture, "script.take.1.topHandle");
    let thumbnail = must(&fixture, "script.slate.1.thumbnail");
    let both = end.intersect(thumbnail);
    assert!(both.is_positive(), "the thumbnail covers the take's top end: {end:?} and {thumbnail:?}");
    let second = must(&fixture, &format!("script.line.{}", row_id(1)));
    fixture.hold(Modifiers::COMMAND).drag_at(both.center(), vec2(0.0, second.center().y - both.center().y));
    fixture.hold(Modifiers::NONE).settle();
    let events = events.borrow();
    assert!(events.iter().any(|event| matches!(event, ScriptEvent::Edge { take: 1, top: true, .. })), "the end moved: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, ScriptEvent::Setup { .. })), "the setup did not: {events:?}");
}

/// An Alt press on a thumbnail begins a lasso instead of the thumbnail's drag: the drag over two rows reports those
/// rows and that setup, and no setup move.
#[trial]
fn an_alt_press_on_a_thumbnail_lassos_instead_of_dragging_it() {
    let doc = Doc::of(&["One.", "Two.", "Three.", "Four."]).setup(1, 0, vec![take(1, 0, 2, &[])]);
    let (mut fixture, _, events) = script(doc, vec2(900.0, 500.0));
    let thumbnail = must(&fixture, "script.slate.1.thumbnail");
    let second = must(&fixture, &format!("script.line.{}", row_id(1)));
    fixture.hold(Modifiers::ALT).drag_at(thumbnail.center(), vec2(8.0, second.center().y - thumbnail.center().y));
    fixture.hold(Modifiers::NONE).settle();
    let events = events.borrow();
    assert!(
        events.iter().any(|event| matches!(event, ScriptEvent::Lasso { first: 0, last: 1, setups } if setups.contains(&1))),
        "the lasso reports the two rows and the setup: {events:?}"
    );
    assert!(!events.iter().any(|event| matches!(event, ScriptEvent::Setup { .. })), "the thumbnail does not move: {events:?}");
}

/// A wrap-margin drag held while the script turns read-only ends there: the margin goes back to where it was and
/// stays there once the script takes edits again, and no margin was reported.
#[trial]
fn a_drag_held_while_the_script_turns_read_only_lets_go() {
    let (mut fixture, doc, events) = script(Doc::of(&["One.", "Two.", LONG]), vec2(900.0, 500.0));
    let rest = must(&fixture, "script.margin.right");
    fixture.drag_hold_at(rest.center(), vec2(-120.0, 0.0));
    assert!(must(&fixture, "script.margin.right").center().x < rest.center().x - 60.0, "premise: the caret follows the drag");
    doc.borrow_mut().read_only = true;
    fixture.idle(2);
    fixture.release_at(rest.center() + vec2(-120.0, 0.0)).settle();
    doc.borrow_mut().read_only = false;
    fixture.settle();
    assert!(same_rect(must(&fixture, "script.margin.right"), rest), "the caret is back where it was");
    assert!(!events.borrow().iter().any(|event| matches!(event, ScriptEvent::Margins(_))), "no margin moved: {:?}", events.borrow());
}

/// The rects of a row, a candle segment and a mark over one setup of two takes, in a view `view`.
fn view_rects(view: ScriptView) -> [Rect; 6] {
    let mut doc = Doc::of(&["One.", "", LONG, "Four."]).setup(1, 0, vec![take(1, 0, 3, &[(50, 0)]), take(2, 0, 3, &[(51, 0)])]);
    doc.view = view;
    let (fixture, _, _) = script(doc, vec2(900.0, 500.0));
    [
        must(&fixture, &format!("script.line.{}", row_id(0))),
        must(&fixture, &format!("script.line.{}", row_id(1))),
        must(&fixture, &format!("script.take.1.line.{}", row_id(0))),
        must(&fixture, &format!("script.take.2.line.{}", row_id(0))),
        must(&fixture, "script.mark.50"),
        must(&fixture, "script.slate.1.thumbnail"),
    ]
}

/// The view's row spacing, candle width, candle distance and pinned setups are off by default, and a view that sets
/// each to its default lays the script out as the default view does.
#[trial]
fn the_default_view_leaves_rows_candles_and_setups_to_the_theme() {
    let view = ScriptView::default();
    assert_eq!((view.row_spacing, view.candle_width, view.candle_distance, view.pin_setups), (None, None, None, false));
    let unset = view.row_spacing(None).candle_width(None).candle_distance(None).pin_setups(false);
    let (default, explicit) = (view_rects(view), view_rects(unset));
    for (a, b) in default.iter().zip(&explicit) {
        assert!(same_rect(*a, *b), "{a:?} and {b:?} lie alike");
    }
    // A spacing that is no number is the theme's.
    for (a, b) in default.iter().zip(&view_rects(view.row_spacing(Some(f32::NAN)).candle_width(Some(f32::NAN)).candle_distance(Some(f32::NAN)))) {
        assert!(same_rect(*a, *b), "a view of NaNs lies as the default: {a:?} and {b:?}");
    }
}

/// A row spacing pads every row by it: a one-line row and an empty row are each the spacing's difference taller, an
/// empty row as tall as a one-line row, and the candles follow the rows.
#[trial]
fn row_spacing_pads_every_row_and_the_candles_follow() {
    let [tight_line, tight_blank, tight_candle, ..] = view_rects(ScriptView::default().row_spacing(Some(0.0)));
    let [loose_line, loose_blank, loose_candle, ..] = view_rects(ScriptView::default().row_spacing(Some(12.0)));
    assert!(near(loose_line.height() - tight_line.height(), 12.0), "a one-line row grows by the spacing: {tight_line:?} {loose_line:?}");
    assert!(near(loose_blank.height() - tight_blank.height(), 12.0), "an empty row grows by the spacing");
    assert!(near(tight_blank.height(), tight_line.height()), "an empty row is one line tall");
    assert!(near(tight_candle.height(), tight_line.height()) && near(loose_candle.height(), loose_line.height()), "the candle spans its row");
    let [beyond, ..] = view_rects(ScriptView::default().row_spacing(Some(40.0)));
    assert!(near(beyond.height(), loose_line.height()), "a spacing past the range is the most");
}

/// Leading blank rows give their room to the setups above the first text row by the height a row spacing gives them,
/// so a setup anchored under them keeps the same gap above it at a tight and at a usual spacing, and stays whole
/// inside the body at every spacing.
#[trial]
fn a_setup_under_leading_blank_rows_keeps_its_gap_at_any_row_spacing() {
    let mut gaps = Vec::new();
    for spacing in [None, Some(0.0), Some(4.0), Some(12.0)] {
        let mut doc = Doc::of(&["", "", "", "", "INT. HOUSE - DAY", "She waits."]).setup(1, 4, vec![take(1, 4, 5, &[])]);
        doc.view = ScriptView::default().row_spacing(spacing);
        let (fixture, _, _) = script(doc, vec2(900.0, 500.0));
        let body_top = must(&fixture, "script.margin.right").bottom();
        let thumbnail = must(&fixture, "script.slate.1.thumbnail");
        // The thumbnail's node is cut to the body, so a thumbnail pushed above it would start at the body's top.
        assert!(thumbnail.top() > body_top + 0.5, "{spacing:?}: the thumbnail is whole inside the body: {thumbnail:?} under {body_top}");
        let row = must(&fixture, &format!("script.line.{}", row_id(4)));
        assert!(must(&fixture, "script.take.1.metadata").bottom() <= row.top() + 0.5, "{spacing:?}: the take number sits above its row");
        gaps.push(thumbnail.top() - body_top);
    }
    assert!(near(gaps[1], gaps[2]), "the gap above the thumbnail is the same at 0 and 4 pt: {gaps:?}");
}

/// A candle width widens the candle and its column by as much, keeping the room between the marks; a candle distance
/// sets the room between the marks of adjacent takes, so the columns move apart by its difference; marks stay centred
/// on their candles and the rows keep their height.
#[trial]
fn candle_width_and_distance_set_the_take_columns() {
    let [line, _, narrow, narrow_next, narrow_mark, thumbnail] = view_rects(ScriptView::default().candle_width(Some(2.0)).candle_distance(Some(4.0)));
    let [wide_line, _, wide, wide_next, wide_mark, wide_thumbnail] =
        view_rects(ScriptView::default().candle_width(Some(12.0)).candle_distance(Some(4.0)));
    assert!(near(wide.width() - narrow.width(), 10.0), "the column grows with the candle: {narrow:?} {wide:?}");
    assert!(near(wide_next.center().x - wide.center().x, wide.width()) && near(narrow_next.center().x - narrow.center().x, narrow.width()));
    assert!(near(narrow_mark.center().x, narrow.center().x) && near(wide_mark.center().x, wide.center().x), "marks stay centred on their candles");
    assert!(near(line.height(), wide_line.height()), "the rows keep their height");
    assert!(near(thumbnail.width(), wide_thumbnail.width()), "the thumbnail keeps its size");
    let mut doc = Doc::of(&["One.", "Two."]).setup(1, 0, vec![take(1, 0, 1, &[]), take(2, 0, 1, &[])]);
    doc.view = ScriptView::default().candle_width(Some(2.0)).candle_distance(Some(2.0));
    let (fixture, _, _) = script(doc, vec2(900.0, 500.0));
    let (first, second) = (must(&fixture, "script.take.1.metadata"), must(&fixture, "script.take.2.metadata"));
    assert!(first.right() <= second.left() + 0.5, "the narrowest columns keep their take numbers apart: {first:?} {second:?}");

    let [_, _, close, close_next, ..] = view_rects(ScriptView::default().candle_distance(Some(2.0)));
    let [_, _, far, far_next, ..] = view_rects(ScriptView::default().candle_distance(Some(10.0)));
    assert!(near((far_next.center().x - far.center().x) - (close_next.center().x - close.center().x), 8.0), "the takes move apart by the distance");
    let [_, _, themed, ..] = view_rects(ScriptView::default());
    let [_, _, grown, ..] = view_rects(ScriptView::default().candle_width(Some(12.0)));
    assert!(grown.width() > themed.width(), "a wider candle alone widens the theme's column");
}

/// Pinned setups keep a thumbnail and its take numbers at the top of the view while its candles are in view, a setup
/// whose candles scrolled away goes with them, and at the end of its candles the thumbnail scrolls away with the last
/// candle. Unpinned, the thumbnail scrolls with its anchor row.
#[trial]
fn pinned_setups_stay_in_view_while_their_candles_are() {
    for pin in [false, true] {
        let doc = long_take(1, ScriptView::default().pin_setups(pin)).setup(2, 2, vec![take(2, 2, 5, &[])]);
        let (mut fixture, doc, _) = script(doc, vec2(900.0, 400.0));
        let rest = must(&fixture, "script.slate.1.thumbnail");
        let body_top = must(&fixture, "script.margin.right").bottom();
        let third = must(&fixture, &format!("script.line.{}", row_id(3)));
        let step = third.height();
        doc.borrow_mut().rows_scroll = Some(12.0 * step);
        fixture.settle();
        if !pin {
            assert!(rect(&fixture, "script.slate.1.thumbnail").is_none_or(|moved| moved.top() < rest.top() - 11.0 * step), "unpinned, it scrolls");
            continue;
        }
        let pinned = must(&fixture, "script.slate.1.thumbnail");
        assert!(near(pinned.top(), body_top), "pinned, the thumbnail stands at the top of the view: {pinned:?} under {body_top}");
        assert!(near(pinned.height(), rest.height()) && near(pinned.center().x, rest.center().x), "whole, in its place across");
        let number = must(&fixture, "script.take.1.metadata");
        assert!(number.top() >= pinned.bottom() - 0.5, "its take number hangs under it");
        assert!(!has(&fixture, "script.slate.2.thumbnail"), "a setup whose candles scrolled away goes with them");

        // Scroll until half of the take's last row is left in view.
        let end = third.top() - body_top + 28.0 * step;
        doc.borrow_mut().rows_scroll = Some(end - step / 2.0);
        fixture.settle();
        let last = must(&fixture, &format!("script.line.{}", row_id(30)));
        assert!(near(last.bottom(), body_top + step / 2.0), "premise: half the last row is in view");
        let number = must(&fixture, "script.take.1.metadata");
        assert!(number.bottom() <= last.bottom() + 0.5, "at the end of its candles the header goes with the last candle");
        assert!(rect(&fixture, "script.slate.1.thumbnail").is_none_or(|thumbnail| thumbnail.top() < body_top), "the thumbnail scrolls away");
    }
}

/// Sixty one-line rows with one setup anchored on row 2, its take `take` covering rows 2 to 30, the rows' scroll bound.
fn long_take(take_id: u64, view: ScriptView) -> Doc {
    let lines: Vec<&'static str> = (0..60).map(|at| &*Box::leak(format!("Line {at}.").into_boxed_str())).collect();
    let mut doc = Doc::of(&lines).setup(1, 2, vec![take(take_id, 2, 30, &[])]);
    doc.view = view;
    doc.rows_scroll = Some(0.0);
    doc
}

/// A selected take's outline runs around its whole candle: no edge of it crosses the candle where two rows meet.
#[trial]
fn a_selected_candles_outline_crosses_no_row() {
    let mut doc = Doc::of(&["One.", "Two.", "Three.", "Four."]).setup(1, 0, vec![take(1, 0, 3, &[])]);
    doc.take = Some(1);
    let (mut fixture, _, _) = script(doc, vec2(900.0, 500.0));
    let candle = |row: usize| must(&fixture, &format!("script.take.1.line.{}", row_id(row)));
    let (first, last) = (candle(0), candle(3));
    let outlines: Vec<Rect> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(shape) if shape.stroke.width > 0.0 => Some(shape.rect),
            _ => None,
        })
        .filter(|rect| near(rect.center().x, first.center().x) && rect.bottom() > first.center().y)
        .collect();
    assert!(outlines.iter().any(|rect| near(rect.top(), first.top()) && near(rect.bottom(), last.bottom())), "an outline spans it: {outlines:?}");
    let inside = first.top() + 1.0..last.bottom() - 1.0;
    assert!(outlines.iter().all(|rect| !inside.contains(&rect.top()) && !inside.contains(&rect.bottom())), "no edge crosses it: {outlines:?}");
}

/// A grouped drag of a thumbnail takes its selected candle along, filled wherever its outline shows: the rows it brings
/// into view from past either edge of the body are filled too.
#[trial]
fn a_dragged_candle_is_filled_where_it_comes_into_view() {
    const ROWS: f32 = 4.0;
    for rows in [ROWS, -ROWS] {
        let (mut fixture, doc, _) = script(long_take(1, ScriptView::default().pin_setups(true)), vec2(900.0, 400.0));
        doc.borrow_mut().take = Some(1);
        fixture.settle();
        let first = must(&fixture, &format!("script.line.{}", row_id(2)));
        let step = first.height();
        let body = Rect::everything_below(must(&fixture, "script.margin.right").bottom()).intersect(fixture.shown());
        // The take begins two rows above the body and ends past its bottom.
        doc.borrow_mut().rows_scroll = Some(first.top() - body.top() + 2.0 * step);
        fixture.settle();
        let x = must(&fixture, &format!("script.take.1.line.{}", row_id(12))).center().x;
        let from = must(&fixture, "script.slate.1.thumbnail").center();
        fixture.hold(Modifiers::COMMAND).drag_hold_at(from, vec2(0.0, rows * step));
        let (mut outline, mut fills) = (Vec::new(), Vec::new());
        for shape in fixture.frame_shapes() {
            let egui::Shape::Rect(shape) = shape else { continue };
            if !near(shape.rect.center().x, x) {
                continue;
            }
            if shape.stroke.width > 0.0 && shape.rect.height() > 10.0 * step {
                outline.push(shape.rect.intersect(body));
            } else if shape.fill != egui::Color32::TRANSPARENT {
                fills.push(shape.rect);
            }
        }
        let [outline] = outline.as_slice() else { panic!("{rows} rows: one outline of the dragged candle: {outline:?}") };
        fills.sort_by(|a, b| a.top().total_cmp(&b.top()));
        let filled = fills.iter().fold(outline.top(), |to, rect| if rect.top() <= to + 0.5 { to.max(rect.bottom()) } else { to });
        assert!(filled >= outline.bottom() - 0.5, "{rows} rows: filled to {filled} of {outline:?}: {fills:?}");
        fixture.release_at(from).hold(Modifiers::NONE);
    }
}

/// A take number hangs under its thumbnail, so it stays in the body a little after the thumbnail has scrolled out of
/// it: it is still painted then, as its node says.
#[trial]
fn take_numbers_paint_after_their_thumbnail_scrolls_out() {
    let (mut fixture, doc, _) = script(long_take(77, ScriptView::default()), vec2(900.0, 400.0));
    let body_top = must(&fixture, "script.margin.right").bottom();
    let third = must(&fixture, &format!("script.line.{}", row_id(3)));
    let anchor_top = third.top() - third.height() - body_top;
    doc.borrow_mut().rows_scroll = Some(anchor_top - 6.0);
    fixture.settle();
    assert!(!has(&fixture, "script.slate.1.thumbnail"), "premise: the thumbnail has left the body");
    assert!(has(&fixture, "script.take.77.metadata"), "premise: the take number is still in it");
    assert!(fixture.texts().iter().any(|text| text.text == "77"), "the take number is painted");
}

/// A drag of a pinned thumbnail keeps it under the pointer from its first pass: the pin the geometry held when the drag
/// began is not added to the drag's shift.
#[trial]
fn a_pinned_thumbnail_follows_the_pointer_from_the_drags_first_pass() {
    let doc = Rc::new(RefCell::new(long_take(1, ScriptView::default().pin_setups(true))));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (doc.clone(), events.clone());
    // One pass a frame, as an app runs it, so the pass a drag begins in is the one painted.
    let mut fixture = Fixture::new(move |ui| show(ui, &mut shown.borrow_mut(), &seen));
    fixture.room(vec2(900.0, 400.0));
    fixture.settle();
    let step = must(&fixture, &format!("script.line.{}", row_id(3))).height();
    doc.borrow_mut().rows_scroll = Some(12.0 * step);
    fixture.settle();
    let caption = |fixture: &Fixture| fixture.texts().iter().find(|text| text.text == "Setup 1").map(|text| text.rect.center().y);
    let rest = caption(&fixture).unwrap_or_else(|| panic!("the pinned thumbnail's caption is painted"));
    let from = must(&fixture, "script.slate.1.thumbnail").center();
    let by = vec2(0.0, 2.0 * step);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    for at in 1..=4 {
        let moved = by.y * at as f32 / 4.0;
        fixture.frame(vec![pointer::moved(from + vec2(0.0, moved))]);
        let y = caption(&fixture).unwrap_or_else(|| panic!("step {at}: the dragged thumbnail's caption is painted"));
        assert!((y - rest - moved).abs() <= step, "step {at}: the thumbnail stays under the pointer: {y} against {rest} + {moved}");
    }
    fixture.release_at(from + by).settle();
    assert!(events.borrow().iter().any(|event| matches!(event, ScriptEvent::Setup { setup: 1, .. })), "the drag moved the setup");
}
