//! A select's width (the field width by default, its widest entry when it is sized to its content, a number cell when
//! it asks for one) and the type role its look sets on the face.

use craft_theme::ControlSize;
use craft_theme::TypeRole;
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::layout_components::Row;
use craft_ui::pickers::{Select, SelectFace, SelectLook};
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use std::cell::Cell;
use std::rc::Rc;

/// The widths of a number field and of number-cell selects over `entries` at control size `size`: a plain one, one
/// sized to its content and a quiet one, and the default select's width.
fn cell_widths(entries: [&'static str; 2], size: ControlSize) -> (f32, [f32; 3], f32) {
    let widths = Rc::new(Cell::new((0.0, [0.0; 3], 0.0)));
    let seen = widths.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, entries[0]), Entry::new(1u8, entries[1])];
        let number = NumberField::new("Radius", Bind::given(Some(12.0f64))).size(size).show(ui).response.rect.width();
        let plain = Select::new("Plain", Bind::given(1u8), &entries).number_cell().size(size).show(ui).response.rect.width();
        let content = Select::new("Content", Bind::given(1u8), &entries).number_cell().sizing(Sizing::Content).size(size).show(ui).response.rect;
        let quiet = Select::new("Quiet", Bind::given(1u8), &entries).number_cell().look(SelectLook::Quiet).size(size).show(ui).response.rect;
        let field = Select::new("Field", Bind::given(1u8), &entries).size(size).show(ui).response.rect.width();
        seen.set((number, [plain, content.width(), quiet.width()], field));
    });
    fixture.settle();
    widths.get()
}

/// A number-cell select is as wide as a number field at its control size, narrower than the default select, with a
/// long entry, with a short one, sized to its content and quiet; a long entry elides inside it.
#[trial]
fn a_number_cell_select_is_as_wide_as_a_number_field() {
    for size in [ControlSize::Sm, ControlSize::Md] {
        for entries in [["Round", "Inverted Round"], ["A", "B"]] {
            let (number, selects, field) = cell_widths(entries, size);
            for (name, width) in ["plain", "content-sized", "quiet"].iter().zip(selects) {
                assert!(
                    (width - number).abs() < 0.5,
                    "{size:?} {entries:?}: the {name} number-cell select is {width} wide, the number field {number}"
                );
            }
            assert!(number < field, "{size:?}: a number cell {number} is narrower than the default select {field}");
        }
    }
    let shown = Rc::new(Cell::new(None));
    let seen = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Round"), Entry::new(1u8, "Inverted Round with a long name")];
        seen.set(Some(Select::new("Corner", Bind::given(1u8), &entries).number_cell().show(ui).response.rect));
    });
    fixture.settle();
    let rect = shown.get().unwrap_or(egui::Rect::NOTHING);
    let elided = fixture.texts().iter().find(|run| run.text.starts_with("Inverted") && rect.contains_rect(run.rect)).map(|run| run.elided);
    assert_eq!(elided, Some(true), "the long entry elides inside the number cell {rect:?}");
}

/// A select sized to its content is narrower than the field width a select takes by default, and still shows its
/// widest entry whole.
#[trial]
fn a_content_sized_select_fits_its_widest_entry() {
    let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 2]));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "One"), Entry::new(1u8, "Twelve")];
        let plain = Select::new("Plain", Bind::given(1u8), &entries).show(ui).response.rect;
        let fitted = Select::new("Fitted", Bind::given(1u8), &entries).sizing(Sizing::Content).show(ui).response.rect;
        seen.set([plain, fitted]);
    });
    fixture.settle();
    let [plain, fitted] = rects.get();
    assert!(fitted.width() < plain.width(), "the content-sized select is narrower than the default one: {fitted:?} {plain:?}");
    let shown = fixture.texts().iter().find(|run| run.text == "Twelve" && fitted.contains_rect(run.rect)).map(|run| run.elided);
    assert_eq!(shown, Some(false), "the content-sized select shows its widest entry whole inside its box");
}

/// A select sized to its content has room for the picked entry's icon beside the widest entry's whole name. A field has
/// it whichever entry is picked, with or without an icon of its own.
#[trial]
fn a_content_sized_select_fits_its_widest_entry_with_its_icon() {
    let icon = craft_ui::primitives::IconSpec::disc;
    for look in [SelectLook::default(), SelectLook::Quiet] {
        let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 3]));
        let seen = rects.clone();
        let mut fixture = Fixture::new(move |ui| {
            let plain = [Entry::new(0u8, "One"), Entry::new(1u8, "Twelve and more")];
            // Only the widest entry has an icon, so the short pick shows none: a box sized by the picked entry's icon alone
            // would be narrower there.
            let with_icons = [Entry::new(0u8, "One"), Entry::new(1u8, "Twelve and more").icon(icon())];
            let show = |ui: &mut egui::Ui, name: &'static str, entries: &[Entry<u8>], held: u8| {
                Select::new(name, Bind::given(held), entries).look(look).sizing(Sizing::Content).show(ui).response.rect
            };
            seen.set([show(ui, "Plain", &plain, 1), show(ui, "Icons", &with_icons, 1), show(ui, "Short", &with_icons, 0)]);
        });
        fixture.settle();
        let [plain, icons, short] = rects.get();
        assert!(icons.width() > plain.width(), "{look:?}: the icon has its own room: {icons:?} {plain:?}");
        if look == SelectLook::default() {
            assert_eq!(short.width(), icons.width(), "{look:?}: the box keeps its width whichever entry is picked");
        }
        let shown = fixture.texts().iter().find(|run| run.text == "Twelve and more" && icons.contains_rect(run.rect)).map(|run| run.elided);
        assert_eq!(shown, Some(false), "{look:?}: the name beside the icon is whole");
    }
}

#[trial]
fn a_content_sized_select_ignores_a_placeholder_replaced_by_an_unlisted_label() {
    let widths = Rc::new(Cell::new([0.0; 2]));
    let seen = widths.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "Uniform")];
        let a = Select::new("First", Bind::given(2u8), &entries).unlisted_label("Custom").sizing(Sizing::Content).show(ui).response.rect;
        let b = Select::new("Second", Bind::given(2u8), &entries)
            .unlisted_label("Custom")
            .placeholder("An unusually long placeholder which no current state can display")
            .sizing(Sizing::Content)
            .show(ui)
            .response
            .rect;
        seen.set([a.width(), b.width()]);
    });
    fixture.settle();
    let [without, with] = widths.get();
    assert!((without - with).abs() < 0.5, "the unseen placeholder does not change the field width: {without} vs {with}");
}

/// The width of a quiet select showing entry `held` of a short and a long entry.
fn quiet_width(held: u8) -> f32 {
    let width = Rc::new(Cell::new(0.0));
    let seen = width.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Print production and prepress")];
        seen.set(Select::new("Workspace", Bind::given(held), &entries).look(SelectLook::Quiet).show(ui).response.rect.width());
    });
    fixture.settle();
    width.get()
}

/// A quiet select is as wide as the entry it shows, not its widest one: it widens with a longer pick.
#[trial]
fn a_quiet_select_fits_the_entry_it_shows() {
    let (short, long) = (quiet_width(0), quiet_width(1));
    assert!(short > 0.0 && short < long, "the quiet select is narrower showing the short entry: {short} against {long}");
}

/// A quiet select showing an entry with a swatch is wider by the swatch, so the entry's name still fits.
#[trial]
fn a_quiet_select_has_room_for_the_swatch_of_the_entry_it_shows() {
    let widths = Rc::new(Cell::new([0.0f32; 2]));
    let seen = widths.clone();
    let mut fixture = Fixture::new(move |ui| {
        // Wider than the least box and narrower than the widest one.
        let named = || Entry::new(0u8, "Headline and text");
        let marked = named().swatch(craft_theme::Srgba::rgb(0.2, 0.4, 0.8));
        seen.set([("Plain", named()), ("Marked", marked)].map(|(label, entry)| {
            let entries = [entry];
            Select::new(label, Bind::given(0u8), &entries).look(SelectLook::Quiet).show(ui).response.rect.width()
        }));
    });
    fixture.settle();
    let [plain, marked] = widths.get();
    assert!(marked > plain + 4.0, "the swatch adds its room: {marked} against {plain}");
}

/// A quiet select showing a short entry is at least `size.length.short` wide on its own; in a row that is short of
/// room beside a number field it narrows past that, and the two do not overlap.
#[trial]
fn a_quiet_select_narrows_past_its_least_width_only_in_a_row_short_of_room() {
    let alone = Rc::new(Cell::new((0.0, 0.0)));
    let seen = alone.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Normal"), Entry::new(1u8, "Multiply")];
        let select = Select::new("Blend", Bind::given(0u8), &entries).look(SelectLook::Quiet).show(ui).response.rect.width();
        let number = NumberField::new("Opacity", Bind::given(Some(100.0f64))).show(ui).response.rect.width();
        seen.set((select, number));
    });
    fixture.settle();
    let short = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.size.length.short);
    let (select, number) = alone.get();
    assert!(select >= short - 0.5, "the quiet select alone is at least size.length.short ({short}) wide: {select}");

    // The room holds both at the widths they take alone, but not the gap between them.
    let room = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(select + number, 60.0));
    let rects = Rc::new(Cell::new([egui::Rect::NOTHING; 2]));
    let seen = rects.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Normal"), Entry::new(1u8, "Multiply")];
        in_region(ui, room, |ui| {
            let _ = Row::new().sizing(Sizing::FillWidth).show(ui, |ui, _| {
                let select = Select::new("Blend", Bind::given(0u8), &entries).look(SelectLook::Quiet).show(ui).response.rect;
                let number = NumberField::new("Opacity", Bind::given(Some(100.0f64))).show(ui).response.rect;
                seen.set([select, number]);
            });
        });
    });
    fixture.settle();
    let [in_row, field] = rects.get();
    let dump = format!("room {room:?}, select {in_row:?}, field {field:?}");
    assert!(in_row.width() < short - 0.5, "the row narrows the quiet select past size.length.short ({short}): {dump}");
    assert!(in_row.max.x <= field.min.x + 0.5, "the select ends before the field starts: {dump}");
    assert!(field.max.x <= room.max.x + 0.5, "the field ends inside the room: {dump}");
}

/// The type role of the picked text (the face style's first text look) in each face style a select in `look`
/// resolved.
fn face_roles(look: SelectLook) -> Vec<TypeRole> {
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Painting")];
        let _ = Select::new("Workspace", Bind::given(0u8), &entries).look(look).show(ui);
    });
    fixture.settle();
    fixture
        .styles_of(std::any::type_name::<SelectFace<'static>>())
        .iter()
        .filter_map(|style| style.looks.texts.first().map(|text| text.role))
        .collect()
}

/// A caption select lays out its face's text in the caption role, where a quiet one keeps the body role.
#[trial]
fn a_caption_select_sets_its_face_in_the_caption_role() {
    let (caption, quiet) = (face_roles(SelectLook::Caption), face_roles(SelectLook::Quiet));
    assert!(
        !caption.is_empty() && caption.iter().all(|role| *role == TypeRole::Caption),
        "the caption select's face takes the caption role: {caption:?}"
    );
    assert!(!quiet.is_empty() && quiet.iter().all(|role| *role == TypeRole::Body), "the quiet select's face keeps the body role: {quiet:?}");
}

/// A filled select (`SelectLook::Filled`, VectorCraft's status bar) paints its closed box in `surface.control`, which
/// a field does not, and keeps a field's width whichever entry it shows.
#[trial]
fn a_filled_select_lies_on_the_control_surface_at_a_fields_width() {
    let shown = |look: SelectLook, held: u8| {
        let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
        let seen = rect.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0u8, "Essentials"), Entry::new(1u8, "Print production and prepress")];
            seen.set(Select::new("Workspace", Bind::given(held), &entries).look(look).show(ui).response.rect);
        });
        fixture.rounded_theme().settle();
        let control = craft_ui::style::StyleCx::with_root(fixture.ctx(), |cx| cx.tokens.color.surface.control).0;
        let control = egui::Color32::from_rgba_unmultiplied(control[0], control[1], control[2], control[3]);
        let box_rect = rect.get();
        let filled = fixture.frame_shapes().iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(fill) if fill.fill == control && fill.rect.expand(0.5).contains_rect(box_rect) && box_rect.expand(0.5).contains_rect(fill.rect))
        });
        (box_rect.width(), filled)
    };
    let ((short, filled), (long, _)) = (shown(SelectLook::Filled, 0), shown(SelectLook::Filled, 1));
    assert!(filled, "the filled select's box is surface.control");
    assert!((short - long).abs() <= 0.5, "the filled select keeps its width: {short} against {long}");
    let (_, field) = shown(SelectLook::Field, 0);
    assert!(!field, "a field's box is not surface.control");
}

/// A mark select (`SelectLook::Mark`, a header's workspace switcher) reads as a label: its caption text with the mark
/// right after it, so it keeps no least width and is narrower than a caption select over a short name.
#[trial]
fn a_mark_select_is_its_caption_and_mark_with_no_least_width() {
    let width = |look: SelectLook| {
        let width = Rc::new(Cell::new(0.0));
        let seen = width.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0u8, "Edit")];
            let mark = craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("workspaces"));
            seen.set(Select::new("Workspace", Bind::given(0u8), &entries).look(look).mark(mark).show(ui).response.rect.width());
        });
        fixture.settle();
        width.get()
    };
    let (mark, caption) = (width(SelectLook::Mark), width(SelectLook::Caption));
    assert!(mark > 0.0 && mark < caption, "the mark select fits its text and mark: {mark} against {caption}");
    let roles = face_roles(SelectLook::Mark);
    assert!(!roles.is_empty() && roles.iter().all(|role| *role == TypeRole::Caption), "its face takes the caption role: {roles:?}");
}

/// A mark select's mark stands at the icon size (`size.icon.md`), as the icons beside it in an app's header do, where
/// the chevron it replaces keeps the control's smaller glyph.
#[trial]
fn a_mark_select_shows_its_mark_at_the_icon_size() {
    let width = |marked: bool| {
        let width = Rc::new(Cell::new(0.0));
        let seen = width.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(0u8, "Edit")];
            let mut select = Select::new("Workspace", Bind::given(0u8), &entries).look(SelectLook::Mark).size(ControlSize::Sm);
            if marked {
                select = select.mark(craft_ui::primitives::IconSpec::svg(craft_behavior::IconId::new("workspaces")));
            }
            seen.set(select.show(ui).response.rect.width());
        });
        fixture.settle();
        width.get()
    };
    let (marked, chevron) = (width(true), width(false));
    assert!(marked - chevron >= 4.0, "the mark takes the 16-point icon box, wider than the chevron's: {marked} against {chevron}");
}
