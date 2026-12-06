/// Hue on the RGB wheel, in degrees (red = 0, green = 120, blue = 240).
/// Achromatic and out-of-display-range samples have no hue in this tool.
pub fn hue_degrees(rgb: [f32; 3]) -> Option<f32> {
    if !rgb.iter().all(|c| (0.0..=1.0).contains(c)) {
        return None;
    }
    let [h, s, _] = rgb_to_hsl(rgb);
    (s > 0.0).then_some(h * 360.0)
}

/// Map positions along one clockwise arc to another; a destination arc may collapse to one hue.
pub fn remap_hues(px: &mut [[f32; 4]], from: [f32; 2], to: [f32; 2]) {
    let span = |[a, b]: [f32; 2]| if b >= a { b - a } else { 360.0 - a + b };
    let (width, target) = (span(from), span(to));
    if width <= 0.0 || from == to {
        return;
    }
    for color in px {
        let [r, g, b, alpha] = *color;
        if !alpha.is_finite() || alpha <= 0.0 || ![r, g, b].iter().all(|c| (0.0..=1.0).contains(c)) {
            continue;
        }
        let [h, s, l] = rgb_to_hsl([r, g, b]);
        let distance = (360.0 * h - from[0]).rem_euclid(360.0);
        if s > 0.0 && distance <= width {
            color[..3].copy_from_slice(&hsl_to_rgb([(to[0] + target * distance / width) / 360.0, s, l]));
        }
    }
}
