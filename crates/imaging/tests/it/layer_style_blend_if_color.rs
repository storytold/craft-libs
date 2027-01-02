//! The Blend If ramps of a hosted Layer Style dialog: both bars ramp from black to the colour the host gives the
//! entry picked in the "Blend If:" list, and to white for an entry without one (storytold/photocraft#14860).

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{BlendIf, BlendIfRange, LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::emath::GuiRounding;
use egui::{Color32, Shape, TextureId, Vec2};

/// The room the dialog is shown in: tall enough for the whole Blending Options page.
const ROOM: Vec2 = Vec2::new(1400.0, 1400.0);

/// The ramp ends an RGB host gives: Gray, Red, Green, Blue.
fn rgb_ends() -> Vec<Srgba> {
    vec![Srgba::rgb(1.0, 1.0, 1.0), Srgba::rgb(1.0, 0.0, 0.0), Srgba::rgb(0.0, 1.0, 0.0), Srgba::rgb(0.0, 0.0, 1.0)]
}

/// A hosted dialog on the Blending Options page of a document with `channels`, its Blend If entries as the host
/// makes them (Gray and one per channel; a one-channel document has its channel alone), and `ends` as the ramp ends.
fn rig(channels: &[&str], ends: Vec<Srgba>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let channels: Vec<String> = channels.iter().map(|channel| (*channel).to_owned()).collect();
    let entries = if channels.len() == 1 { 1 } else { channels.len() + 1 };
    let mut style = LayerStyle::default();
    style.blending.blend_if = (0..entries).map(|channel| BlendIf { channel, ..BlendIf::default() }).collect();
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Blending;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, channels).blend_if_ramp_ends(ends));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(ROOM).settle();
    (fixture, host)
}

/// The Blend If entries of the open dialog's draft.
fn entries(host: &Rc<RefCell<DialogHost>>) -> Vec<BlendIf> {
    host.borrow().get::<HostedLayerStyle>().map(|dialog| dialog.draft().style.blending.blend_if.clone()).expect("the dialog is open")
}

/// The one node of `role` named `label`.
fn named(fixture: &Fixture, role: Role, label: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label))
}

/// Picks `entry` in the "Blend If:" list, the way a user does: open the list, click the entry.
fn pick(fixture: &mut Fixture, entry: &str) {
    let list = named(fixture, Role::COMBO_BOX, "Blend If:").expect("the Blend If list");
    fixture.click(&list).settle();
    let option = named(fixture, Role::LIST_BOX_OPTION, entry).unwrap_or_else(|| panic!("the Blend If entry {entry}"));
    fixture.click(&option).settle();
}

/// The far end colour of every ramp painted this frame: a plain colour mesh, much wider than tall, that is black at
/// its left edge. The Blend If bars are the dialog's only such meshes.
fn ramp_ends(fixture: &mut Fixture) -> Vec<Color32> {
    let mut ends = Vec::new();
    for shape in fixture.frame_shapes() {
        let Shape::Mesh(mesh) = shape else { continue };
        if mesh.texture_id != TextureId::default() || mesh.vertices.is_empty() {
            continue;
        }
        let bounds = mesh.calc_bounds();
        if bounds.width() < 4.0 * bounds.height() {
            continue;
        }
        if !mesh.vertices.iter().filter(|vertex| vertex.pos.x <= bounds.left()).all(|vertex| vertex.color == Color32::BLACK) {
            continue;
        }
        if let Some(right) = mesh.vertices.iter().find(|vertex| vertex.pos.x >= bounds.right()).map(|vertex| vertex.color) {
            ends.push(right);
        }
    }
    ends
}

/// Both bars (This Layer and Underlying Layer) ramp from black to `end`.
fn assert_ramps_to(fixture: &mut Fixture, end: Color32, shown: &str) {
    assert_eq!(ramp_ends(fixture), [end, end], "with {shown} picked, both Blend If bars ramp from black to {end:?}");
}

/// Both Blend If bars name the layer visibly above their handles, not only in the accessibility tree.
#[trial]
fn blend_if_layer_names_are_painted_above_their_own_handles() {
    let (mut fixture, _) = rig(&["Red", "Green", "Blue"], rgb_ends());
    let scale = fixture.ctx().pixels_per_point();
    let shapes = fixture.frame_clipped_shapes();
    for label in ["This Layer", "Underlying Layer"] {
        let shown = named(&fixture, Role::LABEL, label).expect("the visible layer label");
        let (clip, painted) = shapes
            .iter()
            .find_map(|(clip, shape)| match shape {
                Shape::Text(text) if text.galley.text() == label => Some((*clip, text.visual_bounding_rect())),
                _ => None,
            })
            .expect("the layer name is painted");
        // The renderer rounds clip edges to physical pixels, as it does the text position.
        assert!(
            clip.round_to_pixels(scale).contains_rect(painted.round_to_pixels(scale)),
            "the whole layer name is visible within its paint clip: {label}, {painted:?}, {clip:?}"
        );
        let handle = fixture
            .by_role(Role::SLIDER)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node).is_some_and(|text| text.contains("Black low") && text.contains(label)))
            .expect("the bar's black handle");
        assert!(shown.rect.contains(painted.center()), "the paint matches the accessible label");
        assert!(painted.bottom() <= handle.rect.top(), "the label heads its own layer bar");
    }
}

/// Done when: in RGB, Red, Green and Blue ramp both bars to pure red, green and blue; Gray stays black to white; the
/// pick changes no range.
#[trial]
fn rgb_blend_if_ramps_end_at_the_picked_channels_colour() {
    let (mut fixture, host) = rig(&["Red", "Green", "Blue"], rgb_ends());
    let before = entries(&host);
    assert_ramps_to(&mut fixture, Color32::from_rgb(255, 255, 255), "Gray");
    let picks = [
        ("Red", Color32::from_rgb(255, 0, 0)),
        ("Green", Color32::from_rgb(0, 255, 0)),
        ("Blue", Color32::from_rgb(0, 0, 255)),
        ("Gray", Color32::from_rgb(255, 255, 255)),
    ];
    for (entry, end) in picks {
        pick(&mut fixture, entry);
        assert_ramps_to(&mut fixture, end, entry);
        assert_eq!(entries(&host), before, "picking {entry} changes the view, not the ranges");
    }
}

/// Done when: handles and dragging are unchanged. A drag on Red's This Layer bar edits Red's This Layer range alone,
/// and the bars keep Red's ramp.
#[trial]
fn dragging_a_handle_on_a_coloured_ramp_edits_only_that_entry() {
    let (mut fixture, host) = rig(&["Red", "Green", "Blue"], rgb_ends());
    pick(&mut fixture, "Red");
    let before = entries(&host);
    // The row words the halves of a split pair around the bar's handle names, so the name holds them, not equals them.
    let handle = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node).is_some_and(|text| text.contains("Black low") && text.contains("This Layer")))
        .expect("the black low handle of This Layer");
    fixture.drag(&handle, Vec2::new(40.0, 0.0)).settle();
    let after = entries(&host);
    assert_ne!(after[1].this_layer, BlendIfRange::FULL, "the drag moved Red's black handles");
    assert_eq!(after[1].underlying, before[1].underlying, "Red's Underlying Layer range is untouched");
    assert_eq!([after[0], after[2], after[3]], [before[0], before[2], before[3]], "the other entries are untouched");
    assert_ramps_to(&mut fixture, Color32::from_rgb(255, 0, 0), "Red after the drag");
}

/// Done when: CMYK, Lab and Grayscale documents keep the black to white ramp for every entry. A host that gives no
/// colours (or none for an entry) gets white.
#[trial]
fn blend_if_ramps_without_a_host_colour_stay_black_to_white() {
    let white = Color32::from_rgb(255, 255, 255);
    for channels in [&["Cyan", "Magenta", "Yellow", "Black"][..], &["Lightness", "a", "b"], &["Gray"]] {
        let (mut fixture, _) = rig(channels, Vec::new());
        assert_ramps_to(&mut fixture, white, "the first entry");
        if channels.len() > 1 {
            for &channel in channels {
                pick(&mut fixture, channel);
                assert_ramps_to(&mut fixture, white, channel);
            }
        }
    }
    // Ends for Gray and Red only: Green and Blue have none.
    let (mut fixture, _) = rig(&["Red", "Green", "Blue"], rgb_ends()[..2].to_vec());
    for channel in ["Green", "Blue"] {
        pick(&mut fixture, channel);
        assert_ramps_to(&mut fixture, white, channel);
    }
}
