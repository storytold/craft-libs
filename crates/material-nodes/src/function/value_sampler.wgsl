fn value_axis(uv: f32, extent: f32, mode: u32) -> vec3f {
    let bilinear = (mode & 1u) != 0u;
    let repeat = (mode & 2u) != 0u;
    // From 2^23 texels a number holds no fraction of one, so drop the whole repeats as the CPU sampler does
    let scaled = uv * extent;
    let near = select(scaled, (uv - trunc(uv)) * extent, repeat && abs(scaled) >= 8388608.0);
    let coordinate = near - select(0.0, 0.5, bilinear);
    let whole = floor(coordinate);
    let fraction = coordinate - whole;
    if !repeat {
        let first = clamp(whole, -1.0, extent);
        return vec3f(clamp(first, 0.0, extent - 1.0), clamp(first + 1.0, 0.0, extent - 1.0), fraction);
    }
    let previous = !bilinear && scaled < 0.0 && coordinate == whole;
    let first = i32(whole % extent) - i32(previous);
    let mask = i32(extent) - 1;
    return vec3f(f32(first & mask), f32((first + 1) & mask), fraction);
}

fn value_levels(value: vec4f, maximum: f32) -> vec4f {
    if maximum == 0.0 { return value; }
    return round(value * maximum);
}

fn value_from_levels(value: vec4f, scale: vec2f) -> vec4f {
    if scale.x == 0.0 { return value; }
    return value * scale.y;
}

fn value_lerp(a: vec4f, b: vec4f, t: f32) -> vec4f {
    if t == 0.0 { return a; }
    // Match the individually rounded products in the host value sampler.
    let left = value_flush4(a * (1.0 - t));
    let right = value_flush4(b * t);
    return left + right;
}

fn value_gray(value: vec4f) -> f32 {
    return ((value.y + value.z) + value.x) * 0.33333334;
}

fn value_flush1(value: f32) -> f32 {
    let bits = bitcast<u32>(value);
    return select(bitcast<f32>(bits & 0x80000000u), value, (bits & 0x7f800000u) != 0u);
}

fn value_flush2(value: vec2f) -> vec2f {
    return vec2f(value_flush1(value.x), value_flush1(value.y));
}

fn value_flush3(value: vec3f) -> vec3f {
    return vec3f(value_flush2(value.xy), value_flush1(value.z));
}

fn value_flush4(value: vec4f) -> vec4f {
    return vec4f(value_flush3(value.xyz), value_flush1(value.w));
}
