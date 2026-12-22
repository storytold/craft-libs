//! Save for Web's Color Table list: the entries of the reference dialog's colour reduction list, its groups and
//! tooltip, and the Custom entry a hand edit of the table switches to.

use craft_behavior::PixelSize;
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, StackDialog};
use craft_ui::patterns::form_dialogs::{ColorTable, ColorTableEdit, ColorTableEvent, HostedSaveForWeb, SaveForWebOptions, WebFormat, WebVariant};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::load::SizedTexture;
use egui::{Key, Modifiers, Vec2, pos2};
use std::cell::RefCell;
use std::rc::Rc;

const IMAGE: PixelSize = PixelSize::new(200, 100);

/// The list the reference dialog shows for GIF and PNG-8, in its order.
const REFERENCE_LIST: [ColorTable; 9] = [
    ColorTable::Perceptual,
    ColorTable::Selective,
    ColorTable::Adaptive,
    ColorTable::Restrictive,
    ColorTable::Custom,
    ColorTable::BlackWhite,
    ColorTable::Grayscale,
    ColorTable::SystemMac,
    ColorTable::SystemWindows,
];

/// The reference dialog's entries for `REFERENCE_LIST`, top to bottom.
const REFERENCE_LABELS: [&str; 9] =
    ["Perceptual", "Selective", "Adaptive", "Restrictive", "Custom", "Black - White", "Grayscale", "Mac OS", "Windows"];

fn texture() -> SizedTexture {
    SizedTexture::new(egui::TextureId::Managed(1), Vec2::new(200.0, 100.0))
}

/// A GIF of 8 colours, so the Color Table row shows.
fn gif() -> SaveForWebOptions {
    let mut options = SaveForWebOptions::default();
    options.format = WebFormat::Gif;
    options.colors = 8;
    options
}

/// A host running `web` every pass, in a room large enough for the dialog.
fn open(web: HostedSaveForWeb) -> (Rc<RefCell<DialogHost>>, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    host.borrow_mut().open(web);
    fixture.settle();
    (host, fixture)
}

fn with_web<R>(host: &Rc<RefCell<DialogHost>>, f: impl FnOnce(&mut HostedSaveForWeb) -> R) -> R {
    f(host.borrow_mut().get_mut::<HostedSaveForWeb>().expect("the dialog is open"))
}

fn table_events(host: &Rc<RefCell<DialogHost>>) -> Vec<ColorTableEdit> {
    with_web(host, HostedSaveForWeb::take_table_events).into_iter().map(|event: ColorTableEvent| event.edit).collect()
}

/// The Color Table list's closed field.
fn color_table_select(fixture: &Fixture) -> Target {
    fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|select| fixture.tree().name_of(select.node).is_some_and(|name| name.starts_with("Color Table")))
        .expect("the Color Table list")
}

/// Opens the Color Table list and gives its options top to bottom.
fn open_list(fixture: &mut Fixture) -> Vec<Target> {
    let select = color_table_select(fixture);
    fixture.access(AccessActionKind::Focus, &select).idle(2);
    fixture.key(Key::Space, Modifiers::NONE).idle(3);
    let mut options = fixture.by_role(Role::LIST_BOX_OPTION);
    options.sort_by(|a, b| a.center().y.total_cmp(&b.center().y));
    options
}

#[trial]
fn the_color_table_list_reads_as_the_reference_list_with_its_groups_apart() {
    let (_host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif()).color_tables(REFERENCE_LIST.to_vec()));
    let select = color_table_select(&fixture);
    let described = fixture.tree().description_of(select.node).unwrap_or_default().to_owned();
    assert!(described.contains("Color reduction algorithm"), "the list's tooltip describes it: {described:?}");

    let options = open_list(&mut fixture);
    let names: Vec<String> = options.iter().map(|option| fixture.tree().name_of(option.node).expect("a named option").to_owned()).collect();
    assert_eq!(names, REFERENCE_LABELS);

    // The space between two rows: a separator widens it.
    let gap = |above: usize| options[above + 1].rect.top() - options[above].rect.bottom();
    let within = gap(0);
    assert!(gap(3) > within, "a separator stands between Restrictive and Custom");
    assert!(gap(4) > within, "a separator stands between Custom and Black - White");
    for above in [1, 2, 5, 6, 7] {
        assert!(gap(above) <= within, "no separator after {:?}", names[above]);
    }
}

#[trial]
fn changing_the_tables_colours_by_hand_switches_the_list_to_custom_and_keeps_the_edit() {
    for (tables, switches) in [(REFERENCE_LIST.to_vec(), true), (vec![ColorTable::Perceptual, ColorTable::Selective, ColorTable::Adaptive], false)] {
        let (host, mut fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif()).color_tables(tables));
        let revision = with_web(&host, |web| web.wanted_variants().first().map_or(1, |want| want.request.revision));
        let palette = vec![[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255]];
        with_web(&host, |web| web.set_variant(WebVariant::new(0, revision, texture(), 1000).colors(4).palette(palette)));
        fixture.settle();
        let tree = fixture.tree();
        let pane = tree
            .keys()
            .into_iter()
            .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with("Optimized: ")))
            .and_then(|key| fixture.target(key))
            .expect("the Optimized pane");
        fixture.click_at(pos2(pane.rect.left() + 4.0, pane.rect.center().y)).idle(2);
        let before = with_web(&host, |web| web.current().color_table);
        with_web(&host, |web| web.set_json_field(fixture.ctx(), "colorSelection", serde_json::json!(["#ff0000"]))).expect("a selection");
        fixture.idle(4);

        let delete = fixture.by_label("Delete Color").expect("the Delete button");
        fixture.click(&delete).idle(4);
        let events = table_events(&host);
        assert!(events.contains(&ColorTableEdit::Delete), "the host gets the edit");
        assert!(!events.contains(&ColorTableEdit::Restore), "the switch keeps the edit");
        let after = with_web(&host, |web| web.current().color_table);
        if switches {
            assert_eq!(after, ColorTable::Custom, "a list with Custom switches to it");
        } else {
            assert_eq!(after, before, "a list without Custom keeps its pick");
        }
    }
}

#[trial]
fn automation_picks_the_new_tables_by_name_and_a_switch_to_custom_keeps_the_edits() {
    let (host, fixture) = open(HostedSaveForWeb::new("poster.psd", IMAGE, texture()).options(gif()).color_tables(REFERENCE_LIST.to_vec()));
    let _ = table_events(&host);
    for (name, table) in [("systemMac", ColorTable::SystemMac), ("systemWindows", ColorTable::SystemWindows), ("blackWhite", ColorTable::BlackWhite)]
    {
        with_web(&host, |web| web.set_json_field(fixture.ctx(), "colorTable", name.into())).expect("a listed table");
        assert_eq!(with_web(&host, |web| web.current().color_table), table);
        assert_eq!(table_events(&host), [ColorTableEdit::Restore], "another table drops the edits");
    }
    with_web(&host, |web| web.set_json_field(fixture.ctx(), "colorTable", "custom".into())).expect("Custom is listed");
    assert_eq!(with_web(&host, |web| web.current().color_table), ColorTable::Custom);
    assert!(table_events(&host).is_empty(), "the Custom table is the edits, so the switch keeps them");
}
