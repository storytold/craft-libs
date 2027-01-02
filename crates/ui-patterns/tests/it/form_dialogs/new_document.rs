//! New Document: saved presets, the Save Document Preset pane, Bitmap's depth, the Web and Mobile cards' Artboards, the
//! pixel aspect ratio, the card layout and the tabs a `Presets` dialog shows.

use craft_behavior::{IconId, MotionMode};
use craft_ui::buttons::{Button, IconButton};
use craft_ui::contract::{Bind, Props as _, Role, SaveKey, Show as _, clicked};
use craft_ui::dialog::DialogHost;
use craft_ui::display::Text;
use craft_ui::patterns::form_dialogs::{
    BackgroundContents, BitDepth, CardCx, CardSource, ColorMode, DetailsCx, DocumentCard, DocumentOptions, DocumentSettings, HostedNewDocument,
    NewDocumentDialog,
};
use craft_ui::patterns::presets::{GroupPath, NamedPresetEvent, PresetLibrary};
use craft_ui::runtime::memory::MemoryStage;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Ui, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

/// Opens the Save Document Preset pane with the icon on the Document Name row, types `name` over the proposed one and saves.
fn save_preset(fixture: &mut Fixture, name: &str) {
    let save = fixture.by_label("Save Document Preset").expect("the Save Document Preset button");
    fixture.click(&save).idle(10);
    assert!(fixture.by_label("Preset Name").is_some(), "the pane asks for a name");
    fixture.type_text(name).idle(4);
    let confirm = fixture.by_label("Save Preset").expect("the pane has Save Preset");
    fixture.click(&confirm).idle(10);
}

fn shows(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text == text)
}

/// Opens `tab` and clicks the card titled `card` in it.
fn pick(fixture: &mut Fixture, tab: &str, card: &str) {
    let target = fixture.by_label(tab).unwrap_or_else(|| panic!("the {tab} tab"));
    fixture.click(&target).settle();
    // A card's node is named by its title and size line together; its title is clicked where it is painted.
    let title = fixture.texts().iter().find(|painted| painted.text == card).map(|painted| painted.rect.center());
    fixture.click_at(title.unwrap_or_else(|| panic!("the {card} card in {tab}"))).settle();
}

/// The most a host's count may be: its `fitted` caps it.
const MOST: u32 = 3;

/// A host's own settings: a count its details row bumps, which `fitted` caps. Its memory notes the fields set from
/// outside and the cards applied, and its details row shows them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Counted {
    name: String,
    count: u32,
}

impl DocumentSettings for Counted {
    type Preset = ();
    type Setup = ();
    type Memory = Vec<String>;

    fn name(&self) -> &str {
        &self.name
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
    }

    fn page(&self) -> (f64, f64) {
        (1.0, 1.0)
    }

    fn same_document(&self, other: &Self) -> bool {
        self.count == other.count
    }

    fn fits(&self) -> bool {
        true
    }

    fn fitted(mut self) -> Self {
        self.count = self.count.min(MOST);
        self
    }

    fn note_set(&mut self, field: &str, memory: &mut Vec<String>) {
        memory.push(field.to_owned());
    }

    fn open(&mut self, _setup: &(), untitled: &str) {
        if self.name.is_empty() {
            untitled.clone_into(&mut self.name);
        }
    }

    fn preset_card(_preset: &(), _cx: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new("Preset".to_owned(), String::new(), Counted::default(), CardSource::preset(None))
    }

    fn recent_cards(_cx: &CardCx<'_, Self>) -> Vec<DocumentCard<Self>> {
        Vec::new()
    }

    fn saved_card(name: &str, saved: &Self, _cx: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new(name.to_owned(), String::new(), saved.clone(), CardSource::Recent)
    }

    fn apply_card(&mut self, card: &DocumentCard<Self>, _setup: &(), memory: &mut Vec<String>) {
        self.count = card.settings.count;
        memory.push("card".to_owned());
    }

    fn details(ui: &mut Ui, values: &mut Self, cx: &mut DetailsCx<'_, Self>) {
        if clicked(&Button::new("Bump".to_owned()).show(ui)) {
            values.count += 1;
            cx.request_action("bump");
        }
        Text::new(format!("Noted {}", cx.memory().join(" "))).show(ui);
    }
}

/// What automation sets reaches the memory the details rows read: a set field is noted there, and a saved preset set
/// by name is applied as its card is.
#[trial]
fn automation_writes_reach_the_memory_the_details_rows_read() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    let mut saved = PresetLibrary::new();
    saved.add(&GroupPath::root(), "Two", Counted { name: String::new(), count: 2 }).expect("a saved preset");
    let dialog = HostedNewDocument::new(&ctx, Counted::default(), |options| NewDocumentDialog::over(Bind::bound(options))).saved(saved);
    let id = host.borrow_mut().open(dialog);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "count", json!(1)), Ok(()));
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preset", json!("Two")), Ok(()));
    fixture.idle(10);
    assert!(shows(&fixture, "Noted count card"), "{:?}", fixture.texts().iter().map(|painted| painted.text.clone()).collect::<Vec<_>>());
}

/// A refused list leaves the settings and what the memory holds: neither the list's fields nor their way back are
/// noted there.
#[trial]
fn a_refused_list_leaves_the_settings_and_the_memory() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedNewDocument::new(&ctx, Counted::default(), |options| NewDocumentDialog::over(Bind::bound(options))));
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "count", json!(1)), Ok(()));
    let listed = || host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
    let before = listed();
    let list = [("count", 2), ("noSuchField", 1)].map(|(field, value)| (field.to_owned(), json!(value)));
    let refused = host.borrow_mut().set_json_fields(&ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(listed(), before, "the count is back");
    fixture.idle(10);
    assert!(shows(&fixture, "Noted count"), "{:?}", fixture.texts().iter().map(|painted| painted.text.clone()).collect::<Vec<_>>());
}

/// Host-provided memory reaches automation before the first frame and the actual details rows.
/// Omitting the seed keeps the default memory.
#[trial]
fn initial_host_memory_survives_automation_before_the_first_frame() {
    for seeded in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.room(Vec2::new(1400.0, 1000.0));
        let ctx = fixture.ctx().clone();
        let mut dialog = HostedNewDocument::new(&ctx, Counted::default(), |options| NewDocumentDialog::over(Bind::bound(options)));
        if seeded {
            dialog = dialog.memory(vec!["initial".into()]);
        }
        let id = host.borrow_mut().open(dialog);
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "count", json!(1)), Ok(()));
        fixture.settle();
        let caption = if seeded { "Noted initial count" } else { "Noted count" };
        assert!(shows(&fixture, caption), "initial host memory survives the first automation edit (seeded={seeded}): {:?}", fixture.texts());
    }
}

/// A host's settings type edits its own details row through the dialog; its `fitted` runs after the edit, the action it
/// asked for comes out once per click, and Create answers the edited settings.
#[trial]
fn a_host_settings_type_edits_its_details_and_create_answers_them() {
    let asked = Rc::new(RefCell::new(Vec::<String>::new()));
    let created = Rc::new(RefCell::new(None::<Counted>));
    let mut options = Counted::default();
    let (reported, made) = (asked.clone(), created.clone());
    let mut fixture = Fixture::new(move |ui| {
        let shown = NewDocumentDialog::over(Bind::bound(&mut options)).show(ui);
        reported.borrow_mut().extend(shown.actions);
        if let Some(result) = shown.result {
            *made.borrow_mut() = Some(result.options);
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    for _ in 0..MOST + 2 {
        let bump = fixture.by_label("Bump").expect("the host's row");
        fixture.click(&bump).idle(4);
    }
    assert_eq!(asked.borrow().len(), (MOST + 2) as usize, "each click asked once, not once per pass: {:?}", asked.borrow());
    assert!(asked.borrow().iter().all(|id| id == "bump"));
    let create = fixture.by_label("Create").expect("the Create button");
    fixture.click(&create).idle(10);
    let answered = created.borrow().clone().expect("Create answered");
    assert_eq!(answered.count, MOST, "`fitted` capped the count after each edit");
    assert_eq!(answered.name, "Untitled-1", "the settings opened with the default name");
}

/// The orientation control turns the built-in cards, and a card picked afterwards keeps the orientation.
#[trial]
fn the_orientation_turns_the_built_in_cards() {
    let shared = Rc::new(RefCell::new(DocumentOptions::default()));
    let held = shared.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut options = held.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
        *held.borrow_mut() = options;
    });
    // The cards are read where they are painted, so the motion is off: a settled frame shows them at rest.
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    let art = fixture.by_label("Art & Illustration").expect("the Art tab");
    fixture.click(&art).settle();
    let turn = |fixture: &mut Fixture, orientation: &str| {
        let control = fixture.by_label(orientation).unwrap_or_else(|| panic!("the {orientation} control"));
        fixture.click(&control).settle();
    };
    let page = |shared: &Rc<RefCell<DocumentOptions>>| {
        let size = shared.borrow().size;
        (size.width, size.height)
    };

    turn(&mut fixture, "Portrait");
    pick(&mut fixture, "Art & Illustration", "1080p");
    let (width, height) = page(&shared);
    assert!(height > width, "Portrait turns the landscape 1080p: {width} x {height}");
    pick(&mut fixture, "Art & Illustration", "720p");
    let (width, height) = page(&shared);
    assert!(height > width, "the orientation stays for the next card: {width} x {height}");

    turn(&mut fixture, "Landscape");
    pick(&mut fixture, "Art & Illustration", "Poster");
    let (width, height) = page(&shared);
    assert!(width > height, "Landscape turns the portrait Poster: {width} x {height}");
    pick(&mut fixture, "Art & Illustration", "1080p");
    let (width, height) = page(&shared);
    assert!(width > height, "a landscape card stays wider than tall: {width} x {height}");
}

#[trial]
fn replacing_hosted_saved_presets_keeps_the_draft() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    let mut saved = PresetLibrary::new();
    saved.add(&GroupPath::root(), "Accepted", DocumentOptions::default()).unwrap();
    let dialog =
        HostedNewDocument::new(&ctx, DocumentOptions::default(), |options| NewDocumentDialog::new(Bind::bound(options))).saved(saved.clone());
    host.borrow_mut().open(dialog);
    fixture.idle(30);
    save_preset(&mut fixture, "Rejected");
    assert_eq!(card_selected(&fixture, "Rejected"), Some(true));

    let draft = {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedNewDocument>().unwrap();
        assert!(matches!(dialog.take_preset_events().as_slice(), [NamedPresetEvent::Create { name, .. }] if name == "Rejected"));
        let draft = dialog.options().clone();
        dialog.set_saved_presets(saved.clone());
        draft
    };
    fixture.idle(10);
    assert_eq!(card_selected(&fixture, "Accepted"), Some(true));
    assert!(!shows(&fixture, "Rejected"));
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedNewDocument>().unwrap();
        assert_eq!(dialog.options(), &draft);
        assert!(dialog.take_preset_events().is_empty());
    }

    save_preset(&mut fixture, "Superseded");
    assert_eq!(card_selected(&fixture, "Superseded"), Some(true));
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedNewDocument>().unwrap();
        dialog.set_saved_presets(saved);
        assert!(dialog.take_preset_events().is_empty(), "replacement drops edits to the previous library");
    }
    fixture.idle(10);
    assert_eq!(card_selected(&fixture, "Accepted"), Some(true));
    assert!(!shows(&fixture, "Superseded"));
}

#[trial]
fn a_saved_rows_delete_button_removes_that_preset() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    save_preset(&mut fixture, "Poster");
    save_preset(&mut fixture, "Flyer");
    assert!(shows(&fixture, "Poster") && shows(&fixture, "Flyer"), "the Saved tab lists both presets");
    let delete = fixture.by_label("Delete").expect("the first saved row has a Delete button");
    fixture.click(&delete).idle(10);
    assert!(!shows(&fixture, "Poster"), "the pressed row's preset is gone");
    assert!(shows(&fixture, "Flyer"), "the other preset stays");
}

#[trial]
fn a_bound_library_takes_the_saved_and_deleted_presets_and_reports_each_once() {
    let library = Rc::new(RefCell::new(PresetLibrary::<DocumentOptions>::new()));
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut options = DocumentOptions::default();
    let (held, reported) = (library.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = held.borrow().clone();
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved(Bind::bound(&mut bound)).show(ui);
        reported.borrow_mut().extend(shown.presets);
        *held.borrow_mut() = bound;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);

    save_preset(&mut fixture, "Poster");
    let names: Vec<String> = library.borrow().items().iter().map(|item| item.name.clone()).collect();
    assert_eq!(names, ["Poster"], "the preset went into the bound library");
    assert!(
        matches!(events.borrow().as_slice(), [NamedPresetEvent::Create { name, .. }] if name == "Poster"),
        "one create event, not one per pass or frame: {:?}",
        events.borrow()
    );

    let delete = fixture.by_label("Delete").expect("the saved row has a Delete button");
    fixture.click(&delete).idle(10);
    assert_eq!(library.borrow().total(), 0, "the delete went into the bound library");
    assert!(
        matches!(&events.borrow()[1..], [NamedPresetEvent::Delete(name)] if name == "Poster"),
        "one delete event keyed by the name before it: {:?}",
        events.borrow()
    );

    let kept: PresetLibrary<DocumentOptions> = MemoryStage::peek_saved(fixture.ctx(), &SaveKey::new("craft_ui.newDocument.presets"));
    assert_eq!(kept.total(), 0, "a bound library leaves the dialog's own saved list alone");
}

/// The icon beside Name opens the pane with the first free `Saved N` selected; typing replaces it, and Enter saves the
/// preset without creating the document.
#[trial]
fn the_save_icon_proposes_a_free_name_and_enter_saves_without_creating() {
    let library = Rc::new(RefCell::new(PresetLibrary::<DocumentOptions>::new()));
    library.borrow_mut().add(&GroupPath::root(), "Saved 1", DocumentOptions::default()).unwrap();
    let created = Rc::new(RefCell::new(false));
    let mut options = DocumentOptions::default();
    let (held, made) = (library.clone(), created.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = held.borrow().clone();
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved(Bind::bound(&mut bound)).show(ui);
        *made.borrow_mut() |= shown.result.is_some();
        *held.borrow_mut() = bound;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let save = fixture.by_label("Save Document Preset").expect("the Save Document Preset button");
    fixture.click(&save).idle(10);
    assert!(shows(&fixture, "Saved 2"), "the first free name is proposed");
    fixture.type_text("Poster").idle(4);
    fixture.key(Key::Enter, Modifiers::NONE).idle(10);
    let names: Vec<String> = library.borrow().items().iter().map(|item| item.name.clone()).collect();
    assert_eq!(names, ["Saved 1", "Poster"], "Enter saved the typed name");
    assert!(!*created.borrow(), "Enter in the pane does not create the document");
}

/// Bitmap takes only 1 bit and no transparent background, in the dialog and through automation; leaving it gives 8 bit.
#[trial]
fn bitmap_is_one_bit_without_a_transparent_background() {
    let options = |mode: ColorMode, depth: BitDepth| {
        let mut options = DocumentOptions::default();
        (options.color_mode, options.depth) = (mode, depth);
        options
    };
    let mut bitmap = options(ColorMode::Bitmap, BitDepth::Sixteen);
    bitmap.background = BackgroundContents::Transparent;
    let fitted = bitmap.fitted();
    assert_eq!((fitted.depth, fitted.background), (BitDepth::One, BackgroundContents::White));
    let back = options(ColorMode::Rgb, fitted.depth).fitted();
    assert_eq!(back.depth, BitDepth::Eight, "leaving Bitmap goes back to 8 bit");

    let shared = Rc::new(RefCell::new(options(ColorMode::Bitmap, BitDepth::Sixteen)));
    let held = shared.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut options = held.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
        *held.borrow_mut() = options;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(shared.borrow().depth, BitDepth::One, "the dialog fits the depth to Bitmap");
    assert!(shows(&fixture, "1 bit"));
}

#[trial]
fn recent_preset_cards_paint_one_small_page_at_its_aspect() {
    use craft_behavior::PixelSize;
    use craft_host::target::Os;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::{Frames, install_spec, pointer};
    use std::cell::Cell;

    let wide = PixelSize::new(1200, 900);
    let tall = PixelSize::new(600, 1200);
    for scale in [1.0, 1.25] {
        let mut frames = Frames::uninstalled();
        let mut install = install_spec();
        install.shell_info = install.shell_info.os(Os::Windows);
        craft_ui::install(&frames.ctx, install).expect("a fresh Windows-style desktop fixture");
        frames.screen(Vec2::new(1440.0, 900.0));
        frames.pixels_per_point(scale);
        let mut options = DocumentOptions::default();
        let mut recent = DocumentOptions::default();
        recent.size = tall;
        let mut recents = vec![recent];
        let selected_size = Cell::new(options.size);
        let mut show = |ui: &mut egui::Ui| {
            let _ = NewDocumentDialog::new(Bind::bound(&mut options)).clipboard(wide).recent(Bind::bound(&mut recents)).show(ui);
            selected_size.set(options.size);
        };
        for _ in 0..30 {
            frames.frame(Vec::new(), &mut show);
        }
        assert_eq!(frames.ctx.pixels_per_point(), scale);
        assert_eq!(selected_size.get(), wide, "Recent starts with the Clipboard preset");
        let tree = frames.tree();
        let card = |name: &str| {
            tree.with_role(Role::LIST_ITEM)
                .into_iter()
                .find(|key| tree.name_of(*key).is_some_and(|label| label.starts_with(name)))
                .expect("the preset card")
        };
        let clipboard = card("Clipboard");
        let custom = card("Custom");
        assert_eq!(tree.selected_of(clipboard), Some(true));
        let shapes = frames.frame_shapes(&mut show);
        for (name, key, size) in [("Clipboard", clipboard, wide), ("Custom", custom, tall)] {
            let card = tree.bounds_of(key).expect("visible tile bounds");
            let caption = frames.texts().iter().find(|line| line.text == name).expect("the preset title is painted");
            let outlines: Vec<_> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(rect)
                        if rect.stroke.width > 0.0
                            && (rect.rect.center().x - card.center().x).abs() <= 1.0
                            && card.contains_rect(rect.rect)
                            && rect.rect.bottom() <= caption.rect.top() =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(outlines.len(), 1, "one page outline and no extra frame in {name} at {scale}: {outlines:?}");
            let page = outlines[0];
            assert!((page.width().max(page.height()) - 30.0).abs() <= 1.0, "the compact page outline in {name}: {page:?}");
            assert!((page.width() / page.height() - size.width as f32 / size.height as f32).abs() < 0.05, "the page has the preset's aspect");
        }

        let at = tree.bounds_of(custom).expect("the custom recent is visible").center();
        pointer::click(&mut frames, at, &mut show);
        assert_eq!(selected_size.get(), tall, "clicking the tall recent still loads its actual dimensions");
        let tree = frames.tree();
        assert_eq!(tree.selected_of(custom), Some(true));
        assert_eq!(tree.selected_of(clipboard), Some(false));
    }
}

/// Exercises the same flat card and grid in both cases, changing only the host's chosen glyph style.
fn glyph_dialog(ui: &mut Ui, icons: bool, show: impl FnOnce(&mut Ui)) {
    use craft_ui::patterns::form_dialogs::PresetCardLook;
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(if icons { PresetCardLook::CategoryGlyph } else { PresetCardLook::Glyph });
        },
        show,
    );
}

/// Compare atlas regions in one context so packing order and texture IDs can change between runs.
fn glyph_region(mesh: &egui::Mesh) -> (egui::TextureId, egui::Rect) {
    (mesh.texture_id, egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>()))
}

/// Paint the named catalog icon at the observed size, independently of the dialog's choice.
/// A separate layer keeps the reference out of the control's shape list and hit area.
fn reference_glyph(ctx: &egui::Context, bounds: egui::Rect, name: &'static str) -> (egui::TextureId, egui::Rect) {
    use craft_ui::primitives::{IconSpec, paint_icon};
    use craft_ui::runtime::env::Env;

    let env = Env::of_root(ctx);
    let layer = egui::LayerId::new(egui::Order::Debug, egui::Id::unique(("reference glyph", name)));
    paint_icon(&ctx.layer_painter(layer), &env.tokens, env.direction, bounds, &IconSpec::svg(IconId::new(name)));
    ctx.graphics(|layers| {
        let list = layers.get(layer).expect("reference icon layer");
        let mut shapes = list.all_entries();
        let egui::Shape::Mesh(mesh) = &shapes.next().expect("reference icon").shape else {
            panic!("expected an SVG mesh for {name}");
        };
        assert!(shapes.next().is_none(), "one reference mesh for {name}");
        glyph_region(mesh)
    })
}

/// Finds the one decorative SVG inside the named, accessible tab or card. The texture and
/// UV bounds identify a glyph even when several device icons occupy the same atlas page.
fn preset_glyph(
    fixture: &mut Fixture,
    role: craft_ui::runtime::access::Role,
    title: &str,
    expected: &'static str,
) -> ((egui::TextureId, egui::Rect), egui::Pos2) {
    let tree = fixture.tree();
    let bounds = tree
        .with_role(role)
        .into_iter()
        .find_map(|key| {
            tree.name_of(key).is_some_and(|name| name == title || name.starts_with(&format!("{title},"))).then(|| tree.bounds_of(key)).flatten()
        })
        .unwrap_or_else(|| panic!("missing {role:?} for {title}"));
    let glyphs: Vec<_> = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && bounds.contains(mesh.calc_bounds().center()) => {
                Some((glyph_region(&mesh), mesh.calc_bounds()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(glyphs.len(), 1, "one decorative glyph within {title} at {bounds:?}");
    let (region, rect) = glyphs[0];
    assert_eq!(region, reference_glyph(fixture.ctx(), rect, expected), "{title} should show {expected}");
    (region, rect.center())
}

/// A tablet-shaped recent called by its matched catalog name is still history. Clicking the
/// Mobile tab glyph and then the device glyph selects the real preset and applies its settings.
#[trial]
fn source_and_device_glyphs_follow_identity_and_share_the_named_controls() {
    use craft_behavior::PixelSize;
    use craft_ui::runtime::access::Role;

    let tablet = PixelSize::new(2064, 2752);
    let mut recent = DocumentOptions::default();
    recent.size = tablet;
    recent.pixels_per_inch = 72.0;
    let values = Rc::new(RefCell::new(DocumentOptions::default()));
    let held = values.clone();
    let mut fixture = Fixture::new(move |ui| {
        glyph_dialog(ui, true, |ui| {
            let mut recents = vec![recent.clone()];
            let _ = NewDocumentDialog::new(Bind::bound(&mut *held.borrow_mut()))
                .clipboard(PixelSize::new(650, 400))
                .recent(Bind::bound(&mut recents))
                .show(ui);
        })
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    let recent = preset_glyph(&mut fixture, Role::LIST_ITEM, "iPad Pro 13\"", "clock").0;
    assert!(shows(&fixture, "Clipboard"));
    let (mobile, at) = preset_glyph(&mut fixture, Role::TAB, "Mobile", "smartphone");
    let web = preset_glyph(&mut fixture, Role::TAB, "Web", "app_window").0;
    assert_ne!(mobile, web);
    fixture.click_at(at).settle();
    let selected = fixture.by_label("Mobile").expect("the category keeps its accessible name");
    assert_eq!(fixture.tree().selected_of(selected.node), Some(true));
    let phone = preset_glyph(&mut fixture, Role::LIST_ITEM, "iPhone 16", "smartphone").0;
    let (ipad, at) = preset_glyph(&mut fixture, Role::LIST_ITEM, "iPad Pro 13\"", "tablet");
    let watch = preset_glyph(&mut fixture, Role::LIST_ITEM, "Apple Watch 45mm", "watch").0;
    let glyphs = [recent, phone, ipad, watch];
    for (index, glyph) in glyphs.iter().enumerate() {
        assert!(!glyphs[..index].contains(glyph), "source snapshots and the three device types must be distinguishable");
    }
    fixture.click_at(at).settle();
    assert_eq!(values.borrow().size, tablet);
    assert!(values.borrow().artboard, "the device glyph clicks its preset, not a separate action");
}

/// Adding category icons must keep the natural opening width and row breaks of the preset grid.
#[trial]
fn preset_icons_keep_the_opening_geometry_of_the_dialog_and_its_cards() {
    use craft_ui::runtime::access::Role;

    let geometry = |icons| {
        let mut options = DocumentOptions::default();
        let mut fixture = Fixture::new(move |ui| {
            glyph_dialog(ui, icons, |ui| {
                let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
            })
        });
        fixture.motion(MotionMode::Off).room(Vec2::new(1280.0, 840.0)).settle();
        let mobile = fixture.by_label("Mobile").expect("the Mobile tab");
        fixture.click(&mobile).settle();
        let dialog = fixture.by_role(Role::DIALOG).first().expect("the open dialog").rect;
        let cards: Vec<_> = fixture.by_role(Role::LIST_ITEM).iter().map(|card| card.rect).collect();
        assert!(cards.len() >= 4, "the fixture exercises a second row of preset cards");
        (dialog, cards)
    };
    assert_eq!(geometry(true), geometry(false), "adding glyphs must keep the same outer window and card rectangles");
}

/// The icon and translated label take more room together. A category in the overflow menu must
/// retain its name and open its own presets just as a visible tab does.
#[trial]
fn overflow_category_keeps_its_label_and_opens_its_presets() {
    use craft_ui::patterns::form_dialogs::{DocumentPreset, PresetCategory};

    use craft_ui::patterns::form_dialogs::PresetCardLook;
    use craft_ui::runtime::env::{Word, WordRows, WordsOverride, with_env};
    let last = "Préréglages supplémentaires pour les documents personnalisés";
    let word = Word::plain("More custom document presets");
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |scope| {
                scope.values.set(PresetCardLook::CategoryGlyph);
                scope.words = Some(WordsOverride::Overlay(WordRows::new().row(word, last)));
            },
            |ui| {
                let mut categories = PresetCategory::standard();
                categories.push(PresetCategory::new("extra", word, vec![DocumentPreset::new("custom-test", "My custom page", 600, 900, 72.0)]));
                let mut options = DocumentOptions::default();
                let _ = NewDocumentDialog::new(Bind::bound(&mut options)).categories(categories).show(ui);
            },
        )
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(900.0, 800.0)).settle();
    let more = fixture.by_label("More tabs").expect("the last category does not fit");
    fixture.click(&more).settle();
    let choice = fixture.by_label(last).expect("the hidden category keeps its translated name");
    fixture.click(&choice).settle();
    assert!(shows(&fixture, "My custom page"), "choosing the overflow item must switch the preset grid");
}

/// An app that sets `PresetCardLook::Page` (VectorCraft) gets each preset card's page as blank paper at the preset's
/// aspect above its title, and no page outline.
#[trial]
fn preset_cards_in_the_page_look_paint_paper_and_no_outline() {
    use craft_behavior::PixelSize;
    use craft_ui::patterns::form_dialogs::PresetCardLook;
    use craft_ui::runtime::access::Role;
    use craft_ui::runtime::env::with_env;
    use craft_ui::testing::Frames;

    let wide = PixelSize::new(1200, 900);
    let mut frames = Frames::new();
    frames.screen(Vec2::new(1440.0, 900.0));
    let mut options = DocumentOptions::default();
    let mut show = |ui: &mut egui::Ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(PresetCardLook::Page);
            },
            |ui| drop(NewDocumentDialog::new(Bind::bound(&mut options)).clipboard(wide).show(ui)),
        );
    };
    for _ in 0..30 {
        frames.frame(Vec::new(), &mut show);
    }
    let tree = frames.tree();
    let card = tree
        .with_role(Role::LIST_ITEM)
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|label| label.starts_with("Clipboard")))
        .and_then(|key| tree.bounds_of(key))
        .expect("the visible Clipboard card");
    let shapes = frames.frame_shapes(&mut show);
    let caption = frames.texts().iter().find(|line| line.text == "Clipboard").expect("the preset title is painted").rect;
    let above_title =
        |rect: &egui::Rect| card.contains_rect(*rect) && rect.bottom() <= caption.top() && (rect.center().x - card.center().x).abs() <= 1.0;
    let rects: Vec<_> = shapes.iter().filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
    let pages: Vec<_> = rects.iter().filter(|rect| rect.fill == egui::Color32::WHITE && above_title(&rect.rect)).map(|rect| rect.rect).collect();
    assert_eq!(pages.len(), 1, "one sheet of paper in the card: {pages:?}");
    assert!((pages[0].width() / pages[0].height() - wide.width as f32 / wide.height as f32).abs() < 0.05, "the paper has the preset's aspect");
    assert!(!rects.iter().any(|rect| rect.stroke.width > 0.0 && above_title(&rect.rect)), "no page outline");
}

/// An app that sets `PresetCardLook::PageTile` gets each preset card on a resting tile, a veil of the scrim that
/// darkens the dialog under it, with the page's paper on it; the selected card takes the hover fill.
#[trial]
fn preset_cards_in_the_page_tile_look_rest_on_a_tile() {
    use craft_behavior::PixelSize;
    use craft_ui::patterns::form_dialogs::PresetCardLook;
    use craft_ui::runtime::access::Role;
    use craft_ui::runtime::env::{Env, with_env};
    use craft_ui::testing::Frames;
    use std::cell::Cell;

    let to_color = |[r, g, b, a]: [u8; 4]| egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    let colors = Cell::new((egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT));
    let mut frames = Frames::new();
    frames.screen(Vec2::new(1440.0, 900.0));
    let mut options = DocumentOptions::default();
    let mut show = |ui: &mut egui::Ui| {
        {
            let env = Env::of(ui);
            let tokens = &env.tokens.tokens().color;
            colors.set((to_color(tokens.surface.scrim.0), to_color(tokens.state.hover.0)));
        }
        with_env(
            ui,
            |overrides| {
                overrides.values.set(PresetCardLook::PageTile);
            },
            |ui| drop(NewDocumentDialog::new(Bind::bound(&mut options)).clipboard(PixelSize::new(1200, 900)).show(ui)),
        );
    };
    for _ in 0..30 {
        frames.frame(Vec::new(), &mut show);
    }
    let tree = frames.tree();
    let cards: Vec<_> = tree.with_role(Role::LIST_ITEM).into_iter().filter(|key| tree.name_of(*key).is_some_and(|label| !label.is_empty())).collect();
    let card_of = |selected: bool| {
        cards.iter().find(|key| tree.selected_of(**key) == Some(selected)).and_then(|key| tree.bounds_of(*key)).expect("a visible preset card")
    };
    let (card, chosen) = (card_of(false), card_of(true));
    let shapes = frames.frame_shapes(&mut show);
    let (scrim, hover) = colors.get();
    let rects: Vec<_> = shapes.iter().filter_map(|shape| if let egui::Shape::Rect(rect) = shape { Some(rect) } else { None }).collect();
    let covers = |card: egui::Rect, fill: &dyn Fn(egui::Color32) -> bool| {
        rects.iter().any(|rect| fill(rect.fill) && rect.rect.contains_rect(card.shrink(1.0)) && card.expand(1.0).contains_rect(rect.rect))
    };
    let veil = |fill: egui::Color32| fill.a() > 0 && fill.a() < scrim.a() && fill.to_opaque() == scrim.to_opaque();
    assert!(
        covers(card, &veil),
        "a veil of the scrim {scrim:?} covers the card {card:?}: {:?}",
        rects.iter().filter(|rect| card.expand(1.0).contains_rect(rect.rect)).map(|rect| (rect.rect, rect.fill)).collect::<Vec<_>>()
    );
    assert!(covers(chosen, &|fill| fill == hover), "the selected card {chosen:?} takes the hover fill {hover:?}");
    assert!(rects.iter().any(|rect| rect.fill == egui::Color32::WHITE && card.contains_rect(rect.rect)), "the paper is on the tile");
}

/// Strong preset names belong to the look an app picks: an app that sets no look keeps the outline look's body-type
/// name, and `PresetCardLook::OutlineStrong` sets the names in the strong body type.
#[trial]
fn preset_names_are_strong_only_in_the_strong_look() {
    use craft_behavior::PixelSize;
    use craft_ui::patterns::form_dialogs::PresetCardLook;
    use craft_ui::runtime::env::with_env;
    use craft_ui::testing::Frames;

    let wide = PixelSize::new(1200, 900);
    // The width of the Clipboard preset's name in the look `look` asks for; `None` sets no look, as an app that picks
    // none does.
    let name_width = |look: Option<PresetCardLook>| {
        let mut frames = Frames::new();
        frames.screen(Vec2::new(1440.0, 900.0));
        // A fixture's context has the suite's fonts without the facts text layout reads of them, so a semibold role
        // paints in the regular face there and both looks measure alike. Loading them as an app does (`fonts::load`)
        // records that the semibold family exists, so the strong look's name is wider than the outline look's.
        craft_ui::fonts::load(&frames.ctx, craft_ui::fonts::deflated_default_definitions());
        let mut options = DocumentOptions::default();
        let mut show = |ui: &mut Ui| match look {
            Some(look) => with_env(
                ui,
                |overrides| {
                    overrides.values.set(look);
                },
                |ui| drop(NewDocumentDialog::new(Bind::bound(&mut options)).clipboard(wide).show(ui)),
            ),
            None => drop(NewDocumentDialog::new(Bind::bound(&mut options)).clipboard(wide).show(ui)),
        };
        for _ in 0..30 {
            frames.frame(Vec::new(), &mut show);
        }
        frames.texts().iter().find(|line| line.text == "Clipboard").expect("the preset title is painted").rect.width()
    };
    let (unset, outline, strong) = (name_width(None), name_width(Some(PresetCardLook::Outline)), name_width(Some(PresetCardLook::OutlineStrong)));
    assert!((unset - outline).abs() < 0.5, "an app that picks no look keeps the outline look's name: {unset} against {outline}");
    assert!(strong > outline, "the strong look sets the preset's name more strongly than the outline look: {strong} against {outline}");
}

/// A Web card turns Artboards on and a Photo card turns it off again; Artboards the user ticked stays on.
#[trial]
fn web_cards_turn_artboards_on_and_only_take_back_their_own() {
    let shared = Rc::new(RefCell::new(DocumentOptions::default()));
    let held = shared.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut options = held.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
        *held.borrow_mut() = options;
    });
    // The cards are read where they are painted, so the motion is off: a settled frame shows them at rest.
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    pick(&mut fixture, "Web", "Web Most Common");
    assert!(shared.borrow().artboard, "a Web card turns Artboards on");
    pick(&mut fixture, "Photo", "Landscape, 6 x 4");
    assert!(!shared.borrow().artboard, "a Photo card takes it back");
    let artboards = fixture.by_label("Artboards").expect("the Artboards box");
    fixture.click(&artboards).settle();
    pick(&mut fixture, "Photo", "Landscape, 7 x 5");
    assert!(shared.borrow().artboard, "the user's tick stays");
}

/// The Pixel Aspect Ratio row shows an id it no longer lists as Square Pixels, and the app's custom entries follow the
/// built-in ones.
#[trial]
fn pixel_aspect_lists_the_custom_entries_and_shows_an_unknown_id_as_square() {
    let mut options = DocumentOptions::default();
    options.pixel_aspect = "custom:1.5:Gone".to_owned();
    assert_eq!(DocumentOptions::default().pixel_aspect, "square");
    let mut fixture = Fixture::new(move |ui| {
        let _ =
            NewDocumentDialog::new(Bind::bound(&mut options)).custom_pixel_aspects(vec![("custom:1.2:Mine".to_owned(), "Mine".to_owned())]).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(shows(&fixture, "Square Pixels"), "an unlisted id shows as Square Pixels");
    let row = fixture.by_label("Pixel Aspect Ratio").expect("the row under Color Profile");
    fixture.click(&row).idle(10);
    assert!(shows(&fixture, "DVCPRO HD 1080 (1.5)") && shows(&fixture, "Mine"), "the built-in ratios, then the app's");
}

/// A recent document of `width` x `height` pixels at 72 ppi.
fn recent(width: u32, height: u32) -> DocumentOptions {
    let mut options = DocumentOptions::default();
    options.size = craft_behavior::PixelSize::new(width, height);
    options.pixels_per_inch = 72.0;
    options.unit = craft_ui::runtime::env::UnitKind::Pixels;
    options
}

/// The painted size lines of `sizes` (w, h at 72 ppi), in that order.
fn size_lines(fixture: &Fixture, sizes: &[(u32, u32)]) -> Vec<egui::Rect> {
    sizes
        .iter()
        .map(|(w, h)| {
            let line = format!("{w} × {h} px @ 72 ppi");
            fixture.texts().iter().find(|painted| painted.text == line).unwrap_or_else(|| panic!("a card reads {line}")).rect
        })
        .collect()
}

#[trial]
fn recent_items_heads_recent_and_lays_four_cards_to_a_row() {
    let sizes = [(301, 201), (302, 202), (303, 203), (304, 204), (305, 205), (306, 206)];
    let mut spans = Vec::new();
    for items in [false, true] {
        let mut options = DocumentOptions::default();
        let mut listed: Vec<DocumentOptions> = sizes.iter().map(|(w, h)| recent(*w, *h)).collect();
        let mut fixture = Fixture::new(move |ui| {
            let _ = NewDocumentDialog::new(Bind::bound(&mut options)).recent(Bind::bound(&mut listed)).recent_items(items).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let rects = size_lines(&fixture, &sizes);
        let first_row = rects.iter().take_while(|rect| (rect.top() - rects[0].top()).abs() < 1.0).count();
        spans.push(rects[first_row - 1].right() - rects[0].left());
        if items {
            assert!(shows(&fixture, "YOUR RECENT ITEMS (6)"), "the heading counts the six recent documents");
            assert_eq!(first_row, 4, "four cards to a row: {rects:?}");
            assert!(!shows(&fixture, "HDTV 1080p"), "no default card next to recent documents");
        } else {
            assert!(shows(&fixture, "BLANK DOCUMENT PRESETS (8)"), "six recent documents and the two defaults");
            assert!(first_row >= 3, "the preset cards fill the row without the option: {rects:?}");
        }
    }
    // Either way the cards fill the same pane, so the rows span about the same width from tab to tab.
    assert!((spans[1] - spans[0]).abs() <= spans[0] * 0.15, "row spans {spans:?}");
}

#[trial]
fn recent_items_lists_the_defaults_until_there_is_a_recent_document() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut none: Vec<DocumentOptions> = Vec::new();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options))
            .recent(Bind::bound(&mut none))
            .recent_defaults(vec![craft_ui::patterns::form_dialogs::DocumentPreset::new("default", "Default Size", 2100, 1500, 300.0)])
            .recent_items(true)
            .show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(shows(&fixture, "YOUR RECENT ITEMS (1)"), "the default card alone");
    assert!(shows(&fixture, "Default Size"));
}

#[trial]
fn the_new_document_layout_places_presets_and_details_below_the_tabs() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let recent = fixture.by_label("Recent").expect("the Recent tab").rect;
    let mode = fixture.by_label("Color Mode").expect("the Color Mode field").rect;
    let depth = fixture.by_label("Depth").expect("the Depth field").rect;
    let save = fixture.by_label("Save Document Preset").expect("the save action").rect;
    let create = fixture.by_label("Create").expect("the create action").rect;
    assert!(shows(&fixture, "PRESET DETAILS"), "the details header is a caption");
    assert!(fixture.texts().iter().any(|t| t.text.starts_with("BLANK DOCUMENT PRESETS")), "the presets header is a caption");
    assert!(recent.bottom() <= mode.top(), "tabs go above the details");
    assert!((mode.top() - depth.top()).abs() < 1.0, "color mode and depth share a row");
    assert!(mode.right() <= depth.left(), "depth follows color mode");
    assert!(save.bottom() <= create.top(), "Save Preset is above the footer");
}

/// The details column: compact value fields with their unit lists after them, Height, Orientation and Artboards on one
/// row, a name field with no caption over it, and Create and Close side by side under the column.
#[trial]
fn the_details_column_keeps_compact_values_and_its_buttons_under_it() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let rect = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control")).rect;
    let (width, unit) = (rect(&fixture, "Width"), rect(&fixture, "Width Unit"));
    assert!(width.width() < unit.width(), "the width's number is narrower than its unit list: {width:?} {unit:?}");
    assert!(width.right() <= unit.left(), "the unit list follows the number: {width:?} {unit:?}");
    let (height, artboards) = (rect(&fixture, "Height"), rect(&fixture, "Artboards"));
    assert!((height.top() - artboards.top()).abs() < 1.0, "Artboards shares the Height row");
    assert!(height.right() <= artboards.left(), "Artboards follows Height");
    assert!(!shows(&fixture, "Document Name"), "the name field has no caption");
    assert!(fixture.by_label("Document Name").is_some(), "the name field is named Document Name");
    assert!(fixture.by_label("Name").is_none(), "no control is named plain Name");

    let details = rect(&fixture, "Preset Details");
    // The painted words: the title band's close box carries no text.
    let word = |fixture: &Fixture, text: &str| fixture.texts().iter().find(|t| t.text == text).unwrap_or_else(|| panic!("{text} is painted")).rect;
    let (create, close) = (word(&fixture, "Create"), word(&fixture, "Close"));
    let presets = fixture.texts().iter().find(|t| t.text.starts_with("BLANK DOCUMENT PRESETS")).expect("the presets caption").rect;
    assert!(presets.right() <= details.left(), "the presets stand left of the details");
    assert!((create.top() - close.top()).abs() < 1.0, "Create and Close share a row: {create:?} {close:?}");
    assert!(create.left() >= details.left() && close.left() >= details.left(), "the buttons stand under the details column");
    let dialog = fixture.by_role(Role::DIALOG).into_iter().next().expect("the dialog").rect;
    assert!(dialog.width() > dialog.height(), "the dialog opens wider than tall: {dialog:?}");
}

/// The details fields line up in columns: Height is as wide as the Width number above it, and Background Contents shares
/// the Color Mode and Depth columns, its list as wide as Color Mode and its swatch, at its own size, under Depth.
#[trial]
fn the_details_fields_line_up_with_the_fields_above_them() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} control")).rect;
    let same = |a: f32, b: f32| (a - b).abs() < 1.0;
    let (width, height) = (rect("Width"), rect("Height"));
    assert!(same(height.left(), width.left()) && same(height.right(), width.right()), "Height lines up with the Width number: {width:?} {height:?}");
    let (mode, depth, background) = (rect("Color Mode"), rect("Depth"), rect("Background Contents"));
    assert!(background.top() > mode.bottom(), "Background Contents is under Color Mode: {mode:?} {background:?}");
    assert!(
        same(background.left(), mode.left()) && same(background.right(), mode.right()),
        "the list is as wide as Color Mode: {mode:?} {background:?}"
    );
    let swatch = rect("Custom background color");
    assert!(same(swatch.left(), depth.left()), "the swatch stands under Depth: {depth:?} {swatch:?}");
    assert!(swatch.width() < depth.width(), "the swatch keeps its own size: {depth:?} {swatch:?}");
}

/// The fields run Document Name, size, Color Mode, Background Contents, then the advanced Color Profile and Pixel Aspect
/// Ratio; the save icon (no text) sits at the end of the Document Name row.
#[trial]
fn the_new_document_fields_run_background_before_the_advanced_ones_and_save_sits_on_the_name_row() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let top = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field")).rect.top();
    let (mode, background) = (top(&fixture, "Color Mode"), top(&fixture, "Background Contents"));
    let (profile, aspect) = (top(&fixture, "Color Profile"), top(&fixture, "Pixel Aspect Ratio"));
    assert!(mode < background && background < profile && profile < aspect, "Background Contents comes before the advanced fields");

    let name = fixture.by_label("Document Name").expect("the Document Name field").rect;
    let save = fixture.by_label("Save Document Preset").expect("the save action").rect;
    assert!(save.top() < name.bottom() && name.top() < save.bottom(), "the save icon shares the Document Name row");
    assert!(name.right() <= save.left(), "the save icon is at the end of the Name field");
    assert!(!fixture.texts().iter().any(|run| run.text.starts_with("Save ")), "the save control is an icon, with no text");
}

/// The images of the textured meshes centred in `rect`, as the recorded frames uploaded them; the font atlas is left out.
/// Icons share atlas pages, so each image is the region of its page that the mesh's UVs cover, after every upload to that page.
fn icon_images(fixture: &mut Fixture, rect: egui::Rect) -> Vec<std::sync::Arc<egui::ColorImage>> {
    fn meshes(shapes: &[egui::Shape], rect: egui::Rect, out: &mut Vec<(egui::TextureId, egui::Rect)>) {
        for shape in shapes {
            match shape {
                egui::Shape::Vec(inner) => meshes(inner, rect, out),
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && rect.contains(mesh.calc_bounds().center()) => {
                    let uv = egui::Rect::from_points(&mesh.vertices.iter().map(|vertex| vertex.uv).collect::<Vec<_>>());
                    out.push((mesh.texture_id, uv))
                }
                _ => {}
            }
        }
    }
    /// The page that `deltas` leave: a whole-texture upload replaces it, and a patch is copied in at its position.
    fn page(deltas: &[egui::epaint::ImageDelta]) -> Option<egui::ColorImage> {
        let mut page: Option<egui::ColorImage> = None;
        for delta in deltas {
            let egui::ImageData::Color(image) = &delta.image;
            match (delta.pos, page.as_mut()) {
                (None, _) => page = Some(egui::ColorImage::clone(image)),
                (Some([x, y]), Some(page)) => {
                    for row in 0..image.size[1] {
                        let to = (y + row) * page.size[0] + x;
                        page.pixels[to..to + image.size[0]].copy_from_slice(&image.pixels[row * image.size[0]..(row + 1) * image.size[0]]);
                    }
                }
                (Some(_), None) => return None,
            }
        }
        page
    }
    let paint = fixture.take_paint().expect("recorded paint");
    let mut textures = Vec::new();
    for clipped in &paint.shapes {
        meshes(std::slice::from_ref(&clipped.shape), rect, &mut textures);
    }
    let images = textures
        .iter()
        .filter_map(|(texture, uv)| paint.textures_delta.set.get(texture).and_then(|deltas| page(deltas)).map(|page| (page, *uv)))
        .map(|(page, uv)| {
            let [width, height] = page.size.map(|side| side as f32);
            let (x, y) = ((uv.min.x * width).round() as usize, (uv.min.y * height).round() as usize);
            let (w, h) = ((uv.max.x * width).round() as usize - x, (uv.max.y * height).round() as usize - y);
            std::sync::Arc::new(page.region_by_pixels([x, y], [w, h]))
        })
        .collect();
    paint.drop_without_applying_deltas();
    images
}

/// The image a lone icon button paints for the catalog icon `name`.
fn lone_icon(name: &'static str) -> Vec<std::sync::Arc<egui::ColorImage>> {
    let mut fixture = Fixture::new(move |ui| {
        let _ = IconButton::new(IconId::new(name)).label("Probe").show(ui);
    });
    fixture.record_paint().room(Vec2::new(200.0, 200.0)).idle(4);
    let button = fixture.by_label("Probe").expect("the probe button").rect;
    icon_images(&mut fixture, button)
}

/// Save Document Preset paints the catalog's save icon, not the add icon a new item uses.
#[trial]
fn the_save_document_preset_button_paints_the_save_icon() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.record_paint().room(Vec2::new(1400.0, 1000.0)).idle(30);
    let save = fixture.by_label("Save Document Preset").expect("the save action").rect;
    let painted = icon_images(&mut fixture, save);
    let (disk, add) = (lone_icon("save"), lone_icon("square_plus"));
    assert_eq!(painted.len(), 1, "the save action paints one icon");
    assert_ne!(disk, add, "the two icons paint apart");
    assert_eq!(painted, disk, "the save action paints the save icon");
}

/// The caption role sets its text in capitals when it paints; the label stays as written.
#[trial]
fn section_captions_paint_in_capitals_and_keep_their_text() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(shows(&fixture, "PRESET DETAILS"), "the caption paints in capitals");
    assert!(fixture.by_label("Preset Details").is_some(), "the accessible name keeps the text as written");
}

/// The Color Profile lists of a two-mode app: RGB with one other profile, CMYK with none.
fn two_mode_profiles() -> Vec<craft_ui::patterns::form_dialogs::ColorProfiles> {
    use craft_ui::patterns::form_dialogs::ColorProfiles;
    vec![ColorProfiles::new(ColorMode::Rgb, "sRGB", vec!["display-p3".to_owned()]), ColorProfiles::new(ColorMode::Cmyk, "Coated", Vec::new())]
}

/// The painted texts among `texts`, top to bottom.
fn top_to_bottom(fixture: &Fixture, texts: &[&str]) -> Vec<String> {
    let mut found: Vec<_> = fixture.texts().iter().filter(|painted| texts.contains(&painted.text.as_str())).collect();
    found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    found.dedup_by(|a, b| a.text == b.text);
    found.into_iter().map(|painted| painted.text.clone()).collect()
}

#[trial]
fn unmanaged_profile_lists_dont_color_manage_second_and_keeps_it_across_modes() {
    let held = Rc::new(RefCell::new(DocumentOptions::default()));
    let shared = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut options = shared.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).profiles(two_mode_profiles()).unmanaged_profile("none").show(ui);
        *shared.borrow_mut() = options;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let row = fixture.by_label("Color Profile").expect("the Color Profile row");
    fixture.click(&row).idle(10);
    assert_eq!(
        top_to_bottom(&fixture, &["Working: sRGB", "Don't Color Manage", "display-p3"]),
        ["Working: sRGB", "Don't Color Manage", "display-p3"]
    );
    let entry = fixture.by_label("Don't Color Manage").expect("the entry");
    fixture.click(&entry).idle(10);
    assert_eq!(held.borrow().profile.as_deref(), Some("none"), "the entry sets the app's id");
    // CMYK has no other profile, and the entry stays picked.
    let mode = fixture.by_label("Color Mode").expect("the Color Mode row");
    fixture.click(&mode).idle(10);
    let cmyk = fixture.by_label("CMYK Color").expect("the CMYK entry");
    fixture.click(&cmyk).idle(10);
    assert_eq!(held.borrow().color_mode, ColorMode::Cmyk);
    assert_eq!(held.borrow().profile.as_deref(), Some("none"), "a mode change keeps Don't Color Manage");
    assert!(shows(&fixture, "Don't Color Manage"), "the row shows it");
}

#[trial]
fn without_unmanaged_profile_there_is_no_dont_color_manage() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).profiles(two_mode_profiles()).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let row = fixture.by_label("Color Profile").expect("the Color Profile row");
    fixture.click(&row).idle(10);
    assert!(shows(&fixture, "display-p3"), "the list is open");
    assert!(!shows(&fixture, "Don't Color Manage"));
}

/// Advanced Options starts open under Background Contents; folding it hides Color Profile and Pixel Aspect Ratio and keeps
/// the profile picked under it, and unfolding shows them again.
#[trial]
fn advanced_options_folds_color_profile_and_pixel_aspect_and_keeps_the_profile() {
    let mut picked = DocumentOptions::default();
    picked.profile = Some("display-p3".to_owned());
    let held = Rc::new(RefCell::new(picked));
    let shared = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut options = shared.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).profiles(two_mode_profiles()).show(ui);
        *shared.borrow_mut() = options;
    });
    // Without motion the fold finishes at once, rather than mid-animation when the assertions run.
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    let background = fixture.by_label("Background Contents").expect("the Background Contents field").rect;
    let tree = fixture.tree();
    let advanced =
        fixture.by_role(Role::BUTTON).into_iter().find(|button| tree.name_of(button.node) == Some("Advanced Options")).expect("the disclosure");
    assert_eq!(tree.expanded_of(advanced.node), Some(true), "Advanced Options starts open");
    assert!(background.bottom() <= advanced.rect.top(), "Advanced Options follows Background Contents");
    assert!(fixture.by_label("Color Profile").is_some() && fixture.by_label("Pixel Aspect Ratio").is_some(), "open, it shows its fields");

    fixture.click(&advanced).settle();
    assert_eq!(fixture.tree().expanded_of(advanced.node), Some(false), "a click folds it");
    assert!(fixture.by_label("Color Profile").is_none() && fixture.by_label("Pixel Aspect Ratio").is_none(), "folded, its fields are hidden");
    assert_eq!(held.borrow().profile.as_deref(), Some("display-p3"), "folding keeps the profile");

    // Past the double-click time, so the second click is a click of its own; the header is found again in case the fold
    // moved it.
    fixture.advance(1.0).frame(Vec::new());
    let tree = fixture.tree();
    let advanced =
        fixture.by_role(Role::BUTTON).into_iter().find(|button| tree.name_of(button.node) == Some("Advanced Options")).expect("the disclosure");
    fixture.click(&advanced).settle();
    assert_eq!(fixture.tree().expanded_of(advanced.node), Some(true), "a second click unfolds it");
    assert!(fixture.by_label("Color Profile").is_some(), "unfolded, Color Profile shows again");
    assert!(shows(&fixture, "display-p3"), "with the profile still picked");
}

/// The names of the standard category `id`, in card order.
fn standard_names(id: &str) -> Vec<&'static str> {
    let categories = craft_ui::patterns::form_dialogs::PresetCategory::standard();
    categories.iter().find(|category| category.id == id).expect("a standard category").presets.iter().map(|preset| preset.name).collect()
}

/// The standard preset `name` of category `id`.
fn standard_preset(id: &str, name: &str) -> craft_ui::patterns::form_dialogs::DocumentPreset {
    let categories = craft_ui::patterns::form_dialogs::PresetCategory::standard();
    let category = categories.into_iter().find(|category| category.id == id).expect("a standard category");
    category.presets.into_iter().find(|preset| preset.name == name).expect("a standard preset")
}

#[trial]
fn photo_print_and_art_list_the_blank_document_presets() {
    assert_eq!(
        standard_names("photo"),
        [
            "Default Size",
            "Landscape, 3 x 2",
            "Landscape, 6 x 4",
            "Landscape, 7 x 5",
            "Landscape, 10 x 8",
            "Portrait, 2 x 3",
            "Portrait, 4 x 6",
            "Portrait, 5 x 7",
            "Portrait, 8 x 10"
        ]
    );
    assert_eq!(standard_names("print"), ["Letter", "Legal", "Tabloid", "A4", "A6", "A5", "A3", "B5", "B4", "B3", "C4", "C5", "C6", "DL"]);
    assert_eq!(standard_names("art"), ["1000 pixel grid", "2000 pixel grid", "Poster", "Postcard", "1080p", "720p"]);
    // ISO 216 / ISO 269 sizes in millimetres, at 300 ppi.
    let mm = |side: f64| (side / 25.4 * 300.0).round() as u32;
    for (name, width, height) in [
        ("A3", 297.0, 420.0),
        ("A4", 210.0, 297.0),
        ("A5", 148.0, 210.0),
        ("A6", 105.0, 148.0),
        ("B3", 353.0, 500.0),
        ("B4", 250.0, 353.0),
        ("B5", 176.0, 250.0),
        ("C4", 229.0, 324.0),
        ("C5", 162.0, 229.0),
        ("C6", 114.0, 162.0),
        ("DL", 110.0, 220.0),
    ] {
        let preset = standard_preset("print", name);
        assert_eq!((preset.width, preset.height, preset.pixels_per_inch), (mm(width), mm(height), 300.0), "{name}");
    }
    let photo = standard_preset("photo", "Portrait, 8 x 10");
    assert_eq!((photo.width, photo.height), (2400, 3000));
    let postcard = standard_preset("art", "Postcard");
    assert_eq!((postcard.width, postcard.height, postcard.pixels_per_inch), (1200, 1800, 300.0), "4 x 6 in, portrait");
    let video = standard_preset("art", "720p");
    assert_eq!((video.width, video.height, video.pixels_per_inch), (1280, 720, 72.0));
}

#[trial]
fn a_pixel_grid_shows_its_pixels_and_a_print_card_its_inches() {
    use craft_ui::runtime::env::UnitKind;
    let grid = standard_preset("art", "1000 pixel grid");
    assert!(grid.is_print() && !grid.in_inches());
    // An app's own pixel-sized card keeps its pixels at the print resolution.
    let own = craft_ui::patterns::form_dialogs::DocumentPreset::new("own", "Own", 1000, 1000, 300.0).pixel_sized();
    for preset in [&grid, &own] {
        let options = preset.options(200.0, 96.0);
        assert_eq!((options.size.width, options.size.height, options.unit), (1000, 1000, UnitKind::Pixels), "{}", preset.name);
    }
    assert_eq!(own.options(200.0, 96.0).pixels_per_inch, 200.0);
    assert_eq!(standard_preset("art", "Postcard").options(200.0, 96.0).unit, UnitKind::Inches);
}

/// Photo and Print cards take the print resolution and keep their inches, Film & Video cards take the screen resolution
/// and keep their pixels, and every other standard card keeps its own resolution and size.
#[trial]
fn only_photo_print_and_film_cards_take_the_apps_resolutions() {
    let (print, screen) = (250.0, 96.0);
    for category in craft_ui::patterns::form_dialogs::PresetCategory::standard() {
        for preset in &category.presets {
            let options = preset.options(print, screen);
            let listed = (preset.width, preset.height, preset.pixels_per_inch);
            let made = (options.size.width, options.size.height, options.pixels_per_inch);
            let name = format!("{}: {}", category.id, preset.name);
            match category.id.as_ref() {
                "photo" | "print" if preset.id != "default" => {
                    assert_eq!(made.2, print, "{name}");
                    let near = |pixels: u32, listed: u32| (f64::from(pixels) / print - f64::from(listed) / 300.0).abs() < 1.0 / print;
                    assert!(near(made.0, listed.0) && near(made.1, listed.1), "{name} keeps its inches: {made:?}");
                }
                "film" => assert_eq!(made, (listed.0, listed.1, screen), "{name}"),
                _ => assert_eq!(made, listed, "{name}"),
            }
        }
    }
    let letter = standard_preset("print", "Letter").options(print, screen);
    assert_eq!((letter.size.width, letter.size.height), (2125, 2750), "8.5 x 11 in at 250 ppi");
}

/// An ISO preset shows its paper exactly in millimetres, though its pixels are rounded: A3 reads 297 x 420 mm, not
/// 297.01 x 420.03, also turned to landscape and at another print resolution.
#[trial]
fn iso_presets_show_their_paper_exactly_in_millimetres() {
    use craft_ui::patterns::form_dialogs::{LinkedSize, Orientation};
    use craft_ui::runtime::env::UnitKind;
    let a3 = standard_preset("print", "A3");
    for (preset, print, (width, height)) in
        [(a3.clone(), 300.0, (297.0, 420.0)), (a3.turned(Orientation::Landscape), 300.0, (420.0, 297.0)), (a3.clone(), 200.0, (297.0, 420.0))]
    {
        let options = preset.options(print, 72.0);
        let mut size = LinkedSize::new(options.size).opening_resolution(options.pixels_per_inch).paper(options.paper);
        size.set_unit(UnitKind::Millimetres);
        let near = |actual: f64, expected: f64| (actual - expected).abs() < 1e-6;
        assert!(near(size.width(), width) && near(size.height(), height), "{print} ppi: {} x {} mm", size.width(), size.height());
    }

    let mut options = a3.options(300.0, 72.0);
    options.unit = UnitKind::Millimetres;
    let mut tab = "print".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).tab(Bind::bound(&mut tab)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert!(shows(&fixture, "297 × 420 mm @ 300 ppi"), "the A3 card reads its paper in millimetres");
    assert!(shows(&fixture, "210 × 297 mm @ 300 ppi"), "so does A4");

    let mut options = DocumentOptions::default();
    options.unit = UnitKind::Millimetres;
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    pick(&mut fixture, "Print", "A3");
    fixture.idle(10);
    assert!(shows(&fixture, "297") && shows(&fixture, "420"), "picking the A3 card fills the fields with its paper");
    assert!(!shows(&fixture, "297.01"), "not its pixels converted");
}

#[trial]
fn the_art_tab_shows_the_grids_in_pixels_and_the_postcard_in_inches() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let art = fixture.by_label("Art & Illustration").expect("the Art & Illustration tab");
    fixture.click(&art).idle(10);
    assert!(shows(&fixture, "1000 × 1000 px @ 300 ppi"), "the grid's card is in pixels");
    assert!(shows(&fixture, "4 × 6 in @ 300 ppi"), "the postcard's card is in inches");
}

/// Print and screen presets each show their resolution in the unit the host gives, which the Resolution field takes
/// with the card; the document's resolution stays in pixels per inch.
#[trial]
fn presets_show_their_resolution_in_the_hosts_unit() {
    use craft_ui::runtime::env::UnitKind;
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let held = options.clone();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *held.borrow_mut()))
            .print_resolution(250.0 * 2.54)
            .print_resolution_unit(UnitKind::PixelsPerCentimetre)
            .screen_resolution(96.0)
            .show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    pick(&mut fixture, "Photo", "Portrait, 4 x 6");
    fixture.idle(10);
    assert!(shows(&fixture, "4 × 6 in @ 250 ppcm"), "a print card is in the print unit");
    {
        let options = options.borrow();
        assert_eq!((options.pixels_per_inch, options.resolution_unit), (635.0, UnitKind::PixelsPerCentimetre));
        assert_eq!((options.size.width, options.size.height), (2540, 3810), "4 x 6 in at 635 ppi");
    }
    assert!(shows(&fixture, "250"), "the Resolution field shows the card's number");
    pick(&mut fixture, "Film & Video", "HDTV 720p");
    fixture.idle(10);
    assert!(shows(&fixture, "1280 × 720 px @ 96 ppi"), "a screen card keeps the screen unit");
    let options = options.borrow();
    assert_eq!((options.pixels_per_inch, options.resolution_unit), (96.0, UnitKind::PixelsPerInch), "the field follows a screen card back");
}

/// Whether the card or row whose accessible name starts with `title` is shown selected; `None` when no such node is
/// listed.
fn card_selected(fixture: &Fixture, title: &str) -> Option<bool> {
    let tree = fixture.tree();
    tree.with_role(Role::LIST_ITEM)
        .into_iter()
        .find(|key| tree.name_of(*key).is_some_and(|name| name.starts_with(title)))
        .map(|key| tree.selected_of(key) == Some(true))
}

/// A category tab opened on settings that one of its cards makes shows that card selected, as Recent does for a
/// recent document.
#[trial]
fn a_category_tab_selects_the_card_the_settings_came_from() {
    let mut options = standard_preset("print", "A4").options(300.0, 72.0);
    let mut tab = "print".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).tab(Bind::bound(&mut tab)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(card_selected(&fixture, "A4"), Some(true), "the A4 card the settings came from is selected");
    assert_eq!(card_selected(&fixture, "Letter"), Some(false), "only one card is selected");
}

/// Of two saved presets that make the same document, the one whose settings equal the details is selected, not the
/// first listed.
#[trial]
fn the_card_equal_to_the_settings_wins_over_an_earlier_same_document() {
    let mut library = PresetLibrary::new();
    for name in ["First", "Second"] {
        library.add(&GroupPath::root(), name, Counted { name: name.to_owned(), count: 2 }).expect("a free name");
    }
    let mut options = Counted { name: "Second".to_owned(), count: 2 };
    let mut tab = "saved".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::over(Bind::bound(&mut options)).saved(Bind::bound(&mut library)).tab(Bind::bound(&mut tab)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(card_selected(&fixture, "Second"), Some(true), "the preset equal to the settings is selected");
    assert_eq!(card_selected(&fixture, "First"), Some(false), "the earlier preset with the same count is not");
}

/// A click on the card shown selected because the details match it still applies the card.
#[trial]
fn clicking_the_matched_card_applies_it() {
    let mut library = PresetLibrary::new();
    library.add(&GroupPath::root(), "First", Counted { name: "First".to_owned(), count: 2 }).expect("a free name");
    let mut options = Counted { name: "Untitled".to_owned(), count: 2 };
    let mut tab = "saved".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::over(Bind::bound(&mut options)).saved(Bind::bound(&mut library)).tab(Bind::bound(&mut tab)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(card_selected(&fixture, "First"), Some(true), "the preset with the same count is shown selected");
    assert!(shows(&fixture, "Noted "), "no card is applied before the click");
    pick(&mut fixture, "Saved", "First");
    assert!(shows(&fixture, "Noted card"), "the click applies the selected preset");
}

/// The tab titles left to right, as painted.
fn tab_order(fixture: &Fixture) -> Vec<String> {
    let names = ["Recent", "Saved", "Photo", "Print", "Art & Illustration", "Web", "Mobile", "Film & Video"];
    let mut tabs: Vec<_> = fixture.texts().iter().filter(|painted| names.contains(&painted.text.as_str())).collect();
    tabs.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
    tabs.dedup_by(|a, b| a.text == b.text);
    tabs.into_iter().map(|painted| painted.text.clone()).collect()
}

#[trial]
fn saved_after_recent_lists_saved_second() {
    // The strip shows the first tabs; the rest wait behind its overflow button.
    for (after_recent, expected) in [(false, ["Recent", "Photo", "Print"]), (true, ["Recent", "Saved", "Photo"])] {
        let mut options = DocumentOptions::default();
        let mut fixture = Fixture::new(move |ui| {
            let _ = NewDocumentDialog::new(Bind::bound(&mut options)).saved_after_recent(after_recent).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        assert_eq!(tab_order(&fixture)[..3], expected, "saved_after_recent({after_recent})");
    }
}

#[trial]
fn grey_create_on_empty_saved_greys_create_only_there() {
    for grey in [false, true] {
        let mut options = DocumentOptions::default();
        let created = Rc::new(RefCell::new(0));
        let count = created.clone();
        let mut fixture = Fixture::new(move |ui| {
            // Saved after Recent, so its tab is in the strip to click.
            let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved_after_recent(true).grey_create_on_empty_saved(grey).show(ui);
            *count.borrow_mut() += usize::from(shown.result.is_some());
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let create_disabled = |fixture: &Fixture| fixture.tree().is_disabled_key(fixture.by_label("Create").expect("Create").node);
        assert!(!create_disabled(&fixture), "Recent keeps Create on");
        let saved = fixture.by_label("Saved").expect("the Saved tab");
        fixture.click(&saved).idle(10);
        assert!(shows(&fixture, "No saved presets yet."), "the Saved tab is empty");
        assert_eq!(create_disabled(&fixture), grey, "Create on an empty Saved tab, grey_create_on_empty_saved({grey})");
        if grey {
            let create = fixture.by_label("Create").expect("Create");
            fixture.click(&create).idle(10);
            assert_eq!(*created.borrow(), 0, "a greyed Create creates nothing");
            // A saved preset gives the tab something to create from.
            save_preset(&mut fixture, "Poster");
            assert!(!create_disabled(&fixture), "a saved preset turns Create back on");
        } else {
            let create = fixture.by_label("Create").expect("Create");
            fixture.click(&create).idle(10);
            assert_eq!(*created.borrow(), 1, "without the option Create creates from the details");
        }
    }
}

/// The dialog's Enter shortcut cannot create or close while its Create action is disabled.
#[trial]
fn enter_respects_create_disabled_on_empty_saved() {
    use std::cell::Cell;

    for grey in [false, true] {
        let mut options = DocumentOptions::default();
        let entered = Rc::new(Cell::new((false, false)));
        let events = Rc::clone(&entered);
        let mut fixture = Fixture::new(move |ui| {
            let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved_after_recent(true).grey_create_on_empty_saved(grey).show(ui);
            let (closed, created) = events.get();
            events.set((closed || shown.closed.is_some(), created || shown.result.is_some()));
        });
        fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
        let saved = fixture.by_label("Saved").expect("the Saved tab");
        fixture.click(&saved).idle(10);
        assert!(shows(&fixture, "No saved presets yet."), "the Saved tab is empty");

        // Test the dialog shortcut, not Enter on a focused tab or field.
        fixture.ctx().memory_mut(|memory| {
            if let Some(focus) = memory.focused() {
                memory.surrender_focus(focus);
            }
        });
        fixture.key(Key::Enter, Modifiers::NONE).idle(10);
        assert_eq!(entered.get(), (!grey, !grey), "Enter closes and creates only when Create is enabled");
    }
}

/// The preset cards fill the left pane's width, and each card's title and size line are painted whole and centred
/// under the page outline.
#[trial]
fn the_preset_cards_fill_the_column_and_show_their_size_lines_whole() {
    use craft_ui::contract::Gap;
    use craft_ui::runtime::access::Role;
    use std::cell::Cell;

    let mut options = DocumentOptions::default();
    let column_gap = Rc::new(Cell::new(0.0f32));
    let shared = Rc::clone(&column_gap);
    let mut fixture = Fixture::new(move |ui| {
        shared.set(Gap::Section.points(ui));
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let photo = fixture.by_label("Photo").expect("the Photo tab");
    fixture.click(&photo).idle(10);
    let cards = fixture.by_role(Role::LIST_ITEM);
    assert!(cards.len() >= 3, "the tab lists presets");
    let first_row: Vec<_> = cards.iter().filter(|card| (card.rect.top() - cards[0].rect.top()).abs() < 1.0).collect();
    assert!(first_row.len() >= 2, "a row holds several cards");
    let details = fixture.by_label("Preset Details").expect("the details column").rect;
    let column_end = details.left() - column_gap.get();
    let last = first_row.last().expect("a row has cards").rect;
    // The cards stand in the sunken pane's padding, so the row ends a pad short of the column, far less than a card.
    let slack = column_end - last.right();
    assert!(slack >= 0.0 && slack < last.width() / 4.0, "the row's last card ends near the left column's end ({column_end}): {last:?}");
    for card in &first_row {
        let lines: Vec<_> = fixture.texts().iter().filter(|text| card.rect.contains_rect(text.rect)).collect();
        assert!(lines.iter().any(|text| text.text.contains('\u{d7}')), "the card shows its size line: {:?}", card.rect);
        for line in lines {
            assert!(!line.elided, "{:?} is painted whole", line.text);
            assert!((line.rect.center().x - card.rect.center().x).abs() <= 1.0, "{:?} is centred in its card", line.text);
        }
    }
}

/// A `Presets` dialog lists the category tabs alone and opens on the first, refusing a bound `recent`, and offers no Save
/// Document Preset; with no categories it lists one tab, which holds the default size cards.
#[trial]
fn presets_only_tabs_drop_recent_saved_and_the_save_pane_and_an_empty_list_shows_one_tab() {
    use craft_behavior::PixelSize;
    use craft_ui::patterns::form_dialogs::{DocumentTabs, PresetCategory};
    use craft_ui::runtime::access::Role;

    let tab_names = |fixture: &Fixture| -> Vec<String> {
        let tree = fixture.tree();
        tree.with_role(Role::TAB).into_iter().filter_map(|key| tree.name_of(key).map(str::to_owned)).collect()
    };

    let tab = Rc::new(RefCell::new("recent".to_owned()));
    let held = Rc::clone(&tab);
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = held.borrow().clone();
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).tabs(DocumentTabs::Presets).tab(Bind::bound(&mut bound)).show(ui);
        *held.borrow_mut() = bound;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let names = tab_names(&fixture);
    let categories = PresetCategory::standard();
    assert_eq!(names.len(), categories.len(), "one tab per category and no others: {names:?}");
    assert!(names.iter().any(|name| name.starts_with("Photo")), "the strip names the categories: {names:?}");
    assert!(!names.iter().any(|name| name.starts_with("Recent") || name.starts_with("Saved")), "no Recent or Saved tab: {names:?}");
    assert_eq!(*tab.borrow(), categories[0].id, "the dialog opens on the first category and refuses the bound Recent");
    assert!(fixture.by_label("Save Document Preset").is_none(), "no Save Document Preset without a Saved tab");

    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).categories(Vec::new()).tabs(DocumentTabs::Presets).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let names = tab_names(&fixture);
    assert_eq!(names.len(), 1, "one tab without categories: {names:?}");
    let card_names = |fixture: &Fixture| -> Vec<String> {
        let tree = fixture.tree();
        tree.with_role(Role::LIST_ITEM).into_iter().filter_map(|key| tree.name_of(key).filter(|name| !name.is_empty()).map(str::to_owned)).collect()
    };
    let defaults = card_names(&fixture);
    assert!(!defaults.is_empty(), "the one tab lists the default size cards");

    // A recent document of a default size and a clipboard image add no card and hide none.
    let mut options = DocumentOptions::default();
    let mut recents = vec![DocumentOptions::default()];
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options))
            .categories(Vec::new())
            .tabs(DocumentTabs::Presets)
            .clipboard(PixelSize::new(1200, 900))
            .recent(Bind::bound(&mut recents))
            .show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    assert_eq!(card_names(&fixture), defaults, "recent documents and the clipboard stay out of the one tab");
}

/// Settings made from a picture template: the template id, which also names its picture.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Templated {
    name: String,
    template: String,
}

impl DocumentSettings for Templated {
    type Preset = (&'static str, &'static str);
    type Setup = ();
    type Memory = ();

    fn name(&self) -> &str {
        &self.name
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
    }

    fn page(&self) -> (f64, f64) {
        (1.0, 1.0)
    }

    fn same_document(&self, other: &Self) -> bool {
        self.template == other.template
    }

    fn fits(&self) -> bool {
        true
    }

    fn open(&mut self, _setup: &(), untitled: &str) {
        if self.name.is_empty() {
            untitled.clone_into(&mut self.name);
        }
    }

    fn preset_card(&(id, name): &(&'static str, &'static str), _cx: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new(name.to_owned(), String::new(), Templated { name: String::new(), template: id.to_owned() }, CardSource::preset(None))
            .picture(id)
    }

    fn shows_card(&self, card: &Self) -> bool {
        self.template == card.template
    }

    fn recent_cards(_cx: &CardCx<'_, Self>) -> Vec<DocumentCard<Self>> {
        Vec::new()
    }

    fn saved_card(name: &str, saved: &Self, _cx: &CardCx<'_, Self>) -> DocumentCard<Self> {
        DocumentCard::new(name.to_owned(), String::new(), saved.clone(), CardSource::Recent)
    }

    fn apply_card(&mut self, card: &DocumentCard<Self>, _setup: &(), _memory: &mut ()) {
        self.template.clone_from(&card.settings.template);
    }

    fn details(_ui: &mut Ui, _values: &mut Self, _cx: &mut DetailsCx<'_, Self>) {}
}

/// A presets dialog opens with the card of the current template selected (`DocumentSettings::shows_card`), and picture
/// cards are square, as their pictures are.
#[trial]
fn the_current_template_card_is_selected_and_picture_cards_are_square() {
    use craft_ui::patterns::form_dialogs::{DocumentTabs, PresetCategory};
    use craft_ui::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
    use craft_ui::runtime::access::Role;

    let mut settings = Templated { name: String::new(), template: "wood".to_owned() };
    let source = FakeThumbSource::<String>::new().opaque(true);
    let mut fixture = Fixture::new(move |ui| {
        let thumbnails = Thumbnails::<String>::in_context(ui.ctx(), "shows-card-trial", ThumbnailOptions::new());
        let categories = vec![PresetCategory::new("all", "All", vec![("brick", "Brick wall"), ("wood", "Wood planks"), ("stone", "Stone")])];
        let _ = NewDocumentDialog::over(Bind::bound(&mut settings))
            .categories(categories)
            .tabs(DocumentTabs::Presets)
            .thumbnails(&thumbnails, &source, |id: &str| id.to_owned())
            .show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let tree = fixture.tree();
    let cards: Vec<_> = tree.with_role(Role::LIST_ITEM).into_iter().filter(|key| tree.name_of(*key).is_some_and(|name| !name.is_empty())).collect();
    assert_eq!(cards.len(), 3, "the tab lists the three templates");
    let selected: Vec<_> = cards.iter().filter(|key| tree.selected_of(**key) == Some(true)).filter_map(|key| tree.name_of(*key)).collect();
    assert_eq!(selected.len(), 1, "one card is selected: {selected:?}");
    assert!(selected[0].starts_with("Wood planks"), "the current template's card is the selected one: {selected:?}");
    let card = cards.first().and_then(|key| tree.bounds_of(*key)).expect("a card's bounds");
    assert!(card.height() > card.width() * 0.8, "a picture card is about square, not a wide page card: {card:?}");
}
