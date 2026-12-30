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
    let mut settings = RawDevelopSettings::default();
    settings.exposure = 1.0;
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
