//! craft-update's `tests/it/update.rs`, whose dialogs draw the icon that a host job rasterizes.

fn photocraft() -> craft_host::HostBuilder {
    Host::builder(AppInfo { id: "photocraft", name: "PhotoCraft", version: "1.0" })
}

fn rig_for(dialogs: DialogHost, host: Host) -> (Fixture, Dialogs) {
    let dialogs: Dialogs = Rc::new(RefCell::new(dialogs));
    let shown = dialogs.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.host(Arc::new(host));
    fixture.settle();
    (fixture, dialogs)
}

fn check_dialog_head(host: Host) -> (usize, bool) {
    let (mut fixture, _) = rig_for(DialogHost::new(), host);
    let textured = textured_shapes(&mut fixture);
    (textured, fixture.texts().iter().any(|t| t.text == "P"))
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
    let (with_icon, initial_with_icon) = check_dialog_head(photocraft().app_icon(AppIconSource::new(icon())).build());
    let (without, initial_without) = check_dialog_head(photocraft().build());
    assert!(with_icon > without, "the icon paints a picture: {with_icon} textured shapes against {without}");
    assert!(!initial_with_icon, "the icon takes the initial's place");
    assert!(initial_without, "no icon: the initial");
}

#[trial]
fn the_updaters_prompt_shows_the_apps_icon_and_accent() {
    let shown = |app: &'static App| {
        let host = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" }).build();
        let (mut fixture, _) = rig_for(DialogHost::new(), host);
        textured_shapes(&mut fixture)
    };
    assert!(shown(branded()) > shown(&PDFCRAFT));
}

fn bare() -> craft_host::HostBuilder {
    Host::builder(AppInfo { id: "gridcraft", name: "GridCraft", version: "1.0" })
}

/// One of the two hosts gets jobs.
#[trial]
fn both_hosts_show_the_icon() {
    let mut inline = rig_for(DialogHost::new(), photocraft_host().jobs(Arc::new(InlineJobs)).build());
    let mut plain = rig_for(DialogHost::new(), bare().build());
    assert_eq!(textured_shapes(&mut inline), textured_shapes(&mut plain));
}

/// One branch builds the host without jobs.
#[trial]
fn a_branch_can_leave_the_jobs_out() {
    let builder = Host::builder(AppInfo { id: "cadcraft", name: "CadCraft", version: "1.0" });
    let host = if inline() { builder.jobs(Arc::new(InlineJobs)).build() } else { builder.build() };
    assert_eq!(textured_shapes(&mut rig_for(DialogHost::new(), host)), 1);
}

/// The second `builder` gets jobs, the first does not.
#[trial]
fn a_shadowed_builder_is_another_builder() {
    let builder = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" });
    let mut plain = rig_for(DialogHost::new(), builder.build());
    let builder = Host::builder(AppInfo { id: "pdfcraft", name: "PdfCraft", version: "0.23.0" });
    let mut inline = rig_for(DialogHost::new(), builder.jobs(Arc::new(InlineJobs)).build());
    assert_eq!(textured_shapes(&mut inline), textured_shapes(&mut plain));
}
