//! The work limit of the search under discarded pixels.

use craft_raster3d::{RenderError, Scene, try_render};

use crate::{limits, quad_scene};

const WHITE: [f32; 4] = [1.0; 4];
const FAR: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

/// Two screen-filling quads; the nearer one is a masked material whose alpha fails the cutoff, so
/// every pixel is discarded and the search for a surviving fragment visits the farther quad.
fn discarding_scene(w: u32, h: u32) -> Scene {
    let (fw, fh) = (w as f32, h as f32);
    let mut s = quad_scene(w, h, &[([0.0, 0.0, fw, fh], 100.0, FAR), ([0.0, 0.0, fw, fh], 50.0, WHITE)]);
    s.materials[1].alpha_mode = 1;
    s.materials[1].base[3] = 0.0;
    s
}

#[test]
fn the_work_count_of_the_search_under_discarded_pixels_does_not_depend_on_the_bands() {
    // Two bands of 16 rows; each band's first farther triangle makes 64 tests, so band 0 alone
    // passes the limit.
    let s = discarding_scene(4, 32);
    let setup = 4 * (4 * 32 + 1);
    assert!(matches!(
        try_render(&s, &limits(|l| l.max_work = setup)),
        Err(RenderError::TooMuchWork { limit, needed }) if limit == setup && needed == setup + 1
    ));
    // The search tests each pixel of a band three times: once for each farther triangle and once
    // for the nearer triangle that does not hold it. A limit that holds one band's tests but not
    // both is passed only by the bands together.
    let per_band = 3 * 4 * 16;
    let band = discarding_scene(4, 16);
    let band_setup = 4 * (4 * 16 + 1);
    assert!(try_render(&band, &limits(|l| l.max_work = band_setup + per_band)).is_ok());
    assert!(try_render(&band, &limits(|l| l.max_work = band_setup + per_band - 1)).is_err());
    let limit = setup + per_band;
    assert!(matches!(
        try_render(&s, &limits(|l| l.max_work = limit)),
        Err(RenderError::TooMuchWork { limit: l, needed }) if l == limit && needed == limit + 1
    ));
    assert!(try_render(&s, &limits(|l| l.max_work = setup + 2 * per_band)).is_ok());
}

#[test]
fn a_search_of_several_batches_counts_every_test_once() {
    // One band of 32 × 16 pixels: each farther triangle's bounding box holds 512 discarded pixels,
    // so its tests are charged in two full batches of 256. The search tests each pixel three times.
    let s = discarding_scene(32, 16);
    let setup = 4 * (32 * 16 + 1);
    let search = 3 * 32 * 16;
    let t = try_render(&s, &limits(|l| l.max_work = setup + search)).unwrap();
    assert!(t.color.iter().all(|&c| c == FAR));
    assert!(matches!(
        try_render(&s, &limits(|l| l.max_work = setup + search - 1)),
        Err(RenderError::TooMuchWork { limit, needed }) if limit == setup + search - 1 && needed == limit + 1
    ));
}
