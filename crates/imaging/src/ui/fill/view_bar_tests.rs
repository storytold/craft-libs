//! The Hand and Zoom tools' options bar in Content-Aware Fill: the view buttons, the Zoom tool's direction and Scrubby
//! Zoom, what the buttons change and the keyboard path through them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use egui::{Color32, ColorImage, Key, Modifiers, vec2};

use craft_behavior::kurbo::Rect;
use craft_behavior::{Mixed, PixelSize};
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::dialog::{DialogHost, HostedWorkspace};
use craft_ui::primitives::Revision;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::pending::Job;
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, Target, trial};

use super::{ContentAwareFillWorkspace, FillLimits, FillOpen, FillPreviewRequest, FillSource, FillTool, SamplingPlane};
use crate::ui::wide_angle::PreviewDone;

/// The layer the workspace opens on, in document pixels: small, so a fitted view is magnified and 100% zooms out.
const LAYER: PixelSize = PixelSize::new(200, 100);

/// The three view buttons, in their order.
const VIEW_BUTTONS: [&str; 3] = ["100%", "Fit Screen", "Fill Screen"];

/// A flat grey picture.
struct Grey;

impl RasterSource for Grey {
    fn size(&self) -> PixelSize {
        LAYER
    }

    fn revision(&self) -> Revision {
        Revision::new(1)
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::from_gray(128));
    }
}

/// The app's side: the picture as the image and as the preview; its preview job fails.
struct Source;

impl FillSource for Source {
    fn image(&self) -> &dyn RasterSource {
        &Grey
    }

    fn sampling(&self) -> Option<&SamplingPlane> {
        None
    }

    fn fill_area(&self) -> Option<&SamplingPlane> {
        None
    }

    fn sampling_window(&self) -> Option<Rect> {
        None
    }

    fn preview(&self) -> Option<&dyn RasterSource> {
        Some(&Grey)
    }

    fn preview_job(&self, _: &FillPreviewRequest) -> Job<PreviewDone, String> {
        Job::new(|_, _| Err("no engine in this test".to_owned()))
    }
}

type Hosted = HostedWorkspace<ContentAwareFillWorkspace>;

/// The workspace on a dialog host in a fixture, with `tool` picked.
struct Rig {
    fixture: Fixture,
    host: Rc<RefCell<DialogHost>>,
}

impl Rig {
    fn new(tool: FillTool) -> Rig {
        let open = FillOpen::new([LAYER.width, LAYER.height], "Layer 1", FillLimits::new(100, 10_000));
        let mut workspace = ContentAwareFillWorkspace::new(open);
        workspace.set_tool(tool);
        let source: Arc<dyn FillSource> = Arc::new(Source);
        let mut host = DialogHost::new();
        host.open(HostedWorkspace::new(workspace, source));
        let host = Rc::new(RefCell::new(host));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            host.run(ui);
            if let Some(hosted) = host.get_mut::<Hosted>() {
                hosted.take_events();
            }
        });
        fixture.room(vec2(1400.0, 900.0)).settle();
        Rig { fixture, host }
    }

    /// Reads the workspace between passes.
    fn with<R>(&self, read: impl FnOnce(&mut ContentAwareFillWorkspace) -> R) -> R {
        let mut host = self.host.borrow_mut();
        read(host.get_mut::<Hosted>().expect("the workspace is open").workspace_mut())
    }

    /// The device zooms of the workspace's canvas and of the Preview panel.
    fn zooms(&self) -> (f64, f64) {
        self.with(|workspace| (workspace.view.device_zoom(), workspace.preview_view.device_zoom()))
    }

    /// The options bar's nodes, in tree order.
    fn bar(&self) -> Vec<NodeKey> {
        let tree = self.fixture.tree();
        // The bar is the group named "Options" (the tool strip is the toolbar).
        let bar = tree.keys().into_iter().find(|key| tree.name_of(*key) == Some("Options")).expect("the options bar");
        let mut found = Vec::new();
        let mut pending = vec![bar];
        while let Some(key) = pending.pop() {
            found.push(key);
            pending.extend(tree.children_of(key).into_iter().rev());
        }
        found
    }

    /// The names of the bar's interactive controls, in tree order.
    fn names(&self) -> Vec<String> {
        let tree = self.fixture.tree();
        self.bar()
            .into_iter()
            .filter(|key| {
                matches!(tree.role_of(*key), Some(Role::BUTTON | Role::CHECK_BOX | Role::RADIO_BUTTON | Role::TEXT_INPUT | Role::SPIN_BUTTON))
            })
            .filter_map(|key| tree.name_of(key).map(str::to_owned))
            .collect()
    }

    /// The bar's control named `name`.
    fn control(&self, name: &str) -> Target {
        let tree = self.fixture.tree();
        let node = self.bar().into_iter().find(|key| tree.name_of(*key) == Some(name) && tree.role_of(*key) != Some(Role::LABEL));
        node.and_then(|node| self.fixture.target(node)).unwrap_or_else(|| panic!("the bar has {name}: {:?}", self.names()))
    }

    /// Whether the bar's control named `name` is on: checked, pressed or selected.
    fn on(&self, name: &str) -> bool {
        let tree = self.fixture.tree();
        let node = self.control(name).node;
        tree.toggled_of(node) == Some(Mixed::Same(true)) || tree.selected_of(node) == Some(true)
    }

    /// The name of the node that holds the focus.
    fn focused(&self) -> Option<String> {
        let tree = self.fixture.tree();
        tree.name_of(tree.focused_key()).map(str::to_owned)
    }

    /// Presses Tab until one of the bar's controls named `names` holds the focus.
    fn tab_to(&mut self, names: &[&str]) {
        for _ in 0..80 {
            let focused = self.fixture.tree().focused_key();
            if self.bar().contains(&focused) && self.focused().is_some_and(|name| names.contains(&name.as_str())) {
                return;
            }
            self.fixture.key(Key::Tab, Modifiers::NONE);
        }
        panic!("Tab reaches one of {names:?} in the bar");
    }

    /// Clicks the middle of the main canvas.
    fn click_canvas(&mut self) {
        let canvas = self.fixture.by_role(Role::CANVAS).into_iter().next().expect("the workspace shows a canvas");
        self.fixture.click_at(canvas.center()).idle(2);
    }

    /// Clicks the bar's control named `name`.
    fn click(&mut self, name: &str) {
        let target = self.control(name);
        self.fixture.click(&target).idle(2);
    }
}

/// The positions of `wanted` among `names`, each found.
fn order_of(names: &[String], wanted: &[&str]) -> Vec<usize> {
    wanted.iter().map(|name| names.iter().position(|seen| seen == name).unwrap_or_else(|| panic!("{name} in {names:?}"))).collect()
}

/// The Hand's bar is the three view buttons in order, without the window-wide Scroll All Windows.
#[trial]
fn hand_shows_the_three_view_buttons_in_order() {
    let rig = Rig::new(FillTool::Hand);
    let names = rig.names();
    let at = order_of(&names, &VIEW_BUTTONS);
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "100%, Fit Screen, Fill Screen in order: {names:?}");
    assert!(!names.iter().any(|name| name == "Scroll All Windows"), "the workspace has one canvas: {names:?}");
}

/// The Zoom's bar: Zoom In (picked) and Zoom Out, Scrubby Zoom (on), then the view buttons; no Zoom field and no
/// window-wide options.
#[trial]
fn zoom_shows_its_controls_with_zoom_in_and_scrubby_on() {
    let rig = Rig::new(FillTool::Zoom);
    let names = rig.names();
    let at = order_of(&names, &["Zoom In", "Zoom Out", "Scrubby Zoom", "100%", "Fit Screen", "Fill Screen"]);
    assert!(at.windows(2).all(|pair| pair[0] < pair[1]), "the controls in order: {names:?}");
    assert!(rig.on("Zoom In") && !rig.on("Zoom Out"), "Zoom In is picked when the workspace opens");
    assert!(rig.on("Scrubby Zoom"), "Scrubby Zoom is on when the workspace opens");
    assert!(!names.iter().any(|name| name == "Resize Windows to Fit" || name == "Zoom"), "no window option or Zoom field: {names:?}");
}

/// Zoom Out and Zoom In in the bar set which way a click on the canvas zooms.
#[trial]
fn zoom_in_and_out_set_the_click_direction() {
    let mut rig = Rig::new(FillTool::Zoom);
    rig.click("Zoom Out");
    assert!(rig.on("Zoom Out") && !rig.on("Zoom In"), "Zoom Out is picked");
    let (before, _) = rig.zooms();
    rig.click_canvas();
    let (after_out, _) = rig.zooms();
    assert!(after_out < before, "a click zooms out after Zoom Out: {before} -> {after_out}");
    rig.click("Zoom In");
    rig.click_canvas();
    let (after_in, _) = rig.zooms();
    assert!(after_in > after_out, "a click zooms in after Zoom In: {after_out} -> {after_in}");
}

/// The view buttons change the workspace's canvas, also after the Preview panel held the focus, and leave the
/// Preview panel's zoom as it is.
#[trial]
fn view_buttons_change_the_canvas_not_the_preview() {
    let mut rig = Rig::new(FillTool::Hand);
    // The Preview panel's canvas held the focus last.
    if let Some(preview) = rig.fixture.by_role(Role::CANVAS).into_iter().nth(1) {
        rig.fixture.click_at(preview.center()).idle(2);
    }
    let (fitted, preview) = rig.zooms();
    assert!(fitted > 1.0, "the small layer fits magnified: {fitted}");

    rig.click("100%");
    let (actual, preview_after) = rig.zooms();
    assert!((actual - 1.0).abs() < 1e-6, "100% shows one image pixel per device pixel: {actual}");
    assert_eq!(preview_after, preview, "the Preview panel keeps its zoom");

    rig.click("Fill Screen");
    let (filled, preview_after) = rig.zooms();
    assert!(filled > fitted, "Fill Screen covers the canvas, closer than the fit: {fitted} -> {filled}");
    assert_eq!(preview_after, preview, "the Preview panel keeps its zoom");

    rig.click("Fit Screen");
    let (refitted, preview_after) = rig.zooms();
    assert!(rig.with(|workspace| workspace.view.is_fit()) && refitted < filled, "Fit Screen shows the whole image again: {refitted}");
    assert_eq!(preview_after, preview, "the Preview panel keeps its zoom");
}

/// The Zoom's bar works by keyboard: Tab reaches the direction, Scrubby Zoom and the view buttons; the arrows and Space
/// pick the direction; Space turns Scrubby Zoom off; the arrows move between the view buttons and Space presses them.
#[trial]
fn the_bar_is_reachable_by_keyboard() {
    let mut rig = Rig::new(FillTool::Zoom);
    let (fitted, _) = rig.zooms();
    rig.tab_to(&["Zoom In", "Zoom Out"]);
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).key(Key::Space, Modifiers::NONE).idle(2);
    assert!(rig.on("Zoom Out") && rig.with(|workspace| workspace.options.zoom_out), "the arrow and Space pick Zoom Out");

    rig.tab_to(&["Scrubby Zoom"]);
    rig.fixture.key(Key::Space, Modifiers::NONE).idle(2);
    assert!(!rig.on("Scrubby Zoom") && !rig.with(|workspace| workspace.options.scrubby_zoom), "Space turns Scrubby Zoom off");

    rig.tab_to(&["100%"]);
    rig.fixture.key(Key::Space, Modifiers::NONE).idle(2);
    let (actual, _) = rig.zooms();
    assert!((actual - 1.0).abs() < 1e-6, "Space on 100% shows the image at 100%: {actual}");

    // The view buttons are one toolbar stop: the arrows move between them.
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(rig.focused().as_deref(), Some("Fit Screen"), "the arrow moves on to Fit Screen");
    rig.fixture.key(Key::Space, Modifiers::NONE).idle(2);
    assert!(rig.with(|workspace| workspace.view.is_fit()), "Space on Fit Screen fits the view again");

    rig.fixture.key(Key::ArrowRight, Modifiers::NONE);
    assert_eq!(rig.focused().as_deref(), Some("Fill Screen"), "the arrow moves on to Fill Screen");
    rig.fixture.key(Key::Space, Modifiers::NONE).idle(2);
    let (filled, _) = rig.zooms();
    assert!(filled > fitted, "Space on Fill Screen covers the canvas: {fitted} -> {filled}");
}
