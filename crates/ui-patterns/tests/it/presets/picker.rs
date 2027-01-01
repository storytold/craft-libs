//! `PresetPicker`: the popover hangs under its field at its grid's width; a click on a preset in it picks it and
//! closes; Escape closes and keeps the value; inside a popover, the picker's own popover nests in the parent, which
//! stays open through the pick.

use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, FormControls, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::list::{ThumbAspect, ThumbPoints, ThumbSize};
use craft_ui::patterns::presets::{
    PickerField, PresetEvent, PresetFns, PresetListStyle, PresetPicker, PresetRow, PresetSource, PresetState, PresetView,
};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::FacePaint;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, last_pass_runs, trial};
use egui::{Event, Key, Modifiers, PointerButton, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CORAL: u32 = 12;
const TEAL: u32 = 21;

struct Host {
    value: Option<u32>,
    state: PresetState<u32>,
    picked: Vec<u32>,
    open: bool,
}

/// `row` with a blank square picture: presets with pictures open as a grid.
fn pictured(row: PresetRow<u32>) -> PresetRow<u32> {
    let key = u64::from(row.key);
    row.preview_face(ThumbAspect::SQUARE, FacePaint::new(key, |_, _| {}))
}

#[trial]
fn a_click_picks_and_closes_and_escape_closes_keeping_the_value() {
    let host = Rc::new(RefCell::new(Host { value: Some(CORAL), state: PresetState::new(), picked: Vec::new(), open: false }));
    let shown = Rc::clone(&host);
    // A library longer than a row of the grid, so the room would hold every tile on one line.
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| {
            let mut rows = vec![PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)];
            rows.extend((100..130).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)));
            rows.into_iter().map(pictured).collect()
        }),
    );
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { value, state, picked, open } = &mut *host;
        let out = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).show(ui);
        picked.extend(out.picked);
        *open = out.open;
    });
    let room = Vec2::new(1200.0, 800.0);
    fixture.room(room);
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");

    fixture.click(&field);
    fixture.idle(3);
    assert!(fixture.by_label("Teal").is_some(), "the field opens the popover with the presets");
    let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the popover shows");
    assert!(popover.width() < room.x / 2.0, "the popover takes its grid's width, not the room's: {popover:?}");
    assert!(popover.width() >= field.rect.width(), "and is at least as wide as its field: {popover:?} {:?}", field.rect);
    assert!(popover.top() >= field.rect.bottom() && (popover.left() - field.rect.left()).abs() < 1.0, "it hangs under its field: {popover:?}");
    let last = fixture.by_label("Preset 129").expect("the last preset shows").rect;
    assert!(popover.contains_rect(last), "the popover is as tall as its grid's rows at that width: {popover:?} {last:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().value, Some(CORAL), "Escape keeps the value");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "and closes the popover");
    assert!(!host.borrow().open, "the picker reports it closed");

    fixture.click(&field);
    fixture.idle(3);
    let teal = fixture.by_label("Teal").expect("the popover lists the presets");
    fixture.click(&teal);
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!((host.value, host.picked.as_slice()), (Some(TEAL), &[TEAL][..]), "the click picks");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "and closes the popover");
}

/// A field's popover is the field's dropdown: a list of presets far taller than the window stops at the dropdown's share
/// of it, as a select's list does, and scrolls the rest, instead of running down to the window's edge.
#[trial]
fn a_long_list_of_presets_stops_at_a_dropdowns_share_of_the_window() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| (100..180).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)).collect()));
    let mut state = PresetState::<u32>::new();
    let mut value = Some(100u32);
    let mut fixture = Fixture::new(move |ui| {
        let _ = PresetPicker::new("Preset", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).view(PresetView::List).show(ui);
    });
    let room = Vec2::new(1200.0, 800.0);
    fixture.room(room).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field);
    fixture.idle(3);
    let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the popover shows");
    let first = fixture.by_label("Preset 100").expect("the first preset shows").rect;
    assert!(popover.contains_rect(first), "the popover lists the presets from the first: {popover:?} {first:?}");
    assert!(popover.height() < room.y / 2.0, "the popover stops at a dropdown's share of the window: {popover:?} in {room:?}");
    let last = fixture.by_label("Preset 179").map(|last| last.rect);
    assert!(last.is_none_or(|last| !popover.contains_rect(last)), "the rest scroll, out of view: {last:?} past {popover:?}");
}

/// A picker whose presets have no pictures opens a list of their names, one under the other, whatever its view: a
/// grid of them would be blank tiles. Presets with pictures keep the grid, which shows no names.
#[trial]
fn presets_without_pictures_open_as_a_list_of_names() {
    for with_pictures in [false, true] {
        let rows = PresetSource::new(
            with_pictures,
            PresetFns::new(|with_pictures: &bool, _| {
                let rows = [PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)];
                rows.into_iter().map(|row| if *with_pictures { pictured(row) } else { row }).collect()
            }),
        );
        let mut value = None;
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let _ = PresetPicker::new("Swatch", Bind::bound(&mut value), &rows, Bind::bound(&mut state))
                .field(PickerField::Name)
                .view(PresetView::Grid)
                .show(ui);
        });
        fixture.room(Vec2::new(480.0, 320.0)).settle();
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
        fixture.click(&field);
        fixture.idle(3);
        assert!(fixture.by_label("Teal").is_some(), "the popover holds the presets (pictures: {with_pictures})");
        let painted = |name: &str| fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect);
        if with_pictures {
            assert!(painted("Teal").is_none(), "a grid of pictures shows no names under them");
            continue;
        }
        let coral = painted("Coral").expect("the list shows Coral's name");
        let teal = painted("Teal").expect("the list shows Teal's name");
        assert!(teal.top() >= coral.bottom(), "the names are rows, one under the other: {coral:?} {teal:?}");
        assert!((teal.left() - coral.left()).abs() < 1.0, "and start at the same edge: {coral:?} {teal:?}");
        let teal = fixture.by_label("Teal").expect("the row is named");
        fixture.click(&teal);
        fixture.idle(3);
        assert!(fixture.by_role(Role::DIALOG).is_empty(), "a click on a name picks it and closes the popover");
    }
}

/// The previews a fresh picker paints when its popover opens under `style` (`None` keeps the default), after a click on
/// Teal, a row without a picture, has picked it and closed the popover. Each call builds its own fixture, so no preview
/// painted by an earlier popover can stand in for this one's.
fn previews_painted_opening_with(style: Option<PresetListStyle>) -> usize {
    let value = Rc::new(Cell::new(Some(CORAL)));
    let shown_value = Rc::clone(&value);
    let paints = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&paints);
    let thumbnail = FacePaint::new(17, move |_, _| {
        counted.fetch_add(1, Ordering::Relaxed);
    });
    let rows = PresetSource::new(
        thumbnail,
        PresetFns::new(|thumbnail, _| {
            vec![PresetRow::item(CORAL, "Coral", 0).preview_face(ThumbAspect::SQUARE, thumbnail.clone()), PresetRow::item(TEAL, "Teal", 0)]
        }),
    );
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut picked = shown_value.get();
        {
            let mut picker =
                PresetPicker::new("Swatch", Bind::bound(&mut picked), &rows, Bind::bound(&mut state)).field(PickerField::Name).view(PresetView::List);
            if let Some(style) = style {
                picker = picker.list_style(style);
            }
            let _ = picker.reborrowed().show(ui);
        }
        shown_value.set(picked);
    });
    fixture.room(Vec2::new(480.0, 320.0)).settle();
    let field = fixture.by_label("Swatch").expect("the field shows");
    // Only the open popover's paints count, not the closed field's.
    paints.store(0, Ordering::Relaxed);
    fixture.click(&field).settle();
    let painted = paints.load(Ordering::Relaxed);
    let teal = fixture.by_label("Teal").unwrap_or_else(|| panic!("{style:?}: the popover lists a selectable Teal row"));
    fixture.click(&teal).settle();
    assert_eq!(value.get(), Some(TEAL), "{style:?}: the click on the row picks Teal");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "{style:?}: selection closes the popover");
    painted
}

#[trial]
fn the_picker_applies_list_style_without_changing_selection() {
    // The same rig with styles that keep previews paints them, so a text-only popover that painted none did suppress them.
    for style in [None, Some(PresetListStyle::ThumbnailRows(34))] {
        assert!(previews_painted_opening_with(style) > 0, "{style:?}: a fresh popover paints previews");
    }
    assert_eq!(previews_painted_opening_with(Some(PresetListStyle::TextOnly)), 0, "a fresh text-only popover paints no previews");
}

#[trial]
fn a_picker_in_a_popover_opens_and_picks_with_the_popover_kept_open() {
    let (parent, value) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(Some(1u32))));
    let (parent_seen, value_seen) = (parent.clone(), value.clone());
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(1u32, "Alpha", 0), PresetRow::item(2, "Beta", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Fill").show(ui);
        let mut open = parent_seen.get();
        Popover::new("Paint", Bind::bound(&mut open)).opened_by(&opener).show(ui, |ui, _| {
            let mut picked = value_seen.get();
            let _ = PresetPicker::new("Pattern", Bind::bound(&mut picked), &rows, Bind::bound(&mut state)).show(ui);
            value_seen.set(picked);
        });
        parent_seen.set(open);
    });
    fixture.settle();
    let field = fixture.by_label("Pattern").expect("the picker's field shows in the popover");
    fixture.click(&field).settle();
    assert!(parent.get(), "opening the picker keeps the popover open");
    let beta = fixture.by_label("Beta").expect("the picker's presets show");
    fixture.click(&beta).settle();
    assert_eq!(value.get(), Some(2), "the click picks Beta");
    assert!(fixture.by_label("Alpha").is_none(), "the pick closes the picker: only the field shows, with Beta");
    assert!(parent.get(), "the pick keeps the popover open");
}

/// A chip whose caption follows a dragged value (a brush size) holds the width of the widest number of its range: as
/// the caption gains digits, and whatever its digits are, the chip and what follows it on the bar stay in place, and
/// each frame runs one pass (a caption that changed the chip's width made the bar's kept measure stale, and the frame
/// ran again).
#[trial]
fn a_chip_with_a_caption_range_keeps_its_width_as_the_caption_grows() {
    let size = Rc::new(Cell::new(9u32));
    let shown = Rc::clone(&size);
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut value = Some(CORAL);
    let mut fixture = Fixture::new(move |ui| {
        Bar::new("Brush options", BarKind::Options).show(ui, |ui, _| {
            let _ = PresetPicker::new("Brush", Bind::bound(&mut value), &rows, Bind::bound(&mut state))
                .field(PickerField::Chip)
                .caption(shown.get().to_string())
                .caption_range((1.0..=5000.0, 0))
                .show(ui);
            let _ = Button::new("Mode").show(ui);
        });
    });
    fixture.settle();
    let place = |fixture: &Fixture| {
        let chip = fixture.by_label("Brush").expect("the chip shows").rect;
        let mode = fixture.by_label("Mode").expect("the button after it shows").rect;
        (chip.width(), mode.left())
    };
    let first = place(&fixture);
    for next in [10, 100, 1000, 4888, 7] {
        size.set(next);
        fixture.frame(Vec::new());
        assert_eq!(fixture.passes(), 1, "caption {next}: the frame runs one pass");
        assert_eq!(place(&fixture), first, "caption {next}: the chip and the button after it stay in place");
    }
}

/// What opens the picker's popover in `a_picker_opens_on_its_current_preset_with_an_empty_search`.
#[derive(Clone, Copy, Debug)]
enum Opener {
    /// The picker's field, with the picker's own open state.
    Field,
    /// The host's `opened` binding, with the field.
    Bound,
    /// The host's `opened` binding at a point, without the field.
    Point,
}

/// The host of a picker whose open state it may hold.
struct OpenHost {
    value: Option<u32>,
    state: PresetState<u32>,
    open: bool,
}

/// The last preset of the long library: two rows of the grid do not reach it.
const LAST: u32 = 139;

/// Whichever opener opens it, the popover starts with an empty search and the current preset in view: a search typed
/// at the last open is gone, and the grid, two rows high, is scrolled to the current preset at its end.
#[trial]
fn a_picker_opens_on_its_current_preset_with_an_empty_search() {
    for opener in [Opener::Field, Opener::Bound, Opener::Point] {
        let host = Rc::new(RefCell::new(OpenHost { value: Some(LAST), state: PresetState::new(), open: false }));
        let shown = Rc::clone(&host);
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| (100..=LAST).map(|key| pictured(PresetRow::item(key, format!("Preset {key}"), 0))).collect()),
        );
        let mut fixture = Fixture::new(move |ui| {
            let _ = Button::new("Elsewhere").show(ui);
            let mut host = shown.borrow_mut();
            let OpenHost { value, state, open } = &mut *host;
            let picker = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).toolbar(true).max_rows(2);
            let picker = match opener {
                Opener::Field => picker,
                Opener::Bound => picker.opened(Bind::bound(open)),
                Opener::Point => picker.at(pos2(320.0, 40.0)).opened(Bind::bound(open)),
            };
            let _ = picker.show(ui);
        });
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let open = |fixture: &mut Fixture| {
            match opener {
                Opener::Field => {
                    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
                    fixture.click(&field);
                }
                Opener::Bound | Opener::Point => {
                    host.borrow_mut().open = true;
                    fixture.frame(Vec::new());
                }
            }
            fixture.idle(3);
        };

        open(&mut fixture);
        assert!(!fixture.by_role(Role::DIALOG).is_empty(), "{opener:?}: the popover opens");
        fixture.type_text("Preset 12");
        fixture.idle(3);
        assert_eq!(host.borrow().state.filter, "Preset 12", "{opener:?}: the search field takes the typed search");
        let elsewhere = fixture.by_label("Elsewhere").expect("the button beside the picker");
        fixture.click(&elsewhere);
        fixture.idle(3);
        assert!(fixture.by_role(Role::DIALOG).is_empty(), "{opener:?}: a press outside closes the popover");
        assert!(!host.borrow().open, "{opener:?}: the close writes false");
        assert!(!host.borrow().state.filter.is_empty(), "{opener:?}: the search stays while the popover is closed");

        open(&mut fixture);
        assert!(host.borrow().state.filter.is_empty(), "{opener:?}: the popover opens with an empty search");
        let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the popover reopens");
        let last = fixture.by_label(&format!("Preset {LAST}")).map(|tile| tile.rect);
        assert!(last.is_some_and(|last| popover.contains_rect(last)), "{opener:?}: the current preset is in view: {popover:?} {last:?}");
    }
}

/// A picker told not to reveal its current preset opens at the top of its presets: the first preset is in view and
/// the current one, at the end of a grid two rows high, is not.
#[trial]
fn a_picker_that_does_not_reveal_its_current_preset_opens_at_the_top() {
    const FIRST: u32 = 100;
    let host = Rc::new(RefCell::new(OpenHost { value: Some(LAST), state: PresetState::new(), open: false }));
    let shown = Rc::clone(&host);
    let rows =
        PresetSource::new((), PresetFns::new(|_, _| (FIRST..=LAST).map(|key| pictured(PresetRow::item(key, format!("Preset {key}"), 0))).collect()));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let OpenHost { value, state, .. } = &mut *host;
        let _ = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).max_rows(2).reveal_current(false).show(ui);
    });
    fixture.room(Vec2::new(900.0, 700.0)).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field);
    fixture.idle(3);
    let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the popover opens");
    let first = fixture.by_label(&format!("Preset {FIRST}")).map(|tile| tile.rect);
    let last = fixture.by_label(&format!("Preset {LAST}")).map(|tile| tile.rect);
    assert!(first.is_some_and(|first| popover.contains_rect(first)), "the first preset is in view: {popover:?} {first:?}");
    assert!(!last.is_some_and(|last| popover.contains_rect(last)), "the current preset is not scrolled into view: {popover:?} {last:?}");
}

/// The host's `opened` binding and the field are two writers of one open state: the host's `true` opens the popover
/// under the field, Escape writes `false`, the field's own click writes `true`, and a pick writes `false`.
#[trial]
fn a_bound_open_state_opens_the_fields_popover_and_a_pick_or_escape_writes_false() {
    let host = Rc::new(RefCell::new(Host { value: Some(CORAL), state: PresetState::new(), picked: Vec::new(), open: false }));
    let shown = Rc::clone(&host);
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| [PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)].into_iter().map(pictured).collect()),
    );
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { value, state, picked, open } = &mut *host;
        let out = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).opened(Bind::bound(open)).show(ui);
        picked.extend(out.picked);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the popover starts closed");

    host.borrow_mut().open = true;
    fixture.frame(Vec::new());
    fixture.idle(3);
    let popover = fixture.by_role(Role::DIALOG).first().map(|popover| popover.rect).expect("the host's true opens the popover");
    assert!(popover.top() >= field.rect.bottom(), "it hangs under the field: {popover:?} {:?}", field.rect);

    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "Escape closes the popover");
    assert!(!host.borrow().open, "and writes false");

    fixture.click(&field);
    fixture.idle(3);
    assert!(host.borrow().open, "the field's click writes true through the binding");
    let teal = fixture.by_label("Teal").expect("the popover lists the presets");
    fixture.click(&teal);
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!((host.value, host.picked.as_slice()), (Some(TEAL), &[TEAL][..]), "the click picks");
    assert!(!host.open, "and the pick writes false");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the popover is closed");
}

/// Each click on the field turns its popover over. The press takes the focus out of the open popover, and one that closed
/// for it would be opened again by the click's release.
#[trial]
fn a_second_click_on_the_field_closes_its_popover() {
    let host = Rc::new(RefCell::new(Host { value: Some(CORAL), state: PresetState::new(), picked: Vec::new(), open: false }));
    let shown = Rc::clone(&host);
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)]));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { value, state, open, .. } = &mut *host;
        *open = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).show(ui).open;
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();
    let at = fixture.by_role(Role::COMBO_BOX).first().expect("the field shows").center();
    for expected in [true, false, true, false] {
        // The button stays down for some frames, as a hand holds it.
        fixture.frame(vec![moved(at)]).frame(vec![press(at)]);
        fixture.idle(3);
        fixture.frame(vec![release(at)]);
        fixture.idle(3);
        assert_eq!(host.borrow().open, expected, "the click turns the popover over");
        assert_eq!(fixture.by_role(Role::DIALOG).is_empty(), !expected, "and the popover shows as the field says");
    }

    // A press that leaves the field before the release is no click: the popover closes for the focus it took.
    fixture.frame(vec![moved(at)]).frame(vec![press(at)]).frame(vec![release(at)]);
    fixture.idle(3);
    assert!(host.borrow().open, "a click opens it again");
    let away = pos2(790.0, 590.0);
    fixture.frame(vec![press(at)]);
    fixture.idle(3);
    assert!(host.borrow().open, "the held press leaves it open");
    fixture.frame(vec![moved(away)]).frame(vec![release(away)]);
    assert!(fixture.repaint_requested(), "the release asks for the frame that closes it");
    fixture.settle();
    assert!(!host.borrow().open, "a press released off the field closes the popover");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "and it no longer shows");
}

/// The host of a card picker: its value and how often each end part reported.
struct CardHost {
    value: Option<u32>,
    state: PresetState<u32>,
    cleared: usize,
    reset: usize,
}

/// A card's clear part reports `cleared` and neither opens the presets nor changes the value; its reset part, inert
/// while the value is at its default, reports nothing, and once the value has changed reports `reset`.
#[trial]
fn a_card_faces_clear_part_clears_without_opening_the_presets_and_an_inert_reset_takes_no_press() {
    let host = Rc::new(RefCell::new(CardHost { value: Some(CORAL), state: PresetState::new(), cleared: 0, reset: 0 }));
    let changed = Rc::new(Cell::new(false));
    let (shown, restorable) = (Rc::clone(&host), Rc::clone(&changed));
    let rows = PresetSource::new(
        (),
        PresetFns::new(|_, _| [PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)].into_iter().map(pictured).collect()),
    );
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let CardHost { value, state, cleared, reset } = &mut *host;
        let out = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state))
            .field(PickerField::Card)
            .detail("Warm")
            .clear_part("Clear Swatch")
            .reset_part(restorable.get())
            .show(ui);
        *cleared += usize::from(out.cleared);
        *reset += usize::from(out.reset);
    });
    fixture.room(Vec2::new(800.0, 600.0)).settle();

    let clear = fixture.by_label("Clear Swatch").expect("the card's clear part shows");
    fixture.click(&clear);
    fixture.idle(3);
    assert_eq!(host.borrow().cleared, 1, "the clear part reports cleared");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the clear part does not open the presets");
    assert_eq!(host.borrow().value, Some(CORAL), "the clear part leaves the value to the host");

    let reset = fixture.by_label("Reset").expect("the card's reset part shows");
    fixture.click(&reset);
    fixture.idle(3);
    assert_eq!(host.borrow().reset, 0, "an inert reset reports nothing");
    assert_eq!(host.borrow().value, Some(CORAL), "and leaves the value");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the press on it does not reach the face");

    changed.set(true);
    fixture.frame(Vec::new());
    fixture.idle(2);
    let reset = fixture.by_label("Reset").expect("the card's reset part shows");
    fixture.click(&reset);
    fixture.idle(3);
    assert_eq!(host.borrow().reset, 1, "a reset of a changed value reports reset");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the reset part does not open the presets");
    assert_eq!(host.borrow().value, Some(CORAL), "the reset part leaves the value to the host");
}

/// A click on the face of a card with end parts opens the presets, at the card's middle and at the face's end too:
/// the face, short of its end parts, takes every press on it rather than leaving those nearer the card's centre to
/// the card itself.
#[trial]
fn a_click_on_the_face_of_a_card_with_end_parts_opens_the_presets() {
    let card = |at: fn(egui::Rect) -> egui::Pos2| {
        let rows = PresetSource::new(
            (),
            PresetFns::new(|_, _| [PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)].into_iter().map(pictured).collect()),
        );
        let (mut value, mut state) = (Some(CORAL), PresetState::new());
        let mut fixture = Fixture::new(move |ui| {
            let _ = PresetPicker::new("Swatch", Bind::bound(&mut value), &rows, Bind::bound(&mut state))
                .field(PickerField::Card)
                .detail("Warm")
                .clear_part("Clear Swatch")
                .reset_part(true)
                .show(ui);
        });
        fixture.room(Vec2::new(800.0, 600.0)).settle();
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the card shows");
        let clear = fixture.by_label("Clear Swatch").expect("the card's clear part shows");
        let point = at(field.rect);
        assert!(point.x < clear.rect.min.x, "the click lies before the end parts: {point:?}, {:?}", clear.rect);
        fixture.click_at(point);
        fixture.idle(3);
        !fixture.by_role(Role::DIALOG).is_empty()
    };
    assert!(card(|rect| rect.center()), "a click at the card's middle opens the presets");
    assert!(card(|rect| rect.left_center() + egui::vec2(rect.height() / 2.0, 0.0)), "a click at the face's start opens the presets");
}

/// The views of `props` that ran in the last frame, and the list rows that ran in its last pass.
fn list_runs(fixture: &Fixture, props: &str) -> (usize, u32) {
    let views = last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains(props) && *run == MemoRun::Ran).count();
    let rows = last_pass_runs(fixture.ctx()).into_iter().filter(|(name, _)| name.contains("ListRow")).map(|(_, runs)| runs).sum();
    (views, rows)
}

/// While nothing changes an open picker's list replays: no list row runs. The search field takes the focus on open, as
/// in the Brush Preset picker: a list that holds the focus runs in every pass.
#[trial]
fn an_open_picker_with_nothing_changing_runs_no_list_row() {
    let mut value = Some(CORAL);
    let mut state = PresetState::<u32>::new();
    let rows = PresetSource::new((), PresetFns::new(|_, _| (0..12).map(|key| PresetRow::item(CORAL + key, format!("Preset {key}"), 0)).collect()));
    let mut fixture = Fixture::new(move |ui| {
        let _ = PresetPicker::new("Swatch", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).view(PresetView::List).toolbar(true).show(ui);
    });
    fixture.room(Vec2::new(800.0, 800.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field);
    fixture.settle();
    fixture.frame(vec![]);
    assert!(fixture.by_label("Preset 3").is_some(), "the open popover lists the presets");
    assert_eq!(list_runs(&fixture, "ListProps"), (0, 0), "an idle frame runs neither the list view nor a row");
    let replayed = last_frame_memo_runs(fixture.ctx()).into_iter().any(|(name, _, run)| name.contains("ListProps") && run == MemoRun::Replayed);
    assert!(replayed, "the list view replays");
}

#[trial]
fn keyed_picker_keeps_its_key_when_reborrowed() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(1u32, "Alpha", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let mut picker = PresetPicker::new("Preset", Bind::given(Some(1)), &rows, Bind::bound(&mut state)).automation_key("preset");
        let _ = picker.reborrowed().show(ui);
    });
    fixture.settle();
    assert_eq!(fixture.tree().find_key("preset").len(), 1);
}

/// In a form of an app that sets `FormControls::Fill`, a preset picker beside its caption fills the width the caption
/// leaves and ends where a select of the same form ends, as production's export Preset row does; without it, the
/// picker keeps its own width.
#[trial]
fn a_preset_picker_in_a_filling_form_ends_with_its_selects() {
    let shown = |controls: FormControls| {
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(1u32, "Match Source", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let formats = [Entry::new(0u8, "H.264"), Entry::new(1, "HEVC")];
            FieldGroup::new("Export").show(ui, |ui, _| {
                Field::new("Format").show(ui, |ui, _| {
                    Select::new("Format", Bind::given(0u8), &formats).show(ui);
                });
                Field::new("Preset").show(ui, |ui, _| {
                    let _ = PresetPicker::new("Preset", Bind::given(Some(1)), &rows, Bind::bound(&mut state)).show(ui);
                });
            });
        });
        fixture.root_value(controls);
        fixture.room(Vec2::new(600.0, 400.0));
        fixture.settle();
        let boxes: Vec<egui::Rect> = fixture.by_role(Role::COMBO_BOX).into_iter().map(|target| target.rect).collect();
        assert_eq!(boxes.len(), 2, "the select and the picker show: {boxes:?}");
        (boxes[0], boxes[1])
    };
    let (_, own) = shown(FormControls::Own);
    let (select, preset) = shown(FormControls::Fill);
    assert!(preset.width() > own.width() + 1.0, "the picker widens: {preset:?} from {own:?}");
    assert!((preset.max.x - select.max.x).abs() <= 1.0, "and ends where the select ends: {preset:?} {select:?}");
}

/// A picker sized to its content (`face_sizing(Sizing::Content)`) keeps the width of its widest preset name in a form
/// that fills its selects, and stays narrower than the field length's default.
#[trial]
fn a_content_sized_picker_keeps_its_names_width_in_a_filling_form() {
    let shown = |content: bool| {
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(1u32, "Default", 0)]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            FieldGroup::new("Labels").show(ui, |ui, _| {
                Field::new("Preset").show(ui, |ui, _| {
                    let picker = PresetPicker::new("Preset", Bind::given(Some(1)), &rows, Bind::bound(&mut state));
                    let picker = if content { picker.face_sizing(craft_ui::contract::Sizing::Content) } else { picker };
                    let _ = picker.show(ui);
                });
            });
        });
        fixture.root_value(FormControls::Fill);
        fixture.room(Vec2::new(600.0, 400.0));
        fixture.settle();
        fixture.by_role(Role::COMBO_BOX).into_iter().map(|target| target.rect).next().expect("the picker shows")
    };
    let (filled, content) = (shown(false), shown(true));
    assert!(content.width() + 100.0 < filled.width(), "the content-sized picker stays narrow: {content:?} against {filled:?}");
}

/// A thumbnail-only field given a thumbnail smaller than the default (`face_thumb_size`) measures to that thumbnail:
/// none of the faces it measures keeps the default's size.
#[trial]
fn a_thumbnail_field_with_a_smaller_thumbnail_is_smaller() {
    let shown = |size: Option<ThumbSize>| {
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![pictured(PresetRow::item(CORAL, "Coral", 0))]));
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let picker = PresetPicker::new("Tile", Bind::given(Some(CORAL)), &rows, Bind::bound(&mut state))
                .field(PickerField::Thumbnail)
                .face_sizing(craft_ui::contract::Sizing::Content);
            let picker = match size {
                Some(size) => picker.face_thumb_size(size),
                None => picker,
            };
            let _ = picker.show(ui);
        });
        fixture.room(Vec2::new(600.0, 400.0));
        fixture.settle();
        fixture.by_role(Role::COMBO_BOX).into_iter().map(|target| target.rect).next().expect("the picker shows")
    };
    let (plain, small) = (shown(None), shown(Some(ThumbSize::Custom(ThumbPoints::new(ThumbPoints::MIN)))));
    assert!(small.width() < plain.width(), "the smaller thumbnail makes a narrower field: {small:?} against {plain:?}");
}

/// With `edit_face`, the thumbnail is a focusable button in the accessibility tree: Tab reaches it and Enter or Space
/// asks the host for its editor without opening the presets popover, while Enter on the combo box still opens presets.
#[trial]
fn edit_face_exposes_a_keyboard_reachable_edit_button() {
    let edits = Rc::new(Cell::new(0usize));
    let opened = Rc::new(Cell::new(false));
    let edits_in = Rc::clone(&edits);
    let opened_in = Rc::clone(&opened);
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![pictured(PresetRow::item(CORAL, "Linear", 0))]));
    let mut value = Some(CORAL);
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let out =
            PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).field(PickerField::Thumbnail).edit_face().show(ui);
        if out.edit_requested {
            edits_in.set(edits_in.get() + 1);
        }
        opened_in.set(out.open);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();

    let edit_button = fixture.by_label("Edit Contour").expect("the edit button shows");
    assert!(fixture.by_role(Role::BUTTON).iter().any(|t| t.node == edit_button.node), "the edit button exposes Role::BUTTON");
    assert_eq!(fixture.by_role(Role::COMBO_BOX).len(), 1, "the combo box shows beside the edit button");

    // Tab moves focus across the picker's stops until the edit button is focused, then Enter requests the editor.
    let mut focused_edit = false;
    for _ in 0..4 {
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.idle(2);
        if fixture.tree().focused_key() == edit_button.node {
            focused_edit = true;
            break;
        }
    }
    assert!(focused_edit, "Tab reaches the edit button: focused={:?}", fixture.tree().focused_key());

    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(edits.get(), 1, "Enter on the edit button requests the editor");
    assert!(!opened.get(), "Enter on the edit button does not open the presets popover");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "no popover opens");

    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(edits.get(), 2, "Space on the edit button also requests the editor");
    assert!(!opened.get(), "Space on the edit button does not open the presets popover");

    // Clicking the edit button still requests the editor without opening the popover.
    fixture.click(&edit_button);
    fixture.idle(2);
    assert_eq!(edits.get(), 3, "a click on the edit button requests the editor");
    assert!(!opened.get(), "a click on the edit button does not open the presets popover");
}

/// Rename… and Delete in the menu of a row of the open list act on that preset and pick nothing: the current preset
/// stays. They run in a modal dialog as they do outside one.
#[trial]
fn the_row_menu_of_the_open_list_renames_and_deletes_in_and_out_of_a_modal_dialog() {
    for in_dialog in [false, true] {
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)]));
        let host = Rc::new(RefCell::new((Some(TEAL), PresetState::<u32>::new(), Vec::new())));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            let (value, state, events) = &mut *host;
            let mut show = |ui: &mut egui::Ui| {
                let picker = PresetPicker::new("Swatch", Bind::bound(value), &rows, Bind::bound(state)).field(PickerField::Name);
                events.extend(picker.show(ui).events);
            };
            if in_dialog {
                let mut open = true;
                let buttons = [FooterButton::new("OK", DialogRole::Accept)];
                let _ = Dialog::new("Settings").opened(Bind::bound(&mut open)).buttons(buttons).show(ui, |ui, _| show(ui));
            } else {
                show(ui);
            }
        });
        fixture.room(Vec2::new(900.0, 700.0)).settle();
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
        fixture.click(&field).settle();
        let open_menu = |fixture: &mut Fixture| {
            let rows = fixture.by_role(Role::TREE_ITEM);
            let row = rows.into_iter().find(|row| fixture.tree().name_of(row.node) == Some("Coral")).expect("Coral's row");
            let at = row.rect.center();
            let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
            fixture.frame(vec![Event::PointerMoved(at)]);
            fixture.frame(vec![button(true)]);
            fixture.frame(vec![button(false)]);
            fixture.settle();
        };
        let item = |fixture: &Fixture, name: &str| {
            let items = fixture.by_role(Role::MENU_ITEM);
            items.into_iter().find(|item| fixture.tree().name_of(item.node) == Some(name)).expect("the menu item shows")
        };
        open_menu(&mut fixture);
        let rename = item(&fixture, "Rename…");
        fixture.click(&rename).settle();
        fixture.key(Key::A, Modifiers::COMMAND).settle();
        fixture.type_text("Rose").settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        // The host keeps its rows, so the list still shows the old name.
        open_menu(&mut fixture);
        let delete = item(&fixture, "Delete");
        fixture.click(&delete).settle();
        let host = host.borrow();
        assert_eq!(host.2, [PresetEvent::rename(CORAL, "Rose"), PresetEvent::Delete(CORAL)], "in a dialog: {in_dialog}");
        assert_eq!(host.0, Some(TEAL), "the current preset stays (in a dialog: {in_dialog})");
    }
}

/// Escape in the popover's search field does not stop at clearing the text: one Escape closes the picker, and the next
/// opening starts with an empty search.
#[trial]
fn escape_in_the_search_field_closes_the_popover_and_the_next_opening_has_no_search() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| (100..110).map(|key| PresetRow::item(key, format!("Preset {key}"), 0)).collect()));
    let host = Rc::new(RefCell::new((Some(100u32), PresetState::<u32>::new())));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let (value, state) = &mut *host;
        let _ = PresetPicker::new("Preset", Bind::bound(value), &rows, Bind::bound(state)).view(PresetView::List).toolbar(true).show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field);
    fixture.idle(3);
    fixture.type_text("Preset 10");
    fixture.idle(3);
    assert_eq!(host.borrow().1.filter, "Preset 10", "the search field has the typed text");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "one Escape closes the popover");
    assert_eq!(host.borrow().1.filter, "", "and the search is empty for the next opening");
    assert_eq!(host.borrow().0, Some(100), "the value stays");
}

/// The unmatched row is listed and checked while the value is no preset of the source, a key of no row included, in
/// the list of names and in the grid of pictures; a value that is a preset lists no such row.
#[trial]
fn the_unmatched_row_is_checked_for_a_key_of_no_row_in_both_views() {
    for with_pictures in [false, true] {
        let rows = PresetSource::new(
            with_pictures,
            PresetFns::new(|with_pictures: &bool, _| {
                let rows = [PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)];
                rows.into_iter().map(|row| if *with_pictures { pictured(row) } else { row }).collect()
            }),
        );
        let value = Rc::new(Cell::new(Some(999u32)));
        let held = Rc::clone(&value);
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            let mut picked = held.get();
            let _ = PresetPicker::new("Swatch", Bind::bound(&mut picked), &rows, Bind::bound(&mut state)).unmatched_row("Custom swatch").show(ui);
            held.set(picked);
        });
        fixture.room(Vec2::new(1200.0, 800.0)).settle();
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");

        fixture.click(&field).settle();
        let row = fixture.by_label("Custom swatch").expect("a key of no row lists the unmatched row");
        assert_eq!(fixture.tree().selected_of(row.node), Some(true), "the unmatched row is the checked one (pictures: {with_pictures})");
        fixture.key(Key::Escape, Modifiers::NONE).settle();

        value.set(Some(TEAL));
        fixture.settle();
        fixture.click(&field).settle();
        assert!(fixture.by_label("Teal").is_some(), "the popover is open");
        assert!(fixture.by_label("Custom swatch").is_none(), "a value that is a preset lists no unmatched row (pictures: {with_pictures})");
    }
}

/// A search that matches no preset says so, instead of listing the unmatched row alone; a search that matches keeps
/// the row.
#[trial]
fn a_search_that_matches_nothing_says_so_while_the_unmatched_row_is_listed() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(CORAL, "Coral", 0), PresetRow::item(TEAL, "Teal", 0)]));
    let mut state = PresetState::<u32>::new();
    let mut value: Option<u32> = None;
    let mut fixture = Fixture::new(move |ui| {
        let picker = PresetPicker::new("Swatch", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).toolbar(true);
        let _ = picker.unmatched_row("Custom swatch").show(ui);
    });
    fixture.room(Vec2::new(1200.0, 800.0)).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field).settle();

    fixture.type_text("Tea").settle();
    assert!(fixture.by_label("Coral").is_none() && fixture.by_label("Teal").is_some(), "the search filters the presets");
    assert!(fixture.by_label("Custom swatch").is_some(), "a search that matches keeps the unmatched row");
    fixture.type_text("zzz").settle();
    assert!(fixture.by_label("Teal").is_none(), "the search matches no preset");
    assert!(fixture.by_label("No presets match").is_some(), "the list says that nothing matches");
    assert!(fixture.by_label("Custom swatch").is_none(), "and does not list the unmatched row alone");
}

/// The popover's place over forty presets, then in every frame of a search that leaves one, then none, and is cleared.
fn places_through_a_search(steady: bool) -> (egui::Rect, Vec<egui::Rect>) {
    let rows =
        PresetSource::new((), PresetFns::new(|_, _| (100..140).map(|key| pictured(PresetRow::item(key, format!("Preset {key}"), 0))).collect()));
    let (mut value, mut state) = (Some(100u32), PresetState::<u32>::new());
    let mut fixture = Fixture::new(move |ui| {
        let _ = PresetPicker::new("Preset", Bind::bound(&mut value), &rows, Bind::bound(&mut state))
            .toolbar(true)
            .max_rows(4)
            .steady_search(steady)
            .show(ui);
    });
    fixture.room(Vec2::new(1200.0, 1200.0)).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    fixture.click(&field);
    fixture.idle(3);
    let place = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the popover shows").rect;
    let before = place(&fixture);
    let mut places = Vec::new();
    for text in ["Preset 107", "zzz"] {
        fixture.frame(vec![Event::Text(text.into())]);
        places.push(place(&fixture));
        for _ in 0..3 {
            fixture.idle(1);
            places.push(place(&fixture));
        }
    }
    (before, places)
}

/// texturecraft#1407: a picker shrank and jumped away from the pointer as its search was typed.
#[trial]
fn a_steady_search_keeps_the_popover_where_it_is() {
    let (before, places) = places_through_a_search(true);
    assert!(places.iter().all(|place| *place == before), "the popover stays at {before:?}: {places:?}");
    let (before, places) = places_through_a_search(false);
    assert!(places.iter().any(|place| place.height() < before.height() - 20.0), "otherwise it shrinks to its matches from {before:?}: {places:?}");
}
