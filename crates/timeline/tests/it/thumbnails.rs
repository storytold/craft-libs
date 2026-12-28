//! Where a clip's thumbnails go: the head, head and tail, or continuous tiles, and their frames while a zoom eases.

use craft_timeline::Tick;
use craft_timeline::ui::{ThumbnailMode, eased_thumbnail_tiles, thumbnail_tiles};
use craft_ui::testing::trial;

const SECOND: i64 = 254_016_000_000;
const FRAME: Tick = Tick(SECOND / 25);

fn seconds(s: i64) -> Tick {
    Tick(s * SECOND)
}

// While a zoom eases, the continuous tiles keep the frames they showed at the settled width and stretch with the
// clip; with nothing eased they are the plain tiles.
#[trial]
fn continuous_tiles_keep_their_frames_while_a_zoom_eases() {
    // a 10 s clip 1000 pt wide before the zoom, the panel showing x 0..800
    let duration = seconds(10);
    let before = thumbnail_tiles(ThumbnailMode::Continuous, 0.0, 1000.0, 80.0, (0.0, 800.0), duration, FRAME);
    // halfway through zooming in: the clip is 2000 pt wide
    let eased = eased_thumbnail_tiles(ThumbnailMode::Continuous, (0.0, 2000.0), 80.0, (0.0, 800.0), duration, FRAME, 1000.0);
    assert!(!eased.is_empty());

    // each eased tile shows a frame the settled layout showed, wider than a plain tile, and the tiles abut
    for (x, width, time) in &eased {
        assert!(before.iter().any(|(_, t)| t == time), "frame {time:?} was not shown before the zoom");
        assert!(*width > 80.0);
        assert!(*x < 800.0 && x + width > 0.0, "a tile outside the panel");
    }
    for pair in eased.windows(2) {
        assert!((pair[0].0 + pair[0].1 - pair[1].0).abs() < 0.01, "tiles leave a gap or overlap: {pair:?}");
        assert!(pair[0].2 < pair[1].2);
    }
    // fewer frames cover the panel than a fresh layout at the new width would ask for
    let fresh = thumbnail_tiles(ThumbnailMode::Continuous, 0.0, 2000.0, 80.0, (0.0, 800.0), duration, FRAME);
    assert!(eased.len() < fresh.len());

    // settled at the clip's own width: the plain tiles
    let settled = eased_thumbnail_tiles(ThumbnailMode::Continuous, (0.0, 2000.0), 80.0, (0.0, 800.0), duration, FRAME, 2000.0);
    let plain: Vec<(f32, f32, Tick)> = fresh.iter().map(|&(x, t)| (x, 80.0, t)).collect();
    assert_eq!(settled, plain);

    // head frames do not depend on the zoom
    let head = eased_thumbnail_tiles(ThumbnailMode::Head, (0.0, 2000.0), 80.0, (0.0, 800.0), duration, FRAME, 1000.0);
    assert_eq!(head, [(0.0, 80.0, Tick::ZERO)]);

    // a broken settled width eases nothing
    for broken in [0.0, -10.0, f32::NAN, f32::INFINITY] {
        let tiles = eased_thumbnail_tiles(ThumbnailMode::Continuous, (0.0, 2000.0), 80.0, (0.0, 800.0), duration, FRAME, broken);
        assert_eq!(tiles, plain, "settled width {broken}");
    }
}

// Continuous tiles cover the visible part of the clip on a grid anchored at its head, so a scroll keeps the frames
// of the tiles still shown, and they stay inside the clip and bounded in number.
#[trial]
fn continuous_tiles_cover_the_visible_part_and_keep_frames_on_scroll() {
    let duration = seconds(10);
    // a 10 s clip 1000 pt wide, 80 pt tiles, the panel showing x 250..650
    let tiles = thumbnail_tiles(ThumbnailMode::Continuous, 0.0, 1000.0, 80.0, (250.0, 650.0), duration, FRAME);
    let first = tiles.first().expect("tiles");
    let last = tiles.last().expect("tiles");
    assert!(first.0 <= 250.0 && first.0 + 80.0 > 250.0, "the first tile starts at or before the panel");
    assert!(last.0 < 650.0 && last.0 + 80.0 >= 650.0, "the last tile reaches the panel's end");
    for pair in tiles.windows(2) {
        assert!(pair[1].0 > pair[0].0 && pair[1].1 > pair[0].1, "tiles go left to right in clip time");
    }

    // scrolling 30 pt moves the tiles with the clip: the ones still shown keep their frames
    let scrolled = thumbnail_tiles(ThumbnailMode::Continuous, -30.0, 970.0, 80.0, (250.0, 650.0), duration, FRAME);
    assert!(!scrolled.is_empty());
    assert!(scrolled.iter().all(|(x, t)| tiles.iter().any(|(x0, t0)| *x0 - 30.0 == *x && t0 == t)));

    // the last tile never shows a time past the clip's last frame
    let all = thumbnail_tiles(ThumbnailMode::Continuous, 0.0, 1000.0, 80.0, (0.0, 2000.0), duration, FRAME);
    assert!(all.iter().all(|(x, t)| *x < 1000.0 && *t <= duration - FRAME));

    // a clip far zoomed in asks for a bounded number of frames
    let huge = thumbnail_tiles(ThumbnailMode::Continuous, -1.0e9, 1.0e9, 1.0, (-2.0e9, 2.0e9), duration, FRAME);
    assert!(!huge.is_empty() && huge.len() <= craft_timeline::ui::clips::MAX_THUMBNAIL_TILES);
}

// Head and tail need room for two tiles, else the head alone; off-screen, empty or broken sizes give no tiles.
#[trial]
fn head_and_tail_tiles_need_room_for_two_and_hostile_input_gives_none() {
    let duration = seconds(4);
    let head_and_tail = thumbnail_tiles(ThumbnailMode::HeadAndTail, 100.0, 500.0, 80.0, (0.0, 800.0), duration, FRAME);
    assert_eq!(head_and_tail.len(), 2);
    assert_eq!(head_and_tail[0], (100.0, Tick::ZERO));
    assert!(head_and_tail[1].0 + 80.0 <= 500.0 && head_and_tail[1].0 > head_and_tail[0].0 + 80.0 - 0.01);
    assert!(head_and_tail[1].1 > Tick::ZERO && head_and_tail[1].1 < duration, "the tail shows a frame inside the clip");

    // narrower than two tiles: the head only, as in Continuous narrower than one tile
    assert_eq!(thumbnail_tiles(ThumbnailMode::HeadAndTail, 100.0, 250.0, 80.0, (0.0, 800.0), duration, FRAME), [(100.0, Tick::ZERO)]);
    assert_eq!(thumbnail_tiles(ThumbnailMode::Continuous, 100.0, 150.0, 80.0, (0.0, 800.0), duration, FRAME), [(100.0, Tick::ZERO)]);
    assert!(thumbnail_tiles(ThumbnailMode::Off, 100.0, 500.0, 80.0, (0.0, 800.0), duration, FRAME).is_empty());

    // off screen or degenerate: nothing
    assert!(thumbnail_tiles(ThumbnailMode::Head, 900.0, 1300.0, 80.0, (0.0, 800.0), duration, FRAME).is_empty());
    for mode in [ThumbnailMode::Head, ThumbnailMode::HeadAndTail, ThumbnailMode::Continuous] {
        for (x0, x1, tile) in [
            (0.0, 400.0, f32::NAN),
            (0.0, 400.0, 0.0),
            (0.0, 0.0, 80.0),
            (400.0, 0.0, 80.0),
            (f32::NAN, 400.0, 80.0),
            (0.0, f32::INFINITY, 80.0),
            (f32::NEG_INFINITY, 400.0, 80.0),
        ] {
            assert!(thumbnail_tiles(mode, x0, x1, tile, (0.0, 800.0), duration, FRAME).is_empty(), "{mode:?} {x0} {x1} {tile}");
            assert!(eased_thumbnail_tiles(mode, (x0, x1), tile, (0.0, 800.0), duration, FRAME, 200.0).is_empty(), "{mode:?} {x0} {x1} {tile}");
        }
    }
}
