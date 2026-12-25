//! A document dialog (`ParamLayout::Document`) lays its rows out as production's dialogs do: captions at the row start
//! with their control right after them, the preview under the rows, the buttons across the foot.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DialogFields, DialogLayout, Param, ParamDialog, ParamLayout};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, vec2};

/// A dialog of two number rows, with a preview pane, in `layout`.
fn dialog(layout: ParamLayout) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::number("pages", "Size", 1.0, 1.0, 0), Param::number("margin", "Corner radius", 2.0, 1.0, 0)];
        ParamDialog::new("document", "Split document", rows).layout(layout).previews(true).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    fixture
}

fn rect_of(fixture: &Fixture, name: &str) -> Rect {
    fixture.by_label(name).unwrap_or_else(|| panic!("{name:?} is shown")).rect
}

fn caption(fixture: &Fixture, text: &str) -> Rect {
    fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text:?} is painted"))
}

#[trial]
fn a_document_dialog_sets_controls_after_their_captions_and_the_buttons_across_the_foot() {
    let beside = dialog(ParamLayout::Beside);
    let document = dialog(ParamLayout::Document);
    let (short, long) = (rect_of(&document, "Size"), rect_of(&document, "Corner radius"));
    assert!(short.min.x + 0.5 < long.min.x, "the captions share no column: {short:?} {long:?}");
    let gap = short.min.x - caption(&document, "Size").max.x;
    assert!((0.0..24.0).contains(&gap), "the control follows its caption closely: {gap}");
    let ok = rect_of(&document, "OK");
    assert!(ok.min.y > long.max.y, "the buttons sit under the rows: {ok:?} {long:?}");
    let ok_beside = rect_of(&beside, "OK");
    assert!(ok_beside.min.y < rect_of(&beside, "Corner radius").max.y, "the other layouts keep the buttons beside the rows");
}

/// The rows of a section of a document dialog sit on a card inside the dialog's text column; elsewhere they do not.
#[trial]
fn a_document_dialog_shades_its_option_groups() {
    let start = |layout: ParamLayout| {
        let mut fixture = Fixture::new(move |ui| {
            let mut fields = DialogFields::new();
            let rows = vec![Param::number("size", "Size", 1.0, 1.0, 0), Param::section("Marks"), Param::number("weight", "Weight", 2.0, 1.0, 0)];
            ParamDialog::new("shaded", "Add marks", rows).layout(layout).values(Bind::bound(&mut fields)).show(ui);
        });
        fixture.room(vec2(900.0, 700.0));
        fixture.settle();
        (caption(&fixture, "Size").min.x, caption(&fixture, "Weight").min.x)
    };
    let (outer, inner) = start(ParamLayout::Document);
    assert!(inner > outer + 2.0, "the group's rows are inset on their card: {outer} {inner}");
    let (outer, inner) = start(ParamLayout::Beside);
    assert!((inner - outer).abs() < 24.0 || inner <= outer + 2.0, "a plain dialog keeps its rows: {outer} {inner}");
}

/// An app sets the layout of every dialog once, on the root's values; a dialog that names a layout keeps its own.
#[trial]
fn the_roots_dialog_layout_is_the_default_of_every_dialog() {
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::number("size", "Size", 1.0, 1.0, 0), Param::number("radius", "Corner radius", 2.0, 1.0, 0)];
        ParamDialog::new("default", "Marks", rows).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.root_value(DialogLayout(ParamLayout::Document));
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let (short, long) = (rect_of(&fixture, "Size"), rect_of(&fixture, "Corner radius"));
    assert!(short.min.x + 0.5 < long.min.x, "the root's layout applies: {short:?} {long:?}");
}

/// A document dialog writes every decimal place a number row asks for ("0.50"); other dialogs trim the zeros.
#[trial]
fn a_document_dialog_keeps_the_decimals_of_its_number_rows() {
    let shown = |layout: ParamLayout| {
        let mut fixture = Fixture::new(move |ui| {
            let mut fields = DialogFields::new();
            ParamDialog::new("decimals", "Margins", vec![Param::number("top", "Top", 0.5, 0.01, 2)])
                .layout(layout)
                .values(Bind::bound(&mut fields))
                .show(ui);
        });
        fixture.room(vec2(900.0, 700.0));
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    };
    assert!(shown(ParamLayout::Document).iter().any(|text| text == "0.50"), "the document layout writes both places");
    assert!(!shown(ParamLayout::Beside).iter().any(|text| text == "0.50"), "the plain layout trims the zero");
}

/// In an app whose fields write every decimal of their step (`NumberPrecision::Stepped`), a plain dialog's number row
/// trims its trailing zeros ("0" by tenths) unless it keeps its step's decimals (FilmCraft's Audio Gain, "0.0 dB"),
/// which the standard precision trims regardless.
#[trial]
fn a_stepped_apps_number_row_writes_its_steps_zeros_only_where_it_keeps_them() {
    let shown = |precision: craft_ui::text::NumberPrecision, keep: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let mut fields = DialogFields::new();
            let row = Param::number("gain", "Adjust Gain by", 0.0, 0.1, 1);
            let row = if keep { row.keep_decimals() } else { row };
            ParamDialog::new("gain", "Audio Gain", vec![row]).values(Bind::bound(&mut fields)).show(ui);
        });
        fixture.root_value(precision);
        fixture.room(vec2(900.0, 700.0));
        fixture.settle();
        fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    };
    let stepped = craft_ui::text::NumberPrecision::Stepped;
    assert!(shown(stepped, true).iter().any(|text| text == "0.0"), "a row that keeps its decimals writes the tenth");
    assert!(!shown(stepped, false).iter().any(|text| text == "0.0"), "a row that does not trims it");
    assert!(shown(stepped, false).iter().any(|text| text == "0"), "and still shows the number");
    assert!(!shown(craft_ui::text::NumberPrecision::Standard, true).iter().any(|text| text == "0.0"), "the standard precision trims it");
}

/// In a stepped app a number row writes as a drag number does: no places where the number has none, and the finer
/// places a value off the step has, a couple past the step's at most ("100", "23.98" by ones), where
/// writing every decimal of the row would show "100.00" and "23.976".
#[trial]
fn a_stepped_apps_number_row_by_ones_writes_a_whole_number_whole_and_a_fraction_briefly() {
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        ParamDialog::new(
            "speed",
            "Clip Speed",
            vec![Param::number("speed", "Speed", 100.0, 1.0, 2), Param::number("fps", "Frame Rate", 23.976, 1.0, 3)],
        )
        .values(Bind::bound(&mut fields))
        .show(ui);
    });
    fixture.root_value(craft_ui::text::NumberPrecision::Stepped);
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "100"), "a whole number by ones has no decimals: {texts:?}");
    assert!(!texts.iter().any(|text| text == "100.00"), "nor the row's zeros: {texts:?}");
    let fraction = texts.iter().find(|text| text.starts_with("23.9")).expect("the frame rate is shown");
    assert!(fraction.len() < "23.976".len(), "a fraction shows a couple of places, not every one: {fraction}");
}

/// A dialog that closes when unchanged shows Close in place of OK and Cancel until a value differs from the opening one.
#[trial]
fn an_unchanged_dialog_shows_close_until_a_field_changes() {
    let fields = std::rc::Rc::new(std::cell::RefCell::new(DialogFields::new()));
    let shared = fields.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![Param::number("size", "Size", 1.0, 1.0, 0)];
        let mut fields = shared.borrow_mut();
        ParamDialog::new("close", "Properties", rows).close_unchanged(true).values(Bind::bound(&mut *fields)).show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    assert!(fixture.by_label("OK").is_none() && fixture.by_label("Cancel").is_none(), "unchanged: no OK or Cancel");
    fields.borrow_mut().set("size", 5.0_f64);
    fixture.settle();
    assert!(fixture.by_label("OK").is_some() && fixture.by_label("Cancel").is_some(), "after an edit: OK and Cancel");
}

/// A document dialog shows its preview as production does: a small picture of the page at the start, and beside it the
/// pager captioned "Preview: page 2 of 3", not a well across the dialog with the pager centred under it.
#[trial]
fn a_document_dialog_shows_a_small_picture_with_its_pager_beside_it() {
    use craft_ui::patterns::form_dialogs::{PanePager, PreviewState};
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let rows = vec![Param::number("size", "Size", 1.0, 1.0, 0)];
        let texture = egui::load::SizedTexture::new(egui::TextureId::default(), vec2(210.0, 297.0));
        let pager = PanePager { shown: 2, count: 3, back: true, next: true, ..PanePager::default() };

        ParamDialog::new("thumb", "Add watermark", rows)
            .layout(ParamLayout::Document)
            .previews(true)
            .preview(PreviewState::Ready(texture))
            .preview_pager(pager)
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let pane = fixture.by_label("Preview").expect("the pane is shown").rect;
    assert!(pane.width() < 150.0, "the picture is small: {pane:?}");
    let caption = caption(&fixture, "Preview: page 2 of 3");
    assert!(caption.min.x >= pane.max.x, "the pager stands beside the picture: {caption:?} {pane:?}");
}

/// A tabbed document dialog (Document Properties) is an aligned form: the captions share a column, and the text fields
/// fill the width to one right edge, as production's does.
#[trial]
fn a_tabbed_document_dialog_aligns_its_fields_and_fills_the_width() {
    use craft_ui::patterns::form_dialogs::{ParamKind, ParamTab};
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let tabs = vec![ParamTab::new(
            "Description",
            vec![
                Param::new("title", "Title", ParamKind::text("")),
                Param::new("author", "Author", ParamKind::text("")),
                Param::new("keywords", "Keywords", ParamKind::text("")),
            ],
        )];
        ParamDialog::new("props", "Document Properties", Vec::<Param>::new())
            .layout(ParamLayout::Document)
            .tabs(tabs)
            .values(Bind::bound(&mut fields))
            .show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let (title, author, keywords) = (rect_of(&fixture, "Title"), rect_of(&fixture, "Author"), rect_of(&fixture, "Keywords"));
    assert!(
        (title.min.x - author.min.x).abs() < 0.5 && (author.min.x - keywords.min.x).abs() < 0.5,
        "the fields start at one column: {title:?} {author:?} {keywords:?}"
    );
    assert!(
        (title.max.x - author.max.x).abs() < 0.5 && (author.max.x - keywords.max.x).abs() < 0.5,
        "the fields end at one edge: {title:?} {author:?} {keywords:?}"
    );
    assert!(title.width() > 300.0, "the fields fill the dialog: {title:?}");
}

/// In a document dialog whose captions share a column, a radio row with its options in a row keeps its caption in that
/// column, before the options, as production's Orientation row does.
#[trial]
fn a_radio_row_in_a_row_keeps_its_caption_in_a_shared_caption_column() {
    use craft_ui::patterns::form_dialogs::ParamKind;
    let mut fixture = Fixture::new(|ui| {
        let mut fields = DialogFields::new();
        let orient = ParamKind::radio(vec![("portrait".into(), "Portrait".into()), ("landscape".into(), "Landscape".into())], None);
        let rows = vec![Param::number("w", "Width", 1.0, 1.0, 0), Param::new("orient", "Orientation", orient).options_in_row()];
        ParamDialog::new("size", "Slide Size", rows).layout(ParamLayout::Document).caption_column(true).values(Bind::bound(&mut fields)).show(ui);
    });
    fixture.room(vec2(900.0, 700.0));
    fixture.settle();
    let (orientation, width, portrait) = (caption(&fixture, "Orientation"), caption(&fixture, "Width"), rect_of(&fixture, "Portrait"));
    assert!((orientation.min.x - width.min.x).abs() < 0.5, "the caption stands in the caption column: {orientation:?} {width:?}");
    assert!(portrait.min.x >= orientation.max.x, "the options follow the caption: {portrait:?} {orientation:?}");
}
