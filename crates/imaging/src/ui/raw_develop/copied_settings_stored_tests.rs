use super::*;
use craft_host::{AppInfo, Host};
use craft_ui::testing::{Fixture, trial};

fn open() -> RawDevelopWorkspace {
    RawDevelopWorkspace::new(RawDevelopOpen::new("photo", PixelSize::new(640, 480), RawTarget::OpenRaw, RawDevelopSettings::default()))
}

#[trial]
fn a_fresh_window_recovers_only_the_groups_copied() {
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let start = || {
        let mut fixture = Fixture::new(|_| {});
        fixture.host(host.clone()).idle(2);
        fixture
    };
    {
        let first = start();
        let ctx = first.ctx();
        let mut source = open();
        source.settings.exposure = 1.5;
        source.settings.temperature = 12.0;
        let fields = sync::requested_fields("copy", &serde_json::json!(["light"])).unwrap();
        source.copy(ctx, fields, &Env::of_root(ctx).words::<RawDevelopWords>());
    }
    let next = start();
    let ctx = next.ctx();
    let mut target = open();
    target.read_slots(ctx);
    assert!(target.settings_enabled(RawDevelopCommands::PasteSettings));
    target.run_settings(ctx, RawDevelopCommands::PasteSettings, &Env::of_root(ctx).words::<RawDevelopWords>());
    assert_eq!(target.settings.exposure, 1.5);
    assert_eq!(target.settings.temperature, 0.0);
}
#[trial]
fn damaged_and_newer_copies_leave_paste_disabled() {
    let settings = RawDevelopSettings { exposure: 1.0, ..Default::default() };
    let fields = sync::requested_fields("copy", &serde_json::json!(["light"])).unwrap();
    let valid = serde_json::to_value(Clipboard { copy: Some(Copied { settings, fields }) }).unwrap();
    for (key, bad) in
        [("version", serde_json::json!(2)), ("groups", serde_json::json!(["unknown"])), ("settings", serde_json::json!({"exposure": 1.0}))]
    {
        let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
        let mut first = Fixture::new(|_| {});
        first.host(host.clone()).idle(2);
        let mut value = valid.clone();
        value["copy"][key] = bad;
        set_saved_value(first.ctx(), &CLIPBOARD_KEY, value);
        let mut next = Fixture::new(|_| {});
        next.host(host).idle(2);
        let mut target = open();
        target.read_slots(next.ctx());
        assert!(target.copied.is_none());
        assert!(!target.settings_enabled(RawDevelopCommands::PasteSettings));
    }
}

#[trial]
fn a_partial_light_pick_survives_alone_or_with_a_whole_group() {
    for with_color in [false, true] {
        let mut fields = sync::Fields::from(["exposure"]);
        if with_color {
            fields.extend(sync::requested_fields("copy", &serde_json::json!(["color"])).unwrap());
        }
        let settings = RawDevelopSettings { exposure: 1.5, contrast: 21.0, saturation: 10.0, ..Default::default() };
        let value = serde_json::to_value(Copied { settings, fields: fields.clone() }).unwrap();
        let restored: Copied = serde_json::from_value(value).unwrap();
        assert_eq!(restored.fields, fields);
        let pasted = sync::copy_fields(&restored.settings, &RawDevelopSettings::default(), &restored.fields);
        assert_eq!(pasted.exposure, 1.5);
        assert_eq!(pasted.contrast, 0.0);
        assert_eq!(pasted.saturation, if with_color { 10.0 } else { 0.0 });
    }
}

#[trial]
fn an_unselected_legacy_curve_does_not_discard_light_settings() {
    let fields = sync::requested_fields("copy", &serde_json::json!(["light"])).unwrap();
    let settings = RawDevelopSettings { exposure: 1.5, point_curve: vec![[128.0, 140.0]], ..Default::default() };
    let value = serde_json::to_value(Copied { settings, fields }).unwrap();
    let restored: Copied = serde_json::from_value(value).unwrap();
    assert_eq!(restored.settings.exposure, 1.5);
    assert!(!restored.fields.contains("pointCurve"));
}

struct NoPreview;

impl RawDevelopSource for NoPreview {
    fn after(&self) -> &dyn RasterSource {
        unreachable!()
    }

    fn before(&self) -> &dyn RasterSource {
        unreachable!()
    }

    fn develop(&self, _: &RawPreviewRequest) -> craft_ui::runtime::pending::Job<crate::ui::wide_angle::PreviewDone, String> {
        unreachable!()
    }

    fn auto(&self, _: &RawDevelopSettings) -> RawDevelopSettings {
        unreachable!()
    }

    fn scope(&self, _: bool, _: bool, _: Option<[f64; 2]>, _: &mut dyn FnMut(Option<crate::ui::scopes::ScopeFrame<'_>>)) {
        unreachable!()
    }

    fn clipping(&self) -> Option<(Arc<crate::scopes::ClippingMask>, craft_ui::primitives::Revision)> {
        None
    }

    fn sample(&self, _: [f64; 2], _: bool, _: bool) -> Option<crate::ui::scopes::ScopeReadout> {
        None
    }

    fn has_selection(&self) -> bool {
        false
    }
}

#[trial]
fn a_refused_batch_before_the_first_pass_does_not_erase_the_saved_copy() {
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build());
    let start = || {
        let mut fixture = Fixture::new(|_| {});
        fixture.host(host.clone()).idle(2);
        fixture
    };
    {
        let first = start();
        let mut source = open();
        source.settings.exposure = 1.5;
        let fields = sync::requested_fields("copy", &serde_json::json!(["light"])).unwrap();
        source.copy(first.ctx(), fields, &Env::of_root(first.ctx()).words::<RawDevelopWords>());
    }
    {
        let next = start();
        let mut target = open();
        let invalid = [("auto".to_owned(), serde_json::json!("invalid"))];
        assert!(target.set_json_fields(next.ctx(), &NoPreview, &invalid).is_err());
        assert!(target.settings_enabled(RawDevelopCommands::PasteSettings));
    }
    let last = start();
    let mut restored = open();
    restored.read_slots(last.ctx());
    restored.run_settings(last.ctx(), RawDevelopCommands::PasteSettings, &Env::of_root(last.ctx()).words::<RawDevelopWords>());
    assert_eq!(restored.settings.exposure, 1.5);
}

#[trial]
fn a_copied_vignette_requires_a_known_style() {
    let fields = sync::requested_fields("copy", &serde_json::json!(["vignette"])).unwrap();
    let mut stored = serde_json::to_value(Copied { settings: RawDevelopSettings::default(), fields }).unwrap();
    for style in ["colorPriority", "paintOverlay", "highlightPriority"] {
        stored["settings"]["vignetteStyle"] = serde_json::json!(style);
        let restored: Copied = serde_json::from_value(stored.clone()).unwrap();
        assert_eq!(serde_json::to_value(restored).unwrap()["settings"]["vignetteStyle"], style);
    }
    stored["settings"]["vignetteStyle"] = serde_json::json!("unknown");
    assert!(serde_json::from_value::<Copied>(stored).is_err());
}

#[trial]
fn an_incomplete_grading_wheel_invalidates_the_copy() {
    let fields = sync::requested_fields("copy", &serde_json::json!(["colorGrading"])).unwrap();
    let valid = serde_json::to_value(Copied { settings: RawDevelopSettings::default(), fields }).unwrap();
    assert!(serde_json::from_value::<Copied>(valid.clone()).is_ok());
    for wheel in ["gradeShadows", "gradeMidtones", "gradeHighlights", "gradeGlobal"] {
        for component in ["hue", "sat", "lum"] {
            let mut broken = valid.clone();
            broken["settings"][wheel].as_object_mut().unwrap().remove(component).unwrap();
            assert!(serde_json::from_value::<Copied>(broken).is_err());
        }
    }
}
