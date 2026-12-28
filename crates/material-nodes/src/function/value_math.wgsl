// Extract one root bit per pair of significand bits. The remainder
// distinguishes the two nearest floats without a second rounding.
fn value_sqrt(value: f32, literal: bool) -> f32 {
    let bits = bitcast<u32>(value);
    if literal && bits == 0x80000000u { return value; }
    if value < 1.17549435e-38 { return 0.0; }
    let exponent = i32(bits >> 23u) - 127;
    let significand = (bits & 0x7fffffu) | 0x800000u;
    var digits = significand << (7u + (u32(exponent) & 1u));
    var remainder = 0u;
    var root = 0u;
    for (var i = 0u; i < 24u; i++) {
        remainder = (remainder << 2u) | (digits >> 30u);
        digits <<= 2u;
        let trial = (root << 2u) | 1u;
        let accept = remainder >= trial;
        if accept { remainder -= trial; }
        root = (root << 1u) | u32(accept);
    }
    root += u32(remainder > root);
    return bitcast<f32>((u32((exponent >> 1u) + 126) << 23u) + root);
}

// Keep the coefficients and separate product rounding of binary_exponential::uniform_ln
fn value_log(value: f32, binary: bool) -> f32 {
    if value < 1.17549435e-38 { return 0.0; }
    let bits = bitcast<u32>(value);
    let exponent = f32(i32(bits >> 23u) - 126);
    let u = 1.0 - bitcast<f32>((126u << 23u) | (bits & 0x7fffffu));
    const LN_2 = 0.6931471805599453f;
    var p = 1.7613202;
    p = pattern_product(p, u) - 2.507298;
    p = pattern_product(p, u) + 1.9916884;
    p = pattern_product(p, u) - 0.5990224;
    p = pattern_product(p, u) + 0.34109744;
    p = pattern_product(p, u) + 0.17583117;
    p = pattern_product(p, u) + 0.25186393;
    p = pattern_product(p, u) + 0.3332636;
    p = pattern_product(p, u) + 0.5000009;
    let result = pattern_product(-u, 1.0 + pattern_product(u, p)) + pattern_product(exponent, LN_2);
    if binary { return pattern_divide(result, LN_2); }
    return result;
}
