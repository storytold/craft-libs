//! The link opener: on a native build with one installed, the URLs a pass asks for open through it instead of being
//! left to the integration.

use craft_ui::testing::{Frames, install_spec, trial};
use std::sync::{Arc, Mutex};

/// Asks the platform to open `url` in a new tab, as `Cx::open_url` and an app's own `OpenUrl` both do.
fn ask(ui: &mut egui::Ui, url: &str) {
    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
}

/// A runtime whose link opener records each URL it is handed in the returned list.
fn recording() -> (Frames, Arc<Mutex<Vec<String>>>) {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&opened);
    let mut frames = Frames::uninstalled();
    let spec = install_spec().open_links(move |url| {
        seen.lock().unwrap().push(url.to_owned());
        Ok(())
    });
    craft_ui::install(&frames.ctx, spec).expect("the runtime installs once");
    frames.idle(2, |_| {});
    (frames, opened)
}

#[trial]
fn a_requested_link_opens_once_through_the_installed_opener() {
    let (mut frames, opened) = recording();
    frames.frame(Vec::new(), |ui| ask(ui, "https://example.com/community"));
    assert_eq!(*opened.lock().unwrap(), ["https://example.com/community"], "the opener gets the requested URL");
    assert!(frames.opened().is_empty(), "the request is taken out of the output, so the integration does not see it too");

    frames.idle(2, |_| {});
    assert_eq!(opened.lock().unwrap().len(), 1, "a frame without a request opens nothing again");
}

#[trial]
fn a_link_with_another_scheme_is_dropped_unopened() {
    let (mut frames, opened) = recording();
    frames.frame(Vec::new(), |ui| {
        ask(ui, "javascript:alert(1)");
        ask(ui, "file:///C:/Windows/System32/calc.exe");
        ask(ui, "FILE://host/share/run.lnk");
        ask(ui, "MAILTO:team@example.com");
    });
    assert_eq!(*opened.lock().unwrap(), ["MAILTO:team@example.com"], "only the mailto link reaches the opener");
    assert!(frames.opened().is_empty(), "the refused request does not reach the integration either");
}

#[trial]
fn without_an_opener_the_request_stays_for_the_integration() {
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec()).expect("the runtime installs once");
    frames.idle(2, |_| {});
    frames.frame(Vec::new(), |ui| ask(ui, "https://example.com/help"));
    assert_eq!(
        frames.opened(),
        [craft_ui::runtime::open::OpenRequest::url("https://example.com/help", true)],
        "the integration gets the request as it was asked"
    );
}

/// `open::run`, the runner of `Cx::open_url`'s requests, opens a URL through the installed opener and refuses any
/// other scheme than `http`, `https` and `mailto`, as the opener's route for egui's own requests does.
#[trial]
fn a_requested_url_opens_through_the_installed_opener_and_another_scheme_is_refused() {
    use craft_ui::runtime::open::{self, OpenRequest};
    let (frames, opened) = recording();
    for refused in ["javascript:alert(1)", "file:///etc/passwd", "FILE://host/share/run.lnk", "no-scheme"] {
        assert!(open::run(&frames.ctx, &OpenRequest::url(refused, true)).is_err(), "{refused} is refused");
    }
    assert!(opened.lock().unwrap().is_empty(), "no refused URL reaches the opener");
    open::run(&frames.ctx, &OpenRequest::url("HTTPS://example.com/help", true)).expect("an https link opens");
    assert_eq!(*opened.lock().unwrap(), ["HTTPS://example.com/help"], "the installed opener gets the URL");
}
