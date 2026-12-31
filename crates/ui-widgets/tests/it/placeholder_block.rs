//! `PlaceholderBlock`: it takes the room of what it stands for, fades down a list, stands still, and is silent for a
//! screen reader unless labelled.

use craft_behavior::MotionMode;
use craft_i18n::Direction;
use craft_theme::{ColorToken, Contrast, Mode, Rgba, ThemeId, builtins};
use craft_ui::buttons::Button;
use craft_ui::contract::{Pad, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::{Picture, PictureSize, PlaceholderBlock, PlaceholderSize, Text};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::{ThumbAspect, ThumbSize};
use craft_ui::runtime::env::RootEnv;
use craft_ui::style::{SurfaceKind, TypeRole};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Shape, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// The filled rects in `shapes`: each rect and its fill's opacity.
fn blocks(shapes: &[Shape]) -> Vec<(Rect, u8)> {
    let mut out = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Vec(nested) => out.extend(blocks(nested)),
            Shape::Rect(rect) if rect.fill.a() > 0 => out.push((rect.rect, rect.fill.a())),
            _ => {}
        }
    }
    out
}

/// A fixture showing `scene` in a stack `width` points wide.
fn stack(width: f32, scene: impl Fn(&mut egui::Ui) + 'static) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill_width().show(ui, |ui, _| scene(ui));
    });
    fixture.room(Vec2::new(width, 400.0)).settle();
    fixture
}

/// A block stands in the room of the text line or the control it is a placeholder for, so nothing moves when the
/// content arrives, and paints inside that room.
#[trial]
fn a_block_takes_the_height_of_what_it_stands_for() {
    let rects = Rc::new(Cell::new([Rect::NOTHING; 4]));
    let seen = Rc::clone(&rects);
    let mut fixture = stack(300.0, move |ui| {
        let line = PlaceholderBlock::new(PlaceholderSize::Line(TypeRole::Body)).show(ui).rect;
        let text = Text::new("Text").show(ui).rect;
        let control = PlaceholderBlock::new(PlaceholderSize::Control).id_salt("control").show(ui).rect;
        let button = Button::new("Button").show(ui).rect;
        seen.set([line, text, control, button]);
    });
    let [line, text, control, button] = rects.get();
    assert!(line.is_positive() && (line.height() - text.height()).abs() < 1.0, "the line {line:?} is as high as the text {text:?}");
    assert!((control.height() - button.height()).abs() < 1.0, "the control {control:?} is as high as the button {button:?}");
    let painted = blocks(&fixture.frame_shapes());
    for room in [line, control] {
        assert!(painted.iter().any(|(block, _)| room.expand(0.5).contains_rect(*block)), "a block is painted in {room:?}: {painted:?}");
    }
}

/// The block a control's placeholder of `share` paints in a stack 300 points wide, if any.
fn share_of_room(share: f32, direction: Direction) -> Option<Rect> {
    let mut fixture = stack(300.0, move |ui| {
        PlaceholderBlock::new(PlaceholderSize::Control).width(share).show(ui);
    });
    fixture.direction(direction).settle();
    blocks(&fixture.frame_shapes()).first().map(|(rect, _)| *rect)
}

/// The width is a share of the room from the reading start; a share outside 0 to 1 or one that is no number stays in
/// the room.
#[trial]
fn a_blocks_width_is_a_share_of_its_room() {
    let whole = share_of_room(1.0, Direction::Ltr).expect("a whole block shows");
    let half = share_of_room(0.5, Direction::Ltr).expect("half a block shows");
    assert!((half.width() * 2.0 - whole.width()).abs() <= 1.0, "half the room: {half:?} of {whole:?}");
    assert_eq!(half.left(), whole.left(), "it starts at the left in a left-to-right layout");
    let mirrored = share_of_room(0.5, Direction::Rtl).expect("half a block shows");
    assert_eq!(mirrored.right(), whole.right(), "it starts at the right in a right-to-left layout");
    assert_eq!(share_of_room(4.0, Direction::Ltr), Some(whole), "too large a share takes the room");
    assert_eq!(share_of_room(f32::NAN, Direction::Ltr), Some(whole), "a share that is no number takes the room");
    assert_eq!(share_of_room(-1.0, Direction::Ltr), None, "a negative share shows nothing");
}

/// In a row, wide or narrow, a thumbnail's block takes the square its picture will, and the line beside it takes the
/// rest of the row.
#[trial]
fn a_thumbnail_block_is_as_large_as_its_picture_and_the_line_beside_it_takes_the_rest() {
    for width in [120.0, 500.0] {
        let rects = Rc::new(Cell::new([Rect::NOTHING; 4]));
        let seen = Rc::clone(&rects);
        let _fixture = stack(width, move |ui| {
            let picture = Picture::painter("Poster", ThumbAspect::SQUARE, |_, _| {}).extent(PictureSize::Thumb(ThumbSize::Medium)).show(ui).rect;
            let mut blocks = [Rect::NOTHING; 2];
            let row = Row::new().fill_width().show(ui, |ui, _| {
                let thumb = PlaceholderBlock::new(PlaceholderSize::Thumb(ThumbSize::Medium)).show(ui).rect;
                blocks = [thumb, PlaceholderBlock::new(PlaceholderSize::Line(TypeRole::Body)).id_salt("line").show(ui).rect];
            });
            seen.set([picture, blocks[0], blocks[1], row.output.rect]);
        });
        let [picture, thumb, line, row] = rects.get();
        assert!(picture.is_positive() && (thumb.size() - picture.size()).length() < 1.0, "{width}: {thumb:?} is as large as {picture:?}");
        assert!(line.is_positive() && line.left() >= thumb.right(), "{width}: the line {line:?} comes after the block {thumb:?}");
        assert!((line.right() - row.right()).abs() <= 1.0, "{width}: the line {line:?} reaches the end of the row {row:?}");
    }
}

/// Down a list each block is fainter than the one above it and the last still shows; an item past the list shows
/// nothing.
#[trial]
fn blocks_fade_down_a_list() {
    let mut fixture = stack(300.0, |ui| {
        for at in 0..4 {
            PlaceholderBlock::new(PlaceholderSize::Control).nth(at, 3).id_salt(at).show(ui);
        }
    });
    let mut shown = blocks(&fixture.frame_shapes());
    shown.sort_by(|(a, _), (b, _)| a.top().total_cmp(&b.top()));
    let alphas: Vec<u8> = shown.iter().map(|(_, alpha)| *alpha).collect();
    assert_eq!(alphas.len(), 3, "the item past the list paints nothing: {shown:?}");
    assert!(alphas[0] > alphas[1] && alphas[1] > alphas[2] && alphas[2] > 0, "each is fainter than the one above: {alphas:?}");
}

/// The opacity of each edge in `shapes`, from the top down.
fn edge_alphas(shapes: &[Shape]) -> Vec<u8> {
    let mut edges: Vec<(f32, u8)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some((rect.rect.top(), rect.stroke.color.a())),
            _ => None,
        })
        .collect();
    edges.sort_by(|(a, _), (b, _)| a.total_cmp(b));
    edges.into_iter().map(|(_, alpha)| alpha).collect()
}

/// In high contrast the fills fade down a list and every edge stays as strong as a block's that does not fade, down to
/// the last item of a long list. An item past the list has no edge.
#[trial]
fn faded_blocks_keep_their_whole_edge_in_high_contrast() {
    for mode in [Mode::Light, Mode::Dark] {
        let mut fixture = stack(300.0, |ui| {
            for at in [0, 50, 99, 100] {
                PlaceholderBlock::new(PlaceholderSize::Control).nth(at, 100).id_salt(at).show(ui);
            }
        });
        fixture.theme(mode, Contrast::High).settle();
        let shapes = fixture.frame_shapes();
        let edges = edge_alphas(&shapes);
        assert_eq!(edges, [u8::MAX; 3], "{mode:?}: each item of the list has its whole edge, and the one past it none");
        let mut fills = blocks(&shapes);
        fills.sort_by(|(a, _), (b, _)| a.top().total_cmp(&b.top()));
        let fills: Vec<u8> = fills.iter().map(|(_, alpha)| *alpha).collect();
        assert!(fills.len() == 3 && fills[0] > fills[1] && fills[1] > fills[2], "{mode:?}: the fills still fade: {fills:?}");
    }
}

/// Whether a block on `ground` has an edge in a root of `root`.
fn has_edge(root: RootEnv, ground: SurfaceKind, mode: Mode, contrast: Contrast) -> bool {
    block_has_edge(|| PlaceholderBlock::new(PlaceholderSize::Control), root, ground, mode, contrast)
}

/// Whether the block `block` makes has an edge on `ground` in a root of `root`.
fn block_has_edge(block: impl Fn() -> PlaceholderBlock + 'static, root: RootEnv, ground: SurfaceKind, mode: Mode, contrast: Contrast) -> bool {
    let place = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&place);
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().surface(ground).pad(Pad::Control).fill_width().show(ui, |ui, _| {
            seen.set(block().show(ui).rect);
        });
    });
    fixture.root(root).theme(mode, contrast).settle();
    let edge = |shape: &Shape| matches!(shape, Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && place.get().expand(0.5).contains_rect(rect.rect));
    fixture.frame_shapes().iter().any(edge)
}

/// A block has an edge in high contrast, and none at the standard contrast where its fill stands out from the panel.
#[trial]
fn a_block_has_an_edge_in_high_contrast_only() {
    for mode in [Mode::Light, Mode::Dark] {
        assert!(!has_edge(RootEnv::new(), SurfaceKind::Panel, mode, Contrast::Standard), "{mode:?}: the fill shows the block");
        assert!(has_edge(RootEnv::new(), SurfaceKind::Panel, mode, Contrast::High), "{mode:?}: the edge shows the block");
    }
}

/// On a panel or a well of its own color, a block has an edge at the standard contrast too, and none on the other one.
#[trial]
fn a_block_on_a_surface_of_its_color_has_an_edge() {
    let grounds = [(SurfaceKind::Panel, ColorToken::SurfacePanel), (SurfaceKind::Well, ColorToken::SurfaceSunken)];
    for (_, same) in grounds {
        let mut theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.graphite").expect("a built-in theme").clone();
        theme.id = ThemeId::parse("test.flat-controls").expect("a theme id");
        for (_, token) in grounds {
            theme.pins.light.colors.insert(token, Rgba::rgb(0xff, 0xff, 0xff));
        }
        for token in [same, ColorToken::SurfaceControl] {
            theme.pins.light.colors.insert(token, Rgba::rgb(0xe8, 0xe8, 0xe8));
        }
        let theme = Arc::new(theme);
        for (ground, token) in grounds {
            let root = RootEnv::new().library_theme(Arc::clone(&theme));
            assert_eq!(has_edge(root, ground, Mode::Light, Contrast::Standard), token == same, "{ground:?} with {same:?} in the block's color");
        }
    }
}

/// A block looks the same as time passes and asks for no further frame, with full and with reduced motion.
#[trial]
fn a_block_stands_still() {
    for motion in [MotionMode::Full, MotionMode::Reduced] {
        let mut fixture = Fixture::new(|ui| {
            PlaceholderBlock::new(PlaceholderSize::Control).show(ui);
        });
        fixture.motion(motion).settle();
        let before = blocks(&fixture.frame_shapes());
        assert!(!fixture.next_frame_asked(), "{motion:?}: the block asks for a frame");
        fixture.advance(0.4);
        assert_eq!(blocks(&fixture.frame_shapes()), before, "{motion:?}: the block changed");
        assert!(!before.is_empty(), "{motion:?}: the block shows");
    }
}

/// An edgeless block has no edge at the standard contrast, also where the panel, the controls and the hover fill are one
/// color, and has one in high contrast.
#[trial]
fn an_edgeless_block_has_an_edge_in_high_contrast_only() {
    let mut theme = builtins().iter().find(|theme| theme.id.as_str() == "craft.graphite").expect("a built-in theme").clone();
    theme.id = ThemeId::parse("test.one-fill").expect("a theme id");
    for token in [ColorToken::SurfacePanel, ColorToken::SurfaceControl, ColorToken::StateHover] {
        theme.pins.light.colors.insert(token, Rgba::rgb(0xe8, 0xe8, 0xe8));
    }
    let theme = Arc::new(theme);
    let edge = |root: RootEnv, contrast: Contrast, edgeless: bool| {
        let block = move || {
            let block = PlaceholderBlock::new(PlaceholderSize::Control);
            if edgeless { block.edgeless() } else { block }
        };
        block_has_edge(block, root, SurfaceKind::Panel, Mode::Light, contrast)
    };
    let one_fill = || RootEnv::new().library_theme(Arc::clone(&theme));
    assert!(edge(one_fill(), Contrast::Standard, false), "a plain block shows by its edge there");
    assert!(!edge(one_fill(), Contrast::Standard, true));
    assert!(edge(RootEnv::new(), Contrast::High, true));
}

/// A block without a label is no element for a screen reader; a labelled one is found under its label.
#[trial]
fn only_a_labelled_block_is_read() {
    let mut fixture = Fixture::new(|ui| {
        PlaceholderBlock::new(PlaceholderSize::Control).show(ui);
        PlaceholderBlock::new(PlaceholderSize::Control).label("Loading fonts").id_salt("labelled").show(ui);
    });
    fixture.settle();
    assert_eq!(fixture.by_role(craft_ui::contract::Role::PROGRESS_INDICATOR).len(), 1, "one block is read");
    assert!(fixture.by_label("Loading fonts").is_some(), "the labelled block is read under its label");
}
