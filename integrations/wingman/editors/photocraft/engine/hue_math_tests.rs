#[test]
fn hue_arcs_wrap_and_preserve_shading_alpha_and_unmatched_pixels() {
    let shade = |degrees: f32, light: f32| {
        let [r, g, b] = hsl_to_rgb([degrees / 360.0, 0.7, light]);
        [r, g, b, 0.6]
    };
    let mut pixels = [shade(100., 0.3), shade(140., 0.7), shade(207., 0.5), [0.3, 0.3, 0.3, 1.], [2., 0.2, 0.1, 1.], [0., 1., 0., 0.]];
    let original = pixels;
    remap_hues(&mut pixels, [90., 150.], [330., 30.]);
    for (i, expected) in [340.0, 20.0].into_iter().enumerate() {
        let [h, s, l] = rgb_to_hsl(pixels[i][..3].try_into().unwrap());
        assert!((h * 360. - expected).abs() < 0.01);
        let [_, os, ol] = rgb_to_hsl(original[i][..3].try_into().unwrap());
        assert!((s - os).abs() < 1e-5 && (l - ol).abs() < 1e-5);
        assert_eq!(pixels[i][3], original[i][3]);
    }
    assert_eq!(pixels[2..], original[2..]);
    remap_hues(&mut pixels, [330., 30.], [90., 150.]);
    for (a, b) in pixels.iter().flatten().zip(original.iter().flatten()) {
        assert!((a - b).abs() < 1e-5);
    }
}
