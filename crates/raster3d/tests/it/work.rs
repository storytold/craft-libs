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
    assert_eq!(try_render(&s, &limits(|l| l.max_work = u64::MAX)).unwrap().color[0], FAR);
    assert!(matches!(
        try_render(&s, &limits(|l| l.max_work = setup)),
        Err(RenderError::TooMuchWork { limit, needed }) if limit == setup && needed == setup + 1
    ));
    // The search makes the same number of tests in each band. A limit that holds one band's tests
    // but not both is passed only by the bands together.
    let band = discarding_scene(4, 16);
    // The search tests at most each of the band's 64 pixels once for each of the four triangles.
    let per_band = (1..=4 * 64)
        .find(|&n| match try_render(&band, &limits(|l| l.max_work = 4 * (4 * 16 + 1) + n)) {
            Ok(_) => true,
            Err(RenderError::TooMuchWork { .. }) => false,
            Err(e) => panic!("unexpected render error: {e}"),
        })
        .unwrap();
    let limit = setup + per_band;
    assert!(matches!(
        try_render(&s, &limits(|l| l.max_work = limit)),
        Err(RenderError::TooMuchWork { limit: l, needed }) if l == limit && needed == limit + 1
    ));
    assert!(try_render(&s, &limits(|l| l.max_work = setup + 2 * per_band)).is_ok());
}
