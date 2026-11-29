//! The Blend If ramps, painted through the hosted Layer Style dialog and switched through its channel picker.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{BlendIf, BlendIfRange, LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape, vec2};

fn rig(names: &[&str], colors: Vec<Color32>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let names = names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
    let first = usize::from(names.len() == 1);
    let mut style = LayerStyle::default();
    style.blending.blend_if = (first..=names.len()).map(|channel| BlendIf { channel, ..BlendIf::default() }).collect();
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Blending;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, names).blend_if_colors(colors));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).settle();
    (fixture, host)
}

fn select(fixture: &mut Fixture, label: &str) {
    let picker = fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Blend If:"))
        .expect("the Blend If picker");
    fixture.click(&picker).settle();
    let option = [Role::LIST_BOX_OPTION, Role::MENU_ITEM, Role::MENU_ITEM_RADIO, Role::LIST_ITEM]
        .into_iter()
        .flat_map(|role| fixture.by_role(role))
        .find(|target| fixture.tree().name_of(target.node) == Some(label))
        .unwrap_or_else(|| panic!("Blend If option {label}"));
    fixture.click(&option).settle();
}

fn read_ramps(shape: &Shape, colors: &mut Vec<Color32>) {
    match shape {
        Shape::Mesh(mesh) => {
            let bounds = mesh.calc_bounds();
            if bounds.width() <= bounds.height() {
                return;
            }
            let left = mesh.vertices.iter().find(|vertex| vertex.pos.x == bounds.left()).map(|vertex| vertex.color);
            let right = mesh.vertices.iter().find(|vertex| vertex.pos.x == bounds.right()).map(|vertex| vertex.color);
            if left == Some(Color32::BLACK)
                && let Some(right) = right.filter(|color| *color != Color32::BLACK)
            {
                colors.push(right);
            }
        }
        Shape::Vec(shapes) => {
            for shape in shapes {
                read_ramps(shape, colors);
            }
        }
        _ => {}
    }
}

fn assert_ramps(fixture: &mut Fixture, expected: Color32) {
    let mut colors = Vec::new();
    for shape in &fixture.frame_shapes() {
        read_ramps(shape, &mut colors);
    }
    assert_eq!(colors, [expected, expected], "both ramps start at black and end at the selected channel's colour");
}

#[trial]
fn both_blend_if_ramps_follow_the_selected_rgb_channel() {
    let channels = [("Red", Color32::RED), ("Green", Color32::GREEN), ("Blue", Color32::BLUE), ("Gray", Color32::WHITE)];
    let (mut fixture, host) = rig(&["Red", "Green", "Blue"], vec![Color32::WHITE, Color32::RED, Color32::GREEN, Color32::BLUE]);
    assert_ramps(&mut fixture, Color32::WHITE);
    let ranges = || host.borrow().get::<HostedLayerStyle>().expect("the style dialog").draft().style.blending.blend_if.clone();
    let before = ranges();
    for (name, color) in channels {
        select(&mut fixture, name);
        assert_ramps(&mut fixture, color);
        assert_eq!(ranges(), before, "selecting a channel only changes the view");
    }

    select(&mut fixture, "Red");
    let handle = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node).is_some_and(|name| name.contains("Black low") && name.contains("This Layer")))
        .expect("the black handle of This Layer");
    fixture.drag(&handle, vec2(28.0, 0.0)).settle();
    let after = ranges();
    assert_ne!(after[1].this_layer, BlendIfRange::FULL, "dragging still changes the red range");
    assert_eq!(after[1].underlying, before[1].underlying);
    assert_eq!([after[0], after[2], after[3]], [before[0], before[2], before[3]]);
    assert_ramps(&mut fixture, Color32::RED);
}

#[trial]
fn blend_if_ramps_without_host_colours_stay_black_to_white() {
    for names in [&["C", "M", "Y", "K"][..], &["L", "a", "b"], &["Gray"], &["Red", "Green", "Blue"]] {
        let (mut fixture, _) = rig(names, Vec::new());
        assert_ramps(&mut fixture, Color32::WHITE);
        if names.len() > 1 {
            for &name in names {
                select(&mut fixture, name);
                assert_ramps(&mut fixture, Color32::WHITE);
            }
        }
    }
}
