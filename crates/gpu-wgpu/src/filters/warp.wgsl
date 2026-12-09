struct Settings {
    src_width: u32, src_height: u32, width: u32, height: u32,
    step_x: f32, step_y: f32, tile: u32, maximum: u32,
}
@group(0) @binding(0) var<uniform> s: Settings;
@group(0) @binding(1) var<storage, read> source: array<f32>;
@group(0) @binding(2) var<storage, read> amount: array<f32>;
@group(0) @binding(3) var<storage, read_write> result: array<f32>;
@group(0) @binding(4) var<storage, read> unorm16: array<f32>;

fn address(i: i32, extent: u32, tile: bool) -> u32 {
    return select(u32(clamp(i, 0, i32(extent) - 1)), u32(i) & (extent - 1u), tile);
}

// Round the signed subtexel to the nearest 1/256, with ties toward positive infinity.
// Scaling the coordinate by powers of two before subtracting the integer half-texel
// preserves the CPU sampler's f64 half-texel shift even for negative coordinates.
fn axis(uv: f32, extent: u32, tile: bool) -> vec3<u32> {
    let bounded = select(clamp(uv, -1.0, 2.0), uv - trunc(uv), tile);
    let scaled = bounded * f32(extent * 256u);
    let whole = i32(scaled);
    let tail = scaled - f32(whole);
    let q = whole + i32(tail >= 0.5) - i32(tail < -0.5) - 128;
    let first = q >> 8u;
    return vec3<u32>(address(first, extent, tile), address(first + 1, extent, tile), u32(q) & 255u);
}
fn level(x: u32, y: u32) -> u32 {
    let scaled = source[y * s.src_width + x] * 65535.0;
    let whole = u32(scaled);
    return whole + u32(scaled - f32(whole) >= 0.5);
}

@compute @workgroup_size(8, 8)
fn warp(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= s.width || id.y >= s.height { return; }
    let index = id.y * s.width + id.x;
    let uv = (vec2<f32>(id.xy) + vec2<f32>(0.5)) / vec2<f32>(f32(s.width), f32(s.height));
    let displaced = fma(vec2<f32>(s.step_x, s.step_y), vec2<f32>(amount[index]), uv);
    let x = axis(displaced.x, s.src_width, (s.tile & 1u) != 0u);
    let y = axis(displaced.y, s.src_height, (s.tile & 2u) != 0u);
    let diagonal = (x.z * y.z + 128u) >> 8u;
    let bottom = y.z - diagonal;
    let sum = level(x.x, y.x) * (256u - x.z - bottom) + level(x.y, y.x) * (x.z - diagonal)
        + level(x.x, y.y) * bottom + level(x.y, y.y) * diagonal;
    var stored = (sum + 128u) >> 8u;
    if s.maximum == 255u {
        let fixed = u32(unorm16[stored] * 4096.0);
        stored = ((fixed * 255u + 2047u) >> 12u) * 257u;
    }
    result[index] = unorm16[stored];
}

@compute @workgroup_size(8, 8)
fn blend_switch(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= s.width || id.y >= s.height { return; }
    let index = id.y * s.width + id.x;
    // Inputs are normalized. Materialize the rounded foreground product before the background
    // multiply-add: FXC can otherwise contract the other product across a stored-code boundary.
    let foreground = max(0.0, source[index] * s.step_x);
    result[index] = store_channel(fma(amount[index], 1.0 - s.step_x, foreground));
}
