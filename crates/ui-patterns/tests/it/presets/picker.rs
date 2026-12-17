//! `PresetPicker`: the popover hangs under its field at its grid's width; a click on a preset in it picks it and
//! closes; Escape closes and keeps the value; inside a popover, the picker's own popover nests in the parent, which
//! stays open through the pick.

use craft_ui::bars::{Bar, BarKind};
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Entry, FormControls, Role, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::list::{ThumbAspect, ThumbPoints, ThumbSize};
use craft_ui::patterns::presets::{PickerField, PresetFns, PresetListStyle, PresetPicker, PresetRow, PresetSource, PresetState, PresetView};
use craft_ui::pickers::Select;
use craft_ui::popover::Popover;
use craft_ui::primitives::FacePaint;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, last_pass_runs, trial};
use egui::{Key, Modifiers, Vec2};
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
