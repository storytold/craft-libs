// Final-only color output. The group leaves its height buffer on the device.
@compute @workgroup_size(8, 8)
fn height_normal(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= s.width || id.y >= s.height { return; }
    let i = id.y * s.width + id.x;
    let h = source[i];
    let left = address(i32(id.x) - 1, s.width, (s.tile & 1u) != 0u);
    let above = address(i32(id.y) - 1, s.height, (s.tile & 2u) != 0u);
    let nx = -(h - source[id.y * s.width + left]) * s.step_x;
    let ny = (h - source[above * s.width + id.x]) * s.step_x;
    let len = sqrt(nx * nx + ny * ny + 1.0);
    let green = select(ny, -ny, (s.tile & 4u) != 0u);
    let rgb = vec3<f32>(nx, green, 1.0) / len * 0.5 + 0.5;
    // Native divide and square root may differ by a few ulps. At a stored-code boundary,
    // deliver the original three heights in this same texel for exact host rounding.
    // A zero slope always encodes exactly 0.5; a flat normal always has exact blue 1.
    if (nx != 0.0 && ambiguous(rgb.x)) || (green != 0.0 && ambiguous(rgb.y))
        || ((nx != 0.0 || green != 0.0) && ambiguous(rgb.z)) {
        result[4u * i] = h;
        result[4u * i + 1u] = source[id.y * s.width + left];
        result[4u * i + 2u] = source[above * s.width + id.x];
        result[4u * i + 3u] = -1.0;
        return;
    }
    result[4u * i] = store_channel(rgb.x);
    result[4u * i + 1u] = store_channel(rgb.y);
    result[4u * i + 2u] = store_channel(rgb.z);
    result[4u * i + 3u] = select(1.0, store_channel(h), (s.tile & 8u) != 0u);
}


fn ambiguous(v: f32) -> bool {
    return store_channel(v - 0.000002) != store_channel(v + 0.000002);
}
