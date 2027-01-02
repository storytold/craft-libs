use craft_text::ui::character::{CharacterControls, CharacterRows, CharacterValues, Kerning, Leading};
use craft_theme::TextSize;
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

#[trial]
fn character_leading_accepts_its_own_display_unit() {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(18.0), leading: Some(Leading::Fixed(36.0)), ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[])
            .unit(DocUnit::new(UnitKind::Inches, 72.0))
            .leading_unit(DocUnit::new(UnitKind::Millimetres, 72.0))
            .show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 800.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("25.4").key(Key::Enter, Modifiers::NONE).settle();
    assert!(edits.borrow().contains(&CharacterChange::Leading(Leading::Fixed(72.0))));
}

#[cfg(feature = "font-picker")]
#[trial]
fn character_font_source_forwards_the_sample_text_dropdown() {
    use craft_font_manager::craft_font_catalog::{Limits, Os, Source};
    use craft_font_manager::picker::{FilterLayout, FontFilters, FontPickerSettings, SampleText};
    use craft_font_manager::{Catalog, FontEnv};
    use craft_text::ui::character::FontPickerSource;
    use craft_ui::contract::{Bind, SaveKey};
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    catalog.add_bytes(include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf").to_vec(), Source::Bundled, &Limits::default()).unwrap();
    catalog.rescan();
    let settings = Rc::new(RefCell::new(FontPickerSettings::default()));
    let held = settings.clone();
    let mut filters = FontFilters::default();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { family: Some("Inter".into()), size: Some(12.0), ..CharacterValues::default() };
        let samples = [SampleText::new("hello", "Greeting", "Hello"), SampleText::new("digits", "Digits", "12345")];
        let mut settings = held.borrow_mut();
        let source = FontPickerSource::new(&catalog)
            .settings(Bind::bound(&mut settings))
            .filters(Bind::bound(&mut filters))
            .filter_layout(FilterLayout::Chips)
            .sample_texts(&samples)
            .remember_popup_size(SaveKey::new("craft_text_tests.character_font_popup"));
        CharacterControls::new("Character", &values, &[], &[]).rows(CharacterRows::PROPERTIES).font_picker(source).show(ui);
    });
    fixture.window(vec2(1000.0, 800.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
    let choice = fixture.by_label("Sample Text").expect("the Character family picker offers the sample choice");
    fixture.click(&choice).settle();
    let digits = fixture.by_label("Digits").expect("the host's sample text is offered");
    fixture.click(&digits).settle();
    assert_eq!(settings.borrow().sample_text.as_deref(), Some("digits"));
}

/// Each view with a family field says what its font picker picked, a family or the host's row, and how: an arrow key on the
/// closed field is a step, and a click in the open list picks a row.
#[cfg(feature = "font-picker")]
#[trial]
fn the_type_controls_say_how_the_family_was_picked() {
    use craft_font_manager::craft_font_catalog::{Limits, Os, Source};
    use craft_font_manager::picker::{FontPick, HostFontGroup, HostFontRow};
    use craft_font_manager::{Catalog, FontEnv};
    use craft_text::ui::character::{
        CharacterChange, FontPickerSource, FormatText, FormatTextChange, ParagraphValues, StyleAttribute, StyleOptionValues, StyleOptionsChange,
        TextStyleOptions,
    };
    use craft_text::ui::type_bar::{TypeBar, TypeBarChange};
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    #[derive(Clone, Copy, Debug)]
    enum View {
        Character,
        TypeBar,
        FormatText,
        StyleOptions,
    }

    let catalog = Arc::new(Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false));
    catalog.add_bytes(include_bytes!("../../../ui-contract/fonts/inter/Inter-Regular.ttf").to_vec(), Source::Bundled, &Limits::default()).unwrap();
    catalog.rescan();
    for view in [View::Character, View::TypeBar, View::FormatText, View::StyleOptions] {
        let picks = Rc::new(RefCell::new(Vec::new()));
        let (sink, catalog) = (picks.clone(), catalog.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { family: Some("Missing Family".into()), ..CharacterValues::default() };
            let rows = [HostFontRow::action("load", "Load font file")];
            let groups = [HostFontGroup::new(None, &rows)];
            let (paragraph, source) = (ParagraphValues::default(), FontPickerSource::new(&catalog).host(&groups));
            let inter = CharacterChange::Family("Inter".into());
            let (to_inter, host, by) = match view {
                View::Character => {
                    let out = CharacterControls::new("Character", &values, &[], &[]).font_picker(source).show(ui);
                    (out.edits.iter().any(|edit| edit.value() == Some(&inter)), out.host_picked, out.family_picked_by)
                }
                View::TypeBar => {
                    let out = TypeBar::new(&values, &paragraph, &[], &[]).font_picker(source).show(ui);
                    let inter = TypeBarChange::Character(inter);
                    (out.edits.iter().any(|edit| edit.value() == Some(&inter)), out.host_picked, out.family_picked_by)
                }
                View::FormatText => {
                    let out = FormatText::new("Format text", &values, &paragraph, &[]).font_picker(source).show(ui);
                    let inter = FormatTextChange::Character(inter);
                    let host = out.edits.iter().find_map(|edit| match edit.value() {
                        Some(FormatTextChange::HostFont(key)) => Some(key.clone()),
                        _ => None,
                    });
                    (out.edits.iter().any(|edit| edit.value() == Some(&inter)), host, out.family_picked_by)
                }
                View::StyleOptions => {
                    let mut style = StyleOptionValues::new("Emphasis", values);
                    style.included = vec![StyleAttribute::Font];
                    let out = TextStyleOptions::new("Style options", &style, &[StyleAttribute::Font], &[], &[]).font_picker(source).show(ui);
                    let inter = StyleOptionsChange::Character(inter);
                    (out.edits.iter().any(|edit| edit.value() == Some(&inter)), out.host_picked, out.family_picked_by)
                }
            };
            if to_inter || host.is_some() || by.is_some() {
                sink.borrow_mut().push((to_inter.then(|| "Inter".to_owned()).or(host), by));
            }
        });
        fixture.window(vec2(1200.0, 800.0)).settle();
        let picked = |what: &str, by: FontPick| [(Some(what.to_owned()), Some(by))];
        let field = fixture.by_label("Font family").expect("the family field");
        fixture.click(&field).settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        // The family of the text is not listed: a step up reaches the last row and a step down the first, the host's.
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(picks.take(), picked("Inter", FontPick::Step), "{view:?}: an arrow key");
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(picks.take(), picked("load", FontPick::Step), "{view:?}: an arrow key onto the host's row");
        for (label, what) in [("Inter", "Inter"), ("Load font file", "load")] {
            fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
            let row = fixture.by_label(label).expect("the row in the open list");
            fixture.click(&row).settle();
            assert_eq!(picks.take(), picked(what, FontPick::Row), "{view:?}: the row {label}");
        }
    }
}

/// The leading edits typing `text` into a Leading field shown in picas, with bare numbers read in `bare`.
fn leading_typed_in_picas(
    bare: Option<craft_ui::runtime::env::UnitKind>,
    text: &str,
    look: craft_ui::text::NumberLook,
) -> Vec<craft_text::ui::character::CharacterChange> {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(18.0), leading: Some(Leading::Fixed(36.0)), ..CharacterValues::default() };
        let picas = DocUnit::new(UnitKind::Picas, 72.0);
        let output = CharacterControls::new("Character", &values, &[], &[]).leading_unit(bare.map_or(picas, |unit| picas.bare_in(unit))).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.root_value(look);
    fixture.room(vec2(402.0, 800.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
    let leading: Vec<CharacterChange> = edits.borrow().iter().filter(|edit| matches!(edit, CharacterChange::Leading(_))).cloned().collect();
    leading
}

/// The one leading value `edits` set, whatever number of edit events carried it.
fn only_leading(edits: &[craft_text::ui::character::CharacterChange]) -> Option<Leading> {
    use craft_text::ui::character::CharacterChange;
    let mut values = edits.iter().filter_map(|edit| match edit {
        CharacterChange::Leading(leading) => Some(*leading),
        _ => None,
    });
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

#[trial]
fn character_leading_reads_a_bare_number_in_its_bare_unit() {
    use craft_ui::runtime::env::UnitKind;

    for look in [craft_ui::text::NumberLook::Centred, craft_ui::text::NumberLook::Inline, craft_ui::text::NumberLook::Plain] {
        let points = leading_typed_in_picas(Some(UnitKind::Points), "12", look);
        assert_eq!(only_leading(&points), Some(Leading::Fixed(12.0)), "a bare 12 is 12 pt when bare numbers are points: {points:?}");
        let picas = leading_typed_in_picas(None, "12", look);
        assert_eq!(only_leading(&picas), Some(Leading::Fixed(144.0)), "a bare 12 is 12 pc without a bare unit: {picas:?}");
        let typed = leading_typed_in_picas(Some(UnitKind::Points), "1 in", look);
        assert_eq!(only_leading(&typed), Some(Leading::Fixed(72.0)), "a typed unit still converts when bare numbers are points: {typed:?}");
        let shown = leading_typed_in_picas(Some(UnitKind::Points), "1 pica", look);
        assert_eq!(only_leading(&shown), Some(Leading::Fixed(12.0)), "the shown unit typed out is still picas: {shown:?}");
        let invalid = leading_typed_in_picas(Some(UnitKind::Points), "1 bogus pica", look);
        assert!(invalid.is_empty(), "an invalid length emits no leading edit: {invalid:?}");
    }
}

#[trial]
fn character_size_reads_a_bare_number_in_the_units_bare_unit() {
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    for look in [craft_ui::text::NumberLook::Centred, craft_ui::text::NumberLook::Inline, craft_ui::text::NumberLook::Plain] {
        for (text, expected) in [("12", Some(12.0)), ("1 pica", Some(12.0)), ("1 in", Some(72.0)), ("1 bogus pica", None)] {
            let edits = Rc::new(RefCell::new(Vec::new()));
            let sink = edits.clone();
            let mut fixture = Fixture::new(move |ui| {
                let values = CharacterValues { size: Some(18.0), ..CharacterValues::default() };
                let output = CharacterControls::new("Character", &values, &[], &[])
                    .unit(DocUnit::new(UnitKind::Picas, 72.0).bare_in(UnitKind::Points))
                    .show(ui);
                sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
            });
            fixture.root_value(look);
            fixture.room(vec2(402.0, 800.0)).settle();
            let size = fixture.by_label("Font size").expect("the font-size field");
            fixture.click(&size).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Enter, Modifiers::NONE).settle();
            let sizes: Vec<f32> =
                edits.borrow().iter().filter_map(|edit| if let CharacterChange::Size(points) = edit { Some(*points) } else { None }).collect();
            if let Some(expected) = expected {
                assert!(!sizes.is_empty() && sizes.iter().all(|&points| points == expected), "{look:?}, {text}: {sizes:?}");
            } else {
                assert!(sizes.is_empty(), "an invalid length emits no size edit: {sizes:?}");
            }
        }
    }
}

#[trial]
fn character_fields_are_readable_when_the_panel_is_narrowed() {
    let mut fixture = Fixture::new(|ui| {
        let values =
            CharacterValues { size: Some(144.0), leading: Some(Leading::Auto), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        CharacterControls::new("Character", &values, &[], &[]).show(ui);
    });

    for (step, width) in [402.0, 222.0, 402.0].into_iter().enumerate() {
        fixture.room(vec2(width, 500.0)).settle();
        let size = fixture.by_label("Font size").expect("the font-size field is shown").rect;
        let leading = fixture.by_label("Leading").expect("the leading field is shown").rect;
        for value in ["144", "(Auto)", "Metrics"] {
            let text = fixture
                .texts()
                .iter()
                .find(|run| run.text == value)
                .unwrap_or_else(|| panic!("{value} is painted at {width} pt (resize step {step})"));
            assert!(!text.elided && text.clip.expand(0.5).contains_rect(text.rect), "{value} fits inside its field at {width} pt: {text:?}");
        }
        if width == 222.0 {
            assert!(size.bottom() <= leading.top(), "the two fields stack at {width} pt");
        } else {
            assert!(size.right() <= leading.left(), "the two fields sit side by side at {width} pt");
        }
    }
}

#[trial]
fn character_hover_previews_size_in_points_and_style_without_editing() {
    use craft_behavior::{EditEvent, Preview};
    use craft_text::ui::{DocUnit, character::CharacterChange};
    use craft_ui::runtime::env::UnitKind;
    use egui::{Event, Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sizes = Rc::new(RefCell::new(Vec::new()));
    let styles = Rc::new(RefCell::new(Vec::new()));
    let ids = Rc::new(RefCell::new((None, None)));
    let (edits, shown_size, shown_style, owners) = (changes.clone(), sizes.clone(), styles.clone(), ids.clone());
    let mut fixture = Fixture::new(move |ui| {
        let available = ["Regular".to_owned(), "Bold".to_owned(), "Italic".to_owned()];
        let values = CharacterValues { size: Some(20.0), style: Some(available[0].clone()), ..CharacterValues::default() };
        let out = CharacterControls::new("Character", &values, &[], &available)
            .rows(CharacterRows::PROPERTIES)
            .unit(DocUnit::new(UnitKind::Pixels, 144.0))
            .preview_font_choices(true)
            .show(ui);
        if out.preview_size != Preview::Unchanged {
            shown_size.borrow_mut().push(out.preview_size);
        }
        if out.preview_face_style != Preview::Unchanged {
            shown_style.borrow_mut().push(out.preview_face_style);
        }
        *owners.borrow_mut() = (out.size_picker, out.style_picker);
        edits.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(402.0, 800.0)).settle();
    let (size_owner, style_owner) = *ids.borrow();
    assert!(size_owner.is_some() && style_owner.is_some() && size_owner != style_owner);

    let size = fixture.by_label("Font size").expect("the font-size field");
    fixture.click(&size).key(Key::ArrowDown, Modifiers::ALT).settle();
    let preset = fixture.by_label("24 px").expect("the preset at twice the document-point size");
    fixture.frame(vec![Event::PointerMoved(preset.center())]).settle();
    let expected_points = 12.0;
    assert_eq!(sizes.borrow().as_slice(), &[Preview::Shows(expected_points)]);
    assert!(changes.borrow().is_empty(), "hover does not edit size");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(sizes.borrow().last(), Some(&Preview::Ended));
    assert!(changes.borrow().is_empty(), "Escape restores the committed size without an edit");

    let style = fixture.by_label("Style").expect("the style dropdown");
    fixture.click(&style).settle();
    let bold = fixture.by_label("Bold").expect("the Bold option");
    fixture.frame(vec![Event::PointerMoved(bold.center())]).settle();
    assert_eq!(styles.borrow().as_slice(), &[Preview::Shows("Bold".to_owned())]);
    assert!(changes.borrow().is_empty(), "hover does not edit style");
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert!(changes.borrow().is_empty(), "moving to another style by keyboard keeps the document unchanged");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(styles.borrow().last(), Some(&Preview::Ended));
    assert!(
        matches!(
            changes.borrow().as_slice(),
            [EditEvent::Set { after: CharacterChange::Style(style), .. }] if style == "Italic"
        ),
        "only the activated style is committed"
    );
}

#[trial]
fn the_properties_rows_leave_out_baseline_shift_and_the_style_toggles() {
    for (rows, shown) in [(CharacterRows::default(), true), (CharacterRows::PROPERTIES, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size: Some(12.0), ..CharacterValues::default() };
            CharacterControls::new("Character", &values, &[], &[]).rows(rows).show(ui);
        });
        fixture.room(vec2(402.0, 800.0)).settle();
        assert!(fixture.by_label("Font size").is_some(), "the size field is shown with {rows:?}");
        for label in ["Baseline shift", "All Caps"] {
            assert_eq!(fixture.by_label(label).is_some(), shown, "{label} shown with {rows:?}");
        }
    }
}

/// The Tsume row stands alone between Kerning and the scales, as wide as Kerning, without the Insert Aki fields
/// (PhotoCraft #32330).
#[trial]
fn the_tsume_row_stands_alone_under_kerning() {
    let mut fixture = Fixture::new(|ui| {
        let values = CharacterValues { tsume: Some(0.0), ..CharacterValues::default() };
        CharacterControls::new("Character", &values, &[], &[]).rows(CharacterRows::default() | CharacterRows::TSUME).show(ui);
    });
    fixture.room(vec2(402.0, 1200.0)).settle();
    assert!(fixture.by_label("Insert Aki Left").is_none() && fixture.by_label("Insert Aki Right").is_none());
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let (kerning, tsume) = (rect("Kerning"), rect("Tsume"));
    assert!((tsume.left() - kerning.left()).abs() < 0.5 && (tsume.width() - kerning.width()).abs() < 0.5, "{tsume} under {kerning}");
    assert!(kerning.bottom() <= tsume.top(), "{tsume} is below {kerning}");
    for scale in ["Vertical scale", "Horizontal scale"] {
        assert!(tsume.bottom() <= rect(scale).top(), "{scale} is below the row");
    }
}

/// A value typed into a number field and not yet committed belongs to the edit target it was typed for: when the
/// target changes, the controls drop it, though the new target has the same values, and Enter commits nothing.
#[trial]
fn changing_the_edit_target_drops_an_unfinished_value_in_every_number_field() {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let rows =
        CharacterRows::default().with(CharacterRows::ROTATION, true).with(CharacterRows::EAST_ASIAN, true).with(CharacterRows::MIDDLE_EASTERN, true);
    let values = CharacterValues {
        size: Some(12.0),
        leading: Some(Leading::Fixed(20.0)),
        kerning: Some(Kerning::Manual(10.0)),
        tracking: Some(10.0),
        vertical_scale: Some(100.0),
        horizontal_scale: Some(100.0),
        baseline_shift: Some(2.0),
        rotation: Some(5.0),
        aki_left: Some(10.0),
        aki_right: Some(10.0),
        tsume: Some(10.0),
        diacritic_x: Some(10.0),
        diacritic_y: Some(10.0),
        ..CharacterValues::default()
    };
    let labels = [
        "Font size",
        "Leading",
        "Kerning",
        "Tracking",
        "Vertical scale",
        "Horizontal scale",
        "Baseline shift",
        "Rotation",
        "Insert Aki Left",
        "Insert Aki Right",
        "Tsume",
        "Horizontal Diacritic Position",
        "Vertical Diacritic Position",
    ];
    for label in labels {
        let target = Rc::new(Cell::new(0_u32));
        let edits: Rc<RefCell<Vec<(u32, CharacterChange)>>> = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, sink, shown_values) = (target.clone(), edits.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let out = CharacterControls::new("Character", &shown_values, &[], &[]).rows(rows).edit_target(current).show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()).map(|change| (current, change)));
        });
        fixture.room(vec2(402.0, 1200.0)).settle();
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the typed value is shown");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "3+"), "{label}: the new target drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*edits.borrow(), [], "{label}: Enter commits nothing to the new target");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("3+1").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(edits.borrow().iter().map(|(at, _)| *at).collect::<Vec<_>>(), [1], "{label}: a value typed for the new target commits to it");
    }
}

/// The controls' edit target reaches the number fields of the variable-font axes, shown as sliders or behind their
/// button: a value typed into one and not yet committed is dropped when the target changes, and Enter commits nothing.
#[cfg(feature = "font-picker")]
#[trial]
fn changing_the_edit_target_drops_an_unfinished_axis_value() {
    use craft_font_manager::axes::FontAxis;
    use craft_text::ui::character::{AxesLayout, CharacterChange, FaceAxes};
    use craft_ui::contract::Role;
    use egui::{Key, Modifiers};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    for layout in [AxesLayout::Sliders, AxesLayout::Button] {
        let target = Rc::new(Cell::new(0_u32));
        let edits: Rc<RefCell<Vec<(u32, CharacterChange)>>> = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, sink) = (target.clone(), edits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let values = CharacterValues { axes: Some(vec![(*b"wght", 400.0)]), ..CharacterValues::default() };
            let axes = [FontAxis::new(*b"wght", "Weight", 100.0, 400.0, 900.0)];
            let out = CharacterControls::new("Character", &values, &[], &[])
                .axes(FaceAxes::new(&axes, &[]))
                .axes_layout(layout)
                .edit_target(current)
                .show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()).map(|change| (current, change)));
        });
        fixture.room(vec2(402.0, 1200.0)).settle();
        if matches!(layout, AxesLayout::Button) {
            let button = fixture.by_label("Variable Font").unwrap_or_else(|| panic!("the axes button is shown"));
            fixture.click(&button).settle();
        }
        let weight = {
            let tree = fixture.tree();
            let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Weight") && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
            key.and_then(|key| fixture.target(key)).unwrap_or_else(|| panic!("{layout:?}: the Weight field is shown"))
        };
        fixture.click(&weight).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("500+").settle();
        assert!(fixture.texts().iter().any(|text| text.text == "500+"), "{layout:?}: the typed value is shown");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|text| text.text == "500+"), "{layout:?}: the new target drops the typed value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*edits.borrow(), [], "{layout:?}: Enter commits nothing to the new target");

        fixture.key(Key::A, Modifiers::COMMAND).type_text("500+10").key(Key::Enter, Modifiers::NONE).settle();
        let committed: Vec<(u32, CharacterChange)> = edits.borrow().clone();
        assert_eq!(committed, [(1, CharacterChange::Axes(vec![(*b"wght", 510.0)]))], "{layout:?}: a value typed for the new target commits to it");
    }
}

/// `axes_optical_size` reaches the axes in both layouts: with `OpticalSize::Slider` the face's `opsz` axis gets a number
/// field whose value comes back as an axes change. Without the setter, and with `OpticalSize::FontSize`, it gets none
/// while Weight keeps its field.
#[cfg(feature = "font-picker")]
#[trial]
fn the_optical_size_axis_shows_when_the_host_asks() {
    use craft_font_manager::axes::{FontAxis, OpticalSize};
    use craft_text::ui::character::{AxesLayout, CharacterChange, FaceAxes};
    use craft_ui::contract::Role;
    use egui::{Key, Modifiers};
    use std::cell::RefCell;
    use std::rc::Rc;

    for layout in [AxesLayout::Sliders, AxesLayout::Button] {
        for optical_size in [None, Some(OpticalSize::FontSize), Some(OpticalSize::Slider)] {
            let edits: Rc<RefCell<Vec<CharacterChange>>> = Rc::new(RefCell::new(Vec::new()));
            let sink = edits.clone();
            let mut fixture = Fixture::new(move |ui| {
                let values = CharacterValues { axes: Some(vec![(*b"wght", 600.0)]), ..CharacterValues::default() };
                let axes = [FontAxis::new(*b"wght", "", 100.0, 400.0, 900.0), FontAxis::new(*b"opsz", "", 8.0, 14.0, 144.0)];
                let mut controls = CharacterControls::new("Character", &values, &[], &[]).axes(FaceAxes::new(&axes, &[])).axes_layout(layout);
                if let Some(optical_size) = optical_size {
                    controls = controls.axes_optical_size(optical_size);
                }
                let out = controls.show(ui);
                sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
            });
            fixture.room(vec2(402.0, 1200.0)).settle();
            if matches!(layout, AxesLayout::Button) {
                let button = fixture.by_label("Variable Font").unwrap_or_else(|| panic!("the axes button is shown"));
                fixture.click(&button).settle();
            }
            let field = |fixture: &Fixture, name: &str| {
                let tree = fixture.tree();
                let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) == Some(Role::SPIN_BUTTON));
                key.and_then(|key| fixture.target(key))
            };
            assert!(field(&fixture, "Weight").is_some(), "{layout:?} {optical_size:?}: Weight has a number field");
            if optical_size != Some(OpticalSize::Slider) {
                let tree = fixture.tree();
                let named = tree.keys().into_iter().any(|key| tree.name_of(key) == Some("Optical size"));
                assert!(!named, "{layout:?} {optical_size:?}: the optical size has no slider or field");
                continue;
            }
            let at = field(&fixture, "Optical size").unwrap_or_else(|| panic!("{layout:?}: the optical size has a number field when the host asks"));
            fixture.click(&at).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text("36").key(Key::Enter, Modifiers::NONE).settle();
            let edits = edits.borrow();
            let Some(CharacterChange::Axes(coordinates)) = edits.last() else {
                panic!("{layout:?}: the last edit commits axis coordinates");
            };
            assert_eq!(coordinates.len(), 2, "{layout:?}: the edit commits exactly two axis coordinates");
            assert!(coordinates.contains(&(*b"wght", 600.0)), "{layout:?}: the edit preserves the weight coordinate");
            assert!(coordinates.contains(&(*b"opsz", 36.0)), "{layout:?}: the edit commits the typed optical size coordinate");
        }
    }
}

/// Edges closer than this are the same edge.
const EDGE: f32 = 0.5;

#[trial]
fn character_fields_line_up_in_their_columns_at_every_width_and_text_size() {
    let families = vec!["Inter".to_owned()];
    let styles = vec!["Regular".to_owned()];
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues {
            family: Some("Inter".to_owned()),
            style: Some("Regular".to_owned()),
            size: Some(12.0),
            leading: Some(Leading::Auto),
            kerning: Some(Kerning::Metrics),
            ..CharacterValues::default()
        };
        CharacterControls::new("Character", &values, &families, &styles).show(ui);
    });
    let left = ["Font size", "Kerning", "Vertical scale", "Baseline shift"];
    let right = ["Leading", "Tracking", "Horizontal scale"];
    let across = ["Font family", "Style"];

    for text_size in [TextSize::Small, TextSize::Large] {
        fixture.text_size(text_size);
        for width in [222.0, 300.0, 340.0, 402.0, 520.0] {
            fixture.room(vec2(width, 900.0)).settle();
            let at = format!("at {width} pt, {text_size:?} text");
            let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown {at}")).rect;
            let same = |a: f32, b: f32| (a - b).abs() <= EDGE;
            let size = rect("Font size");
            let leading = rect("Leading");
            let lined_up = |labels: &[&str], column: Rect| {
                for label in labels {
                    let field = rect(label);
                    assert!(
                        same(field.left(), column.left()) && same(field.right(), column.right()),
                        "{label} {field:?} spans its column {column:?} {at}"
                    );
                }
            };
            let full = Rect::from_x_y_ranges(size.left()..=leading.right(), size.y_range());
            if size.bottom() <= leading.top() {
                // One column: every field spans it.
                lined_up(&left, size);
                lined_up(&right, size);
                lined_up(&across, size);
                assert!(same(rect("Text color").right(), size.right()), "the colour well ends at the column's end {at}");
            } else {
                assert!(size.right() <= leading.left(), "the columns do not overlap {at}");
                lined_up(&left, size);
                lined_up(&right, leading);
                lined_up(&across, full);
                assert!(same(rect("Text color").right(), leading.right()), "the colour well ends at the right column's end {at}");
            }
            assert!(full.right() <= size.left() + width + EDGE, "no field runs past the panel {at}");
            for value in ["12", "Metrics"] {
                let text = fixture.texts().iter().find(|run| run.text == value).unwrap_or_else(|| panic!("{value} is painted {at}")).clone();
                assert!(!text.elided && text.clip.expand(EDGE).contains_rect(text.rect), "{value} fits inside its field {at}: {text:?}");
            }
        }
    }
}

/// A container measured around the controls and then shown at the measured width, as a pop-out shows its body: the
/// controls' group spans the room, so the fields that fill it are inside the group and not cut at its edge.
#[trial]
fn character_fields_stay_inside_the_controls_in_a_measured_container() {
    use craft_behavior::Proposal;
    use craft_ui::contract::{Props as _, ShowContainer as _};
    use craft_ui::layout_components::Stack;

    const WIDTH: f32 = 290.0;
    let families = vec!["Inter".to_owned()];
    let styles = vec!["Regular".to_owned()];
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues {
            family: Some("Inter".to_owned()),
            style: Some("Regular".to_owned()),
            size: Some(12.0),
            leading: Some(Leading::Auto),
            kerning: Some(Kerning::Metrics),
            ..CharacterValues::default()
        };
        let controls = |ui: &mut egui::Ui| {
            CharacterControls::new("Character", &values, &families, &styles).show(ui);
        };
        let _ = Stack::new().id_salt("measured").measure_in(ui, Proposal::Width(WIDTH), |ui, _| controls(ui));
        let room = Rect::from_min_size(ui.max_rect().min, vec2(WIDTH, 2000.0));
        Stack::new().id_salt("measured").fill_width().show_at(ui, room, |ui, _| controls(ui));
    });
    fixture.room(vec2(800.0, 2000.0)).settle();
    let group = fixture.by_label("Character").expect("the controls' group is shown").rect;
    assert!(group.width() >= WIDTH - EDGE, "the controls span the {WIDTH} pt room: {group:?}");
    for label in ["Font family", "Style", "Font size", "Leading", "Kerning", "Tracking", "Horizontal scale"] {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
        assert!(group.expand(EDGE).contains_rect(field), "{label} {field:?} is inside the controls {group:?}");
    }
}

/// The text runs painted inside the field named `label`, and the field's accessible value.
fn shown_in_field(fixture: &Fixture, label: &str) -> (Vec<String>, Option<String>) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field is shown"));
    let texts = fixture.texts().iter().filter(|run| field.rect.contains_rect(run.rect) && !run.text.is_empty()).map(|run| run.text.clone()).collect();
    (texts, fixture.tree().value_of(field.node).map(str::to_owned))
}

/// A layer at 48 pt with auto leading reads "(Auto)" in the leading field, not the worked-out 57.6 pt; a fixed
/// leading still reads its number.
#[trial]
fn auto_leading_reads_auto_in_the_leading_field() {
    let shown = |leading: Leading| {
        let values = CharacterValues { size: Some(48.0), leading: Some(leading), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let mut fixture = Fixture::new(move |ui| {
            CharacterControls::new("Character", &values, &[], &[]).show(ui);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        shown_in_field(&fixture, "Leading")
    };

    let (texts, value) = shown(Leading::Auto);
    assert!(texts.iter().any(|text| text == "(Auto)"), "auto leading reads (Auto): {texts:?}");
    assert!(!texts.iter().any(|text| text.contains("57")), "auto leading does not show the worked-out number: {texts:?}");
    assert_eq!(value.as_deref(), Some("(Auto)"), "a screen reader reads (Auto) too");

    let (texts, _) = shown(Leading::Fixed(60.0));
    assert!(texts.iter().any(|text| text == "60"), "a fixed leading shows its number: {texts:?}");
    assert!(!texts.iter().any(|text| text.contains("Auto")), "a fixed leading does not read Auto: {texts:?}");
}

/// Focus on the "(Auto)" field starts the edit from the worked-out number, as before, and a typed number sets a
/// fixed leading.
#[trial]
fn a_number_typed_over_auto_leading_sets_a_fixed_leading() {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(48.0), leading: Some(Leading::Auto), ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field");
    fixture.click(&leading).settle();
    let (_, value) = shown_in_field(&fixture, "Leading");
    // The decimal separator is the locale's ("57,6" in German).
    assert_eq!(value.map(|value| value.replace(',', ".")).as_deref(), Some("57.6"), "focus edits from the worked-out number");

    fixture.key(Key::A, Modifiers::COMMAND).type_text("30").key(Key::Enter, Modifiers::NONE).settle();
    assert!(edits.borrow().contains(&CharacterChange::Leading(Leading::Fixed(30.0))), "a typed number sets a fixed leading: {:?}", edits.borrow());
}

/// The Digits select shows only for an app that passes its digit styles, and a pick reports the app's tag.
#[trial]
fn the_digits_select_reports_the_picked_tag() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_text::ui::character::CharacterChange;

    let values = CharacterValues { digits: Some("western".to_owned()), ..CharacterValues::default() };
    let plain = values.clone();
    let shown = Fixture::new(move |ui| {
        CharacterControls::new("Character", &plain, &[], &[]).show(ui);
    });
    assert!(shown.by_label("Digits").is_none(), "no Digits row without the app's styles");

    let digits: Vec<(String, String)> = [("western", "Western"), ("devanagari", "Devanagari")].map(|(t, n)| (t.to_owned(), n.to_owned())).to_vec();
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let picking = values;
    let mut fixture = Fixture::new(move |ui| {
        let out = CharacterControls::new("Character", &picking, &[], &[]).digits(&digits).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.idle(10);
    let select = fixture.by_label("Digits").expect("the Digits row is shown");
    fixture.click(&select).idle(10);
    let entry = fixture.by_label("Devanagari").expect("the app's styles are offered");
    fixture.click(&entry).idle(10);
    let picked: Vec<CharacterChange> = edits.borrow().iter().filter_map(|e| e.value().cloned()).collect();
    assert_eq!(picked, vec![CharacterChange::Digits("devanagari".to_owned())]);
}

/// The Character panel's OpenType buttons drawn in the latest frame, in the order of their row: the
/// framework's eight first, then any the host contributes.
fn opentype_row(fixture: &Fixture, names: &[&str]) -> Vec<(String, egui::Rect)> {
    let tree = fixture.tree();
    let mut buttons: Vec<(String, egui::Rect)> = tree
        .keys()
        .into_iter()
        .filter(|key| tree.role_of(*key) == Some(craft_ui::contract::Role::BUTTON))
        .filter_map(|key| {
            let name = tree.name_of(key)?;
            if names.contains(&name) { Some((name.to_owned(), tree.bounds_of(key)?)) } else { None }
        })
        .collect();
    buttons.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y).then(a.1.min.x.total_cmp(&b.1.min.x)));
    buttons
}

/// The eight framework OpenType rows and their state are what a host that contributes no rows draws.
#[trial]
fn a_host_that_contributes_no_opentype_rows_draws_the_framework_eight() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::OPENTYPE_FEATURES;

    let names = [
        "Standard Ligatures",
        "Contextual Alternates",
        "Discretionary Ligatures",
        "Swash",
        "Stylistic Alternates",
        "Titling Alternates",
        "Ordinals",
        "Fractions",
    ];
    let values = CharacterValues { opentype: vec!["liga", "salt"], ..CharacterValues::default() };
    let mut fixture = Fixture::new(move |ui| {
        CharacterControls::new("Character", &values, &[], &[]).show(ui);
    });
    fixture.room(vec2(800.0, 900.0)).settle();

    let drawn = opentype_row(&fixture, &names);
    assert_eq!(drawn.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), names.to_vec(), "the eight rows, in Photoshop's order");
    let tree = fixture.tree();
    for (name, tag) in names.iter().zip(OPENTYPE_FEATURES) {
        let on = tag == "liga" || tag == "salt";
        let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some(name)).unwrap_or_else(|| panic!("{name} is drawn"));
        assert_eq!(tree.toggled_of(key), Some(Mixed::Same(on)), "{name} shows the state of its tag {tag}");
    }
}

/// A host contributes OpenType rows: they draw after the framework's eight, in the host's order, with
/// the host's own state, and pressing one reports the change the HOST chose - not one the framework
/// maps for it.
#[trial]
fn a_host_adds_opentype_rows_after_the_framework_eight() {
    use craft_text::ui::character::{CharacterChange, OpenTypeRow};

    let edits: std::rc::Rc<std::cell::RefCell<Vec<CharacterChange>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { opentype: vec!["liga"], ..CharacterValues::default() };
        let rows = vec![
            OpenTypeRow::new("hkna", "Kana", "text")
                .on(Some(false))
                .change(|on| CharacterChange::Digits(if on { "devanagari".to_owned() } else { "western".to_owned() })),
            OpenTypeRow::new("ital", "Roman Italics", "text_italic").on(Some(true)),
        ];
        let out = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(out.edits.into_iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(vec2(800.0, 900.0)).settle();

    let framework = [
        "Standard Ligatures",
        "Contextual Alternates",
        "Discretionary Ligatures",
        "Swash",
        "Stylistic Alternates",
        "Titling Alternates",
        "Ordinals",
        "Fractions",
    ];
    let expected: Vec<&str> = framework.iter().copied().chain(["Kana", "Roman Italics"]).collect();
    let drawn = opentype_row(&fixture, &expected);
    assert_eq!(
        drawn.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        expected,
        "the host's rows come after the framework's, in the host's order"
    );

    let kana = fixture.by_label("Kana").expect("the host's Kana row is drawn");
    fixture.click(&kana).settle();
    assert_eq!(
        *edits.borrow(),
        vec![CharacterChange::Digits("devanagari".to_owned())],
        "pressing the host's row reports the change the host's callback returned, not a framework OpenType change"
    );
}

/// A host row whose state is mixed (None): what it draws, what AccessKit reports, and what its
/// callback receives when pressed from the mixed state.
#[trial]
fn a_host_opentype_row_with_a_mixed_state_shows_mixed_and_presses_to_on() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::{CharacterChange, OpenTypeRow};

    let edits: std::rc::Rc<std::cell::RefCell<Vec<CharacterChange>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues::default();
        let rows = vec![
            OpenTypeRow::new("hkna", "Kana", "text")
                .on(None)
                .change(|on| CharacterChange::Digits(if on { "devanagari".to_owned() } else { "western".to_owned() })),
        ];
        let out = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(vec2(800.0, 900.0)).settle();

    let row = fixture.by_label("Kana").expect("the host's mixed row is drawn");
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Kana")).expect("the host's row is in the tree");
    assert!(!tree.is_disabled_key(key), "a mixed host row is enabled");
    assert_eq!(tree.toggled_of(key), Some(Mixed::Mixed), "AccessKit reports the host row as mixed");
    fixture.click(&row).settle();
    assert_eq!(
        *edits.borrow(),
        vec![CharacterChange::Digits("devanagari".to_owned())],
        "pressing the mixed host row reports one change: the callback gets on = true"
    );
}

/// The keyboard arm of a host row: a greyed one reports nothing to Space, Enter or the AccessKit
/// action, while an enabled one takes the same action.
#[trial]
fn a_disabled_host_opentype_row_takes_no_keyboard_or_access_action() {
    use craft_text::ui::character::{CharacterChange, OpenTypeRow};
    use craft_ui::testing::focus::AccessActionKind;
    use egui::Key;

    let edits: std::rc::Rc<std::cell::RefCell<Vec<CharacterChange>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues::default();
        let rows = vec![
            OpenTypeRow::new("hkna", "Kana", "text").on(Some(false)),
            OpenTypeRow::new("palt", "Proportional Metrics", "text").on(Some(true)).disabled("Not available"),
        ];
        let out = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(vec2(800.0, 900.0)).settle();

    let disabled = fixture.by_label("Proportional Metrics").expect("the disabled host row is drawn");
    let tree = fixture.tree();
    let disabled_key =
        tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Proportional Metrics")).expect("the disabled row is in the tree");
    fixture.access(AccessActionKind::Focus, &disabled).settle();
    assert_eq!(fixture.tree().focused_key(), disabled_key, "the platform can move focus to the greyed row");
    fixture.key(Key::Space, egui::Modifiers::NONE).settle();
    fixture.key(Key::Enter, egui::Modifiers::NONE).settle();
    fixture.access(AccessActionKind::Click, &disabled).settle();
    assert_eq!(*edits.borrow(), [], "the greyed host row reports nothing to Space, Enter or the access action");

    let kana = fixture.by_label("Kana").expect("the enabled host row is drawn");
    fixture.access(AccessActionKind::Click, &kana).settle();
    assert_eq!(*edits.borrow(), vec![CharacterChange::opentype("hkna", true)], "the enabled host row takes the same access action");
}

/// A host's row that is unavailable draws greyed with its own checked state and reports nothing when
/// clicked.
#[trial]
fn a_disabled_host_opentype_row_shows_its_state_and_reports_nothing() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::{CharacterChange, OpenTypeRow};

    let edits: std::rc::Rc<std::cell::RefCell<Vec<CharacterChange>>> = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues::default();
        let rows = vec![OpenTypeRow::new("palt", "Proportional Metrics", "text").on(Some(true)).disabled("Not available")];
        let out = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(out.edits.into_iter().filter_map(|event| event.value().cloned()));
    });
    fixture.room(vec2(800.0, 900.0)).settle();

    let row = fixture.by_label("Proportional Metrics").expect("the host's row is drawn");
    let tree = fixture.tree();
    let key = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Proportional Metrics")).expect("the host's row is in the tree");
    assert!(tree.is_disabled_key(key), "the host's row is greyed");
    assert_eq!(tree.toggled_of(key), Some(Mixed::Same(true)), "the host's row shows its checked state while greyed");
    fixture.click(&row).settle();
    assert_eq!(*edits.borrow(), [], "a greyed host row reports nothing");
}

/// Several layers with auto leading and different sizes: the leading is Auto, not mixed, so the leading field reads
/// "(Auto)" while the size field reads Mixed, as it does over one size.
#[trial]
fn auto_leading_over_a_mixed_size_reads_auto() {
    let shown_in = |size: Option<f32>| {
        let values = CharacterValues { size, leading: Some(Leading::Auto), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let mut fixture = Fixture::new(move |ui| {
            CharacterControls::new("Character", &values, &[], &[]).show(ui);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let in_field = |label: &str| {
            let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field is shown")).rect;
            let texts = fixture.texts();
            texts.iter().filter(|run| field.contains_rect(run.rect) && !run.text.is_empty()).map(|run| run.text.clone()).collect::<Vec<_>>()
        };
        (in_field("Font size"), in_field("Leading"))
    };
    let (size, leading) = shown_in(None);
    assert!(size.iter().any(|text| text == "Mixed"), "the size reads Mixed: {size:?}");
    assert!(leading.iter().any(|text| text == "(Auto)"), "the leading reads (Auto): {leading:?}");
    assert!(!leading.iter().any(|text| text == "Mixed" || text == "pt"), "the leading reads no Mixed and no unit: {leading:?}");
    let (size, leading) = shown_in(Some(36.0));
    assert!(!size.iter().any(|text| text == "Mixed"), "one size does not read Mixed: {size:?}");
    assert!(leading.iter().any(|text| text == "(Auto)"), "one size reads (Auto) too: {leading:?}");
}

/// A number typed into the "(Auto)" leading field over a mixed size sets a fixed leading.
#[trial]
fn a_number_typed_over_auto_leading_at_a_mixed_size_sets_a_fixed_leading() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let values = CharacterValues { size: None, leading: Some(Leading::Auto), ..CharacterValues::default() };
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field is shown");
    fixture.click(&leading).settle();
    fixture.type_text("30").key(Key::Enter, Modifiers::NONE).settle();
    let changes: Vec<CharacterChange> = edits.borrow().iter().filter_map(|e| e.value().cloned()).collect();
    assert!(changes.contains(&CharacterChange::Leading(Leading::Fixed(30.0))), "typing 30 sets a fixed leading: {changes:?}");
}

/// The Auto leading over a mixed size is the edit's before: a number typed over it, and an edit cancelled over it,
/// report Auto, not a fixed 0 pt.
#[trial]
fn an_edit_over_auto_leading_reports_auto_as_its_before() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let befores = |finish: Key| {
        let values = CharacterValues { size: None, leading: Some(Leading::Auto), ..CharacterValues::default() };
        let edits = Rc::new(RefCell::new(Vec::new()));
        let sink = edits.clone();
        let mut fixture = Fixture::new(move |ui| {
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            sink.borrow_mut().extend(out.edits);
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let leading = fixture.by_label("Leading").expect("the leading field is shown");
        fixture.click(&leading).settle();
        fixture.type_text("30").key(finish, Modifiers::NONE).settle();
        let befores: Vec<Mixed<CharacterChange>> = edits
            .borrow()
            .iter()
            .filter_map(|event| match event {
                EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before.clone()),
                EditEvent::Cancel { before, .. } => before.clone(),
                _ => None,
            })
            .filter(|before| matches!(before, Mixed::Same(CharacterChange::Leading(_))))
            .collect();
        befores
    };
    for finish in [Key::Enter, Key::Escape] {
        let befores = befores(finish);
        assert!(!befores.is_empty(), "{finish:?}: the edit reports its before");
        assert!(
            befores.iter().all(|before| *before == Mixed::Same(CharacterChange::Leading(Leading::Auto))),
            "{finish:?}: the before is Auto: {befores:?}"
        );
    }
}

/// The Character panel over Auto leading at `size`, with a caller that applies every leading event it reports (a live
/// update, a commit, a set, and a cancel's before) and shows the leading it then holds. `drive` edits the leading
/// field; the result is the events and the leading the caller holds after them.
fn applied_leading_edit(
    size: Option<f32>,
    drive: impl FnOnce(&mut Fixture),
) -> (Vec<craft_behavior::EditEvent<craft_text::ui::character::CharacterChange>>, Leading) {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;

    let held = Rc::new(Cell::new(Leading::Auto));
    let edits = Rc::new(RefCell::new(Vec::new()));
    let (holds, sink) = (held.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size, leading: Some(holds.get()), ..CharacterValues::default() };
        let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
        for event in out.edits {
            let landed = match &event {
                EditEvent::Cancel { before: Some(Mixed::Same(CharacterChange::Leading(before))), .. } => Some(*before),
                event => match event.value() {
                    Some(CharacterChange::Leading(leading)) => Some(*leading),
                    _ => None,
                },
            };
            if let Some(landed) = landed {
                holds.set(landed);
            }
            sink.borrow_mut().push(event);
        }
    });
    fixture.room(vec2(402.0, 600.0)).settle();
    let leading = fixture.by_label("Leading").expect("the leading field is shown");
    fixture.click(&leading).settle();
    drive(&mut fixture);
    let events = edits.borrow().clone();
    (events, held.get())
}

/// Typing a number over Auto leading and clearing it again proposes nothing for the blank: Enter on it commits no
/// leading (the blank is no value, so the edit stays open to correct). The emptied field puts back the leading it showed
/// before the typing, taking back the fixed leading the caller applied on the way, and Escape then ends the gesture at
/// Auto.
/// With a mixed size and with one size (both read "(Auto)"; at one 36 pt size the edit starts from 36 × 120 % = 43.2).
#[trial]
fn a_cleared_edit_over_auto_leading_ends_back_at_auto() {
    use craft_behavior::EditEvent;
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    for size in [None, Some(36.0)] {
        let (events, held) = applied_leading_edit(size, |fixture| {
            fixture.type_text("30").settle();
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
        });
        assert!(
            events.iter().all(|event| !matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. })),
            "{size:?}: the blank commits nothing: {events:?}"
        );
        assert!(matches!(events.last(), Some(EditEvent::Update { .. })), "{size:?}: the edit stays open on the blank: {events:?}");
        let fixed =
            |event: &EditEvent<CharacterChange>| matches!(event, EditEvent::Update { value: CharacterChange::Leading(Leading::Fixed(30.0)), .. });
        assert!(events.iter().any(fixed), "{size:?}: the live update applied before the blank: {events:?}");
        // The emptied field puts back the value it held before the typing: Auto over a mixed size, the 43.2 pt it edits from for
        // Auto at one 36 pt size (the same line spacing); the edit's before stays Auto, so Escape below ends at Auto.
        let shown = if size.is_some() { Leading::Fixed(43.2) } else { Leading::Auto };
        assert_eq!(held, shown, "{size:?}: the emptied field puts back the leading shown before the typing: {events:?}");

        let (events, held_after_escape) = applied_leading_edit(size, |fixture| {
            fixture.type_text("30").settle();
            fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        });
        assert!(matches!(events.last(), Some(EditEvent::Cancel { .. })), "{size:?}: Escape ends the gesture: {events:?}");
        assert_eq!(held_after_escape, Leading::Auto, "{size:?}: the leading is Auto again: {events:?}");
    }
}

/// Once a caller has applied a live update (Auto, then a fixed 30 pt), the gesture still ends with Auto as its before:
/// Escape takes the leading back to Auto, and Enter commits 30 pt over Auto, not over the fixed 43.2 pt the field edits from
/// for Auto at one size.
#[trial]
fn an_edit_after_a_live_update_keeps_auto_as_its_before() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let auto = Mixed::Same(CharacterChange::Leading(Leading::Auto));
    for size in [None, Some(36.0)] {
        for (finish, ends_at) in [(Key::Escape, Leading::Auto), (Key::Enter, Leading::Fixed(30.0))] {
            let (events, held) = applied_leading_edit(size, |fixture| {
                fixture.key(Key::A, Modifiers::COMMAND).type_text("30").settle();
                fixture.key(finish, Modifiers::NONE).settle();
            });
            assert!(
                events.iter().any(|event| matches!(event, EditEvent::Update { .. })),
                "{size:?} {finish:?}: the caller applied a live update: {events:?}"
            );
            let terminal = events.iter().rev().find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }));
            let before = match terminal {
                Some(EditEvent::Commit { before, .. }) => Some(before.clone()),
                Some(EditEvent::Cancel { before, .. }) => before.clone(),
                _ => None,
            };
            assert_eq!(before, Some(auto.clone()), "{size:?} {finish:?}: the gesture ends with Auto as its before: {events:?}");
            assert_eq!(held, ends_at, "{size:?} {finish:?}: {events:?}");
        }
    }
}

/// When the host changes the leading under a running edit, the framework cancels the edit without a before (there is
/// nothing to restore). The leading field passes that on: it does not put the before it stored at the start (Auto) back
/// over the leading the host set.
#[trial]
fn a_host_change_during_a_leading_edit_cancels_without_a_before() {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft_behavior::{CancelReason, EditEvent, Mixed};
    use craft_text::ui::character::CharacterChange;

    for size in [None, Some(36.0)] {
        let held = Rc::new(Cell::new(Leading::Auto));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let (holds, sink) = (held.clone(), edits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { size, leading: Some(holds.get()), ..CharacterValues::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            for event in out.edits {
                let landed = match &event {
                    EditEvent::Cancel { before: Some(Mixed::Same(CharacterChange::Leading(before))), .. } => Some(*before),
                    event => match event.value() {
                        Some(CharacterChange::Leading(leading)) => Some(*leading),
                        _ => None,
                    },
                };
                if let Some(landed) = landed {
                    holds.set(landed);
                }
                sink.borrow_mut().push(event);
            }
        });
        fixture.room(vec2(402.0, 600.0)).settle();
        let leading = fixture.by_label("Leading").expect("the leading field is shown");
        fixture.click(&leading).settle();
        fixture.type_text("30").settle();
        held.set(Leading::Fixed(12.0));
        fixture.settle();
        let events = edits.borrow().clone();
        let cancel = events.iter().rev().find_map(|event| match event {
            EditEvent::Cancel { reason, before, .. } => Some((*reason, before.clone())),
            _ => None,
        });
        assert_eq!(cancel, Some((CancelReason::HostChanged, None)), "{size:?}: the host's change cancels the edit with no before: {events:?}");
        assert_eq!(held.get(), Leading::Fixed(12.0), "{size:?}: the host's leading stands: {events:?}");
    }
}

#[trial]
fn character_scale_menus_apply_the_selected_percentage() {
    use craft_text::ui::character::CharacterChange;
    use std::{cell::RefCell, rc::Rc};

    for (label, expected) in
        [("Vertical scale", CharacterChange::VerticalScale(125.0)), ("Horizontal scale", CharacterChange::HorizontalScale(125.0))]
    {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let sink = picked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { vertical_scale: Some(121.0), horizontal_scale: Some(100.0), ..CharacterValues::default() };
            let out = CharacterControls::new("Character", &values, &[], &[]).show(ui);
            sink.borrow_mut().extend(out.edits.iter().filter_map(|event| event.value().cloned()));
        });
        fixture.room(vec2(402.0, 800.0)).settle();
        let field = fixture.by_label(label).expect("scale field").rect;
        fixture.click_at(egui::pos2(field.right() - 8.0, field.center().y)).settle();
        let row = fixture.texts().iter().find(|run| run.text == "125").expect("125 percent preset").rect;
        fixture.click_at(row.center()).settle();
        assert!(picked.borrow().contains(&expected), "{label} applies the selected percentage");
    }
}

/// The Language select of text that mixes languages shows the app's word for it, read as its value, and the other
/// selects keep their own.
#[trial]
fn the_language_select_shows_the_apps_word_for_mixed_languages() {
    use craft_ui::contract::Role;

    let values = CharacterValues { language: None, digits: None, ..CharacterValues::default() };
    let pairs = |list: [(&str, &str); 2]| list.map(|(t, n)| (t.to_owned(), n.to_owned())).to_vec();
    let languages = pairs([("en-US", "English: USA"), ("de-DE", "German")]);
    let digits = pairs([("western", "Western"), ("devanagari", "Devanagari")]);
    let mut fixture = Fixture::new(move |ui| {
        CharacterControls::new("Character", &values, &[], &[]).digits(&digits).languages(&languages).language_mixed_label("Several").show(ui);
    });
    fixture.idle(10);
    let value = |fixture: &Fixture, label: &str| {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} select is shown")).node;
        assert!(fixture.tree().role_of(node) == Some(Role::COMBO_BOX), "{label} is a select");
        fixture.tree().value_of(node).map(str::to_owned)
    };
    assert_eq!(value(&fixture, "Language").as_deref(), Some("Several"), "the Language select reads the app's word");
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "Several"), "and shows it: {texts:?}");
    let digits = value(&fixture, "Digits");
    assert!(digits.is_some_and(|digits| !digits.is_empty() && digits != "Several"), "the Digits select keeps its own word");
}

/// #12081: the Character panel's colour well of a host whose target has no colour to change (a Type Mask edit in
/// PhotoCraft). With the glyph named, the well reports no colour and its click still files a request that carries no
/// colour; with none named, it keeps the colour it always showed.
#[trial]
fn a_well_named_a_glyph_shows_no_colour_and_still_files_its_request() {
    use craft_behavior::IconId;
    use craft_theme::Rgba;
    use craft_ui::runtime::requests::ColorRequest;
    use std::cell::RefCell;
    use std::rc::Rc;

    for glyph in [None, Some(IconId::new("question_mark"))] {
        let asked: Rc<RefCell<Vec<ColorRequest>>> = Rc::default();
        let sink = asked.clone();
        let placeholder = glyph.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { color: Some(Rgba([51, 102, 153, 255])), ..CharacterValues::default() };
            let controls = CharacterControls::new("Character", &values, &[], &[]);
            let controls = match placeholder.clone() {
                Some(icon) => controls.color_placeholder(icon),
                None => controls,
            };
            if let Some(request) = controls.show(ui).requests.take_color() {
                sink.borrow_mut().push(request);
            }
        });
        fixture.room(vec2(402.0, 900.0)).settle();
        let well = fixture.by_label("Text color").expect("the colour well is shown");
        let value = fixture.tree().value_of(well.node).map(str::to_owned);
        assert_eq!(value.is_some(), glyph.is_none(), "only a well with no glyph names a colour: {glyph:?} {value:?}");
        fixture.click(&well).idle(4);
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "the click files one request either way: {glyph:?}");
        assert_eq!(asked[0].color.is_some(), glyph.is_none(), "a placeholder well's request carries no colour: {glyph:?}");
    }
}

/// A row of an open presets list: its name (a minus sign read as a hyphen), whether it is disabled, and where it is.
struct PresetRow {
    name: String,
    disabled: bool,
    rect: Rect,
}

/// The size edits the controls made, shared with the fixture that shows them.
type SizeEdits = std::rc::Rc<std::cell::RefCell<Vec<f32>>>;

/// Shows the Properties rows with `grouped` menus and, when given, the host's `editing` state, opens the presets list
/// of the field `field` from the keyboard, and returns the fixture, the list's rows from top to bottom and the size
/// edits made so far.
fn open_presets(grouped: bool, editing: Option<bool>, field: &str) -> (Fixture, Vec<PresetRow>, SizeEdits) {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};

    let sizes: SizeEdits = std::rc::Rc::default();
    let sink = sizes.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values =
            CharacterValues { size: Some(12.0), leading: Some(Leading::Auto), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let controls = CharacterControls::new("Character", &values, &[], &[]).rows(CharacterRows::PROPERTIES).grouped_menus(grouped);
        let controls = match editing {
            Some(editing) => controls.editing_text(editing),
            None => controls,
        };
        let out = controls.show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|edit| match edit.value() {
            Some(CharacterChange::Size(points)) => Some(*points),
            _ => None,
        }));
    });
    fixture.room(vec2(402.0, 1600.0)).settle();
    let target = fixture.by_label(field).unwrap_or_else(|| panic!("the {field} field is shown"));
    fixture.click(&target).key(Key::ArrowDown, Modifiers::ALT).settle();
    let rows = preset_rows(&fixture);
    assert!(!rows.is_empty(), "Alt+Down opens the {field} presets");
    (fixture, rows, sizes)
}

/// The options shown, from top to bottom.
fn preset_rows(fixture: &Fixture) -> Vec<PresetRow> {
    use craft_ui::contract::Role;
    use craft_ui::testing::access::name;

    let tree = fixture.tree();
    let mut rows: Vec<PresetRow> = fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .map(|row| PresetRow {
            name: name(tree, row.node).unwrap_or_default().replace('\u{2212}', "-"),
            disabled: tree.is_disabled_key(row.node),
            rect: row.rect,
        })
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    rows
}

/// The names of `rows` in the groups a separator sets apart: a separator's room makes the gap between two rows wider
/// than the gap between rows next to each other, the narrowest gap of the list.
fn groups(rows: &[PresetRow]) -> Vec<Vec<String>> {
    let gaps: Vec<f32> = rows.windows(2).map(|pair| pair[1].rect.top() - pair[0].rect.bottom()).collect();
    let tight = gaps.iter().copied().fold(f32::INFINITY, f32::min);
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    for (at, row) in rows.iter().enumerate() {
        if at > 0 && gaps[at - 1] > tight + EDGE {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("a group is open").push(row.name.clone());
    }
    groups
}

/// photocraft#17961: with grouped menus the size list starts with a disabled Other row and a separator, then the sizes
/// of the flat list in their order; a click on Other sets no size, and the leading list, which also lists the sizes,
/// gets no Other row.
#[trial]
fn the_grouped_size_menu_starts_with_an_other_row_that_sets_no_size() {
    let (_, flat, _) = open_presets(false, None, "Font size");
    let flat_names: Vec<String> = flat.iter().map(|row| row.name.clone()).collect();
    assert!(!flat_names.iter().any(|name| name == "Other"), "the flat size list has no Other row: {flat_names:?}");

    let (mut fixture, grouped, sizes) = open_presets(true, None, "Font size");
    let grouped_groups = groups(&grouped);
    assert_eq!(grouped_groups.first().map(Vec::as_slice), Some(&["Other".to_owned()][..]), "Other heads the list alone: {grouped_groups:?}");
    let after: Vec<String> = grouped_groups.iter().skip(1).flatten().cloned().collect();
    assert_eq!(after, flat_names, "the sizes follow Other as the flat list has them");
    assert!(grouped[0].disabled, "the Other row is disabled");
    assert!(grouped.iter().skip(1).all(|row| !row.disabled), "every size stays enabled");

    let other = grouped[0].rect;
    fixture.click_at(other.center()).settle();
    assert!(sizes.borrow().is_empty(), "a click on Other sets no size: {:?}", sizes.borrow());

    let (_, leading, _) = open_presets(true, None, "Leading");
    assert!(leading.iter().all(|row| row.name != "Other"), "the leading list gets no Other row");
}

/// photocraft#17961: with grouped menus the kerning list is Metrics and Optical, the negative values, 0, then the
/// positive values, each group set off by a separator (the reference's measured list). The flat list keeps 0 first in
/// one group.
#[trial]
fn the_grouped_kerning_menu_sets_0_apart_between_the_negative_and_positive_values() {
    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }
    let negative = ["-100", "-75", "-50", "-25", "-10", "-5"];
    let positive = ["5", "10", "25", "50", "75", "100", "200"];

    let (_, grouped, _) = open_presets(true, Some(true), "Kerning");
    let expected = vec![names(&["Metrics", "Optical"]), names(&negative), names(&["0"]), names(&positive)];
    assert_eq!(groups(&grouped), expected, "the grouped kerning list");

    let (_, flat, _) = open_presets(false, Some(true), "Kerning");
    let flat_numbers: Vec<&str> = ["0"].into_iter().chain(negative).chain(positive).collect();
    assert_eq!(groups(&flat), vec![names(&["Metrics", "Optical"]), names(&flat_numbers)], "the flat kerning list is unchanged");
}

/// photocraft#17961: while the host says its text is only selected, not edited, the kerning list's number rows are
/// disabled and Metrics and Optical stay enabled; while it is edited, or the host does not say, every row is enabled.
#[trial]
fn the_kerning_numbers_are_disabled_only_while_the_text_is_not_edited() {
    fn named(row: &PresetRow) -> bool {
        row.name == "Metrics" || row.name == "Optical"
    }
    for grouped in [true, false] {
        let (_, selected, _) = open_presets(grouped, Some(false), "Kerning");
        assert_eq!(selected.iter().filter(|row| named(row)).count(), 2, "Metrics and Optical are listed (grouped {grouped})");
        for row in &selected {
            assert_eq!(row.disabled, !named(row), "{} while the text is only selected (grouped {grouped})", row.name);
        }
        for editing in [Some(true), None] {
            let (_, rows, _) = open_presets(grouped, editing, "Kerning");
            let disabled: Vec<&str> = rows.iter().filter(|row| row.disabled).map(|row| row.name.as_str()).collect();
            assert!(disabled.is_empty(), "every row is enabled with editing {editing:?} (grouped {grouped}): {disabled:?}");
        }
    }
}

/// The kerning values the controls set when the keyboard opens the kerning presets (the lead on the held Metrics), moves
/// down `downs` rows and presses Enter, with `grouped` menus and the host's `editing` state.
fn kerning_picked_by_keys(grouped: bool, editing: Option<bool>, downs: usize) -> Vec<Kerning> {
    use craft_text::ui::character::CharacterChange;
    use egui::{Key, Modifiers};
    use std::{cell::RefCell, rc::Rc};

    let kernings: Rc<RefCell<Vec<Kerning>>> = Rc::default();
    let sink = kernings.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { size: Some(12.0), kerning: Some(Kerning::Metrics), ..CharacterValues::default() };
        let controls = CharacterControls::new("Character", &values, &[], &[]).rows(CharacterRows::PROPERTIES).grouped_menus(grouped);
        let controls = match editing {
            Some(editing) => controls.editing_text(editing),
            None => controls,
        };
        let out = controls.show(ui);
        sink.borrow_mut().extend(out.edits.iter().filter_map(|edit| match edit.value() {
            Some(CharacterChange::Kerning(kerning)) => Some(*kerning),
            _ => None,
        }));
    });
    fixture.room(vec2(402.0, 1600.0)).settle();
    let target = fixture.by_label("Kerning").expect("the Kerning field is shown");
    fixture.click(&target).key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(!preset_rows(&fixture).is_empty(), "Alt+Down opens the kerning presets");
    for _ in 0..downs {
        fixture.key(Key::ArrowDown, Modifiers::NONE);
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    kernings.take()
}

/// photocraft#17961: the kerning number rows a host disables while its text is only selected cannot be picked from
/// the keyboard either: Down passes over them and Enter sets no value, in both menu layouts. While the text is edited
/// the same keys reach a number row and set it.
#[trial]
fn the_keyboard_cannot_pick_a_disabled_kerning_number() {
    fn manual(kernings: &[Kerning]) -> bool {
        kernings.iter().any(|kerning| matches!(kerning, Kerning::Manual(_)))
    }
    for grouped in [true, false] {
        // Metrics, Optical, then the first number row past the separator.
        let edited = kerning_picked_by_keys(grouped, Some(true), 2);
        assert!(manual(&edited), "Down twice and Enter set a kerning value while the text is edited (grouped {grouped}): {edited:?}");
        for downs in [2, 3] {
            let selected = kerning_picked_by_keys(grouped, Some(false), downs);
            assert!(!manual(&selected), "no kerning value is set while the text is only selected (grouped {grouped}, {downs} downs): {selected:?}");
        }
    }
}

/// #21480 (PhotoCraft): the Character panel's colour well of a mixed colour, with the host's `QuestionOnWhite`, is a black
/// question mark on white that still reads "Mixed" and files a request with no colour; a single colour keeps its colour
/// well and shows no mark; controls that name no mark keep the shared mixed well. A dark theme, whose sunken well is not
/// white, so the white face can only come from the mark.
#[trial]
fn the_panel_well_of_a_mixed_colour_named_the_question_on_white_is_black_on_white() {
    use craft_theme::{Contrast, Mode, Rgba, Srgba};
    use craft_ui::primitives::MixedMark;
    use craft_ui::runtime::requests::ColorRequest;
    use std::cell::RefCell;
    use std::rc::Rc;

    let black = egui::Color32::from(Srgba::BLACK);
    let cases = [(None, Some(MixedMark::QuestionOnWhite)), (Some(Rgba([51, 102, 153, 255])), Some(MixedMark::QuestionOnWhite)), (None, None)];
    for (color, mark) in cases {
        let asked: Rc<RefCell<Vec<ColorRequest>>> = Rc::default();
        let sink = asked.clone();
        let mut fixture = Fixture::new(move |ui| {
            let values = CharacterValues { color, ..CharacterValues::default() };
            let controls = CharacterControls::new("Character", &values, &[], &[]);
            let controls = match mark {
                Some(mark) => controls.mixed_mark(mark),
                None => controls,
            };
            if let Some(request) = controls.show(ui).requests.take_color() {
                sink.borrow_mut().push(request);
            }
        });
        fixture.theme(Mode::Dark, Contrast::Standard);
        fixture.room(vec2(402.0, 900.0)).settle();
        let well = fixture.by_label("Text color").expect("the colour well is shown");
        let value = fixture.tree().value_of(well.node).map(str::to_owned);
        let (marks, on_white) = super::type_bar::well_face(&mut fixture, well.rect);
        let marked_mixed = color.is_none() && mark.is_some();
        if color.is_none() {
            assert_eq!(value.as_deref(), Some("Mixed"), "a mixed well reads Mixed whatever its mark: {mark:?}");
        } else {
            assert!(value.as_deref().is_some_and(|value| value.starts_with('#')), "a single colour names its colour: {value:?}");
        }
        let expected = if marked_mixed { vec![black] } else { Vec::new() };
        assert_eq!(marks, expected, "only the marked mixed well shows the question mark, in black: {color:?} {mark:?}");
        assert_eq!(on_white, marked_mixed, "only the marked mixed well is white under the mark: {color:?} {mark:?}");
        fixture.click(&well).idle(4);
        let asked = asked.borrow();
        assert_eq!(asked.len(), 1, "the click files one request: {color:?} {mark:?}");
        assert_eq!(asked[0].color.is_some(), color.is_some(), "a mixed well's request carries no colour: {color:?} {mark:?}");
    }
}

/// Why the host greys its Proportional Metrics button in the trials below.
const PALT_REASON: &str = "Proportional Metrics is always on for this text";

/// The East Asian OpenType buttons a host adds after the eight (storytold/photocraft#21404): Proportional Metrics shown
/// on and greyed, Kana and Roman Italics pressed by the values' tags.
fn east_asian_opentype_rows() -> Vec<craft_text::ui::character::OpenTypeRow> {
    use craft_text::ui::character::OpenTypeRow;
    vec![
        OpenTypeRow::new("palt", "Proportional Metrics", "text").on(Some(true)).disabled(PALT_REASON),
        OpenTypeRow::new("hkna", "Kana", "text"),
        OpenTypeRow::new("ital", "Roman Italics", "text_italic"),
    ]
}

/// The changes a fixture's controls reported, in order.
type Changes = std::rc::Rc<std::cell::RefCell<Vec<craft_text::ui::character::CharacterChange>>>;

/// Character controls with the host's East Asian OpenType buttons over text with Standard Ligatures and Kana on; the
/// edits the controls report land in the returned list.
fn character_with_host_opentype() -> (Fixture, Changes) {
    use std::{cell::RefCell, rc::Rc};

    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let rows = east_asian_opentype_rows();
    let mut fixture = Fixture::new(move |ui| {
        let values = CharacterValues { opentype: vec!["liga", "hkna"], ..CharacterValues::default() };
        let output = CharacterControls::new("Character", &values, &[], &[]).opentype_rows(&rows).show(ui);
        sink.borrow_mut().extend(output.edits.iter().filter_map(|edit| edit.value().cloned()));
    });
    fixture.room(vec2(402.0, 1000.0)).settle();
    (fixture, edits)
}

/// The pressed state the accessibility tree reports for the control named `label`.
fn toggled_state(fixture: &Fixture, label: &str) -> Option<craft_behavior::Mixed<bool>> {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.tree().toggled_of(target.node)
}

/// Whether `first` comes before `second` in reading order: on an earlier line of a wrapped row, or to its left on the
/// same line.
fn reads_before(first: Rect, second: Rect) -> bool {
    let same_line = (first.center().y - second.center().y).abs() < first.height().min(second.height()) / 2.0;
    if same_line { first.center().x < second.center().x } else { first.center().y < second.center().y }
}

#[trial]
fn a_host_adds_opentype_buttons_after_the_eight_and_they_report_their_tag() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::CharacterChange;

    let (mut fixture, edits) = character_with_host_opentype();

    let order = ["Standard Ligatures", "Fractions", "Proportional Metrics", "Kana", "Roman Italics"];
    let rects: Vec<Rect> = order.iter().map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect).collect();
    for (pair, labels) in rects.windows(2).zip(order.windows(2)) {
        assert!(reads_before(pair[0], pair[1]), "{} comes before {}: {pair:?}", labels[0], labels[1]);
    }

    // A host button is pressed by its tag in the values, like the eight.
    assert!(matches!(toggled_state(&fixture, "Standard Ligatures"), Some(Mixed::Same(true))), "liga is on in the values");
    assert!(matches!(toggled_state(&fixture, "Fractions"), Some(Mixed::Same(false))), "frac is off in the values");
    assert!(matches!(toggled_state(&fixture, "Kana"), Some(Mixed::Same(true))), "hkna is on in the values");
    assert!(matches!(toggled_state(&fixture, "Roman Italics"), Some(Mixed::Same(false))), "ital is off in the values");

    for label in ["Kana", "Roman Italics"] {
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        assert!(!fixture.tree().is_disabled_key(target.node), "{label} takes input");
        fixture.click(&target).settle();
    }
    let changes = edits.borrow().clone();
    assert!(changes.contains(&CharacterChange::OpenType { tag: "hkna", on: false }), "a press turns the pressed Kana off: {changes:?}");
    assert!(changes.contains(&CharacterChange::OpenType { tag: "ital", on: true }), "a press turns Roman Italics on: {changes:?}");
}

#[trial]
fn a_disabled_host_opentype_button_keeps_its_state_takes_no_input_and_says_why() {
    use craft_behavior::Mixed;
    use craft_text::ui::character::CharacterChange;
    use craft_ui::contract::tooltip::DELAY;
    use craft_ui::testing::pointer::moved;

    let (mut fixture, edits) = character_with_host_opentype();

    let proportional = fixture.by_label("Proportional Metrics").expect("Proportional Metrics is shown");
    assert!(fixture.tree().is_disabled_key(proportional.node), "the host greyed Proportional Metrics");
    assert!(matches!(toggled_state(&fixture, "Proportional Metrics"), Some(Mixed::Same(true))), "it shows the host's state, not the values'");

    fixture.click(&proportional).settle();
    let refused = edits.borrow().clone();
    assert!(
        !refused.iter().any(|change| matches!(change, CharacterChange::OpenType { tag: "palt", .. })),
        "a greyed button takes no click: {refused:?}"
    );

    // The same click reaches an enabled host button: the click above was refused, not lost.
    let italics = fixture.by_label("Roman Italics").expect("Roman Italics is shown");
    fixture.click(&italics).settle();
    let changes = edits.borrow().clone();
    assert!(changes.contains(&CharacterChange::OpenType { tag: "ital", on: true }), "an enabled host button reports its click: {changes:?}");

    fixture.frame(vec![moved(proportional.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text.contains(PALT_REASON)), "the greyed button's tooltip says why: {texts:?}");
}
