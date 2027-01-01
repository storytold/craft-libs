//! The box skyline. Moved with it from VectorCraft's Nest Shapes tests.

use craft_nest::Skyline;

#[test]
fn the_skyline_fills_and_merges_spans() {
    let mut sky = Skyline::new(100.0, f64::INFINITY);
    sky.place(0.0, 0.0, 30.0, 10.0);
    sky.place(30.0, 0.0, 30.0, 10.0);
    assert_eq!(sky.spans().len(), 2, "two spans at the same depth are one: {:?}", sky.spans());
    assert_eq!(sky.find(50.0, 5.0), Some((0.0, 10.0)), "50 wide does not fit in the 40 left at the top");
    assert_eq!(sky.find(40.0, 5.0), Some((60.0, 0.0)));
}

/// [`Skyline::find`] as a search of every span and every span under the box.
fn find_by_search(sky: &Skyline, w: f64, h: f64) -> Option<(f64, f64)> {
    let spans = sky.spans();
    let mut best: Option<(f64, f64)> = None;
    for (i, s) in spans.iter().enumerate() {
        if s.x + w > sky.width() + 1e-9 {
            break;
        }
        let y = spans[i..].iter().take_while(|t| t.x == s.x || t.x < s.x + w - 1e-9).fold(0.0_f64, |m, t| m.max(t.y));
        if y + h > sky.height() + 1e-9 {
            continue;
        }
        if best.is_none_or(|(bx, by)| y < by - 1e-9 || ((y - by).abs() <= 1e-9 && s.x < bx)) {
            best = Some((s.x, y));
        }
    }
    best
}

#[test]
fn find_matches_a_search_of_every_span() {
    // A fixed pseudo-random sequence of boxes, each placed where `find` puts it.
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n) as f64 + 1.0
    };
    let mut sky = Skyline::new(200.0, 400.0);
    for _ in 0..400 {
        let (w, h) = (next(60), next(30));
        let got = sky.find(w, h);
        assert_eq!(got, find_by_search(&sky, w, h), "{w} × {h} on {:?}", sky.spans());
        if let Some((x, y)) = got {
            sky.place(x, y, w, h);
        }
    }
}

#[test]
fn sizes_that_are_not_sizes_are_refused() {
    let mut sky = Skyline::new(100.0, 100.0);
    for (w, h) in [(f64::NAN, 10.0), (10.0, f64::NAN), (-1.0, 10.0), (10.0, -1.0), (f64::INFINITY, 10.0)] {
        assert_eq!(sky.find(w, h), None, "{w} × {h}");
        sky.place(0.0, 0.0, w, h);
    }
    sky.place(f64::NAN, 0.0, 10.0, 10.0);
    assert_eq!(sky.spans().len(), 1, "nothing was placed: {:?}", sky.spans());
    assert_eq!(sky.find(10.0, 10.0), Some((0.0, 0.0)));
}
