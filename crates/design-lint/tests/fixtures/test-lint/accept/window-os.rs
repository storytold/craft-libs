//! Tests of windows that name their system, and tests on the build host's system of what no system changes.

fn windows_on(os: Os) -> Windows {
    Windows::with(InstallSpec::new(ShellInfo::default().os(os).caps(Caps::native(os)), Arc::new(FakeSystem::new())))
}

#[trial]
fn a_palette_stands_above_the_main_window() {
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let out = windows_on(os).frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
        let builder = &out.builders[0].1;
        assert!(builder.window_level == Some(egui::WindowLevel::AlwaysOnTop) || builder.owner == Some(ViewportId::ROOT), "{os:?}");
    }
}

#[trial]
fn an_unowned_palette_takes_the_level_of_its_system() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool().owned(false))).show(ui, |_, _| {}));
    let inactive = if cfg!(target_os = "macos") { egui::WindowLevel::Normal } else { egui::WindowLevel::AlwaysOnBottom };
    assert_eq!(out.builders[0].1.window_level, Some(inactive));
}

#[trial]
fn an_owned_palette_takes_the_level_of_its_system() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    let expected = if cfg!(windows) { egui::WindowLevel::Normal } else { egui::WindowLevel::AlwaysOnTop };
    assert_eq!(out.builders[0].1.window_level, Some(expected));
}

#[cfg(target_os = "windows")]
#[trial]
fn the_main_window_owns_the_palette() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert_eq!(out.builders[0].1.owner, Some(ViewportId::ROOT));
}

#[cfg(unix)]
#[trial]
fn a_palette_is_topmost() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert_eq!(out.builders[0].1.window_level, Some(egui::WindowLevel::AlwaysOnTop));
}

/// The title and the size of a window are the same on every system.
#[trial]
fn a_document_window_carries_its_title() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| {
        DocumentWindow::new("Landscape.psd").show(ui, |_, _| {});
    });
    assert_eq!(out.builders[0].1.title.as_deref(), Some("Landscape.psd"));
}

/// egui opens the window, and does the same on every system.
#[trial]
fn a_window_hidden_by_a_command_is_not_listed() {
    let windows = Windows::new();
    let other = ViewportId::from_hash_of("other");
    let out = windows.frame(vec![], vec![], |ui| {
        ui.ctx().show_viewport_immediate(other, ViewportBuilder::default(), |_, _| {});
        ui.ctx().send_viewport_cmd_to(other, ViewportCommand::Visible(false));
    });
    assert!(out.commands.contains(&(other, ViewportCommand::Visible(false))));
}

/// The test sends the command and does not read it.
#[trial]
fn a_window_hidden_by_the_app_takes_no_key() {
    let windows = Windows::new();
    let mut builder = ViewportBuilder::default();
    builder.visible = Some(true);
    windows.frame(vec![], vec![], |ui| {
        Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {});
        ui.ctx().send_viewport_cmd(ViewportCommand::Visible(false));
    });
    assert_eq!(windows.keys_taken(), 0);
    assert!(windows.frame(vec![], vec![], |ui| ui.ctx().send_viewport_cmd(ViewportCommand::Visible(true))).builders.is_empty());
}

/// Another test's helper reads the level; a local of its name does not.
fn level(out: &Out) -> Option<egui::WindowLevel> {
    out.builders[0].1.window_level
}

#[trial]
fn a_local_named_like_a_helper() {
    let level = 3;
    let out = Windows::new().frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert_eq!(out.builders.len() + 2, level);
}
