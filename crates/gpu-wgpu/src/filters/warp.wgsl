struct Settings {
    source_bits: u32, amount_bits: u32, width: u32, height: u32,
    step_x: f32, step_y: f32, tile: u32, maximum: u32,
    source_width: u32, source_height: u32,
}
@group(0) @binding(0) var<uniform> s: Settings;
@group(0) @binding(1) var<storage, read> source: array<u32>;
@group(0) @binding(2) var<storage, read> amount: array<u32>;
@group(0) @binding(3) var<storage, read_write> result: array<u32>;
@group(0) @binding(4) var<storage, read> unorm16: array<f32>;

// Each buffer uses native f32 words or two/four normalized codes per word.
fn unpack(word: u32, i: u32, bits: u32) -> f32 {
    if bits == 32u { return bitcast<f32>(word); }
    let value = (word >> ((i % (32u / bits)) * bits)) & ((1u << bits) - 1u);
    return unorm16[select(value * 257u, value, bits == 16u)];
}
fn source_at(i: u32) -> f32 { return unpack(source[i / (32u / s.source_bits)], i, s.source_bits); }
fn amount_at(i: u32) -> f32 { return unpack(amount[i / (32u / s.amount_bits)], i, s.amount_bits); }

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
    let scaled = source_at(y * s.source_width + x) * 65535.0;
    let whole = u32(scaled);
    return whole + u32(scaled - f32(whole) >= 0.5);
}

fn warp_code(index: u32) -> u32 {
    let xy = vec2<u32>(index % s.width, index / s.width);
    let uv = (vec2<f32>(xy) + vec2<f32>(0.5)) / vec2<f32>(f32(s.width), f32(s.height));
    let displaced = fma(vec2<f32>(s.step_x, s.step_y), vec2<f32>(amount_at(index)), uv);
    let x = axis(displaced.x, s.source_width, (s.tile & 1u) != 0u);
    let y = axis(displaced.y, s.source_height, (s.tile & 2u) != 0u);
    let diagonal = (x.z * y.z + 128u) >> 8u;
    let bottom = y.z - diagonal;
    let sum = level(x.x, y.x) * (256u - x.z - bottom) + level(x.y, y.x) * (x.z - diagonal)
        + level(x.x, y.y) * bottom + level(x.y, y.y) * diagonal;
    var stored = (sum + 128u) >> 8u;
    if s.maximum == 255u {
        let fixed = u32(unorm16[stored] * 4096.0);
        return (fixed * 255u + 2047u) >> 12u;
    }
    return stored;
}

fn blend_code(index: u32) -> u32 {
    // Inputs are normalized. Materialize the rounded foreground product before the background
    // multiply-add: FXC can otherwise contract the other product across a stored-code boundary.
    let foreground = max(0.0, source_at(index) * s.step_x);
    return store_code(fma(amount_at(index), 1.0 - s.step_x, foreground));
}

// One invocation owns a complete output word, including at narrow image edges.
fn filter_word(id: vec3<u32>, is_warp: bool) {
    let bits = select(16u, 8u, s.maximum == 255u);
    let lanes = 32u / bits;
    let columns = (s.width + lanes - 1u) / lanes;
    if id.x >= columns { return; }
    let word = id.y * columns + id.x;
    let first = word * lanes;
    if first >= s.width * s.height { return; }
    var value = 0u;
    for (var lane = 0u; lane < min(lanes, s.width * s.height - first); lane++) {
        var code: u32;
        if is_warp { code = warp_code(first + lane); } else { code = blend_code(first + lane); }
        value |= code << (lane * bits);
    }
    result[word] = value;
}
@compute @workgroup_size(8, 8)
fn warp(@builtin(global_invocation_id) id: vec3<u32>) { filter_word(id, true); }
@compute @workgroup_size(8, 8)
fn blend_switch(@builtin(global_invocation_id) id: vec3<u32>) { filter_word(id, false); }
