// Uniform function arithmetic rounds products before additions
fn pattern_product(a: f32, b: f32) -> f32 {
    // Keep a preceding scale from folding into this product on software Vulkan
    // Negative zero preserves the product sign. Observe the exponent before the next sum
    return value_flush1(fma(a, b, -0.0));
}

fn pattern_trig(angle: f32, cosine: bool) -> f32 {
    // Match the CPU sine polynomial on the folded quarter turn
    const INV_TAU = 0.15915494;
    const LINEAR = 1.5707964;
    const CUBIC = -0.6459641;
    const QUINTIC = 0.079692625;
    const SEPTIC = -0.0045249746;

    let turns = pattern_product(angle, INV_TAU) + select(0.25, 0.5, cosine);
    let x = fma(4.0, abs(turns - round(turns)), -1.0);
    let square = x * x;
    let cube = x * square;
    let fifth = cube * square;
    let seventh = fifth * square;
    let first = pattern_product(x, LINEAR);
    let third = pattern_product(cube, CUBIC);
    let fifth_term = pattern_product(fifth, QUINTIC);
    let seventh_term = pattern_product(seventh, SEPTIC);
    return ((first + third) + fifth_term) + seventh_term;
}

// One bit of error before floor or modulo can change a whole tile
fn pattern_divide(a: f32, b: f32) -> f32 {
    const FRACTION_BITS = 23u;
    const EXPONENT_BIAS = 127;
    const EXPONENT_MASK = 255u;
    const IMPLICIT_BIT = 1u << FRACTION_BITS;
    const SIGN_BIT = 0x80000000u;

    let bits = bitcast<vec2u>(vec2f(a, b));
    let powers = (bits >> vec2u(FRACTION_BITS)) & vec2u(EXPONENT_MASK);
    let mantissa = (bits & vec2u(IMPLICIT_BIT - 1u)) | vec2u(IMPLICIT_BIT);
    let normalize = u32(mantissa.x < mantissa.y);
    let exponent = i32(powers.x) - i32(powers.y) + EXPONENT_BIAS - i32(normalize);
    if any(powers == vec2u(0u)) || any(powers == vec2u(EXPONENT_MASK)) || exponent <= 0 || exponent >= i32(EXPONENT_MASK) {
        return a / b;
    }

    // Estimate a 24-bit quotient with a normalized divisor, then correct in integer space
    let numerator = mantissa.x << normalize;
    let denominator = mantissa.y;
    let estimate = u32(round((f32(numerator) / f32(denominator)) * f32(IMPLICIT_BIT)));

    // Both products wrap modulo 2^32. Their difference is only a few 24-bit divisors
    let remainder = i32((numerator << FRACTION_BITS) - estimate * denominator);
    let correction = i32(round(f32(remainder) / f32(denominator)));
    let candidate = estimate + u32(correction);

    // Resolve a possible rounding boundary from the exact residual, ties to even
    let residual = remainder - correction * i32(denominator);
    let twice = u32(abs(residual)) * 2u;
    let adjust = twice > denominator || (twice == denominator && (candidate & 1u) != 0u);
    let quotient = select(candidate, candidate + select(1u, 0xffffffffu, residual < 0), adjust);
    let sign = (bits.x ^ bits.y) & SIGN_BIT;
    return bitcast<f32>(sign | ((u32(exponent - 1) << FRACTION_BITS) + quotient));
}

fn pattern_atan2(v: vec2f) -> f32 {
    let pi = 3.141592653589793;
    let half_pi = 1.5707963267948966;
    let x = value_flush1(v.x);
    let y = value_flush1(v.y);
    if x == 0.0 { return select(select(0.0, -half_pi, y < 0.0), half_pi, y > 0.0); }
    let horizontal = abs(x) >= abs(y);
    let ratio = value_flush1(pattern_divide(min(abs(x), abs(y)), max(abs(x), abs(y))));
    let square = ratio * ratio;
    let cube = square * ratio;
    let fourth = square * square;
    let first = pattern_product(ratio, 1.00249) + pattern_product(square, -0.0123825);
    let octant = (first + pattern_product(cube, -0.347313)) + pattern_product(fourth, 0.142604);
    let angle = select(select(half_pi - octant, half_pi + octant, x < 0.0), select(octant, pi - octant, x < 0.0), horizontal);
    return select(angle, -angle, y < 0.0 && angle > 0.0);
}
