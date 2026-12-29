fn pattern_log(value: f32) -> f32 {
    if !(value >= 1.17549435e-38) { return 0.0; }
    let bits = bitcast<u32>(value);
    let exponent = i32(bits >> 23u) - 126;
    let u = 1.0 - bitcast<f32>((126u << 23u) | (bits & 0x7fffffu));
    var remainder = 1.7613202;
    let coefficients = array<f32, 8>(-2.507298, 1.9916884, -0.5990224, 0.34109744, 0.17583117, 0.25186393, 0.3332636, 0.5000009);
    for (var i = 0u; i < 8u; i += 1u) {
        remainder = pattern_product(remainder, u) + coefficients[i];
    }
    return pattern_product(-u, 1.0 + pattern_product(u, remainder)) + pattern_product(f32(exponent), 0.69314718056);
}

fn pattern_exp(value: f32) -> f32 {
    if value < -88.0 { return 0.0; }
    if value > 89.0 { return bitcast<f32>(0x7f800000u); }
    let exponent = floor(value * 1.44269504089);
    let remainder = fma(-exponent, -1.904654323e-9, fma(-exponent, 0.69314718056, value));
    var significand = 0.00027555382;
    let coefficients = array<f32, 7>(0.0013043793, 0.008378831, 0.041653905, 0.16666842, 0.4999999, 1.0, 1.0);
    for (var i = 0u; i < 7u; i += 1u) {
        significand = pattern_product(significand, remainder) + coefficients[i];
    }
    if exponent >= 128.0 { return bitcast<f32>(0x7f800000u); }
    return value_flush1(ldexp(significand, i32(exponent)));
}

fn pattern_pow2(value: f32) -> f32 {
    if !(value > -126.0) { return bitcast<f32>(0x00800000u); }
    let limited = value_flush1(min(value, 126.0));
    let exponent = floor(limited);
    let remainder = (limited - exponent) * 0.69314718056;
    var significand = 1.0 / 5040.0;
    let coefficients = array<f32, 7>(1.0 / 720.0, 1.0 / 120.0, 1.0 / 24.0, 1.0 / 6.0, 0.5, 1.0, 1.0);
    for (var i = 0u; i < 7u; i += 1u) {
        significand = pattern_product(significand, remainder) + coefficients[i];
    }
    return ldexp(significand, i32(exponent));
}

fn pattern_pow(base: f32, exponent: f32) -> f32 {
    if !finite1(base) || !finite1(exponent) { return pow(base, exponent); }
    if abs(base) < 1.17549435e-38 || (base < 0.0 && trunc(exponent) != exponent) { return 0.0; }
    let magnitude = pattern_exp(exponent * pattern_log(abs(base)));
    return select(magnitude, -magnitude, base < 0.0 && abs(exponent) % 2.0 == 1.0);
}

fn pattern_seed_word(a: f32) -> i32 {
    let bits = bitcast<u32>(a);
    if (bits & 0x7fffffffu) > 0x7f800000u { return bitcast<i32>(bits | 0x00400000u); }
    return bitcast<i32>(floor(a));
}

var<private> loop_budget: u32;

struct PatternValue {
    words: vec4u,
    kind: u32,
}

fn pattern_words(value: PatternValue, kind: u32) -> vec4u {
    if value.kind != kind && !(value.kind == 16u && kind == 4u) { invalid = true; }
    return value.words;
}

fn missing_value(missing: bool) -> vec4u {
    if missing { invalid = true; }
    return vec4u(0u);
}
