//! craft-update's `tests/it/update.rs`, with hosts that run their jobs inline.

fn photocraft() -> craft_host::HostBuilder {
    trial_host(AppInfo { id: "photocraft", name: "PhotoCraft", version: "1.0" })
}

fn trial_host(info: AppInfo) -> craft_host::HostBuilder {
    Host::builder(info).jobs(Arc::new(InlineJobs))
}

fn rig_for(dialogs: DialogHost, host: Host) -> Fixture {
    let mut fixture = Fixture::new(move |ui| dialogs.run(ui));
    fixture.host(Arc::new(host));
    fixture.settle();
    fixture
}

fn textured_shapes(fixture: &mut Fixture) -> usize {
    fixture
        .frame_shapes()
        .iter()
        .filter(|shape| matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()))
        .count()
}

#[trial]
fn the_update_dialogs_show_the_icon_the_app_gives_its_host() {
    let with_icon = rig_for(DialogHost::new(), photocraft().app_icon(AppIconSource::new(icon())).build());
    let without = rig_for(DialogHost::new(), photocraft().build());
    assert!(textured_shapes(&mut with_icon) > textured_shapes(&mut without));
}

/// Builders that get their jobs after the call that makes them.
fn bare() -> craft_host::HostBuilder {
    Host::builder(AppInfo { id: "gridcraft", name: "GridCraft", version: "1.0" })
}

#[trial]
fn the_builder_gets_its_jobs_later() {
    let builder = Host::builder(AppInfo { id: "wordcraft", name: "WordCraft", version: "1.0" });
    let mut plain = rig_for(DialogHost::new(), builder.jobs(Arc::new(InlineJobs)).build());
    let mut assigned = Host::builder(AppInfo { id: "cadcraft", name: "CadCraft", version: "1.0" });
    assigned = assigned.jobs(Arc::new(InlineJobs));
    assert_eq!(textured_shapes(&mut rig_for(DialogHost::new(), assigned.build())), 1);
    let mut other = rig_for(DialogHost::new(), bare().jobs(Arc::new(InlineJobs)).build());
    assert_eq!(textured_shapes(&mut plain), textured_shapes(&mut other));
}

/// Reads text, which no job draws.
#[trial]
fn the_dialog_shows_the_apps_name() {
    let host = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" }).build();
    let fixture = rig_for(DialogHost::new(), host);
    assert!(fixture.texts().iter().any(|t| t.text == "PdfCraft"));
}
