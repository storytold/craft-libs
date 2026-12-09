// Sample the same pixel positions as craft_scopes::Signal. No full-frame copies.
struct Settings {
    signal: vec4<u32>,    // decimated width, height, source x/y step
    plot: vec4<u32>,      // mode, channels, output width/height
    flags: vec4<u32>,     // clamp, SDR-to-PQ, parade gap, unused
    matrix: vec4<f32>,    // Kr, Kg, Kb, red angle in degrees
    scale: vec4<f32>,     // brightness, low level, high level, vectorscope extent
}
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var output_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> cfg: Settings;
@group(0) @binding(3) var<storage, read_write> counts: array<atomic<u32>>;
var<workgroup> bins: array<atomic<u32>, 1024>;

const RED = vec3(1.0, 0.16, 0.16);
const GREEN = vec3(0.16, 1.0, 0.16);
const BLUE = vec3(0.3, 0.38, 1.0);
const WHITE = vec3(0.85);
const LUMA = vec3(0.55, 1.0, 0.7);
const RGB = array(RED, GREEN, BLUE);
const WAVE_RGB = 0u;
const WAVE_LUMA = 1u;
const WAVE_YC = 2u;
const WAVE_Y_ONLY = 3u;
const PARADE_RGB = 4u;
const PARADE_YUV = 5u;
const PARADE_RGB_WHITE = 6u;
const HISTOGRAM = 7u;
const VECTOR_YUV = 8u;
const VECTOR_HLS = 9u;

struct SignalSample {
    rgb: vec3<f32>,
    valid: vec3<bool>,
}

fn read_signal(x: u32, y: u32) -> SignalSample {
    let raw = textureLoad(source, vec2<i32>(vec2(x, y) * cfg.signal.zw), 0).rgb;
    // Test the bits before clamp or arithmetic can turn a NaN into a plotted level.
    let bits = bitcast<vec3<u32>>(raw);
    let magnitude = bits & vec3(0x7fffffffu);
    let infinity = vec3(0x7f800000u);
    var valid = magnitude < infinity;
    var c = bitcast<vec3<f32>>(select(vec3(0u), bits, valid));
    if cfg.flags.x != 0u || cfg.flags.y != 0u {
        // The CPU clamps infinities to the endpoints when clamping or mapping SDR to PQ.
        let endpoint = select(vec3(0.0), vec3(1.0), bits == infinity);
        c = select(c, endpoint, magnitude == infinity);
        valid = magnitude <= infinity;
    }
    if cfg.flags.y != 0u {
        // BT.1886 SDR, 100 cd/m² white, on the ST 2084 axis.
        let p = pow(pow(clamp(c, vec3(0.0), vec3(1.0)), vec3(2.4)) * 0.01, vec3(0.15930176));
        c = pow((0.8359375 + 18.851563 * p) / (1.0 + 18.6875 * p), vec3(78.84375));
    }
    if cfg.flags.x != 0u {
        c = clamp(c, vec3(0.0), vec3(1.0));
    }
    return SignalSample(c, valid);
}

fn ycbcr(c: vec3<f32>) -> vec3<f32> {
    let y = cfg.matrix.x * c.r + cfg.matrix.y * c.g + cfg.matrix.z * c.b;
    return vec3(y, (c.b - y) / (2.0 * (1.0 - cfg.matrix.z)), (c.r - y) / (2.0 * (1.0 - cfg.matrix.x)));
}

fn intensity(count: u32, reference: f32) -> f32 {
    if count == 0u { return 0.0; }
    return clamp(cfg.scale.x * (0.12 + 0.88 * log(1.0 + f32(count)) / log(1.0 + max(1.0, reference))), 0.0, 1.0);
}

fn premul_rgb(c: vec3<f32>) -> vec4<f32> {
    return vec4(c, max(max(c.r, c.g), c.b));
}

// Rust f32::round rounds half away from zero. WGSL round can choose the even integer.
fn quantize(c: vec4<f32>) -> vec4<f32> {
    return floor(clamp(c, vec4(0.0), vec4(1.0)) * 255.0 + 0.5) / 255.0;
}

// One return at the end: DirectX's FXC compiler rejects a switch whose every case returns
// ("Not all control paths return a value").
fn trace_color(channel: u32) -> vec3<f32> {
    var color = WHITE;
    switch cfg.plot.x {
        case WAVE_LUMA: { color = WHITE; }
        case WAVE_Y_ONLY: { color = LUMA; }
        case WAVE_YC: { color = select(BLUE, LUMA, channel == 0u); }
        case PARADE_YUV: { color = array(WHITE, BLUE, vec3(1.0, 0.45, 0.45))[channel]; }
        default: {
            if channel != 3u { color = RGB[channel]; }
        }
    }
    return color;
}

fn add_level(channel: u32, v: f32) {
    let value = select(v, clamp(v, 0.0, 1.0), cfg.flags.x != 0u);
    let t = (value - cfg.scale.y) / (cfg.scale.z - cfg.scale.y);
    if t >= 0.0 && t <= 1.0 {
        let row = u32(floor(t * f32(cfg.plot.w - 1u) + 0.5));
        atomicAdd(&bins[channel * 256u + row], 1u);
    }
}

// Each workgroup owns a waveform/parade column, from counting to the final texture.
@compute @workgroup_size(64)
fn columns(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    let x = group.x;
    let mode = cfg.plot.x;
    for (var y = lane; y < cfg.signal.y; y += 64u) {
        let sample = read_signal(x, y);
        let c = sample.rgb;
        if mode == WAVE_RGB || mode == PARADE_RGB || mode == PARADE_RGB_WHITE {
            for (var ch = 0u; ch < 3u; ch++) {
                if sample.valid[ch] { add_level(ch, c[ch]); }
            }
            if mode == PARADE_RGB_WHITE && all(sample.valid) { add_level(3u, ycbcr(c).x); }
        } else if all(sample.valid) {
            let v = ycbcr(c);
            add_level(0u, v.x);
            if mode == PARADE_YUV {
                add_level(1u, v.y + 0.5);
                add_level(2u, v.z + 0.5);
            } else if mode == WAVE_YC {
                let chroma = sqrt(v.y * v.y + v.z * v.z);
                add_level(1u, v.x + chroma);
                if chroma > 1e-6 { add_level(1u, v.x - chroma); }
            }
        }
    }
    workgroupBarrier();
    for (var row = lane; row < cfg.plot.w; row += 64u) {
        let py = cfg.plot.w - 1u - row;
        var sum = vec3(0.0);
        for (var channel = 0u; channel < cfg.plot.y; channel++) {
            let c = trace_color(channel) * intensity(atomicLoad(&bins[channel * 256u + row]), f32(cfg.signal.y) * 0.5);
            if mode >= PARADE_RGB {
                let start = channel * (cfg.signal.x + cfg.flags.z);
                textureStore(output_image, vec2(x + start, py), quantize(premul_rgb(c)));
                // Each gap is transparent, even when reusing a texture for a different mode.
                if channel + 1u < cfg.plot.y {
                    for (var gx = x; gx < cfg.flags.z; gx += cfg.signal.x) {
                        textureStore(output_image, vec2(start + cfg.signal.x + gx, py), vec4(0.0));
                    }
                }
            } else {
                sum += c;
            }
        }
        if mode < PARADE_RGB { textureStore(output_image, vec2(x, py), quantize(premul_rgb(sum))); }
    }
}

// Match the CPU's HLS direction table, including quantization to a tenth of a degree.
fn hls_point(c: vec3<f32>) -> vec2<f32> {
    let high = max(max(c.r, c.g), c.b);
    let low = min(min(c.r, c.g), c.b);
    let delta = high - low;
    if delta < 1e-7 { return vec2(0.0); }
    var hue = 0.0;
    if high == c.r { hue = (c.g - c.b) / delta + select(0.0, 6.0, c.g < c.b); }
    else if high == c.g { hue = (c.b - c.r) / delta + 2.0; }
    else { hue = (c.r - c.g) / delta + 4.0; }
    let sat = delta / select(high + low, 2.0 - high - low, (high + low) * 0.5 > 0.5);
    let angle = radians(cfg.matrix.w + floor((hue / 6.0) * 3600.0 + 0.5) / 10.0);
    return vec2(cos(angle), sin(angle)) * (0.5 * clamp(sat, 0.0, 1.0));
}

@compute @workgroup_size(64)
fn accumulate(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    var hits = 0u;
    let n = cfg.plot.z;
    for (var y = lane; y < cfg.signal.y; y += 64u) {
        let sample = read_signal(group.x, y);
        let c = sample.rgb;
        if cfg.plot.x == HISTOGRAM {
            for (var ch = 0u; ch < 3u; ch++) {
                if sample.valid[ch] && c[ch] >= 0.0 && c[ch] <= 1.0 + 1e-6 {
                    atomicAdd(&bins[ch * 256u + min(255u, u32(floor(c[ch] * 255.0 + 0.5)))], 1u);
                }
            }
        } else if all(sample.valid) {
            var point = vec2(0.0);
            if cfg.plot.x == VECTOR_HLS { point = hls_point(c); } else { point = ycbcr(c).yz; }
            let limit = f32(n - 1u);
            let cell = (point / cfg.scale.w * vec2(0.5, -0.5) + 0.5) * limit;
            if all(cell >= vec2(0.0)) && all(cell <= vec2(limit)) {
                let xy = vec2<u32>(floor(cell + 0.5));
                atomicAdd(&counts[xy.y * n + xy.x], 1u);
                hits++;
            }
        }
    }
    workgroupBarrier();
    if cfg.plot.x == HISTOGRAM {
        for (var bin = lane; bin < 768u; bin += 64u) {
            let count = atomicLoad(&bins[bin]);
            if count != 0u {
                let before = atomicAdd(&counts[bin], count);
                atomicMax(&counts[768], before + count);
            }
        }
    } else if hits != 0u {
        atomicAdd(&counts[n*n], hits);
    }
}

fn histogram_pixel(xy: vec2<u32>) -> vec4<f32> {
    let peak = max(1.0, f32(atomicLoad(&counts[768])));
    let row = 255u - xy.y;
    var c = vec3(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        let value = atomicLoad(&counts[ch * 256u + row]);
        let width = u32(floor(sqrt(f32(value) / peak) * 256.0 + 0.5));
        if xy.x < width { c += RGB[ch]; }
    }
    // The panel floors the histogram bars to bytes, unlike its density traces.
    return floor(clamp(premul_rgb(c * 0.75 * cfg.scale.x), vec4(0.0), vec4(1.0)) * 255.0) / 255.0;
}

fn vector_pixel(xy: vec2<u32>) -> vec4<f32> {
    let n = cfg.plot.z;
    let reference = f32(atomicLoad(&counts[n*n])) / 64.0;
    var best = 0.0;
    var source_xy = vec2(0);
    // paint::vectorscope visits sources in row-major order; on ties the first tint wins.
    for (var dy = -1; dy <= 1; dy++) {
        for (var dx = -1; dx <= 1; dx++) {
            let neighbor = vec2<i32>(xy) + vec2(dx, dy);
            if any(neighbor < vec2(0)) || any(neighbor >= vec2(i32(n))) { continue; }
            let c = atomicLoad(&counts[u32(neighbor.y) * n + u32(neighbor.x)]);
            let weight = array(1.0, 0.6, 0.35)[u32(abs(dx) + abs(dy))];
            let level = weight * intensity(c, reference);
            if level > best {
                best = level;
                source_xy = neighbor;
            }
        }
    }
    if best == 0.0 { return vec4(0.0); }
    let point = (vec2<f32>(source_xy) / f32(n - 1u) - 0.5) * vec2(2.0, -2.0) * cfg.scale.w;
    var tint = vec3(0.0);
    if cfg.plot.x == VECTOR_HLS {
        // The hue and saturation of the point at mid lightness, as paint::vectorscope.
        let hue = fract((degrees(atan2(point.y, point.x)) - cfg.matrix.w) / 360.0);
        tint = hsl_mid(hue, clamp(length(point) / 0.5, 0.0, 1.0) * 0.8);
    } else {
        // The point's chroma at Y' 0.6 in the scope's matrix.
        let chroma = point * 0.8;
        let kr = cfg.matrix.x;
        let kb = cfg.matrix.z;
        let r = 0.6 + 2.0 * (1.0 - kr) * chroma.y;
        let b = 0.6 + 2.0 * (1.0 - kb) * chroma.x;
        tint = vec3(r, (0.6 - kr * r - kb * b) / cfg.matrix.y, b);
    }
    return quantize(vec4((0.55 + 0.45 * clamp(tint, vec3(0.0), vec3(1.0))) * best, best));
}

// craft_color::hsl_to_rgb at lightness 0.5.
fn hsl_mid(h: f32, s: f32) -> vec3<f32> {
    let q = 0.5 + 0.5 * s;
    let p = 1.0 - q;
    return vec3(hsl_channel(p, q, h + 1.0 / 3.0), hsl_channel(p, q, h), hsl_channel(p, q, h - 1.0 / 3.0));
}

// One return at the end, for FXC (see trace_color).
fn hsl_channel(p: f32, q: f32, hue: f32) -> f32 {
    let t = fract(hue);
    var v = p;
    if t < 1.0 / 6.0 {
        v = p + (q - p) * 6.0 * t;
    } else if t < 0.5 {
        v = q;
    } else if t < 2.0 / 3.0 {
        v = p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    return v;
}

@compute @workgroup_size(8, 8)
fn paint(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= cfg.plot.zw) { return; }
    if cfg.plot.x == HISTOGRAM {
        textureStore(output_image, id.xy, histogram_pixel(id.xy));
    } else {
        textureStore(output_image, id.xy, vector_pixel(id.xy));
    }
}
