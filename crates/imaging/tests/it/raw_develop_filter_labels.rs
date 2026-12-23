//! The RAW Develop filter bar's Date, Type, Camera and Lens lists: each reads its name until a value is chosen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::PixelSize;
use craft_imaging::raw::{Demosaic, RawDevelopSettings};
use craft_imaging::ui::raw_develop::{RawDevelopOpen, RawDevelopWorkspace, RawFilmItem, RawFilmMeta, RawTarget};
use craft_ui::dialog::{DialogHost, FullWindowWorkspace as _, HostedWorkspace, dialog_id};
use craft_ui::testing::{Fixture, trial};
use serde_json::json;

use super::raw_develop::{Source, fixture};

fn painted(fixture: &Fixture, word: &str) -> bool {
    fixture.texts().iter().any(|text| text.text == word)
}

#[trial]
fn a_filter_list_reads_its_name_until_a_value_is_chosen() {
    let mut item = RawFilmItem::new("a.NEF");
    item.meta = RawFilmMeta {
        captured: Some("2026-05-01T10:00:00".into()),
        camera: Some("Test Camera".into()),
        lens: Some("Test Lens".into()),
        ..RawFilmMeta::default()
    };
    let open = RawDevelopOpen::new("a.NEF", PixelSize::new(400, 200), RawTarget::OpenRaw, RawDevelopSettings::default())
        .demosaic(Demosaic::Ahd)
        // The strip and its Filter button show only with more than one raw.
        .filmstrip(vec![item, RawFilmItem::new("b.NEF")], 0);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host, &Rc::new(Cell::new(false)));
    host.borrow_mut().open(HostedWorkspace::new(RawDevelopWorkspace::new(open), Source::new()));
    fixture.idle(10);
    let filter = fixture.by_label("Filter").expect("the bar's Filter button");
    fixture.click(&filter).idle(4);
    for name in ["Date", "Type", "Camera", "Lens"] {
        assert!(painted(&fixture, name), "the closed {name} list reads its name");
    }
    assert!(!painted(&fixture, "All"), "no closed list reads All");

    let ctx = fixture.ctx().clone();
    let browse = json!({"filter": {"fileType": "nef"}});
    assert_eq!(host.borrow_mut().set_json_field(&ctx, dialog_id(RawDevelopWorkspace::KEY), "browse", browse), Ok(()));
    fixture.idle(4);
    assert!(painted(&fixture, "nef"), "a chosen value shows on its list");
}
