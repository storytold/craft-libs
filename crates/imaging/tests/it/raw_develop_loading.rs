//! RAW Develop with raws that are still loading: their tiles and the preview show the busy mark, and a raw that has
//! loaded keeps the marks and edits its tile was given meanwhile.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::save_images::NameInput;
use craft_imaging::ui::raw_develop::{RawDevelopEvent, RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmState, RawLabel, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, dialog_id};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use serde_json::{Value, json};

use super::raw_develop::{Hosted, Source, fixture, focus_canvas};

type Host = Rc<RefCell<DialogHost>>;

fn settings(exposure: f32) -> RawDevelopSettings {
    RawDevelopSettings { exposure, ..Default::default() }
}

/// RAW Develop on three raws in `states`, the first shown.
fn opened(states: [RawFilmState; 3]) -> (Host, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    let items = ["one.NEF", "two.NEF", "three.DNG"].into_iter().zip(states).map(|(name, state)| RawFilmItem::new(name).state(state)).collect();
    let open = RawDevelopOpen::new("one.NEF", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        .filmstrip(items, 0);
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    fixture.idle(10);
    (host, fixture)
}

fn set(host: &Host, fixture: &mut Fixture, field: &str, value: Value) {
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), field, value), Ok(()), "{field}");
    fixture.idle(4);
}

fn with<R>(host: &Host, act: impl FnOnce(&mut RawDevelopWorkspace) -> R) -> R {
    act(host.borrow_mut().get_mut::<Hosted>().expect("open").workspace_mut())
}

/// The accessible names of the filmstrip's tiles.
fn tiles(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    tree.keys().into_iter().filter(|key| tree.role_of(*key) == Some(Role::LIST_ITEM)).filter_map(|key| tree.name_of(key).map(str::to_owned)).collect()
}

#[trial]
fn every_loading_raw_has_a_tile_and_the_preview_waits_for_the_one_shown() {
    use RawFilmState::{Loading, Unreadable};
    let (host, mut fixture) = opened([Loading, Loading, Unreadable]);
    let names = tiles(&fixture);
    assert_eq!(names, ["one.NEF, Loading", "two.NEF, Loading", "three.DNG, Unreadable"]);
    assert!(fixture.by_role(Role::CANVAS).is_empty(), "the busy mark stands in for the preview");
    assert!(!fixture.by_role(Role::PROGRESS_INDICATOR).is_empty(), "and is named for a screen reader");

    with(&host, |workspace| workspace.set_item(0, RawFilmItem::new("one.NEF"), NameInput::new("one.NEF")));
    fixture.idle(4);
    assert!(!fixture.by_role(Role::CANVAS).is_empty(), "the preview comes with the raw");
    assert!(tiles(&fixture).iter().any(|name| name == "two.NEF, Loading"), "the others keep loading");
}

#[trial]
fn a_raw_that_has_loaded_keeps_its_marks_and_edits_and_undo_leaves_its_opening_settings() {
    use RawFilmState::{Loading, Ready};
    let (host, mut fixture) = opened([Ready, Loading, Loading]);
    set(&host, &mut fixture, "select", json!([1]));
    set(&host, &mut fixture, "exposure", json!(1.0));
    set(&host, &mut fixture, "rating", json!(4));
    let opens_with = |name: &str| RawFilmItem::new(name).settings(settings(0.5)).demosaic(Demosaic::Ahd);
    with(&host, |workspace| {
        workspace.set_item(1, opens_with("two.NEF"), NameInput::new("two.NEF"));
        workspace.set_item(2, opens_with("three.DNG"), NameInput::new("three.DNG"));
    });
    let held = |index: usize| with(&host, |workspace| workspace.item_settings(index).map(|settings| settings.exposure));
    assert_eq!((held(1), held(2)), (Some(1.0), Some(0.5)), "the edited raw keeps its edit, the other opens with its own settings");
    assert_eq!(with(&host, |workspace| (workspace.items()[1].rating, workspace.items()[1].state)), (4, Ready));

    focus_canvas(&mut fixture);
    fixture.key(Key::Z, Modifiers::COMMAND).idle(4);
    assert_eq!((held(1), held(2)), (Some(0.5), Some(0.5)), "undo takes the edit back and nothing else");
}

#[trial]
fn undo_of_another_photos_edit_leaves_the_settings_a_raw_loaded_with() {
    use RawFilmState::{Loading, Ready};
    let (host, mut fixture) = opened([Loading, Ready, Ready]);
    with(&host, |workspace| workspace.show_item(1, settings(0.0), settings(0.0), Some(Demosaic::Ahd)));
    fixture.idle(4);
    set(&host, &mut fixture, "contrast", json!(20.0));
    set(&host, &mut fixture, "contrast", json!(30.0));
    with(&host, |workspace| workspace.set_item(0, RawFilmItem::new("one.NEF").settings(settings(0.5)), NameInput::new("one.NEF")));
    let exposure = || with(&host, |workspace| workspace.item_settings(0).map(|settings| settings.exposure));
    assert_eq!(exposure(), Some(0.5));
    let _ = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events);
    set(&host, &mut fixture, "undo", json!(true));
    set(&host, &mut fixture, "undo", json!(true));
    set(&host, &mut fixture, "redo", json!(true));
    assert_eq!((with(&host, |workspace| workspace.session().contrast), exposure()), (20.0, Some(0.5)));
    let events = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
    assert!(!events.iter().any(|event| matches!(event, RawDevelopEvent::Item { .. })), "nothing is reported for the raw that loaded: {events:?}");
}

#[trial]
fn a_raw_that_has_loaded_keeps_the_demosaic_chosen_meanwhile() {
    use RawFilmState::{Loading, Ready};
    let (host, mut fixture) = opened([Ready, Loading, Loading]);
    set(&host, &mut fixture, "select", json!([1]));
    set(&host, &mut fixture, "demosaic", json!("bilinear"));
    with(&host, |workspace| {
        for (index, name) in [(1, "two.NEF"), (2, "three.DNG")] {
            workspace.set_item(index, RawFilmItem::new(name).demosaic(Demosaic::Mhc), NameInput::new(name));
        }
    });
    let demosaics = with(&host, |workspace| workspace.items().iter().map(|item| item.demosaic).collect::<Vec<_>>());
    assert_eq!(demosaics, [Some(Demosaic::Bilinear), Some(Demosaic::Bilinear), Some(Demosaic::Mhc)]);
}

#[trial]
fn an_edit_made_while_a_raw_loads_keeps_the_rest_of_the_settings_it_opens_with() {
    use RawFilmState::{Loading, Ready};
    let (host, mut fixture) = opened([Ready, Loading, Loading]);
    set(&host, &mut fixture, "select", json!([1]));
    set(&host, &mut fixture, "exposure", json!(1.0));
    let _ = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events);
    let opens = RawDevelopSettings { exposure: 0.5, contrast: 30.0, ..Default::default() };
    with(&host, |workspace| workspace.set_item(1, RawFilmItem::new("two.NEF").settings(opens), NameInput::new("two.NEF")));
    fixture.idle(4);
    let held = || with(&host, |workspace| workspace.item_settings(1).map(|settings| (settings.exposure, settings.contrast)));
    assert_eq!(held(), Some((1.0, 30.0)), "only the exposure was edited");
    // The app holds what the edit reported before: it is told what the raw has now.
    let events = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
    let told = events.iter().find_map(|event| match event {
        RawDevelopEvent::Item { index: 1, settings, .. } => Some((settings.exposure, settings.contrast)),
        _ => None,
    });
    assert_eq!(told, held(), "{events:?}");

    set(&host, &mut fixture, "undo", json!(true));
    assert_eq!(held(), Some((0.5, 30.0)));
    set(&host, &mut fixture, "redo", json!(true));
    assert_eq!(held(), Some((1.0, 30.0)));
}

#[trial]
fn a_raw_that_has_loaded_brings_the_marks_not_given_meanwhile_and_keeps_its_picture() {
    use RawFilmState::{Loading, Ready};
    let (host, mut fixture) = opened([Ready, Loading, Loading]);
    set(&host, &mut fixture, "select", json!([1]));
    set(&host, &mut fixture, "label", json!("review"));
    let texture = egui::TextureId::User(7);
    with(&host, |workspace| {
        workspace.set_item_picture(1, egui::load::SizedTexture::new(texture, egui::vec2(3.0, 2.0)), false);
        let mut item = RawFilmItem::new("two.NEF");
        (item.rating, item.label, item.rejected) = (4, Some(RawLabel::Select), true);
        workspace.set_item(1, item, NameInput::new("two.NEF"));
    });
    let (rating, label, rejected, picture) = with(&host, |workspace| {
        let item = &workspace.items()[1];
        (item.rating, item.label, item.rejected, item.picture.map(|picture| picture.id))
    });
    assert_eq!((rating, rejected), (4, true), "the marks the file has");
    assert_eq!(label, Some(RawLabel::Review), "but the label given meanwhile");
    assert_eq!(picture, Some(texture), "the picture shown while it loaded stays until there is another");
}

/// Exposure and demosaic of the last report of raw 1, taking the reports.
fn told(host: &Host) -> Option<(f32, Option<Demosaic>)> {
    let events = host.borrow_mut().get_mut::<Hosted>().map(Hosted::take_events).unwrap_or_default();
    events.iter().rev().find_map(|event| match event {
        RawDevelopEvent::Item { index: 1, settings, demosaic } => Some((settings.exposure, *demosaic)),
        _ => None,
    })
}

#[trial]
fn a_raw_whose_settings_were_reported_while_it_loaded_is_reported_again_with_the_ones_it_opens_with() {
    use RawFilmState::{Loading, Ready};
    let opens = || RawFilmItem::new("two.NEF").settings(settings(0.5)).demosaic(Demosaic::Bilinear);
    // Edited and undone, or only the demosaic chosen: the app holds a report with the settings from before the file's.
    for (field, value, undo) in [("exposure", json!(1.0), true), ("demosaic", json!("mhc"), false)] {
        let (host, mut fixture) = opened([Ready, Loading, Loading]);
        set(&host, &mut fixture, "select", json!([1]));
        set(&host, &mut fixture, field, value);
        if undo {
            set(&host, &mut fixture, "undo", json!(true));
        }
        assert_eq!(told(&host).map(|(exposure, _)| exposure), Some(0.0), "{field}: reported while loading");
        with(&host, |workspace| workspace.set_item(1, opens(), NameInput::new("two.NEF")));
        fixture.idle(4);
        let has = with(&host, |workspace| (workspace.item_settings(1).map_or(0.0, |settings| settings.exposure), workspace.items()[1].demosaic));
        assert_eq!(has.0, 0.5, "{field}: the file's settings");
        assert_eq!(told(&host), Some(has), "{field}: the app holds what the workspace has");
    }
    // The raw shown while it loads, and left for another before it has loaded: the app keeps its settings and demosaic then.
    for (field, value, reports, given) in [
        ("demosaic", json!("mhc"), true, true),
        ("demosaic", json!("mhc"), true, false),
        ("demosaic", json!("ahd"), false, true),
        ("label", json!("review"), false, false),
    ] {
        let (host, mut fixture) = opened([Ready, Loading, Loading]);
        if given {
            // A placeholder with settings of its own, which the raw is shown with.
            let placeholder = RawFilmItem::new("two.NEF").state(Loading).settings(settings(0.0)).demosaic(Demosaic::Ahd);
            with(&host, |workspace| workspace.set_item(1, placeholder, NameInput::new("two.NEF")));
        }
        with(&host, |workspace| workspace.show_item(1, settings(0.0), settings(0.0), Some(Demosaic::Ahd)));
        fixture.idle(4);
        set(&host, &mut fixture, field, value.clone());
        with(&host, |workspace| workspace.show_item(0, settings(0.0), settings(0.0), Some(Demosaic::Ahd)));
        fixture.idle(4);
        assert_eq!(told(&host), None, "{field} {value}: the raw shown is not reported as another one");
        with(&host, |workspace| workspace.set_item(1, opens(), NameInput::new("two.NEF")));
        fixture.idle(4);
        let has = with(&host, |workspace| (workspace.item_settings(1).map_or(0.0, |settings| settings.exposure), workspace.items()[1].demosaic));
        assert_eq!(has, (0.5, Some(if reports { Demosaic::Mhc } else { Demosaic::Bilinear })), "{field} {value}: the choice stays");
        assert_eq!(told(&host), reports.then_some(has), "{field} {value}: the app holds what the workspace has");
    }
    // A raw nothing was reported of is the app's own news.
    let (host, mut fixture) = opened([Ready, Loading, Loading]);
    with(&host, |workspace| workspace.set_item(1, opens(), NameInput::new("two.NEF")));
    fixture.idle(4);
    assert_eq!(told(&host), None);
}
