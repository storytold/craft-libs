//! Filter Gallery: the stack's session rules, the workspace's undo, and the columns and preview job shown in a
//! full-window dialog.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use craft_behavior::PixelSize;
use craft_host::{AppInfo, Host};
use craft_imaging::ui::filter_gallery::{
    EffectChange, EffectLayer, EffectParameters, FilterCatalog, FilterCategory, FilterGalleryEvent, FilterGalleryOpen, FilterGallerySession,
    FilterGallerySource, FilterGalleryWorkspace, FilterIndex, FilterTree, FilterTreeLayout, GalleryFilter, GalleryThumb, SessionField,
};
use craft_imaging::ui::wide_angle::PreviewDone;
use craft_theme::Srgba;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::contract::{Bind, Job, Role};
use craft_ui::dialog::{DrawnColors, FullWindowWorkspace as _, WorkspaceCx};
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, Param, ParamKind};
use craft_ui::primitives::Revision;
use craft_ui::primitives::textures::{FakeThumbSource, ThumbSource, ThumbnailOptions, Thumbnails};
use craft_ui::runtime::requests::{PathKind, PathRequest};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::SliderScale;
use egui::{Color32, ColorImage, Key, Modifiers, Vec2};

const WINDOW: Vec2 = Vec2::new(1100.0, 640.0);
const LAYER: PixelSize = PixelSize::new(400, 300);

struct Catalog;

impl Catalog {
    fn all() -> Vec<GalleryFilter> {
        let filter = |key: &str, category: &str, params: Vec<Param>, uses_colors: bool| {
            GalleryFilter::new(key, key.to_owned(), category, params).uses_colors(uses_colors)
        };
        vec![
            filter("cutout", "artistic", Param::parse_list(r#"{"levels":2..8=6,"mode":"soft|hard","edges":bool}"#), false),
            filter("sponge", "artistic", Param::parse_list(r#"{"size":0..40=2}"#), true),
            filter("chalk", "sketch", Param::parse_list(r#"{"detail":0..20=1}"#), false),
            filter(
                "neon",
                "artistic",
                vec![
                    Param::new("glowSize", "Glow Size", ParamKind::range(-24.0, 24.0, 5.0, SliderScale::default())),
                    Param::new("glowColor", "Glow Color", ParamKind::color(Some([1.0, 0.0, 0.5]))),
                    Param::new("note", "Note", ParamKind::text("x")),
                    Param::new("texturePath", "Texture", ParamKind::text("")).browse(PathKind::Folder),
                ],
                false,
            ),
        ]
    }
}

impl FilterCatalog for Catalog {
    fn categories(&self) -> Vec<FilterCategory> {
        let keys = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
        vec![
            FilterCategory::new("artistic", "Artistic", keys(&["cutout", "sponge", "neon"])),
            FilterCategory::new("sketch", "Sketch", keys(&["chalk"])),
            FilterCategory::new("empty", "Empty", Vec::new()),
        ]
    }

    fn filter(&self, key: &str) -> Option<GalleryFilter> {
        Self::all().into_iter().find(|filter| filter.key == key)
    }
}

fn filters(session: &FilterGallerySession) -> Vec<&str> {
    session.effects.iter().map(|effect| effect.filter.as_str()).collect()
}

// New copies the selected layer above it and selects it; Delete keeps the last layer; Move and the eye change one
// layer; the top row is applied last.
#[trial]
fn gallery_stack_new_delete_reorder_and_eye() {
    let mut session = FilterGallerySession::new("cutout", &Catalog);
    let mut selected = 0;
    assert!(session.apply(EffectChange::Add, &Catalog, &mut selected));
    assert_eq!(selected, 1);
    assert!(session.apply(EffectChange::set_filter(1, "sponge"), &Catalog, &mut selected));
    assert!(session.apply(EffectChange::Add, &Catalog, &mut selected));
    assert_eq!((filters(&session), selected), (vec!["cutout", "sponge", "sponge"], 2));
    assert!(session.apply(EffectChange::move_to(2, 0), &Catalog, &mut selected));
    assert_eq!((filters(&session), selected), (vec!["sponge", "cutout", "sponge"], 0));
    assert!(!session.apply(EffectChange::move_to(0, 0), &Catalog, &mut selected));
    assert!(session.apply(EffectChange::set_visible(1, false), &Catalog, &mut selected));
    let eyes: Vec<bool> = session.effects.iter().map(|effect| effect.visible).collect();
    assert_eq!(eyes, [true, false, true]);
    selected = 2;
    assert!(session.apply(EffectChange::Delete, &Catalog, &mut selected));
    assert!(session.apply(EffectChange::Delete, &Catalog, &mut selected));
    assert_eq!((filters(&session), selected), (vec!["sponge"], 0));
    assert!(!session.apply(EffectChange::Delete, &Catalog, &mut selected));
    assert_eq!(session.effects.len(), 1);
}

// `GalleryFilter::defaults` takes each Range's default, each Choice's default or first option, each Bool, and the
// colour.

// Undo of a Delete gives the layer back and clamps the selection.

/// The app's side: the catalog, the thumbnails, and a flat picture the size of the layer, whose render finishes only
/// when `done`.
struct Flat {
    catalog: Catalog,
    thumbs: FakeThumbSource<GalleryThumb>,
    done: bool,
    renders: AtomicUsize,
}

impl RasterSource for Flat {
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
        out.pixels.fill(Color32::from_gray(120));
    }
}

impl FilterGallerySource for Flat {
    fn catalog(&self) -> &dyn FilterCatalog {
        &self.catalog
    }

    fn thumb_source(&self) -> &dyn ThumbSource<GalleryThumb> {
        &self.thumbs
    }

    fn preview(&self) -> &dyn RasterSource {
        self
    }

    fn render(&self, _: &[EffectLayer], _: PixelRect, _: f64) -> Job<PreviewDone, String> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        if self.done {
            Job::new(|_, _| Ok(PreviewDone::new(Duration::from_millis(12))))
        } else {
            Job::new(|_, cancel| {
                cancel.wait();
                Err(String::new())
            })
        }
    }
}

/// A workspace in a fixture and the events its passes reported.
struct Rig {
    fixture: Fixture,
    workspace: Rc<RefCell<FilterGalleryWorkspace>>,
    events: Rc<RefCell<Vec<FilterGalleryEvent>>>,
    source: Arc<Flat>,
}

/// Shows the workspace through its trait `show`, as a host does, with the open state kept across passes.
fn rig(session: FilterGallerySession, done: bool) -> Rig {
    let workspace = Rc::new(RefCell::new(FilterGalleryWorkspace::new(FilterGalleryOpen::new(LAYER, "Layer 1", session))));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown, sink) = (workspace.clone(), events.clone());
    let source = Arc::new(Flat { catalog: Catalog, thumbs: FakeThumbSource::new(), done, renders: AtomicUsize::new(0) });
    let shown_source = Arc::clone(&source);
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        let source: &dyn FilterGallerySource = &*shown_source;
        let pass = shown.borrow_mut().show(ui, WorkspaceCx::new(source, Bind::bound(&mut open)));
        sink.borrow_mut().extend(pass.events);
    });
    fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build()));
    fixture.room(WINDOW).settle();
    Rig { fixture, workspace, events, source }
}

impl Rig {
    fn events(&self) -> Vec<FilterGalleryEvent> {
        self.events.borrow().clone()
    }
}

/// Opens the Filter list of the settings column.
fn open_filter_list(rig: &mut Rig) {
    let list = rig
        .fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|list| rig.fixture.tree().name_of(list.node).is_some_and(|name| name.starts_with("Filter")))
        .expect("the Filter list");
    rig.fixture.click(&list).settle();
}

/// Sets `list` on the workspace in one call, as an app does.
fn set_fields(rig: &Rig, list: &[(&str, serde_json::Value)]) -> Result<(), String> {
    let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    rig.workspace.borrow_mut().set_json_fields(rig.fixture.ctx(), &*rig.source, &list)
}

/// A filter that the app gives another layer while the Filter list is open keeps its undo step after Escape.
#[trial]
fn a_change_of_another_layer_during_the_filter_list_keeps_its_undo_step() {
    let mut rig = rig(FilterGallerySession::new("sponge", &Catalog), true);
    assert_eq!(set_fields(&rig, &[("add", serde_json::json!(true))]), Ok(()));
    rig.fixture.settle();
    assert_eq!(rig.workspace.borrow().selected(), 1, "the new layer is selected");
    open_filter_list(&mut rig);
    rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let applied = filters(rig.workspace.borrow().session())[1].to_owned();
    assert_ne!(applied, "sponge", "the arrow key applies another filter");
    let other = [("select", serde_json::json!(0)), ("filter", serde_json::json!("chalk")), ("select", serde_json::json!(1))];
    assert_eq!(set_fields(&rig, &other), Ok(()));
    rig.fixture.settle();
    rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), ["chalk", "sponge"], "Escape puts back the filter of the list's layer alone");
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), ["chalk", applied.as_str()], "the first Undo takes back what Escape put back");
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), ["sponge", applied.as_str()], "the second one takes back the filter of the other layer");
}

/// The app selects another layer that has the filter which the open Filter list previews. Escape leaves that layer alone.
#[trial]
fn escape_after_the_app_selects_another_layer_leaves_its_filter() {
    let mut rig = rig(FilterGallerySession::new("sponge", &Catalog), true);
    assert_eq!(set_fields(&rig, &[("add", serde_json::json!(true))]), Ok(()));
    rig.fixture.settle();
    open_filter_list(&mut rig);
    rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let applied = filters(rig.workspace.borrow().session())[1].to_owned();
    assert_ne!(applied, "sponge", "the arrow key applies another filter");
    assert_eq!(set_fields(&rig, &[("select", serde_json::json!(0)), ("filter", serde_json::json!(applied))]), Ok(()));
    rig.fixture.settle();
    rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), [applied.as_str(), applied.as_str()]);
}

/// Escape in the open Filter list puts back the filter with the settings of the user's own, and the undo steps of the
/// filters that the arrow keys applied go: Undo takes back the edit from before the list opened.
#[trial]
fn escape_in_the_filter_list_puts_the_settings_and_the_history_back() {
    let mut rig = rig(FilterGallerySession::new("sponge", &Catalog), true);
    let defaults = rig.workspace.borrow().session().clone();
    let layer = defaults.effects[0].id;
    assert!(rig.workspace.borrow_mut().set_layer_fields(layer, [("size".to_owned(), FieldValue::Number(31.0))]), "the layer takes the size");
    rig.fixture.settle();
    let start = rig.workspace.borrow().session().clone();
    assert_ne!(start, defaults, "the layer has settings of its own");
    open_filter_list(&mut rig);
    for key in [Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
        rig.fixture.key(key, Modifiers::NONE).settle();
    }
    assert_ne!(filters(rig.workspace.borrow().session()), ["sponge"], "the arrow keys apply other filters");
    // A list of fields that is refused changes nothing, so Escape does the same after it.
    let refused = set_fields(&rig, &[("toggle", serde_json::json!(0)), ("noSuchField", serde_json::json!(true))]);
    assert!(refused.is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list");
    rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(*rig.workspace.borrow().session(), start, "Escape puts the filter and its settings back");
    assert!(matches!(rig.events().last(), Some(FilterGalleryEvent::Stack(EffectChange::PutBack { index: 0, .. }))), "{:?}", rig.events());

    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(*rig.workspace.borrow().session(), defaults, "Undo takes back the edit of the settings");
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(*rig.workspace.borrow().session(), defaults, "and there is no step before it");
}

/// The open Filter list applies the filter from before it again, with its default settings. Escape puts back the settings
/// from before the list, unless the app changes the settings of the layer before the next pass shows them: then it keeps
/// those.
#[trial]
fn escape_in_the_filter_list_keeps_settings_that_the_app_sets_before_the_next_pass() {
    for (from_app, left) in [(None, 31.0), (Some(12.0), 12.0)] {
        let mut rig = rig(FilterGallerySession::new("sponge", &Catalog), true);
        let defaults = rig.workspace.borrow().session().clone();
        let layer = defaults.effects[0].id;
        let set_size = |rig: &Rig, size| rig.workspace.borrow_mut().set_layer_fields(layer, [("size".to_owned(), FieldValue::Number(size))]);
        assert!(set_size(&rig, 31.0), "the layer takes the size");
        rig.fixture.settle();
        open_filter_list(&mut rig);
        rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(filters(rig.workspace.borrow().session()), ["cutout"], "the arrow key applies another filter");
        rig.fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)]);
        assert_eq!(*rig.workspace.borrow().session(), defaults, "the list applies the first filter with its defaults");
        if let Some(size) = from_app {
            assert!(set_size(&rig, size), "the layer takes the size of the app");
        }
        rig.fixture.settle();
        rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
        let workspace = rig.workspace.borrow();
        let effect = &workspace.session().effects[0];
        assert_eq!((effect.filter.as_str(), effect.fields.number("size")), ("sponge", Some(left)), "the app sets {from_app:?}");
    }
}

/// The open Filter list applies the filter from before it again, with its default settings, and the app then changes one of
/// them. Escape keeps the value of the app, also one that is the default, and puts back the setting that only the list
/// changed. The list may apply another filter in between.
#[trial]
fn escape_in_the_filter_list_keeps_only_the_settings_that_the_app_set() {
    for (from_app, another_filter, levels) in [(vec![8.0], false, 8.0), (vec![8.0], true, 8.0), (vec![8.0, 6.0], false, 6.0)] {
        let case = format!("the app sets {from_app:?}, then another filter: {another_filter}");
        let mut rig = rig(FilterGallerySession::new("cutout", &Catalog), true);
        let settings = |rig: &Rig| {
            let workspace = rig.workspace.borrow();
            let effect = &workspace.session().effects[0];
            (effect.filter.clone(), effect.fields.number("levels"), effect.fields.text("mode").map(str::to_owned))
        };
        let cutout = |levels: f64, mode: &str| ("cutout".to_owned(), Some(levels), Some(mode.to_owned()));
        assert_eq!(set_fields(&rig, &[("params", serde_json::json!({"levels": 7, "mode": "hard"}))]), Ok(()));
        rig.fixture.settle();
        assert_eq!(settings(&rig), cutout(7.0, "hard"), "{case}: the layer has settings of its own");
        open_filter_list(&mut rig);
        rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(settings(&rig).0, "sponge", "{case}: the arrow key applies another filter");
        rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(settings(&rig), cutout(6.0, "soft"), "{case}: the list applies the first filter with its defaults");
        for levels in from_app {
            assert_eq!(set_fields(&rig, &[("params", serde_json::json!({"levels": levels}))]), Ok(()));
            rig.fixture.settle();
        }
        if another_filter {
            rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
            assert_eq!(settings(&rig).0, "sponge", "{case}: the list applies another filter again");
        }
        rig.fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(settings(&rig), cutout(levels, "hard"), "{case}");
    }
}

/// A filter put back need not be in the catalog, keeps the eye and the identity of the layer, and changes nothing twice.
#[trial]
fn a_filter_put_back_need_not_be_in_the_catalog() {
    let mut session = FilterGallerySession::new("cutout", &Catalog);
    let (layer, mut selected) = (session.effects[0].id, 0);
    assert!(session.apply(EffectChange::set_visible(0, false), &Catalog, &mut selected));
    let fields = DialogFields::from_pairs([("amount", FieldValue::Number(3.0))]);
    let change = EffectChange::put_back(0, "gone", fields.clone());
    assert!(session.apply(change.clone(), &Catalog, &mut selected), "the layer changes");
    let effect = &session.effects[0];
    assert_eq!((effect.filter.as_str(), &effect.fields, effect.visible, effect.id), ("gone", &fields, false, layer));
    assert!(!session.apply(change, &Catalog, &mut selected), "the same again changes nothing");
    assert!(!session.apply(EffectChange::put_back(1, "cutout", DialogFields::new()), &Catalog, &mut selected), "there is no second layer");
}

// ⌘Z steps the stack's history: the selection moves onto the layers that remain, and the `Select` event comes from
// the pass's comparison with the selection the app knows, once.
#[trial]
fn gallery_undo_by_key_clamps_the_selection_and_reports_select_once() {
    let mut rig = rig(FilterGallerySession::new("cutout", &Catalog), true);
    let add = rig.fixture.by_label("New effect layer").expect("the stack offers New");
    rig.fixture.click(&add).settle();
    assert_eq!(rig.workspace.borrow().selected(), 1);
    assert!(rig.events().contains(&FilterGalleryEvent::Select(1)));
    let selects = |rig: &Rig| rig.events().iter().filter(|event| matches!(event, FilterGalleryEvent::Select(0))).count();
    assert_eq!(selects(&rig), 0);

    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(rig.workspace.borrow().session().effects.len(), 1);
    assert_eq!(rig.workspace.borrow().selected(), 0, "the selection moves onto the layer that remains");
    assert_eq!(selects(&rig), 1, "the pass reports `Select` from its comparison, once");
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(rig.workspace.borrow().session().effects.len(), 1, "nothing left to undo");
}

/// A refused list leaves the stack, the selected layer, the zoom, the step Redo goes to and the queued event.
#[trial]
fn a_refused_list_leaves_the_stack_and_the_history() {
    let mut rig = rig(FilterGallerySession::new("cutout", &Catalog), true);
    let ctx = rig.fixture.ctx().clone();
    let set = |rig: &Rig, list: &[(&str, serde_json::Value)]| {
        let list: Vec<_> = list.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
        rig.workspace.borrow_mut().set_json_fields(&ctx, &*rig.source, &list)
    };
    let yes = serde_json::json!(true);
    assert_eq!(set(&rig, &[("add", yes.clone())]), Ok(()));
    rig.fixture.settle();
    rig.events.borrow_mut().clear();

    // Equal layers can have different ids, so the ids are compared on their own.
    let ids = |rig: &Rig| rig.workspace.borrow().session().effects.iter().map(|effect| effect.id).collect::<Vec<_>>();
    let refuse = |rig: &Rig| {
        let state = || (ids(rig), rig.workspace.borrow().session().clone(), rig.workspace.borrow().json_fields(&*rig.source));
        let before = state();
        let list = [
            ("filter", serde_json::json!("chalk")),
            ("add", yes.clone()),
            ("select", serde_json::json!(0)),
            ("zoom", serde_json::json!(3.0)),
            ("noSuchField", yes.clone()),
        ];
        let refused = set(rig, &list);
        assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
        assert_eq!(state(), before);
    };
    assert_eq!(set(&rig, &[("filter", serde_json::json!("sponge"))]), Ok(()));
    let layers = ids(&rig);
    refuse(&rig);
    rig.fixture.settle();
    assert_eq!(rig.events(), [FilterGalleryEvent::Stack(EffectChange::set_filter(1, "sponge"))]);
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), ["cutout", "cutout"]);
    rig.events.borrow_mut().clear();

    let renders = rig.source.renders.load(Ordering::Relaxed);
    refuse(&rig);
    rig.fixture.settle();
    assert_eq!(rig.events(), Vec::new(), "the app hears of no change");
    assert_eq!(rig.source.renders.load(Ordering::Relaxed), renders, "the refused list requests no preview render");
    rig.fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT).settle();
    assert_eq!(filters(rig.workspace.borrow().session()), ["cutout", "sponge"], "Redo still brings back the undone filter");
    assert_eq!(ids(&rig), layers, "Redo brings back the same layers");
}

// The app answers a color request by key and `Srgba`: the requesting effect's field takes it as one undo step.
#[trial]
fn a_color_reply_follows_its_layer_and_ignores_a_deleted_layer() {
    let mut rig = rig(FilterGallerySession::new("neon", &Catalog), true);
    let original = rig.workspace.borrow().session().effects[0].id;
    let pick_color = |rig: &mut Rig| {
        let swatch = rig.fixture.by_label("Glow Color").expect("the parameter's swatch");
        rig.events.borrow_mut().clear();
        rig.fixture.click(&swatch).settle();
        let events = rig.events();
        let requests: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                FilterGalleryEvent::PickColor(request) => Some(request.key.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(requests.len(), 1);
        requests.into_iter().next().unwrap()
    };
    let colors = |rig: &Rig| rig.workspace.borrow().session().effects.iter().map(|effect| effect.fields.color("glowColor")).collect::<Vec<_>>();
    let default = Some([1.0, 0.0, 0.5]);
    let first_key = pick_color(&mut rig);
    let add = rig.fixture.by_label("New effect layer").expect("the stack offers New");
    rig.fixture.click(&add).settle();
    let down = rig.fixture.by_label("Move effect layer down").expect("the stack offers Move Down");
    rig.fixture.click(&down).settle();
    assert_eq!(rig.workspace.borrow().selected(), 0);
    assert_eq!(rig.workspace.borrow().session().position(original), Some(1));
    let second_key = pick_color(&mut rig);
    assert_ne!(first_key, second_key, "each layer's same parameter has an independent reply key");
    let color = Srgba::from_rgb_array([0.2, 0.7, 0.9]);
    let second_color = Srgba::from_rgb_array([0.3, 0.1, 0.6]);
    rig.workspace.borrow_mut().set_color(&second_key, second_color);
    rig.workspace.borrow_mut().set_color(&first_key, color);
    rig.fixture.settle();
    assert_eq!(colors(&rig), [Some(second_color.to_rgb_array()), Some(color.to_rgb_array())]);
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(colors(&rig), [Some(second_color.to_rgb_array()), default], "one undo restores the original layer's color");
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(colors(&rig), [default, default], "a second undo restores the other layer's color");

    let deleted_key = pick_color(&mut rig);
    let deleted = rig.workspace.borrow().session().effects[0].id;
    let delete = rig.fixture.by_label("Delete effect layer").expect("the stack offers Delete");
    rig.fixture.click(&delete).settle();
    assert_eq!(rig.workspace.borrow().session().position(deleted), None);
    assert_eq!(rig.workspace.borrow().session().position(original), Some(0));
    rig.workspace.borrow_mut().set_color(&deleted_key, color);
    rig.fixture.settle();
    assert_eq!(colors(&rig), [default], "the deleted layer's answer must not recolor the survivor");
    rig.workspace.borrow_mut().set_color("glowColor", color);
    assert_eq!(colors(&rig), [Some(color.to_rgb_array())], "a plain parameter key still edits the selected layer");
}

fn host() -> Arc<Host> {
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).build())
}

// A Browse press is reported in the pass it happens, once, with the row's key.
#[trial]
fn a_browse_press_in_the_settings_is_reported_once() {
    let layer = FilterGallerySession::new("neon", &Catalog).effects[0].clone();
    let requests: Rc<RefCell<Vec<PathRequest>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = requests.clone();
    let mut fixture = Fixture::new(move |ui| {
        let index = FilterIndex::of(&Catalog);
        sink.borrow_mut().extend(EffectParameters::new(0, &layer, &index).show(ui).path);
    });
    fixture.host(host());
    fixture.room(Vec2::new(400.0, 500.0)).settle();
    assert!(requests.borrow().is_empty());
    let browse = fixture.by_label("Browse…").expect("the Browse button");
    fixture.click(&browse).settle();
    assert_eq!(requests.borrow().iter().map(|request| request.key.as_str()).collect::<Vec<_>>(), ["texturePath"]);
    fixture.idle(3);
    assert_eq!(requests.borrow().len(), 1, "no later pass reports the press again");
}

fn paints(shapes: &[egui::Shape], color: Color32) -> bool {
    shapes.iter().any(|shape| match shape {
        egui::Shape::Rect(rect) => rect.fill == color,
        egui::Shape::Vec(inner) => paints(inner, color),
        _ => false,
    })
}

// A host's drawn color shows in place of a color row's own while the host gives one, and drawing it reports no change.
#[trial]
fn a_drawn_color_shows_in_the_settings_without_changing_the_layer() {
    let layer = FilterGallerySession::new("neon", &Catalog).effects[0].clone();
    let stored = Srgba::rgb(1.0, 0.0, 0.5);
    let printed = Srgba::rgb(0.0, 0.7, 0.3);
    let drawn: DrawnColors = Arc::new(move |color| if color == stored { printed } else { color });
    let mapped = Rc::new(Cell::new(true));
    let show_mapping = Rc::clone(&mapped);
    let mut fixture = Fixture::new(move |ui| {
        let index = FilterIndex::of(&Catalog);
        let parameters = EffectParameters::new(0, &layer, &index);
        let parameters = if show_mapping.get() { parameters.drawn_colors(&drawn) } else { parameters };
        assert!(parameters.show(ui).change.is_none(), "drawing a color changes no field");
    });
    fixture.host(host());
    fixture.room(Vec2::new(400.0, 500.0)).settle();
    assert!(paints(&fixture.frame_shapes(), printed.into()));
    assert!(!paints(&fixture.frame_shapes(), stored.into()));

    mapped.set(false);
    fixture.idle(2);
    assert!(paints(&fixture.frame_shapes(), stored.into()));
    assert!(!paints(&fixture.frame_shapes(), printed.into()));
}

// The gallery workspace draws the mapped color in its settings until the host clears the mapping.
#[trial]
fn the_gallery_workspace_passes_drawn_colors_to_its_settings() {
    let mut rig = rig(FilterGallerySession::new("neon", &Catalog), true);
    let stored = Srgba::rgb(1.0, 0.0, 0.5);
    let printed = Srgba::rgb(0.0, 0.7, 0.3);
    let drawn: DrawnColors = Arc::new(move |color| if color == stored { printed } else { color });

    rig.workspace.borrow_mut().drawn_colors(Some(drawn));
    rig.fixture.idle(2);
    let shapes = rig.fixture.frame_shapes();
    assert!(paints(&shapes, printed.into()));
    assert!(!paints(&shapes, stored.into()));

    rig.workspace.borrow_mut().drawn_colors(None);
    rig.fixture.idle(2);
    let shapes = rig.fixture.frame_shapes();
    assert!(paints(&shapes, stored.into()));
    assert!(!paints(&shapes, printed.into()));
}

// Undo restores snapshots with their ids, and the session's counter does not go back with them, so an id is never issued
// twice; moves and edits keep a layer's id, a copy gets its own, and equality ignores ids.
#[trial]
fn layer_ids_survive_moves_and_a_copy_gets_its_own() {
    let mut session = FilterGallerySession::new("cutout", &Catalog);
    let mut selected = 0;
    let first = session.effects[0].id;
    assert!(session.apply(EffectChange::Add, &Catalog, &mut selected));
    let copy = session.effects[1].id;
    assert_ne!(first, copy);
    assert!(session.apply(EffectChange::set_filter(1, "sponge"), &Catalog, &mut selected));
    assert_eq!(session.position(copy), Some(1), "a new filter keeps the layer");
    let neon = Catalog.filter("neon").expect("neon").defaults();
    assert!(session.apply(EffectChange::with_fields(1, neon), &Catalog, &mut selected));
    assert!(session.apply(EffectChange::set_visible(1, false), &Catalog, &mut selected));
    assert_eq!(session.position(copy), Some(1), "fields and the eye keep the layer");
    assert!(session.apply(EffectChange::move_to(1, 0), &Catalog, &mut selected));
    assert_eq!((session.position(copy), session.position(first)), (Some(0), Some(1)));
    assert!(session.apply(EffectChange::Delete, &Catalog, &mut selected));
    assert_eq!((session.position(copy), session.position(first)), (None, Some(0)), "a deleted layer has no place");

    let incoming = FilterGallerySession::new("neon", &Catalog);
    assert!(session.apply(EffectChange::Replace { effects: incoming.effects.clone() }, &Catalog, &mut selected));
    assert_ne!(session.effects[0].id, incoming.effects[0].id, "a replacement gets fresh ids");
    let mut one = FilterGallerySession::new("cutout", &Catalog);
    assert!(one.apply(EffectChange::Add, &Catalog, &mut 0));
    assert_ne!(one.effects[0].id, one.effects[1].id);
    assert_eq!(one.effects[0], one.effects[1], "layer equality is by content");
    let mut two = FilterGallerySession::new("cutout", &Catalog);
    assert!(two.apply(EffectChange::Add, &Catalog, &mut 0) && two.apply(EffectChange::Delete, &Catalog, &mut 1));
    assert!(two.apply(EffectChange::Add, &Catalog, &mut 0));
    assert_ne!(one.effects[1].id, two.effects[1].id);
    assert_eq!(one, two, "session equality is by content");

    let mut rig = rig(FilterGallerySession::new("cutout", &Catalog), true);
    let add = rig.fixture.by_label("New effect layer").expect("the stack offers New");
    rig.fixture.click(&add).settle();
    let undone = rig.workspace.borrow().session().effects[1].id;
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    assert_eq!(rig.workspace.borrow().session().effects.len(), 1);
    rig.fixture.click(&add).settle();
    assert_ne!(rig.workspace.borrow().session().effects[1].id, undone, "an undone layer's id is not reissued");
}

// The lists layout: a press on a category picks its first filter (the current category's press changes nothing), a
// press or Enter on a filter row picks it, and a category without filters is not listed.
#[trial]
fn the_lists_layout_picks_a_categorys_first_filter() {
    let current = Rc::new(RefCell::new("sponge".to_owned()));
    let picks: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let (now, sink) = (current.clone(), picks.clone());
    let mut fixture = Fixture::new(move |ui| {
        let index = FilterIndex::of(&Catalog);
        let thumbs = Thumbnails::<GalleryThumb>::in_context(ui.ctx(), "trial-tree-thumbs", ThumbnailOptions::default());
        let selected = now.borrow().clone();
        let picked =
            FilterTree::new(&index, &selected, &thumbs, &FakeThumbSource::<GalleryThumb>::new()).layout(FilterTreeLayout::Lists).show(ui).picked;
        if let Some(filter) = picked {
            *now.borrow_mut() = filter.clone();
            sink.borrow_mut().push(filter);
        }
    });
    fixture.host(host());
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    assert!(fixture.by_label("Empty").is_none(), "a category without filters is not listed");

    let artistic = fixture.by_label("Artistic").expect("the first category");
    fixture.click(&artistic).settle();
    assert!(picks.borrow().is_empty(), "the current filter's category is already selected");

    let neon = fixture.by_label("neon").expect("a filter row");
    fixture.click(&neon).settle();
    assert_eq!(*picks.borrow(), ["neon"]);
    picks.borrow_mut().clear();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picks.borrow(), ["neon"], "Enter picks the focused filter row");
    picks.borrow_mut().clear();

    let sketch = fixture.by_label("Sketch").expect("the second category");
    fixture.click(&sketch).settle();
    assert_eq!(*picks.borrow(), ["chalk"], "a category press picks its first filter");
    picks.borrow_mut().clear();
    let artistic = fixture.by_label("Artistic").expect("the first category");
    fixture.click(&artistic).settle();
    assert_eq!(*picks.borrow(), ["cutout"]);
}

// The folders layout wraps a filter's name onto a second line under its thumbnail instead of cutting it, and cuts a
// name too long for two lines, at interface scales 1 and 2.
#[trial]
fn the_folders_layout_wraps_a_long_filter_name_onto_two_lines() {
    const SHORT: &str = "Chalk";
    const LONG: &str = "Colored Pencil";
    const TOO_LONG: &str = "Colored Pencil with Rough Paper Grain and Smudged Edges";
    struct Names;
    impl FilterCatalog for Names {
        fn categories(&self) -> Vec<FilterCategory> {
            vec![FilterCategory::new("artistic", "Artistic", vec!["short".into(), "long".into(), "too_long".into()])]
        }

        fn filter(&self, key: &str) -> Option<GalleryFilter> {
            let name = match key {
                "short" => SHORT,
                "long" => LONG,
                "too_long" => TOO_LONG,
                _ => return None,
            };
            Some(GalleryFilter::new(key, name, "artistic", Vec::new()))
        }
    }

    for pixels_per_point in [1.0, 2.0] {
        let mut fixture = Fixture::new(|ui| {
            let index = FilterIndex::of(&Names);
            let thumbs = Thumbnails::<GalleryThumb>::in_context(ui.ctx(), "trial-folder-thumbs", ThumbnailOptions::default());
            FilterTree::new(&index, "short", &thumbs, &FakeThumbSource::<GalleryThumb>::new()).show(ui);
        });
        fixture.host(host());
        fixture.room(Vec2::new(220.0, 400.0)).pixels_per_point(pixels_per_point).settle();
        let run = |name: &str| fixture.texts().iter().find(|run| run.text == name).cloned().unwrap_or_else(|| panic!("{name} is painted"));
        let (short, long, too_long) = (run(SHORT), run(LONG), run(TOO_LONG));
        assert!(!short.elided && !long.elided, "at {pixels_per_point}x the names that fit two lines are shown whole");
        assert!(long.rect.height() > short.rect.height(), "at {pixels_per_point}x the long name takes a second line: {long:?} {short:?}");
        assert!(too_long.elided, "at {pixels_per_point}x a name longer than two lines is cut");
        assert!(too_long.rect.height() <= long.rect.height(), "at {pixels_per_point}x a cut name keeps to two lines: {too_long:?} {long:?}");
        assert!(fixture.by_label(LONG).is_some(), "the tile's accessible name is the whole name");
    }
}

// The automation vocabulary: each field's change, the selection clamp, `false` as nothing, and the refusals.
#[trial]
fn session_field_change_maps_each_automation_field_and_refuses_the_rest() {
    let mut session = FilterGallerySession::new("cutout", &Catalog);
    let mut selected = 0;
    session.apply(EffectChange::Add, &Catalog, &mut selected);
    session.apply(EffectChange::set_filter(1, "neon"), &Catalog, &mut selected);
    let run = |field: &str, value: serde_json::Value| session.field_change(&Catalog, 1, field, &value);
    let change = |change: EffectChange| Ok(Some(SessionField::Change(change)));

    assert_eq!(run("select", serde_json::json!(9)), Ok(Some(SessionField::Select(1))));
    assert_eq!(run("add", serde_json::json!(true)), change(EffectChange::Add));
    assert_eq!(run("add", serde_json::json!(false)), Ok(None));
    assert_eq!(run("delete", serde_json::json!(true)), change(EffectChange::Delete));
    assert_eq!(run("delete", serde_json::json!(false)), Ok(None));
    assert_eq!(run("toggle", serde_json::json!(1)), change(EffectChange::set_visible(1, false)));
    assert_eq!(run("move", serde_json::json!({"from": 0, "to": 1})), change(EffectChange::move_to(0, 1)));
    assert_eq!(run("select", serde_json::json!(0.0)), Ok(Some(SessionField::Select(0))), "an index written with a zero fraction");
    assert_eq!(run("toggle", serde_json::json!(1.0)), change(EffectChange::set_visible(1, false)));
    assert_eq!(run("move", serde_json::json!({"from": 0.0, "to": 1.0})), change(EffectChange::move_to(0, 1)));
    assert_eq!(run("filter", serde_json::json!("sponge")), change(EffectChange::set_filter(1, "sponge")));
    assert!(matches!(run("params", serde_json::json!({"glowSize": 3.0})), Ok(Some(SessionField::Change(EffectChange::Fields { index: 1, .. })))));
    let layers = serde_json::to_value(&session.effects).expect("layers serialise");
    assert!(matches!(run("effects", layers.clone()), Ok(Some(SessionField::Change(EffectChange::Replace { .. })))));

    let mut unknown_filter = layers;
    unknown_filter[0]["filter"] = serde_json::json!("nope");
    for (field, value) in [
        ("bogus", serde_json::json!(1)),
        ("toggle", serde_json::json!(7)),
        ("move", serde_json::json!({"from": 0, "to": 5})),
        ("filter", serde_json::json!("nope")),
        ("add", serde_json::json!("yes")),
        ("select", serde_json::json!("last")),
        ("params", serde_json::json!({"glowSize": "wide"})),
        ("effects", serde_json::json!([])),
        ("effects", unknown_filter),
    ] {
        assert!(run(field, value.clone()).is_err(), "{field} = {value} is refused");
    }
}

/// A catalog of one filter with a grid of whole numbers.
struct Kernel;

impl FilterCatalog for Kernel {
    fn categories(&self) -> Vec<FilterCategory> {
        vec![FilterCategory::new("other", "Other", vec!["kernel".to_owned()])]
    }

    fn filter(&self, key: &str) -> Option<GalleryFilter> {
        (key == "kernel").then(|| GalleryFilter::new("kernel", "Kernel", "other", vec![Param::new("cells", "Cells", ParamKind::grid(4, 0))]))
    }
}

/// Replacing the stack reads a grid as setting its row does: its cells can be written with a zero fraction.
#[trial]
fn a_replaced_stack_reads_grid_cells_with_a_zero_fraction() {
    let session = FilterGallerySession::new("kernel", &Kernel);
    let run = |cells: serde_json::Value| {
        let layers = serde_json::json!([{"filter": "kernel", "params": {"cells": cells}, "visible": true}]);
        session.field_change(&Kernel, 0, "effects", &layers)
    };
    for cells in [serde_json::json!([1.0, 2, -3.0, 0.0]), serde_json::json!([1.0, 2.0, -3.0, 0.0]), serde_json::json!([1, 2, -3, 0])] {
        match run(cells.clone()) {
            Ok(Some(SessionField::Change(EffectChange::Replace { effects, .. }))) => {
                assert_eq!(effects[0].fields.grid("cells"), Some(&[1, 2, -3, 0][..]), "{cells}");
            }
            other => panic!("{cells} is a grid: {other:?}"),
        }
    }
    for refused in [serde_json::json!([1.0, 2.5, 3.0, 4.0]), serde_json::json!([1.000_000_01, 2.0, 3.0, 4.0]), serde_json::json!(1)] {
        assert!(run(refused.clone()).is_err(), "{refused} is no grid of whole numbers");
    }
}

// OK and Cancel sit at the top of the settings column, in the platform's order, over the Filter select and the
// stack.
