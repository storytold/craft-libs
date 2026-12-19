// Extracted from the EffectCraft GPU prototype at 26c53fefd, crates/gpu/src/shaders.
// Sources: hdr_division.wgsl, common.wgsl, kernels.wgsl and buffer_effects.wgsl.
// The link supports only the RGB variant of Invert and Brightness & Contrast.

struct Params {
    u: array<vec4<u32>, 4>,
    f: array<vec4<f32>, 12>,
}

@group(0) @binding(0) var<uniform> P: Params;

const F32_MAX: f32 = 0x1.fffffep+127f;

struct LevelsValue {
    value: f32,
    beyond_f32: bool,
}

// ±inf, by its bits: WGSL lets an implementation assume a float operand is finite.
fn levels_is_inf(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) == 0x7f800000u;
}

fn levels_scaled(mantissa: f32, exponent: i32) -> LevelsValue {
    let m = frexp(mantissa);
    let e = m.exp + exponent;
    if (e > 128) {
        return LevelsValue(sign(mantissa) * F32_MAX, true);
    }
    return LevelsValue(ldexp(m.fract, e), false);
}

// Below this magnitude an operand leaves room for any quotient or product with another such
// operand (exponents within ±63), so ordinary pixels skip the frexp split. A NaN takes the direct
// path too, so it stays NaN.
const LEVELS_DIRECT_OPERAND: f32 = 0x1p+63f;

fn levels_quotient(x: f32, d: f32) -> LevelsValue {
    if (!(abs(x) >= LEVELS_DIRECT_OPERAND) && abs(d) >= 1.0 / LEVELS_DIRECT_OPERAND) {
        return LevelsValue(x / d, false);
    }
    // frexp is undefined for an infinity. An infinite quotient saturates, as on the CPU.
    if (levels_is_inf(x)) {
        return LevelsValue(sign(x) * sign(d) * F32_MAX, true);
    }
    if (levels_is_inf(d)) {
        return LevelsValue(0.0, false);
    }
    let a = frexp(x);
    let b = frexp(d);
    if (a.exp - b.exp <= 126) {
        return LevelsValue(x / d, false);
    }
    return levels_scaled(a.fract / b.fract, a.exp - b.exp);
}

// Keep premultiplied-to-straight conversion finite at the top of the HDR range.
// The fast path leaves ample room for the error WGSL permits in division. The
// exceptional path divides significands first, then restores or saturates the exponent.
fn unpremul_scale_mask(rgb: vec3<f32>, a: f32) -> vec3<bool> {
    let limit = min(abs(a), 1.0) * (F32_MAX * 0.5);
    return abs(rgb) > vec3<f32>(limit);
}

fn unpremul_needs_scaling(rgb: vec3<f32>, a: f32) -> bool {
    return any(unpremul_scale_mask(rgb, a));
}

fn unpremul_rgb(rgb: vec3<f32>, a: f32) -> vec3<f32> {
    // A very large alpha can flush its reciprocal to zero during division.
    // Scale both operands by an exact power of two to keep the reciprocal normal.
    if (a >= 0x1p+125f) {
        return (rgb * 0.0625) / (a * 0.0625);
    }
    if (!unpremul_needs_scaling(rgb, a)) {
        return rgb / a;
    }
    return vec3<f32>(levels_quotient(rgb.x, a).value, levels_quotient(rgb.y, a).value, levels_quotient(rgb.z, a).value);
}

fn powz(x: f32, y: f32) -> f32 {
    if (x <= 0.0) {
        return select(0.0, 1.0, y == 0.0);
    }
    return pow(x, y);
}

fn straight(px: vec4<f32>) -> vec3<f32> {
    return unpremul_rgb(px.xyz, px.w);
}

// Scale the significands before restoring the exponent. Dividing F32_MAX
// by the scale would itself overflow for scales below one, or round up.
fn finite_product(rgb: vec3<f32>, scale: f32) -> vec3<f32> {
    if (abs(scale) < LEVELS_DIRECT_OPERAND && all(abs(rgb) < vec3<f32>(LEVELS_DIRECT_OPERAND))) {
        return rgb * scale;
    }
    let a = frexp(rgb);
    let b = frexp(scale);
    let m = a.fract * b.fract;
    let e = a.exp + vec3<i32>(b.exp);
    return vec3<f32>(levels_scaled(m.x, e.x).value, levels_scaled(m.y, e.y).value, levels_scaled(m.z, e.z).value);
}

fn point_brightness_contrast(pixel: vec4<f32>, mode: u32, settings: vec4<f32>) -> vec4<f32> {
    var px = pixel;
    let a = pixel.w;
    if (a > 0.0) {
        let c = straight(px);
        let br = settings.x;
        let k = settings.y;
        let ct = settings.z;
        if (mode == 1u) {
            let adjusted = max(finite_product(c + br - 0.5, k) + 0.5, vec3<f32>(0.0));
            var rgb = finite_product(adjusted, a);
            // Above 2^120 the straight value or its product with k (up to 100)
            // can saturate even when the final premultiplied result fits. At
            // this magnitude the offsets round away for every nonzero k.
            // Apply the gain to the original channel so only the result clips.
            let extreme = c >= vec3<f32>(0x1p+120f);
            if (k > 0.0 && any(extreme)) {
                rgb = select(rgb, finite_product(pixel.rgb, k), extreme);
            }
            px = vec4<f32>(rgb, a);
        } else if (mode == 2u) {
            // Modern Brightness & Contrast tone curves.
            var o = c;
            // Negative settings invert the positive curves (reciprocal exponents).
            var g = max(1.0 + 0.53 * abs(ct), 0.05);
            if (ct < 0.0) {
                g = 1.0 / g;
            }
            var e = exp2(1.24 * abs(br));
            if (br < 0.0) {
                e = 1.0 / e;
            }
            for (var i = 0; i < 3; i++) {
                if (c[i] < 1.0) {
                    var v = max(c[i], 0.0);
                    if (br != 0.0) {
                        v = 1.0 - powz(1.0 - v, e);
                    }
                    if (ct != 0.0) {
                        if (v < 0.5) {
                            v = 0.5 * powz(2.0 * v, g);
                        } else {
                            v = 1.0 - 0.5 * powz(max(2.0 - 2.0 * v, 0.0), g);
                        }
                    }
                    o[i] = v;
                }
            }
            // Channels above the curve are unchanged. Keep their original
            // values instead of re-multiplying a rounded HDR quotient.
            px = vec4<f32>(select(pixel.rgb, finite_product(o, a), c < vec3<f32>(1.0)), a);
        }
    }
    return px;
}

fn point_invert(pixel: vec4<f32>, blend: f32) -> vec4<f32> {
    let a = pixel.w;
    if (a <= 0.0 || blend == 0.0) {
        return pixel;
    }
    if (blend == 1.0) {
        return vec4<f32>(vec3<f32>(a) - pixel.rgb, a);
    }
    // Mix premultiplied RGB with alpha - RGB. The coefficient stays in
    // [-1, 1], avoiding both unpremultiplication and a doubled HDR channel.
    return vec4<f32>(pixel.rgb * (1.0 - 2.0 * blend) + vec3<f32>(a * blend), a);
}

@group(0) @binding(1) var<storage, read> buffer_src: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> buffer_dst: array<vec4<f32>>;

// One invocation owns one pixel for the entire stack. Only the addressed
// rectangle is bound, so trailing bytes of an external allocation stay intact.
@compute @workgroup_size(16, 16)
fn buffer_effects(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= P.u[0].x || gid.y >= P.u[0].y) {
        return;
    }
    let index = gid.y * P.u[0].x + gid.x;
    var px = buffer_src[index];
    for (var i = 0u; i < P.u[0].z; i++) {
        let mode = P.u[1u + i / 4u][i % 4u];
        if (mode == 6u) {
            px = point_invert(px, P.f[i].x);
        } else {
            px = point_brightness_contrast(px, mode, P.f[i]);
        }
    }
    buffer_dst[index] = px;
}
