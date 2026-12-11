// Final-only color output. The group leaves its height buffer on the device.
@compute @workgroup_size(8, 8)
fn height_normal(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= s.width || id.y >= s.height { return; }
    let i = id.y * s.width + id.x;
    let h = source_at(i);
    let left = address(i32(id.x) - 1, s.width, (s.tile & 1u) != 0u);
    let above = address(i32(id.y) - 1, s.height, (s.tile & 2u) != 0u);
    let nx = -(h - source_at(id.y * s.width + left)) * s.step_x;
    let ny = (h - source_at(above * s.width + id.x)) * s.step_x;
    let len = sqrt(nx * nx + ny * ny + 1.0);
    let green = select(ny, -ny, (s.tile & 4u) != 0u);
    let rgb = vec3<f32>(nx, green, 1.0) / len * 0.5 + 0.5;
    let mixed = s.source_bits == 16u && s.maximum == 255u;
    // A U8 normal cannot hold three U16 correction heights. Share one exact height per texel
    // in a packed suffix so a marked pixel can recover its own two neighbors on the host.
    if mixed && i % 2u == 0u {
        let next = min(i + 1u, s.width * s.height - 1u);
        result[s.width * s.height + i / 2u] = u32(round(h * 65535.0)) | (u32(round(source_at(next) * 65535.0)) << 16u);
    }
    var codes = vec4<u32>(store_code(rgb.x), store_code(rgb.y), store_code(rgb.z), select(s.maximum, store_code(h), (s.tile & 8u) != 0u));
    if (nx != 0.0 && ambiguous(rgb.x)) || (green != 0.0 && ambiguous(rgb.y))
        || ((nx != 0.0 || green != 0.0) && ambiguous(rgb.z)) {
        // Blue is always at least half intensity for this normal. Zero marks a correction
        // without sacrificing any valid alpha. Same-precision heights fit in the other channels.
        let scale = f32(s.maximum);
        codes = vec4<u32>(u32(round(h * scale)), u32(round(source_at(id.y * s.width + left) * scale)), 0u,
            u32(round(source_at(above * s.width + id.x) * scale)));
    }
    if s.maximum == 255u {
        result[i] = codes.x | (codes.y << 8u) | (codes.z << 16u) | (codes.w << 24u);
    } else {
        result[2u * i] = codes.x | (codes.y << 16u);
        result[2u * i + 1u] = codes.z | (codes.w << 16u);
    }
}

fn ambiguous(v: f32) -> bool {
    return store_code(v - 0.000002) != store_code(v + 0.000002);
}
