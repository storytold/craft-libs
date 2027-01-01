//! `LayersPanel::row`: an app changes the default row of a layer.

use craft_layers::ui::experimental::LayerRowAt;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::options::LayersSettings;
use craft_layers::ui::panel::{LayersEvent, LayersPanel};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerRowKey, SubRow, SubRows};
use craft_ui::buttons::Button;
use craft_ui::contract::{MemoProps, MemoView, PlainData, Tracked, clicked};
use craft_ui::display::Text;
use craft_ui::list::ThumbSize;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Rect, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const PANEL: Vec2 = Vec2::new(420.0, 560.0);

/// A panel with a row hook still fits where the app wants a panel of a shorter life.
fn shorter<'short, 'long: 'short>(panel: LayersPanel<'long, FakeLayers>) -> LayersPanel<'short, FakeLayers> {
    panel
}

fn painted(fixture: &Fixture, text: &str) -> usize {
    fixture.texts().iter().filter(|run| run.text == text).count()
}

/// The hook gets every layer and sub-row with what its layer shows, may use what the app lends the panel, and its row
/// is the one shown.
#[trial]
fn the_apps_row_is_shown_for_layers_and_sub_rows() {
    let mut tree = FakeLayers::default();
    let styled = tree.add(None, LayerInfo::new("Styled", LayerKind::Pixel), false);
    let _ = tree.add(None, LayerInfo::new("Plain", LayerKind::Pixel), false);
    for layer in tree.layers.iter_mut().filter(|layer| layer.id == styled) {
        layer.info.has_effects = true;
        layer.effects = Some(SubRows::new(SubRow::new("Effects"), vec![SubRow::new("Glow")]));
        layer.effects_open = true;
    }
    let (tree, lent) = (Tracked::new(tree), String::from("Noted"));
    let mut fixture = Fixture::new(move |ui| {
        let note = |at: LayerRowAt<'_, '_, '_, u32>| match at.key {
            LayerRowKey::Layer(_) => at.info.name == "Styled",
            LayerRowKey::Effects(_, Some(0)) => at.info.name == "Styled",
            _ => false,
        };
        let lent = &lent;
        let panel = LayersPanel::new(&tree).row(move |at, row| if note(at) { row.detail(lent.clone()) } else { row });
        let _ = shorter(panel).show(ui);
    });
    fixture.room(PANEL).settle();
    assert_eq!(painted(&fixture, "Glow"), 1);
    assert_eq!(painted(&fixture, "Noted"), 2, "the layer and its first effect have the app's text, the other rows don't");
}

/// A component the app adds to a row takes its own clicks: the app hears them and the row is not selected.
#[trial]
fn a_click_on_the_apps_part_is_the_apps() {
    let mut tree = FakeLayers::default();
    let _ = tree.add(None, LayerInfo::new("Art", LayerKind::Pixel), false);
    let (tree, pressed, selected) = (Tracked::new(tree), Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let (heard, picks) = (Rc::clone(&pressed), Rc::clone(&selected));
    let mut fixture = Fixture::new(move |ui| {
        let heard = &heard;
        let out = LayersPanel::new(&tree)
            .row(|_, row| {
                row.trailing_field(Button::new("Star"), move |out| {
                    if clicked(&out) {
                        heard.set(heard.get() + 1);
                    }
                })
            })
            .show(ui);
        picks.set(picks.get() + out.events.iter().filter(|event| matches!(event, LayersEvent::Select(_))).count());
    });
    fixture.room(PANEL).settle();
    let star = fixture.by_label("Star").expect("the app's button has a node").rect.center();
    fixture.click_at(star).settle();
    assert_eq!((pressed.get(), selected.get()), (1, 0));
}

/// What the app's row hook reads besides the layers.
#[derive(Clone, Debug, Default, PlainData)]
struct Notes(Vec<u32>);

#[derive(MemoProps)]
struct Noted<'a> {
    tree: &'a Tracked<FakeLayers>,
    notes: &'a Tracked<Notes>,
}

/// A line of the app's own under some rows, in a memoized view that names what the hook reads.
fn show_noted(props: &mut Noted<'_>, ui: &mut Ui) {
    let notes = props.notes;
    let _ = LayersPanel::new(props.tree)
        .row(|at, row| if notes.0.contains(at.key.layer()) { row.below(Text::new("Approved"), |_| {}) } else { row })
        .show(ui);
}

/// In a memoized view a change of what the hook reads shows in the next frame. The rows it makes taller make room, and
/// a scrolled list keeps its first whole row in place.
#[trial]
fn a_row_an_app_makes_taller_moves_no_row_above_it() {
    for scrolled in [false, true] {
        let mut tree = FakeLayers::default();
        let ids: Vec<u32> = (1..=60).map(|n| tree.add(None, LayerInfo::new(format!("Layer {n}"), LayerKind::Pixel), false)).collect();
        let (tree, notes) = (Tracked::new(tree), Rc::new(RefCell::new(Tracked::new(Notes::default()))));
        let read = Rc::clone(&notes);
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("layers", Noted { tree: &tree, notes: &read.borrow() }, show_noted).show(ui);
        });
        fixture.room(PANEL).settle();
        let list_top = fixture.by_label("Layer 1").expect("the first row shows").rect.top();
        if scrolled {
            let over = fixture.by_label("Layer 3").expect("the third row shows").rect.center();
            fixture.frame(vec![pointer::moved(over), pointer::wheel(-600.0)]).settle();
        }
        let shown =
            |fixture: &Fixture| -> Vec<(usize, Rect)> { (1..=60).filter_map(|n| Some((n, fixture.by_label(&format!("Layer {n}"))?.rect))).collect() };
        let before = shown(&fixture);
        // Scrolled, the first row is cut by the list's top edge, and its rect with it: the one after it shows whole.
        let (first, held) = before[usize::from(scrolled)];
        assert_eq!((held.top() > list_top + 0.5, first > 1), (scrolled, scrolled), "{before:?}");
        *notes.borrow_mut() = Tracked::new(Notes(ids));
        fixture.settle();
        let now = shown(&fixture);
        let at = |n: usize| now.iter().find(|(shown, _)| *shown == n).expect("the row still shows").1;
        assert!((at(first).top() - held.top()).abs() < 1.0, "scrolled {scrolled}: Layer {first} stays in place: {held:?}, then {:?}", at(first));
        assert!(at(first).height() > held.height() + 4.0, "and is taller");
        assert!(at(first + 1).top() >= at(first).bottom() - 1.0, "the next row makes room");
    }
}

/// An app that wants no kind icons takes them off the rows, and the names close up.
#[trial]
fn the_apps_row_can_drop_the_kind_icon() {
    let starts = |drop: bool| {
        let mut tree = FakeLayers::default();
        let group = tree.add(None, LayerInfo::new("Group", LayerKind::Group), true);
        let _ = tree.add(Some(group), LayerInfo::new("Shape", LayerKind::Shape), false);
        let (tree, mut settings) = (Tracked::new(tree), LayersSettings::default());
        settings.options.thumbnail_size = ThumbSize::None;
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).settings(&settings).row(|_, row| if drop { row.no_icon() } else { row }).show(ui);
        });
        fixture.room(PANEL).settle();
        ["Group", "Shape"].map(|text| fixture.texts().iter().find(|run| run.text == text).expect("the name is painted").rect.left())
    };
    let (with, without) = (starts(false), starts(true));
    assert!(without[0] < with[0] && without[1] < with[1], "{without:?} {with:?}");
}
