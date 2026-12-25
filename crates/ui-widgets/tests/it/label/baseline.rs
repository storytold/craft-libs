//! A side label beside a row of controls of different heights lines up with the text of the control it names.

use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::AngleDial;
use egui::Ui;

/// How far two baselines may differ and still line up, in points.
const SLACK: f32 = 1.0;

/// The painted baseline of the run whose text is `text`.
fn baseline_of(fixture: &Fixture, text: &str) -> f32 {
    let texts = fixture.texts();
    let run = texts.iter().find(|run| run.text.trim() == text).unwrap_or_else(|| panic!("{text:?} is painted: {texts:?}"));
    run.baseline
}

/// The rows of a parameter form: a field whose control is a row of `body`, in a field group.
fn settled(name: &'static str, mut body: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Parameters").show(ui, |ui, _| {
            Field::new(name).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| body(ui));
            });
        });
    });
    fixture.settle();
    fixture
}

/// A row centres its shorter piece beside a taller one: the label lines up with the text of the piece that reports
/// the first baseline, not with the top of that piece.
#[trial]
fn a_side_label_lines_up_with_the_text_of_a_piece_a_row_centres() {
    let fixture = settled("Angle", |ui| {
        AngleDial::new(Bind::given(45.0)).label("Angle").id_salt("dial").show(ui);
        NumberField::new("Angle in degrees", Bind::given(Some(45.0))).id_salt("field").show(ui);
    });
    let (label, field) = (baseline_of(&fixture, "Angle"), baseline_of(&fixture, "45"));
    assert!((label - field).abs() <= SLACK, "the label lines up with the number beside the tall dial: label {label}, field {field}");

    let fixture = settled("Quality", |ui| {
        Checkbox::new(Bind::given(true)).label("Custom").id_salt("custom").show(ui);
        NumberField::new("Quality", Bind::given(Some(80.0))).id_salt("field").show(ui);
    });
    let (label, field) = (baseline_of(&fixture, "Quality"), baseline_of(&fixture, "80"));
    assert!((label - field).abs() <= SLACK, "the label lines up with the number of the field beside the check box: label {label}, field {field}");
}

/// A control whose text sits on a later line than its first piece (a note under a swatch, "Active" after a wrapped
/// row of chips): the label stays level with the first line.
#[trial]
fn a_side_label_stays_on_the_first_line_of_its_control() {
    use craft_theme::Srgba;
    use craft_ui::choice::Swatch;
    use craft_ui::display::Text;
    use craft_ui::layout_components::Stack;
    const GREY: Srgba = Srgba { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };
    let fixture = settled_in(|ui| {
        Field::new("Light theme").show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                Swatch::new("Light", GREY).keeps_name(true).show(ui);
                Text::new("Active").show(ui);
            });
        });
    });
    let swatch = fixture.by_label("Light").expect("the swatch is shown").rect;
    let label = fixture.texts().iter().find(|run| run.text == "Light theme").map(|run| run.rect).expect("the label is painted");
    assert!(
        label.center().y >= swatch.top() && label.center().y <= swatch.bottom(),
        "the label sits level with the swatch, not with the note below it: label {label:?}, swatch {swatch:?}"
    );
}

/// `body` in a field group, settled.
fn settled_in(mut body: impl FnMut(&mut Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Appearance").show(ui, |ui, _| body(ui));
    });
    fixture.settle();
    fixture
}

/// The label of a slider with captions under its track lines up with the track, whichever slider it is, and not with
/// the captions: beside a slider field's number it shares the number's baseline too. Guards against the first caption
/// setting the slider's baseline, which moved the label down to the captions.
#[trial]
fn a_label_lines_up_with_a_captioned_sliders_track() {
    use craft_behavior::Mixed;
    use craft_ui::contract::Role;
    use craft_ui::form::{SliderField, SliderFieldLayout};
    use craft_ui::value_drag::{RangeSlider, Slider};
    const ENDS: [(f64, &str); 2] = [(0.0, "Rasters"), (100.0, "Vectors")];

    // A range slider has no track node: its thumbs, the sliders of the tree, lie on the track.
    let check = |fixture: &Fixture| {
        let texts = fixture.texts();
        let rect = |text: &str| texts.iter().find(|run| run.text.trim() == text).unwrap_or_else(|| panic!("{text:?} is painted: {texts:?}")).rect;
        let keyed = fixture.tree().find_key("balance.track").first().and_then(|track| fixture.target(*track));
        let track = keyed.or_else(|| fixture.by_role(Role::SLIDER).into_iter().next()).expect("the track is on screen").rect;
        let (label, caption) = (rect("Balance"), rect("Rasters"));
        assert!((label.center().y - track.center().y).abs() <= SLACK, "the label {label:?} lies on the track's line {track:?}");
        assert!(caption.top() >= track.center().y, "the caption {caption:?} lies under the track {track:?}");
    };
    let fixture = settled_in(|ui| {
        Field::new("Balance").show(ui, |ui, _| {
            let balance = SliderField::new("Balance", Bind::given(75.0), 0.0..=100.0).layout(SliderFieldLayout::Inline);
            balance.marks_labelled(ENDS).automation_key("balance").show(ui);
        });
    });
    check(&fixture);
    let (label, value) = (baseline_of(&fixture, "Balance"), baseline_of(&fixture, "75"));
    assert!((label - value).abs() <= SLACK, "the label lines up with the number: label {label}, number {value}");

    check(&settled_in(|ui| {
        Field::new("Balance").show(ui, |ui, _| {
            Slider::new(Bind::given(75.0), 0.0..=100.0).marks_labelled(ENDS).label("Amount").automation_key("balance").show(ui);
        });
    }));
    check(&settled_in(|ui| {
        Field::new("Balance").show(ui, |ui, _| {
            let ends = (Mixed::Same(25.0), Mixed::Same(75.0));
            RangeSlider::new(Bind::given(ends), 0.0..=100.0).marks_labelled(ENDS).label("Amount").show(ui);
        });
    }));
}

#[trial]
fn a_reused_field_switches_between_a_text_baseline_and_a_slider_track() {
    use craft_behavior::Mixed;
    use craft_ui::contract::Role;
    use craft_ui::form::{SliderField, SliderFieldLayout};
    use craft_ui::value_drag::{RangeSlider, Slider};
    let mode = std::rc::Rc::new(std::cell::Cell::new(0));
    let shown = mode.clone();
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Parameters").show(ui, |ui, _| {
            Field::new("Balance").id_salt("stable field").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    const ENDS: [(f64, &str); 2] = [(0.0, "Rasters"), (100.0, "Vectors")];
                    match shown.get() {
                        0 => {
                            AngleDial::new(Bind::given(45.0)).label("Angle").show(ui);
                            NumberField::new("Angle in degrees", Bind::given(Some(45.0))).show(ui);
                        }
                        1 => {
                            SliderField::new("Balance", Bind::given(75.0), 0.0..=100.0)
                                .layout(SliderFieldLayout::Inline)
                                .marks_labelled(ENDS)
                                .automation_key("balance")
                                .show(ui);
                        }
                        2 => {
                            Slider::new(Bind::given(75.0), 0.0..=100.0).marks_labelled(ENDS).label("Amount").automation_key("balance").show(ui);
                        }
                        _ => {
                            RangeSlider::new(Bind::given((Mixed::Same(25.0), Mixed::Same(75.0))), 0.0..=100.0)
                                .marks_labelled(ENDS)
                                .label("Amount")
                                .show(ui);
                        }
                    }
                });
            });
        });
    });
    for kind in 1..=3 {
        mode.set(0);
        fixture.settle();
        assert!((baseline_of(&fixture, "Balance") - baseline_of(&fixture, "45")).abs() <= SLACK);
        for _ in 0..2 {
            mode.set(kind);
            fixture.settle();
            let texts = fixture.texts();
            let label = texts.iter().find(|run| run.text.trim() == "Balance").expect("the stable field label is painted").rect;
            let keyed = fixture.tree().find_key("balance.track").first().and_then(|track| fixture.target(*track));
            let track = keyed.or_else(|| fixture.by_role(Role::SLIDER).into_iter().next()).expect("the slider track is drawn").rect;
            assert!((label.center().y - track.center().y).abs() <= SLACK, "slider {kind}: label {label:?}, track {track:?}");
            assert_eq!(fixture.frame(Vec::new()).passes(), 1, "a settled slider does not keep requesting layout passes");
            mode.set(0);
            fixture.settle();
            assert!((baseline_of(&fixture, "Balance") - baseline_of(&fixture, "45")).abs() <= SLACK);
        }
    }
}

/// A check box's label reads in body type, as a select's face does, and shares its baseline: in an options bar,
/// "Anti-alias" after its box lines up with the select beside it. Guards against the label's text taking the caption
/// role, which set it smaller and off the face's line.
#[trial]
fn a_check_box_label_shares_the_line_of_a_face_beside_it() {
    use craft_ui::bars::{Bar, BarKind};
    use craft_ui::contract::Entry;
    use craft_ui::pickers::Select;
    let mut fixture = Fixture::new(|ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            Checkbox::new(Bind::given(true)).label("Anti-alias").id_salt("smooth").show(ui);
            let entries = [Entry::new(0u8, "Layer"), Entry::new(1, "Group")];
            Select::new("Target", Bind::given(0u8), &entries).show(ui);
        });
    });
    fixture.settle();
    let (label, face) = (baseline_of(&fixture, "Anti-alias"), baseline_of(&fixture, "Layer"));
    assert!((label - face).abs() <= 0.5, "the check box label lines up with the select's text: label {label}, select {face}");
}

/// In an options bar, a number field's mono digits, its smaller unit and the text of a select beside it share one
/// baseline. Guards against each run centring its own line box: the mono face's and the caption's lines put their
/// baselines elsewhere than the body face's, and the "100" and the "%" sat off the select's line.
#[trial]
fn a_bar_number_field_sets_its_digits_and_unit_on_the_line_of_a_select() {
    use craft_ui::bars::{Bar, BarKind};
    use craft_ui::contract::Entry;
    use craft_ui::pickers::Select;
    use craft_ui::runtime::env::UnitKind;
    let mut fixture = Fixture::new(|ui| {
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let entries = [Entry::new(0u8, "Normal"), Entry::new(1, "Multiply")];
            Select::new("Mode", Bind::given(0u8), &entries).show(ui);
            NumberField::new("Opacity", Bind::given(Some(100.0))).unit_kind(UnitKind::Percent).show(ui);
        });
    });
    fixture.settle();
    let (face, digits, unit) = (baseline_of(&fixture, "Normal"), baseline_of(&fixture, "100.0"), baseline_of(&fixture, "%"));
    assert!((digits - face).abs() < 0.5, "the digits sit on the select's baseline: digits {digits}, select {face}");
    assert!((unit - face).abs() < 0.5, "the unit sits on the select's baseline: unit {unit}, select {face}");
}

/// The painted baseline of the number field whose value is `value`.
fn value_baseline(fixture: &Fixture, value: f64) -> f32 {
    let texts = fixture.texts();
    let run = texts.iter().find(|run| run.text.trim().parse::<f64>() == Ok(value)).unwrap_or_else(|| panic!("{value} is painted: {texts:?}"));
    run.baseline
}

/// A parameter form of `rows` fields, each a number field, except the rows `dial_from` and after, whose control is a
/// tall dial with the number field beside it (its text sits lower in the row). Row `at` is labeled "Row {at}" and
/// shows the value `at + 1`.
fn growing_form(rows: std::rc::Rc<std::cell::Cell<(usize, usize)>>) -> Fixture {
    Fixture::new(move |ui| {
        let (count, dial_from) = rows.get();
        FieldGroup::new("Parameters").show(ui, |ui, _| {
            for at in 0..count {
                let value = (at + 1) as f64;
                Field::new(format!("Row {at}")).id_salt(("row", at)).show(ui, |ui, _| {
                    if at < dial_from {
                        NumberField::new("Value", Bind::given(Some(value))).id_salt(("value", at)).show(ui);
                    } else {
                        Row::new().id_salt(("pieces", at)).show(ui, |ui, _| {
                            AngleDial::new(Bind::given(45.0)).label("Angle").id_salt(("dial", at)).show(ui);
                            NumberField::new("Value", Bind::given(Some(value))).id_salt(("value", at)).show(ui);
                        });
                    }
                });
            }
        });
    })
}

/// A labeled row that appears beside rows whose controls are of its size lines up its label with the baseline those
/// controls recorded, in the frame's one pass. Guards against the first appearance placing the label at the control's
/// top and asking the frame's discard pass to move it down.
#[trial]
fn a_new_labeled_row_lines_up_in_its_first_pass() {
    let rows = std::rc::Rc::new(std::cell::Cell::new((2, usize::MAX)));
    let mut fixture = growing_form(rows.clone());
    fixture.settle();
    // The form's content changed in the last frame, so this frame measures the form again and only the new row is new.
    rows.set((3, usize::MAX));
    fixture.frame(Vec::new());
    rows.set((4, usize::MAX));
    let passes = fixture.frame(Vec::new()).passes();
    assert_eq!(passes, 1, "the frame that shows the new row runs one pass");
    let (label, value) = (baseline_of(&fixture, "Row 3"), value_baseline(&fixture, 4.0));
    assert!((label - value).abs() <= 0.5, "the new row's label lines up with its value: label {label}, value {value}");
}

/// The settled rows of `replayed_rows_keep_their_baseline_for_a_new_row`.
#[derive(craft_ui::contract::MemoProps)]
struct SettledRows {}

fn settled_rows(_: &mut SettledRows, ui: &mut Ui) {
    FieldGroup::new("Settled").show(ui, |ui, _| {
        for at in 0..2 {
            Field::new(format!("Settled {at}")).id_salt(("settled", at)).show(ui, |ui, _| {
                NumberField::new("Value", Bind::given(Some(10.0 + at as f64))).id_salt(("settled value", at)).show(ui);
            });
        }
    });
}

/// Rows a memoized view replays in place of running keep the baseline they recorded for rows of their size: a labeled
/// row that appears after several replayed frames still lines up in its frame's one pass.
#[trial]
fn replayed_rows_keep_their_baseline_for_a_new_row() {
    use craft_ui::contract::MemoView;
    use craft_ui::testing::{MemoRun, last_frame_memo_runs};
    let shows = std::rc::Rc::new(std::cell::Cell::new(false));
    let shown = shows.clone();
    let mut fixture = Fixture::new(move |ui| {
        MemoView::new("settled rows", SettledRows {}, settled_rows).show(ui);
        if shown.get() {
            FieldGroup::new("Added").show(ui, |ui, _| {
                Field::new("Added row").id_salt("added").show(ui, |ui, _| {
                    NumberField::new("Value", Bind::given(Some(7.0))).id_salt("added value").show(ui);
                });
            });
        }
    });
    fixture.settle();
    for _ in 0..4 {
        fixture.frame(Vec::new());
        let ran = last_frame_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count();
        assert_eq!(ran, 0, "the settled rows replay");
    }
    shows.set(true);
    let passes = fixture.frame(Vec::new()).passes();
    assert_eq!(passes, 1, "the frame that shows the new row runs one pass");
    let (label, value) = (baseline_of(&fixture, "Added row"), value_baseline(&fixture, 7.0));
    assert!((label - value).abs() <= 0.5, "the new row's label lines up with its value: label {label}, value {value}");
}

/// A labeled row that appears with a control whose text sits half a pixel lower than the other controls of its size
/// keeps its label where its first frame shows it: the label does not move half a pixel when the row runs again, so a
/// view that replays its first run shows what a run shows.
#[trial]
fn a_new_labeled_row_half_a_pixel_off_keeps_its_label_in_place() {
    use craft_ui::contract::Gap;
    use craft_ui::layout_components::Stack;
    let rows = std::rc::Rc::new(std::cell::Cell::new(2));
    let shown = rows.clone();
    let mut fixture = Fixture::new(move |ui| {
        FieldGroup::new("Parameters").show(ui, |ui, _| {
            for at in 0..shown.get() {
                Field::new(format!("Row {at}")).id_salt(("row", at)).show(ui, |ui, _| {
                    Stack::new().gap(Gap::None).show(ui, |ui, _| {
                        ui.allocate_space(egui::vec2(1.0, if at == 3 { 0.5 } else { 0.0 }));
                        NumberField::new("Value", Bind::given(Some((at + 1) as f64))).id_salt(("value", at)).show(ui);
                    });
                });
            }
        });
    });
    fixture.settle();
    // The form's content changed in the last frame, so this frame measures the form again and only the new row is new.
    rows.set(3);
    fixture.frame(Vec::new());
    rows.set(4);
    let passes = fixture.frame(Vec::new()).passes();
    assert_eq!(passes, 1, "the frame that shows the new row runs one pass");
    let (label, value) = (baseline_of(&fixture, "Row 3"), value_baseline(&fixture, 4.0));
    assert_eq!((label - value).abs(), 0.5, "the new row's label takes the line of the other rows: label {label}, value {value}");
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert_eq!(value_baseline(&fixture, 4.0), value, "the control stays in place");
        assert_eq!(baseline_of(&fixture, "Row 3"), label, "the label stays where the row's first frame shows it");
    }
}

/// A labeled row that appears with a control whose text sits elsewhere than the other controls of its size (a number
/// beside a tall dial) still lines up its label with that text: the frame runs its discard pass and the label moves.
#[trial]
fn a_new_labeled_row_whose_control_differs_lines_up_after_one_discard() {
    let rows = std::rc::Rc::new(std::cell::Cell::new((2, usize::MAX)));
    let mut fixture = growing_form(rows.clone());
    fixture.settle();
    rows.set((3, usize::MAX));
    fixture.frame(Vec::new());
    rows.set((4, 3));
    let passes = fixture.frame(Vec::new()).passes();
    assert_eq!(passes, 2, "the frame runs the discard pass the differing baseline asks");
    let (label, value) = (baseline_of(&fixture, "Row 3"), value_baseline(&fixture, 4.0));
    assert!((label - value).abs() <= SLACK, "the new row's label lines up with the number beside the dial: label {label}, value {value}");
}

/// A field containing a vertical scroll region whose contents fit still aligns the caption
/// with the measured first control, just as an ordinary field does.
#[trial]
fn a_side_label_lines_up_with_a_control_in_a_nonoverflowing_scroll_stack() {
    use craft_ui::contract::Scroll;
    use craft_ui::layout_components::Stack;

    let fixture = settled_in(|ui| {
        Field::new("Angle").show(ui, |ui, _| {
            Stack::new().scroll(Scroll::vertical()).room_height(200.0).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    AngleDial::new(Bind::given(45.0)).label("Angle").id_salt("dial").show(ui);
                    NumberField::new("Angle in degrees", Bind::given(Some(45.0))).id_salt("field").show(ui);
                });
            });
        });
    });
    let (label, field) = (baseline_of(&fixture, "Angle"), baseline_of(&fixture, "45"));
    assert!((label - field).abs() <= SLACK, "the label lines up with the number in the fitting stack: label {label}, field {field}");
}
