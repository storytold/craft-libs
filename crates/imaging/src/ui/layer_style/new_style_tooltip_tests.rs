//! The frame's New Style button explains which settings it saves, whichever page is open.

use super::HostedLayerStyle;
use crate::layer_style::{LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_ui::contract::tooltip::hovered_hint;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, Vec2};

#[trial]
fn new_style_describes_the_current_settings_across_pages() {
    for page in [LayerStylePage::Styles, LayerStylePage::Blending] {
        let mut draft = LayerStyleDraft::new(LayerStyle::default());
        draft.page = page;
        let mut host = DialogHost::new();
        host.open(HostedLayerStyle::new("Layer Style", draft, vec!["R".to_owned(), "G".to_owned(), "B".to_owned()]));
        let mut fixture = Fixture::new(move |ui| host.run(ui));
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(10);
        let button = fixture.by_label("New Style…").expect("the named footer button");
        fixture.frame(vec![Event::PointerMoved(button.center())]).settle();
        let hint = hovered_hint(fixture.ctx()).expect("New Style hover help");
        assert!(hint.contains("current settings") && hint.contains("new style"), "{hint}");
    }
}
