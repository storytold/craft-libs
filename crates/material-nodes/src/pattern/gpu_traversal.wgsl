struct Visit {
    center: vec2f,
    extent: f32,
    depth: u32,
    number: u32,
    seed: u32,
    node: u32,
    repeats: u32,
}

struct DrawRecord {
    words: array<u32, 16>,
}

@group(0) @binding(0) var<storage, read> constants: array<vec4u>;
@group(0) @binding(1) var<storage, read_write> state: TraversalState;
@group(0) @binding(2) var<storage, read> atlas: array<u32>;
@group(0) @binding(3) var<storage, read> descriptors: array<vec4u>;

var<private> pending_count: u32;
var<private> visit: Visit;
var<private> count: u32;
var<private> invalid: bool;
var<private> runtime_selector: bool;
var<private> shared_random: u32;
var<private> random_state: u32;
var<private> random_parameters: vec3u;

fn finite1(value: f32) -> bool {
    return (bitcast<u32>(value) & 0x7fffffffu) < 0x7f800000u;
}

fn finite2(value: vec2f) -> bool {
    return finite1(value.x) && finite1(value.y);
}

fn finite4(value: vec4f) -> bool {
    return finite2(value.xy) && finite2(value.zw);
}

fn begin_random(seed: u32, a: u32, b: u32, uniform_scope: u32) {
    random_state = seed;
    random_parameters = vec3u(a, b, uniform_scope);
}

fn restore_shared_random() {
    begin_random(shared_random, 3626811u, 51137u, 0u);
}

fn pattern_rand() -> f32 {
    random_state = (random_state * random_parameters.x + random_parameters.y) & 0xffffffu;
    if random_parameters.z != 0u { return f32(random_state) / 16777216.0; }
    return f32(random_state >> 1u) / 8388608.0;
}

fn pattern_mod(a: f32, b: f32, literal: bool) -> f32 {
    let result = a - stored_scalar(b * floor(pattern_divide(a, b)));
    return select(result, 0.0, !literal && result == b);
}

fn pattern_sqrt(a: f32, literal: bool) -> f32 {
    return select(0.0, sqrt(a), a >= select(1.17549435e-38, 0.0, literal));
}

fn checked_add(a: i32, b: i32) -> i32 {
    let result = a + b;
    invalid = invalid || ((a ^ result) & (b ^ result)) < 0;
    return result;
}

fn checked_sub(a: i32, b: i32) -> i32 {
    let result = a - b;
    invalid = invalid || ((a ^ b) & (a ^ result)) < 0;
    return result;
}

fn checked_neg(a: i32) -> i32 {
    return checked_sub(0, a);
}

fn checked_abs(a: i32) -> i32 {
    if a < 0 { return checked_neg(a); }
    return a;
}

fn checked_div(a: i32, b: i32) -> i32 {
    if b == 0 || (a == bitcast<i32>(0x80000000u) && b == -1) { invalid = true; return 0; }
    return a / b;
}

fn checked_mod(a: i32, b: i32) -> i32 {
    return a - checked_div(a, b) * b;
}

fn checked_mul(a: i32, b: i32) -> i32 {
    let result = a * b;
    if b != 0 { invalid = invalid || checked_div(result, b) != a; }
    return result;
}

fn checked_to_int(a: f32) -> i32 {
    if !(a >= -2147483648.0 && a < 2147483648.0) { invalid = true; return 0; }
    return i32(floor(a));
}

fn pattern_axis(uv: f32, extent: f32, mode: u32) -> vec3f {
    let bilinear = (mode & 1u) != 0u;
    let repeat = (mode & 2u) != 0u;
    let offset = select(0.0, 0.5, bilinear);
    let scaled = fma(uv, extent, 0.0);
    // From 2^23 texels a number holds no fraction of one, so drop the whole repeats as the CPU sampler does
    let near = select(scaled, (uv - trunc(uv)) * extent, repeat && abs(scaled) >= 8388608.0);
    let texel = select(sign(scaled) * extent, near - offset, finite1(near));
    let whole = floor(texel);
    if !repeat {
        let first = clamp(whole, -1.0, extent);
        return vec3f(clamp(first, 0.0, extent - 1.0), clamp(first + 1.0, 0.0, extent - 1.0), texel - whole);
    }
    let width = i32(extent);
    let first = i32(whole % extent) - i32(!bilinear && scaled < 0.0 && texel == whole);
    return vec3f(f32((first + width) % width), f32((first + width + 1) % width), texel - whole);
}

fn pattern_texel(desc: vec4u, p: vec2u) -> vec4f {
    let channels = desc.w & 7u;
    let base = desc.x + (p.y * desc.y + p.x) * channels;
    if channels == 1u { return vec4f(vec3f(bitcast<f32>(atlas[base])), 1.0); }
    return bitcast<vec4f>(vec4u(atlas[base], atlas[base + 1u], atlas[base + 2u], atlas[base + 3u]));
}

fn pattern_sample(slot: u32, uv: vec2f, mode: u32) -> vec4f {
    let desc = descriptors[slot];
    if desc.y == 0u { return vec4f(0.0); }
    if !finite2(uv) { return vec4f(0.0, 0.0, 0.0, 1.0); }
    let x = pattern_axis(uv.x, f32(desc.y), mode);
    let y = pattern_axis(uv.y, f32(desc.z), mode);
    let maximum = f32(desc.w >> 3u);
    let scale = vec2f(maximum, select(0.0, 1.0 / maximum, maximum != 0.0));
    let a = value_levels(pattern_texel(desc, vec2u(vec2f(x.x, y.x))), maximum);
    if (mode & 1u) == 0u { return value_from_levels(a, scale); }
    let b = value_levels(pattern_texel(desc, vec2u(vec2f(x.y, y.x))), maximum);
    let c = value_levels(pattern_texel(desc, vec2u(vec2f(x.x, y.y))), maximum);
    let d = value_levels(pattern_texel(desc, vec2u(vec2f(x.y, y.y))), maximum);
    return value_from_levels(value_lerp(value_lerp(a, b, x.z), value_lerp(c, d, x.z), y.z), scale);
}

fn pattern_gray(slot: u32, uv: vec2f, mode: u32) -> f32 {
    let pixel = pattern_sample(slot, uv, mode);
    if (descriptors[slot].w & 7u) == 1u { return pixel.x; }
    return value_gray(pixel);
}

const ITERATION_FACTOR = 8532665u;
const ITERATION_INCREMENT = 14533u;

fn iteration_seed(seed: u32) -> u32 {
    return (seed * ITERATION_FACTOR + ITERATION_INCREMENT) & 0xffffffu;
}

// Observe the rounded bits before a driver can fuse or cancel successive operations
// The runtime zero mask preserves signed zeros
fn stored_scalar(value: f32) -> f32 {
    return bitcast<f32>(bitcast<u32>(value) ^ constants[0].y);
}

fn stored_position(value: vec2f) -> vec2f {
    return vec2f(stored_scalar(value.x), stored_scalar(value.y));
}

fn quadrant_centers(parent: Visit) -> array<vec2f, 4> {
    let child_extent = parent.extent * 0.5;
    let origin = parent.center - vec2f(parent.extent * 0.25);
    let right = stored_scalar(origin.x + child_extent);
    let lower_left = stored_scalar(right - child_extent);
    let bottom = origin.y + child_extent;
    return array(vec2f(origin.x, origin.y), vec2f(right, origin.y), vec2f(lower_left, bottom), vec2f(lower_left + child_extent, bottom));
}

fn stamp(center: vec2f, size: vec2f, angle: f32, tint: vec4f, shape: i32, variation: f32, blend: i32, filtering: i32, premul: bool, literal: bool) {
    if count == 0u { return; }
    state.records[count - 1u].words = array(
        bitcast<u32>(center.x), bitcast<u32>(center.y), bitcast<u32>(size.x), bitcast<u32>(size.y),
        bitcast<u32>(angle), bitcast<u32>(tint.x), bitcast<u32>(tint.y), bitcast<u32>(tint.z),
        bitcast<u32>(tint.w), visit.depth, bitcast<u32>(shape), bitcast<u32>(variation),
        bitcast<u32>(blend), bitcast<u32>(filtering), u32(premul), u32(literal)
    );
}
