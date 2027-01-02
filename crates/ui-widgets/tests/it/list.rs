//! List rows: the rename draft, the row menu and the trailing parts a row reveals.

use craft_behavior::{EditEvent, Mixed, keyed};
use craft_ui::buttons::ControlPlace;
use craft_ui::contract::{CollectionEvent, Props as _, RowHeight, ShowCollection as _, request_rename};
use craft_ui::list::{List, ListRow, RowEvent};
use craft_ui::runtime::env::with_env;
use craft_ui::testing::{Fixture, trial};
use egui::{Id, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// The events a list rig records.
type Events = Rc<RefCell<Vec<CollectionEvent<usize, RowEvent>>>>;

const NAMES: [&str; 3] = ["Artboard 1", "Artboard 2", "Artboard 3"];

/// The three rows of `NAMES` at their natural height, with the keyboard lead at `lead`.
#[derive(Clone, Copy, craft_ui::contract::MemoProps)]
struct Artboards {
    list: Id,
    lead: Option<usize>,
}

fn artboards(props: &mut Artboards, ui: &mut egui::Ui) {
    let source = keyed(&[0_usize, 1, 2], |key| *key);
    let lead = craft_ui::contract::Bind::given(props.lead);
    let list = List::new("Artboards").id(props.list).natural_height(true).keyboard_lead(lead);
    list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
}

/// A shorter outer view reveals the focused list's lead row, also in a memoized view and where the view showed only
/// the first rows of the list. A list with no lead row comes into view whole. A body reset in the pass of the resize
/// stays at its start.
#[trial]
fn a_shorter_scrolling_body_reveals_the_focused_lists_lead() {
    use craft_ui::contract::{MemoView, Scroll, Show as _, ShowContainer as _, reset_scroll, scroll_position};
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::Block;
    use std::cell::Cell;

    let whole = (Some(0), false, false);
    let partly = (Some(0), true, false);
    let no_lead = (None, false, false);
    let reset = (Some(0), false, true);
    for memoized in [false, true] {
        for (lead_at, partly, reset) in [whole, partly, no_lead, reset] {
            let what = format!("memoized {memoized}, lead {lead_at:?}, partly shown {partly}, reset {reset}");
            let (owner, list) = (Id::unique("scrolling body"), Id::unique("focused list"));
            let resets = Rc::new(Cell::new(false));
            let asked = Rc::clone(&resets);
            let mut fixture = Fixture::new(move |ui| {
                if asked.take() {
                    reset_scroll(ui.ctx(), owner);
                }
                Stack::new().id(owner).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                    Block::new(Vec2::new(100.0, 240.0)).show(ui);
                    let mut props = Artboards { list, lead: lead_at };
                    if memoized {
                        MemoView::new("artboards", props, artboards).show(ui);
                    } else {
                        artboards(&mut props, ui);
                    }
                    Block::new(Vec2::new(100.0, 450.0)).show(ui);
                });
            });
            let tall = 450.0;
            fixture.room(Vec2::new(400.0, tall)).settle();
            request(fixture.ctx(), FocusTarget::Id(list));
            fixture.settle();
            assert_eq!(fixture.focused_stop(), Some((list, None)), "{what}");
            let lead = fixture.by_label(NAMES[0]).expect("the lead row").rect;
            let last = fixture.by_label(NAMES[2]).expect("the last row").rect;
            assert!(last.bottom() <= tall, "{what}: the list starts wholly in view");
            if partly {
                fixture.room(Vec2::new(400.0, lead.bottom() + 4.0)).settle();
            }
            assert_eq!(scroll_position(fixture.ctx(), owner).y, 0.0, "{what}: the lead row is in view");

            let short = lead.top() - 40.0;
            resets.set(reset);
            fixture.room(Vec2::new(400.0, short)).settle();
            let offset = scroll_position(fixture.ctx(), owner).y;
            let end = if lead_at.is_some() { lead.bottom() } else { last.bottom() };
            let expected = if reset { 0.0 } else { f64::from(end - short) };
            assert!((offset - expected).abs() <= 1.0, "{what}: the view scrolls {offset}, not {expected}");
            assert_eq!(fixture.focused_stop(), Some((list, None)), "{what}");
        }
    }
}

/// A body that scrolls, `room` tall at first, around a list of twenty rows capped at four, with its lead at row `lead`.
/// Each row has a segmented control, whose segments are named by the row ("Small 0", "Large 0").
fn capped_list_in_a_body(owner: Id, list: Id, lead: usize, room: f32) -> Fixture {
    use craft_ui::choice::Segmented;
    use craft_ui::contract::{Bind, Entry, Scroll, Show as _, ShowContainer as _, Sizing};
    use craft_ui::layout_components::Stack;
    use craft_ui::testing::layout::Block;

    let sizes: Vec<Vec<Entry<u8>>> = (0..20).map(|key| vec![Entry::new(1, format!("Small {key}")), Entry::new(2, format!("Large {key}"))]).collect();
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().id(owner).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
            Block::new(Vec2::new(100.0, 240.0)).show(ui);
            let keys: Vec<usize> = (0..20).collect();
            let source = keyed(&keys, |key| *key);
            List::new("Layers").id(list).sizing(Sizing::Content).max_rows(4).keyboard_lead(Bind::given(Some(lead))).show_items(
                ui,
                &source,
                &mut |key, _| {
                    let size = Segmented::new(format!("Size {key}"), Bind::given(1_u8), &sizes[*key]);
                    ListRow::new(format!("Layer {key}")).trailing_field(size, |_| {})
                },
            );
            Block::new(Vec2::new(100.0, 450.0)).show(ui);
        });
    });
    fixture.room(Vec2::new(400.0, room)).settle();
    fixture
}

/// A shorter outer view reveals the lead row of a capped list where the list's own scrolling has it, and leaves a lead
/// the user scrolled out of the list alone.
#[trial]
fn a_shorter_scrolling_body_reveals_the_lead_of_a_capped_list() {
    use craft_ui::contract::scroll_position;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::pointer;

    let tall = 450.0;
    for (lead, scrolled, away) in [(2, 0.0, false), (12, 10.0, false), (2, 6.0, true)] {
        let (owner, list) = (Id::unique("scrolling body"), Id::unique("capped list"));
        let mut fixture = capped_list_in_a_body(owner, list, lead, tall);
        request(fixture.ctx(), FocusTarget::Id(list));
        fixture.settle();
        assert_eq!(fixture.focused_stop(), Some((list, None)));
        let around = fixture.node_of(list).expect("the list").rect;
        assert!(around.top() >= 0.0 && around.bottom() <= tall, "the list starts wholly in view: {around:?}");
        let name = format!("Layer {lead}");
        let first = fixture.by_label("Layer 0").expect("the first row shows").rect;
        if scrolled > 0.0 {
            fixture.frame(vec![pointer::moved(around.center()), pointer::wheel(-scrolled * first.height())]).settle();
        }
        let row = fixture.by_label(&name).expect("the lead row is reported").rect;
        assert_eq!(around.expand(0.5).contains_rect(row), !away, "the list shows its lead row {lead}: {row:?} in {around:?}");
        assert_eq!(scroll_position(fixture.ctx(), owner).y, 0.0);

        let short = if away { around.top() + 8.0 } else { row.top() - 40.0 };
        fixture.room(Vec2::new(400.0, short)).settle();
        let offset = scroll_position(fixture.ctx(), owner).y;
        let expected = if away { 0.0 } else { f64::from(row.bottom() - short) };
        assert!((offset - expected).abs() <= 1.0, "row {lead}, scrolled away: {away}: the body scrolls {offset}, not {expected}");
        assert_eq!(fixture.focused_stop(), Some((list, None)));
    }
}

/// A resize of the body around a list keeps the list where the user scrolls it at the same time, though the focused
/// control in a row was in view before. Regression: the resize scrolled the control back in.
#[trial]
fn a_shorter_scrolling_body_leaves_the_scrolling_of_a_capped_list() {
    use craft_ui::testing::access::focused_key;
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::testing::{input, pointer};
    use egui::{Key, Modifiers};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum By {
        Wheel,
        Page,
    }
    for by in [By::Wheel, By::Page] {
        let (owner, list) = (Id::unique("scrolling body"), Id::unique("capped list"));
        let mut fixture = capped_list_in_a_body(owner, list, 0, 450.0);
        let segment = fixture.by_label("Small 0").expect("the first row's segment");
        fixture.access(AccessActionKind::Focus, &segment).settle();
        let focused = fixture.focused_stop();
        assert_eq!(focused_key(fixture.tree()), segment.node, "the first row's segment takes the focus");
        let around = fixture.node_of(list).expect("the list").rect;
        let row = fixture.by_label("Layer 0").expect("the first row shows").rect;
        fixture.frame(vec![pointer::moved(around.center())]).settle();
        // The body gets shorter in the pass that moves the rows: at once for the wheel, and in the pass after the key
        // for a page move, which the control leaves to the list.
        let short = Vec2::new(400.0, around.bottom() + 20.0);
        match by {
            By::Wheel => fixture.room(short).frame(vec![pointer::wheel(-6.0 * row.height())]),
            By::Page => fixture.frame(vec![input::key_press(Key::PageDown, Modifiers::NONE)]).room(short).frame(vec![]),
        };
        fixture.settle();
        // The list may report the row with the focus while it is scrolled out.
        let first = fixture.by_label("Layer 0").map(|row| row.rect);
        assert!(first.is_none_or(|row| row.bottom() <= around.top() + 0.5), "{by:?}: the first row stays scrolled out: {first:?}");
        let later = fixture.by_label("Layer 6").expect("a later row shows").rect;
        assert!(around.expand(0.5).contains_rect(later), "{by:?}: the list keeps its offset: {later:?} in {around:?}");
        assert_eq!(fixture.focused_stop(), focused, "{by:?}: the control keeps the focus");
    }
}

/// The wheel over a list that holds the focus itself keeps the body around where it is when the body gets shorter in
/// the same pass, though the list still shows its lead row. Regression: the resize scrolled the body to the lead row.
#[trial]
fn the_wheel_over_a_focused_list_wins_over_a_resize_of_the_body_around() {
    use craft_ui::contract::scroll_position;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::pointer;

    for (wheel, scrolls) in [(false, true), (true, false)] {
        let (owner, list) = (Id::unique("scrolling body"), Id::unique("capped list"));
        let mut fixture = capped_list_in_a_body(owner, list, 3, 450.0);
        request(fixture.ctx(), FocusTarget::Id(list));
        fixture.settle();
        assert_eq!(fixture.focused_stop(), Some((list, None)));
        let around = fixture.node_of(list).expect("the list").rect;
        let row = fixture.by_label("Layer 0").expect("the first row shows").rect;
        fixture.frame(vec![pointer::moved(around.center_top() + Vec2::new(0.0, 4.0))]).settle();
        let events = if wheel { vec![pointer::wheel(-row.height())] } else { vec![] };
        fixture.room(Vec2::new(400.0, around.top() + 8.0)).frame(events);
        fixture.settle();
        let offset = scroll_position(fixture.ctx(), owner).y;
        assert_eq!(offset > 0.0, scrolls, "wheel {wheel}: the body scrolls to the lead row only without it: {offset}");
        let lead = fixture.by_label("Layer 3").expect("the lead row is reported").rect;
        let list_now = fixture.node_of(list).expect("the list").rect;
        assert!(list_now.expand(0.5).contains_rect(lead), "wheel {wheel}: the list shows its lead row: {lead:?} in {list_now:?}");
        assert_eq!(fixture.focused_stop(), Some((list, None)));
    }
}

/// The view around a capped list keeps the offset the wheel gives it when a scrolling body in a row, which holds the
/// focus, gets shorter in the same pass, as when that body keeps its height.
#[trial]
fn the_wheel_around_a_capped_list_wins_over_a_resize_of_a_body_in_its_row() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::buttons::Button;
    use craft_ui::contract::{ColumnSpec, Scroll, Show as _, ShowContainer as _, scroll_position};
    use craft_ui::layout_components::Stack;
    use craft_ui::runtime::focus::{FocusTarget, request};
    use craft_ui::testing::layout::Block;
    use craft_ui::testing::pointer;
    use egui::Rect;
    use std::cell::Cell;
    const CONTROLS: ColumnKey = ColumnKey::new("controls");

    let offset_with = |body_height: f32| {
        let (owner, list) = (Id::unique("scrolling body"), Id::unique("capped list"));
        let (body, control) = (Id::unique("body in a row"), Id::unique("control in the body"));
        let height = Rc::new(Cell::new(180.0));
        let shown = height.clone();
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().id(owner).fill().scroll(Scroll::vertical()).show(ui, |ui, _| {
                Block::new(Vec2::new(100.0, 60.0)).show(ui);
                let source = keyed(&[0_usize], |key| *key);
                let columns = vec![ColumnSpec::new(CONTROLS, "Controls", ColumnWidth::fill(1.0))];
                List::new("Layers").id(list).columns(columns).max_rows(1).show_items(ui, &source, &mut |_, icx| {
                    let height = shown.clone();
                    ListRow::new("Layer").cells(icx.cells()).cell_body(
                        CONTROLS,
                        Stack::new(),
                        move |ui, _| {
                            let view = Rect::from_min_size(ui.available_rect_before_wrap().min, Vec2::new(200.0, height.get()));
                            Stack::new().id(body).fill().scroll(Scroll::vertical()).show_at_taking_room(ui, view, |ui, _| {
                                Block::new(Vec2::new(100.0, 120.0)).show(ui);
                                Button::new("Bake").id(control).show(ui);
                                Block::new(Vec2::new(100.0, 800.0)).show(ui);
                            });
                        },
                        |_| {},
                    )
                });
                Block::new(Vec2::new(100.0, 1200.0)).show(ui);
            });
        });
        fixture.room(Vec2::new(400.0, 400.0)).settle();
        request(fixture.ctx(), FocusTarget::Id(control));
        fixture.settle();
        assert!(craft_ui::testing::focus::is_focused(fixture.ctx(), control), "the control in the row takes the focus");
        assert_eq!(scroll_position(fixture.ctx(), owner).y, 0.0);
        assert_eq!(scroll_position(fixture.ctx(), body).y, 0.0);
        // Above the list, so the view around it takes the wheel.
        let around = fixture.node_of(list).expect("the list").rect;
        fixture.frame(vec![pointer::moved(around.center_top() - Vec2::new(0.0, 30.0))]).settle();
        height.set(body_height);
        fixture.frame(vec![pointer::wheel(-300.0)]).settle();
        scroll_position(fixture.ctx(), owner).y
    };
    let kept = offset_with(180.0);
    assert!(kept > 240.0, "the wheel scrolls the body in the row out of view: {kept}");
    let resized = offset_with(100.0);
    assert!((resized - kept).abs() <= 0.5, "the view around the list keeps its offset: {resized} against {kept}");
}

/// The leading icon adds no node of its own: the row's name says what it shows, and a screen reader meets that name
/// once, on the row. The icon stays a pointer part of the row, at the icon's place.
#[trial]
fn a_rows_leading_icon_repeats_no_name_and_keeps_its_pointer_part() {
    use craft_ui::contract::{Role, Show as _};
    use craft_ui::primitives::IconSpec;
    let mut fixture = Fixture::new(|ui| {
        ListRow::new("Layer").automation_key("layer").icon(IconSpec::svg(craft_behavior::IconId::new("eye"))).show(ui);
    });
    fixture.settle();
    let tree = fixture.tree();
    assert!(tree.find_key("layer.icon").is_empty(), "the icon has no node of its own");
    let images: Vec<_> = tree.with_role(Role::IMAGE).into_iter().filter(|key| tree.name_of(*key) == Some("Layer")).collect();
    assert!(images.is_empty(), "no image repeats the row's name: {images:?}");
    let row = fixture.by_label("Layer").expect("the row is exposed");
    let icon = craft_ui::testing::pointer::part_rect_of_node(fixture.ctx(), row.node.into(), craft_behavior::PartKey::new("icon"))
        .expect("the icon's pointer part");
    assert!(row.rect.contains_rect(icon), "the icon's part is inside the row: {icon:?} in {:?}", row.rect);
}

/// A disabled trailing action does not report a press and is skipped by keyboard navigation.
#[trial]
fn a_disabled_trailing_part_takes_no_press_and_is_no_focus_stop() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use egui::{Key, Modifiers};
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), |key| {
        let part = TrailingPart::new(0);
        ListRow::new(NAMES[key])
            .trailing_part(part, TrailingFace::disclosure(false), format!("Action {key}"))
            .part_enabled(part, false)
            .trailing_part(TrailingPart::new(1), TrailingFace::disclosure(false), format!("Enabled {key}"))
    });
    let action = fixture.by_label("Action 0").expect("the disabled action is exposed");
    seen.borrow_mut().clear();
    fixture.click(&action).settle();
    let row = fixture.by_label(NAMES[0]).expect("the row is exposed");
    fixture.click(&row).settle();
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_ne!(craft_ui::testing::access::focused_key(fixture.tree()), action.node, "Tab skips the disabled action");
    }
    let enabled = fixture.by_label("Enabled 0").expect("the enabled action is exposed");
    fixture.click(&row).key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), enabled.node, "Forward enters the enabled row action");
    assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Item(_, RowEvent::Trailing { .. }))));
}

/// A focused trailing part that the host disables before the next Enter takes no key press: Enter on it while enabled
/// reports a press, and the same Enter once it is disabled reports none.
#[trial]
fn a_focused_part_disabled_before_enter_takes_no_key_press() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    thread_local!(static ENABLED: Cell<bool> = const { Cell::new(true) });
    ENABLED.with(|enabled| enabled.set(true));
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), |key| {
        let part = TrailingPart::new(0);
        ListRow::new(NAMES[key])
            .trailing_part(part, TrailingFace::disclosure(false), format!("Action {key}"))
            .part_enabled(part, ENABLED.with(Cell::get))
    });
    let pressed = |seen: &Events| seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Item(_, RowEvent::Trailing { .. }))).count();
    let row = fixture.by_label(NAMES[0]).expect("the row is exposed");
    let action = fixture.by_label("Action 0").expect("the action is exposed");
    fixture.click(&row).key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), action.node, "Forward enters the action");
    seen.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(pressed(&seen), 1, "Enter presses the enabled action");
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), action.node, "the action keeps the focus");
    seen.borrow_mut().clear();
    ENABLED.with(|enabled| enabled.set(false));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(pressed(&seen), 0, "Enter presses no action disabled before it");
}

/// A wrapped label field and the leading column each contribute to the row's height.
#[trial]
fn a_leading_column_and_a_label_field_set_the_row_height() {
    use craft_ui::buttons::Link;
    use craft_ui::display::Text;
    use craft_ui::list::LeadColumn;
    use std::cell::Cell;
    let row = |key| {
        ListRow::new(NAMES[key]).lead_column(LeadColumn::new("999").text("12").field(Link::new("Lead link"), |_| {}).text("34")).label_field(
            Text::new(
                "A long caption that wraps across several lines when its row is narrow and continues with enough words to exceed the leading column",
            ),
            |_| {},
        )
    };
    let (wide, _) = rows_rig(Vec2::new(800.0, 400.0), row);
    let clicked = Rc::new(Cell::new(false));
    let received = clicked.clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    let mut narrow = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Artboards").show_items(ui, &source, &mut |key, _| {
            let received = received.clone();
            ListRow::new(NAMES[*key])
                .lead_column(
                    LeadColumn::new("999")
                        .text("12")
                        .field(Link::new("Lead link"), move |out| {
                            if out.clicked() {
                                received.set(true);
                            }
                        })
                        .text("34"),
                )
                .label_field(Text::new("A long caption that wraps across several lines when its row is narrow and continues with enough words to exceed the leading column"), |_| {})
        });
        events.borrow_mut().extend(out.events);
    });
    narrow.room(Vec2::new(170.0, 600.0)).settle();
    let wide_height = wide.by_label(NAMES[0]).expect("wide row").rect.height();
    let narrow_row = narrow.by_label(NAMES[0]).expect("narrow row").rect;
    let link = narrow.by_label("Lead link").expect("lead field");
    assert!(narrow_row.height() > wide_height, "wrapping grows the row");
    assert!(narrow_row.contains_rect(link.rect), "the column remains inside the row");
    seen.borrow_mut().clear();
    narrow.click(&link).settle();
    assert!(clicked.get(), "the lead field receives its click");
    assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })));
}

/// A top-aligned lead column starts its lines and the row's label at the row's top, where a centred one sets them on
/// the row's middle.
#[trial]
fn a_top_aligned_lead_column_starts_the_lead_and_the_label_at_the_rows_top() {
    use craft_ui::buttons::Link;
    use craft_ui::display::Text;
    use craft_ui::list::{LeadAlign, LeadColumn};
    fn row(key: usize, align: LeadAlign) -> ListRow<'static> {
        let lead = LeadColumn::new("00:00:00:00").align(align).text("1").field(Link::new("In"), |_| {}).field(Link::new("Out"), |_| {});
        ListRow::new(NAMES[key]).lead_column(lead).label_field(Text::new("Caption"), |_| {})
    }
    let (centred, _) = rows_rig(Vec2::new(600.0, 400.0), |key| row(key, LeadAlign::Center));
    let (top, _) = rows_rig(Vec2::new(600.0, 400.0), |key| row(key, LeadAlign::Top));
    let offsets = |fixture: &Fixture| {
        let row = fixture.by_label(NAMES[0]).expect("row").rect;
        let label = fixture.by_label("Caption").expect("label field").rect;
        let first = fixture.by_label("In").expect("first lead field").rect;
        assert!(row.contains_rect(label) && row.contains_rect(first), "the parts stay inside the row");
        (label.top() - row.top(), first.top() - row.top())
    };
    let (centred_label, centred_lead) = offsets(&centred);
    let (top_label, top_lead) = offsets(&top);
    assert!(top_label < centred_label, "the label moves up to the row's top");
    assert!(top_lead <= centred_lead, "the lead lines start no lower");
}

/// The lead text's click target follows the lines where the column paints them: in a top-aligned column taller rows
/// leave the first line at the top, and its target ends at the first hosted field instead of running over it.
#[trial]
fn a_top_aligned_lead_columns_text_target_stops_at_its_first_field() {
    use craft_ui::buttons::Link;
    use craft_ui::display::Text;
    use craft_ui::list::{LeadAlign, LeadColumn};
    fn row(key: usize) -> ListRow<'static> {
        let lead = LeadColumn::new("00:00").align(LeadAlign::Top).text("1").field(Link::new("In"), |_| {});
        let caption = "A long caption that wraps across several lines when its row is narrow, so the row grows well past its lead column and keeps going for a few more lines of words";
        ListRow::new(NAMES[key]).lead_column(lead).label_field(Text::new(caption), |_| {})
    }
    let (fixture, _) = rows_rig(Vec2::new(220.0, 600.0), row);
    let row = fixture.by_label(NAMES[0]).expect("row");
    let field = fixture.by_label("In").expect("the lead field").rect;
    let target = craft_ui::testing::pointer::part_rect_of_node(fixture.ctx(), row.node.into(), craft_behavior::PartKey::new("lead"))
        .expect("the lead text's target");
    let painted = fixture.texts().iter().find(|run| run.text == "1").expect("the lead text is painted").rect;
    assert!(row.rect.bottom() - field.bottom() > field.height(), "the caption makes the row taller than the column: {:?} over {field:?}", row.rect);
    assert!(target.contains_rect(painted), "the target covers the painted lead text: {target:?} round {painted:?}");
    assert!(target.bottom() <= field.top() + 0.5, "the target stops at the field: {target:?} over {field:?}");
}

/// A row with room above its content sets its lead text on the label's line, as it does without that room.
#[trial]
fn a_lead_text_stays_on_the_label_line_under_room_above() {
    let (fixture, _) = rows_rig(Vec2::new(320.0, 400.0), |key| ListRow::new(NAMES[key]).lead_text("12", "999").space_above(true));
    let texts = fixture.texts();
    let lead = texts.iter().find(|run| run.text == "12").expect("the lead text is painted").rect;
    let label = texts.iter().find(|run| run.text == NAMES[0]).expect("the label is painted").rect;
    let row = fixture.by_label(NAMES[0]).expect("row").rect;
    assert!(row.contains_rect(lead), "the lead text is inside the row: {lead:?} in {row:?}");
    assert!((lead.center().y - label.center().y).abs() <= 0.5, "the lead text {lead:?} sits on the label's line {label:?}");
}

/// A partially scrolled row's icon and action targets stay within the list viewport.
#[trial]
fn a_row_scrolled_part_out_keeps_its_part_targets_inside_the_list() {
    use craft_ui::contract::Sizing;
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::primitives::IconSpec;
    use craft_ui::testing::pointer;
    let list_id = Id::NULL.with("clipped-list");
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..20).collect();
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Layers").id(list_id).sizing(Sizing::Content).max_rows(4).show_items(ui, &source, &mut |key, _| {
            ListRow::new(format!("Layer {key}"))
                .automation_key(format!("layer.{key}"))
                .icon(IconSpec::svg(craft_behavior::IconId::new("eye")))
                .trailing_part(TrailingPart::new(0), TrailingFace::disclosure(false), format!("Action {key}"))
        });
    });
    fixture.room(Vec2::new(320.0, 240.0)).settle();
    let list = fixture.node_of(list_id).expect("the list").rect;
    let first = fixture.by_label("Layer 0").expect("first row").rect;
    fixture.frame(vec![pointer::moved(list.center()), pointer::wheel(-first.height() / 2.0)]).settle();
    let row = fixture.by_label("Layer 0").expect("partially visible row");
    assert!(row.rect.height() < first.height() && row.rect.bottom() > list.top(), "the row is partly visible");
    let action = fixture.by_label("Action 0").expect("action");
    assert!(list.contains_rect(action.rect), "part target is clipped to the viewport: {:?} in {list:?}", action.rect);
    for part in [craft_behavior::PartKey::new("icon").into(), TrailingPart::new(0).part()] {
        let rect = pointer::part_rect_of_node(fixture.ctx(), row.node.into(), part).expect("the part's hit rect");
        assert!(list.contains_rect(rect), "part hit rect is clipped to the viewport: {rect:?} in {list:?}");
    }
}

/// The list's id, which a rename request names.
fn list_id() -> Id {
    Id::NULL.with("rows")
}

/// A list of the three rows whose rename draft is `draft`, and what it reported.
fn rig(draft: fn(&usize) -> Option<String>) -> (Fixture, Events) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let list = List::new("Artboards").id(list_id()).rename(true).rename_draft(draft);
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    (fixture, seen)
}

#[trial]
fn list_row_declares_and_accepts_access_click() {
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::options("Artboards").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).option());
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let row = fixture.by_label(NAMES[1]).expect("the row");
    assert!(fixture.tree().declares_key(row.node, Declared::Click), "the row offers Click to automation");
    seen.borrow_mut().clear();
    fixture.access(AccessActionKind::Click, &row).settle();
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "Click selects the row");
}

#[trial]
fn access_click_activates_a_single_click_list_row() {
    use craft_ui::contract::ActivateOn;
    use craft_ui::testing::focus::AccessActionKind;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Rows").activate(ActivateOn::Click).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let row = fixture.by_label(NAMES[1]).expect("the row");
    seen.borrow_mut().clear();
    fixture.access(AccessActionKind::Click, &row).settle();
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(1))));
}

#[trial]
fn accessibility_click_respects_current_toggle_availability() {
    use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, ItemSource};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;
    use std::cell::Cell;

    const CHECK: ColumnKey = ColumnKey::new("include");
    const NAME: ColumnKey = ColumnKey::new("name");
    struct Source {
        row_enabled: bool,
        toggle_enabled: bool,
    }
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            1
        }
        fn key(&self, _: usize) -> usize {
            0
        }
        fn enabled(&self, _: usize) -> bool {
            self.row_enabled
        }
    }
    impl ItemSource<usize> for Source {
        fn toggle_enabled(&self, _: usize, _: &ColumnKey) -> bool {
            self.toggle_enabled
        }
    }

    let enabled = Rc::new(Cell::new((true, true, true)));
    let gates = enabled.clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (list_enabled, row_enabled, toggle_enabled) = gates.get();
        let source = Source { row_enabled, toggle_enabled };
        let columns = vec![ColumnSpec::toggle(CHECK, "", ToggleColumn::default()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let out = List::new("Plates").enabled(list_enabled).columns(columns).show_items(ui, &source, &mut |_, icx| {
            ListRow::new("Cyan").cells(icx.cells()).toggle(ToggleCell::check(CHECK, ToggleState::Off, "Show {row}"))
        });
        held.borrow_mut().extend(out.events);
    });
    for (list_enabled, row_enabled, toggle_enabled, denied) in
        [(false, true, true, "disabled list"), (true, false, true, "disabled row"), (true, true, false, "locked toggle")]
    {
        enabled.set((true, true, true));
        fixture.settle();
        let cell = fixture.by_label("Show Cyan").expect("the toggle");
        assert!(fixture.tree().declares_key(cell.node, Declared::Click));
        seen.borrow_mut().clear();
        enabled.set((list_enabled, row_enabled, toggle_enabled));
        fixture.access(AccessActionKind::Click, &cell).settle();
        assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Toggle(_))), "accessibility toggled a {denied}");
        let cell = fixture.by_label("Show Cyan").expect("disabled toggle remains visible to accessibility");
        assert!(!fixture.tree().declares_key(cell.node, Declared::Click), "{denied} still offers accessibility Click");
    }
    enabled.set((true, true, true));
    fixture.settle();
    let cell = fixture.by_label("Show Cyan").expect("the enabled toggle");
    seen.borrow_mut().clear();
    fixture.access(AccessActionKind::Click, &cell).settle();
    assert_eq!(seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Toggle(_))).count(), 1);
}

#[trial]
fn accessibility_actions_respect_a_section_headings_availability() {
    use craft_behavior::{DisplayOrder, ItemSource};
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;
    use std::borrow::Cow;
    use std::cell::Cell;

    const ROWS: [&str; 2] = ["Inks", "Cyan"];
    struct Source {
        heading_enabled: bool,
    }
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            ROWS.len()
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn has_children(&self, at: usize) -> bool {
            at == 0
        }
        fn is_section(&self, at: usize) -> bool {
            at == 0
        }
        fn section_stop(&self, at: usize) -> bool {
            at == 0
        }
        fn section_stops_before(&self, at: usize) -> usize {
            usize::from(at > 0)
        }
        fn enabled(&self, at: usize) -> bool {
            at != 0 || self.heading_enabled
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(ROWS[at]))
        }
    }
    impl ItemSource<usize> for Source {}

    let enabled = Rc::new(Cell::new((true, true)));
    let gates = enabled.clone();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (list_enabled, heading_enabled) = gates.get();
        let source = Source { heading_enabled };
        let out = List::new("Plates").enabled(list_enabled).show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key]));
        held.borrow_mut().extend(out.events);
    });
    let acted = |event: &CollectionEvent<usize, RowEvent>| {
        matches!(
            event,
            CollectionEvent::Activate(_) | CollectionEvent::Open(_) | CollectionEvent::Selection { .. } | CollectionEvent::LeadMoved { .. }
        )
    };
    for (list_enabled, heading_enabled, denied) in [(false, true, "disabled list"), (true, false, "disabled section")] {
        enabled.set((true, true));
        fixture.settle();
        let heading = fixture.by_label("Inks").expect("the heading");
        assert!(fixture.tree().declares_key(heading.node, Declared::Click));
        seen.borrow_mut().clear();
        enabled.set((list_enabled, heading_enabled));
        fixture.access(AccessActionKind::Click, &heading).settle();
        fixture.access(AccessActionKind::Expand, &heading).settle();
        assert!(!seen.borrow().iter().any(acted), "accessibility acted on the heading of a {denied}: {:?}", seen.borrow());
        let heading = fixture.by_label("Inks").expect("disabled heading remains visible to accessibility");
        assert!(!fixture.tree().declares_key(heading.node, Declared::Click), "the heading of a {denied} still offers accessibility Click");
    }
    enabled.set((true, true));
    fixture.settle();
    let row = fixture.by_label("Cyan").expect("the row");
    seen.borrow_mut().clear();
    enabled.set((false, true));
    fixture.access(AccessActionKind::Click, &row).settle();
    assert!(!seen.borrow().iter().any(acted), "accessibility acted on a row of a disabled list: {:?}", seen.borrow());
    enabled.set((true, true));
    fixture.settle();
    let heading = fixture.by_label("Inks").expect("the enabled heading");
    seen.borrow_mut().clear();
    fixture.access(AccessActionKind::Click, &heading).settle();
    fixture.access(AccessActionKind::Expand, &heading).settle();
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(0))), "Click activates the enabled heading");
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Open(_))), "Expand opens the enabled heading");
}

/// The rects of the three rows of a list shown with `rows`.
fn row_rects(rows: RowHeight) -> Vec<egui::Rect> {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        List::new("Artboards").row_height(rows).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    NAMES.iter().map(|name| fixture.by_label(name).expect("the row's node").rect).collect()
}

/// Text rows are shorter than control-high rows, in the layout and in each row's own height.
#[trial]
fn text_rows_are_shorter_than_control_rows() {
    let (control, text) = (row_rects(RowHeight::Control), row_rects(RowHeight::Text));
    for (control, text) in control.iter().zip(&text) {
        assert!(text.height() < control.height(), "a text row is shorter: {text:?} against {control:?}");
    }
    assert!(text[2].top() - text[0].top() < control[2].top() - control[0].top(), "text rows follow each other closer");
}

/// The rects of the three rows of a list shown in `place`.
fn placed_rects(place: ControlPlace) -> Vec<egui::Rect> {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(place);
            },
            |ui| {
                let keys = [0_usize, 1, 2];
                let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
                List::new("Places").natural_height(true).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            },
        );
    });
    fixture.room(Vec2::new(300.0, 300.0));
    fixture.settle();
    NAMES.iter().map(|name| fixture.by_label(name).expect("the row's node").rect).collect()
}

/// A page's own list of places in the side menu's place stands its rows taller than the same list elsewhere, as the
/// menu's buttons stand, so Open's places and Export's tasks read as places.
#[trial]
fn a_list_in_a_side_menu_has_taller_place_rows() {
    let (standard, side) = (placed_rects(ControlPlace::Standard), placed_rects(ControlPlace::SideMenu));
    for (standard, side) in standard.iter().zip(&side) {
        assert!(side.height() > standard.height(), "a side-menu row is taller: {side:?} against {standard:?}");
    }
}

/// The rect of a list row with a thumbnail of `size` and the thumbnail's rect (the rect it paints into, inside its
/// frame), with the tokens' small, medium and large thumbnail sides, the thumbnail padding and a thumbnail row's least
/// height.
fn thumb_row(size: craft_ui::list::ThumbSize) -> (egui::Rect, egui::Rect, [f32; 3], f32, f32) {
    use craft_ui::runtime::env::Env;
    use std::cell::Cell;
    let painted = Rc::new(Cell::new(egui::Rect::NOTHING));
    let read = Rc::new(Cell::new(([0.0_f32; 3], 0.0_f32, 0.0_f32, 0.0_f32)));
    let (held, tokens) = (painted.clone(), read.clone());
    let mut fixture = Fixture::new(move |ui| {
        let env = Env::of(ui);
        let all = env.tokens.tokens();
        let thumb = &all.size.thumb;
        let least = all.size.control.md + all.space.pad.regular;
        tokens.set(([thumb.sm, thumb.md, thumb.lg], all.space.gap.stack, least, all.stroke.thin));
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let held = held.clone();
            ListRow::new(NAMES[*key]).thumb(size, move |_, rect| held.set(rect))
        });
    });
    fixture.room(Vec2::new(300.0, 400.0));
    fixture.settle();
    let row = fixture.by_label(NAMES[0]).expect("the row's node").rect;
    let (sides, pad, least, frame) = read.get();
    (row, painted.get().expand(frame), sides, pad, least)
}

/// A custom thumbnail size is the row's height, and the row's square thumbnail grows with it point for point.
#[trial]
fn a_custom_thumbnail_size_sets_the_row_height_and_its_thumbnail() {
    use craft_ui::list::{ThumbPoints, ThumbSize};
    let (small, large) = (ThumbPoints::new(40), ThumbPoints::new(64));
    let (row, thumb, ..) = thumb_row(ThumbSize::Custom(small));
    let (taller, larger, ..) = thumb_row(ThumbSize::Custom(large));
    assert_eq!(row.height(), f32::from(small.get()), "the row is as high as its size: {row:?}");
    assert_eq!(taller.height(), f32::from(large.get()), "the row is as high as its size: {taller:?}");
    assert!(row.contains_rect(thumb) && thumb.height() < row.height(), "the thumbnail lies inside its row: {row:?} {thumb:?}");
    assert_eq!(thumb.width(), thumb.height(), "the thumbnail is square: {thumb:?}");
    assert_eq!(larger.height() - thumb.height(), taller.height() - row.height(), "the thumbnail grows as the row does: {thumb:?} {larger:?}");
}

/// A custom thumbnail size outside its range is clamped into it, so a row is drawn at the nearest size it takes.
#[trial]
fn a_custom_thumbnail_size_is_clamped_to_its_range() {
    use craft_ui::list::{ThumbPoints, ThumbSize};
    assert_eq!(ThumbPoints::new(0).get(), ThumbPoints::MIN, "below the range is the least size");
    assert_eq!(ThumbPoints::from(u16::MAX).get(), ThumbPoints::MAX, "above the range is the largest size");
    let (least, ..) = thumb_row(ThumbSize::Custom(ThumbPoints::new(1)));
    let (most, ..) = thumb_row(ThumbSize::Custom(ThumbPoints::new(u16::MAX)));
    assert_eq!(most.height(), f32::from(ThumbPoints::MAX), "the tallest row is the largest size: {most:?}");
    let (at_least, ..) = thumb_row(ThumbSize::Custom(ThumbPoints::new(ThumbPoints::MIN)));
    assert_eq!(least.height(), at_least.height(), "a size below the range draws as the least size: {least:?}");
    let (small, ..) = thumb_row(ThumbSize::Small);
    assert!(least.height() < small.height(), "the least size is shorter than a small thumbnail's row: {least:?} {small:?}");
}

/// The named thumbnail sizes keep their rows: without a thumbnail a row is a plain row's height, and with one it is the
/// token side with the thumbnail padding, at least a thumbnail row's least height.
#[trial]
fn the_named_thumbnail_sizes_keep_their_row_heights() {
    use craft_ui::list::ThumbSize;
    let plain = row_rects(RowHeight::Control)[0];
    let (none, ..) = thumb_row(ThumbSize::None);
    assert_eq!(none.height(), plain.height(), "no thumbnail keeps a plain row: {none:?} {plain:?}");
    for (at, size) in [ThumbSize::Small, ThumbSize::Medium, ThumbSize::Large].into_iter().enumerate() {
        let (row, thumb, sides, pad, least) = thumb_row(size);
        assert_eq!(row.height(), (sides[at] + pad).max(least), "{size:?} keeps its row height: {row:?}");
        assert_eq!(thumb.height(), sides[at], "{size:?} keeps its token side: {thumb:?}");
    }
}

/// The ink an inked thumbnail of a row gets, with `hue` aimed at a part of the row, or none.
fn thumb_ink(hue: Option<craft_ui::list::HueTarget>) -> craft_ui::style::StyleColor {
    use craft_ui::list::ThumbSize;
    use craft_ui::style::DataColor;
    use std::cell::Cell;
    let seen = Rc::new(Cell::new(None));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Bookmarks").show_items(ui, &source, &mut |key, _| {
            let held = held.clone();
            let row = ListRow::new(NAMES[*key]).thumb_inked(ThumbSize::Medium, move |_, _, ink| {
                held.set(Some(ink));
                true
            });
            match hue {
                Some(target) => row.hue(DataColor::new(egui::Color32::from_rgb(0xd0, 0x30, 0x30)), target),
                None => row,
            }
        });
    });
    fixture.room(Vec2::new(300.0, 400.0));
    fixture.settle();
    seen.get().unwrap_or_else(|| panic!("the inked thumbnail was painted"))
}

/// An inked thumbnail takes the ink of the row's own icon, so a data hue aimed at the icon inks a glyph painted in it
/// too, and a hue aimed at the label leaves it alone.
#[trial]
fn an_inked_thumbnail_takes_the_hue_aimed_at_the_rows_icon() {
    use craft_ui::list::HueTarget;
    let plain = thumb_ink(None);
    assert_ne!(thumb_ink(Some(HueTarget::Icon)), plain, "a hue aimed at the icon inks the thumbnail's glyph");
    assert_eq!(thumb_ink(Some(HueTarget::Label)), plain, "a hue aimed at the label leaves the thumbnail's glyph in the row's ink");
}

/// The text the rename field of `row` opens with.
fn opened_with(draft: fn(&usize) -> Option<String>, row: usize) -> Option<String> {
    let (mut fixture, seen) = rig(draft);
    request_rename(fixture.ctx(), list_id(), &row);
    fixture.settle();
    seen.borrow().iter().find_map(|event| match event {
        CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(rename), .. }) => Some(rename.name.clone()),
        _ => None,
    })
}

/// A rename draft replaces the row's text in the field it opens; without one the field holds the row's name.
#[trial]
fn a_rename_draft_opens_the_field_with_it_and_without_one_the_field_holds_the_name() {
    let empty_for_first: fn(&usize) -> Option<String> = |row| (*row == 0).then(String::new);
    assert_eq!(opened_with(empty_for_first, 0).as_deref(), Some(""), "the draft opens the field empty");
    assert_eq!(opened_with(empty_for_first, 1).as_deref(), Some(NAMES[1]), "a row without a draft opens with its name");
}

/// The rename field caps no name length: a name typed past the text field's usual 1,024 characters is kept whole, and
/// Enter commits all of it.
#[trial]
fn the_rename_field_accepts_a_name_longer_than_a_thousand_characters() {
    const LONG: usize = 1_500;
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    fixture.type_text(&"x".repeat(LONG));
    fixture.settle();
    fixture.key(egui::Key::Enter, egui::Modifiers::NONE);
    fixture.settle();
    let committed: Vec<usize> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.chars().count()),
            _ => None,
        })
        .collect();
    assert_eq!(committed, [LONG], "the whole name was committed, none of it cut");
}

/// A screen reader's value set on a row's open rename editor (AccessKit `SetValue` with text) renames the row, as a
/// typed name and Enter do: the value arrives as one step, which the rename takes as its commit.
#[trial]
fn an_accessibility_value_set_on_the_rename_editor_renames_the_row() {
    use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, TreeId};
    const NAME: &str = "Renamed by a screen reader";
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let editor = fixture.tree().focused_key();
    let set = ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: NodeId(editor.raw()),
        data: Some(ActionData::Value(NAME.into())),
    };
    fixture.frame(vec![egui::Event::AccessKitActionRequest(set)]).settle();
    let renamed = seen.borrow().iter().any(|event| {
        matches!(event, CollectionEvent::Rename(EditEvent::Commit { before: Mixed::Same(before), after, .. })
            if before.name == NAMES[0] && after.name == NAME)
    });
    assert!(renamed, "the value set renames the first row: {:?}", seen.borrow());
}

/// The shapes drawn wholly inside a small square around `at`: an icon's, not a row fill's.
fn drawn_at(shapes: &[egui::Shape], at: egui::Pos2) -> usize {
    let square = egui::Rect::from_center_size(at, Vec2::splat(24.0));
    shapes.iter().filter(|shape| square.contains_rect(shape.visual_bounding_rect())).count()
}

/// A list's row menu button shows on the selected row and on the hovered one, not on another; a click on it asks for
/// that row's menu.
#[trial]
fn the_row_menu_button_shows_on_the_hovered_and_selected_rows_and_asks_for_the_row_menu() {
    use craft_behavior::Selection;
    use craft_ui::contract::Bind;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let list = List::new("Artboards").selection(Bind::given(Selection::single(1))).row_menu();
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    // Every row exposes its button, shown or not (L-200): a reader that cannot hover still reaches it.
    let button = |fixture: &Fixture, row: usize| fixture.by_label(&format!("More ({})", NAMES[row])).map(|node| node.center());
    let [first, second, third] = [0, 1, 2].map(|row| button(&fixture, row).expect("each row exposes its menu button"));
    let rest = fixture.frame_shapes();
    assert!(drawn_at(&rest, second) > 0, "the selected row shows its button");
    assert_eq!(drawn_at(&rest, first), 0, "a row neither hovered nor selected shows none");
    fixture.frame(vec![craft_ui::testing::pointer::moved(third)]);
    let hovered = fixture.frame_shapes();
    assert!(drawn_at(&hovered, third) > 0, "the hovered row shows its button");
    assert_eq!(drawn_at(&hovered, first), 0, "another row still shows none");
    seen.borrow_mut().clear();
    fixture.click_at(first).settle();
    assert!(
        seen.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(request) if request.key == 0)),
        "a click on the button asks for its row's menu"
    );
}

/// A pointer that rested on one row and moves onto the next reports the rest of that row too, also when the first pass
/// after the first rest already has the pointer on the next row.
#[trial]
fn a_pointer_resting_on_the_next_row_after_a_rest_reports_it_too() {
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::options("Artboards").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).option());
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let center = |fixture: &Fixture, row: usize| fixture.by_label(NAMES[row]).expect("each row shows").rect.center();
    let (first, second) = (center(&fixture, 0), center(&fixture, 1));
    let rests = |seen: &Events| -> Vec<usize> {
        seen.borrow().iter().filter_map(|event| if let CollectionEvent::Rested(key) = event { Some(*key) } else { None }).collect()
    };
    fixture.frame(vec![pointer::moved(first)]);
    fixture.advance(DELAY);
    fixture.frame(vec![]);
    assert_eq!(rests(&seen), [0], "the rest on the first row is reported");
    fixture.frame(vec![pointer::moved(second)]);
    fixture.advance(DELAY);
    fixture.frame(vec![]);
    assert_eq!(rests(&seen), [0, 1], "the rest on the next row is reported too");
}

/// A right-click on a row's thumbnail asks for the row's menu and names the thumbnail. With command clicks on, a
/// Cmd/Ctrl click on a row's label or on its thumbnail is a command on the row and leaves the selection alone.
#[trial]
fn pointer_commands_name_the_thumbnail_and_leave_the_selection() {
    use craft_ui::list::{ThumbSize, ThumbTarget};
    use craft_ui::testing::pointer;
    use egui::{Modifiers, Rect};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let thumbs = Rc::new(RefCell::new([Rect::NOTHING; 3]));
    let (held, painted) = (seen.clone(), thumbs.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Channels").command_click(true).show_items(ui, &source, &mut |key, _| {
            let (at, painted) = (*key, painted.clone());
            ListRow::new(NAMES[*key]).thumb(ThumbSize::Medium, move |_, rect| painted.borrow_mut()[at] = rect)
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let thumb = |at: usize| thumbs.borrow()[at].center();
    // The pointer rests on the thumbnail after the release, or leaves the list in the same pass.
    for rests_at in [thumb(1), thumb(1) + Vec2::new(0.0, 400.0)] {
        seen.borrow_mut().clear();
        fixture.advance(1.0).frame(vec![pointer::moved(thumb(1)), pointer::secondary(thumb(1), true)]);
        fixture.frame(vec![pointer::secondary(thumb(1), false), pointer::moved(rests_at)]).settle();
        let menu = seen.borrow().iter().find_map(|event| match event {
            CollectionEvent::ContextMenu(request) => Some((request.key, request.part.and_then(ThumbTarget::of_part))),
            _ => None,
        });
        assert_eq!(menu, Some((1, Some(ThumbTarget::First))), "the right-click on the thumbnail asks for the row's menu and names it");
    }

    seen.borrow_mut().clear();
    let label = fixture.by_label(NAMES[0]).expect("the first row").rect.right_center() - Vec2::new(20.0, 0.0);
    fixture.hold(Modifiers::COMMAND).click_at(label).settle();
    fixture.click_at(thumb(2)).settle();
    fixture.hold(Modifiers::NONE);
    let commands: Vec<usize> =
        seen.borrow().iter().filter_map(|event| if let CollectionEvent::CommandClick { key, .. } = event { Some(*key) } else { None }).collect();
    assert_eq!(commands, [0, 2], "a Cmd/Ctrl click on the label and one on the thumbnail are commands on their rows");
    assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "the selection is left alone");
}

/// A Shift click on a thumbnail that picks ranges as one on the row's label does. In a list whose picks are kept beside
/// the current item, it leaves the lead, which the host follows, so the range starts at the current item.
#[trial]
fn a_shift_click_on_a_picking_thumbnail_ranges_from_before_the_press() {
    use craft_behavior::SelectionChange;
    use craft_ui::contract::SelectMode;
    use craft_ui::list::ThumbSize;
    use egui::{Modifiers, Rect};
    use std::cell::Cell;
    for beside in [false, true] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let thumbs = Rc::new(RefCell::new([Rect::NOTHING; 3]));
        let (held, painted) = (seen.clone(), thumbs.clone());
        let current = Cell::new(0_usize);
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let mut list = List::new("Pages").select(SelectMode::Multi).thumb_modified_picks(true).picks_beside_current(beside);
            if beside {
                list = list.current(Some(current.get()));
            }
            let out = list.show_items(ui, &source, &mut |key, _| {
                let (at, painted) = (*key, painted.clone());
                ListRow::new(NAMES[*key]).thumb(ThumbSize::Medium, move |_, rect| painted.borrow_mut()[at] = rect)
            });
            for event in &out.events {
                if let CollectionEvent::LeadMoved { key, .. } = event {
                    current.set(*key);
                }
            }
            held.borrow_mut().extend(out.events);
        });
        fixture.settle();
        let thumb = thumbs.borrow()[2].center();
        fixture.hold(Modifiers::SHIFT).click_at(thumb).settle();
        fixture.hold(Modifiers::NONE);
        let picked: Vec<Vec<usize>> = seen
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } => Some(keys.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(picked, [vec![0, 1, 2]], "beside current {beside}: the range starts before the row clicked");
    }
}

/// A thumbnail that acts as a button (a layer's content, which opens its effect stack) takes keyboard focus as a
/// button that reads out the expanded state its host gives; Enter there is its click, and the focus stays on it
/// through the host's change; the menu key there asks for the row's menu and names the thumbnail, as a right-click on
/// it does.
#[trial]
fn a_thumbnail_button_takes_the_focus_enter_and_the_menu_key() {
    use craft_ui::contract::Role;
    use craft_ui::list::{ThumbSize, ThumbTarget};
    use craft_ui::testing::focus::{AccessActionKind, key_release};
    use craft_ui::testing::input::{key_press, key_repeat};
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let open = Rc::new(Cell::new(false));
    let (held, shown) = (seen.clone(), open.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let expanded = shown.get();
        let out = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            ListRow::new(NAMES[*key])
                .thumb(ThumbSize::Medium, |_, _| {})
                .thumb_name(ThumbTarget::First, "Content of {row}", None)
                .thumb_button(ThumbTarget::First, Some(expanded && *key == 0))
        });
        for event in &out.events {
            if let CollectionEvent::Item(0, RowEvent::ThumbClicked { target: ThumbTarget::First, .. }) = event {
                shown.set(!shown.get());
            }
        }
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let name = format!("Content of {}", NAMES[0]);
    let thumb = fixture.by_label(&name).expect("the thumbnail is a named node");
    {
        let tree = fixture.tree();
        assert_eq!(tree.role_of(thumb.node), Some(Role::BUTTON), "a thumbnail that is a button reads as one");
        assert_eq!(tree.expanded_of(thumb.node), Some(false), "it reads out that what it opens is closed");
    }
    fixture.access(AccessActionKind::Focus, &thumb).settle();
    assert_eq!(fixture.tree().focused_key(), thumb.node, "the thumbnail takes the focus");

    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).settle();
    assert!(open.get(), "Enter on the focused thumbnail is its click");
    fixture.frame(vec![key_repeat(Key::Enter, Modifiers::NONE)]).settle();
    assert!(open.get(), "a repeat of the held Enter does not click it again");
    fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]).settle();
    let thumb = fixture.by_label(&name).expect("the thumbnail stays");
    {
        let tree = fixture.tree();
        assert_eq!(tree.expanded_of(thumb.node), Some(true), "it reads out the state its host changed");
        assert_eq!(tree.focused_key(), thumb.node, "the focus stays on the thumbnail");
    }

    seen.borrow_mut().clear();
    fixture.key(Key::F10, Modifiers::SHIFT).settle();
    let menu = seen.borrow().iter().find_map(|event| match event {
        CollectionEvent::ContextMenu(request) => Some((request.key, request.part.and_then(ThumbTarget::of_part))),
        _ => None,
    });
    assert_eq!(menu, Some((0, Some(ThumbTarget::First))), "the menu key on the focused thumbnail asks for its row's menu and names it");
}

/// A thumbnails-only row is its thumbnails: no label band, so it is narrower than a plain row, it paints no label, and
/// the label is still its accessible name.
#[trial]
fn a_thumbnails_only_row_is_as_wide_as_its_thumbnails_and_named_by_its_label() {
    use craft_ui::list::ThumbSize;
    use egui::Rect;
    use std::cell::Cell;
    let (only, plain) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(Rect::NOTHING)));
    let (only_in, plain_in) = (only.clone(), plain.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Masks").show_items(ui, &source, &mut |key, _| {
            let at = *key;
            let (only, plain) = (only_in.clone(), plain_in.clone());
            let row = ListRow::new(NAMES[at]).thumb(ThumbSize::Medium, move |_, rect| if at == 0 { only.set(rect) } else { plain.set(rect) });
            if at == 0 { row.thumbnails_only() } else { row }
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let (row, other) =
        (fixture.by_label(NAMES[0]).expect("the row is named by its label").rect, fixture.by_label(NAMES[1]).expect("the plain row").rect);
    let picture = only.get();
    assert!(row.contains_rect(picture), "the row holds its thumbnail: {row:?} {picture:?}");
    assert!(row.width() < other.width(), "the row is no wider than its thumbnails: {} vs {}", row.width(), other.width());
    assert!(
        row.width() < 2.0 * picture.width() && row.height() < 2.0 * picture.height(),
        "the row is as large as its thumbnail: {row:?} {picture:?}"
    );
    let texts = fixture.texts();
    assert!(!texts.iter().any(|text| text.text == NAMES[0]), "the row paints no label");
    assert!(texts.iter().any(|text| text.text == NAMES[1]), "the plain row paints its label");
}

/// A thumbnails-only row keeps room round its thumbnails for the frame of its targeted thumbnail, which lies outside
/// the thumbnail: the four corner brackets, or the ring, are drawn whole inside the row's clip, for the first
/// thumbnail and for an extra one, including fractional slot sizes in both directions. A row with no visible target
/// keeps no room.
#[trial]
fn a_thumbnails_only_row_draws_its_target_frame_whole_inside_its_clip() {
    use craft_ui::list::{ThumbSize, ThumbTarget, ThumbTargetLook};
    use egui::Rect;
    use std::cell::Cell;
    let framed = |target: Option<ThumbTarget>, look: ThumbTargetLook, scale: f32, rtl: bool| {
        let thumbs = Rc::new(Cell::new([Rect::NOTHING; 2]));
        let held = thumbs.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let _ = List::new("Masks").show_items(ui, &source, &mut |_, _| {
                let (first, extra) = (held.clone(), held.clone());
                let row = ListRow::new(NAMES[0])
                    .thumbnails_only()
                    .thumb(ThumbSize::Large, move |_, rect| first.set([rect, first.get()[1]]))
                    .extra_thumb(move |_, rect| extra.set([extra.get()[0], rect]))
                    .thumb_target_look(look)
                    .thumb_scale(scale);
                match target {
                    Some(target) => row.thumb_target(target),
                    None => row,
                }
            });
        });
        if rtl {
            fixture.direction(craft_i18n::Direction::Rtl);
        }
        fixture.room(Vec2::new(300.0, 200.0));
        fixture.settle();
        let row = fixture.by_label(NAMES[0]).expect("the row").rect;
        let [first, extra] = thumbs.get();
        // A thumbnail's frame lies just outside its picture; a target's frame lies outside that.
        let targeted = match target {
            Some(ThumbTarget::Extra(_)) => extra,
            _ => first,
        }
        .expand(2.0);
        let near = targeted.expand(8.0);
        let marks: Vec<(Rect, Rect)> = fixture
            .frame_clipped_shapes()
            .into_iter()
            .filter(|(_, shape)| {
                let bounds = shape.visual_bounding_rect();
                let bracket = matches!(shape, egui::Shape::Path(path) if !path.closed && path.points.len() == 3);
                let ring = matches!(shape, egui::Shape::Rect(_)) && bounds.contains_rect(targeted) && bounds.width() > targeted.width() + 1.0;
                near.contains_rect(bounds) && (bracket || ring)
            })
            .map(|(clip, shape)| (clip, shape.visual_bounding_rect()))
            .collect();
        (row, first.union(extra), marks)
    };
    for target in [ThumbTarget::First, ThumbTarget::Extra(0)] {
        for (look, count) in [(ThumbTargetLook::Brackets, 4), (ThumbTargetLook::Ring, 1)] {
            for (scale, rtl) in [(1.0, false), (0.703125, false), (0.72, false), (0.51, false), (0.703125, true), (0.72, true)] {
                let (row, _, marks) = framed(Some(target), look, scale, rtl);
                let case = format!("{target:?} {look:?}, scale {scale}, right to left {rtl}");
                assert_eq!(marks.len(), count, "{case}: the target's frame is drawn: {marks:?}");
                for (clip, bounds) in &marks {
                    assert!(clip.contains_rect(*bounds), "{case}: the frame {bounds:?} is drawn whole inside the clip {clip:?}");
                    assert!(row.contains_rect(*bounds), "{case}: the frame {bounds:?} lies inside the row {row:?}");
                }
            }
        }
    }
    for target in [None, Some(ThumbTarget::Extra(8))] {
        let (row, pictures, marks) = framed(target, ThumbTargetLook::Brackets, 1.0, false);
        assert!(marks.is_empty(), "a row with no visible target draws no frame: {marks:?}");
        // The pictures lie inside their slots' frames, a thin line on each side.
        let slots = pictures.expand(1.0);
        assert!(
            (row.width() - slots.width()).abs() < 0.5 && (row.height() - slots.height()).abs() < 0.5,
            "a row with no visible target is as large as its thumbnails: {row:?} {slots:?}"
        );
    }
}

/// A thumbnails-only row keeps its width in the frames that place it without measuring it, and a press past its
/// thumbnails is a press on no row: only a press on the row picks it.
#[trial]
fn a_press_past_a_thumbnails_only_row_picks_nothing() {
    use craft_ui::list::ThumbSize;
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Masks").show_items(ui, &source, &mut |key, _| {
            let row = ListRow::new(NAMES[*key]).thumb(ThumbSize::Medium, |_, _| {});
            if *key == 0 { row.thumbnails_only() } else { row }
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    fixture.idle(3);
    let (row, other) = (fixture.by_label(NAMES[0]).expect("the row").rect, fixture.by_label(NAMES[1]).expect("the plain row").rect);
    assert!(row.width() < other.width(), "the row stays as wide as its thumbnails: {row:?} {other:?}");
    let picks = |seen: &Events| seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Selection { .. })).count();
    seen.borrow_mut().clear();
    fixture.click_at(egui::pos2(row.right() + 20.0, row.center().y)).settle();
    assert_eq!(picks(&seen), 0, "a press past the thumbnails picks no row: {:?}", seen.borrow());
    fixture.click_at(row.center()).settle();
    assert!(picks(&seen) > 0, "a press on the row picks it: {:?}", seen.borrow());
}

/// A drag on a thumbnail that carries a part drag starts with the primary button only: a secondary and a middle drag
/// start no session and report no `PartDrag`.
#[trial]
fn a_part_drag_starts_only_with_the_primary_button() {
    use craft_ui::list::{RowDragSpot, ThumbSize, ThumbTarget};
    use craft_ui::testing::pointer;
    use egui::{Event, Pos2, Rect};
    use std::cell::Cell;
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let picture = Rc::new(Cell::new(Rect::NOTHING));
    let (held, painted) = (seen.clone(), picture.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let painted = painted.clone();
            ListRow::new(NAMES[*key])
                .thumb(ThumbSize::Medium, move |_, rect| painted.set(rect))
                .part_drag(RowDragSpot::Thumb(ThumbTarget::First), 7_u32)
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let from = picture.get().center();
    let primary: fn(Pos2, bool) -> Event = |at, down| if down { pointer::press(at) } else { pointer::release(at) };
    let buttons: [fn(Pos2, bool) -> Event; 3] = [pointer::secondary, pointer::middle, primary];
    let mut started = Vec::new();
    for button in buttons {
        seen.borrow_mut().clear();
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![button(from, true)]);
        for step in 1..=4 {
            fixture.frame(vec![pointer::moved(from + Vec2::new(10.0 * step as f32, 0.0))]);
        }
        fixture.frame(vec![button(from + Vec2::new(40.0, 0.0), false)]);
        fixture.settle();
        started.push(seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Item(_, RowEvent::PartDrag(_)))).count());
    }
    assert_eq!(started[..2], [0, 0], "a secondary and a middle drag start no part drag");
    assert!(started[2] > 0, "the primary drag starts it");
}

/// A list of the three rows with `primary_picks` set to `on`, and what it reported.
fn picks_rig(on: bool) -> (Fixture, Events) {
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Brushes").primary_picks(on).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    (fixture, seen)
}

/// The picks among `seen`.
fn picks_in(seen: &Events) -> usize {
    seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Selection { .. })).count()
}

/// With `menu_moves_lead(false)` neither a secondary nor a middle press on a row moves the lead, also where they pick.
#[trial]
fn only_a_primary_press_moves_the_lead_where_a_menu_does_not() {
    use craft_ui::testing::pointer;
    for moves in [true, false] {
        let seen: Events = Rc::new(RefCell::new(Vec::new()));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Brushes").menu_moves_lead(moves).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            held.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(300.0, 200.0)).settle();
        let leads = |fixture: &mut Fixture, row: usize, button: fn(egui::Pos2, bool) -> egui::Event| {
            let at = fixture.by_label(NAMES[row]).expect("the row").rect.center();
            seen.borrow_mut().clear();
            fixture.frame(vec![pointer::moved(at), button(at, true)]).frame(vec![button(at, false)]).idle(1);
            seen.borrow().iter().any(|event| matches!(event, CollectionEvent::LeadMoved { key, .. } if *key == row))
        };
        assert_eq!(leads(&mut fixture, 1, pointer::middle), moves, "a middle press");
        assert_eq!(leads(&mut fixture, 2, pointer::secondary), moves, "a secondary press");
    }
}

/// A list with `primary_picks` picks a row on a primary press only: a secondary press asks for the row's menu and
/// leaves the selection, and a middle press picks nothing. Without it, the secondary press picks the row it lands on.
#[trial]
fn a_primary_picks_list_picks_a_row_on_a_primary_press_only() {
    use craft_ui::testing::pointer;
    use egui::{Event, Pos2};
    /// A press and release of `button` on the second row: the picks it made and whether it asked for the row's menu.
    fn press(on: bool, button: fn(Pos2, bool) -> Event) -> (usize, bool) {
        let (mut fixture, seen) = picks_rig(on);
        let at = fixture.by_label(NAMES[1]).expect("the row").rect.center();
        seen.borrow_mut().clear();
        fixture.frame(vec![pointer::moved(at), button(at, true)]);
        fixture.frame(vec![button(at, false)]).settle();
        let menu = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(request) if request.key == 1));
        (picks_in(&seen), menu)
    }
    let (picked, _) = press(false, pointer::secondary);
    assert!(picked > 0, "without primary_picks a secondary press picks the row");
    let (picked, menu) = press(true, pointer::secondary);
    assert_eq!(picked, 0, "with primary_picks a secondary press picks no row");
    assert!(menu, "the secondary press still asks for the row's menu");
    let (picked, _) = press(true, pointer::middle);
    assert_eq!(picked, 0, "with primary_picks a middle press picks no row");
    let (mut fixture, seen) = picks_rig(true);
    let row = fixture.by_label(NAMES[1]).expect("the row");
    fixture.click(&row).settle();
    assert!(picks_in(&seen) > 0, "a primary click picks the row");
}

/// Only a primary double click activates a row: a right double click on it does not.
#[trial]
fn a_secondary_double_click_does_not_activate_a_row() {
    use craft_ui::testing::pointer;
    let activated = |seen: &Events| seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(1)));
    let (mut fixture, seen) = picks_rig(false);
    let at = fixture.by_label(NAMES[1]).expect("the row").rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    for _ in 0..2 {
        fixture.frame(vec![pointer::secondary(at, true)]);
        fixture.frame(vec![pointer::secondary(at, false)]);
    }
    fixture.settle();
    assert!(!activated(&seen), "a right double click does not activate the row: {:?}", seen.borrow());
    let (mut fixture, seen) = picks_rig(false);
    let at = fixture.by_label(NAMES[1]).expect("the row").rect.center();
    fixture.click_at(at).click_at(at).settle();
    assert!(activated(&seen), "a primary double click activates it");
}

/// A double click on a row has both presses on that row. Right beside the line between two rows, a click on the first and
/// one on the second activate nothing in a list that activates on a double click, and count as one click each in a list
/// that activates on every click. The next click on the second row makes a double click on it.
#[trial]
fn a_double_click_on_a_row_has_both_presses_on_that_row() {
    use craft_ui::contract::ActivateOn;
    for (activate, expected) in [(ActivateOn::DoubleClick, vec![(1, 2)]), (ActivateOn::Click, vec![(0, 1), (1, 1), (1, 2)])] {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Brushes").activate(activate).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            let clicks = out.activation_clicks;
            held.borrow_mut()
                .extend(out.events.iter().filter_map(|event| if let CollectionEvent::Activate(key) = event { Some((*key, clicks)) } else { None }));
        });
        fixture.room(Vec2::new(300.0, 200.0)).settle();
        let row = |fixture: &Fixture, at: usize| fixture.by_label(NAMES[at]).expect("the row").rect;
        let (first, second) = (row(&fixture, 0), row(&fixture, 1));
        let (above, below) = (first.center_bottom() - Vec2::Y, second.center_top() + Vec2::Y);
        assert!(above.distance(below) < 4.0, "the two points are within the reach of a double click: {above:?}, {below:?}");
        fixture.click_at(above).click_at(below).click_at(below).settle();
        assert_eq!(*seen.borrow(), expected, "{activate:?}: the rows activated, each with its clicks");
    }
}

/// A click on the selected event deselects it, so the details under the log close.
#[trial]
fn a_click_on_the_selected_event_deselects_it() {
    use craft_behavior::SelectionChange;
    use craft_ui::list::EventList;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_u64, 1, 2];
        let source = keyed(&keys, |key: &u64| *key);
        let out = EventList::new("Events").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key as usize]));
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let row = fixture.by_label(NAMES[1]).expect("the second event");
    fixture.click(&row).settle();
    fixture.advance(1.0).idle(1);
    fixture.click(&row).settle();
    let changes: Vec<SelectionChange<u64>> = seen
        .borrow()
        .iter()
        .filter_map(|event| if let CollectionEvent::Selection { change, .. } = event { Some(change.clone()) } else { None })
        .collect();
    assert!(
        matches!(changes.as_slice(), [SelectionChange::Set(keys), SelectionChange::Clear] if keys == &[1]),
        "selected, then deselected: {changes:?}"
    );
}

/// An empty event log says so with the collection's own empty text: one label, not a notice.
#[trial]
fn an_empty_event_log_says_so_in_the_collections_empty_text() {
    use craft_ui::contract::Role;
    use craft_ui::list::EventList;
    let mut fixture = Fixture::new(move |ui| {
        let keys: [u64; 0] = [];
        let source = keyed(&keys, |key: &u64| *key);
        let _ = EventList::new("Events").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key as usize]));
    });
    fixture.settle();
    let empty = fixture.by_label("No events.").expect("the empty log says so");
    let list = fixture.by_role(Role::LIST).into_iter().next().expect("the list");
    assert!(empty.rect.left() < list.rect.center().x, "the text starts at the reading start");
    assert!(fixture.by_role(Role::STATUS).is_empty(), "no notice");
}

/// DeckCraft's Custom Shows with no shows: a content-sized list with no rows takes its empty text's width, not the
/// whole room, so a dialog sized from its rows stays inside the window.
#[trial]
fn an_empty_content_sized_list_takes_its_empty_texts_width_not_the_room() {
    use craft_ui::contract::{Role, Sizing};
    let mut fixture = Fixture::new(move |ui| {
        let keys: [u64; 0] = [];
        let source = keyed(&keys, |key: &u64| *key);
        let _ =
            List::new("Shows").sizing(Sizing::Content).empty("No shows").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key as usize]));
    });
    fixture.settle();
    let list = fixture.by_role(Role::LIST).into_iter().next().expect("the list");
    let room = fixture.ctx().content_rect().width();
    assert!(list.rect.width() < room / 2.0, "the empty list keeps to its text: {} in {room}", list.rect.width());
}

/// A single click on a finding activates it, so the app goes to what it is about.
#[trial]
fn a_click_on_a_finding_activates_it() {
    use craft_ui::contract::WordSetCx as _;
    use craft_ui::list::{Finding, Findings, FindingsList, FindingsWords, Severity};
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let findings: Vec<Finding> = NAMES.iter().enumerate().map(|(at, name)| Finding::new(at as u64, Severity::Warning, *name)).collect();
        let source = Findings::new(&findings);
        let out = FindingsList::new("Findings").show_items(ui, &source, &mut |key, icx| findings[*key as usize].row(&icx.words::<FindingsWords>()));
        held.borrow_mut().extend(out.events);
    });
    fixture.settle();
    let row = fixture.by_label("Artboard 2, Warning").expect("the second finding");
    fixture.click(&row).settle();
    assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(1))), "one click activates the finding");
}

/// A findings list given `max_rows` is as tall as that many rows, not the room it is offered, and scrolls the rest.
#[trial]
fn a_findings_list_with_max_rows_is_as_tall_as_those_rows() {
    use craft_ui::contract::WordSetCx as _;
    use craft_ui::list::{Finding, Findings, FindingsList, FindingsWords, Severity};
    let mut fixture = Fixture::new(move |ui| {
        let findings: Vec<Finding> = (0..20).map(|at| Finding::new(at, Severity::Warning, format!("Finding {at}"))).collect();
        let source = Findings::new(&findings);
        FindingsList::new("Findings").max_rows(3).show_items(ui, &source, &mut |key, icx| findings[*key as usize].row(&icx.words::<FindingsWords>()));
    });
    let room = Vec2::new(400.0, 500.0);
    fixture.room(room).settle();
    let list = fixture.by_label("Findings").expect("the list").rect;
    let row = fixture.by_label("Finding 0, Warning").expect("the first finding").rect;
    assert!(list.height() >= 3.0 * row.height() - 0.5, "the list shows three rows: {list:?}, a row {row:?}");
    assert!(list.height() < 5.0 * row.height(), "the list is not as tall as the room: {list:?}, a row {row:?}");
}

/// A list of the three rows built by `row`, in `room`, and what it reported.
fn rows_rig(room: Vec2, row: fn(usize) -> ListRow<'static>) -> (Fixture, Events) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let out = List::new("Artboards").show_items(ui, &source, &mut |key, _| row(*key));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(room);
    fixture.settle();
    (fixture, seen)
}

/// A hosted component's slot is as wide as it measures; in a narrow list an optional one drops out, and a field
/// narrows toward its least width so the row stays inside the list.
#[trial]
fn hosted_items_take_their_own_width_and_an_optional_one_drops_first() {
    use craft_ui::buttons::Button;
    use craft_ui::display::Badge;
    let row = |key: usize| {
        ListRow::new(NAMES[key])
            .trailing_field(Button::new("Apply to every page"), |_| {})
            .trailing_field(Button::new("OK"), |_| {})
            .trailing_field(craft_ui::text::HexField::hex("Color", craft_ui::contract::Bind::given(craft_theme::Rgba::rgb(0, 0, 0))), |_| {})
            .optional_field(Badge::new("Primary"), |_| {})
    };
    let (fixture, _) = rows_rig(Vec2::new(800.0, 200.0), row);
    let short = fixture.by_label("OK").expect("the short button shows");
    let long = fixture.by_label("Apply to every page").expect("the long button shows");
    assert!(long.rect.width() > short.rect.width(), "the long label's button is wider: {:?} {:?}", long.rect, short.rect);
    assert!(!long.rect.intersects(short.rect), "the slots do not overlap");
    assert!(fixture.by_label("Primary").is_some(), "the optional badge shows in a wide list");
    let wide_field = fixture.by_label("Color").expect("the field shows").rect;
    let (narrow, _) = rows_rig(Vec2::new(360.0, 200.0), row);
    assert!(narrow.by_label("Primary").is_none(), "the optional badge drops out in a narrow list");
    assert!(narrow.by_label("OK").is_some(), "the required button stays");
    let (field, row_rect) = (narrow.by_label("Color").expect("the field stays").rect, narrow.by_label(NAMES[0]).expect("the row shows").rect);
    assert!(field.width() < wide_field.width(), "the field narrows: {field:?} from {wide_field:?}");
    assert!(field.right() <= row_rect.right() + 0.5, "the row's items stay inside it: {field:?} in {row_rect:?}");
}

/// A row with the short label least keeps its optional item at list widths where the same row with the standard least
/// drops it for its name, and never the other way round; the name still shows beside the kept item.
#[trial]
fn a_short_label_least_keeps_an_optional_item_where_the_standard_least_drops_it() {
    use craft_ui::buttons::Button;
    use craft_ui::list::LabelLeast;
    const BUTTONS: [&str; 3] = ["Apply 1", "Apply 2", "Apply 3"];
    // The first row has the standard least, the second the short one.
    let row = |key: usize| {
        let row = ListRow::new(NAMES[key]).optional_field(Button::new(BUTTONS[key]), |_| {});
        if key == 1 { row.label_least(LabelLeast::Short) } else { row }
    };
    let mut kept_by_short_only = false;
    for width in (6..=40).rev().map(|step| step as f32 * 10.0) {
        let (fixture, _) = rows_rig(Vec2::new(width, 200.0), row);
        let (standard, short) = (fixture.by_label(BUTTONS[0]).map(|node| node.rect), fixture.by_label(BUTTONS[1]).map(|node| node.rect));
        assert!(short.is_some() || standard.is_none(), "at {width}: the standard row keeps its item while the short one drops it");
        if let (Some(button), None) = (short, standard) {
            let name = fixture.by_label(NAMES[1]).expect("the short row shows").rect;
            assert!(button.left() > name.left() + 0.5, "at {width}: the name keeps room before the kept item: {button:?} in {name:?}");
            kept_by_short_only = true;
        }
    }
    assert!(kept_by_short_only, "some list width keeps the item only in the row with the short least");
}

/// A tag badge in a row is a mark as tall as its label's line: shorter than a pill with the same label and than the
/// row, inside the row (an effect's capability tags).
#[trial]
fn a_tag_badge_in_a_row_is_shorter_than_a_pill_and_the_row() {
    use craft_theme::variant::{Emphasis, Tone};
    use craft_ui::display::{Badge, BadgeShape};
    use craft_ui::style::Variant;
    // As FilmCraft's capability tags: a filled neutral tag in the muted ink, with a tooltip.
    fn tag(label: String) -> Badge {
        Badge::new(label).variant(Variant::look(Emphasis::Filled, Tone::Neutral)).muted().tooltip("GPU accelerated")
    }
    let row = |key: usize| {
        ListRow::new(NAMES[key])
            .trailing_field(tag(format!("tag {key}")).shape(BadgeShape::Tag), |_| {})
            .trailing_field(tag(format!("pill {key}")), |_| {})
    };
    let (fixture, _) = rows_rig(Vec2::new(600.0, 200.0), row);
    let tag = fixture.by_label("tag 0").expect("the tag shows").rect;
    let pill = fixture.by_label("pill 0").expect("the pill shows").rect;
    let row_rect = fixture.by_label(NAMES[0]).expect("the row shows").rect;
    assert!(tag.height() < pill.height(), "the tag is shorter than the pill: {tag:?} against {pill:?}");
    assert!(tag.height() < row_rect.height(), "the tag is shorter than its row: {tag:?} in {row_rect:?}");
    assert!(row_rect.contains_rect(tag), "the tag stands inside its row: {tag:?} in {row_rect:?}");
}

/// A leaf that measures far taller than any row, to show the height a row gives its hosted fields.
#[derive(craft_ui::contract::Component)]
struct Tall {
    #[common]
    common: craft_ui::contract::Common,
}

impl craft_ui::contract::Component for Tall {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::IMAGE;
    const SHOWS_LABEL: bool = false;
    type Style = super::label::kit::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: TallStyleKey) -> super::label::kit::PlainStyle {
        super::label::kit::PlainStyle::default()
    }

    fn measure(&mut self, _: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(40.0, 1000.0)
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A leaf whose least width is a third of its ideal one, to show an optional field narrowing before it drops.
#[derive(craft_ui::contract::Component)]
struct Narrows {
    #[common]
    common: craft_ui::contract::Common,
}

impl craft_ui::contract::Component for Narrows {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::IMAGE;
    const SHOWS_LABEL: bool = false;
    type Style = super::label::kit::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: NarrowsStyleKey) -> super::label::kit::PlainStyle {
        super::label::kit::PlainStyle::default()
    }

    fn measure(&mut self, cx: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        let width = if cx.proposal == craft_behavior::Proposal::Min { 40.0 } else { 120.0 };
        Vec2::new(width, 16.0)
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// An optional field narrows toward its least width before it drops: across list widths, some width shows it
/// narrower than its ideal width and not under its least, inside its row; a list too narrow for its least drops it.
#[trial]
fn an_optional_field_narrows_to_its_least_before_it_drops() {
    let row = |key: usize| ListRow::new(NAMES[key]).optional_field(Narrows { common: craft_ui::contract::Common::new() }.label("Narrows"), |_| {});
    let (wide, _) = rows_rig(Vec2::new(800.0, 200.0), row);
    let ideal = wide.by_label("Narrows").expect("a wide list shows the optional field").rect.width();
    let mut narrowed = false;
    for width in (4..=40).rev().map(|step| step as f32 * 10.0) {
        let (fixture, _) = rows_rig(Vec2::new(width, 200.0), row);
        let Some(field) = fixture.by_label("Narrows").map(|field| field.rect) else { continue };
        let row_rect = fixture.by_label(NAMES[0]).expect("the row shows").rect;
        assert!(field.right() <= row_rect.right() + 0.5, "at {width}: the field stays inside its row: {field:?} in {row_rect:?}");
        assert!(field.width() >= ideal / 3.0 - 0.5, "at {width}: the field keeps its least width: {field:?}");
        narrowed |= field.width() < ideal - 0.5;
    }
    assert!(narrowed, "some list width shows the optional field narrowed from {ideal} rather than dropped or whole");
    let (narrow, _) = rows_rig(Vec2::new(40.0, 200.0), row);
    assert!(narrow.by_label("Narrows").is_none(), "a list too narrow for the field at its least drops it");
}

/// A hosted field, required or optional, takes its own height up to its row's, as a cell field does: in a row taller
/// than the base row (a large thumbnail) it gets the whole row, centred, not one base row.
#[trial]
fn hosted_fields_take_their_own_height_up_to_the_row() {
    use craft_ui::list::ThumbSize;
    let tall = |key: usize| {
        ListRow::new(NAMES[key])
            .thumb(ThumbSize::Large, |_, _| {})
            .trailing_field(Tall { common: craft_ui::contract::Common::new() }.label(format!("Field {key}")), |_| {})
            .optional_field(Tall { common: craft_ui::contract::Common::new() }.label(format!("Optional {key}")), |_| {})
    };
    let (fixture, _) = rows_rig(Vec2::new(800.0, 600.0), tall);
    let (plain, _) = rows_rig(Vec2::new(800.0, 600.0), |key| ListRow::new(NAMES[key]));
    let base = plain.by_label(NAMES[0]).expect("the plain row").rect.height();
    let row = fixture.by_label(NAMES[0]).expect("the tall row").rect;
    assert!(row.height() > base, "the thumbnail row is taller than the base row: {row:?}, base {base}");
    for name in ["Field 0", "Optional 0"] {
        let field = fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect;
        assert!((field.height() - row.height()).abs() < 0.5, "{name} takes the row's height: {field:?} in {row:?}");
        assert!(field.top() >= row.top() - 0.5 && field.bottom() <= row.bottom() + 0.5, "{name} stays in its row");
        assert!((field.center().y - row.center().y).abs() < 0.5, "{name} is centred on its row");
    }
}

/// A hosted component with no node of its own that shows a button from `paint`, beside a side label when `labelled`.
#[derive(craft_ui::contract::Component)]
struct Cells {
    #[common]
    common: craft_ui::contract::Common,
    button: String,
    labelled: bool,
}

impl craft_ui::contract::Component for Cells {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::None;
    const SHOWS_LABEL: bool = false;
    type Style = super::label::kit::PlainStyle;
    type Output = egui::Response;

    fn style(_: &craft_ui::style::StyleCx<'_>, _: CellsStyleKey) -> super::label::kit::PlainStyle {
        super::label::kit::PlainStyle::default()
    }

    fn measure(&mut self, _: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(60.0, 20.0)
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, cx: &craft_ui::contract::Cx<'_, Self>) {
        let text = std::mem::take(&mut self.button);
        let label = format!("Side of {text}");
        let button = craft_ui::buttons::Button::new(text);
        if self.labelled {
            let side = craft_ui::contract::SideLabel::new().role(craft_ui::contract::FieldLabelRole::Describes);
            ui.labelled("button", cx.content_rect, label.into(), side, button);
        } else {
            ui.child("button", cx.content_rect, button);
        }
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}

/// A button that a row's hosted component without a node shows from its `paint`, alone or with a side label, sits
/// under that row's node with the label, as a hosted button does.
#[trial]
fn a_button_painted_by_a_hosted_component_without_a_node_sits_under_its_row() {
    use craft_ui::buttons::Button;
    let row = |key: usize| {
        let cells = |button: String, labelled| Cells { common: craft_ui::contract::Common::new(), button, labelled };
        ListRow::new(NAMES[key])
            .trailing_field(Button::new(format!("Plain {key}")), |_| {})
            .trailing_field(cells(format!("Painted {key}"), false), |_| {})
            .trailing_field(cells(format!("Labelled {key}"), true), |_| {})
    };
    let (fixture, _) = rows_rig(Vec2::new(800.0, 200.0), row);
    let tree = fixture.tree();
    let above = |name: &str| {
        let mut nodes = Vec::new();
        let mut at = fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).node;
        while let Some(parent) = tree.parent_of_key(at) {
            nodes.push(parent);
            at = parent;
        }
        nodes
    };
    for (key, row) in NAMES.iter().enumerate() {
        let row = fixture.by_label(row).expect("the row shows").node;
        for name in [format!("Plain {key}"), format!("Painted {key}"), format!("Labelled {key}"), format!("Side of Labelled {key}")] {
            let nodes = above(&name);
            assert!(nodes.contains(&row), "{name} is under row {key}: {nodes:?}");
        }
    }
}

/// A list sized to its content makes room for each row's optional item and shows its label whole, whether the label
/// is shorter or longer than its least width.
#[trial]
fn a_content_sized_list_makes_room_for_its_rows_optional_items() {
    use craft_ui::contract::Sizing;
    use std::cell::Cell;
    const ROWS: [(&str, &str); 2] = [("Levels", "Image > Adjustments"), ("Gaussian Blur and Sharpen More", "Filter > Blur")];
    let shown = Rc::new(Cell::new(egui::Rect::NOTHING));
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(ROWS[*key].0));
        let out = List::new("Commands")
            .sizing(Sizing::Content)
            .show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key].0).trailing("Ctrl+L").optional(ROWS[*key].1));
        held.set(out.response.rect);
    });
    fixture.room(Vec2::new(800.0, 300.0));
    fixture.settle();
    let list = shown.get();
    assert!(list.width() < 800.0, "the list takes its width from its rows: {list:?}");
    let whole = |text: &str| fixture.texts().iter().find(|run| run.text == text && list.contains_rect(run.rect)).map(|run| run.elided);
    for (label, path) in ROWS {
        assert_eq!(whole(label), Some(false), "{label} shows whole");
        assert_eq!(whole(path), Some(false), "the path of {label} shows whole");
    }
}

/// The components a row hosts under its label stand in one line inside the row, which grows to hold them, and a click on
/// one reaches its output.
#[trial]
fn components_below_the_label_stand_in_a_line_inside_a_taller_row_and_report_their_clicks() {
    use craft_ui::buttons::Button;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DELETES: AtomicUsize = AtomicUsize::new(0);
    let row = |key: usize| {
        let row = ListRow::new(NAMES[key]);
        if key != 1 {
            return row;
        }
        row.below(Button::new("Delete"), |out| {
            if craft_ui::contract::clicked(&out) {
                DELETES.fetch_add(1, Ordering::SeqCst);
            }
        })
        .below(Button::new("Cancel"), |_| {})
    };
    let (mut fixture, _) = rows_rig(Vec2::new(400.0, 300.0), row);
    let plain = fixture.by_label(NAMES[0]).expect("a plain row shows").rect;
    let asking = fixture.by_label(NAMES[1]).expect("the asking row shows").rect;
    let delete = fixture.by_label("Delete").expect("Delete shows");
    let cancel = fixture.by_label("Cancel").expect("Cancel shows").rect;
    assert!(asking.height() > plain.height(), "the row grows for the line under its text: {asking:?} beside {plain:?}");
    for button in [delete.rect, cancel] {
        assert!(asking.contains_rect(button), "the components stay inside their row: {button:?} in {asking:?}");
    }
    assert!(!delete.rect.intersects(cancel), "the components stand side by side: {:?} {cancel:?}", delete.rect);
    assert!((delete.rect.center().y - cancel.center().y).abs() < 0.5, "in one line");
    fixture.click(&delete).settle();
    assert_eq!(DELETES.load(Ordering::SeqCst), 1, "the click reaches the component's output");
}

/// A tree row narrows its hosted field and its indent together, so a deep row whose field fits at its least narrows
/// it instead of keeping it whole; a row too narrow for even its field's least keeps the field at its own width.
#[trial]
fn a_deep_rows_field_and_indent_narrow_together_and_a_row_too_narrow_for_its_least_keeps_the_field_whole() {
    let row = |key: usize| {
        ListRow::new(NAMES[key])
            .depth(8)
            .trailing_field(craft_ui::text::HexField::hex("Color", craft_ui::contract::Bind::given(craft_theme::Rgba::rgb(0, 0, 0))), |_| {})
    };
    let field_at = |width: f32| {
        let (fixture, _) = rows_rig(Vec2::new(width, 200.0), row);
        (fixture.by_label("Color").expect("the field shows").rect, fixture.by_label(NAMES[0]).expect("the row shows").rect)
    };
    let (wide, _) = field_at(800.0);
    // The full indent and the field's least do not fit 160 pt; the field's least does, once the indent gives way.
    let (deep, row_rect) = field_at(160.0);
    assert!(deep.width() < wide.width(), "the field narrows: {deep:?} from {wide:?}");
    assert!(deep.right() <= row_rect.right() + 0.5, "the field stays inside its row: {deep:?} in {row_rect:?}");
    let (short, _) = field_at(100.0);
    assert!((short.width() - wide.width()).abs() < 0.5, "a row too narrow for the field's least keeps it whole: {short:?} from {wide:?}");
}

/// A double click on a row's leading text reports it with its count and does not activate the row; a click on a
/// trailing part reports whether its row held the lead when the press began.
#[trial]
fn the_leading_text_takes_its_double_click_and_a_part_click_tells_whether_its_row_was_the_lead() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::primitives::IconSpec;
    const NUMBERS: [&str; 3] = ["Options 1", "Options 2", "Options 3"];
    let row = |key: usize| {
        ListRow::new(NAMES[key]).lead_text((key + 1).to_string(), "000000").trailing_part(
            TrailingPart::new(0),
            TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("settings"))),
            NUMBERS[key],
        )
    };
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), row);
    let first = fixture.by_label(NAMES[0]).expect("the row has a node").rect;
    let number = egui::Pos2::new(first.left() + 20.0, first.center().y);
    fixture.click_at(number).click_at(number).settle();
    {
        let seen = seen.borrow();
        assert!(seen.iter().any(|event| matches!(event, CollectionEvent::Item(0, RowEvent::LeadClicked { clicks: 2, .. }))), "{seen:?}");
        assert!(!seen.iter().any(|event| matches!(event, CollectionEvent::Activate(_))), "no activation: {seen:?}");
    }
    let was_lead = |seen: &Rc<RefCell<Vec<CollectionEvent<usize, RowEvent>>>>| {
        seen.borrow().iter().rev().find_map(|event| match event {
            CollectionEvent::Item(2, RowEvent::Trailing { was_lead, .. }) => Some(*was_lead),
            _ => None,
        })
    };
    fixture.advance(1.0).idle(1);
    let options = fixture.by_label(NUMBERS[2]).expect("the part has a node").center();
    fixture.click_at(options).settle();
    assert_eq!(was_lead(&seen), Some(false), "the first click lands on a row that was not the lead");
    fixture.advance(1.0).idle(1);
    fixture.click_at(options).settle();
    assert_eq!(was_lead(&seen), Some(true), "the press moved the lead there, so the next click finds it the lead");
}

/// A click on a row's "More" button opens the host's context menu at the button, and the list reports the row's
/// request in every pass the menu stays open, with no event in those passes: the button stays shown with the pointer
/// away from the row, and the menu's Rename, picked passes later, opens that row's rename field. Once the menu closes
/// the list reports no request.
#[trial]
fn the_row_menu_reads_its_row_from_the_list_while_open_and_renames_it() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::menu::Menu;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let reported = Rc::new(RefCell::new(None::<usize>));
    let (held, menu_of) = (seen.clone(), reported.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let out = List::new("Artboards").rename(true).row_menu().show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        *menu_of.borrow_mut() = out.menu.as_ref().map(|request| request.key);
        if let Some(row) = out.menu.as_ref().map(|request| request.key) {
            let entries = [Entry::new(String::from("rename"), "Rename"), Entry::new(String::from("delete"), "Delete")];
            let menu = Menu::context("Artboard", &out.response).pick(ui, &entries);
            if menu.picked.as_deref() == Some("rename") {
                request_rename(ui.ctx(), out.response.id, &row);
            }
        }
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    // The button shows, and is exposed, on the hovered row.
    let over = fixture.by_label(NAMES[0]).expect("the first row shows").rect.center();
    fixture.frame(vec![craft_ui::testing::pointer::moved(over)]).settle();
    let button = fixture.by_label(&format!("More ({})", NAMES[0])).expect("the hovered row has its menu button").center();
    fixture.click_at(button).settle();
    assert!(!fixture.by_role(Role::MENU).is_empty(), "the host's menu opens from the button");
    seen.borrow_mut().clear();
    let away = fixture.by_label(NAMES[2]).expect("the last row shows").rect.center_bottom() + Vec2::new(0.0, 40.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(away)]);
    let shapes = fixture.frame_shapes();
    assert!(drawn_at(&shapes, button) > 0, "the button stays shown while its menu is open");
    assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))), "no new request in the later pass");
    assert_eq!(*reported.borrow(), Some(0), "the list still reports the row's request");
    let rename = fixture.by_label("Rename").expect("the menu has Rename");
    fixture.click(&rename).settle();
    assert!(
        seen.borrow()
            .iter()
            .any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(rename), .. }) if rename.key == 0)),
        "Rename opens the row's rename field: {:?}",
        seen.borrow()
    );
    assert!(fixture.by_role(Role::MENU).is_empty(), "the menu closed");
    assert_eq!(*reported.borrow(), None, "a closed menu has no request");
}

/// Under `menu_on_click` a plain click on a row opens the host's context menu at the pointer, and the list reports
/// that row's request while the menu is open; without it the same click opens no menu.
#[trial]
fn a_plain_click_opens_the_row_menu_at_the_pointer_under_menu_on_click() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::menu::Menu;
    let opened = |on_click: bool| {
        let reported = Rc::new(RefCell::new(None::<usize>));
        let menu_of = reported.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
            let out = List::new("Slots").menu_on_click(on_click).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            *menu_of.borrow_mut() = out.menu.as_ref().map(|request| request.key);
            if out.menu.is_some() {
                let entries = [Entry::new(String::from("delay"), "Delay"), Entry::new(String::from("reverb"), "Reverb")];
                let _ = Menu::context("Slot", &out.response).pick(ui, &entries);
            }
        });
        fixture.room(Vec2::new(400.0, 300.0));
        fixture.settle();
        let row = fixture.by_label(NAMES[1]).expect("the second row shows").rect;
        let at = row.center();
        fixture.click_at(at).settle();
        let menu = fixture.by_role(Role::MENU).first().map(|node| node.rect);
        let key = *reported.borrow();
        (row, at, menu, key)
    };
    let (row, at, menu, key) = opened(true);
    let menu = menu.expect("a plain click opens the host's menu");
    assert_eq!(key, Some(1), "the list reports the clicked row's request while the menu is open");
    assert!(
        menu.left() > row.left() + (at.x - row.left()) / 2.0,
        "the menu hangs at the pointer, not at the row's start: {menu:?} from a click at {at:?} on {row:?}"
    );
    let (_, _, menu, key) = opened(false);
    assert!(menu.is_none() && key.is_none(), "without the option a plain click opens no menu: {menu:?} {key:?}");
}

/// Under `menu_on_click` a source that turns the option off for some rows (`ItemSource::menu_on_click`) keeps their
/// plain click to activating: only the last row's click opens the host's menu, as a rack's empty effect slot does. An
/// AccessKit Click on a row does the same as the pointer's, so an agent can open the slot's menu.
#[trial]
fn a_plain_click_opens_the_menu_only_on_the_rows_the_source_allows() {
    for by_access in [false, true] {
        a_plain_click_opens_the_menu_only_on_allowed_rows(by_access);
    }
}

fn a_plain_click_opens_the_menu_only_on_allowed_rows(by_access: bool) {
    use craft_ui::contract::{ActivateOn, Entry, Role};
    use craft_ui::menu::Menu;
    use craft_ui::testing::focus::AccessActionKind;
    let clicked = |row: usize| {
        let reported = Rc::new(RefCell::new(None::<usize>));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (menu_of, events) = (reported.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key)
                .with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]))
                .with_menu_on_click(|at| at + 1 == keys.len());
            let out =
                List::new("Slots").activate(ActivateOn::Click).menu_on_click(true).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            *menu_of.borrow_mut() = out.menu.as_ref().map(|request| request.key);
            events.borrow_mut().extend(out.events);
            if out.menu.is_some() {
                let entries = [Entry::new(String::from("delay"), "Delay"), Entry::new(String::from("reverb"), "Reverb")];
                let _ = Menu::context("Slot", &out.response).pick(ui, &entries);
            }
        });
        fixture.room(Vec2::new(400.0, 300.0));
        fixture.settle();
        let target = fixture.by_label(NAMES[row]).expect("the row shows");
        if by_access {
            fixture.access(AccessActionKind::Click, &target).settle();
        } else {
            fixture.click_at(target.rect.center()).settle();
        }
        let menu = !fixture.by_role(Role::MENU).is_empty();
        let key = *reported.borrow();
        let activated = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(key) if *key == row));
        (menu, key, activated)
    };
    let (menu, key, _) = clicked(2);
    assert!(menu && key == Some(2), "the allowed row's click (by access: {by_access}) opens its menu: {menu} {key:?}");
    for row in [0, 1] {
        let (menu, key, activated) = clicked(row);
        assert!(!menu && key.is_none(), "row {row}'s click (by access: {by_access}) opens no menu: {menu} {key:?}");
        assert!(activated, "row {row}'s click (by access: {by_access}) still activates it");
    }
}

/// Under `menu_on_click` Enter on the lead row does what a plain click does: on a row the source allows
/// (`ItemSource::menu_on_click`) it opens the host's menu at the row, as the menu key does, and the list reports that
/// row's request; on the rows it turns off Enter only activates, as a rack's loaded effect slots do.
#[trial]
fn enter_opens_the_row_menu_only_on_the_rows_the_source_allows() {
    use craft_ui::contract::{Entry, Role};
    use craft_ui::menu::Menu;
    use egui::{Key, Modifiers};
    let entered = |row: usize| {
        let reported = Rc::new(RefCell::new(None::<usize>));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (menu_of, events) = (reported.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key)
                .with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]))
                .with_menu_on_click(|at| at + 1 == keys.len());
            let out = List::new("Slots").menu_on_click(true).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            *menu_of.borrow_mut() = out.menu.as_ref().map(|request| request.key);
            events.borrow_mut().extend(out.events);
            if out.menu.is_some() {
                let entries = [Entry::new(String::from("delay"), "Delay"), Entry::new(String::from("reverb"), "Reverb")];
                let _ = Menu::context("Slot", &out.response).pick(ui, &entries);
            }
        });
        fixture.room(Vec2::new(400.0, 300.0));
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Home, Modifiers::NONE).settle();
        for _ in 0..row {
            fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        }
        let rect = fixture.by_label(NAMES[row]).expect("the row shows").rect;
        seen.borrow_mut().clear();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let menu = fixture.by_role(Role::MENU).first().map(|node| node.rect);
        let key = *reported.borrow();
        let activated = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Activate(key) if *key == row));
        (rect, menu, key, activated)
    };
    let (row, menu, key, activated) = entered(2);
    let menu = menu.expect("Enter on the allowed row opens the host's menu");
    assert_eq!(key, Some(2), "the list reports the entered row's request while the menu is open");
    assert!(activated, "Enter still activates the row");
    assert!(menu.left() < row.center().x && menu.top() >= row.center().y, "the menu hangs at the row's start, below it: {menu:?} for {row:?}");
    for at in [0, 1] {
        let (_, menu, key, activated) = entered(at);
        assert!(menu.is_none() && key.is_none(), "Enter on row {at} opens no menu: {menu:?} {key:?}");
        assert!(activated, "Enter on row {at} activates it");
    }
}

/// A cell field shows in its column's cell in place of the cell's text, and in the label's column in the label's place
/// with the label still the row's name; a click on it takes the focus and its edit reaches the output.
#[trial]
fn a_cell_field_stands_in_its_cell_takes_the_click_and_reports_its_edit() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{Bind, ColumnSpec};
    use craft_ui::table::Table;
    use craft_ui::text::{NumberField, TextField};
    use egui::{Key, Modifiers, Rect};
    const NAME: ColumnKey = ColumnKey::new("name");
    const SIZE: ColumnKey = ColumnKey::new("size");
    let typed = Rc::new(RefCell::new(None::<f64>));
    let size_cell = Rc::new(RefCell::new(Rect::NOTHING));
    let (held, cell) = (typed.clone(), size_cell.clone());
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(SIZE, "Size", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let held = held.clone();
        let cell = cell.clone();
        Table::<usize>::new("Stops", columns).show_items(ui, &source, &mut |_, icx| {
            *cell.borrow_mut() = icx.cell(&SIZE).unwrap_or(Rect::NOTHING);
            let held = held.clone();
            ListRow::new("Row label")
                .cells(icx.cells())
                .cell(SIZE, "Size text")
                .cell_field(NAME, TextField::new("Name field", Bind::given("draft".to_owned())), |_| {})
                .cell_field(SIZE, NumberField::new("Size field", Bind::given(Some(4.0))), move |out| {
                    if let Some(value) = out.edit.events.landed() {
                        *held.borrow_mut() = *value;
                    }
                })
        });
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    assert!(!painted(&fixture, "Size text"), "the cell paints no text of its own");
    assert!(!painted(&fixture, "Row label"), "the field in the label's column stands in the label's place");
    assert!(fixture.by_label("Row label").is_some(), "the label stays the row's name");
    let field = fixture.by_label("Size field").expect("the size field shows");
    let cell = *size_cell.borrow();
    assert!(cell.expand(0.5).contains_rect(field.rect), "the field lies in its cell: {:?} in {cell:?}", field.rect);
    fixture.click(&field).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), field.node, "a click on the cell reaches the field");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("12").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*typed.borrow(), Some(12.0), "the field's edit reaches the output");
}

/// A screen reader's click on an item of a list that activates on a click picks and activates it, as a pointer click
/// does; one on a list that activates on a double click only picks it.
#[trial]
fn an_access_click_activates_an_item_where_a_click_does() {
    use craft_ui::contract::ActivateOn;
    use craft_ui::testing::focus::AccessActionKind;
    for (activate, activates) in [(ActivateOn::Click, true), (ActivateOn::DoubleClick, false)] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let held = events.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
            let out = List::new("Swatches").activate(activate).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            held.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(300.0, 200.0)).settle();
        events.borrow_mut().clear();
        let row = fixture.by_label(NAMES[1]).expect("the second row");
        fixture.access(AccessActionKind::Click, &row).settle();
        let events = events.borrow();
        assert!(events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "{activate:?}: the click picks: {events:?}");
        let activated = events.iter().any(|event| matches!(event, CollectionEvent::Activate(1)));
        assert_eq!(activated, activates, "{activate:?}: {events:?}");
    }
}

/// A link in the label's column is only as wide as its text, as a label is: a press on it follows the link, and a
/// press past it acts on the row (selects it, and would start its drag), as production's rows named by a link did.
#[trial]
fn a_link_in_a_cell_is_as_wide_as_its_text_and_a_press_past_it_acts_on_the_row() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::buttons::Link;
    use craft_ui::contract::ColumnSpec;
    use craft_ui::table::Table;
    use egui::Rect;
    use std::cell::Cell;
    const NAME: ColumnKey = ColumnKey::new("name");
    let followed = Rc::new(Cell::new(0));
    let selections = Rc::new(Cell::new(0));
    let name_cell = Rc::new(RefCell::new(Rect::NOTHING));
    let (clicks, selected, cell) = (followed.clone(), selections.clone(), name_cell.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let (clicks, cell) = (clicks.clone(), cell.clone());
        let out =
            Table::<usize>::new("Appearance", vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))]).show_items(ui, &source, &mut |_, icx| {
                *cell.borrow_mut() = icx.cell(&NAME).unwrap_or(Rect::NOTHING);
                let clicks = clicks.clone();
                ListRow::new("Fill").cells(icx.cells()).cell_field(NAME, Link::new("Fill:"), move |out| {
                    if out.clicked() {
                        clicks.set(clicks.get() + 1);
                    }
                })
            });
        let changes = out.events.iter().filter(|event| matches!(event, CollectionEvent::Selection { .. })).count();
        selected.set(selected.get() + changes);
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let link = fixture.by_label("Fill:").expect("the link shows");
    let cell = *name_cell.borrow();
    assert!(link.rect.width() < cell.width() / 2.0, "the link is as wide as its text: {:?} in {cell:?}", link.rect);
    let past = egui::Pos2::new((link.rect.right() + cell.right()) / 2.0, link.rect.center().y);
    fixture.click_at(past).settle();
    assert_eq!(followed.get(), 0, "a press past the text is not the link's");
    assert!(selections.get() > 0, "a press past the text acts on the row");
    fixture.click(&link).settle();
    assert_eq!(followed.get(), 1, "a press on the text follows the link");
}

/// A row's label band takes the toggle columns it leaves empty next to it, up to the nearest toggle it fills: a row
/// without toggles starts its label at the row's start, a row with the first toggle only starts it inside the second
/// column, and a row with both starts it past them. A row without toggles that keeps its label in the label column
/// starts it past them too. A row that keeps a toggle column empty starts its label as a row with that toggle does.
#[trial]
fn a_rows_label_takes_the_empty_toggle_columns_next_to_it() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use std::cell::Cell;
    const INCLUDE: ColumnKey = ColumnKey::new("include");
    const DIALOG: ColumnKey = ColumnKey::new("dialog");
    const NAME: ColumnKey = ColumnKey::new("name");
    const LABELS: [&str; 6] = ["Set", "Action", "Step", "Tip", "Empty action", "Plain step"];
    let ends = Rc::new(Cell::new((0.0_f32, 0.0_f32)));
    let held = ends.clone();
    let mut fixture = Fixture::new(move |ui| {
        let toggle = |key| ColumnSpec::toggle(key, "", ToggleColumn::default());
        let columns = vec![toggle(INCLUDE), toggle(DIALOG), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1, 2, 3, 4, 5];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Actions").columns(columns).show_items(ui, &source, &mut |key, icx| {
            let end = |column| icx.cell(&column).map_or(0.0, |cell| cell.right());
            held.set((end(INCLUDE), end(DIALOG)));
            let check = |column| ToggleCell::check(column, ToggleState::On, "Include {row}");
            let row = ListRow::new(LABELS[*key]).cells(icx.cells());
            match key {
                0 => row,
                1 => row.toggle(check(INCLUDE)),
                2 => row.toggle(check(INCLUDE)).toggle(check(DIALOG)),
                3 => row.in_label_column(),
                4 => row.keep_column(INCLUDE),
                _ => row.toggle(check(INCLUDE)).keep_column(DIALOG),
            }
        });
    });
    fixture.room(Vec2::new(300.0, 300.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let start = |label: &str| {
        shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos.x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} paints"))
    };
    let (include, dialog) = ends.get();
    assert!(start("Set") < include, "a row without toggles starts its label in the first toggle column");
    assert!(start("Action") > include && start("Action") < dialog, "a row with the first toggle starts its label in the second column");
    assert!(start("Step") > dialog, "a row with both toggles starts its label past them");
    assert!(start("Tip") > dialog, "a row that keeps its label in the label column leaves the toggle columns empty");
    assert_eq!(start("Empty action"), start("Action"), "a row that keeps the first toggle column starts its label as one with that toggle");
    assert_eq!(start("Plain step"), start("Step"), "a row that keeps the second toggle column starts its label past both");
}

/// Empty toggle columns outside the label span take as much room from wrapped lines as filled columns do.
#[trial]
fn wrapped_lines_respect_empty_toggle_columns_outside_the_label_span() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    const FIRST: ColumnKey = ColumnKey::new("first");
    const SECOND: ColumnKey = ColumnKey::new("second");
    const NAME: ColumnKey = ColumnKey::new("name");
    const LABELS: [&str; 4] = ["Both", "Kept", "In name", "First"];
    let lines = "File ".repeat(31) + "File";
    let mut fixture = Fixture::new(move |ui| {
        let toggle = |key| ColumnSpec::toggle(key, "", ToggleColumn::default());
        let columns = vec![toggle(FIRST), toggle(SECOND), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1, 2, 3];
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").columns(columns).natural_height(true).show_items(ui, &source, &mut |key, icx| {
            let check = |column| ToggleCell::check(column, ToggleState::On, "Include {row}");
            let row = ListRow::new(LABELS[*key]).cells(icx.cells()).lines(lines.clone());
            match key {
                0 => row.toggle(check(FIRST)).toggle(check(SECOND)),
                1 => row.keep_column(SECOND),
                2 => row.in_label_column(),
                _ => row.toggle(check(FIRST)),
            }
        });
    });
    fixture.room(Vec2::new(170.0, 600.0)).settle();
    let [both, kept, in_name, first] = LABELS.map(|label| fixture.by_label(label).expect("the row shows").rect.height());
    assert!(both > first, "spanning the empty toggle column leaves fewer wrapped lines");
    assert_eq!(kept, both, "keeping the second column leaves both columns outside the label span");
    assert_eq!(in_name, both, "confining the label to its own column leaves both toggle columns outside its span");
}

/// A row measures its wrapped lines beside the trailing items it paints: where an optional item drops out, the row is as
/// high as one without the item, also in a list whose room holds the item but whose label column does not.
#[trial]
fn wrapped_lines_measure_without_a_dropped_trailing_item() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    const FIRST: ColumnKey = ColumnKey::new("first");
    const NAME: ColumnKey = ColumnKey::new("name");
    const LABELS: [&str; 2] = ["Counted", "Plain"];
    let lines = "File ".repeat(31) + "File";
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::toggle(FIRST, "", ToggleColumn::default()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").columns(columns).natural_height(true).show_items(ui, &source, &mut |key, icx| {
            let check = ToggleCell::check(FIRST, ToggleState::On, "Include {row}");
            let row = ListRow::new(LABELS[*key]).cells(icx.cells()).lines(lines.clone()).toggle(check);
            if *key == 0 { row.optional("12 items") } else { row }
        });
    });
    let (mut kept, mut dropped) = (0, 0);
    for width in (120..=260).step_by(4) {
        fixture.room(Vec2::new(width as f32, 900.0)).settle();
        if fixture.texts().iter().any(|text| text.text == "12 items") {
            kept += 1;
            continue;
        }
        dropped += 1;
        let [counted, plain] = LABELS.map(|label| fixture.by_label(label).expect("the row shows").rect.height());
        assert!((counted - plain).abs() < 0.5, "without its item the row is {counted} high in a list {width} wide, not {plain}");
    }
    assert!(kept > 0 && dropped > 0, "the lists hold both a kept and a dropped item: {kept} and {dropped}");
}

/// A row that leaves a second content column empty keeps its label in the first, so its lines measure there too: it is as
/// high as a row with a text in that column.
#[trial]
fn wrapped_lines_measure_beside_an_empty_content_column() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::ColumnSpec;
    const NAME: ColumnKey = ColumnKey::new("name");
    const KIND: ColumnKey = ColumnKey::new("kind");
    const LABELS: [&str; 2] = ["Filled", "Empty"];
    let lines = "File ".repeat(31) + "File";
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0)), ColumnSpec::new(KIND, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").columns(columns).natural_height(true).show_items(ui, &source, &mut |key, icx| {
            let row = ListRow::new(LABELS[*key]).cells(icx.cells()).lines(lines.clone());
            if *key == 0 { row.cell(KIND, "Text") } else { row }
        });
    });
    fixture.room(Vec2::new(260.0, 900.0)).settle();
    let [filled, empty] = LABELS.map(|label| fixture.by_label(label).expect("the row shows").rect.height());
    assert!((filled - empty).abs() < 0.5, "the row with the empty column is {empty} high, the other {filled}");
}

/// A sub-row spanning an empty toggle column wraps to the same height in either direction.
#[trial]
fn wrapped_sub_rows_measure_the_same_height_in_both_directions() {
    use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, ItemSource};
    use craft_i18n::Direction;
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    const KIND: ColumnKey = ColumnKey::new("kind");
    const CHECK: ColumnKey = ColumnKey::new("check");
    const NAME: ColumnKey = ColumnKey::new("name");
    struct Rows;
    impl DisplayOrder<usize> for Rows {
        fn len(&self) -> usize {
            2
        }
        fn key(&self, at: usize) -> usize {
            at
        }
    }
    impl ItemSource<usize> for Rows {
        fn sub_row(&self, at: usize) -> Option<usize> {
            (at == 1).then_some(1)
        }
    }
    let height = |direction| {
        let mut fixture = Fixture::new(|ui| {
            let columns = vec![
                ColumnSpec::new(KIND, "", ColumnWidth::Fixed(120.0)),
                ColumnSpec::toggle(CHECK, "", ToggleColumn::default()),
                ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0)),
            ];
            List::new("Layers").columns(columns).natural_height(true).show_items(ui, &Rows, &mut |key, icx| {
                if *key == 0 {
                    ListRow::new("Layer").cells(icx.cells())
                } else {
                    ListRow::new("Effect").cells(icx.cells()).cell(KIND, "Blur").lines("Soft edges ".repeat(12) + "soft edges")
                }
            });
        });
        fixture.room(Vec2::new(260.0, 600.0)).direction(direction).settle();
        let row = fixture.by_label("Effect").expect("the effect row shows").rect;
        let painted = |prefix: &str| fixture.texts().iter().find(|run| run.text.starts_with(prefix)).expect("the text shows").rect;
        let (label, wrapped) = (painted("Effect"), painted("Soft edges"));
        let block = label.union(wrapped);
        let gap = wrapped.top() - label.bottom();
        assert!(row.expand(0.5).contains_rect(block), "{direction:?}: the painted lines {block:?} fit in {row:?}");
        assert!((row.height() - block.height() - gap).abs() < 2.0, "{direction:?}: {row:?} fits the text {block:?} and its padding");
        row.height()
    };
    let (ltr, rtl) = (height(Direction::Ltr), height(Direction::Rtl));
    assert!((ltr - rtl).abs() < 0.5, "the sub-row measures {ltr} left to right and {rtl} right to left");
}

#[trial]
fn wrapped_lines_fit_a_live_right_to_left_row_with_columns() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_i18n::Direction;
    use craft_ui::contract::{ColumnSpec, Show as _};
    use craft_ui::display::Text;
    const KIND: ColumnKey = ColumnKey::new("kind");
    const NAME: ColumnKey = ColumnKey::new("name");
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(KIND, "Kind", ColumnWidth::Fixed(88.0)), ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
        let source = keyed(&[0_usize], |key: &usize| *key);
        List::new("Layers").columns(columns).natural_height(true).show_items(ui, &source, &mut |_, icx| {
            icx.detail(|ui| {
                Text::new("Details below").show(ui);
            });
            ListRow::new("Effect").cells(icx.cells()).cell(KIND, "Blur").lines("Soft edges ".repeat(12) + "soft edges")
        });
    });
    fixture.direction(Direction::Rtl).room(Vec2::new(240.0, 500.0)).settle();
    let row = fixture.by_label("Effect").expect("the effect row").rect;
    let painted = |prefix: &str| fixture.texts().iter().find(|run| run.text.starts_with(prefix)).expect("the text is painted").rect;
    let wrapped = painted("Soft edges");
    assert!(painted("Blur").left() > wrapped.right() - 0.5, "the columns are mirrored");
    assert!(painted("Details below").top() >= row.bottom() - 0.5, "the detail body is below the leaf");
    assert!(row.expand(0.5).contains_rect(wrapped), "the wrapped lines {wrapped:?} fit in the row {row:?}");
}

/// With `level_indent` the names of one level start at the same place in every list width, whether or not a row has a
/// required trailing item; without it the item takes room from its row's indent in a narrow list.
#[trial]
fn level_indent_starts_the_names_of_one_level_at_the_same_place() {
    use craft_behavior::IconId;
    use craft_ui::primitives::IconSpec;
    let widest_step = |level: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1];
            let source = keyed(&keys, |key: &usize| *key);
            let _ = List::new("Tree").id(list_id()).tree(true).show_items(ui, &source, &mut |key, _| {
                let row = ListRow::new(NAMES[*key]).depth(4);
                let row = if level { row.level_indent() } else { row };
                if *key == 0 { row.trailing_icon(IconSpec::svg(IconId::new("circle")), "Recording") } else { row }
            });
        });
        (60..=300).step_by(8).fold(0.0_f32, |widest, width| {
            fixture.room(Vec2::new(width as f32, 200.0)).settle();
            let texts = fixture.texts();
            let start = |name: &str| texts.iter().find(|text| text.text == name).expect("the row paints its name").rect.left();
            widest.max((start(NAMES[0]) - start(NAMES[1])).abs())
        })
    };
    assert!(widest_step(false) > 1.0, "some list is narrow enough for the item to take room from the indent");
    let step = widest_step(true);
    assert!(step < 0.5, "names of one level start {step} apart");
}

#[trial]
fn level_indent_gives_way_to_a_wrapping_label_field() {
    use craft_behavior::IconId;
    use craft_ui::contract::Bind;
    use craft_ui::primitives::IconSpec;
    use craft_ui::text::TextField;
    const CAPTION: &str = "The quick brown fox jumps over the lazy dog";
    let field_rect = |level: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let source = keyed(&[0_usize], |key: &usize| *key);
            List::new("Tree").tree(true).show_items(ui, &source, &mut |_, _| {
                let field = TextField::new("Caption text", Bind::given(CAPTION.to_owned())).lines(1).max_lines(8);
                let row = ListRow::new("File").depth(8).label_field(field, |_| {}).trailing_icon(IconSpec::svg(IconId::new("circle")), "Recording");
                if level { row.level_indent() } else { row }
            });
        });
        fixture.room(Vec2::new(150.0, 400.0)).settle();
        let row = fixture.by_label("File").expect("the row").rect;
        let field = fixture.by_label("Caption text").expect("the editor").rect;
        let text = fixture.texts().iter().find(|run| run.text == CAPTION).expect("the caption is painted");
        assert!(text.rect.height() > 2.0 * (text.baseline - text.rect.top()), "the caption wraps");
        assert!(row.expand(0.5).contains_rect(text.rect), "the wrapped caption fits the row");
        field
    };
    let (ordinary, level) = (field_rect(false), field_rect(true));
    assert!((ordinary.left() - level.left()).abs() < 0.5 && (ordinary.width() - level.width()).abs() < 0.5, "the editor keeps its room");
}

/// A row outside a collection that keeps a column empty starts its label where the row with a toggle in that column does.
#[trial]
fn a_row_on_its_own_keeps_a_column_empty() {
    use craft_behavior::ColumnKey;
    use craft_ui::contract::Show as _;
    use craft_ui::list::ToggleCell;
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let start = |dress: fn(ListRow<'static>) -> ListRow<'static>| {
        let mut fixture = Fixture::new(move |ui| {
            let (origin, height) = (ui.cursor().min, 24.0);
            let cells = [
                (EYE, egui::Rect::from_min_size(origin, Vec2::splat(height))),
                (NAME, egui::Rect::from_min_size(origin + Vec2::new(height, 0.0), Vec2::new(200.0, height))),
            ];
            dress(ListRow::new("Layer 1").cells(&cells)).show(ui);
        });
        fixture.room(Vec2::new(300.0, 100.0)).settle();
        fixture.texts().iter().find(|text| text.text == "Layer 1").expect("the label shows").rect.left()
    };
    let toggled = start(|row| row.toggle(ToggleCell::eye(EYE, true)));
    assert_eq!(start(|row| row.keep_column(EYE)), toggled, "the kept column stays empty");
    assert_eq!(start(|row| row.keep_column(EYE).keep_column(EYE)), toggled, "keeping it twice takes no more room");
    let bare = start(|row| row);
    assert!(bare < toggled, "without it the label starts in the first column");
    assert_eq!(start(|row| row.keep_column(ColumnKey::new("hidden"))), bare, "a column the row does not list changes nothing");
}

/// A kept toggle column after the label takes as much room from the label's wrapped lines as a toggle in it does.
#[trial]
fn a_kept_column_after_the_label_stays_empty() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::ToggleCell;
    const NAME: ColumnKey = ColumnKey::new("name");
    const EYE: ColumnKey = ColumnKey::new("eye");
    const LABELS: [&str; 3] = ["Shown", "Kept", "Bare"];
    let lines = "File ".repeat(31) + "File";
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0)), ColumnSpec::toggle(EYE, "", ToggleColumn::default())];
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").columns(columns).natural_height(true).show_items(ui, &source, &mut |key, icx| {
            let row = ListRow::new(LABELS[*key]).cells(icx.cells()).lines(lines.clone());
            match key {
                0 => row.toggle(ToggleCell::eye(EYE, true)),
                1 => row.keep_column(EYE),
                _ => row,
            }
        });
    });
    fixture.room(Vec2::new(140.0, 600.0)).settle();
    let [shown, kept, bare] = LABELS.map(|label| fixture.by_label(label).expect("the row shows").rect.height());
    assert_eq!(kept, shown, "the kept column leaves the lines as narrow as a toggle does");
    assert!(kept > bare, "without it the lines take the column's room");
}

/// In a list of toggle columns only, the label takes the room past the last column: it shows whole, as measure counts
/// it, and starts past its toggle.
#[trial]
fn a_label_in_a_list_of_toggle_columns_only_shows_whole_past_them() {
    use craft_behavior::ColumnKey;
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use std::cell::Cell;
    const CHECK: ColumnKey = ColumnKey::new("check");
    const LABEL: &str = "Order date and shipping region";
    let end = Rc::new(Cell::new(0.0_f32));
    let held = end.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let columns = vec![ColumnSpec::toggle(CHECK, "", ToggleColumn::default())];
        let _ = List::new("Fields").columns(columns).show_items(ui, &source, &mut |_, icx| {
            held.set(icx.cell(&CHECK).map_or(0.0, |cell| cell.right()));
            ListRow::new(LABEL).cells(icx.cells()).toggle(ToggleCell::check(CHECK, ToggleState::On, "{row}"))
        });
    });
    fixture.room(Vec2::new(400.0, 200.0));
    fixture.settle();
    let label = fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.job.text == LABEL => Some(text.clone()),
            _ => None,
        })
        .expect("the label paints");
    assert!(!label.galley.elided, "the label shows whole");
    assert!(label.pos.x > end.get(), "the label starts past the toggle column");
}

/// A toggle column holds one control-high toggle with room on each side: wider than its control-high row, narrower
/// than two toggles.
#[trial]
fn a_toggle_column_holds_one_toggle_with_room_on_each_side() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::ToggleCell;
    use std::cell::Cell;
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let eye = Rc::new(Cell::new(egui::Rect::NOTHING));
    let held = eye.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").columns(columns).show_items(ui, &source, &mut |key, icx| {
            held.set(icx.cell(&EYE).unwrap_or(egui::Rect::NOTHING));
            ListRow::new(NAMES[*key]).cells(icx.cells()).toggle(ToggleCell::eye(EYE, true))
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let cell = eye.get();
    assert!(cell.width() > cell.height(), "the toggle column is wider than its control-high row: {cell:?}");
    assert!(cell.width() < 2.0 * cell.height(), "the toggle column holds one toggle: {cell:?}");
}

/// Each cell node of a row lies in its own column: a leading and a trailing toggle cell, the label cell, a text cell
/// and a status cell each take their column's span of the row, not the whole row.
#[trial]
fn each_cell_node_of_a_row_takes_its_columns_bounds() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_theme::variant::Tone;
    use craft_ui::contract::{ColumnSpec, Role, ToggleColumn};
    use craft_ui::list::{CellStatus, ToggleCell};
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    const SIZE: ColumnKey = ColumnKey::new("size");
    const WARNINGS: ColumnKey = ColumnKey::new("warnings");
    const LOCK: ColumnKey = ColumnKey::new("lock");
    let cells = Rc::new(RefCell::new(Vec::new()));
    let held = cells.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()),
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)),
            ColumnSpec::new(SIZE, "Size", ColumnWidth::fill(1.0)),
            ColumnSpec::new(WARNINGS, "Warnings", ColumnWidth::fill(1.0)),
            ColumnSpec::toggle(LOCK, "", ToggleColumn::sweepable()),
        ];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").columns(columns).show_items(ui, &source, &mut |_, icx| {
            held.replace(icx.cells().to_vec());
            ListRow::new("Layer 1")
                .cells(icx.cells())
                .toggle(ToggleCell::eye(EYE, true))
                .cell(SIZE, "12 KB")
                .cell_status(WARNINGS, CellStatus::new(Tone::Warn, "2 warnings"))
                .toggle(ToggleCell::lock(LOCK, false))
        });
    });
    fixture.room(Vec2::new(600.0, 200.0));
    fixture.settle();
    let cells = cells.borrow();
    let column = |key: &ColumnKey| cells.iter().find(|(column, _)| column == key).map(|(_, rect)| *rect).expect("the row lists the column");
    let nodes = fixture.by_role(Role::CELL);
    assert_eq!(nodes.len(), 5, "one cell node per column: {nodes:?}");
    for node in &nodes {
        let tree = fixture.tree();
        let key = match tree.name_of(node.node) {
            Some("12 KB") => SIZE,
            Some("2 warnings") => WARNINGS,
            Some("Layer 1") => match tree.children_of(node.node).first().and_then(|child| tree.name_of(*child)) {
                Some(name) if name.contains("Lock") => LOCK,
                Some(_) => EYE,
                None => NAME,
            },
            other => panic!("an unexpected cell node {other:?}"),
        };
        let span = column(&key);
        assert!(
            (node.rect.left() - span.left()).abs() < 0.5 && (node.rect.right() - span.right()).abs() < 0.5,
            "the {key:?} cell spans its column: {:?}, the column {span:?}",
            node.rect
        );
    }
}

/// A row of read-outs tells its caption and its cells, in column order, as its value, so an agent reading the keyed row
/// alone gets what the line says (L-200); a row with no text cells tells no value.
#[trial]
fn a_rows_value_tells_its_caption_and_its_cells_in_column_order() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::ColumnSpec;
    const CAPTION: ColumnKey = ColumnKey::new("caption");
    const VALUE: ColumnKey = ColumnKey::new("value");
    const UNIT: ColumnKey = ColumnKey::new("unit");
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::new(CAPTION, "", ColumnWidth::fill(0.5)),
            ColumnSpec::new(VALUE, "", ColumnWidth::fill(0.25)),
            ColumnSpec::new(UNIT, "", ColumnWidth::fill(0.25)),
        ];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Read-outs").columns(columns).show_items(ui, &source, &mut |key, icx| {
            let row = ListRow::new(NAMES[*key]).automation_key(format!("readout.{key}")).cells(icx.cells());
            // Given out of column order: the value follows the columns.
            if *key == 0 { row.cell(UNIT, "percent").cell(VALUE, "37") } else { row }
        });
    });
    fixture.room(Vec2::new(500.0, 200.0)).settle();
    let tree = fixture.tree();
    let value_of = |key: &str| tree.find_key(key).first().and_then(|node| tree.value_of(*node)).map(str::to_owned);
    let value = value_of("readout.0").expect("a row with text cells tells a value");
    let at = |text: &str| value.find(text).unwrap_or_else(|| panic!("{value:?} tells {text:?}"));
    assert!(at(NAMES[0]) < at("37") && at("37") < at("percent"), "the caption, then the cells in column order: {value:?}");
    assert_eq!(value_of("readout.1"), None, "a row with no text cells tells none");
}

/// Each toggle cell of a row has one node, under its cell node and inside the cell: a leading eye reads as a switch
/// and a trailing check as a check box, each with its state and a click.
#[trial]
fn each_toggle_cell_of_a_row_has_one_node_with_its_state_and_click() {
    use craft_behavior::{ColumnKey, ColumnWidth, Mixed};
    use craft_ui::contract::{ColumnSpec, Role, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use craft_ui::testing::access::Declared;
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    const KEEP: ColumnKey = ColumnKey::new("keep");
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![
            ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()),
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)),
            ColumnSpec::toggle(KEEP, "", ToggleColumn::default()),
        ];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_toggled(|_, column| *column == EYE);
        let _ = List::new("Layers").columns(columns).show_items(ui, &source, &mut |_, icx| {
            let keep = ToggleCell::check(KEEP, ToggleState::Off, "Keep {row}");
            ListRow::new("Layer 1").cells(icx.cells()).toggle(ToggleCell::eye(EYE, true)).toggle(keep)
        });
    });
    fixture.room(Vec2::new(400.0, 200.0));
    fixture.settle();
    let tree = fixture.tree();
    let toggles: Vec<_> = tree
        .keys()
        .into_iter()
        .filter(|key| matches!(tree.role_of(*key), Some(role) if role == Role::SWITCH || role == Role::CHECK_BOX || role == Role::BUTTON))
        .collect();
    let found: Vec<_> = toggles.iter().map(|key| (tree.role_of(*key), tree.name_of(*key))).collect();
    assert_eq!(toggles.len(), 2, "one node per toggle cell: {found:?}");
    for key in toggles {
        let name = tree.name_of(key).unwrap_or_default().to_owned();
        assert!(name.contains("Layer 1"), "each toggle node is named after its row: {found:?}");
        let (role, state) = if name == "Keep Layer 1" { (Role::CHECK_BOX, false) } else { (Role::SWITCH, true) };
        assert_eq!(tree.role_of(key), Some(role), "{name} has its cell's role");
        assert_eq!(tree.toggled_of(key), Some(Mixed::Same(state)), "{name} carries its state");
        assert!(tree.declares_key(key, Declared::Click), "{name} takes a click");
        let cell = tree.parent_of_key(key).unwrap_or_else(|| panic!("{name} has a parent"));
        assert_eq!(tree.role_of(cell), Some(Role::CELL), "{name} sits under its cell node");
        let (inner, outer) = (tree.bounds_of(key).unwrap_or(egui::Rect::NOTHING), tree.bounds_of(cell).unwrap_or(egui::Rect::NOTHING));
        assert!(outer.expand(0.5).contains_rect(inner), "{name} lies inside its cell: {inner:?} in {outer:?}");
    }
}

/// A toggle cell's glyph rests in `text.muted` and reads in `text.normal` under the pointer.
#[trial]
fn a_toggle_glyph_rests_muted_and_reads_normal_under_the_pointer() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::ToggleCell;
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::pointer;
    use egui::Color32;
    use std::cell::Cell;
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let seen = Rc::new(Cell::new((egui::Rect::NOTHING, Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").columns(columns).show_items(ui, &source, &mut |key, icx| {
            held.set((icx.cell(&EYE).unwrap_or(egui::Rect::NOTHING), color(text.muted.0), color(text.normal.0)));
            ListRow::new(NAMES[*key]).cells(icx.cells()).toggle(ToggleCell::eye(EYE, true))
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let tints = |shapes: &[egui::Shape], cell: egui::Rect| -> Vec<Color32> {
        let mut tints: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if cell.contains(mesh.calc_bounds().center()) => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
                _ => None,
            })
            .flatten()
            .filter(|color| color.a() > 0)
            .collect();
        tints.dedup();
        tints
    };
    let (cell, muted, normal) = seen.get();
    let rest = tints(&fixture.frame_shapes(), cell);
    fixture.frame(vec![pointer::moved(cell.center())]);
    fixture.frame(Vec::new());
    let hovered = tints(&fixture.frame_shapes(), cell);
    assert!(!rest.is_empty() && rest.iter().all(|tint| *tint == muted), "the eye rests in text.muted {muted:?}: {rest:?}");
    assert!(
        !hovered.is_empty() && hovered.iter().all(|tint| *tint == normal),
        "the eye reads in text.normal {normal:?} under the pointer: {hovered:?}"
    );
}

/// A dimmed row (a shape inside a hidden group) rests its on toggle in `text.faint` with its name, not in the
/// `text.muted` of an ordinary row's toggle.
#[trial]
fn a_dimmed_rows_toggle_glyph_rests_faint() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{RowInk, ToggleCell};
    use craft_ui::runtime::env::Env;
    use egui::Color32;
    use std::cell::Cell;
    const EYE: ColumnKey = ColumnKey::new("eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let seen = Rc::new(Cell::new((egui::Rect::NOTHING, Color32::TRANSPARENT)));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let [r, g, b, a] = text.faint.0;
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").columns(columns).show_items(ui, &source, &mut |key, icx| {
            held.set((icx.cell(&EYE).unwrap_or(egui::Rect::NOTHING), Color32::from_rgba_unmultiplied(r, g, b, a)));
            ListRow::new(NAMES[*key]).cells(icx.cells()).toggle(ToggleCell::eye(EYE, true)).ink(RowInk::Dimmed)
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let (cell, faint) = seen.get();
    let mut tints: Vec<Color32> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if cell.contains(mesh.calc_bounds().center()) => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
            _ => None,
        })
        .flatten()
        .filter(|color| color.a() > 0)
        .collect();
    tints.dedup();
    assert!(!tints.is_empty() && tints.iter().all(|tint| *tint == faint), "the dimmed row's eye rests in text.faint {faint:?}: {tints:?}");
}

/// Two rows whose eye cell is on and whose lock cell is off; the source does not flip the first row's cells.
struct LockedFirst;

const LOCKED_EYE: craft_behavior::ColumnKey = craft_behavior::ColumnKey::new("eye");

impl craft_behavior::DisplayOrder<usize> for LockedFirst {
    fn len(&self) -> usize {
        2
    }

    fn key(&self, at: usize) -> usize {
        at
    }
}

impl craft_behavior::ItemSource<usize> for LockedFirst {
    fn toggled(&self, _: usize, column: &craft_behavior::ColumnKey) -> bool {
        *column == LOCKED_EYE
    }

    fn toggle_enabled(&self, at: usize, _: &craft_behavior::ColumnKey) -> bool {
        at != 0
    }
}

/// The outlined Off face uses the same disabled ink as an ordinary closed toggle.
#[trial]
fn a_closed_off_toggle_draws_its_outline_in_disabled_ink() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::ToggleCell;
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::pointer;
    use egui::{Color32, Rect, Shape};
    use std::cell::Cell;

    const EYE: ColumnKey = ColumnKey::new("outlined-eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let disabled = Rc::new(Cell::new(Color32::TRANSPARENT));
    let ink = disabled.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.text.disabled.0;
        ink.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let _ = List::new("Layers").columns(columns).show_items(ui, &LockedFirst, &mut |key, cx| {
            ListRow::new(NAMES[*key]).cells(cx.cells()).toggle(ToggleCell::eye(EYE, false).outlined_off())
        });
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    let closed = fixture.by_label("Visibility Artboard 1").expect("closed visibility cell").rect;
    let open = fixture.by_label("Visibility Artboard 2").expect("open visibility cell").rect;

    let outline_ink = |fixture: &mut Fixture, cell: Rect| {
        let outlines: Vec<_> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(outline) if cell.contains_rect(outline.rect) && outline.fill == Color32::TRANSPARENT && outline.stroke.width > 0.0 => {
                    Some(outline.stroke.color)
                }
                _ => None,
            })
            .collect();
        let [color] = outlines.as_slice() else {
            panic!("expected one empty outline in {cell:?}, got {outlines:?}");
        };
        *color
    };

    assert_eq!(outline_ink(&mut fixture, closed), disabled.get());
    assert_ne!(outline_ink(&mut fixture, open), disabled.get());
    fixture.frame(vec![pointer::moved(closed.center())]).idle(2);
    assert_eq!(outline_ink(&mut fixture, closed), disabled.get());
}

/// An Off box uses the same disabled ink as the glyph on a closed toggle.
#[trial]
fn a_closed_off_toggle_draws_its_box_in_disabled_ink() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::ToggleCell;
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::pointer;
    use egui::{Color32, Rect, Shape};
    use std::cell::Cell;

    const EYE: ColumnKey = ColumnKey::new("boxed-eye");
    const NAME: ColumnKey = ColumnKey::new("name");
    let disabled = Rc::new(Cell::new(Color32::TRANSPARENT));
    let ink = disabled.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.text.disabled.0;
        ink.set(Color32::from_rgba_unmultiplied(r, g, b, a));
        let columns = vec![ColumnSpec::toggle(EYE, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let _ = List::new("Layers")
            .columns(columns)
            .show_items(ui, &LockedFirst, &mut |key, cx| ListRow::new(NAMES[*key]).cells(cx.cells()).toggle(ToggleCell::eye(EYE, false).off_box()));
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    let closed = fixture.by_label("Visibility Artboard 1").expect("closed visibility cell");
    let open = fixture.by_label("Visibility Artboard 2").expect("open visibility cell");
    assert!(fixture.tree().is_disabled_key(closed.node));
    assert!(!fixture.tree().is_disabled_key(open.node));

    let box_ink = |fixture: &mut Fixture, cell: Rect| {
        let strokes: Vec<_> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(outline) if cell.contains_rect(outline.rect) && outline.stroke.width > 0.0 => Some(outline.stroke.color),
                _ => None,
            })
            .collect();
        let [color] = strokes.as_slice() else { panic!("expected one outline in {cell:?}, got {strokes:?}") };
        *color
    };
    assert_eq!(box_ink(&mut fixture, closed.rect), disabled.get());
    assert_ne!(box_ink(&mut fixture, open.rect), disabled.get());
    fixture.frame(vec![pointer::moved(closed.rect.center())]).idle(2);
    assert_eq!(box_ink(&mut fixture, closed.rect), disabled.get());
}

/// A toggle cell the source does not flip paints its glyph in `text.disabled` at rest, under the pointer and under a
/// press, shows no off glyph under the pointer, and its node reads disabled; the cells of a row that flips keep
/// `text.muted`, their off glyph under the pointer and enabled nodes.
#[trial]
fn a_toggle_cell_that_does_not_flip_paints_disabled_and_ignores_the_pointer() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, Role, ToggleColumn};
    use craft_ui::list::ToggleCell;
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::pointer;
    use egui::Color32;
    use std::cell::Cell;
    const LOCK: ColumnKey = ColumnKey::new("lock");
    const NAME: ColumnKey = ColumnKey::new("name");
    // The eye and lock cells of each row.
    let seen = Rc::new(Cell::new(([[egui::Rect::NOTHING; 2]; 2], Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        let columns = vec![
            ColumnSpec::toggle(LOCKED_EYE, "", ToggleColumn::sweepable()),
            ColumnSpec::toggle(LOCK, "", ToggleColumn::sweepable()),
            ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0)),
        ];
        let _ = List::new("Layers").columns(columns).show_items(ui, &LockedFirst, &mut |key, icx| {
            let (mut cells, ..) = held.get();
            cells[*key] = [LOCKED_EYE, LOCK].map(|column| icx.cell(&column).unwrap_or(egui::Rect::NOTHING));
            held.set((cells, color(text.disabled.0), color(text.muted.0)));
            ListRow::new(NAMES[*key]).cells(icx.cells()).toggle(ToggleCell::eye(LOCKED_EYE, true)).toggle(ToggleCell::lock(LOCK, false))
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let tints = |shapes: &[egui::Shape], cell: egui::Rect| -> Vec<Color32> {
        let mut tints: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if cell.contains(mesh.calc_bounds().center()) => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
                _ => None,
            })
            .flatten()
            .filter(|color| color.a() > 0)
            .collect();
        tints.dedup();
        tints
    };
    let ([[locked, locked_lock], [open, open_lock]], disabled, muted) = seen.get();
    let shapes = fixture.frame_shapes();
    let (rest, open_rest) = (tints(&shapes, locked), tints(&shapes, open));
    let mut hover = |cell: egui::Rect| {
        fixture.frame(vec![pointer::moved(cell.center())]);
        fixture.frame(Vec::new());
        tints(&fixture.frame_shapes(), cell)
    };
    let (locked_off, open_off) = (hover(locked_lock), hover(open_lock));
    let hovered = hover(locked);
    fixture.frame(vec![pointer::press(locked.center())]);
    let pressed = tints(&fixture.frame_shapes(), locked);
    fixture.frame(vec![pointer::release(locked.center())]);
    for (when, found) in [("at rest", &rest), ("under the pointer", &hovered), ("under a press", &pressed)] {
        assert!(!found.is_empty() && found.iter().all(|tint| *tint == disabled), "the locked eye reads text.disabled {disabled:?} {when}: {found:?}");
    }
    assert!(!open_rest.is_empty() && open_rest.iter().all(|tint| *tint == muted), "the open eye rests in text.muted {muted:?}: {open_rest:?}");
    assert!(locked_off.is_empty(), "the locked row's off lock shows no glyph under the pointer: {locked_off:?}");
    assert!(!open_off.is_empty(), "the open row's off lock shows its glyph under the pointer");
    let tree = fixture.tree();
    let switches: Vec<_> = tree.keys().into_iter().filter(|key| tree.role_of(*key) == Some(Role::SWITCH)).collect();
    let states = |row: &str| -> Vec<bool> {
        switches.iter().filter(|key| tree.name_of(**key).is_some_and(|name| name.contains(row))).map(|key| tree.is_disabled_key(*key)).collect()
    };
    assert_eq!(states(NAMES[0]), [true, true], "the locked row's toggle nodes read disabled");
    assert_eq!(states(NAMES[1]), [false, false], "the open row's toggle nodes read enabled");
}

/// Every filled rect among `shapes`, nested lists included.
fn fills(shapes: &[egui::Shape], out: &mut Vec<(egui::Rect, egui::Color32)>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => fills(inner, out),
            egui::Shape::Rect(rect) => out.push((rect.rect, rect.fill)),
            _ => {}
        }
    }
}

/// A list whose props name a surface paints it under its rows, over the list's rect.
#[trial]
fn a_list_paints_the_surface_its_props_name() {
    use craft_ui::runtime::env::Env;
    use craft_ui::style::SurfaceKind;
    use egui::{Color32, Rect};
    use std::cell::Cell;
    let shown = Rc::new(Cell::new((Rect::NOTHING, Color32::TRANSPARENT)));
    let held = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let [r, g, b, a] = Env::of(ui).tokens.tokens().color.surface.sunken.0;
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let out =
            List::new("Artboards").surface(SurfaceKind::Sunken).natural_height(true).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.set((out.response.rect, Color32::from_rgba_unmultiplied(r, g, b, a)));
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let (list, sunken) = shown.get();
    let mut seen = Vec::new();
    fills(&fixture.frame_shapes(), &mut seen);
    assert!(
        seen.iter().any(|(rect, fill)| *fill == sunken && rect.contains_rect(list.shrink(1.0)) && list.expand(1.0).contains_rect(*rect)),
        "a sunken fill covers the list {list:?}: {seen:?}"
    );
}

/// What a table of the three names shows with `pad`: its rect, its header cell's, its first row's and its empty
/// text's (the text of an empty table of the same props), and the pad in points.
fn padded(pad: craft_ui::contract::Pad) -> (egui::Rect, egui::Rect, egui::Rect, egui::Rect, f32) {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, pad_of};
    use craft_ui::runtime::env::Env;
    use craft_ui::table::Table;
    use std::cell::Cell;
    const EMPTY: &str = "No artboards";
    let shown = Rc::new(Cell::new((egui::Rect::NOTHING, 0.0)));
    let rig = |keys: &'static [usize], shown: Rc<Cell<(egui::Rect, f32)>>| {
        let mut fixture = Fixture::new(move |ui| {
            let source = keyed(keys, |key: &usize| *key);
            let columns = vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::Controls(4.0))];
            let table = Table::new("Artboards", columns).pad(pad).empty(EMPTY).natural_height(true);
            let out = table.show_items(ui, &source, &mut |key, icx| ListRow::new(NAMES[*key]).cells(icx.cells()));
            shown.set((out.response.rect, pad_of(&Env::of(ui).tokens, pad)));
        });
        fixture.room(Vec2::new(300.0, 200.0));
        fixture.settle();
        fixture
    };
    let fixture = rig(&[0, 1, 2], shown.clone());
    let (table, points) = shown.get();
    let header = fixture.by_label("Name").expect("the header cell shows").rect;
    let row = fixture.by_label(NAMES[0]).expect("the first row shows").rect;
    let mut empty = rig(&[], shown);
    fn text_at(shapes: &[egui::Shape], text: &str) -> Option<egui::Rect> {
        shapes.iter().find_map(|shape| match shape {
            egui::Shape::Vec(inner) => text_at(inner, text),
            egui::Shape::Text(shown) if shown.galley.text() == text => Some(shown.visual_bounding_rect()),
            _ => None,
        })
    }
    let text = text_at(&empty.frame_shapes(), EMPTY).expect("the empty table says so");
    (table, header, row, text, points)
}

/// A table's padding lies between its edge and everything it draws: the header, the rows and the empty text start the
/// pad further in than in an unpadded table.
#[trial]
fn a_padded_table_draws_its_header_rows_and_empty_text_inside_the_pad() {
    use craft_ui::contract::Pad;
    let (table, header, row, empty, pad) = padded(Pad::Control);
    let (bare, bare_header, bare_row, bare_empty, _) = padded(Pad::None);
    assert!(pad > 0.0, "the control pad is a width");
    let inside = table.shrink(pad - 0.5);
    for (name, rect) in [("header", header), ("row", row), ("empty text", empty)] {
        assert!(inside.contains_rect(rect), "the {name} {rect:?} sits inside the pad of {table:?}");
    }
    let start = |rect: egui::Rect, of: egui::Rect| rect.left() - of.left();
    assert!((start(header, table) - start(bare_header, bare) - pad).abs() <= 1.0, "the header starts the pad further in");
    assert!((start(row, table) - start(bare_row, bare) - pad).abs() <= 1.0, "the rows start the pad further in");
    assert!((start(empty, table) - start(bare_empty, bare) - pad).abs() <= 1.0, "the empty text starts the pad further in");
    assert!((header.top() - table.top() - (bare_header.top() - bare.top()) - pad).abs() <= 1.0, "the header starts the pad lower");
}

/// The ink of the text run `label` paints in `shapes`.
fn ink_of(shapes: &[egui::Shape], label: &str) -> egui::Color32 {
    shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                let vertex = text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next();
                Some(text.override_text_color.or(vertex.filter(|color| *color != egui::Color32::PLACEHOLDER)).unwrap_or(text.fallback_color))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{label} paints no text"))
}

/// A selected row's trailing captions use the ink paired with its selection, also while hovered.
#[trial]
fn a_selected_rows_trailing_text_uses_the_selection_ink() {
    let mut fixture = Fixture::new(|ui| {
        let row = ListRow::new("Layer").selected(true).trailing_named("Photo", "Photo").trailing_strong("fx", "Effects");
        craft_ui::testing::show_as_only_item(ui, row);
    });
    fixture.settle();
    let check = |shapes: &[egui::Shape]| {
        let label = ink_of(shapes, "Layer");
        assert_eq!(ink_of(shapes, "Photo"), label);
        assert_eq!(ink_of(shapes, "fx"), label);
    };
    check(&fixture.frame_shapes());
    let at = fixture.by_label("Layer").expect("the selected row").center();
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).settle();
    check(&fixture.frame_shapes());
}

/// The fill of the plate `shapes` paint in `part` (none when it is clear) and the colours of the glyph there.
fn part_look(shapes: &[egui::Shape], part: egui::Rect) -> (Option<egui::Color32>, Vec<egui::Color32>) {
    let (mut plate, mut glyph) = (None, Vec::new());
    for shape in shapes {
        match shape {
            egui::Shape::Rect(rect) if part.expand(0.5).contains_rect(rect.rect) && rect.fill.a() > 0 => plate = Some(rect.fill),
            egui::Shape::Mesh(mesh) if part.contains(mesh.calc_bounds().center()) => {
                glyph.extend(mesh.vertices.iter().map(|vertex| vertex.color).filter(|color| color.a() > 0));
            }
            egui::Shape::Path(path) if part.contains(path.visual_bounding_rect().center()) && path.fill.a() > 0 => glyph.push(path.fill),
            _ => {}
        }
    }
    glyph.dedup();
    (plate, glyph)
}

/// The buttons at the end of a selected row (vectorcraft#14243): under the pointer and while pressed their plate is a
/// translucent tint, so the selection's fill shows through it, and their glyph reads in the selection's ink, at rest
/// too. A disabled one keeps the disabled ink and shows no plate.
#[trial]
fn a_selected_rows_part_buttons_tint_the_selection_and_read_in_its_ink() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::testing::pointer;
    for mode in [Mode::Dark, Mode::Light] {
        let mut fixture = Fixture::new(|ui| {
            let row = ListRow::new("Layer")
                .selected(true)
                .trailing_part(TrailingPart::new(0), TrailingFace::Icon(part_icon()), "Options")
                .trailing_part(TrailingPart::new(1), TrailingFace::toggle(part_icon(), false), "Solo")
                .trailing_part(TrailingPart::new(2), TrailingFace::disclosure(false), "Effects")
                .trailing_part(TrailingPart::new(3), TrailingFace::Icon(part_icon()), "Bake")
                .part_enabled(TrailingPart::new(3), false);
            craft_ui::testing::show_as_only_item(ui, row);
        });
        fixture.theme(mode, Contrast::Standard).settle();
        let rest = fixture.frame_shapes();
        let ink = ink_of(&rest, "Layer");
        for name in ["Options", "Solo", "Effects"] {
            let part = fixture.by_label(name).expect("the part shows").rect;
            assert_eq!(part_look(&rest, part), (None, vec![ink]), "{name} rests in the selection's ink with no plate in {mode:?}");
            fixture.frame(vec![pointer::moved(part.center())]).settle();
            let (hover, glyph) = part_look(&fixture.frame_shapes(), part);
            assert_eq!(glyph, [ink], "{name} keeps the selection's ink under the pointer in {mode:?}");
            if name == "Effects" {
                assert_eq!(hover, None, "a disclosure has no plate in {mode:?}");
                continue;
            }
            let hover = hover.expect("a button shows its plate under the pointer");
            assert!(hover.a() < u8::MAX, "the selection's fill shows through the plate of {name} in {mode:?}: {hover:?}");
            fixture.frame(vec![pointer::press(part.center())]).settle();
            let (pressed, glyph) = part_look(&fixture.frame_shapes(), part);
            fixture.frame(vec![pointer::release(part.center())]).settle();
            assert_eq!(glyph, [ink], "{name} keeps the selection's ink while pressed in {mode:?}");
            let pressed = pressed.expect("a button shows its plate while pressed");
            assert!(pressed.a() > hover.a() && pressed.a() < u8::MAX, "the press tints {name} more than the pointer in {mode:?}: {pressed:?}");
        }
        let off = fixture.by_label("Bake").expect("the disabled part shows").rect;
        fixture.frame(vec![pointer::moved(off.center())]).settle();
        let (plate, glyph) = part_look(&fixture.frame_shapes(), off);
        assert_eq!(plate, None, "a disabled part shows no plate in {mode:?}");
        assert!(!glyph.is_empty() && !glyph.contains(&ink), "a disabled part reads in the disabled ink in {mode:?}: {glyph:?}");
    }
}

/// The disclosure of a selected group row, before its label, reads in the selection's ink. Under a status tone, whose
/// fill covers the selection, it looks as it does on the same row while it is not selected.
#[trial]
fn a_selected_group_rows_disclosure_reads_in_the_selection_ink() {
    let look = |selected: bool, tone: Option<craft_theme::variant::Tone>| {
        let mut fixture = Fixture::new(move |ui| {
            let row = ListRow::new("Group").depth(0).group(false).selected(selected);
            let row = if let Some(tone) = tone { row.status_tone(tone) } else { row };
            craft_ui::testing::show_as_only_item(ui, row);
        });
        fixture.settle();
        let row = fixture.by_label("Group").expect("the group row").node;
        let part = craft_ui::testing::pointer::part_rect_of_node(fixture.ctx(), row.into(), craft_behavior::PartKey::new("disclosure"));
        let shapes = fixture.frame_shapes();
        (part_look(&shapes, part.expect("the disclosure")).1, ink_of(&shapes, "Group"))
    };
    let (glyph, ink) = look(true, None);
    assert_eq!(glyph, [ink], "the disclosure reads in the selection's ink");
    let toned = |selected: bool| look(selected, Some(craft_theme::variant::Tone::Bad)).0;
    assert!(!toned(true).is_empty(), "CONTROL: the disclosure shows under a tone");
    assert_eq!(toned(true), toned(false), "the selection under the tone does not change the disclosure");
}

/// A toggle that is on at the end of a selected row shows an off toggle's look inverted: a plate in the selection's ink,
/// with a glyph that reads on it, also under the pointer, and dimmed while disabled. That holds too in an app whose toggles light only their glyph
/// in the accent, which may be the selection's own color.
#[trial]
fn a_selected_rows_on_toggle_stands_out_from_an_off_one() {
    use craft_ui::buttons::ActiveLook;
    use craft_ui::list::{TrailingFace, TrailingPart};
    for active in [ActiveLook::Accent, ActiveLook::Ink] {
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(active);
                },
                |ui| {
                    let row = ListRow::new("Track").selected(true);
                    let row = row.trailing_part(TrailingPart::new(0), TrailingFace::toggle(part_icon(), true), "Solo");
                    let row = row.trailing_part(TrailingPart::new(1), TrailingFace::toggle(part_icon(), true), "Arm");
                    let row = row.part_enabled(TrailingPart::new(1), false);
                    craft_ui::testing::show_as_only_item(ui, row);
                },
            );
        });
        fixture.settle();
        let on = fixture.by_label("Solo").expect("the on toggle").rect;
        let disabled = fixture.by_label("Arm").expect("the disabled on toggle").rect;
        let rest = fixture.frame_shapes();
        let (plate, _) = part_look(&rest, disabled);
        assert!(plate.is_some() && plate != part_look(&rest, on).0, "{active:?}: a disabled on toggle's plate is dimmed: {plate:?}");
        fixture.frame(vec![craft_ui::testing::pointer::moved(on.center())]).settle();
        for (state, shapes) in [("at rest", rest), ("under the pointer", fixture.frame_shapes())] {
            let (plate, glyph) = part_look(&shapes, on);
            let plate = plate.expect("the on toggle's plate");
            assert_eq!(plate, ink_of(&shapes, "Track"), "{active:?}: the plate is in the selection's ink {state}");
            let [glyph] = glyph[..] else { panic!("{active:?}: the glyph has one color {state}: {glyph:?}") };
            let contrast = craft_theme::contrast_ratio(glyph.into(), plate.into());
            let least = craft_theme::non_text_contrast_min(craft_theme::Contrast::Standard);
            assert!(contrast >= least, "{active:?}: the glyph {glyph:?} reads on the plate {plate:?} {state}: {contrast}");
        }
    }
}

/// A status tone fills its row over the selection, so a part's button there looks as it does on the same row while it
/// is not selected.
#[trial]
fn a_status_row_keeps_its_part_buttons_look_when_it_is_selected() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    let look = |selected: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let row = ListRow::new("Brush").status_tone(craft_theme::variant::Tone::Bad).selected(selected);
            let row = row.trailing_part(TrailingPart::new(0), TrailingFace::Icon(part_icon()), "Options");
            craft_ui::testing::show_as_only_item(ui, row);
        });
        fixture.settle();
        let part = fixture.by_label("Options").expect("the part shows").rect;
        fixture.frame(vec![craft_ui::testing::pointer::moved(part.center())]).settle();
        part_look(&fixture.frame_shapes(), part)
    };
    let selected = look(true);
    assert!(selected.0.is_some() && !selected.1.is_empty(), "CONTROL: the button shows its plate and glyph: {selected:?}");
    assert_eq!(selected, look(false), "the selection under the tone does not change the button");
}

/// A part's button on the highlighted row of a command list tints the highlight and reads in its ink.
#[trial]
fn a_part_button_tints_the_highlight_of_a_command_row() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::options("Commands").show_items(ui, &source, &mut |key, _| {
            let row = ListRow::new(NAMES[*key]).option().command_row();
            row.trailing_part(TrailingPart::new(0), TrailingFace::Icon(part_icon()), format!("Pin {key}"))
        });
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    let part = fixture.by_label("Pin 0").expect("the part shows").rect;
    fixture.frame(vec![craft_ui::testing::pointer::moved(part.center())]).settle();
    let shapes = fixture.frame_shapes();
    let (plate, glyph) = part_look(&shapes, part);
    assert!(plate.is_some_and(|plate| plate.a() < u8::MAX), "the highlight shows through the plate: {plate:?}");
    assert_eq!(glyph, [ink_of(&shapes, NAMES[0])], "the glyph reads in the highlight's ink");
}

/// The chosen row of a radio list has no fill of its own, so a part's button there looks as on a row that is not chosen.
#[trial]
fn a_radio_lists_chosen_row_keeps_its_part_buttons_look() {
    use craft_ui::list::{ChosenOption, TrailingFace, TrailingPart};
    let look = |chosen: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let row = ListRow::new("Option").option().selected(chosen);
            let row = row.trailing_part(TrailingPart::new(0), TrailingFace::Icon(part_icon()), "Pin");
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(ChosenOption::Radio);
                },
                |ui| {
                    craft_ui::testing::show_as_only_item(ui, row);
                },
            );
        });
        fixture.settle();
        let part = fixture.by_label("Pin").expect("the part shows").rect;
        part_look(&fixture.frame_shapes(), part).1
    };
    let chosen = look(true);
    assert!(!chosen.is_empty(), "CONTROL: the button shows its glyph");
    assert_eq!(chosen, look(false), "the choice does not change the button");
}

/// A disabled row's text takes the disabled ink, in a list row and an option row alike.
#[trial]
fn a_disabled_row_paints_its_text_in_the_disabled_ink() {
    let scene = |ui: &mut egui::Ui| {
        let rows = [ListRow::new("Alpha"), ListRow::new("Beta").enabled(false), ListRow::new("Gamma").option().enabled(false)];
        for (at, row) in rows.into_iter().enumerate() {
            ui.push_id(at, |ui| craft_ui::testing::show_as_only_item(ui, row));
        }
    };
    let mut frames = craft_ui::testing::Frames::new();
    frames.idle(4, scene);
    let shapes = frames.frame_shapes(scene);
    let (enabled, disabled, option) = (ink_of(&shapes, "Alpha"), ink_of(&shapes, "Beta"), ink_of(&shapes, "Gamma"));
    assert_ne!(disabled, enabled, "a disabled row's text is not in the enabled ink");
    assert_eq!(option, disabled, "an option row and a list row share the disabled ink");
}

/// A disabled table shows its rows and its column headers, the sorted one too, in the ink of a row that is disabled
/// itself; an enabled table shows only that row in it.
#[trial]
fn a_disabled_table_paints_its_rows_and_headers_in_the_disabled_ink() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSort, ColumnSpec};
    use craft_ui::table::Table;

    const NAME: ColumnKey = ColumnKey::new("name");
    const SIZE: ColumnKey = ColumnKey::new("size");
    for enabled in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let columns =
                vec![ColumnSpec::new(NAME, "Name", ColumnWidth::Controls(6.0)), ColumnSpec::new(SIZE, "Size", ColumnWidth::Controls(4.0)).sortable()];
            let source = keyed(&[0_usize, 1], |key: &usize| *key);
            let table = Table::new("Files", columns).sort(Some(ColumnSort::ascending(SIZE))).enabled(enabled);
            let _ = table.show_items(ui, &source, &mut |key, icx| ListRow::new(NAMES[*key]).cells(icx.cells()).enabled(*key == 0));
        });
        fixture.room(Vec2::new(400.0, 200.0)).settle();
        let shapes = fixture.frame_shapes();
        let off = ink_of(&shapes, NAMES[1]);
        for text in [NAMES[0], "Name", "Size"] {
            assert_eq!(ink_of(&shapes, text) == off, !enabled, "{text} in a table that is enabled: {enabled}");
        }
        let header = fixture.by_label("Size").expect("the sorted header is exposed").rect;
        let arrow = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if header.contains(mesh.calc_bounds().center()) => mesh.vertices.first().map(|vertex| vertex.color),
            _ => None,
        });
        assert_eq!(arrow, Some(ink_of(&shapes, "Size")), "the sort arrow is in its label's ink in a table that is enabled: {enabled}");
    }
}

/// A row's own button reports no press while its list is disabled.
#[trial]
fn a_row_button_of_a_disabled_list_takes_no_press() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use std::cell::Cell;
    let enabled = Rc::new(Cell::new(true));
    let gate = enabled.clone();
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&[0_usize], |key: &usize| *key);
        let out = List::new("Artboards").enabled(gate.get()).show_items(ui, &source, &mut |key, _| {
            let face = TrailingFace::Icon(craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("settings")));
            ListRow::new(NAMES[*key]).trailing_part(TrailingPart::new(0), face, "Options")
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(320.0, 200.0)).settle();
    for (on, presses) in [(true, 1), (false, 0)] {
        enabled.set(on);
        fixture.settle();
        let button = fixture.by_label("Options").expect("the row's button is exposed");
        assert_eq!(fixture.tree().is_disabled_key(button.node), !on, "the button's node in a list that is enabled: {on}");
        seen.borrow_mut().clear();
        fixture.click(&button).settle();
        let pressed = seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Item(_, RowEvent::Trailing { .. }))).count();
        assert_eq!(pressed, presses, "a click on the button of a list that is enabled: {on}");
    }
}

/// A right-click on the empty space below the rows asks for the list's own menu, not a row's, and leaves the selection
/// alone.
#[trial]
fn a_right_click_below_the_rows_asks_for_the_lists_own_menu() {
    use craft_ui::testing::pointer;
    let (mut fixture, seen) = rig(|_| None);
    let (list, last) = (fixture.by_label("Artboards").expect("the list").rect, fixture.by_label(NAMES[2]).expect("the last row").rect);
    assert!(list.bottom() > last.bottom() + 8.0, "the list is taller than its rows: {list:?} {last:?}");
    let below = egui::Pos2::new(last.center().x, (last.bottom() + list.bottom()) / 2.0);
    fixture.frame(vec![pointer::moved(below), pointer::secondary(below, true)]);
    fixture.frame(vec![pointer::secondary(below, false)]).settle();
    let events = seen.borrow();
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::EmptyContextMenu { .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_) | CollectionEvent::Selection { .. })), "{events:?}");
}

/// A list with the edge press `edge` (none without), and what it reported.
fn edge_rig(edge: bool) -> (Fixture, Events) {
    use craft_behavior::{Cursor, CursorIcon};
    use craft_keymap::Mods;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let mut list = List::new("Artboards");
        if edge {
            // Only the line under the first row takes the press.
            list = list.edge_press(Mods::ALT, |above: &usize, _: &usize| (*above == 0).then_some(Cursor::System(CursorIcon::Crosshair)));
        }
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    (fixture, seen)
}

/// Alt-click on the line between two rows: with an edge press the line takes it (its cursor, `EdgePressed`, no row
/// picked) where the test takes the rows, and the rows keep it on a line the test refuses.
#[trial]
fn an_edge_press_takes_the_alt_click_on_the_line_it_accepts() {
    use craft_behavior::{Cursor, CursorIcon};
    use egui::{Modifiers, Pos2};
    let (mut fixture, seen) = edge_rig(true);
    let line = |fixture: &Fixture, row: &str| {
        let rect = fixture.by_label(row).expect("the row").rect;
        Pos2::new(rect.center().x, rect.bottom() - 1.0)
    };
    let first = line(&fixture, NAMES[0]);
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![craft_ui::testing::pointer::moved(first)]).idle(1);
    assert_eq!(craft_ui::runtime::cursor::current(fixture.ctx()), Some(Cursor::System(CursorIcon::Crosshair)), "the line's cursor");
    fixture.click_at(first).settle();
    {
        let events = seen.borrow();
        assert!(events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { above: 0, below: 1, .. })), "{events:?}");
        assert!(!events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "no row is picked: {events:?}");
    }
    seen.borrow_mut().clear();
    let second = line(&fixture, NAMES[1]);
    fixture.click_at(second).settle();
    fixture.hold(Modifiers::NONE);
    let events = seen.borrow();
    assert!(!events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { .. })), "a refused line: {events:?}");
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "the row takes the click: {events:?}");
}

/// A pen or finger tapping the line with Alt held: its lift releases the button and leaves the window in the same
/// frame, as egui reports a lifted contact, and the line still takes the click.
#[trial]
fn an_edge_press_takes_a_pen_tap_that_lifts_out_of_the_window() {
    use egui::{Event, Modifiers, PointerButton, Pos2};
    let (mut fixture, seen) = edge_rig(true);
    let rect = fixture.by_label(NAMES[0]).expect("the row").rect;
    let line = Pos2::new(rect.center().x, rect.bottom() - 1.0);
    let button = |pressed| Event::PointerButton { pos: line, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![craft_ui::testing::pointer::moved(line)]).idle(1);
    fixture.frame(vec![button(true)]);
    fixture.frame(vec![button(false), craft_ui::testing::pointer::gone()]).settle();
    fixture.hold(Modifiers::NONE);
    let events = seen.borrow();
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { above: 0, below: 1, .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "no row is picked: {events:?}");
}

/// A tap whose press, lift and leaving all come in one frame: the press machine reports the click a frame later,
/// with the pointer gone, and the line it went down on still takes it.
#[trial]
fn an_edge_press_takes_a_tap_that_lands_and_lifts_in_one_frame() {
    use egui::{Event, Modifiers, PointerButton, Pos2};
    let (mut fixture, seen) = edge_rig(true);
    let rect = fixture.by_label(NAMES[0]).expect("the row").rect;
    let line = Pos2::new(rect.center().x, rect.bottom() - 1.0);
    let button = |pressed| Event::PointerButton { pos: line, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![craft_ui::testing::pointer::moved(line)]).idle(1);
    fixture.frame(vec![button(true), button(false), craft_ui::testing::pointer::gone()]).settle();
    fixture.hold(Modifiers::NONE);
    let events = seen.borrow();
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { above: 0, below: 1, .. })), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "no row is picked: {events:?}");
}

/// The primary press lifts on the line it took while a secondary press lifts on another line in the same frame, as
/// the pointer leaves: the click goes to the line where the primary press lifted.
#[trial]
fn an_edge_press_reads_where_the_primary_press_lifted() {
    use egui::{Event, Modifiers, PointerButton, Pos2};
    let (mut fixture, seen) = edge_rig(true);
    let line = |fixture: &Fixture, row: &str| {
        let rect = fixture.by_label(row).expect("the row").rect;
        Pos2::new(rect.center().x, rect.bottom() - 1.0)
    };
    let (first, second) = (line(&fixture, NAMES[0]), line(&fixture, NAMES[1]));
    let button = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::ALT };
    fixture.hold(Modifiers::ALT);
    fixture.frame(vec![craft_ui::testing::pointer::moved(first)]).idle(1);
    fixture.frame(vec![button(first, PointerButton::Primary, true)]).idle(1);
    fixture.frame(vec![button(first, PointerButton::Secondary, true)]).idle(1);
    fixture
        .frame(vec![
            button(first, PointerButton::Primary, false),
            craft_ui::testing::pointer::moved(second),
            button(second, PointerButton::Secondary, false),
            craft_ui::testing::pointer::gone(),
        ])
        .settle();
    fixture.hold(Modifiers::NONE);
    let events = seen.borrow();
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { above: 0, below: 1, .. })), "{events:?}");
}

/// A list without an edge press is unchanged: an Alt-click on the line between two rows picks a row.
#[trial]
fn a_list_without_an_edge_press_gives_the_line_to_the_rows() {
    use egui::{Modifiers, Pos2};
    let (mut fixture, seen) = edge_rig(false);
    let rect = fixture.by_label(NAMES[0]).expect("the row").rect;
    fixture.hold(Modifiers::ALT).click_at(Pos2::new(rect.center().x, rect.bottom() - 1.0)).settle();
    fixture.hold(Modifiers::NONE);
    let events = seen.borrow();
    assert!(!events.iter().any(|event| matches!(event, CollectionEvent::EdgePressed { .. })), "{events:?}");
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::Selection { .. })), "{events:?}");
}

/// A revealed row far below the view, past rows no pass built yet and taller than the list's estimate, shows wholly
/// in view in the frame that reveals it: the list measures the rows it scrolls past before it places them, runs the
/// frame once, and measures no row twice.
#[trial]
fn a_revealed_row_past_unbuilt_rows_taller_than_the_estimate_shows_wholly_in_one_pass() {
    use craft_ui::list::ThumbSize;
    use std::cell::Cell;
    const ROWS: usize = 40;
    let names: Vec<String> = (0..ROWS).map(|at| format!("Photo {at:02}")).collect();
    let reveal = Rc::new(Cell::new(None::<usize>));
    let asked = reveal.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..ROWS).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let mut list = List::new("Photos");
        if let Some(key) = asked.take() {
            list = list.reveal(key);
        }
        list.show_items(ui, &source, &mut |key, _| ListRow::new(names[*key].clone()).thumb(ThumbSize::Large, |_, _| {}));
    });
    fixture.room(Vec2::new(300.0, 300.0));
    fixture.settle();
    let view = |fixture: &Fixture| fixture.by_label("Photos").expect("the list's node").rect;
    let in_view = |fixture: &Fixture, name: &str| fixture.by_label(name).is_some_and(|row| view(fixture).contains_rect(row.rect));
    assert!(in_view(&fixture, "Photo 00") && !in_view(&fixture, "Photo 39"), "the list starts at the top");

    reveal.set(Some(ROWS - 1));
    fixture.idle(1);
    assert!(in_view(&fixture, "Photo 39"), "the revealed row shows wholly in the frame that reveals it");
    assert_eq!(fixture.passes(), 1, "the reveal runs the frame once");
    let measures = craft_ui::runtime::measure::row_measures(fixture.ctx());
    assert!(!measures.is_empty() && measures.iter().all(|(_, count)| *count == 1), "no row is measured twice in the pass: {measures:?}");
    fixture.idle(2);
    assert!(in_view(&fixture, "Photo 39"), "the row stays in view");

    reveal.set(Some(0));
    fixture.idle(1);
    assert!(in_view(&fixture, "Photo 00"), "the first row scrolls back wholly into view");
}

/// A search result opened in its long folder shows the files both before and after it.
#[trial]
fn a_centered_reveal_shows_both_neighbours() {
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..80).collect();
        let source = keyed(&keys, |key: &usize| *key);
        List::new("Files").reveal(60).center_reveal(true).show_items(ui, &source, &mut |key, _| ListRow::new(format!("File {key}")));
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let view = fixture.by_label("Files").expect("the list's node").rect;
    for key in 59..=61 {
        assert!(fixture.by_label(&format!("File {key}")).is_some_and(|row| view.contains_rect(row.rect)), "file {key} fully in view");
    }
}

/// A row that comes back just above the first row in view (an undo that restores it) and is revealed in the same pass
/// shows: the reveal names it as the anchor, so the anchor rule does not keep the row that was first in view in place
/// and push the revealed row out above the view.
#[trial]
fn a_row_restored_above_the_view_and_revealed_stays_in_view() {
    use std::cell::{Cell, RefCell};
    const ROWS: usize = 40;
    let keys = Rc::new(RefCell::new((0..ROWS).filter(|&at| at != 20).collect::<Vec<usize>>()));
    let reveal = Rc::new(Cell::new(None::<usize>));
    let (shown, asked) = (keys.clone(), reveal.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = shown.borrow().clone();
        let source = keyed(&keys, |key: &usize| *key);
        let mut list = List::new("Slides");
        if let Some(key) = asked.take() {
            list = list.reveal(key);
        }
        list.show_items(ui, &source, &mut |key, _| ListRow::new(format!("Slide {key:02}")));
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let view = |fixture: &Fixture| fixture.by_label("Slides").expect("the list's node").rect;
    let in_view = |fixture: &Fixture, name: &str| fixture.by_label(name).is_some_and(|row| view(fixture).contains_rect(row.rect));
    // A reveal from below puts Slide 21 at the top of the view.
    reveal.set(Some(ROWS - 1));
    fixture.idle(2);
    reveal.set(Some(21));
    fixture.idle(2);
    let top = fixture.by_label("Slide 21").expect("the revealed row").rect;
    assert!((top.top() - view(&fixture).top()).abs() <= 2.0 && !in_view(&fixture, "Slide 19"), "Slide 21 is first in view");

    keys.borrow_mut().insert(20, 20);
    reveal.set(Some(20));
    fixture.idle(3);
    assert!(in_view(&fixture, "Slide 20"), "the restored and revealed row shows");
}

/// One disclosure glyph: a section's disclosure and a row's trailing disclosure each paint one filled triangle, the
/// same size, and no stroked chevron.
#[trial]
fn a_sections_disclosure_and_a_rows_trailing_disclosure_paint_the_same_triangle() {
    use craft_ui::contract::{Bind, Show as _};
    use craft_ui::controls::disclosure::Disclosure;
    use craft_ui::list::{TrailingFace, TrailingPart};
    let triangles = |fixture: &mut Fixture| -> Vec<Vec2> {
        let shapes = fixture.frame_shapes();
        assert!(!shapes.iter().any(|shape| matches!(shape, egui::Shape::Path(path) if !path.closed)), "no stroked chevron paints");
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) => Some(mesh.calc_bounds().size()),
                _ => None,
            })
            .collect()
    };
    let mut section = Fixture::new(|ui| {
        let _ = Disclosure::new(Bind::given(true)).label("Details").show(ui);
    });
    section.room(Vec2::new(300.0, 200.0));
    section.settle();
    let mut row = Fixture::new(|ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            ListRow::new(NAMES[*key]).trailing_part(TrailingPart::new(1), TrailingFace::disclosure(true), "Effects")
        });
    });
    row.room(Vec2::new(300.0, 200.0));
    row.settle();
    let (section, row) = (triangles(&mut section), triangles(&mut row));
    assert_eq!((section.len(), row.len()), (1, 1), "each paints one filled triangle: {section:?} {row:?}");
    assert!((section[0] - row[0]).length() < 0.01, "the two triangles are the same size: {section:?} {row:?}");
}

/// A thumbnail is square and framed around its picture: the frame is a square-cornered rect whose inside the picture
/// fills, so nothing of the picture shows past the frame, and the row holds the frame.
#[trial]
fn a_thumbnails_frame_is_square_and_lies_outside_its_picture() {
    use craft_ui::list::ThumbSize;
    use std::cell::Cell;
    let picture = Rc::new(Cell::new(egui::Rect::NOTHING));
    let painted = picture.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let painted = painted.clone();
            ListRow::new(NAMES[*key]).thumb(ThumbSize::Medium, move |_, rect| painted.set(rect))
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let picture = picture.get();
    let row = fixture.by_label(NAMES[0]).expect("the row").rect;
    let frame = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(rect) if !rect.stroke.is_empty() && rect.rect.contains_rect(picture) && rect.rect != picture => Some(rect.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a frame paints around the picture {picture:?}"));
    assert_eq!(frame.corner_radius, egui::CornerRadius::ZERO, "the frame is square");
    let inner = frame.rect.shrink(frame.stroke.width);
    assert!(inner.contains_rect(picture) && picture.contains_rect(inner.shrink(0.01)), "the picture fills the frame's inside: {frame:?} {picture:?}");
    assert!(row.contains_rect(frame.rect), "the row holds the frame: {row:?} {frame:?}");
}

/// Custom slide proportions survive list layout; unusable ratios take the same square geometry as a square thumbnail.
#[trial]
fn custom_thumbnail_ratios_keep_their_geometry_and_invalid_ratios_are_square() {
    use craft_ui::list::{ThumbAspect, ThumbSize};
    let ratios = [1.37, 2.71, 0.63, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0];
    let pictures = Rc::new(RefCell::new(vec![egui::Rect::NOTHING; ratios.len() + 1]));
    let painted = pictures.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..=ratios.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Slide sizes").show_items(ui, &source, &mut |key, _| {
            let at = *key;
            let aspect = ratios.get(at).copied().map(ThumbAspect::from_ratio).unwrap_or(ThumbAspect::SQUARE);
            let painted = painted.clone();
            ListRow::new(format!("Slide size {at}")).thumb_aspect(ThumbSize::Large, aspect, move |_, rect| painted.borrow_mut()[at] = rect)
        });
    });
    fixture.room(Vec2::new(600.0, 1800.0));
    fixture.settle();
    let pictures = pictures.borrow();
    let square = pictures[ratios.len()];
    assert!(square.is_positive());
    for (at, ratio) in ratios.into_iter().enumerate() {
        let picture = pictures[at];
        assert!(fixture.by_label(&format!("Slide size {at}")).expect("the row").rect.contains_rect(picture));
        if ratio.is_finite() && ratio > 0.0 {
            assert!((picture.width() / picture.height() - ratio).abs() < 0.001, "the picture keeps its custom aspect");
        } else {
            assert!((picture.width() - square.width()).abs() < 0.01 && (picture.height() - square.height()).abs() < 0.01);
        }
    }
}

/// Fitted thumbnails keep their pictures' shapes in the size's square box, the frame hugging each picture: the longer
/// side is the box's, the row stands as tall as its tallest picture (or the box with `thumb_box_high`), the label
/// follows the picture, and a clipped row's thumbnail moves right by half its box.
#[trial]
fn fitted_thumbnails_keep_their_shape_and_stand_the_row_by_the_picture() {
    use craft_ui::list::{ThumbAspect, ThumbSize};
    const ROWS: [&str; 6] = ["Wide", "Square", "Tall", "Wide in a box", "Wide clipped", "Wide with a square mask"];
    let pictures = Rc::new(RefCell::new(vec![egui::Rect::NOTHING; ROWS.len() + 1]));
    let painted = pictures.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..ROWS.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let at = *key;
            let aspect = match at {
                1 => ThumbAspect::SQUARE,
                2 => ThumbAspect::new(5, 8),
                _ => ThumbAspect::new(8, 5),
            };
            let paint = painted.clone();
            let mut row = ListRow::new(ROWS[at]).thumb(ThumbSize::Small, move |_, rect| paint.borrow_mut()[at] = rect).thumb_fit(aspect);
            match at {
                3 => row = row.thumb_box_high(),
                4 => row = row.clipped(true),
                5 => {
                    let paint = painted.clone();
                    row = row.extra_thumb_fit(ThumbAspect::SQUARE, move |_, rect| paint.borrow_mut()[ROWS.len()] = rect);
                }
                _ => {}
            }
            row
        });
    });
    fixture.room(Vec2::new(400.0, 600.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let pictures = pictures.borrow();
    let [wide, square, tall, boxed, clipped, masked] = [0, 1, 2, 3, 4, 5].map(|at| pictures[at]);
    let mask = pictures[ROWS.len()];
    let height = |name: &str| fixture.by_label(name).expect("the row").rect.height();
    let label_x = |name: &str| fixture.texts().iter().find(|text| text.text == name).expect("the row paints its label").rect.left();
    let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
    assert!(near(wide.width(), wide.height() * 1.6), "the wide picture keeps its shape: {wide:?}");
    assert!(near(tall.height(), tall.width() * 1.6), "the tall picture keeps its shape: {tall:?}");
    assert!(near(wide.width(), square.width()) && near(tall.height(), square.height()), "the longer side is the box's: {wide:?} {tall:?} {square:?}");
    assert!(near(mask.width(), mask.height()) && near(mask.width(), square.width()), "an extra picture keeps its own shape: {mask:?}");
    // The frame hugs the picture: no band of the slot inside it.
    let frame = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(rect) if !rect.stroke.is_empty() && rect.rect.contains_rect(wide) && rect.rect != wide => Some(rect.rect),
            _ => None,
        })
        .expect("a frame paints around the wide picture");
    assert!(near(frame.height(), wide.height() + 2.0) && near(frame.width(), wide.width() + 2.0), "the frame hugs the picture: {frame:?} {wide:?}");
    assert!(height("Wide") < height("Square"), "a wide picture stands its row lower than a square one");
    assert!(near(height("Tall"), height("Square")), "a tall picture stands its row as a square one does");
    assert!(near(height("Wide in a box"), height("Square")), "a boxed row is as tall as its box: {boxed:?}");
    assert!(near(height("Wide with a square mask"), height("Square")), "the tallest picture sets the row: {masked:?}");
    assert!(label_x("Tall") < label_x("Wide"), "the label follows a narrow picture");
    let shift = clipped.left() - wide.left();
    assert!(near(shift, (square.width() + 2.0) / 2.0), "a clipped thumbnail moves right by half its box: {shift}");
}

/// A clipped row's mark points down at the row it is clipped to, in both reading directions (photocraft#23071), its
/// arm toward the thumbnail, on whichever side of the mark `leading_first` puts it.
#[trial]
fn a_clipped_rows_arrow_points_down_at_its_base() {
    use craft_ui::list::ThumbSize;
    for (rtl, leading_first, pictured) in [false, true].into_iter().flat_map(|rtl| [(rtl, false, true), (rtl, true, true), (rtl, true, false)]) {
        let picture = Rc::new(RefCell::new(egui::Rect::NOTHING));
        let painted = picture.clone();
        let mut fixture = Fixture::new(move |ui| {
            let source = keyed(&[0_usize], |key: &usize| *key);
            let _ = List::new("Layers").show_items(ui, &source, &mut |_, _| {
                let row = ListRow::new("Clipped").clipped(true).leading_first(leading_first);
                if !pictured {
                    return row;
                }
                let paint = painted.clone();
                row.thumb(ThumbSize::Small, move |_, rect| *paint.borrow_mut() = rect)
            });
        });
        if rtl {
            fixture.direction(craft_i18n::Direction::Rtl);
        }
        fixture.settle();
        let case = format!("right to left {rtl}, leading first {leading_first}, pictured {pictured}");
        let paths: Vec<Vec<egui::Pos2>> = fixture
            .frame_shapes()
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Path(path) if !path.closed && path.points.len() == 3 => Some(path.points),
                _ => None,
            })
            .collect();
        let [shaft, head] = paths.as_slice() else { panic!("{case}: the mark is a bent shaft and an arrowhead: {paths:?}") };
        let tip = head[1];
        assert!(tip.y > head[0].y && tip.y > head[2].y, "{case}: the head points down: {head:?}");
        assert!(shaft[2].distance(tip) < 0.5 && shaft[0].y < tip.y, "{case}: the shaft comes down to the tip: {shaft:?} {head:?}");
        // Without a leading part `leading_first` moves nothing, and the arm reaches toward the label.
        assert_eq!(shaft[0].x < tip.x, rtl != (leading_first && pictured), "{case}: the arm's side: {shaft:?}");
        if pictured {
            let thumb = picture.borrow().center().x;
            assert_eq!(shaft[0].x < tip.x, thumb < tip.x, "{case}: the arm is on the thumbnail's side: {shaft:?} {thumb}");
        }
    }
}

/// `thumb_scale` scales fitted thumbnails as it does others: scaled to nothing a fitted thumbnail is not drawn, and a
/// larger scale draws a larger picture in a taller row.
#[trial]
fn thumb_scale_scales_fitted_thumbnails() {
    use craft_ui::list::{ThumbAspect, ThumbSize};
    const ROWS: [&str; 3] = ["Hidden", "Plain", "Doubled"];
    const SCALES: [f32; 3] = [0.0, 1.0, 2.0];
    let pictures = Rc::new(RefCell::new(vec![egui::Rect::NOTHING; ROWS.len()]));
    let painted = pictures.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..ROWS.len()).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let at = *key;
            let paint = painted.clone();
            ListRow::new(ROWS[at])
                .thumb(ThumbSize::Small, move |_, rect| paint.borrow_mut()[at] = rect)
                .thumb_fit(ThumbAspect::SQUARE)
                .thumb_scale(SCALES[at])
        });
    });
    fixture.room(Vec2::new(400.0, 600.0));
    fixture.settle();
    let pictures = pictures.borrow();
    let height = |name: &str| fixture.by_label(name).expect("the row").rect.height();
    assert!(pictures[0] == egui::Rect::NOTHING || pictures[0].area() <= 0.0, "a fitted thumbnail scaled to nothing is not drawn: {:?}", pictures[0]);
    assert!(pictures[1].area() > 0.0, "a fitted thumbnail at scale 1 is drawn: {:?}", pictures[1]);
    assert!(pictures[2].width() > pictures[1].width(), "a larger scale draws a wider picture: {:?} {:?}", pictures[2], pictures[1]);
    assert!(height("Doubled") > height("Plain"), "a larger scale stands the row taller");
}

/// The ghost of a dragged extra fitted thumbnail takes that thumbnail's own shape, not the first thumbnail's.
#[trial]
fn a_dragged_extra_thumbnail_ghost_takes_its_own_shape() {
    use craft_ui::list::{RowDragSpot, ThumbAspect, ThumbSize, ThumbTarget};
    let mask = Rc::new(std::cell::Cell::new(egui::Rect::NOTHING));
    let painted = mask.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let painted = painted.clone();
            ListRow::new(NAMES[*key])
                .thumb(ThumbSize::Large, |_, _| {})
                .thumb_fit(ThumbAspect::new(8, 3))
                .extra_thumb_fit(ThumbAspect::SQUARE, move |_, rect| painted.set(rect))
                .part_drag(RowDragSpot::Thumb(ThumbTarget::Extra(0)), 7_u32)
        });
    });
    fixture.room(Vec2::new(400.0, 200.0));
    fixture.settle();
    let from = mask.get().center();
    let by = Vec2::new(60.0, 30.0);
    fixture.drag_hold_at(from, by);
    let at = from + by;
    let shapes = fixture.frame_shapes();
    let ghost = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(rect) if !rect.stroke.is_empty() && (rect.rect.center() - at).length() < 1.0 => Some(rect.rect),
            _ => None,
        })
        .expect("the drag paints a ghost frame at the pointer");
    let near = |a: f32, b: f32| (a - b).abs() <= 2.0;
    assert!(near(ghost.width(), ghost.height()), "the ghost of the square mask is square, not the wide first picture's shape: {ghost:?}");
    assert!(near(ghost.width(), mask.get().width() + 2.0), "the ghost is the mask's slot: {ghost:?} {:?}", mask.get());
}

/// A row whose label comes from styled spans draws its match, and nothing else of the label, on the highlight, and the
/// joined text names the row. A row that dropped the spans would draw the label as one plain span.
#[trial]
fn a_row_labelled_from_spans_highlights_only_its_match_and_is_named_by_the_joined_text() {
    use craft_ui::primitives::Span;
    const JOINED: &str = "over the harbour at dusk";
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed(JOINED));
        let _ = List::new("Results").show_items(ui, &source, &mut |_, _| {
            let spans = vec![Span::new("over the "), Span::new("harbour").highlight(), Span::new(" at dusk")];
            ListRow::new(JOINED).label_spans(spans)
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    assert!(fixture.by_label(JOINED).is_some(), "the joined text names the row");
    let shapes = fixture.frame_shapes();
    let galley = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(shown) if shown.galley.text() == JOINED => Some(shown.galley.clone()),
            _ => None,
        })
        .expect("the row draws its label whole");
    let marked: Vec<&str> = galley
        .job
        .sections
        .iter()
        .filter(|section| section.format.background != egui::Color32::TRANSPARENT)
        .filter_map(|section| galley.job.text.get(section.byte_range.start.0..section.byte_range.end.0))
        .collect();
    assert_eq!(marked, ["harbour"], "only the match is drawn on the highlight");
}

/// What a double click on the second row of a list with `select` and `allow_empty`, nothing selected, reports, and the
/// selection it leaves with a host that keeps every selection the list reports.
fn double_clicked(
    select: craft_ui::contract::SelectMode,
    allow_empty: bool,
) -> (Vec<CollectionEvent<usize, RowEvent>>, craft_behavior::Selection<usize>) {
    use craft_behavior::{Selection, SelectionModel as _};
    use craft_ui::contract::Bind;
    let state = Rc::new(RefCell::new((Vec::new(), Selection::default())));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let given = held.borrow().1.clone();
        let list = List::new("Artboards").select(select).allow_empty(allow_empty).selection(Bind::given(given));
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        let (events, selection) = &mut *held.borrow_mut();
        for event in &out.events {
            if let CollectionEvent::Selection { change, .. } = event {
                selection.apply(change.clone());
            }
        }
        events.extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    state.borrow_mut().0.clear();
    let row = fixture.by_label(NAMES[1]).expect("the second row");
    fixture.click(&row).settle();
    fixture.click(&row).settle();
    state.take()
}

/// A double click on an unselected row selects it and activates it once, with no selection change after the
/// activation: the second click keeps what the first selected. In a single selection that may be empty the row stays
/// selected; the second click does not deselect it.
#[trial]
fn a_double_click_selects_the_row_activates_it_once_and_changes_nothing_after() {
    use craft_ui::contract::SelectMode;
    for (select, allow_empty) in [(SelectMode::Multi, false), (SelectMode::Single, true)] {
        let (events, selection) = double_clicked(select, allow_empty);
        let selected: Vec<usize> = (0..NAMES.len()).filter(|key| selection.contains(key)).collect();
        assert_eq!(selected, [1], "{select:?}: the row is selected: {events:?}");
        let activations: Vec<usize> =
            events.iter().enumerate().filter_map(|(at, event)| matches!(event, CollectionEvent::Activate(1)).then_some(at)).collect();
        assert_eq!(activations.len(), 1, "{select:?}: one activation: {events:?}");
        let last_change = events.iter().rposition(|event| matches!(event, CollectionEvent::Selection { .. }));
        assert!(last_change.is_some_and(|at| at < activations[0]), "{select:?}: selected before the activation, not after: {events:?}");
    }
}

/// An injected click of count 2 (an agent's double click) activates the row it lands on, as a real double click does,
/// even when the client paces its steps a quarter second apart, as the apps' automation rigs do.
#[trial]
fn an_injected_double_click_paced_by_its_client_activates_the_row() {
    use craft_ui::runtime::windows::WindowHost;
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let out = List::new("Artboards").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        seen.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let at = fixture.by_label(NAMES[1]).expect("the second row").rect.center();
    events.borrow_mut().clear();
    let host = WindowHost::of(fixture.ctx());
    host.inject_click(egui::ViewportId::ROOT, at, craft_behavior::PointerButton::Primary, 2, craft_keymap::Mods::NONE, false);
    for _ in 0..16 {
        if host.injected_idle() {
            break;
        }
        fixture.advance(0.25).frame(Vec::new());
    }
    assert!(host.injected_idle(), "the injected click ran");
    fixture.settle();
    let activations = events.borrow().iter().filter(|event| matches!(event, CollectionEvent::Activate(1))).count();
    assert_eq!(activations, 1, "the double click activates the row once: {:?}", events.borrow());
}

/// A reorder drag held in the bottom edge band scrolls the rows on every frame, and a frame egui runs twice scrolls
/// them once; held below the list it still scrolls; moved back over the middle rows, the rows stay and no frame is
/// asked for.
#[trial]
fn a_row_dragged_to_the_edge_scrolls_the_list_and_rests_without_frames() {
    use craft_ui::contract::{ReorderRule, Sizing};
    use craft_ui::testing::pointer::moved;
    use egui::Pos2;
    use std::borrow::Cow;
    use std::cell::Cell;

    const ROWS: usize = 40;
    let name = |at: usize| format!("Layer {at}");
    let list_id = Id::NULL.with("long-rows");
    let discard = Rc::new(Cell::new(false));
    let asks = discard.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..ROWS).collect();
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| Cow::Owned(format!("Layer {key}")));
        let list = List::new("Layers").id(list_id).sizing(Sizing::Content).max_rows(6).reorder(ReorderRule::new());
        list.show_items(ui, &source, &mut |key, _| ListRow::new(format!("Layer {key}")));
        if asks.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.room(Vec2::new(300.0, 400.0));
    fixture.settle();
    let list = fixture.node_of(list_id).expect("the list's node").rect;
    let first = fixture.by_label(&name(0)).expect("the first row").rect;
    let row = fixture.by_label(&name(1)).expect("the second row").rect.min.y - first.min.y;
    // How far the rows have scrolled, from the first row whose top is in view: its place in the rows, less how far
    // below the rows' top it sits. Rows above the view are not built, or sit above the top.
    let scrolled = |fixture: &Fixture| {
        (0..ROWS)
            .find_map(|at| {
                let shown = fixture.by_label(&name(at)).filter(|shown| shown.rect.min.y >= first.min.y - 0.5 && shown.rect.height() >= row - 0.5)?;
                Some(at as f32 * row - (shown.rect.min.y - first.min.y))
            })
            .unwrap_or(0.0)
    };

    let grab = fixture.by_label(&name(4)).expect("a row near the bottom").rect.center();
    let band = Pos2::new(grab.x, list.max.y - row / 4.0);
    fixture.drag_hold_at(grab, band - grab);
    let mut last = scrolled(&fixture);
    assert!(last > 0.0, "the drag into the bottom band scrolls the rows");
    for _ in 0..3 {
        fixture.frame(Vec::new());
        let now = scrolled(&fixture);
        assert!(now > last, "every frame in the band scrolls on: {now} after {last}");
        last = now;
    }

    // Two frames of one pass each, then two frames of which the first runs twice: the second pair scrolls as far as
    // the first (two steps), not a step further. Each pair is measured after a one-pass frame.
    let before = scrolled(&fixture);
    fixture.frame(Vec::new()).frame(Vec::new());
    assert_eq!(fixture.passes(), 1, "a frame of the held drag runs one pass");
    let between = scrolled(&fixture);
    discard.set(true);
    fixture.frame(Vec::new());
    discard.set(false);
    assert_eq!(fixture.passes(), 2, "the trial's frame ran twice");
    fixture.frame(Vec::new());
    let (plain, rerun) = (between - before, scrolled(&fixture) - between);
    assert!(plain > 0.0 && rerun < plain * 1.25, "a frame run twice scrolls one frame's step: {rerun} against {plain}");

    let below = Pos2::new(grab.x, list.max.y + 2.0 * row);
    fixture.frame(vec![moved(below)]).frame(Vec::new());
    let past = scrolled(&fixture);
    fixture.idle(2);
    assert!(scrolled(&fixture) > past, "held below the list, the rows still scroll");

    fixture.frame(vec![moved(Pos2::new(grab.x, list.center().y))]).idle(2);
    let rest = scrolled(&fixture);
    fixture.frame(Vec::new());
    assert_eq!(scrolled(&fixture), rest, "over the middle rows nothing scrolls");
    assert!(!fixture.repaint_requested(), "a drag held over the middle rows asks for no frame");
    fixture.release_at(Pos2::new(grab.x, list.center().y));
}

/// A right click on a row's button asks for the row's menu, as a right click elsewhere on the row does, and does not
/// press the button: an attachment's Save button opens the attachment's menu.
#[trial]
fn a_secondary_click_on_a_trailing_part_opens_the_row_menu() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::primitives::IconSpec;
    use craft_ui::testing::pointer;
    const SAVES: [&str; 3] = ["Save 1", "Save 2", "Save 3"];
    let row = |key: usize| {
        ListRow::new(NAMES[key]).trailing_part(
            TrailingPart::new(0),
            TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("settings"))),
            SAVES[key],
        )
    };
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), row);
    let button = fixture.by_label(SAVES[1]).expect("the part has a node").center();
    fixture.frame(vec![pointer::moved(button), pointer::secondary(button, true)]);
    fixture.frame(vec![pointer::secondary(button, false)]).settle();
    let events = seen.borrow();
    assert!(events.iter().any(|event| matches!(event, CollectionEvent::ContextMenu(request) if request.key == 1)), "the row's menu: {events:?}");
    assert!(
        !events.iter().any(|event| matches!(event, CollectionEvent::Item(_, RowEvent::Trailing { .. }))),
        "the button is not pressed: {events:?}"
    );
}

/// A right click on a component in a row that opens its own context menu (a swatch's) opens that menu and the row asks
/// for none, while a right click elsewhere on a row still asks for the row's: the component's context opener makes it
/// take the secondary press, as a part that senses `CONTEXT_CLICK` does.
#[trial]
fn a_right_click_on_a_component_with_its_own_menu_in_a_row_opens_that_menu_and_not_the_rows() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::{Show as _, ShowContainer as _};
    use craft_ui::menu::{Menu, MenuItem};
    use craft_ui::testing::pointer;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let swatch = Rc::new(RefCell::new(None::<egui::Response>));
        let shown = swatch.clone();
        let out = List::new("Artboards").show_items(ui, &source, &mut |key, _| {
            let row = ListRow::new(NAMES[*key]);
            if *key != 1 {
                return row;
            }
            let shown = shown.clone();
            row.trailing_field(Button::new("Swatch"), move |out| *shown.borrow_mut() = Some(out.response))
        });
        held.borrow_mut().extend(out.events);
        let swatch = swatch.borrow_mut().take();
        if let Some(response) = swatch {
            let _ = Menu::context("Swatch options", &response).show(ui, |ui, _| {
                let _ = MenuItem::new("Invert").show(ui);
            });
        }
    });
    fixture.room(Vec2::new(320.0, 200.0));
    fixture.settle();
    let right_click = |fixture: &mut Fixture, at: egui::Pos2| {
        fixture.frame(vec![pointer::moved(at), pointer::secondary(at, true)]);
        fixture.frame(vec![pointer::secondary(at, false)]).settle();
    };
    let menus = |seen: &Events| seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::ContextMenu(_))).count();
    let label = fixture.by_label(NAMES[0]).expect("the first row shows").rect.center();
    right_click(&mut fixture, label);
    assert!(menus(&seen) > 0, "a right click on a row asks for the row's menu: {:?}", seen.borrow());
    seen.borrow_mut().clear();
    let swatch = fixture.by_label("Swatch").expect("the second row hosts the swatch").center();
    right_click(&mut fixture, swatch);
    assert!(fixture.by_label("Invert").is_some(), "the swatch's own menu opens");
    assert_eq!(menus(&seen), 0, "the row asks for no menu: {:?}", seen.borrow());
}

/// A status cell's tip is the cell's description, and its action is reached from the keyboard: into the list, onto
/// the row's parts, and Enter reports the action with the cell's column.
#[trial]
fn a_status_cell_action_is_reached_by_keys_and_reports_its_column() {
    use craft_behavior::{ColumnKey, ColumnWidth, Selection};
    use craft_theme::variant::Tone;
    use craft_ui::contract::{Bind, ColumnSpec};
    use craft_ui::list::CellStatus;
    use egui::{Key, Modifiers};
    const NAME: ColumnKey = ColumnKey::new("name");
    const WARNINGS: ColumnKey = ColumnKey::new("warnings");
    const TIP: &str = "Its form fields are flattened.\nTwo bookmarks point to pages that are not kept.";
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(WARNINGS, "Warnings", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Files").columns(columns).selection(Bind::given(Selection::single(0)));
        let out = list.show_items(ui, &source, &mut |_, icx| {
            let status = CellStatus::new(Tone::Warn, "2 warnings").tip(TIP).action("Details");
            ListRow::new("report.pdf").cells(icx.cells()).cell_status(WARNINGS, status)
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let cell = fixture.by_label("2 warnings").expect("the status cell has a node");
    assert_eq!(fixture.tree().description_of(cell.node), Some(TIP), "the tip is the cell's description");
    let details = fixture.by_label("Details").expect("the action has a node");

    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), details.node, "the keys reach the action");
    seen.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let actions: Vec<ColumnKey> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Item(0, RowEvent::CellAction { column, .. }) => Some(column.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(actions, [WARNINGS], "Enter on the action reports it once, with its column");
}

/// The row a collection reports under the pointer: the hovered row, none over the empty space below the rows, and
/// none while a drag is held over a row.
#[trial]
fn a_collection_reports_the_row_under_the_pointer() {
    use craft_ui::contract::ReorderRule;
    use craft_ui::testing::pointer;
    use egui::Pos2;
    use std::cell::Cell;
    let hovered = Rc::new(Cell::new(None::<usize>));
    let held = hovered.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let out = List::new("Artboards").reorder(ReorderRule::new()).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.set(out.hovered);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let row = |fixture: &Fixture, at: usize| fixture.by_label(NAMES[at]).expect("the row shows").rect;
    let (first, second, last) = (row(&fixture, 0), row(&fixture, 1), row(&fixture, 2));
    fixture.frame(vec![pointer::moved(second.center())]).settle();
    assert_eq!(hovered.get(), Some(1), "the row under the pointer");
    let list = fixture.by_label("Artboards").expect("the list").rect;
    assert!(list.bottom() > last.bottom() + 8.0, "the list is taller than its rows: {list:?} {last:?}");
    fixture.frame(vec![pointer::moved(Pos2::new(last.center().x, (last.bottom() + list.bottom()) / 2.0))]).settle();
    assert_eq!(hovered.get(), None, "no row under the pointer below the rows");
    fixture.drag_hold_at(first.center(), last.center() - first.center());
    assert_eq!(hovered.get(), None, "no row while a drag is held over one");
    fixture.release_at(last.center());
    fixture.frame(vec![pointer::moved(second.center())]).settle();
    assert_eq!(hovered.get(), Some(1), "after the drag the row under the pointer again");
}

/// Where the text shape that paints `text` lies among `shapes`, nested lists included.
fn painted_at(shapes: &[egui::Shape], text: &str) -> Option<egui::Rect> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Vec(inner) => painted_at(inner, text),
        egui::Shape::Text(shown) if shown.galley.text() == text => Some(shown.galley.rect.translate(shown.pos.to_vec2())),
        _ => None,
    })
}

/// A list's row of a document's field name, with its labels as document text aligned `align` (`None` for UI text):
/// the row's rect and its label's.
fn document_row(align: Option<craft_ui::primitives::HAlign>) -> (egui::Rect, egui::Rect) {
    use craft_ui::fonts::FontRef;
    use craft_ui::list::DocumentRows;
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let mut list = List::new("Fields");
        if let Some(align) = align {
            // A document size well above the interface's body size.
            list = list.document_rows(DocumentRows::new(FontRef::proportional(), 32.0, align));
        }
        let _ = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
    });
    fixture.room(Vec2::new(400.0, 300.0));
    fixture.settle();
    let row = fixture.by_label(NAMES[0]).expect("the row shows").rect;
    let label = painted_at(&fixture.frame_shapes(), NAMES[0]).expect("the label paints");
    (row, label)
}

/// A list of document rows lays its labels out at the document's size, the row growing to hold them; a centred label
/// centres on the row's width, a start-aligned one starts at the row's start; a row of UI text keeps its text size.
#[trial]
fn document_rows_take_the_documents_size_and_alignment() {
    use craft_ui::primitives::HAlign;
    let (plain_row, plain) = document_row(None);
    let (start_row, start) = document_row(Some(HAlign::Start));
    let (centred_row, centred) = document_row(Some(HAlign::Center));
    assert!(start.height() > plain.height(), "the label is at the document's size: {start:?} against {plain:?}");
    assert!(start_row.height() > plain_row.height(), "the row grows for it: {start_row:?} against {plain_row:?}");
    assert!(start_row.expand(0.5).contains_rect(start), "the row holds its label: {start:?} in {start_row:?}");
    assert!(start.center().x < start_row.center().x, "a start-aligned label starts at the row's start: {start:?} in {start_row:?}");
    assert!(plain.center().x < plain_row.center().x, "a row of UI text keeps its label at the start: {plain:?} in {plain_row:?}");
    assert!((centred.center().x - centred_row.center().x).abs() < 1.0, "a centred label centres on the row: {centred:?} in {centred_row:?}");
}

/// A row of document text shows its further shortcuts only when its whole label fits beside them, measured at the
/// document's size and where its alignment puts it. The first shortcut always shows.
#[trial]
fn a_document_row_keeps_its_whole_label_before_its_further_shortcuts() {
    use craft_ui::fonts::FontRef;
    use craft_ui::list::DocumentRows;
    use craft_ui::primitives::HAlign;
    const LABEL: &str = "Quarterly figures";
    const KEYS: [&str; 3] = ["Ctrl+Shift+F1", "Ctrl+Shift+F2", "Ctrl+Shift+F3"];
    for align in [HAlign::Start, HAlign::Center] {
        // The shortcuts that show in a list `width` wide, and whether the whole label does.
        let shown_in = |width: f32| {
            let mut fixture = Fixture::new(move |ui| {
                let keys = [0_usize];
                let source = keyed(&keys, |key: &usize| *key);
                let list = List::new("Fields").document_rows(DocumentRows::new(FontRef::proportional(), 32.0, align));
                let chords = KEYS.map(|key| (key.to_owned(), key.to_owned()));
                let _ = list.show_items(ui, &source, &mut |_, _| ListRow::new(LABEL).trailing_chords(chords.clone()));
            });
            fixture.room(Vec2::new(width, 300.0));
            fixture.settle();
            let shown = KEYS.iter().filter(|key| painted_at(&fixture.frame_shapes(), key).is_some()).count();
            let label = fixture.texts().iter().find(|run| run.text == LABEL).expect("the label paints");
            (shown, !label.elided && label.clip.expand(0.5).contains_rect(label.rect))
        };
        let seen: Vec<(usize, bool)> = (0..60).map(|at| shown_in(200.0 + 20.0 * at as f32)).collect();
        assert_eq!(seen.first(), Some(&(1, false)), "{align:?}: a narrow row keeps the first shortcut");
        assert_eq!(seen.last(), Some(&(3, true)), "{align:?}: a wide row shows everything");
        let cut: Vec<_> = seen.iter().filter(|(shown, whole)| *shown > 1 && !whole).collect();
        assert_eq!(cut, Vec::<&(usize, bool)>::new(), "{align:?}: {seen:?}");
        assert!(seen.is_sorted_by_key(|(shown, _)| *shown), "{align:?}: {seen:?}");
    }
}

/// The texts among `names` the latest frame painted, top to bottom.
fn painted_rows(fixture: &Fixture, names: &[&str]) -> Vec<String> {
    let mut runs: Vec<(f32, String)> =
        fixture.texts().iter().filter(|run| names.contains(&run.text.as_str())).map(|run| (run.rect.top(), run.text.clone())).collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    runs.dedup_by(|a, b| a.1 == b.1);
    runs.into_iter().map(|(_, text)| text).collect()
}

/// A branch of a bookmarks tree in display order, every group open: each node's title and depth.
const BRANCHES: [(&str, usize); 3] = [("İSTANBUL ŞUBESİ", 0), ("Kış dönemi", 1), ("Ankara", 0)];

/// [`BRANCHES`] as the display order of a tree list, keyed by place.
struct Branches;

impl craft_behavior::DisplayOrder<usize> for Branches {
    fn len(&self) -> usize {
        BRANCHES.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn depth(&self, at: usize) -> usize {
        BRANCHES[at].1
    }

    fn has_children(&self, at: usize) -> bool {
        BRANCHES.get(at + 1).is_some_and(|next| next.1 > BRANCHES[at].1)
    }

    fn open(&self, _: usize) -> bool {
        true
    }
}

impl craft_behavior::ItemSource<usize> for Branches {}

/// A filter keeps a row when any of its texts matches the query, and in a tree it keeps the ancestors of a match
/// above it. Case and the dotted and dotless i fold the way the scope's folder folds them: `istanbul` finds
/// `İSTANBUL`, and `KIŞ` finds `Kış`.
#[trial]
fn a_filter_matches_any_of_a_rows_texts_and_keeps_the_ancestors_of_a_match() {
    use craft_behavior::DisplayOrder as _;
    use craft_ui::runtime::env::Label;
    use std::cell::Cell;
    const NOTES: [&str; 3] = ["Cover", "Back page", "Inside"];
    let query = Rc::new(Cell::new(""));
    let asked = query.clone();
    let mut flat = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Artboards").filter(asked.get(), |key: &usize| vec![Label::from(NAMES[*key]), Label::from(NOTES[*key])]);
        let _ = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
    });
    flat.room(Vec2::new(300.0, 200.0));
    flat.settle();
    assert_eq!(painted_rows(&flat, &NAMES), NAMES, "an empty query keeps every row");
    query.set("back");
    flat.settle();
    assert_eq!(painted_rows(&flat, &NAMES), [NAMES[1]], "a row matches by a text other than its label");

    let tree_query = Rc::new(Cell::new(""));
    let asked = tree_query.clone();
    let mut tree = Fixture::new(move |ui| {
        let list = List::new("Bookmarks").tree(true).filter(asked.get(), |key: &usize| vec![Label::from(BRANCHES[*key].0)]);
        let _ = list.show_items(ui, &Branches, &mut |key, _| {
            let (title, depth) = BRANCHES[*key];
            let row = ListRow::new(title).depth(depth);
            if Branches.has_children(*key) { row.group(true) } else { row }
        });
    });
    tree.room(Vec2::new(300.0, 200.0));
    tree.settle();
    let titles: Vec<&str> = BRANCHES.iter().map(|(title, _)| *title).collect();
    let cases: [(&str, &[&str]); 3] = [("istanbul", &[BRANCHES[0].0]), ("KIŞ", &[BRANCHES[0].0, BRANCHES[1].0]), ("izmir", &[])];
    for (asked, kept) in cases {
        tree_query.set(asked);
        tree.settle();
        assert_eq!(painted_rows(&tree, &titles), kept, "the rows {asked:?} keeps, parents first");
    }
}

/// A group row's triangle is named after the row as a screen reader hears it: a row drawn "March" whose accessible
/// name is "March 2025" has the triangle "Expand March 2025", so two rows with one caption are told apart. A row
/// without an accessible name keeps naming its triangle after its label.
#[trial]
fn a_triangle_is_named_after_the_rows_accessible_name() {
    const MONTHS: [(&str, Option<&str>); 3] = [("March", Some("March 2025")), ("March", Some("March 2026")), ("April", None)];
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Months").tree(true);
        let _ = list.show_items(ui, &source, &mut |key, _| {
            let (title, name) = MONTHS[*key];
            let row = ListRow::new(title).depth(0).group(false);
            match name {
                Some(name) => row.accessible_name(name),
                None => row,
            }
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    assert!(fixture.by_label("Expand March 2025").is_some(), "the first March's triangle names its year");
    assert!(fixture.by_label("Expand March 2026").is_some(), "the second March's triangle names its year");
    assert!(fixture.by_label("Expand March").is_none(), "no triangle is named by the drawn caption alone");
    assert!(fixture.by_label("Expand April").is_some(), "a row without an accessible name names its triangle after its label");
}

/// The position a row's content reads is the row's in the source the app gave, whichever rows the filter leaves out.
#[trial]
fn a_filtered_row_reads_its_position_in_the_source() {
    use craft_ui::runtime::env::Label;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [10_usize, 11, 12];
        let source = keyed(&keys, |key: &usize| *key);
        let mut built = Vec::new();
        let list = List::new("Artboards").filter("keep", |key: &usize| vec![Label::from(if *key == 11 { "drop" } else { "keep" })]);
        let _ = list.show_items(ui, &source, &mut |key, cx| {
            built.push((*key, cx.at, cx.row_index));
            ListRow::new(format!("Row {key}"))
        });
        held.borrow_mut().extend(built);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let mut seen = seen.borrow().clone();
    // What every frame reads counts. A pass may measure a row before it shows it, so a row can be built more than once.
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [(10, 0, 0), (12, 2, 1)], "the key, the position in the source and the row shown");
}

/// A row that a rename request names stays listed while its rename runs, though the query excludes it, and goes when
/// the rename ends.
#[trial]
fn a_row_in_rename_stays_listed_while_the_filter_excludes_it() {
    use craft_ui::runtime::env::Label;
    use egui::{Key, Modifiers};
    let shown = Rc::new(RefCell::new(Vec::<usize>::new()));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (rows, held) = (shown.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Artboards").id(list_id()).rename(true).filter(NAMES[0], |key: &usize| vec![Label::from(NAMES[*key])]);
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        *rows.borrow_mut() = out.shown.iter().map(|row| row.key).collect();
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    assert_eq!(*shown.borrow(), [0], "the query keeps the first row alone");
    request_rename(fixture.ctx(), list_id(), &2_usize);
    fixture.settle();
    assert!(
        seen.borrow()
            .iter()
            .any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { before: Mixed::Same(rename), .. }) if rename.key == 2)),
        "the rename of the excluded row begins: {:?}",
        seen.borrow()
    );
    assert!(shown.borrow().contains(&2), "the row stays listed while its rename runs: {:?}", shown.borrow());
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*shown.borrow(), [0], "the row goes when its rename ends");
}

/// The rename field selects the whole name once when it opens, counted in characters, so typing replaces a multibyte
/// name; a later frame keeps the caret the user put; Escape ends the rename with no edit.
#[trial]
fn a_rename_editor_selects_the_name_once_keeps_the_caret_and_escape_cancels() {
    use craft_ui::testing::focus::egui_focused;
    use craft_ui::testing::text::caret;
    use egui::{Key, Modifiers};
    const SHEETS: [&str; 2] = ["Çalışma sayfası", "Größe"];
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(SHEETS[*key]));
        let out = List::new("Sheets").id(list_id()).rename(true).show_items(ui, &source, &mut |key, _| ListRow::new(SHEETS[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let name = SHEETS[0];
    assert!(name.len() > name.chars().count(), "the name is multibyte");
    let edits = |seen: &Events| -> Vec<(usize, String)> {
        seen.borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => Some((after.key, after.name.clone())),
                _ => None,
            })
            .collect()
    };

    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let field = egui_focused(fixture.ctx()).expect("the rename field takes the focus");
    assert_eq!(caret(fixture.ctx(), field), Some(name.chars().count()), "the field opens with the whole name selected");
    fixture.key(Key::Home, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(caret(fixture.ctx(), field), Some(0), "later frames keep the caret the user put");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(edits(&seen).is_empty(), "Escape ends the rename with no edit: {:?}", seen.borrow());
    assert_ne!(egui_focused(fixture.ctx()), Some(field), "the rename field is gone");

    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    fixture.type_text("Özet").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(edits(&seen), [(0, String::from("Özet"))], "typing replaces the whole multibyte name");
}

/// Escape in the rename field gives the list the focus back, with a name typed or not and also where Escape leaves a
/// field (`RootEnv::escape_leaves_fields`), so the next F2 opens the field again.
#[trial]
fn escape_in_the_rename_field_gives_the_list_the_focus_back() {
    use craft_behavior::CancelReason;
    use craft_ui::runtime::env::RootEnv;
    use craft_ui::testing::focus::egui_focused;
    use egui::{Key, Modifiers};
    for (leaves, typed) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("Escape leaves a field: {leaves}, a name typed: {typed}");
        let (mut fixture, seen) = rig(|_| None);
        let mut root = RootEnv::new();
        root.escape_leaves_fields = leaves;
        fixture.root(root).settle();
        let row = fixture.by_label(NAMES[1]).expect("the second row shows");
        fixture.click(&row).settle();
        let list = egui_focused(fixture.ctx()).expect("a click on a row focuses the list");

        fixture.key(Key::F2, Modifiers::NONE).settle();
        assert_ne!(egui_focused(fixture.ctx()), Some(list), "{case}: the rename field has the focus");
        if typed {
            fixture.type_text("Cover").settle();
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let renames = |seen: &Events| {
            let (mut begun, mut escaped, mut other) = (0, 0, 0);
            for event in seen.borrow().iter() {
                match event {
                    CollectionEvent::Rename(EditEvent::Begin { .. }) => begun += 1,
                    CollectionEvent::Rename(EditEvent::Cancel { reason: CancelReason::Escape, .. }) => escaped += 1,
                    CollectionEvent::Rename(EditEvent::Commit { .. } | EditEvent::Set { .. } | EditEvent::Cancel { .. }) => other += 1,
                    _ => {}
                }
            }
            (begun, escaped, other)
        };
        assert_eq!(renames(&seen), (1, 1, 0), "{case}: Escape cancels the rename");
        assert_eq!(egui_focused(fixture.ctx()), Some(list), "{case}: the list has the focus back");

        fixture.key(Key::F2, Modifiers::NONE).settle();
        assert_eq!(renames(&seen), (2, 1, 0), "{case}: F2 renames the row again");
        assert_ne!(egui_focused(fixture.ctx()), Some(list), "{case}: the field has the focus again");
    }
}

/// A right click in the open rename field opens the field's own edit menu and not the row's (photocraft#28447): the
/// field and what was typed stay under it, Escape closes only the menu, and the menu's rows edit the name.
#[trial]
fn a_right_click_in_the_rename_field_opens_its_edit_menu_and_keeps_the_rename() {
    use craft_ui::testing::focus::egui_focused;
    use craft_ui::testing::pointer;
    use egui::{Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    let row = fixture.by_label(NAMES[0]).expect("the first row shows").rect.center();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let field = egui_focused(fixture.ctx()).expect("the rename field takes the focus");
    fixture.type_text("Cover").settle();
    let right_click = |fixture: &mut Fixture| {
        fixture.advance(1.0);
        fixture.frame(vec![pointer::moved(row), pointer::secondary(row, true)]);
        fixture.frame(vec![pointer::secondary(row, false)]).settle();
    };
    let ended = |seen: &Events| {
        seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Commit { .. } | EditEvent::Cancel { .. })))
    };

    right_click(&mut fixture);
    assert!(fixture.by_label("Select All").is_some(), "the edit menu opens over the field: {:?}", seen.borrow());
    assert!(!seen.borrow().iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_))), "the row asks for no menu: {:?}", seen.borrow());
    assert_eq!(fixture.tree().value(field), Some("Cover"), "the typed name stays in the field under the menu");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Select All").is_none(), "Escape closes the menu");
    assert_eq!(egui_focused(fixture.ctx()), Some(field), "the field has the focus back");
    assert!(!ended(&seen), "the rename still runs: {:?}", seen.borrow());
    assert_eq!(fixture.tree().value(field), Some("Cover"), "the typed name stays in the field after the menu closes");

    right_click(&mut fixture);
    let all = fixture.by_label("Select All").expect("the edit menu opens again");
    fixture.click(&all).settle();
    fixture.type_text("Back").key(Key::Enter, Modifiers::NONE).settle();
    let committed: Vec<String> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(committed, ["Back"], "Select All selected the typed name, which the typing replaced");
}

/// The edit menu of a rename field closes (Escape) while the focus is elsewhere: the rename ends with a blur cancel
/// with no input after the close, in the pass that follows the menu's last one.
#[trial]
fn a_rename_ends_by_itself_when_its_edit_menu_closes_with_the_focus_elsewhere() {
    use craft_behavior::CancelReason;
    use craft_ui::testing::pointer;
    let (mut fixture, seen) = rig(|_| None);
    let row = fixture.by_label(NAMES[0]).expect("the first row shows").rect.center();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    fixture.type_text("Cover").settle();
    fixture.advance(1.0);
    fixture.frame(vec![pointer::moved(row), pointer::secondary(row, true)]);
    fixture.frame(vec![pointer::secondary(row, false)]).settle();
    assert!(fixture.by_label("Select All").is_some(), "the edit menu opens over the field");
    fixture.ctx().memory_mut(|memory| {
        if let Some(focused) = memory.focused() {
            memory.surrender_focus(focused);
        }
    });
    fixture.settle();
    assert!(fixture.by_label("Select All").is_some(), "the menu stays open while the focus is elsewhere");
    fixture.advance(1.0);
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    let mut passes = 0;
    while fixture.repaint_delay().is_some() && passes < 64 {
        fixture.advance(0.05);
        fixture.idle(1);
        passes += 1;
    }
    let blurred = |seen: &Events| {
        seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Cancel { reason: CancelReason::Blur, .. })))
    };
    assert!(fixture.by_label("Select All").is_none(), "the menu is gone after {passes} passes");
    assert!(blurred(&seen), "the rename ended without further input, after {passes} passes: {:?}", seen.borrow());
}

/// With `rename_selects_name`, the rename field selects a name without its extension, so typing keeps the extension; a
/// name with no dot, or with only a leading one, is selected whole. Without it, the whole name is selected.
#[trial]
fn a_rename_editor_can_select_the_name_without_its_extension() {
    use egui::{Key, Modifiers};
    const FILES: [&str; 3] = ["Area.js", "Notes", ".hidden"];
    let renamed = |selects_name: bool, at: usize| -> Option<String> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(FILES[*key]));
            let list = List::new("Files").id(list_id()).rename(true).rename_selects_name(selects_name);
            let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(FILES[*key]));
            held.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(300.0, 200.0));
        fixture.settle();
        request_rename(fixture.ctx(), list_id(), &at);
        fixture.settle();
        fixture.type_text("Region").key(Key::Enter, Modifiers::NONE).settle();
        let names: Vec<String> = seen
            .borrow()
            .iter()
            .filter_map(|event| match event {
                CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
                _ => None,
            })
            .collect();
        names.last().cloned()
    };
    assert_eq!(renamed(true, 0).as_deref(), Some("Region.js"), "the name is selected, its extension kept");
    assert_eq!(renamed(true, 1).as_deref(), Some("Region"), "a name with no dot is selected whole");
    assert_eq!(renamed(true, 2).as_deref(), Some("Region"), "a leading dot is part of the name");
    assert_eq!(renamed(false, 0).as_deref(), Some("Region"), "without the option, the whole name is selected");
}

/// The names a list rig's renames committed, in order.
fn renamed(seen: &Events) -> Vec<String> {
    seen.borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Rename(EditEvent::Commit { after, .. }) => Some(after.name.clone()),
            _ => None,
        })
        .collect()
}

/// The rows a list rig activated, in order.
fn activated(seen: &Events) -> Vec<usize> {
    seen.borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Activate(row) => Some(*row),
            _ => None,
        })
        .collect()
}

/// Shift+Enter in a rename field commits the name and selects it again in the field, which keeps the focus: what is
/// typed next, composed text included, replaces the name. The selection is made once, so a caret moved after it stays.
#[trial]
fn typing_after_shift_enter_in_a_rename_replaces_the_committed_name() {
    use craft_ui::testing::input::key_press;
    use egui::{Event, ImeEvent, Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().type_text("First");
    // The next text is in the frame right after the Enter's, the one that selects the name.
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT), key_press(Key::Enter, Modifiers::SHIFT)]);
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE), Event::Text("Second".to_owned())]);
    fixture.key(Key::Enter, Modifiers::SHIFT).settle();
    assert_eq!(renamed(&seen), ["First", "Second"], "the text typed after Shift+Enter replaces the name");

    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "Drei".to_owned(), active_range_chars: None })]);
    fixture.frame(vec![Event::Ime(ImeEvent::Commit("Drei".to_owned()))]).settle();
    fixture.key(Key::Enter, Modifiers::SHIFT).settle();
    assert_eq!(renamed(&seen).last().map(String::as_str), Some("Drei"), "composed text replaces the name");

    fixture.key(Key::Home, Modifiers::NONE).idle(3);
    fixture.type_text("Page ").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renamed(&seen), ["First", "Second", "Drei", "Page Drei"], "a caret moved in the selected name stays where it was put");
}

/// Shift+Enter on a name nobody typed in commits nothing and selects the name again; Enter then ends the rename.
#[trial]
fn shift_enter_on_an_untouched_name_selects_it_again() {
    use egui::{Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().key(Key::End, Modifiers::NONE).key(Key::Enter, Modifiers::SHIFT).settle();
    assert!(renamed(&seen).is_empty(), "the name is the item's own: {:?}", seen.borrow());
    fixture.type_text("Cover").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renamed(&seen), ["Cover"], "typing replaces the whole name");
}

/// Every Enter in a rename field is the rename's, also one that leaves the field open: on a refused name, or with Shift.
/// The default button of a dialog around the list takes none of them.
#[trial]
fn no_enter_in_a_rename_reaches_the_default_button() {
    use egui::{Key, Modifiers};
    use std::cell::Cell;
    let (seen, defaults) = (Events::default(), Rc::new(Cell::new(0_u32)));
    let (held, pressed) = (seen.clone(), defaults.clone());
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&[0_usize, 1, 2], |key: &usize| *key).with_text(|key| NAMES[*key].into());
        let list = List::new("Artboards").id(list_id()).rename(true).rename_check(|_, name| (name == "Taken").then(|| "This name is taken.".into()));
        held.borrow_mut().extend(list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key])).events);
        pressed.set(pressed.get() + u32::from(craft_ui::testing::focus::take_submit(ui.ctx())));
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let steps: [(&str, Modifiers, &[&str]); 3] =
        [("Taken", Modifiers::NONE, &[]), ("First", Modifiers::SHIFT, &["First"]), ("Second", Modifiers::NONE, &["First", "Second"])];
    for (name, modifiers, names) in steps {
        fixture.key(Key::A, Modifiers::COMMAND).type_text(name).key(Key::Enter, modifiers).settle();
        assert_eq!(renamed(&seen), names, "after Enter on {name}");
        assert_eq!(defaults.get(), 0, "the Enter on {name} presses no default button");
    }
}

/// The end of a name, Down and Enter do in one slow frame what they do in a frame each: the rename commits the whole name,
/// Down goes to the next row and Enter activates that row.
#[trial]
fn a_name_down_and_enter_in_one_frame_all_count() {
    use craft_ui::testing::focus::key_release;
    use craft_ui::testing::input::{key_press, text};
    use egui::{Key, Modifiers};
    let tap = |key| vec![key_press(key, Modifiers::NONE), key_release(key, Modifiers::NONE)];
    let steps = [vec![text("t")], tap(Key::ArrowDown), tap(Key::Enter)];
    for (what, frames) in [("a frame each", steps.to_vec()), ("one frame", vec![steps.concat()])] {
        let (mut fixture, seen) = rig(|_| None);
        request_rename(fixture.ctx(), list_id(), &0_usize);
        fixture.settle().type_text("Firs");
        for events in frames {
            fixture.frame(events);
        }
        fixture.settle();
        assert_eq!(renamed(&seen), ["First"], "{what}: the name that the rename commits");
        assert_eq!(activated(&seen), [1_usize], "{what}: the row that Enter activates");
    }
}

/// Text that an input method commits after Down in the same frame is not part of the name that Down commits, unless it ends
/// a composition that runs in the field at the Down. A repeat of the Down before the commit changes neither.
#[trial]
fn text_composed_after_down_stays_out_of_a_rename() {
    use craft_ui::testing::input::{key_press, key_repeat};
    use egui::{Event, ImeEvent, Key, Modifiers};
    for (composing, name) in [(false, "First"), (true, "Firsté")] {
        for repeat in [false, true] {
            let (mut fixture, seen) = rig(|_| None);
            request_rename(fixture.ctx(), list_id(), &0_usize);
            fixture.settle().type_text("First");
            if composing {
                fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "e".to_owned(), active_range_chars: None })]);
            }
            let mut events = vec![key_press(Key::ArrowDown, Modifiers::NONE)];
            if repeat {
                events.push(key_repeat(Key::ArrowDown, Modifiers::NONE));
            }
            events.push(Event::Ime(ImeEvent::Commit("é".to_owned())));
            fixture.frame(events).settle();
            assert_eq!(renamed(&seen), [name], "composing {composing}, repeat {repeat}: the name that Down commits");
        }
    }
}

/// When Down leaves the field during a composition, the name has what ends that composition, and only that. The input behind
/// that end in the same frame, keys or a new composition, waits for the next frame: one frame does what two do.
#[trial]
fn only_the_end_of_a_composition_that_down_leaves_is_in_the_name() {
    use craft_ui::testing::input::{key_press, text};
    use craft_ui::testing::text::ime_preedit as marked;
    use egui::{Event, ImeEvent, Key, Modifiers};
    let commit = |text: &str| Event::Ime(ImeEvent::Commit(text.to_owned()));
    let delete = |before_bytes| Event::Ime(ImeEvent::DeleteSurroundingBytes { before_bytes, after_bytes: 0 });
    let (down, end) = (key_press(Key::ArrowDown, Modifiers::NONE), key_press(Key::End, Modifiers::NONE));
    let next = vec![marked("z"), commit("字"), end.clone()];
    // The input method takes the last letters of the name back into marked text.
    let back = vec![delete(3), commit(""), marked("rst"), end.clone()];
    let cases = [
        (vec![down.clone(), commit("é")], next.clone(), "Firsté"),
        (vec![down.clone(), marked(""), delete(1), commit("é")], next.clone(), "Firsé"),
        (vec![down.clone(), marked("")], next.clone(), "First"),
        (vec![down.clone(), marked("")], back, "First"),
        (vec![down.clone(), marked("")], vec![text("x"), end.clone()], "First"),
        (vec![marked(""), down.clone()], next, "First"),
        // The composition goes on.
        (vec![down, delete(3), marked("rst")], vec![end], "First"),
    ];
    for (ending, rest, name) in cases {
        let case = format!("{ending:?}, then {rest:?}");
        let together = [ending.clone(), rest.clone()].concat();
        for (what, frames) in [("one frame", vec![together]), ("two frames", vec![ending, rest])] {
            let (mut fixture, seen) = rig(|_| None);
            request_rename(fixture.ctx(), list_id(), &0_usize);
            fixture.settle().type_text("First").frame(vec![marked("e")]);
            for events in frames {
                fixture.frame(events);
            }
            fixture.settle().key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(renamed(&seen), [name], "{what} with {case}: the name that Down commits");
            assert_eq!(activated(&seen), [2_usize], "{what} with {case}: the row that End leads to and Enter activates");
        }
    }
}

/// What an input method still sends for a composition that a paste ended is no composition that Down leaves: a new one
/// behind the Down in the same frame stays out of the name.
#[trial]
fn a_composition_that_a_paste_ended_does_not_run_at_down() {
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::text::ime_preedit as marked;
    use egui::{Event, ImeEvent, Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().type_text("First").frame(vec![marked("e")]);
    let reset = fixture.frame(vec![Event::Paste("x".to_owned())]).ime().and_then(|ime| ime.reset);
    let completed = Event::ImeResetCompleted { request_id: reset.expect("the paste interrupts the composition") };
    let late = [marked("ee"), key_press(Key::ArrowDown, Modifiers::NONE), completed];
    let new = [marked("z"), Event::Ime(ImeEvent::Commit("字".to_owned()))];
    fixture.frame(late.into_iter().chain(new).collect()).settle();
    assert_eq!(renamed(&seen), ["Firstex"], "the name that Down commits");
}

/// A host can end a composition with an empty update and send its text as typed text. When Down follows in the same frame,
/// the name that Down commits has that text.
#[trial]
fn a_composition_that_ends_as_typed_text_before_down_is_in_the_name() {
    use craft_ui::testing::input::{key_press, text};
    use egui::{Event, ImeEvent, Key, Modifiers};
    let composing = |marked: &str| Event::Ime(ImeEvent::Preedit { text: marked.to_owned(), active_range_chars: None });
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().type_text("First").frame(vec![composing("e")]);
    fixture.frame(vec![composing(""), text("é"), key_press(Key::ArrowDown, Modifiers::NONE)]).settle();
    assert_eq!(renamed(&seen), ["Firsté"], "the name that Down commits");
}

/// With `rename_selects_name`, Shift+Enter selects the committed name without its extension, as the opening field does.
#[trial]
fn shift_enter_in_a_file_rename_keeps_the_extension() {
    use egui::{Key, Modifiers};
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let source = keyed(&[0_usize], |key: &usize| *key).with_text(|_| "Area.js".into());
        let list = List::new("Files").id(list_id()).rename(true).rename_selects_name(true);
        held.borrow_mut().extend(list.show_items(ui, &source, &mut |_, _| ListRow::new("Area.js")).events);
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    fixture.type_text("Region").key(Key::Enter, Modifiers::SHIFT).settle();
    fixture.type_text("Zone").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renamed(&seen), ["Region.js", "Zone.js"], "typing replaces the name and keeps its extension");
}

/// A selection a screen reader makes in the frame after Shift+Enter stands: it is newer than the name's.
#[trial]
fn a_screen_readers_selection_right_after_shift_enter_stands() {
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::text::{run_node, text_selection_request};
    use egui::{Event, Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().type_text("First").settle();
    let editor = fixture.focused_stop().map(|(owner, _)| owner).expect("the rename field has the focus");
    let start = (run_node(editor, 0, 0), 0);
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT), key_press(Key::Enter, Modifiers::SHIFT)]);
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE), text_selection_request(editor, start, start)]).settle();
    fixture.type_text("The ").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renamed(&seen), ["First", "The First"], "the text goes in at the screen reader's caret");
}

/// A composition that begins in the frame of the Shift+Enter goes on at the end of the committed name, which is not
/// selected under it, and what is typed next goes after the composed text.
#[trial]
fn a_composition_begun_with_shift_enter_goes_on_in_the_name() {
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::text::ime_preedit;
    use egui::{Event, ImeEvent, Key, Modifiers};
    let (mut fixture, seen) = rig(|_| None);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle().type_text("First").settle();
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT), key_press(Key::Enter, Modifiers::SHIFT), ime_preedit("X")]);
    fixture.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]).settle();
    fixture.frame(vec![Event::Ime(ImeEvent::Commit("X".to_owned()))]).settle();
    fixture.type_text("Y").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(renamed(&seen), ["First", "FirstXY"], "the composed and the typed text follow the name");
}

/// A part revealed on a hovered or selected row is exposed only while it shows: a screen reader finds the part of
/// the hovered row, and no part of the rows that hide theirs.
#[trial]
fn a_revealed_part_keeps_its_node_and_key_while_its_row_hides_it() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::primitives::IconSpec;
    use craft_ui::testing::focus::AccessActionKind;
    const MOVES: [&str; 3] = ["Move 1", "Move 2", "Move 3"];
    let row = |key: usize| {
        ListRow::new(NAMES[key])
            .trailing_part_revealed(TrailingPart::new(0), TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("settings"))), MOVES[key])
            .trailing_key(format!("move.{key}"))
    };
    let (mut fixture, events) = rows_rig(Vec2::new(320.0, 200.0), row);
    let shapes = fixture.frame_shapes();
    let node = fixture.by_label(MOVES[1]).expect("a row no pointer is over keeps its part's node");
    assert_eq!(drawn_at(&shapes, node.center()), 0, "the part is hidden while its node stays");
    let keyed = fixture.tree().find_key("move.1");
    let [key] = keyed.as_slice() else { panic!("the part's key names one node, not {}", keyed.len()) };
    let target = fixture.target(*key).expect("the hidden part has a place");
    fixture.access(AccessActionKind::Click, &target).settle();
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| matches!(event, CollectionEvent::Item(1, RowEvent::Trailing { part, .. }) if *part == TrailingPart::new(0))),
        "an access click on the hidden part acts on it"
    );
}

/// Auto rows place by their measure in the first frame. In a column sized from its content along the height, where
/// each pass runs the list's measuring run and its real run, the first frame runs once, measures each row once, builds each row at most
/// twice, and places the rows and the list where the settled list has them. A click that selects a row and a rename
/// request change a state the row's size reads after the pass measured it: the frame shows the row, and the list
/// around it, at the new size.
#[trial]
fn auto_rows_are_measured_once_per_pass_and_a_restated_row_takes_its_new_size_in_the_same_frame() {
    use craft_ui::contract::{ShowContainer as _, Sizing};
    use craft_ui::layout_components::Stack;
    use craft_ui::list::ThumbSize;
    use craft_ui::testing::pointer::{moved, press, release};
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
            List::new("Artboards").id(list_id()).rename(true).show_items(ui, &source, &mut |key, icx| {
                let size = if icx.row.selected || icx.row.renaming { ThumbSize::Large } else { ThumbSize::Medium };
                ListRow::new(NAMES[*key]).thumb(size, |_, _| {})
            });
        });
    });
    fixture.room(Vec2::new(300.0, 400.0));
    let list = |fixture: &Fixture| fixture.by_label("Artboards").expect("the list's node").rect;
    let row = |fixture: &Fixture, at: usize| fixture.by_label(NAMES[at]).expect("the row's node").rect;
    fixture.idle(1);
    assert_eq!(fixture.passes(), 1, "the first frame runs once");
    let runs = craft_ui::testing::last_pass_runs(fixture.ctx());
    assert!(runs.iter().any(|(name, count)| name.contains("::List<") && *count >= 2), "the list has a measuring run and a real run: {runs:?}");
    let measures = craft_ui::testing::row_measures(fixture.ctx());
    assert!(measures.len() == NAMES.len() && measures.iter().all(|(_, count)| *count == 1), "each row is measured once: {measures:?}");
    let builds = craft_ui::testing::row_builds(fixture.ctx());
    assert!(builds.len() == NAMES.len() && builds.iter().all(|(_, count)| *count <= 2), "each row is built at most twice: {builds:?}");
    let first = (list(&fixture), [row(&fixture, 0), row(&fixture, 1), row(&fixture, 2)]);
    fixture.idle(3);
    let settled = (list(&fixture), [row(&fixture, 0), row(&fixture, 1), row(&fixture, 2)]);
    assert_eq!(first, settled, "the first frame places the rows and the list as the settled list does");

    let at = settled.1[1].center();
    fixture.frame(vec![moved(at)]);
    fixture.frame(vec![press(at)]);
    fixture.frame(vec![release(at)]);
    let clicked = (list(&fixture), row(&fixture, 1));
    assert!(clicked.1.height() > settled.1[1].height(), "the selected row takes its taller size in the frame of the click's release");
    fixture.idle(2);
    assert_eq!(clicked, (list(&fixture), row(&fixture, 1)), "the frame of the click shows the list and the row at their settled sizes");

    let below = row(&fixture, 1).top();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.idle(1);
    let renamed = (list(&fixture), row(&fixture, 1).top());
    assert!(renamed.1 > below, "the renaming row takes its taller size in the frame the rename starts");
    fixture.idle(2);
    assert_eq!(renamed, (list(&fixture), row(&fixture, 1).top()), "the frame the rename starts shows the list and the rows settled");
}

/// PageDown on a segmented control in a row of a capped list, whose own roving group leaves the key untaken, pages the
/// list's rows: the list is the scroll owner of its rows, and the move comes to it.
#[trial]
fn page_down_on_a_control_in_a_row_pages_the_capped_list() {
    use craft_ui::choice::Segmented;
    use craft_ui::contract::{Bind, Entry, Sizing};
    use craft_ui::testing::focus::AccessActionKind;
    use egui::{Key, Modifiers};
    const ROWS: usize = 40;
    let list_id = Id::NULL.with("paged-rows");
    let mut fixture = Fixture::new(move |ui| {
        let keys: Vec<usize> = (0..ROWS).collect();
        let source = keyed(&keys, |key: &usize| *key);
        let sizes: Vec<Vec<Entry<u8>>> =
            keys.iter().map(|key| vec![Entry::new(1, format!("Small {key}")), Entry::new(2, format!("Large {key}"))]).collect();
        let list = List::new("Layers").id(list_id).sizing(Sizing::Content).max_rows(6);
        list.show_items(ui, &source, &mut |key, _| {
            let size = Segmented::new(format!("Size {key}"), Bind::given(1_u8), &sizes[*key]);
            ListRow::new(format!("Layer {key}")).trailing_field(size, |_| {})
        });
    });
    fixture.room(Vec2::new(400.0, 400.0)).settle();
    let in_view = |fixture: &Fixture, name: &str| {
        let list = fixture.node_of(list_id).expect("the list's node").rect;
        fixture.by_label(name).is_some_and(|row| list.expand(0.5).contains_rect(row.rect))
    };
    assert!(in_view(&fixture, "Layer 0") && !in_view(&fixture, "Layer 8"), "the list starts at its first rows");
    let segment = fixture.by_label("Small 0").expect("the first row's segment");
    fixture.access(AccessActionKind::Focus, &segment).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), segment.node, "the first row's segment took the focus");
    fixture.key(Key::PageDown, Modifiers::NONE).settle();
    assert!(!in_view(&fixture, "Layer 0") && in_view(&fixture, "Layer 8"), "PageDown on the row's control paged the rows");
}

/// The height of a thumbnail row and how far a nested row's label starts after a top-level one's, under `rows`.
fn thumb_row_geometry(rows: craft_ui::list::ThumbRows) -> (f32, f32) {
    use craft_ui::list::ThumbSize;
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).depth(*key).thumb(ThumbSize::Medium, |_, _| {}));
    });
    fixture.root_value(rows).room(Vec2::new(300.0, 200.0)).settle();
    let label_x = |name: &str| fixture.texts().iter().find(|text| text.text == name).expect("the row paints its label").rect.left();
    let height = fixture.by_label(NAMES[0]).expect("the top-level row").rect.height();
    (height, label_x(NAMES[1]) - label_x(NAMES[0]))
}

/// A list under `ThumbRows::Tight` (VectorCraft's Layers panel) stands its thumbnail rows lower, the thumbnail with a
/// tight gap and no control-and-padding floor, and indents a level by less than an icon slot.
#[trial]
fn tight_thumbnail_rows_stand_lower_and_indent_less() {
    use craft_ui::list::ThumbRows;
    let ((roomy_height, roomy_indent), (tight_height, tight_indent)) = (thumb_row_geometry(ThumbRows::Roomy), thumb_row_geometry(ThumbRows::Tight));
    assert!(tight_height < roomy_height, "the tight row ({tight_height}) is lower than the roomy one ({roomy_height})");
    assert!(0.0 < tight_indent && tight_indent < roomy_indent, "a level indents less ({tight_indent}) than an icon slot ({roomy_indent})");
}

/// storytold/photocraft#16788: an unlinked chain between a row's thumbnails shows only while its slot is hovered; at
/// rest the slot is empty, and a click on it still asks to link. A linked chain shows at rest.
#[trial]
fn an_unlinked_chain_shows_only_on_hover_and_its_empty_slot_still_links() {
    use craft_ui::list::ThumbSize;
    let linked = Rc::new(std::cell::Cell::new(false));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let (held, state) = (seen.clone(), linked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed("Layer 1"));
        let link = state.get();
        let out = List::new("Layers").show_items(ui, &source, &mut |_, _| {
            ListRow::new("Layer 1")
                .thumbnails_only()
                .thumb(ThumbSize::Medium, |_, _| {})
                .extra_thumb(|_, _| {})
                .thumb_link(link, "Link the mask to {row}")
        });
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let slot = fixture.by_label("Link the mask to Layer 1").expect("the chain slot is a named part").center();
    let away = fixture.by_label("Layer 1").expect("the row").rect.left_top() + Vec2::new(2.0, 2.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(away)]).settle();
    assert_eq!(drawn_at(&fixture.frame_shapes(), slot), 0, "an unlinked chain's slot is empty at rest");
    fixture.frame(vec![craft_ui::testing::pointer::moved(slot)]).settle();
    assert!(drawn_at(&fixture.frame_shapes(), slot) > 0, "the hovered slot shows the unlinked chain");
    fixture.frame(vec![craft_ui::testing::pointer::moved(away)]).settle();
    assert_eq!(drawn_at(&fixture.frame_shapes(), slot), 0, "and leaves it again");

    fixture.click_at(slot).settle();
    let asked = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Item(0, RowEvent::LinkToggled { thumb: 0, linked: true, .. })));
    assert!(asked, "a click on the empty slot asks to link: {:?}", seen.borrow());

    linked.set(true);
    fixture.frame(vec![craft_ui::testing::pointer::moved(away)]).settle();
    assert!(drawn_at(&fixture.frame_shapes(), slot) > 0, "a linked chain shows at rest");
}

/// A toggle cell its host keys carries that whole key in the collection's toggle column, in place of the
/// `<row key>.<part>` its row derives, and an access click on the keyed node flips the cell.
#[trial]
fn a_keyed_toggle_cell_is_the_collections_node_for_the_cell() {
    use craft_behavior::ColumnKey;
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use craft_ui::testing::focus::AccessActionKind;
    const SHOW: ColumnKey = ColumnKey::new("show");
    let toggled: Rc<RefCell<Vec<usize>>> = Rc::default();
    let seen = Rc::clone(&toggled);
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let columns = vec![ColumnSpec::toggle(SHOW, "Show", ToggleColumn::default())];
        let out = List::new("Columns").columns(columns).show_items(ui, &source, &mut |key, icx| {
            let cell = ToggleCell::check(SHOW, ToggleState::Off, "{row}").key(format!("columns.{}", NAMES[*key]));
            ListRow::new(NAMES[*key]).automation_key(format!("row.{key}")).cells(icx.cells()).toggle(cell)
        });
        for event in &out.events {
            if let CollectionEvent::Toggle(edit) = event
                && let Some(toggle) = edit.value()
            {
                seen.borrow_mut().push(toggle.key);
            }
        }
    });
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    let keyed = fixture.tree().find_key(&format!("columns.{}", NAMES[1]));
    let [node] = keyed.as_slice() else { panic!("the cell's key names one node, not {}", keyed.len()) };
    assert!(fixture.tree().find_key("row.1.show").is_empty(), "the host's key replaces the one the row derives");
    let cell = fixture.target(*node).expect("the cell is on screen");
    fixture.access(AccessActionKind::Click, &cell).settle();
    assert!(toggled.borrow().contains(&1), "an access click on the keyed cell flips that row's cell: {:?}", toggled.borrow());
}

#[trial]
fn a_row_keys_the_thumbnail_and_trailing_item_each_key_follows() {
    use craft_ui::contract::Show as _;
    use craft_ui::list::{ThumbSize, TrailingFace, TrailingPart};
    let mut fixture = Fixture::new(|ui| {
        ListRow::new("Swatch")
            .automation_key("palette.row")
            .thumb(ThumbSize::Small, |_, _| {})
            .thumb_key("palette.swatch.ff0000")
            .extra_thumb(|_, _| {})
            .thumb_key("palette.mask.ff0000")
            .trailing_part(TrailingPart::new(1), TrailingFace::disclosure(false), "Edit")
            .trailing_key("palette.edit.ff0000")
            .trailing_part(TrailingPart::new(2), TrailingFace::disclosure(false), "Remove")
            .trailing_key("palette.remove.ff0000")
            .show(ui);
        // A thumbnail takes the leading slot, so the lead column is on a row of its own.
        ListRow::new("Video 1").automation_key("track.row").lead_text("V1", "V10").lead_key("track.lead.v1").show(ui);
    });
    fixture.settle();
    let keys = ["palette.swatch.ff0000", "palette.mask.ff0000", "palette.edit.ff0000", "palette.remove.ff0000", "track.lead.v1"];
    let nodes: Vec<_> = keys.iter().map(|key| fixture.tree().find_key(key)).collect();
    for (key, found) in keys.iter().zip(&nodes) {
        assert_eq!(found.len(), 1, "{key} names one node, the host's whole key");
    }
    for (i, a) in nodes.iter().enumerate() {
        assert!(nodes[i + 1..].iter().all(|b| a != b), "each key names its own part");
    }
}

/// How far a row two levels down starts after the one a level down, under `indent` (a leaf inside a group steps one
/// level past its parent's disclosure column, so two leaves one level apart differ by exactly one indent step).
fn tree_indent_step(indent: Option<craft_ui::list::TreeIndent>) -> f32 {
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Folders").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).depth(*key));
    });
    if let Some(indent) = indent {
        fixture.root_value(indent);
    }
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    let label_x = |name: &str| fixture.texts().iter().find(|text| text.text == name).expect("the row paints its label").rect.left();
    label_x(NAMES[2]) - label_x(NAMES[1])
}

/// What a nesting trial adds to its row.
type Dress = fn(ListRow<'static>) -> ListRow<'static>;

/// A list `width` wide of one row named [`NAMES`]`[0]` with what `dress` adds to it, nested `depth` levels, whose rows
/// have no disclosures.
fn nested_without_disclosure(width: f32, depth: usize, dress: Dress) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Folders").id(list_id()).rename(true).tree_leaves(craft_ui::list::TreeLeaves::NoDisclosure);
        let _ = list.show_items(ui, &source, &mut |key, _| dress(ListRow::new(NAMES[*key]).depth(depth)));
    });
    fixture.room(Vec2::new(width, 200.0)).settle();
    fixture
}

/// Where the name of the row of [`nested_without_disclosure`] is painted.
fn nested_name(fixture: &Fixture) -> egui::Rect {
    fixture.texts().iter().find(|text| text.text == NAMES[0]).expect("the row paints its name").rect
}

/// Under `TreeLeaves::NoDisclosure` a nested name is cut before its indent narrows, and in a row narrower than a
/// label's standard least width it still ends inside the row.
#[trial]
fn a_nested_name_without_disclosures_ends_inside_a_very_narrow_row() {
    let width = 70.0;
    let name = nested_name(&nested_without_disclosure(width, 4, |row| row));
    assert!(name.width() > 0.0 && name.right() <= width, "the name {name:?} ends inside a row {width} wide");
}

/// Under `TreeLeaves::NoDisclosure` a trailing field gives up its spare width before the indent narrows, so the levels
/// keep their step beside it.
#[trial]
fn a_trailing_field_narrows_before_the_indent_without_disclosures() {
    let field: Dress = |row| row.trailing_field(Narrows { common: craft_ui::contract::Common::new() }.label("Narrows"), |_| {});
    let at = |width: f32, depth: usize| {
        let fixture = nested_without_disclosure(width, depth, field);
        (nested_name(&fixture).left(), fixture.by_label("Narrows").expect("the field shows").rect.width())
    };
    let step = at(800.0, 4).0 - at(800.0, 3).0;
    let ((third, _), (fourth, narrowed)) = (at(180.0, 3), at(180.0, 4));
    assert!(narrowed < at(800.0, 4).1, "the field narrows: {narrowed}");
    assert!((fourth - third - step).abs() < 0.5, "the fourth level stands {} past the third, not {step}", fourth - third);
}

/// The editor that renames a deeply nested row takes room from the indent, so the name can be read while it is typed.
#[trial]
fn renaming_a_deep_row_without_disclosures_takes_room_from_the_indent() {
    let mut fixture = nested_without_disclosure(160.0, 12, |row| row);
    let shown = nested_name(&fixture);
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let editor = fixture.by_role(craft_ui::contract::Role::TEXT_INPUT).first().expect("the rename editor").rect;
    assert!(editor.left() < shown.left(), "the editor {editor:?} starts before the cut name {shown:?}");
    assert!(editor.width() > 2.0 * shown.width(), "the editor {editor:?} is far wider than the cut name {shown:?}");
}

/// Wrapped lines, a progress bar and components with or in place of the name need the label's least width, so a deeply
/// nested row that has one takes the room from its indent.
#[trial]
fn a_deep_row_with_more_than_a_name_takes_room_from_the_indent() {
    use craft_behavior::ColumnKey;
    use craft_ui::buttons::Button;
    use craft_ui::display::Text;
    const NAME: ColumnKey = ColumnKey::new("name");
    const CELL: egui::Rect = egui::Rect { min: egui::Pos2::ZERO, max: egui::Pos2::new(160.0, 24.0) };
    let plain = nested_name(&nested_without_disclosure(160.0, 12, |row| row)).left();
    let with_name: [(&str, Dress); 3] = [
        ("lines", |row| row.lines("Shared with everyone")),
        ("progress", |row| row.progress(0.5)),
        ("below", |row| row.below(Button::new("Open"), |_| {})),
    ];
    for (what, dress) in with_name {
        let name = nested_name(&nested_without_disclosure(160.0, 12, dress)).left();
        assert!(name < plain, "a name with {what} starts at {name}, before a name alone at {plain}");
    }
    let in_its_place: [(&str, Dress); 2] = [
        ("label field", |row| row.label_field(Text::new("Caption"), |_| {})),
        ("cell field", |row| row.cells(&[(NAME, CELL)]).cell_field(NAME, Text::new("Caption"), |_| {})),
    ];
    for (what, dress) in in_its_place {
        let fixture = nested_without_disclosure(160.0, 12, dress);
        let caption = fixture.texts().iter().find(|text| text.text == "Caption").expect("the component in the name's place").rect.left();
        assert!(caption < plain, "the {what} starts at {caption}, before a name alone at {plain}");
    }
}

/// A list whose scope sets `TreeIndent` indents a level by that many points, whatever the size set's own step; with no
/// value (or `TreeIndent::new(0.0)`) a level keeps the size set's step, so no other list changes.
#[trial]
fn a_scope_tree_indent_sets_how_far_a_level_steps_in() {
    use craft_ui::list::TreeIndent;
    let own = tree_indent_step(None);
    let unset = tree_indent_step(Some(TreeIndent::new(0.0)));
    let set = tree_indent_step(Some(TreeIndent::new(10.0)));
    assert!((unset - own).abs() < 0.01, "a zero value keeps the size set's step ({} with none, {} with zero)", own, unset);
    assert!((set - 10.0).abs() < 0.01, "a level steps in by the value the scope sets: {set}");
    assert!(own > set, "the size set's own step ({own}) is wider than the 10 pt the scope sets");
}

/// A host's step must be a real length: `+inf` (or NaN) is no step, so a level keeps the size set's, and a depth-0 row's
/// `0 * step` never turns into a NaN that fails the row's own fit.
#[trial]
fn a_tree_indent_that_is_not_a_finite_length_keeps_the_size_sets_step() {
    use craft_ui::list::TreeIndent;
    let own = tree_indent_step(None);
    for bad in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -4.0] {
        let step = tree_indent_step(Some(TreeIndent::new(bad)));
        assert_eq!(step, own, "TreeIndent({bad}) is no step, so a level keeps the size set's {own}");
    }
}

/// Invalid indentation must not make a roomy depth-zero row lose an optional control: `0 * +inf` would be NaN.
#[trial]
fn a_roomy_root_row_keeps_its_optional_control_with_infinite_tree_indent() {
    use craft_ui::buttons::Button;
    use craft_ui::list::TreeIndent;

    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Folders")
            .show_items(ui, &source, &mut |_, _| ListRow::new("Root folder").depth(0).optional_field(Button::new("Folder options"), |_| {}));
    });
    fixture.room(Vec2::new(600.0, 120.0)).root_value(TreeIndent::new(f32::INFINITY)).settle();
    assert!(fixture.by_label("Root folder").is_some(), "the depth-zero row is present");
    assert!(fixture.by_label("Folder options").is_some(), "the optional control fits on the roomy root row");
}

/// A section heading with children offers Expand while closed and Collapse while open, and neither while its list or
/// its own row is disabled.
#[trial]
fn a_disabled_section_heading_offers_no_expand_or_collapse() {
    use craft_behavior::{DisplayOrder, ItemSource};
    use craft_ui::testing::access::Declared;
    use std::borrow::Cow;
    use std::cell::Cell;

    const ROWS: [&str; 2] = ["Inks", "Cyan"];
    struct Source {
        heading_enabled: bool,
        open: bool,
    }
    impl DisplayOrder<usize> for Source {
        fn len(&self) -> usize {
            if self.open { ROWS.len() } else { 1 }
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn has_children(&self, at: usize) -> bool {
            at == 0
        }
        fn open(&self, at: usize) -> bool {
            at == 0 && self.open
        }
        fn is_section(&self, at: usize) -> bool {
            at == 0
        }
        fn section_stop(&self, at: usize) -> bool {
            at == 0
        }
        fn section_stops_before(&self, at: usize) -> usize {
            usize::from(at > 0)
        }
        fn enabled(&self, at: usize) -> bool {
            at != 0 || self.heading_enabled
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(ROWS[at]))
        }
    }
    impl ItemSource<usize> for Source {}

    let state = Rc::new(Cell::new((true, true, false)));
    let shown = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (list_enabled, heading_enabled, open) = shown.get();
        let source = Source { heading_enabled, open };
        let _ = List::new("Plates").enabled(list_enabled).show_items(ui, &source, &mut |key, _| ListRow::new(ROWS[*key]));
    });
    for (open, offered, other) in [(false, Declared::Expand, Declared::Collapse), (true, Declared::Collapse, Declared::Expand)] {
        state.set((true, true, open));
        fixture.settle();
        let heading = fixture.by_label("Inks").expect("the heading");
        assert_eq!(fixture.tree().expanded_of(heading.node), Some(open), "the heading reports its open state");
        assert!(fixture.tree().declares_key(heading.node, offered), "an enabled heading offers {offered:?} (open: {open})");
        assert!(!fixture.tree().declares_key(heading.node, other), "an enabled heading offers no {other:?} (open: {open})");
        for (list_enabled, heading_enabled, denied) in [(false, true, "disabled list"), (true, false, "disabled section")] {
            state.set((list_enabled, heading_enabled, open));
            fixture.settle();
            let heading = fixture.by_label("Inks").expect("a disabled heading stays in the accessibility tree");
            assert_eq!(fixture.tree().expanded_of(heading.node), Some(open), "the heading of a {denied} still reports its open state");
            for action in [Declared::Expand, Declared::Collapse] {
                assert!(!fixture.tree().declares_key(heading.node, action), "the heading of a {denied} still offers {action:?} (open: {open})");
            }
        }
    }
}

/// The read-only group row of a read-only list still offers Expand, and the list opens it: only edits are refused there.
#[trial]
fn a_read_only_lists_group_row_still_opens_from_accessibility() {
    use craft_behavior::DisplayOrder;
    use craft_ui::testing::access::Declared;
    use craft_ui::testing::focus::AccessActionKind;
    use std::cell::Cell;

    struct Closed;
    impl DisplayOrder<usize> for Closed {
        fn len(&self) -> usize {
            1
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn has_children(&self, _: usize) -> bool {
            true
        }
        fn open(&self, _: usize) -> bool {
            false
        }
    }
    impl craft_behavior::ItemSource<usize> for Closed {}

    let read_only = Rc::new(Cell::new(false));
    let seen: Events = Rc::default();
    let (gate, held) = (read_only.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let list = List::new("Plates").tree(true).read_only(gate.get());
        let out = list.show_items(ui, &Closed, &mut |_, _| ListRow::new("Inks").depth(0).group(false).read_only(gate.get()));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    for on in [false, true] {
        read_only.set(on);
        fixture.settle();
        let row = fixture.by_label("Inks").expect("the group row");
        assert_eq!(fixture.tree().expanded_of(row.node), Some(false), "the row reports it is closed (read-only: {on})");
        assert!(fixture.tree().declares_key(row.node, Declared::Expand), "the row offers Expand (read-only: {on})");
        seen.borrow_mut().clear();
        fixture.access(AccessActionKind::Expand, &row).settle();
        assert!(seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Open(_))), "Expand opens the row (read-only: {on})");
    }
}

/// A job card stands its bar between its name and its status, where a plain progress row keeps the status right under
/// the name and the bar under both.
#[trial]
fn a_job_card_stands_its_bar_between_the_name_and_the_status() {
    use craft_ui::contract::Show as _;
    use craft_ui::list::ProgressLayout;
    let gap = |layout: ProgressLayout| {
        let mut fixture = Fixture::new(move |ui| {
            ListRow::new("Export").detail("40 %").progress(0.4).progress_layout(layout).show(ui);
        });
        fixture.settle();
        let text = |wanted: &str| fixture.texts().iter().find(|run| run.text == wanted).map(|run| run.rect).expect("the run is painted");
        let (name, status) = (text("Export"), text("40 %"));
        assert!(status.min.y >= name.max.y - 0.5, "the status lies under the name");
        status.min.y - name.max.y
    };
    let (line, card) = (gap(ProgressLayout::Line), gap(ProgressLayout::Card));
    assert!(card > line + 2.0, "the card's bar parts its name from its status: {card} against {line}");
}

/// A row's growing label field (one line, up to eight) whose text wraps at the row's width measures its wrapped lines:
/// text that wraps onto two lines makes the row about a line taller than a short text does.
#[trial]
fn a_wrapping_label_field_measures_its_wrapped_lines() {
    use craft_ui::contract::Show as _;
    use craft_ui::text::TextField;
    let height = |text: &'static str| {
        let mut fixture = Fixture::new(move |ui| {
            let field = TextField::new("Caption text", craft_ui::contract::Bind::given(text.to_owned())).lines(1).max_lines(8);
            ListRow::new(text).label_field(field, |_| {}).show(ui);
        });
        fixture.room(Vec2::new(220.0, 400.0)).settle();
        let row = fixture.by_role(craft_ui::contract::Role::LIST_ITEM).first().map(|node| node.rect).expect("the row");
        let line = fixture.texts().iter().map(|run| run.rect.height()).fold(0.0_f32, f32::max);
        (row.height(), line)
    };
    let (short, line) = height("Hello");
    let (two, _) = height("The quick brown fox jumps over the lazy dog");
    assert!(two > short + 0.75 * line, "the wrapped field is a line taller: {two} against {short}, a line {line}");
}

/// A wrapped field fits its row when the label column drops the optional item.
#[trial]
fn a_wrapping_label_field_fits_when_its_optional_item_drops() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{Bind, ColumnSpec};
    use craft_ui::text::TextField;
    const NAME: ColumnKey = ColumnKey::new("name");
    const KIND: ColumnKey = ColumnKey::new("kind");
    const CAPTION: &str = "The quick brown fox jumps over the lazy dog";
    const OPTIONAL: &str = "An optional count of filtered items";
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(NAME, "", ColumnWidth::Fixed(120.0)), ColumnSpec::new(KIND, "", ColumnWidth::fill(1.0))];
        let source = keyed(&[0_usize], |key: &usize| *key);
        List::new("Files").columns(columns).natural_height(true).show_items(ui, &source, &mut |_, icx| {
            let field = TextField::new("Caption text", Bind::given(CAPTION.to_owned())).lines(1).max_lines(8);
            ListRow::new("File").cells(icx.cells()).cell(KIND, "Text").label_field(field, |_| {}).optional(OPTIONAL)
        });
    });
    fixture.room(Vec2::new(320.0, 400.0)).settle();
    let row = fixture.by_label("File").expect("the row shows").rect.expand(0.5);
    let field = fixture.by_label("Caption text").expect("the field shows").rect;
    let text = fixture.texts().iter().find(|run| run.text == CAPTION).expect("the caption is painted");
    assert!(!fixture.texts().iter().any(|run| run.text == OPTIONAL), "the optional item drops");
    assert!(text.rect.height() > 2.0 * (text.baseline - text.rect.top()), "the caption wraps");
    assert!(row.contains_rect(field) && row.contains_rect(text.rect), "the field {field:?} and its text {:?} fit in {row:?}", text.rect);
}

/// Two job cards one under the other stand apart: each card's painted fill ends above the next card's, with the
/// panel showing between them.
#[trial]
fn job_cards_stand_apart() {
    use craft_ui::contract::Show as _;
    use craft_ui::list::ProgressLayout;
    let mut fixture = Fixture::new(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ListRow::new("Render").detail("Done").progress(1.0).progress_layout(ProgressLayout::Card).show(ui);
        ListRow::new("Export").detail("40 %").progress(0.4).progress_layout(ProgressLayout::Card).show(ui);
    });
    fixture.settle();
    let text = |wanted: &str| fixture.texts().iter().find(|run| run.text == wanted).map(|run| run.rect).expect("the run is painted");
    let (first, second) = (text("Render"), text("Export"));
    let mut fills = Vec::new();
    fn rect_fills(shapes: &[egui::Shape], out: &mut Vec<egui::Rect>) {
        for shape in shapes {
            match shape {
                egui::Shape::Rect(rect) if rect.fill.a() > 0 => out.push(rect.rect),
                egui::Shape::Vec(inner) => rect_fills(inner, out),
                _ => {}
            }
        }
    }
    rect_fills(&fixture.frame_shapes(), &mut fills);
    // The widest fill under each name is its card.
    let card = |name: egui::Rect| {
        fills
            .iter()
            .filter(|fill| fill.contains(name.center()))
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .copied()
            .expect("a card under the name")
    };
    let (upper, lower) = (card(first), card(second));
    assert!(upper.bottom() + 1.0 < lower.top(), "the cards stand apart: {upper:?} over {lower:?}");
}

/// A list of one row named "Poster.psd" with the detail "/tmp/work", after the label with `after`, in `direction`.
fn detail_row(after: bool, direction: craft_ui::runtime::env::Direction) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed("Poster.psd"));
        let _ = List::new("Files").show_items(ui, &source, &mut |_, _| {
            let row = ListRow::new("Poster.psd").detail("/tmp/work");
            if after { row.detail_after() } else { row }
        });
    });
    fixture.direction(direction);
    fixture.room(Vec2::new(400.0, 200.0)).settle();
    fixture
}

/// `detail_after` puts the detail on the label's line, after the label in reading order, so the row is shorter than
/// one with the detail on a second line; the row is still named by its label and detail.
#[trial]
fn a_detail_after_the_label_shares_its_line_in_reading_order() {
    use craft_ui::runtime::env::Direction;
    let below = detail_row(false, Direction::Ltr);
    let tall = below.by_label("Poster.psd, /tmp/work").expect("the two-line row").rect;
    for direction in [Direction::Ltr, Direction::Rtl] {
        let fixture = detail_row(true, direction);
        let row = fixture.by_label("Poster.psd, /tmp/work").expect("the row is named by its label and detail").rect;
        assert!(row.height() < tall.height(), "the one-line row ({row:?}) is shorter than the two-line row ({tall:?})");
        let texts = fixture.texts();
        let label = texts.iter().find(|text| text.text == "Poster.psd").expect("the label shows").rect;
        let detail = texts.iter().find(|text| text.text == "/tmp/work").expect("the detail shows").rect;
        assert!(detail.center().y > label.top() && detail.center().y < label.bottom(), "{direction:?}: the detail is on the label's line");
        match direction {
            Direction::Rtl => assert!(detail.right() < label.left(), "{direction:?}: the detail is left of the label: {label:?} {detail:?}"),
            _ => assert!(detail.left() > label.right(), "{direction:?}: the detail is right of the label: {label:?} {detail:?}"),
        }
        assert!(row.contains(detail.center()), "{direction:?}: the detail stays in its row");
    }
}

/// A row of document text with `detail_after` keeps its detail on a second line under the label.
#[trial]
fn a_document_row_keeps_a_detail_after_the_label_on_its_second_line() {
    use craft_ui::fonts::FontRef;
    use craft_ui::list::DocumentRows;
    use craft_ui::primitives::HAlign;
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Fields").document_rows(DocumentRows::new(FontRef::proportional(), 32.0, HAlign::Start));
        let _ = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).detail("Page 4").detail_after());
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let row = fixture.by_label(&format!("{}, Page 4", NAMES[0])).expect("the row shows").rect;
    let shapes = fixture.frame_shapes();
    let label = painted_at(&shapes, NAMES[0]).expect("the label paints");
    let detail = painted_at(&shapes, "Page 4").expect("the detail paints");
    assert!(detail.center().y > label.center().y, "the detail is under the label: {label:?} {detail:?}");
    assert!(detail.left() < label.right(), "the detail is not after the label: {label:?} {detail:?}");
    assert!(row.expand(0.5).contains_rect(detail), "the row holds the detail: {detail:?} in {row:?}");
}

/// `RowInk::Accent` draws the label in the theme's accent text color, where a normal row draws it in another ink.
#[trial]
fn an_accent_row_draws_its_label_in_the_accent_text_color() {
    use craft_ui::list::RowInk;
    use craft_ui::runtime::env::Env;
    let label_color = |ink: RowInk| {
        let accent = Rc::new(RefCell::new(egui::Color32::TRANSPARENT));
        let seen = Rc::clone(&accent);
        let mut fixture = Fixture::new(move |ui| {
            *seen.borrow_mut() = egui::Color32::from(craft_theme::Srgba::from(Env::of(ui).tokens.color.accent.text));
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed("Poster.psd"));
            let _ = List::new("Files").show_items(ui, &source, &mut |_, _| ListRow::new("Poster.psd").ink(ink));
        });
        fixture.room(Vec2::new(400.0, 200.0)).settle();
        let drawn = fixture.frame_shapes().iter().find_map(|shape| match shape {
            egui::Shape::Text(shown) if shown.galley.text() == "Poster.psd" => shown.galley.job.sections.first().map(|section| section.format.color),
            _ => None,
        });
        let accent = *accent.borrow();
        (drawn.expect("the row draws its label"), accent)
    };
    let (accented, accent) = label_color(RowInk::Accent);
    assert_eq!(accented, accent, "the accent row's label is in the accent text color");
    let (normal, _) = label_color(RowInk::Normal);
    assert_ne!(normal, accent, "a normal row's label is not");
}

/// The icon of the trailing parts the part trials show.
fn part_icon() -> craft_ui::primitives::IconSpec<'static> {
    craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("settings"))
}

/// A revealed toggle that is on shows, and is exposed as a toggle with its state, on a row neither hovered nor
/// selected; an off one stays hidden there. A part the row disables takes no press, where an enabled one does.
#[trial]
fn a_revealed_trailing_toggle_stays_shown_while_on() {
    use craft_ui::contract::Role;
    use craft_ui::list::{TrailingFace, TrailingPart};
    const AUTO: [&str; 3] = ["Auto 1", "Auto 2", "Auto 3"];
    const BAKES: [&str; 3] = ["Bake 1", "Bake 2", "Bake 3"];
    let row = |key: usize| {
        ListRow::new(NAMES[key])
            .trailing_part_revealed(TrailingPart::new(0), TrailingFace::toggle(part_icon(), key == 0), AUTO[key])
            .trailing_part(TrailingPart::new(1), TrailingFace::Icon(part_icon()), BAKES[key])
            .part_enabled(TrailingPart::new(1), key != 0)
    };
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), row);
    let on = fixture.by_label(AUTO[0]).expect("the toggle that is on shows on a row neither hovered nor selected");
    assert_eq!(fixture.tree().role_of(on.node), Some(Role::SWITCH), "the part reads as a toggle");
    assert_eq!(fixture.tree().toggled_of(on.node), Some(Mixed::Same(true)), "the part carries its state");
    // A hidden revealed part keeps its node (L-200), so "hidden" is what the frame draws there.
    let shapes = fixture.frame_shapes();
    assert!(drawn_at(&shapes, on.center()) > 0, "the toggle that is on draws its face");
    for name in [AUTO[1], AUTO[2]] {
        let off = fixture.by_label(name).expect("an off revealed toggle keeps its node (L-200)");
        assert_eq!(drawn_at(&shapes, off.center()), 0, "an off revealed toggle stays hidden");
    }
    let pressed = |seen: &Events, row: usize| {
        seen.borrow()
            .iter()
            .any(|event| matches!(event, CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if *key == row && *part == TrailingPart::new(1)))
    };
    let disabled = fixture.by_label(BAKES[0]).expect("the disabled part shows").center();
    let enabled = fixture.by_label(BAKES[1]).expect("the enabled part shows").center();
    seen.borrow_mut().clear();
    fixture.click_at(disabled).settle();
    assert!(!pressed(&seen, 0), "a disabled part takes no press: {:?}", seen.borrow());
    fixture.advance(1.0).idle(1);
    fixture.click_at(enabled).settle();
    assert!(pressed(&seen, 1), "an enabled part reports its press: {:?}", seen.borrow());
}

/// A thumbnail's status badge is a node named by the status text and described by its tip, inside its row; a row
/// without a thumbnail shows no badge.
#[trial]
fn a_thumbnail_status_is_named_and_described() {
    use craft_theme::variant::Tone;
    use craft_ui::list::{CellStatus, ThumbSize};
    const STATUS: [&str; 3] = ["Out of date 1", "Out of date 2", "Out of date 3"];
    const TIPS: [&str; 3] = ["Bake map 1 again", "Bake map 2 again", "Bake map 3 again"];
    let row = |key: usize| {
        let row = ListRow::new(NAMES[key]).thumb_status(CellStatus::new(Tone::Warn, STATUS[key]).tip(TIPS[key]));
        if key == 2 { row } else { row.thumb(ThumbSize::Medium, |_, _| {}) }
    };
    let (fixture, _) = rows_rig(Vec2::new(320.0, 300.0), row);
    let badge = fixture.by_label(STATUS[0]).expect("the badge has a node named by its status");
    assert_eq!(fixture.tree().description_of(badge.node), Some(TIPS[0]), "the tip is the badge's description");
    let row = fixture.by_label(NAMES[0]).expect("the row shows").rect;
    assert!(row.expand(0.5).contains_rect(badge.rect), "the badge lies in its row: {:?} in {row:?}", badge.rect);
    assert!(fixture.by_label(STATUS[2]).is_none(), "a row without a thumbnail shows no badge");
}

/// A click on a thumbnail reports the thumbnail's rect, inside its node's bounds and smaller than the row; a thumbnail
/// the row names has a node with the name and description, and one it does not name has none.
#[trial]
fn a_thumbnail_click_reports_its_rect_and_only_a_named_thumbnail_has_a_node() {
    use craft_ui::contract::Role;
    use craft_ui::list::{ThumbSize, ThumbTarget};
    let row = |key: usize| {
        let row = ListRow::new(NAMES[key]).thumb(ThumbSize::Medium, |_, _| {});
        if key == 0 { row.thumb_name(ThumbTarget::First, "Preview of {row}", Some("The baked map".into())) } else { row }
    };
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 300.0), row);
    let name = format!("Preview of {}", NAMES[0]);
    let node = fixture.by_label(&name).expect("the named thumbnail has a node");
    assert_eq!(fixture.tree().description_of(node.node), Some("The baked map"), "the description is the node's");
    assert_eq!(fixture.by_role(Role::IMAGE).len(), 1, "a thumbnail the row does not name has no node");
    seen.borrow_mut().clear();
    fixture.click_at(node.rect.center()).settle();
    let reported = seen
        .borrow()
        .iter()
        .find_map(|event| match event {
            CollectionEvent::Item(0, RowEvent::ThumbClicked { rect, .. }) => Some(*rect),
            _ => None,
        })
        .expect("the click on the thumbnail is reported");
    let row = fixture.by_label(NAMES[0]).expect("the row shows").rect;
    assert!(node.rect.expand(0.5).contains_rect(reported), "the rect lies inside the thumbnail: {reported:?} in {:?}", node.rect);
    assert!(reported.width() < row.width(), "the rect is the thumbnail's, not the row's: {reported:?} in {row:?}");
}

/// A trailing part is a stop the keys reach with the pointer nowhere near its row: into the list (which has no lead
/// while nothing is selected), onto the first row, onto the row's part, and Space reports the part's press.
#[trial]
fn a_trailing_part_is_a_tab_stop_without_hover_and_space_activates_it() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use egui::{Key, Modifiers};
    const REMOVES: [&str; 3] = ["Remove 1", "Remove 2", "Remove 3"];
    let row = |key: usize| ListRow::new(NAMES[key]).trailing_part(TrailingPart::new(0), TrailingFace::Icon(part_icon()), REMOVES[key]);
    let (mut fixture, seen) = rows_rig(Vec2::new(320.0, 200.0), row);
    let remove = fixture.by_label(REMOVES[0]).expect("the part has a node");
    assert!(fixture.by_label(NAMES[0]).is_some(), "the first row has a node");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(craft_ui::testing::access::focused_key(fixture.tree()), remove.node, "the keys reach the part");
    seen.borrow_mut().clear();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    let pressed: Vec<usize> = seen
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Item(key, RowEvent::Trailing { part, .. }) if *part == TrailingPart::new(0) => Some(*key),
            _ => None,
        })
        .collect();
    assert_eq!(pressed, [0], "Space reports the focused part's press once");
}

/// A console of `messages`, oldest first, whose selection the host keeps, and that selection.
fn console(messages: Vec<String>) -> (Fixture, Rc<RefCell<craft_behavior::Selection<u64>>>) {
    use craft_behavior::{Selection, SelectionModel as _};
    use craft_ui::contract::{Bind, WordSetCx as _};
    use craft_ui::list::{EventLevel, EventList, EventListLayout, EventLog, EventLogState, EventWords, LogEvent};
    let selection = Rc::new(RefCell::new(Selection::default()));
    let held = selection.clone();
    let events: Vec<LogEvent> = messages
        .into_iter()
        .enumerate()
        .map(|(at, message)| LogEvent::new(at as u64, EventLevel::Info, "Bake", message, 1_000 * at as u64))
        .collect();
    let mut fixture = Fixture::new(move |ui| {
        let log = EventLog::new(&events, &EventLogState::default()).oldest_first();
        let given = held.borrow().clone();
        let list = EventList::new("Console").layout(EventListLayout::Console).selection(Bind::given(given));
        let out = list.show_items(ui, &log, &mut |key, icx| events[*key as usize].console_row(&icx.words::<EventWords>(), icx.format()));
        for event in &out.events {
            if let CollectionEvent::Selection { change, .. } = event {
                held.borrow_mut().apply(change.clone());
            }
        }
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    (fixture, selection)
}

/// Where the line `text` paints.
fn line_rect(fixture: &Fixture, text: &str) -> egui::Rect {
    fixture.texts().iter().find(|run| run.text == text).unwrap_or_else(|| panic!("{text} paints")).rect
}

/// A console picks lines as a list does: Shift extends from the anchor and Ctrl toggles one line; Copy puts the
/// picked messages on the clipboard as they are, in display order, one per line.
#[trial]
fn a_console_selects_lines_with_ctrl_and_shift_and_copies_them_as_lines() {
    use egui::Modifiers;
    const LINES: [&str; 3] = ["Bake started", "Normal map baked", "Bake finished"];
    let (mut fixture, selection) = console(LINES.iter().map(|line| (*line).to_owned()).collect());
    let at = |fixture: &Fixture, line: &str| line_rect(fixture, line).center();
    let (first, second, third) = (at(&fixture, LINES[0]), at(&fixture, LINES[1]), at(&fixture, LINES[2]));
    let picked =
        |selection: &RefCell<craft_behavior::Selection<u64>>| (0..3_u64).filter(|key| selection.borrow().contains(key)).collect::<Vec<u64>>();
    fixture.click_at(first).settle();
    fixture.hold(Modifiers::SHIFT).click_at(third).settle();
    fixture.hold(Modifiers::NONE);
    assert_eq!(picked(&selection), [0, 1, 2], "Shift extends the pick from the anchor");
    fixture.hold(Modifiers::COMMAND).click_at(second).settle();
    fixture.hold(Modifiers::NONE);
    assert_eq!(picked(&selection), [0, 2], "Ctrl takes one line out of the pick");
    fixture.frame(vec![egui::Event::Copy]);
    assert_eq!(fixture.copied().to_vec(), vec![format!("{}\n{}", LINES[0], LINES[2])], "the picked lines are copied in order, one per line");
}

/// A console line wider than the view stays one row, as tall as a short line's, keeps its width, and a sideways
/// scroll moves it; a message with a line break is one row too, and Copy keeps its break as it is.
#[trial]
fn a_console_line_longer_than_the_view_stays_one_row_and_scrolls_sideways() {
    use craft_ui::contract::Role;
    use craft_ui::testing::pointer::moved;
    let long = format!("Baked the normal map: {}", "texel ".repeat(60));
    let broken = String::from("Bake failed:\r\nthe mesh has no UVs");
    let (mut fixture, _) = console(vec![String::from("Ready"), long.clone(), broken.clone()]);
    let list = fixture.by_label("Console").expect("the console").rect;
    let mut rows = fixture.by_role(Role::LIST_ITEM);
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    assert_eq!(rows.len(), 3, "one row per message: {rows:?}");
    assert!(rows.iter().all(|row| (row.rect.height() - rows[0].rect.height()).abs() < 0.5), "every message is one row: {rows:?}");
    let before = line_rect(&fixture, &long);
    assert!(before.width() > list.width(), "the long line keeps its width past the view: {before:?} in {list:?}");
    let mut sideways = craft_ui::testing::pointer::wheel_lines(-3.0);
    if let egui::Event::MouseWheel { modifiers, .. } = &mut sideways {
        *modifiers = egui::Modifiers::SHIFT;
    }
    fixture.frame(vec![moved(list.center()), sideways]).settle();
    let after = line_rect(&fixture, &long);
    assert!(after.left() < before.left() - 1.0, "a sideways scroll moves the line: {after:?} from {before:?}");
    fixture.click_at(egui::Pos2::new(list.center().x, rows[2].rect.center().y)).settle();
    fixture.frame(vec![egui::Event::Copy]);
    assert_eq!(fixture.copied().to_vec(), vec![broken], "the message is copied with its break as it is");
}

/// The text each text shape among `shapes` shows, glyph by glyph, nested lists included.
fn shown_glyphs(shapes: &[egui::Shape], out: &mut Vec<String>) {
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => shown_glyphs(inner, out),
            egui::Shape::Text(text) => out.push(text.galley.rows.iter().flat_map(|row| row.row.glyphs.iter().map(|glyph| glyph.chr)).collect()),
            _ => {}
        }
    }
}

/// A column whose cells are cut at their start shows the end of a text too long for its cell, not its start, and the
/// cell's tip holds the whole text.
#[trial]
fn a_start_elided_column_keeps_the_end_of_its_text() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::ColumnSpec;
    use craft_ui::primitives::Wrap;
    const NAME: ColumnKey = ColumnKey::new("name");
    const PATH: ColumnKey = ColumnKey::new("path");
    const HEAD: &str = "Volumes";
    const FULL: &str = "Volumes/Projects/Archive/2026/Textures/Weathered metal/Exports/rust_basecolor.png";
    const TAIL: &str = "basecolor.png";
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![
            ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)),
            ColumnSpec::new(PATH, "Path", ColumnWidth::fill(1.0)).elide(Wrap::ElideStart),
        ];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Maps")
            .columns(columns)
            .show_items(ui, &source, &mut |_, icx| ListRow::new("Base color").cells(icx.cells()).cell(PATH, FULL).cell_tip(PATH, FULL));
    });
    fixture.room(Vec2::new(360.0, 200.0)).settle();
    let mut shown = Vec::new();
    shown_glyphs(&fixture.frame_shapes(), &mut shown);
    assert!(shown.iter().any(|text| text.ends_with(TAIL) && !text.contains(HEAD)), "the cell shows the end of its text: {shown:?}");
    assert!(!shown.iter().any(|text| text.starts_with(HEAD)), "the cell does not keep the start of its text: {shown:?}");
    let cell = fixture.by_label(FULL).expect("the cell has a node");
    assert_eq!(fixture.tree().description_of(cell.node), Some(FULL), "the tip holds the whole text");
}

/// A cell holding a stack of two controls makes its row as tall as the stack, holds both controls one over the other,
/// and the keys reach both from the row.
#[trial]
fn a_composite_cell_takes_its_controls_and_sets_the_row_height() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::buttons::Button;
    use craft_ui::contract::{ColumnSpec, Show as _};
    use craft_ui::layout_components::Stack;
    use craft_ui::table::Table;
    use egui::{Key, Modifiers};
    const NAME: ColumnKey = ColumnKey::new("name");
    const BAKE: ColumnKey = ColumnKey::new("bake");
    const ROWS: [&str; 2] = ["Normal map", "Curvature"];
    let mut fixture = Fixture::new(|ui| {
        // The column's title differs from its buttons' names, so a name finds the button, not the column header.
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0)), ColumnSpec::new(BAKE, "Output", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = Table::<usize>::new("Maps", columns).show_items(ui, &source, &mut |key, icx| {
            let row = ListRow::new(ROWS[*key]).cells(icx.cells());
            if *key != 0 {
                return row.cell(BAKE, "Baked");
            }
            row.cell_body(
                BAKE,
                Stack::new(),
                |ui, _| {
                    let _ = Button::new("Bake").show(ui);
                    let _ = Button::new("Clear").show(ui);
                },
                |_| {},
            )
        });
    });
    fixture.room(Vec2::new(400.0, 300.0)).settle();
    let (tall, plain) = (fixture.by_label(ROWS[0]).expect("the composite row").rect, fixture.by_label(ROWS[1]).expect("the plain row").rect);
    let (bake, clear) = (fixture.by_label("Bake").expect("Bake shows"), fixture.by_label("Clear").expect("Clear shows"));
    assert!(tall.height() > plain.height(), "the row is as tall as its stack: {tall:?} beside {plain:?}");
    for button in [bake.rect, clear.rect] {
        assert!(tall.expand(0.5).contains_rect(button), "the controls stay in their row: {button:?} in {tall:?}");
    }
    assert!(clear.rect.top() >= bake.rect.bottom() - 0.5, "the controls stand one over the other: {:?} {:?}", bake.rect, clear.rect);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let mut reached = vec![craft_ui::testing::access::focused_key(fixture.tree())];
    for _ in 0..4 {
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        reached.push(craft_ui::testing::access::focused_key(fixture.tree()));
    }
    assert!(reached.contains(&bake.node) && reached.contains(&clear.node), "the keys reach both controls of the cell: {reached:?}");
}

/// A row whose label column holds a cell field keeps a `detail_after` detail on a second line under the field: the
/// detail is drawn, and the row is as tall as the same row without `detail_after`.
#[trial]
fn a_field_label_row_keeps_a_detail_after_the_label_on_its_second_line() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::buttons::Link;
    use craft_ui::contract::ColumnSpec;
    use craft_ui::table::Table;
    const NAME: ColumnKey = ColumnKey::new("name");
    let row_of = |after: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let _ = Table::<usize>::new("Appearance", vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))]).show_items(
                ui,
                &source,
                &mut |_, icx| {
                    let row = ListRow::new("Fill").detail("Solid").cells(icx.cells()).cell_field(NAME, Link::new("Fill:"), |_| {});
                    if after { row.detail_after() } else { row }
                },
            );
        });
        fixture.room(Vec2::new(400.0, 200.0)).settle();
        let row = fixture.by_label("Fill, Solid").expect("the row is named by its label and detail").rect;
        let shapes = fixture.frame_shapes();
        (row, painted_at(&shapes, "Solid"))
    };
    let (below, _) = row_of(false);
    let (row, detail) = row_of(true);
    let detail = detail.expect("the detail is drawn");
    assert!(row.expand(0.5).contains_rect(detail), "the row holds the detail: {detail:?} in {row:?}");
    assert!((row.height() - below.height()).abs() < 0.5, "the row keeps its two-line height: {row:?} {below:?}");
}

/// A row representing a slot is the whole target. The midpoint of the preceding row used
/// to choose the gap after that row, leaving the dragged slot at its original position.
#[trial]
fn moving_onto_a_slot_takes_its_position_from_either_direction() {
    use craft_ui::contract::ReorderRule;
    for from in [2, 0] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let held = events.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize, 1, 2];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Slots").reorder(ReorderRule::new().onto_row()).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
            held.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(300.0, 200.0)).settle();
        let start = fixture.by_label(NAMES[from]).expect("source").rect.center();
        let end = fixture.by_label(NAMES[1]).expect("target").rect.center();
        fixture.drag_hold_at(start, end - start).release_at(end).settle();
        let moved = events.borrow().iter().any(|event| {
            matches!(event,
            CollectionEvent::Reorder(EditEvent::Set { after, .. } | EditEvent::Commit { after, .. })
                if after.key == from && after.to == 1)
        });
        assert!(moved, "the source moves to the middle row: {:?}", events.borrow());
    }
}

/// A list of the three rows with grips that reorders, and every event it reported.
fn grip_rig() -> (Fixture, Events) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let list = List::new("Artboards").id(list_id()).reorder(craft_ui::contract::ReorderRule::new());
        let out = list.show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).grip());
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    (fixture, seen)
}

/// The grip's rect in the row named `name`.
fn grip_of(fixture: &Fixture, name: &str) -> egui::Rect {
    let row = fixture.by_label(name).unwrap_or_else(|| panic!("the row {name}"));
    craft_ui::testing::pointer::part_rect_of_node(fixture.ctx(), row.node.into(), craft_behavior::PartKey::new("grip")).expect("the row's grip")
}

fn menus(events: &Events) -> Vec<usize> {
    events.borrow().iter().filter_map(|event| if let CollectionEvent::ContextMenu(request) = event { Some(request.key) } else { None }).collect()
}

fn moves(events: &Events) -> Vec<usize> {
    events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::Reorder(EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) => Some(after.key),
            _ => None,
        })
        .collect()
}

/// Where the text `label` is drawn in `shapes`.
fn text_rect(shapes: &[egui::Shape], label: &str) -> Option<egui::Rect> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Vec(inner) => text_rect(inner, label),
        egui::Shape::Text(shown) if shown.galley.text() == label => Some(shown.visual_bounding_rect()),
        _ => None,
    })
}

/// A trailing `fx` part that drags is no drag handle once disabled: a primary drag from it reports no `PartDrag`,
/// while the same part enabled starts one.
#[trial]
fn a_disabled_trailing_part_starts_no_drag() {
    use craft_ui::list::{RowDragSpot, TrailingFace, TrailingPart};
    use craft_ui::testing::pointer;
    let drags = |disabled: bool| {
        let seen: Events = Rc::new(RefCell::new(Vec::new()));
        let held = seen.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let out = List::new("Layers").show_items(ui, &source, &mut |key, _| {
                let part = TrailingPart::new(0);
                let row = ListRow::new(NAMES[*key])
                    .trailing_part(part, TrailingFace::Strong("fx".into()), "Effects")
                    .part_drag(RowDragSpot::Trailing(part), 7_u32);
                if disabled { row.part_enabled(part, false) } else { row }
            });
            held.borrow_mut().extend(out.events);
        });
        fixture.room(Vec2::new(300.0, 200.0));
        fixture.settle();
        let from = text_rect(&fixture.frame_shapes(), "fx").expect("the part paints its text").center();
        seen.borrow_mut().clear();
        fixture.frame(vec![pointer::moved(from)]);
        fixture.frame(vec![pointer::press(from)]);
        for step in 1..=4 {
            fixture.frame(vec![pointer::moved(from + Vec2::new(0.0, 10.0 * step as f32))]);
        }
        fixture.frame(vec![pointer::release(from + Vec2::new(0.0, 40.0))]);
        fixture.settle();
        seen.borrow().iter().filter(|event| matches!(event, CollectionEvent::Item(_, RowEvent::PartDrag(_)))).count()
    };
    assert!(drags(false) > 0, "the enabled part starts its drag");
    assert_eq!(drags(true), 0, "the disabled part starts none");
}

/// A disabled `Strong` part paints its text in the disabled ink, as a disabled row's label, and its node is disabled;
/// an enabled one keeps its ink and an enabled node.
#[trial]
fn a_disabled_strong_part_paints_the_disabled_ink_and_has_a_disabled_node() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    let part = TrailingPart::new(0);
    let scene = move |ui: &mut egui::Ui| {
        let rows = [
            ListRow::new("Alpha").trailing_part(part, TrailingFace::Strong("fx".into()), "Effects"),
            ListRow::new("Beta").trailing_part(part, TrailingFace::Strong("fy".into()), "More effects").part_enabled(part, false),
            ListRow::new("Gamma").enabled(false),
        ];
        for (at, row) in rows.into_iter().enumerate() {
            ui.push_id(at, |ui| craft_ui::testing::show_as_only_item(ui, row));
        }
    };
    let mut frames = craft_ui::testing::Frames::new();
    frames.idle(4, scene);
    let shapes = frames.frame_shapes(scene);
    let (enabled, disabled, row) = (ink_of(&shapes, "fx"), ink_of(&shapes, "fy"), ink_of(&shapes, "Gamma"));
    assert_eq!(disabled, row, "the disabled part's text takes the disabled ink");
    assert_ne!(enabled, disabled, "the enabled part's text keeps its own ink");
    let (fixture, _) = rows_rig(Vec2::new(300.0, 200.0), |key| {
        let row = ListRow::new(NAMES[key]).trailing_part(TrailingPart::new(0), TrailingFace::Strong("fx".into()), format!("Effects {key}"));
        if key == 1 { row.part_enabled(TrailingPart::new(0), false) } else { row }
    });
    let node = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} has a node")).node;
    assert!(fixture.tree().is_disabled_key(node("Effects 1")), "the disabled part's node is disabled");
    assert!(!fixture.tree().is_disabled_key(node("Effects 0")), "an enabled part's node is enabled");
}

/// The shapes of `shapes`, nested lists opened, drawn wholly inside `rect`.
fn shapes_in(shapes: &[egui::Shape], rect: egui::Rect) -> Vec<egui::Shape> {
    let mut found = Vec::new();
    for shape in shapes {
        match shape {
            egui::Shape::Vec(inner) => found.extend(shapes_in(inner, rect)),
            shape if rect.contains_rect(shape.visual_bounding_rect()) => found.push(shape.clone()),
            _ => {}
        }
    }
    found
}

/// A selected row whose name is far wider than any component may measure (storytold/photocraft#19637) still shows
/// like a short-name row: it is exposed, paints its thumbnail and its selection, and its name cut to one line inside it.
#[trial]
fn a_row_with_a_name_of_twenty_thousand_characters_paints_like_a_short_name_row() {
    use craft_behavior::Selection;
    use craft_ui::contract::Bind;
    use craft_ui::list::ThumbSize;
    let long = "a".repeat(20_000);
    let shown = long.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let list = List::new("Layers").selection(Bind::given(Selection::single(1)));
        let _ = list.show_items(ui, &source, &mut |key, _| {
            let name = if *key == 1 { shown.clone() } else { NAMES[*key].to_owned() };
            ListRow::new(name).thumb(ThumbSize::Small, |_, _| {})
        });
    });
    fixture.room(Vec2::new(300.0, 200.0)).settle();
    let short = fixture.by_label(NAMES[0]).expect("the short-name row is exposed").rect;
    let row = fixture.by_label(&long).expect("the long-name row is exposed, named by its whole name").rect;
    let shapes = fixture.frame_shapes();
    let (plain, drawn) = (shapes_in(&shapes, short.expand(0.5)), shapes_in(&shapes, row.expand(0.5)));
    assert!(
        drawn.len() > plain.len(),
        "the selected long-name row paints its thumbnail, name and selection: {} shapes, short {}",
        drawn.len(),
        plain.len()
    );
    let name = drawn.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text().starts_with('a') => Some(text.galley.text().chars().count()),
        _ => None,
    });
    let name = name.expect("the long name is painted inside its row");
    assert!(name < long.len(), "the name is cut to the row: {name} characters shown");
}

/// The shapes of `shapes`, nested ones too.
fn flat(shapes: Vec<egui::Shape>) -> Vec<egui::Shape> {
    shapes
        .into_iter()
        .flat_map(|shape| match shape {
            egui::Shape::Vec(inner) => flat(inner),
            shape => vec![shape],
        })
        .collect()
}

/// A click on a row's grip asks for that row's menu and moves nothing; a drag from the grip moves the row, as a drag
/// on the row does; and the menu key reaches the same menu from the keyboard.
#[trial]
fn a_rows_grip_opens_its_menu_on_a_click_and_moves_it_on_a_drag() {
    let (mut fixture, events) = grip_rig();
    let first = grip_of(&fixture, NAMES[0]);
    let last = grip_of(&fixture, NAMES[2]);
    assert!(first.max.y <= last.min.y, "each row has its own grip, in order");

    fixture.click_at(first.center()).settle();
    assert_eq!(menus(&events), [0], "a click on the grip asks for its row's menu");
    assert!(moves(&events).is_empty(), "a click moves nothing");
    events.borrow_mut().clear();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();

    let below = egui::pos2(first.center().x, last.max.y);
    fixture.drag_hold_at(first.center(), below - first.center()).release_at(below).settle();
    assert!(moves(&events).contains(&0), "a drag from the grip moves its row: {:?}", events.borrow());
    events.borrow_mut().clear();

    fixture.key(egui::Key::F10, egui::Modifiers::SHIFT).settle();
    assert!(!menus(&events).is_empty(), "Shift+F10 opens a row's menu from the keyboard");
}

/// A row's targeted thumbnail is framed by corner brackets unless the row asks for a ring: one line all round it, a
/// gap outside the thumbnail's frame, instead of four marks at its corners.
#[trial]
fn a_ring_target_look_frames_the_thumbnail_all_round_instead_of_brackets() {
    use craft_ui::list::{ThumbSize, ThumbTarget, ThumbTargetLook};
    use std::cell::Cell;
    let framed = |look: Option<ThumbTargetLook>| {
        let painted = Rc::new(Cell::new(egui::Rect::NOTHING));
        let held = painted.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            let _ = List::new("Layers").show_items(ui, &source, &mut |_, _| {
                let held = held.clone();
                let row = ListRow::new(NAMES[0]).thumb(ThumbSize::Medium, move |_, rect| held.set(rect)).thumb_target(ThumbTarget::First);
                match look {
                    Some(look) => row.thumb_target_look(look),
                    None => row,
                }
            });
        });
        fixture.room(Vec2::new(300.0, 200.0));
        fixture.settle();
        let shapes = flat(fixture.frame_shapes());
        // The thumbnail's frame lies just outside its picture; a target mark lies outside the frame.
        let frame = painted.get().expand(2.0);
        let near = frame.expand(8.0);
        let enclosing = shapes
            .iter()
            .filter(|shape| {
                let bounds = shape.visual_bounding_rect();
                near.contains_rect(bounds) && bounds.contains_rect(frame) && bounds.width() > frame.width() + 1.0
            })
            .count();
        let corner_marks = shapes
            .iter()
            .filter(|shape| matches!(shape, egui::Shape::Path(path) if !path.closed && path.points.len() == 3 && near.contains_rect(shape.visual_bounding_rect())))
            .count();
        (enclosing, corner_marks)
    };
    let (ring, ring_marks) = framed(Some(ThumbTargetLook::Ring));
    assert!(ring > 0, "a ring encloses the thumbnail, clear of its frame");
    assert_eq!(ring_marks, 0, "a ring draws no corner brackets");
    let (brackets, marks) = framed(None);
    assert!(marks >= 4, "the default look marks the thumbnail's four corners, drew {marks}");
    assert_eq!(brackets, 0, "brackets leave the thumbnail's sides open");
}

/// FilmCraft's log lists (`LogListLook::Plain`) lay their rows straight on the panel: no fill lies under the whole event
/// or findings list, where the default look lays each on its sunken well.
#[trial]
fn plain_log_lists_lay_their_rows_on_the_panel_with_no_well() {
    use craft_ui::contract::Role;
    use craft_ui::list::{EventList, FindingsList, LogListLook};
    fn rect_fills(shapes: &[egui::Shape], out: &mut Vec<egui::Rect>) {
        for shape in shapes {
            match shape {
                egui::Shape::Rect(rect) if rect.fill.a() > 0 => out.push(rect.rect),
                egui::Shape::Vec(inner) => rect_fills(inner, out),
                _ => {}
            }
        }
    }
    // The fills that cover a list whole and stay inside it: its well. A row's stripe is one row tall; the room around
    // the list is larger than it.
    let wells = |look: LogListLook| {
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| {
                    let keys = [0_u64, 1];
                    let source = keyed(&keys, |key: &u64| *key);
                    ui.allocate_ui(Vec2::new(200.0, 120.0), |ui| {
                        let _ = EventList::new("Events").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key as usize]));
                    });
                    ui.allocate_ui(Vec2::new(200.0, 120.0), |ui| {
                        let _ = FindingsList::new("Findings").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key as usize]));
                    });
                },
            );
        });
        fixture.settle();
        let mut fills = Vec::new();
        rect_fills(&fixture.frame_shapes(), &mut fills);
        let lists: Vec<egui::Rect> = fixture.by_role(Role::LIST).into_iter().map(|node| node.rect).collect();
        assert_eq!(lists.len(), 2, "both lists show");
        lists
            .iter()
            .map(|list| {
                fills
                    .iter()
                    .filter(|fill| list.expand(0.5).contains_rect(**fill) && fill.width() > list.width() - 2.0 && fill.height() > list.height() - 2.0)
                    .count()
            })
            .collect::<Vec<_>>()
    };
    let well = wells(LogListLook::Well);
    assert!(well.iter().all(|count| *count > 0), "the default look lays each list on a well: {well:?}");
    let plain = wells(LogListLook::Plain);
    assert!(plain.iter().all(|count| *count == 0), "the plain look lays no well under either list: {plain:?}");
}

/// A page shape fits whole and centred inside its cell, touching one axis, at the aspect's ratio; a cell with no width
/// leaves an empty rect at its centre.
#[trial]
fn thumb_aspect_fits_its_page_inside_a_cell() {
    use craft_ui::list::ThumbAspect;
    let cell = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(200.0, 100.0));
    for ratio in [4.0_f32, 0.5, 2.0, 1.0, 0.1, 30.0] {
        let fitted = ThumbAspect::from_ratio(ratio).fit_in(cell);
        let tol = 1e-3;
        assert!(cell.expand(tol).contains_rect(fitted), "ratio {ratio}: {fitted:?} is inside {cell:?}");
        assert!((fitted.center() - cell.center()).length() < tol, "ratio {ratio}: centred");
        assert!((fitted.width() / fitted.height() - ratio).abs() < ratio * tol, "ratio {ratio}: has the aspect's ratio");
        let touches = (fitted.width() - cell.width()).abs() < tol || (fitted.height() - cell.height()).abs() < tol;
        assert!(touches, "ratio {ratio}: touches one axis of the cell");
    }
    for size in [Vec2::new(0.0, 100.0), Vec2::new(200.0, 0.0), Vec2::ZERO] {
        let squeezed = egui::Rect::from_center_size(egui::pos2(5.0, 7.0), size);
        let none = ThumbAspect::from_ratio(2.0).fit_in(squeezed);
        assert!(none.width() <= 0.0 && none.height() <= 0.0, "{size:?}: nothing shown: {none:?}");
        assert!((none.center() - squeezed.center()).length() < 1e-3, "{size:?}: it sits at the cell's centre");
    }
    let inf = f32::INFINITY;
    let finite = |rect: egui::Rect| {
        [rect.min.x, rect.min.y, rect.max.x, rect.max.y, rect.width(), rect.height(), rect.center().x, rect.center().y].iter().all(|v| v.is_finite())
    };
    // A cell unbounded on one axis only is fitted by the other, at the aspect's ratio, inside the finite bounds, from the finite edge.
    let tall = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(200.0, inf));
    let low = egui::Rect::from_min_max(egui::pos2(10.0, -inf), egui::pos2(210.0, 20.0));
    let wide = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), Vec2::new(inf, 100.0));
    for ratio in [2.0_f32, 0.5, f32::MAX] {
        for (name, cell) in [("tall", tall), ("low", low), ("wide", wide)] {
            let fitted = ThumbAspect::from_ratio(ratio).fit_in(cell);
            assert!(finite(fitted), "{name}, ratio {ratio}: {fitted:?}");
        }
    }
    let fitted = ThumbAspect::from_ratio(2.0).fit_in(tall);
    assert!((fitted.width() - 200.0).abs() < 1e-3 && (fitted.width() / fitted.height() - 2.0).abs() < 1e-3, "fitted by the width: {fitted:?}");
    assert!(fitted.min.x >= 10.0 - 1e-3 && fitted.max.x <= 210.0 + 1e-3 && fitted.min.y >= 20.0 - 1e-3, "inside the finite bounds: {fitted:?}");
    assert!((fitted.min.y - 20.0).abs() < 1e-3, "it starts at the finite edge: {fitted:?}");
    let fitted = ThumbAspect::from_ratio(2.0).fit_in(low);
    assert!(
        fitted.max.y <= 20.0 + 1e-3 && (fitted.max.y - 20.0).abs() < 1e-3 && fitted.width() > 0.0,
        "unbounded below: ends at the finite edge: {fitted:?}"
    );
    let fitted = ThumbAspect::from_ratio(2.0).fit_in(wide);
    assert!((fitted.height() - 100.0).abs() < 1e-3 && fitted.min.x >= 10.0 - 1e-3, "wide: fitted by the height: {fitted:?}");
    // A cell with no area on any axis, an inverted one, one unbounded on both axes, or NaN shows nothing, at a finite point
    // of the cell (its centre when that is finite); a huge ratio does not overflow either.
    let cells = [
        ("everything", egui::Rect::EVERYTHING, None),
        ("fully infinite size", egui::Rect::from_min_size(egui::pos2(0.0, 0.0), Vec2::new(inf, inf)), None),
        ("nan", egui::Rect::from_min_max(egui::pos2(f32::NAN, 1.0), egui::pos2(5.0, f32::NAN)), None),
        ("nan on one axis", egui::Rect::from_min_max(egui::pos2(0.0, f32::NAN), egui::pos2(10.0, 20.0)), Some(egui::pos2(5.0, 20.0))),
        ("nothing", egui::Rect::NOTHING, None),
        ("open the wrong way", egui::Rect::from_min_max(egui::pos2(10.0, inf), egui::pos2(210.0, -inf)), Some(egui::pos2(110.0, 0.0))),
        (
            "a finite edge, open the wrong way",
            egui::Rect::from_min_max(egui::pos2(10.0, 20.0), egui::pos2(210.0, -inf)),
            Some(egui::pos2(110.0, 20.0)),
        ),
        ("inverted", egui::Rect::from_min_max(egui::pos2(50.0, 60.0), egui::pos2(10.0, 20.0)), Some(egui::pos2(30.0, 40.0))),
        (
            "too large to measure",
            egui::Rect::from_min_max(egui::pos2(-f32::MAX, -f32::MAX), egui::pos2(f32::MAX, f32::MAX)),
            Some(egui::pos2(0.0, 0.0)),
        ),
    ];
    for (name, cell, centre) in cells {
        for ratio in [2.0_f32, 0.5, f32::MAX] {
            let fitted = ThumbAspect::from_ratio(ratio).fit_in(cell);
            assert!(finite(fitted), "{name}, ratio {ratio}: every edge, size and the centre are finite: {fitted:?}");
            assert!(fitted.width() <= 0.0 && fitted.height() <= 0.0, "{name}, ratio {ratio}: nothing shown: {fitted:?}");
            if let Some(centre) = centre {
                assert!((fitted.min - centre).length() < 1e-3, "{name}, ratio {ratio}: at the cell's centre: {fitted:?}");
            }
        }
    }
}

/// A picture's shape from its size: a wide size is wide whatever its scale, and a size whose sides are not both
/// positive is a square, two negative sides too.
#[trial]
fn a_thumbnail_shape_from_a_size_needs_two_positive_sides() {
    use craft_ui::list::ThumbAspect;
    let wide = ThumbAspect::of_size(20.0, 10.0);
    assert_ne!(wide, ThumbAspect::SQUARE, "a wide picture is not square");
    assert_eq!(wide, ThumbAspect::of_size(40.0, 20.0), "the shape is the ratio, whatever the scale");
    for (width, height) in [(-20.0, -10.0), (-20.0, 10.0), (20.0, 0.0), (f32::NAN, 10.0), (20.0, f32::INFINITY)] {
        assert_eq!(ThumbAspect::of_size(width, height), ThumbAspect::SQUARE, "{width} by {height} is square");
    }
}

/// A trailing part that shows a state that holds (a layer's lock, photocraft#12662) rests in `text.normal`, not in the
/// `text.faint` a rail action beside it rests in, so it does not read as disabled.
#[trial]
fn an_on_trailing_part_rests_in_full_ink_beside_a_faint_action() {
    use craft_ui::list::{TrailingFace, TrailingPart};
    use craft_ui::primitives::IconSpec;
    use craft_ui::runtime::env::Env;
    use egui::Color32;
    use std::cell::Cell;
    let inks = Rc::new(Cell::new((Color32::TRANSPARENT, Color32::TRANSPARENT)));
    let held = inks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let text = Env::of(ui).tokens.tokens().color.text;
        let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
        held.set((color(text.normal.0), color(text.faint.0)));
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Layers").show_items(ui, &source, &mut |key, _| {
            let (lock, action) = (TrailingPart::new(0), TrailingPart::new(1));
            ListRow::new(NAMES[*key])
                .trailing_part(action, TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("settings"))), "Action")
                .trailing_part(lock, TrailingFace::Icon(IconSpec::svg(craft_behavior::IconId::new("lock"))), "Unlock")
                .part_on(lock, true)
        });
    });
    fixture.room(Vec2::new(320.0, 200.0));
    fixture.settle();
    let (normal, faint) = inks.get();
    let lock = fixture.by_label("Unlock").expect("the lock is exposed").rect;
    let action = fixture.by_label("Action").expect("the action is exposed").rect;
    let shapes = fixture.frame_shapes();
    let tints = |rect: egui::Rect| {
        let mut tints: Vec<Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if rect.contains(mesh.calc_bounds().center()) => Some(mesh.vertices.iter().map(|vertex| vertex.color)),
                _ => None,
            })
            .flatten()
            .filter(|color| color.a() > 0)
            .collect();
        tints.dedup();
        tints
    };
    let (lock, action) = (tints(lock), tints(action));
    assert!(!action.is_empty() && action.iter().all(|tint| *tint == faint), "the action rests in text.faint {faint:?}: {action:?}");
    assert!(!lock.is_empty() && lock.iter().all(|tint| *tint == normal), "the on lock rests in text.normal {normal:?}: {lock:?}");
}

/// A label too long for its row is cut in the middle under `elide_middle`, keeping its start and its end, and at its
/// end otherwise; either way the shown text fits the row.
#[trial]
fn a_long_label_is_cut_in_the_middle_under_elide_middle_and_at_the_end_otherwise() {
    const NAME: &str = "Start of a layer name that runs on far past the width of its row to its final end";
    let shown = |middle: bool| {
        let held = Rc::new(std::cell::Cell::new(egui::Rect::NOTHING));
        let list = held.clone();
        let mut fixture = Fixture::new(move |ui| {
            let keys = [0_usize];
            let source = keyed(&keys, |key: &usize| *key);
            // The default case leaves the option unset, so it checks `ListRow::new`'s own default.
            let row = || if middle { ListRow::new(NAME).elide_middle(true) } else { ListRow::new(NAME) };
            let out = List::new("Layers").show_items(ui, &source, &mut |_, _| row());
            list.set(out.response.rect);
        });
        fixture.room(Vec2::new(200.0, 100.0));
        fixture.settle();
        let text = fixture
            .frame_shapes()
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.job.text.starts_with("Start") => Some(text.clone()),
                _ => None,
            })
            .expect("the label paints");
        (text.galley.job.text.clone(), text.visual_bounding_rect(), held.get())
    };
    let (middle, rect, list) = shown(true);
    assert!(list.contains_rect(rect), "the cut label fits the row: {rect:?} in {list:?}");
    assert!(middle.contains('\u{2026}'), "the cut shows an ellipsis: {middle:?}");
    assert!(middle.starts_with("Start"), "the cut keeps the name's start: {middle:?}");
    assert!(middle.ends_with("end"), "the cut keeps the name's end: {middle:?}");
    assert!(middle.chars().count() < NAME.chars().count(), "the cut is shorter than the name: {middle:?}");
    let (end, rect, list) = shown(false);
    assert!(list.contains_rect(rect), "the cut label fits the row: {rect:?} in {list:?}");
    assert!(end.starts_with("Start") && end.ends_with('\u{2026}'), "a row cuts its label at the end by default: {end:?}");
}

/// How many row heights wide the cells of `flowing_rows` are.
const FLOW_ASPECT: f32 = 8.0;

/// The rects of the 21 rows of a list whose rows flow into columns of cells `FLOW_ASPECT` rows wide, in `room`, and
/// the rig.
fn flowing_rows(room: Vec2) -> (Fixture, Vec<egui::Rect>) {
    let (fixture, rects) = flowing_rows_of(room, None, &[]);
    (fixture, rects.into_iter().map(|rect| rect.expect("every row has a node")).collect())
}

/// As `flowing_rows`, with the list capped at `max_rows` and the rows at `sections` section headings; a row the list
/// does not build has no rect.
fn flowing_rows_of(room: Vec2, max_rows: Option<u16>, sections: &'static [usize]) -> (Fixture, Vec<Option<egui::Rect>>) {
    use craft_behavior::{DisplayOrder, ItemSource};
    use std::borrow::Cow;
    /// 21 flat rows, the ones at `sections` section headings at depth 0 with no children.
    struct Rows(&'static [usize]);
    impl DisplayOrder<usize> for Rows {
        fn len(&self) -> usize {
            21
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn is_section(&self, at: usize) -> bool {
            self.0.contains(&at)
        }
        fn text(&self, at: usize) -> Option<Cow<'_, str>> {
            Some(Cow::Owned(format!("Preset {at}")))
        }
    }
    impl ItemSource<usize> for Rows {}
    let mut fixture = Fixture::new(move |ui| {
        let list = List::new("Presets").flow_columns(FLOW_ASPECT);
        let list = match max_rows {
            Some(rows) => list.max_rows(rows),
            None => list,
        };
        list.show_items(ui, &Rows(sections), &mut |key, _| ListRow::new(format!("Preset {key}")));
    });
    fixture.room(room).settle();
    let rects = (0..21).map(|key| fixture.by_label(&format!("Preset {key}")).map(|node| node.rect)).collect();
    (fixture, rects)
}

/// Narrower than two cells the rows stack across the width; wider, they keep the cell width and fill a column top to
/// bottom before the next, and Right takes the keyboard focus to the same row of the next column.
#[trial]
fn rows_that_flow_into_columns_keep_the_cell_width_and_take_the_focus_across() {
    use egui::{Key, Modifiers};
    let (_, narrow) = flowing_rows(Vec2::new(300.0, 900.0));
    assert!(
        narrow[0].width() > FLOW_ASPECT * narrow[0].height() && narrow[1].top() > narrow[0].top(),
        "one column across the width: {:?}",
        narrow[0]
    );

    let (mut fixture, wide) = flowing_rows(Vec2::new(600.0, 200.0));
    let (first, second) = (wide[0], wide[1]);
    assert!(first.width() < 300.0 && second.left() == first.left() && second.top() > first.top(), "row 2 sits under row 1: {second:?}");
    let next = (1..21).find(|&at| wide[at].top() == first.top()).expect("a second column");
    assert!(wide[next].left() > first.right() && (1..next).all(|at| wide[at].left() == first.left()), "the first column fills first");

    fixture.click(&fixture.by_label("Preset 0").expect("the first row")).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let focused = craft_ui::testing::access::focused_key(fixture.tree());
    let target = fixture.by_label(&format!("Preset {next}")).expect("the row beside");
    assert_eq!(focused, target.node, "Right moves the focus to the row beside in the next column");
}

/// A list capped at five rows flows into columns of five however tall its room, and a flat list with section headings
/// keeps its rows stacked across the width.
#[trial]
fn flowing_rows_follow_the_row_cap_and_sections_keep_one_column() {
    let (_, capped) = flowing_rows_of(Vec2::new(1000.0, 900.0), Some(5), &[]);
    let first = capped[0].expect("the first row");
    let next = (1..21).find(|&at| capped[at].is_some_and(|rect| rect.top() == first.top())).expect("a second column under the cap");
    assert!(capped[next].is_some_and(|rect| rect.left() > first.right()), "the second column sits right of the first: {:?}", capped[next]);

    let (_, sectioned) = flowing_rows_of(Vec2::new(600.0, 200.0), None, &[0, 11]);
    let sectioned: Vec<egui::Rect> = sectioned.into_iter().flatten().collect();
    assert!(sectioned[0].width() > 300.0 && sectioned[1].top() > sectioned[0].top(), "one column across the width: {:?}", sectioned[0]);
    assert!(sectioned.iter().all(|rect| rect.left() == sectioned[0].left()), "no row moves to a second column");
}

/// A heading in a list with a row menu takes no menu button: hovered at the end where a row's button shows, it paints
/// none and exposes none, as it declares none.
#[trial]
fn a_heading_in_a_list_with_a_row_menu_shows_no_menu_button() {
    const ROWS: [&str; 3] = ["Built-in", "Studio Light", "Studio Dark"];
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(ROWS[*key]));
        let list = List::new("Themes").row_menu();
        list.show_items(ui, &source, &mut |key, _| match key {
            0 => ListRow::new(ROWS[0]).caption_head(),
            _ => ListRow::new(ROWS[*key]),
        });
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    let heading = fixture.by_label(ROWS[0]).expect("the heading shows");
    assert_eq!(fixture.tree().level_of(heading.node), Some(0), "a group's title is a top-level heading, 0 as AccessKit counts");
    let end = heading.rect.right_center() - Vec2::new(12.0, 0.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(end)]);
    assert!(fixture.by_label(&format!("More ({})", ROWS[0])).is_none(), "a hovered heading exposes no menu button");
    assert_eq!(drawn_at(&fixture.frame_shapes(), end), 0, "a hovered heading paints no menu button");
}

/// A list of the three rows that keeps its picks beside the current item and says Tab in a rename stops at every row,
/// with nothing picked, and the lead's moves it reports.
fn tab_rig() -> (Fixture, Events) {
    use craft_ui::contract::{RenameTab, SelectMode};
    let seen: Events = Rc::new(RefCell::new(Vec::new()));
    let held = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key).with_text(|key| std::borrow::Cow::Borrowed(NAMES[*key]));
        let list = List::new("Artboards").id(list_id()).rename(true).select(SelectMode::Multi).picks_beside_current(true);
        let out = list.rename_tab(|_| RenameTab::Rename).show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]));
        held.borrow_mut().extend(out.events);
    });
    fixture.room(Vec2::new(300.0, 200.0));
    fixture.settle();
    (fixture, seen)
}

/// The keys the lead moved to in `seen`, in order.
fn lead_moves(seen: &Events) -> Vec<usize> {
    seen.borrow()
        .iter()
        .filter_map(|event| match event {
            CollectionEvent::LeadMoved { key, .. } => Some(*key),
            _ => None,
        })
        .collect()
}

/// In a list that keeps its picks beside the current item, a click on a row while nothing is picked changes no pick and
/// moves only the current item. The Tab that was waiting to move it gives way to the click: the current item stays on the
/// row the user clicked, and no rename opens. Without the click, the Tab moves it.
#[trial]
fn a_tab_waiting_in_a_list_with_nothing_picked_gives_way_to_a_click_on_another_row() {
    use craft_ui::testing::focus::AccessActionKind;
    use craft_ui::testing::input::key_press;
    let (mut fixture, seen) = tab_rig();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    seen.borrow_mut().clear();
    fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    assert_eq!(lead_moves(&seen).last(), Some(&1), "without a click Tab moves the current item to the next row: {:?}", seen.borrow());

    let (mut fixture, seen) = tab_rig();
    request_rename(fixture.ctx(), list_id(), &0_usize);
    fixture.settle();
    let row = fixture.by_label(NAMES[2]).expect("the third row");
    seen.borrow_mut().clear();
    fixture.frame(vec![key_press(egui::Key::Tab, egui::Modifiers::NONE)]);
    fixture.access(AccessActionKind::Click, &row).settle();
    let opened = seen.borrow().iter().any(|event| matches!(event, CollectionEvent::Rename(EditEvent::Begin { .. })));
    assert_eq!(lead_moves(&seen).last(), Some(&2), "the current item stays on the clicked row: {:?}", seen.borrow());
    assert!(!opened, "the Tab opens no rename of the next row: {:?}", seen.borrow());
}

/// Whether a thin line as wide as `row` lies along its bottom edge.
fn ruled_under(shapes: &[egui::Shape], row: egui::Rect) -> bool {
    shapes.iter().any(|shape| {
        let line = shape.visual_bounding_rect();
        line.height() <= 2.0 && line.width() >= row.width() - 2.0 && (line.center().y - row.bottom()).abs() <= 2.0
    })
}

/// An app that rules every row gets a line between the rows of a list, so each one reads apart, and none under the
/// last. The layer form alone had lines before.
#[trial]
fn ruled_rows_draw_a_line_between_rows() {
    let (mut fixture, _) = rows_rig(Vec2::new(320.0, 200.0), |key| ListRow::new(NAMES[key]));
    fixture.root_value(craft_ui::list::RowRules::All);
    fixture.settle();
    let shapes = fixture.frame_shapes();
    for (at, name) in NAMES[..3].iter().enumerate() {
        let row = fixture.by_label(name).expect("the row is exposed").rect;
        assert_eq!(ruled_under(&shapes, row), at < 2, "a line between rows only, at {name}");
    }
}

/// The other collections of list rows rule between their rows too, with none under the last.
#[trial]
fn ruled_rows_of_a_table_and_the_other_lists_have_no_line_under_the_last() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::ColumnSpec;
    use craft_ui::list::{EventList, FindingsList, UndoList};
    use craft_ui::table::Table;
    type Build = fn(&mut egui::Ui);
    let collections: [(&str, Build); 4] = [
        ("table", |ui| {
            let keys = [0_usize, 1, 2];
            let columns = vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::fill(1.0))];
            let _ = Table::new("Files", columns)
                .show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, icx| ListRow::new(NAMES[*key]).cells(icx.cells()));
        }),
        ("event list", |ui| {
            let keys = [0_u64, 1, 2];
            let _ = EventList::new("Events").show_items(ui, &keyed(&keys, |key: &u64| *key), &mut |key, _| ListRow::new(NAMES[*key as usize]));
        }),
        ("findings list", |ui| {
            let keys = [0_u64, 1, 2];
            let _ = FindingsList::new("Findings").show_items(ui, &keyed(&keys, |key: &u64| *key), &mut |key, _| ListRow::new(NAMES[*key as usize]));
        }),
        ("undo list", |ui| {
            let keys = [0_usize, 1, 2];
            let _ = UndoList::new("Undo").show_items(ui, &keyed(&keys, |key: &usize| *key), &mut |key, _| ListRow::new(NAMES[*key]));
        }),
    ];
    for (collection, build) in collections {
        let mut fixture = Fixture::new(build);
        fixture.root_value(craft_ui::list::RowRules::All);
        fixture.room(Vec2::new(320.0, 200.0));
        fixture.settle();
        let shapes = fixture.frame_shapes();
        for (at, name) in NAMES[..3].iter().enumerate() {
            let row = fixture.by_label(name).expect("the row is exposed").rect;
            assert_eq!(ruled_under(&shapes, row), at < 2, "a line between rows only, in the {collection} at {name}");
        }
    }
}

/// A table's row takes no line from the sub-row that continues it.
#[trial]
fn ruled_rows_of_a_table_have_no_line_between_a_row_and_its_sub_row() {
    use craft_behavior::{ColumnKey, ColumnWidth, DisplayOrder, ItemSource};
    use craft_ui::contract::ColumnSpec;
    use craft_ui::table::Table;
    /// Three rows, the second a sub-row of the first.
    struct Continued;
    impl DisplayOrder<usize> for Continued {
        fn len(&self) -> usize {
            3
        }
        fn key(&self, at: usize) -> usize {
            at
        }
        fn index_of(&self, key: &usize) -> Option<usize> {
            Some(*key)
        }
    }
    impl ItemSource<usize> for Continued {
        fn sub_row(&self, at: usize) -> Option<usize> {
            (at == 1).then_some(0)
        }
    }
    let mut fixture = Fixture::new(|ui| {
        let columns = vec![ColumnSpec::new(ColumnKey::new("name"), "Name", ColumnWidth::fill(1.0))];
        let _ = Table::new("Files", columns).show_items(ui, &Continued, &mut |key, icx| ListRow::new(NAMES[*key]).cells(icx.cells()));
    });
    fixture.root_value(craft_ui::list::RowRules::All);
    fixture.room(Vec2::new(320.0, 200.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    for (at, name) in NAMES[..3].iter().enumerate() {
        let row = fixture.by_label(name).expect("the row is exposed").rect;
        assert_eq!(ruled_under(&shapes, row), at == 1, "no line into the sub-row nor under the last, at {name}");
    }
}

/// The options of a pick list take no line from an app that rules every row.
#[trial]
fn ruled_rows_leave_the_options_of_a_pick_list_unruled() {
    let mut fixture = Fixture::new(|ui| {
        let keys = [0_usize, 1, 2];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::options("Artboards").show_items(ui, &source, &mut |key, _| ListRow::new(NAMES[*key]).option());
    });
    fixture.root_value(craft_ui::list::RowRules::All);
    fixture.room(Vec2::new(320.0, 200.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    for name in &NAMES[..2] {
        let row = fixture.by_label(name).expect("the option is exposed").rect;
        assert!(!ruled_under(&shapes, row), "a line under the option {name}");
    }
}

/// A ruled row's line runs across a filled toggle cell too: the fill, which covers the cell's full height, paints
/// before the line, not over it.
#[trial]
fn a_ruled_rows_line_runs_over_a_filled_toggle_cell() {
    use craft_behavior::{ColumnKey, ColumnWidth};
    use craft_ui::contract::{ColumnSpec, ToggleColumn};
    use craft_ui::list::{ToggleCell, ToggleState};
    use craft_ui::style::DataColor;
    const CHECK: ColumnKey = ColumnKey::new("check");
    const NAME: ColumnKey = ColumnKey::new("name");
    let cell = Rc::new(RefCell::new(egui::Rect::NOTHING));
    let held = cell.clone();
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::toggle(CHECK, "", ToggleColumn::sweepable()), ColumnSpec::new(NAME, "", ColumnWidth::fill(1.0))];
        let keys = [0_usize, 1];
        let source = keyed(&keys, |key: &usize| *key);
        let _ = List::new("Rows").columns(columns).show_items(ui, &source, &mut |key, icx| {
            if *key == 0 {
                held.replace(icx.cell(&CHECK).unwrap_or(egui::Rect::NOTHING));
            }
            let fill = DataColor::new(egui::Color32::from_rgb(200, 60, 60));
            ListRow::new(NAMES[*key]).cells(icx.cells()).toggle(ToggleCell::check(CHECK, ToggleState::On, "{row}").fill(fill))
        });
    });
    fixture.root_value(craft_ui::list::RowRules::All);
    fixture.room(Vec2::new(320.0, 200.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let cell = *cell.borrow();
    let row = fixture.by_label(NAMES[0]).expect("the row is exposed").rect;
    let filled = shapes.iter().rposition(|shape| {
        let rect = shape.visual_bounding_rect();
        rect.height() >= cell.height() - 1.0 && (rect.center() - cell.center()).length() <= 1.0 && rect.width() >= cell.width() - 1.0
    });
    let ruled = shapes.iter().rposition(|shape| ruled_under(std::slice::from_ref(shape), row));
    let (Some(filled), Some(ruled)) = (filled, ruled) else { panic!("a fill {filled:?} and a line {ruled:?} under {cell:?}") };
    assert!(ruled > filled, "the line paints after the fill: line {ruled}, fill {filled}");
}
