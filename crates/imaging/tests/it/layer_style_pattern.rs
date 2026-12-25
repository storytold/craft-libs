//! The Pattern Overlay page with the host's settings: the title of its group and the picker settings of its Pattern
//! field.

use std::collections::HashMap;
use std::sync::Arc;

use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_imaging::ui::layer_style::{LayerStyleDialog, PatternPickerFn};
use craft_ui::contract::Role;
use craft_ui::list::ThumbSize;
use craft_ui::patterns::presets::{PresetFns, PresetPicker, PresetRow, PresetSource};
use craft_ui::runtime::env::Label;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::Vec2;

/// The room the dialog is shown in.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

/// The host's picker settings as the dialog takes them.
fn adjust(f: impl for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'static) -> Arc<PatternPickerFn<'static>> {
    Arc::new(f)
}

/// The dialog on a Pattern Overlay with the host's `titles` and picker settings.
fn rig(titles: Option<HashMap<EffectKind, Label>>, picker: Option<Arc<PatternPickerFn<'static>>>) -> Fixture {
    let spec = EffectSpec::photoshop(EffectKind::PatternOverlay);
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::PatternOverlay, on: true, params: spec.defaults.clone() }];
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    let specs = vec![spec];
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let rows = |_: &(), _: &_| {
        vec![
            PresetRow::group("g".to_owned(), "Basics", 0),
            PresetRow::item("Dots".to_owned(), "Dots", 1),
            PresetRow::item("Grid".to_owned(), "Grid", 1),
        ]
    };
    let patterns = PresetSource::new((), PresetFns::new(rows).thumb(|_, cx, rect, _| cx.checker(rect)));
    let mut fixture = Fixture::new(move |ui| {
        let mut dialog = LayerStyleDialog::new("Layer Style", &draft, &channels).specs(&specs).patterns(&patterns);
        if let Some(titles) = titles.as_ref() {
            dialog = dialog.group_titles(titles);
        }
        if let Some(picker) = picker.as_deref() {
            dialog = dialog.pattern_picker(picker);
        }
        let _ = dialog.show(ui);
    });
    fixture.room(ROOM).settle();
    fixture
}

/// The nodes of `role` named `label`.
fn named(fixture: &Fixture, role: Role, label: &str) -> Vec<Target> {
    fixture.by_role(role).into_iter().filter(|target| name(fixture.tree(), target.node) == Some(label)).collect()
}

/// The page's group takes the title the host gives its effect, in place of the effect's name the page's heading
/// already shows.
#[trial]
fn the_pattern_overlay_group_takes_the_hosts_title() {
    let plain = rig(None, None);
    let titled = rig(Some(HashMap::from([(EffectKind::PatternOverlay, Label::from("Pattern"))])), None);
    assert!(named(&titled, Role::GROUP, "Pattern").len() > named(&plain, Role::GROUP, "Pattern").len(), "the host's title names a group");
    assert!(
        named(&titled, Role::GROUP, "Pattern Overlay").len() < named(&plain, Role::GROUP, "Pattern Overlay").len(),
        "the effect's name no longer titles the group"
    );
}

/// The host's picker settings reach the Pattern field: a larger thumbnail makes a taller field.
#[trial]
fn the_hosts_pattern_picker_settings_reach_the_field() {
    let field =
        |fixture: &Fixture| named(fixture, Role::COMBO_BOX, "Pattern").into_iter().next().unwrap_or_else(|| panic!("a Pattern field")).rect.height();
    let plain = rig(None, None);
    let large = rig(None, Some(adjust(|picker| picker.face_thumb_size(ThumbSize::Large))));
    assert!(field(&large) > field(&plain), "the large thumbnail makes the field taller");
}
