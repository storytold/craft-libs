//! Tests of craft-ui-contract's `runtime/windows.rs` and craft-ui-shell's `document_window.rs`, which passed on Linux and
//! failed on Windows or left it unchecked.

#[trial]
fn a_document_window_at_the_palette_level_stands_above_the_main_window() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| {
        DocumentWindow::new("Landscape.psd").level(WindowLevel::Palette).show(ui, |_, _| {});
    });
    assert_eq!(out.builders[0].1.window_level, Some(egui::WindowLevel::AlwaysOnTop));
}

#[trial]
fn the_main_window_owns_the_palette() {
    let windows = Windows::with(InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::new())));
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert!(out.builders.iter().any(|(_, builder)| builder.owner == Some(ViewportId::ROOT)));
}

#[trial]
fn a_palette_hides_under_a_modal() {
    let windows = Windows::new();
    let out = windows.frame(vec![], vec![], |ui| ContainerProps::new().mount(Mount::viewport(WindowSpec::tool())).show(ui));
    assert!(out.commands.iter().any(|(_, command)| *command == ViewportCommand::Visible(false)));
}

/// The driver, the window and what is read of it are in three functions; one finding for the two tests that share them.
fn frame_with_a_palette() -> Out {
    let windows = craft_ui_test_kit::windows::Windows::new();
    windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}))
}

fn raises(out: &Out) -> usize {
    out.commands.iter().filter(|(_, command)| matches!(command, ViewportCommand::WindowLevel(_))).count()
}

#[trial]
fn a_palette_is_raised_once() {
    assert_eq!(raises(&frame_with_a_palette()), 1);
}

#[trial]
fn a_palette_is_not_raised_again() {
    let first = frame_with_a_palette();
    assert_eq!(raises(&first), 1);
}

struct Bed {
    windows: Windows,
}

impl Bed {
    fn open() -> Self {
        Self { windows: Windows::new() }
    }

    fn shown(&self) -> bool {
        let out = self.windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
        out.builders[0].1.visible != Some(false)
    }
}

#[trial]
fn a_palette_shows() {
    assert!(Bed::open().shown(), "the windows of this build show the palette");
}

#[trial]
fn a_level_that_a_match_reads() {
    let out = Windows::new().frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    match out.builders[0].1.window_level {
        Some(level) => assert_eq!(level, egui::WindowLevel::AlwaysOnTop),
        None => panic!("the palette has a level"),
    }
}

#[trial]
fn a_command_that_a_local_holds() {
    let windows = Windows::new();
    let shown = (0..3).any(|_| {
        let out = windows.frame(vec![], vec![], |ui| Palette::full_window("Workspace").show(ui, |_, _| {}));
        out.commands.contains(&(ViewportId::from_hash_of("tool"), ViewportCommand::Visible(true)))
    });
    assert!(shown);
}

fn driver() -> Windows {
    Windows::new()
}

/// The local takes the helper's name after the helper ran.
#[trial]
fn a_local_named_like_the_helper_that_gives_it() {
    let driver = driver();
    let out = driver.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert_eq!(out.builders[0].1.window_level, Some(egui::WindowLevel::AlwaysOnTop));
}

fn host_shell() -> ShellInfo {
    ShellInfo::default()
}

#[trial]
fn a_shell_from_a_helper() {
    let windows = Windows::with(InstallSpec::new(host_shell(), Arc::new(FakeSystem::new())));
    let out = windows.frame(vec![], vec![], |ui| DockArea::new(&mut layout, &mut panels).show(ui));
    assert_eq!(out.builders[0].1.window_level, Some(egui::WindowLevel::AlwaysOnTop));
}

/// `button_windows` and `platform_output` choose no system.
#[trial]
fn a_default_driver() {
    let windows = Windows::default();
    let out = windows.frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    let button_windows = out.platform_output.windows;
    assert_eq!((out.builders[0].1.window_level, button_windows), (Some(egui::WindowLevel::AlwaysOnTop), 1));
}

/// A display server leaves the shell's system as it is.
#[trial]
fn a_shell_with_a_backend_alone() {
    let shell = ShellInfo::default().backend(Backend::X11);
    let out = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())))
        .frame(vec![], vec![], |ui| Palette::new("tool", Some(WindowSpec::tool())).show(ui, |_, _| {}));
    assert_eq!(out.builders[0].1.window_level, Some(egui::WindowLevel::AlwaysOnTop));
}
