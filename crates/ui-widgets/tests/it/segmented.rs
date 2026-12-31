//! `Segmented`'s layout: `SegmentedLayout::Row` keeps its segments on one row; `SegmentedLayout::Wrap` flows them onto
//! further lines, a control high and `space.gap.item` apart, inside the room it is offered; `SegmentedLayout::Fold`
//! folds into one button whose menu lists the entries. An optional row clears when its picked segment is picked again.

use craft_theme::Size;
use craft_ui::choice::{ChoiceWords, Segmented, SegmentedLayout, SegmentedLook};
use craft_ui::contract::tooltip::{DELAY, GRACE};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, Sizing};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Pos2, Rect, Vec2};

/// Equal shares can leave square buttons. The painted labels must still distinguish the choices,
/// even when their accessible names would pass on their own.
#[trial]
fn short_labels_fit_square_segments_of_a_filled_row() {
    let names = ["C", "C#", "D", "D#", "E"];
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(names).map(|(at, name)| Entry::new(at, name)).collect();
        let _ = Segmented::new("Key", Bind::given(0u8), &entries).look(SegmentedLook::Buttons).sizing(Sizing::FillWidth).show(ui);
    });
    fixture.density(Size::Compact).room(Vec2::new(154.0, 80.0)).settle();
    for name in names {
        let button = fixture.by_label(name).expect("a named segment");
        assert!(
            fixture.texts().iter().any(|run| run.text == name && !run.elided && button.rect.contains(run.rect.center())),
            "{name} should paint whole inside its button"
        );
    }
}

const NAMES: [&str; 5] = ["New", "Add", "Subtract", "Intersect", "Exclude"];

/// The room the trial offers: narrower than the five segments on one row.
const ROOM: f32 = 200.0;

/// The rects of the `Segmented` and of its segments in entry order, laid out by `layout` in a room `ROOM` wide, and
/// the item gap of the theme.
fn shown(layout: SegmentedLayout) -> (Rect, Vec<Rect>, f32) {
    let id = Id::unique("segmented layout");
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(NAMES).map(|(at, name)| Entry::new(at, name)).collect();
        let _ = Segmented::new("Combine", Bind::given(0_u8), &entries).layout(layout.clone()).id(id).show(ui);
    });
    fixture.room(Vec2::new(ROOM, 300.0)).settle();
    let row = fixture.node_of(id).expect("the segmented row's node").rect;
    let segments = NAMES.iter().map(|name| fixture.by_label(name).expect("a segment's node").rect).collect();
    let gap = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.space.gap.item);
    (row, segments, gap)
}

#[trial]
fn a_segmented_row_wraps_inside_its_room() {
    let (row, segments, _) = shown(SegmentedLayout::Row);
    let dump = format!("{row:?}: {segments:?}");
    assert!(segments.iter().all(|segment| (segment.top() - segments[0].top()).abs() < 0.5), "Row stays one row: {dump}");
    assert!(segments.iter().map(Rect::width).sum::<f32>() > ROOM, "premise: one row is wider than the room: {dump}");

    let (row, segments, gap) = shown(SegmentedLayout::Wrap);
    let dump = format!("{row:?}: {segments:?}");
    assert!(segments.iter().all(|segment| row.expand(0.5).contains_rect(*segment)), "every segment lies inside the row: {dump}");
    assert!(row.right() <= ROOM + 0.5, "the wrapped row stays inside its room: {dump}");
    for (at, a) in segments.iter().enumerate() {
        for b in &segments[at + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "no two segments overlap: {a:?}, {b:?} in {dump}");
        }
    }
    // The lines in reading order: entry order never steps back to an earlier line.
    let mut lines: Vec<Rect> = Vec::new();
    for segment in &segments {
        match lines.last_mut() {
            Some(line) if (segment.top() - line.top()).abs() < 0.5 => *line = line.union(*segment),
            Some(line) => {
                assert!(segment.top() > line.bottom(), "a later line lies below the one before: {dump}");
                lines.push(*segment);
            }
            None => lines.push(*segment),
        }
    }
    assert!(lines.len() > 1, "a room narrower than one row wraps the segments: {dump}");
    for pair in lines.windows(2) {
        let between = pair[1].top() - pair[0].bottom();
        assert!((between - gap).abs() < 0.5, "lines stand the item gap apart ({between} against {gap}): {dump}");
        assert!((pair[1].height() - pair[0].height()).abs() < 0.5, "every line is the control height: {dump}");
    }
    let last = lines.last().map_or(row.bottom(), Rect::bottom);
    assert!((row.bottom() - last).abs() < 0.5, "the measured height ends at the last line, as the parts lay it out: {dump}");
}

use craft_ui::contract::Role;
use std::cell::Cell;
use std::rc::Rc;

const MODES: [&str; 5] = ["New selection", "Add to selection", "Subtract", "Intersect", "Exclude overlap"];

/// In a room narrower than its segments' line, a segmented row wraps: every segment lies whole inside the room and
/// the row, none overlaps another, and the last one still picks.
#[trial]
fn a_segmented_row_in_a_narrow_room_wraps_without_cutting_a_segment() {
    let picked = Rc::new(Cell::new(0_u8));
    let held = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(MODES).map(|(at, mode)| Entry::new(at, mode)).collect();
        let mut value = held.get();
        Segmented::new("Combine", Bind::bound(&mut value), &entries).layout(SegmentedLayout::Wrap).show(ui);
        held.set(value);
    });
    let room = 200.0;
    fixture.room(Vec2::new(room, 300.0));
    fixture.settle();
    let row = fixture.by_role(Role::RADIO_GROUP).into_iter().next().expect("the segmented row").rect;
    let segments: Vec<_> = MODES.iter().map(|mode| fixture.by_label(mode).expect("a segment's node")).collect();
    for segment in &segments {
        assert!(segment.rect.right() <= room + 0.5, "a segment lies inside the room: {:?} in {room}", segment.rect);
        assert!(row.expand(0.5).contains_rect(segment.rect), "a segment lies inside its row: {:?} in {row:?}", segment.rect);
    }
    for (at, one) in segments.iter().enumerate() {
        for other in &segments[at + 1..] {
            assert!(!one.rect.shrink(0.5).intersects(other.rect.shrink(0.5)), "segments do not overlap: {:?} and {:?}", one.rect, other.rect);
        }
    }
    let last = *segments.last().expect("the last segment");
    assert!(last.rect.top() > segments[0].rect.top(), "the row wraps to a second line");
    fixture.click(&last).settle();
    assert_eq!(usize::from(picked.get()), MODES.len() - 1, "the wrapped last segment picks");
}

use craft_behavior::{IconId, Mixed, PartKey};
use craft_ui::testing::Target;
use egui::Shape;

const SIZES: [&str; 3] = ["Small", "Medium", "Large"];

/// The sizes of the optional trials, each picking `Some` of its place.
fn optional_sizes() -> Vec<Entry<Option<u8>>> {
    (0..).zip(SIZES).map(|(at, name)| Entry::new(Some(at), name)).collect()
}

/// A fixture showing an optional row over `picked`, laid out by `layout`, named "Size", with the id `id`.
fn optional_row(picked: &Rc<Cell<Option<u8>>>, entries: fn() -> Vec<Entry<Option<u8>>>, layout: SegmentedLayout, id: Id) -> Fixture {
    let held = Rc::clone(picked);
    Fixture::new(move |ui| {
        let entries = entries();
        let mut value = held.get();
        let _ = Segmented::optional("Size", Bind::bound(&mut value), &entries).layout(layout.clone()).id(id).show(ui);
        held.set(value);
    })
}

/// Picking the picked segment of an optional row writes `None`; picking another writes its value.
#[trial]
fn an_optional_row_clears_when_the_picked_segment_is_picked_again() {
    let picked = Rc::new(Cell::new(Some(1_u8)));
    let mut fixture = optional_row(&picked, optional_sizes, SegmentedLayout::Wrap, Id::unique("optional segmented"));
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    let segment = |fixture: &Fixture, name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("the {name} segment"));
    let large = segment(&fixture, "Large");
    fixture.click(&large).settle();
    assert_eq!(picked.get(), Some(2), "picking another segment writes its value");
    // Apart in time, so the second click on the segment is no double click.
    fixture.advance(1.0);
    fixture.click(&large).settle();
    assert_eq!(picked.get(), None, "picking the picked segment again picks none");
    let medium = segment(&fixture, "Medium");
    fixture.click(&medium).settle();
    assert_eq!(picked.get(), Some(1), "a cleared row picks again");
}

/// How many circles `shapes` paint with their centre in `rect`: the marker dot is one.
fn dots_in(shapes: &[Shape], rect: Rect) -> usize {
    shapes
        .iter()
        .map(|shape| match shape {
            Shape::Circle(circle) => usize::from(rect.contains(circle.center)),
            Shape::Vec(inner) => dots_in(inner, rect),
            _ => 0,
        })
        .sum()
}

/// The reason the folded trial's last size is disabled.
const TOO_LARGE: &str = "Too large for this layer";

/// The folded trial's sizes: the last one disabled with a reason.
fn sizes_one_disabled() -> Vec<Entry<Option<u8>>> {
    let mut entries = optional_sizes();
    if let Some(last) = entries.pop() {
        entries.push(last.disabled_reason(TOO_LARGE));
    }
    entries
}

/// A `Fold` row in a room narrower than its line is one button, marked while a value is picked; its menu lists the
/// entries, the held one checked and a disabled one with its reason, and an optional row's "Show all" picks none. In
/// a room that holds the line, the row unfolds into its segments.
#[trial]
fn a_folded_row_opens_its_entries_and_show_all_clears() {
    const NARROW: f32 = 100.0;
    let id = Id::unique("folded segmented");
    let picked = Rc::new(Cell::new(Some(1_u8)));
    let mut fixture = optional_row(&picked, sizes_one_disabled, SegmentedLayout::fold(IconId::new("funnel")), id);
    fixture.room(Vec2::new(NARROW, 300.0)).settle();
    let fold = |fixture: &Fixture| fixture.part(id, PartKey::new("fold"));
    let button: Target = fold(&fixture).expect("a room narrower than the line folds the row into one button");
    assert!(fixture.by_role(Role::RADIO_BUTTON).is_empty(), "a folded row shows no segment");
    let row = fixture.node_of(id).expect("the row's node").rect;
    assert!(row.right() <= NARROW + 0.5, "the folded row fits its room: {row:?}");
    assert!(dots_in(&fixture.frame_shapes(), button.rect) > 0, "the button carries the marker while a value is picked");

    fixture.click(&button).settle();
    let rows = fixture.by_role(Role::MENU_ITEM_RADIO);
    assert!(rows.len() > SIZES.len(), "the menu lists every entry and then \"Show all\": {} rows", rows.len());
    let tree = fixture.tree();
    let row_of = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("the menu's {name} row")).node;
    assert_eq!(tree.toggled_of(row_of("Medium")), Some(Mixed::Same(true)), "the held entry's row is checked");
    assert_ne!(tree.toggled_of(row_of("Small")), Some(Mixed::Same(true)), "another entry's row is not");
    assert!(tree.is_disabled_key(row_of("Large")), "a disabled entry's row is disabled");
    assert_eq!(tree.description_of(row_of("Large")), Some(TOO_LARGE), "and tells why");
    let words = ChoiceWords::default();
    let show_all = fixture.by_label(words.show_all.as_str()).expect("an optional row's menu ends with \"Show all\"");
    fixture.click(&show_all).settle();
    assert_eq!(picked.get(), None, "\"Show all\" picks none");
    let button = fold(&fixture).expect("the row stays folded");
    assert_eq!(dots_in(&fixture.frame_shapes(), button.rect), 0, "with none picked the button has no marker");

    fixture.room(Vec2::new(600.0, 300.0)).settle();
    assert!(fold(&fixture).is_none(), "a room that holds the line unfolds the row");
    assert_eq!(fixture.by_role(Role::RADIO_BUTTON).len(), SIZES.len(), "the unfolded row shows a segment per entry");
}

/// A fixture showing a `Fold` row over `picked` with the id `id`: the sizes, then, when `menu_only` names one, an
/// entry of that label that only the folded menu shows.
fn fold_row(picked: &Rc<Cell<u8>>, menu_only: Option<&'static str>, id: Id) -> Fixture {
    let held = Rc::clone(picked);
    Fixture::new(move |ui| {
        let mut entries: Vec<Entry<u8>> = (0..).zip(SIZES).map(|(at, name)| Entry::new(at, name)).collect();
        if let Some(name) = menu_only {
            entries.push(Entry::new(SIZES.len() as u8, name).menu_only(true));
        }
        let mut value = held.get();
        let _ = Segmented::new("Size", Bind::bound(&mut value), &entries).layout(SegmentedLayout::fold(IconId::new("funnel"))).id(id).show(ui);
        held.set(value);
    })
}

/// A menu-only entry is no segment of an unfolded `Fold` row and takes no room on its line; the folded row's menu
/// lists it with the other entries, and the keyboard reaches and picks it there.
#[trial]
fn a_menu_only_entry_shows_only_in_the_folded_menu() {
    use egui::{Key, Modifiers};
    const ONLY: &str = "Huge";
    const WIDE: Vec2 = Vec2::new(600.0, 300.0);
    let id = Id::unique("menu-only segmented");
    let picked = Rc::new(Cell::new(0_u8));
    let mut fixture = fold_row(&picked, Some(ONLY), id);
    fixture.room(WIDE).settle();
    assert!(fixture.part(id, PartKey::new("fold")).is_none(), "a wide room unfolds the row");
    assert_eq!(fixture.by_role(Role::RADIO_BUTTON).len(), SIZES.len(), "the unfolded row shows every entry but the menu-only one");
    assert!(fixture.by_label(ONLY).is_none(), "the menu-only entry is no segment");
    let width = fixture.node_of(id).expect("the row's node").rect.width();
    let plain_id = Id::unique("plain segmented");
    let mut plain = fold_row(&Rc::new(Cell::new(0_u8)), None, plain_id);
    plain.room(WIDE).settle();
    let plain_width = plain.node_of(plain_id).expect("the plain row's node").rect.width();
    assert!((width - plain_width).abs() < 0.5, "the menu-only entry takes no room on the line: {width} vs {plain_width}");

    fixture.room(Vec2::new(plain_width / 2.0, 300.0)).settle();
    assert!(fixture.part(id, PartKey::new("fold")).is_some(), "a room narrower than the segments' line folds the row");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(fixture.by_role(Role::MENU_ITEM_RADIO).len() > SIZES.len(), "the folded menu lists every entry, the menu-only one too");
    assert!(fixture.by_label(ONLY).is_some(), "the menu lists the menu-only entry");
    fixture.key(Key::End, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(usize::from(picked.get()), SIZES.len(), "the keyboard reaches the menu-only entry in the menu and picks it");
}

/// An icon-only segment is a square the control height, as an icon button is, and a strip whose segments are all
/// icon-only packs them the tight gap apart, as a row of icon buttons does: a `Fold` strip of eight icons stays unfolded
/// in a room of its squares and the tight gaps between them, where padded segments or item gaps would fold it. A strip
/// of words keeps the item gap between its segments.
#[trial]
fn icon_segments_are_square_so_a_strip_of_them_fits_its_squares_and_gaps() {
    const ICONS: u8 = 8;
    let id = Id::unique("icon segmented");
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..ICONS).map(|at| Entry::new(at, format!("Type {at}")).icon(IconId::new("funnel"))).collect();
        let _ = Segmented::new("Type", Bind::given(0_u8), &entries).layout(SegmentedLayout::fold(IconId::new("funnel"))).id(id).show(ui);
    });
    let (side, tight, item) =
        craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| (cx.control().height, cx.tokens.space.gap.tight, cx.tokens.space.gap.item));
    assert!(tight < item - 0.5, "premise: the tight gap is narrower than the item gap ({tight} against {item})");
    let count = f32::from(ICONS);
    let room = count * side + (count - 1.0) * tight + 1.0;
    fixture.room(Vec2::new(room, 300.0)).settle();
    assert!(fixture.part(id, PartKey::new("fold")).is_none(), "a room of the squares and their tight gaps holds the strip: room {room}");
    let mut segments: Vec<Rect> = fixture.by_role(Role::RADIO_BUTTON).iter().map(|segment| segment.rect).collect();
    assert_eq!(segments.len(), usize::from(ICONS), "the unfolded strip shows a segment per entry");
    for rect in &segments {
        assert!((rect.width() - rect.height()).abs() < 0.5, "an icon-only segment is square: {rect:?}");
        assert!((rect.height() - side).abs() < 0.5, "at the control height {side}: {rect:?}");
    }
    segments.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    for pair in segments.windows(2) {
        let between = pair[1].min.x - pair[0].max.x;
        assert!(between > -0.5 && between < item - 0.5, "icon segments stand closer than the item gap ({between} against {item}): {segments:?}");
    }

    let (row, words, item) = shown(SegmentedLayout::Wrap);
    let neighbours: Vec<&[Rect]> = words.windows(2).filter(|pair| (pair[0].top() - pair[1].top()).abs() < 0.5).collect();
    assert!(!neighbours.is_empty(), "premise: two word segments share a line: {row:?}: {words:?}");
    for pair in neighbours {
        let between = pair[1].min.x - pair[0].max.x;
        assert!(between > tight + 0.5, "word segments stand wider apart than icon segments ({between} against {tight}): {row:?}: {words:?}");
        assert!((between - item).abs() < 0.5, "word segments keep the item gap ({between} against {item}): {row:?}: {words:?}");
    }
}

/// Each segment exposes its own help through pointer hover and the accessibility tree.
#[trial]
fn text_segments_show_and_announce_their_own_descriptions() {
    const FIRST: &str = "Apply to the first region";
    const SECOND: &str = "Apply to the second region";
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0_u8, "First").description(FIRST), Entry::new(1, "Second").description(SECOND), Entry::new(2, "Third")];
        let mut value = 0;
        Segmented::new("Region", Bind::bound(&mut value), &entries).show(ui);
    });
    fixture.settle();
    for (label, expected) in [("First", Some(FIRST)), ("Second", Some(SECOND)), ("Third", None)] {
        let target = fixture.by_label(label).expect("the segment keeps its label");
        assert_eq!(fixture.tree().description_of(target.node), expected);
        fixture.frame(vec![pointer::moved(target.rect.center())]);
        fixture.advance(DELAY).settle();
        for text in [FIRST, SECOND] {
            assert_eq!(fixture.texts().iter().any(|run| run.text == text), expected == Some(text), "hovering {label}");
        }
    }
}

/// The texts of the two described segments of `described`.
const OUTER: &str = "Fill the outer region";
const INNER: &str = "Fill the inner region";

/// Two segments with a tooltip each, the pointer resting on the first past the delay. Returns the middle of the second.
fn described() -> (Fixture, Pos2) {
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0_u8, "Outer").description(OUTER), Entry::new(1, "Inner").description(INNER)];
        let _ = Segmented::new("Region", Bind::given(0_u8), &entries).show(ui);
    });
    fixture.settle();
    let middle = |fixture: &Fixture, label| fixture.by_label(label).expect("a named segment").rect.center();
    let (outer, inner) = (middle(&fixture, "Outer"), middle(&fixture, "Inner"));
    fixture.frame(vec![pointer::moved(outer)]);
    fixture.advance(DELAY).settle();
    assert_eq!(tips(&fixture), [OUTER], "premise: a rest shows the first segment's tooltip");
    (fixture, inner)
}

/// The tooltips of `described` that show.
fn tips(fixture: &Fixture) -> Vec<&str> {
    fixture.texts().iter().map(|run| run.text.as_str()).filter(|text| [OUTER, INNER].contains(text)).collect()
}

/// The pointer that goes from a segment whose tooltip shows to the next one, straight or past the strip's edge, gets the
/// next one's tooltip at once. That tooltip stays while the pointer rests, also between the end of the grace and the end
/// of its own delay.
#[trial]
fn a_segments_tooltip_takes_the_place_of_its_neighbors_and_stays() {
    for past_the_edge in [false, true] {
        let (mut fixture, inner) = described();
        if past_the_edge {
            fixture.frame(vec![pointer::moved(inner + Vec2::new(0.0, 200.0))]);
            assert!(tips(&fixture).is_empty(), "the tooltip goes with the pointer");
        }
        fixture.frame(vec![pointer::moved(inner)]);
        assert_eq!(tips(&fixture), [INNER], "the next tooltip shows at once, past the edge {past_the_edge}");
        fixture.advance((GRACE + DELAY) / 2.0).idle(1);
        assert_eq!(tips(&fixture), [INNER], "it stays when the grace ends, past the edge {past_the_edge}");
        fixture.advance(DELAY).idle(1);
        assert_eq!(tips(&fixture), [INNER], "it stays past its own delay, past the edge {past_the_edge}");
    }
}

/// A press on the segment the pointer has just reached hides the tooltips: the first segment's does not fade out with
/// the text of the pressed one.
#[trial]
fn a_segments_tooltip_does_not_fade_out_with_its_neighbors_text() {
    let (mut fixture, inner) = described();
    fixture.frame(vec![pointer::moved(inner), pointer::press(inner)]);
    assert!(tips(&fixture).is_empty(), "no tooltip shows with the press: {:?}", tips(&fixture));
}

/// The accessible name and rect of the "Add" segment of a strip whose "Add" entry is `marked` or not.
fn add_segment(marked: bool) -> (Option<Rect>, Option<Rect>) {
    let mut fixture = Fixture::new(move |ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(&NAMES[..3]).map(|(at, name)| Entry::new(at, *name).marked(marked && at == 1)).collect();
        let _ = Segmented::new("Combine", Bind::given(0_u8), &entries).layout(SegmentedLayout::Row).show(ui);
    });
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    (fixture.by_label("Add").map(|node| node.rect), fixture.by_label("Add, modified").map(|node| node.rect))
}

/// A marked entry's segment says ", modified" after its name and is at least as wide as the same segment unmarked,
/// which keeps its plain name.
#[trial]
fn a_marked_segment_names_itself_modified_and_is_no_narrower() {
    let (plain, plain_modified) = add_segment(false);
    let (marked_plain, marked) = add_segment(true);
    let plain = plain.expect("the unmarked segment is named by its label alone");
    assert!(plain_modified.is_none(), "an unmarked segment has no modified suffix");
    let marked = marked.expect("the marked segment's name ends with \", modified\"");
    assert!(marked_plain.is_none(), "the marked segment is not named by its label alone");
    assert!(marked.width() >= plain.width() - 0.5, "the marked segment is no narrower: {marked:?} against {plain:?}");
}

use craft_theme::{Contrast, Mode, Rgba, ThemeId, contrast_ratio, non_text_contrast_min};
use craft_ui::buttons::{ActiveLook, TextToggleLook};
use craft_ui::runtime::env::with_env;
use craft_ui::style::{SurfaceEdge, SurfaceKind};
use egui::Color32;

/// The colours of the visible outlines `shapes` paint inside `within`.
fn outlines_in(shapes: &[Shape], within: Rect) -> Vec<Color32> {
    shapes
        .iter()
        .flat_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && within.expand(1.0).contains_rect(rect.rect) => {
                vec![rect.stroke.color]
            }
            Shape::Vec(inner) => outlines_in(inner, within),
            _ => Vec::new(),
        })
        .collect()
}

/// What a row whose first segment is picked paints: the outlines of the picked and of the other segment, and the
/// theme's colours to tell them by.
struct Edges {
    picked: Vec<Color32>,
    other: Vec<Color32>,
    accent: Color32,
    control: Color32,
    panel: Color32,
    disabled: Color32,
    /// Whether the picked segment has a bevel, and whether every outline of it is painted after that bevel.
    bevel: Option<bool>,
}

/// Whether the outlines `shapes` paint inside `within` all come after the bevel they paint around it; `None` without a
/// bevel. A bevel is a mesh that runs along the edge.
fn outlined_over_bevel(shapes: &[Shape], within: Rect) -> Option<bool> {
    let around = |bounds: Rect| within.expand(1.0).contains_rect(bounds) && bounds.contains(within.center());
    let bevel = shapes.iter().rposition(|shape| matches!(shape, Shape::Mesh(mesh) if around(mesh.calc_bounds())))?;
    Some(outlines_in(&shapes[..bevel], within).is_empty())
}

/// A row of text segments, or of icon segments with `icons`, with the first one picked, where the place's look is `look`
/// and the labelled toggles' own is `own`.
fn picked_row(look: ActiveLook, own: Option<ActiveLook>, icons: bool) -> Fixture {
    row(look, own, icons, true)
}

/// A [`picked_row`] that is `enabled` or not.
fn row(look: ActiveLook, own: Option<ActiveLook>, icons: bool, enabled: bool) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(look);
                if let Some(own) = own {
                    overrides.values.set(TextToggleLook::new(own));
                }
            },
            |ui| {
                let mut entries = [Entry::new(0_u8, "Bold"), Entry::new(1, "Italic")];
                if icons {
                    entries = [Entry::new(0, "Bold").icon(IconId::new("text_bold")), Entry::new(1, "Italic").icon(IconId::new("text_italic"))];
                }
                let _ = Segmented::new("Style", Bind::given(0_u8), &entries).enabled(enabled).show(ui);
            },
        );
    });
    fixture.room(Vec2::new(300.0, 100.0));
    fixture
}

/// The edges `fixture`, a [`picked_row`], paints in `mode` and `contrast`.
fn edges(mut fixture: Fixture, mode: Mode, contrast: Contrast) -> Edges {
    fixture.theme(mode, contrast).settle();
    let rect_of = |name: &str| fixture.by_label(name).expect("a segment's node").rect;
    let (picked, other) = (rect_of("Bold"), rect_of("Italic"));
    let shapes = fixture.frame_shapes();
    let (accent, control, panel) = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| {
        let colors = &cx.tokens.color;
        (cx.color(colors.accent.border).egui(), cx.color(colors.line.control_edge).egui(), cx.color(colors.surface.panel).egui())
    });
    assert_ne!(accent, control, "premise: the theme's two edges differ");
    let disabled = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.color(cx.tokens.color.text.disabled).egui());
    let bevel = outlined_over_bevel(&shapes, picked);
    Edges { picked: outlines_in(&shapes, picked), other: outlines_in(&shapes, other), accent, control, panel, disabled, bevel }
}

/// At high contrast a picked segment in the accent look, with a word or an icon, has the accent edge, which stands out
/// from the panel. The other segment has no edge.
#[trial]
fn a_picked_segment_has_the_accent_edge_at_high_contrast() {
    for (icons, mode) in [(false, Mode::Light), (true, Mode::Dark)] {
        let edges = edges(picked_row(ActiveLook::Accent, None, icons), mode, Contrast::High);
        assert_eq!(edges.picked, [edges.accent], "icons {icons}, {mode:?}");
        let ratio = contrast_ratio(Rgba::from(edges.picked[0]), Rgba::from(edges.panel));
        assert!(ratio >= non_text_contrast_min(Contrast::High), "icons {icons}, {mode:?}: the edge stands out at {ratio:.2}:1");
        assert!(edges.other.is_empty(), "icons {icons}, {mode:?}: the other segment has no edge: {:?}", edges.other);
    }
}

/// In a theme whose raised controls have a bevel, the accent edge is drawn over the bevel at high contrast. At standard
/// contrast no line is drawn over the bevel, and in a disabled row the line is in the disabled ink.
#[trial]
fn a_picked_segment_has_the_accent_edge_over_a_bevel_at_high_contrast() {
    let classic = |enabled: bool| {
        let mut fixture = row(ActiveLook::Accent, None, false, enabled);
        fixture.theme_id(ThemeId::parse("craft.classic").expect("a theme id")).theme(Mode::Light, Contrast::High).settle();
        let raised = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.surface(SurfaceKind::Raised).edge);
        assert!(matches!(raised, SurfaceEdge::Bevel { .. }), "premise: a raised control has a bevel: {raised:?}");
        fixture
    };
    let high = edges(classic(true), Mode::Light, Contrast::High);
    assert_eq!(high.picked, [high.accent], "high contrast");
    assert_eq!(high.bevel, Some(true), "the bevel is painted, and the accent edge after it");
    let standard = edges(classic(true), Mode::Light, Contrast::Standard);
    assert!(standard.picked.is_empty(), "standard contrast: {:?}", standard.picked);
    assert!(standard.bevel.is_some(), "the bevel is painted at standard contrast");
    let disabled = edges(classic(false), Mode::Light, Contrast::High);
    assert_eq!(disabled.picked, [disabled.disabled], "a disabled row has the line in the disabled ink, not the accent's");
    assert_eq!(disabled.bevel, None, "the broken outline of a disabled row takes the bevel's place at high contrast");
    let standard = edges(classic(false), Mode::Light, Contrast::Standard);
    assert!(standard.bevel.is_some(), "the bevel is painted in a disabled row at standard contrast");
}

/// A picked segment keeps the control edge at standard contrast, and at high contrast in a look other than the accent's.
/// A text segment goes by the labelled toggles' own look where the app names one.
#[trial]
fn only_the_accent_look_at_high_contrast_changes_a_picked_segments_edge() {
    let standard = edges(picked_row(ActiveLook::Accent, None, false), Mode::Dark, Contrast::Standard);
    assert_eq!(standard.picked, [standard.control], "standard contrast");
    let pressed = edges(picked_row(ActiveLook::Pressed, None, false), Mode::Dark, Contrast::High);
    assert_eq!(pressed.picked, [pressed.control], "the pressed look");
    let own_accent = edges(picked_row(ActiveLook::Pressed, Some(ActiveLook::Accent), false), Mode::Dark, Contrast::High);
    assert_eq!(own_accent.picked, [own_accent.accent], "a text segment whose own look is the accent's");
    let own_pressed = edges(picked_row(ActiveLook::Accent, Some(ActiveLook::Pressed), false), Mode::Dark, Contrast::High);
    assert_eq!(own_pressed.picked, [own_pressed.control], "a text segment whose own look is the pressed one");
}

/// A framed strip's segments touch, so one line can go round them all; an unframed one keeps the item gap.
#[trial]
fn a_framed_strips_segments_touch() {
    for framed in [false, true] {
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0_u8, "One"), Entry::new(1_u8, "Two")];
            let strip = Segmented::new("Pick", Bind::given(0_u8), &entries);
            let _ = if framed { strip.framed() } else { strip }.show(ui);
        });
        fixture.room(Vec2::new(300.0, 80.0)).settle();
        let rect = |name: &str| fixture.by_label(name).expect("a segment").rect;
        let apart = rect("Two").left() - rect("One").right();
        assert_eq!(apart < 0.5, framed, "framed {framed}: {apart} apart");
    }
}

/// The solid outlines among `shapes`.
fn solid_outlines(shapes: &[egui::Shape]) -> Vec<Rect> {
    shapes
        .iter()
        .flat_map(|shape| match shape {
            egui::Shape::Vec(inner) => solid_outlines(inner),
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 => vec![rect.rect],
            _ => Vec::new(),
        })
        .collect()
}

/// A framed strip that wraps has a line round each of its rows, none round the room beside a shorter one.
#[trial]
fn a_wrapped_framed_strip_outlines_each_row() {
    let mut fixture = Fixture::new(|ui| {
        let entries: Vec<Entry<u8>> = (0..).zip(NAMES).map(|(at, name)| Entry::new(at, name)).collect();
        let _ = Segmented::new("Mode", Bind::given(0u8), &entries).framed().show(ui);
    });
    fixture.room(Vec2::new(ROOM, 200.0)).settle();
    let rects: Vec<Rect> = NAMES.iter().map(|name| fixture.by_label(name).expect("a segment").rect).collect();
    let (first, last) = (rects[0], rects[rects.len() - 1]);
    let right = rects.iter().map(|rect| rect.right()).fold(0.0, f32::max);
    assert!(last.top() > first.top() && last.right() < right - 4.0, "premise: it wraps and the last row is the shorter: {rects:?}");
    let beside = Pos2::new(right - 2.0, last.center().y);
    let outlines = solid_outlines(&fixture.frame_shapes());
    assert!(!outlines.iter().any(|line| line.contains(beside)), "{beside:?} is inside a line: {outlines:?}");
}

/// At high contrast the line of a disabled framed strip is broken, as the edges of disabled controls are.
#[trial]
fn a_disabled_framed_strip_has_no_solid_line_at_high_contrast() {
    let mut fixture = Fixture::new(|ui| {
        let entries = [Entry::new(0_u8, "One"), Entry::new(1_u8, "Two")];
        let _ = Segmented::new("Pick", Bind::given(0_u8), &entries).framed().enabled(false).show(ui);
    });
    fixture.room(Vec2::new(300.0, 80.0)).theme(craft_theme::Mode::Dark, craft_theme::Contrast::High).settle();
    let rect = |name: &str| fixture.by_label(name).expect("a segment").rect;
    let whole = rect("One").union(rect("Two")).shrink(1.0);
    let outlines = solid_outlines(&fixture.frame_shapes());
    assert!(!outlines.iter().any(|line| line.contains_rect(whole)), "a solid line goes round the strip: {outlines:?}");
}
