// Both inputs are finished images in premultiplied linear sRGB.
// The foreground stays at composition resolution when preview size changes.
@group(0) @binding(0) var<uniform> size: vec4<u32>;
@group(0) @binding(1) var<storage, read> video: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> picture: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> output_image: array<vec4<f32>>;

fn sample_picture(xy: vec2<u32>) -> vec4<f32> {
    return picture[xy.y * size.z + xy.x];
}

fn foreground(xy: vec2<u32>) -> vec4<f32> {
    if (all(size.xy == size.zw)) {
        return sample_picture(xy);
    }
    let p = (vec2<f32>(xy) + 0.5) * vec2<f32>(size.zw) / vec2<f32>(size.xy) - 0.5;
    let lo = vec2<u32>(floor(p));
    let hi = min(lo + 1u, size.zw - 1u);
    let f = fract(p);
    let a = mix(sample_picture(lo), sample_picture(vec2<u32>(hi.x, lo.y)), f.x);
    let b = mix(sample_picture(vec2<u32>(lo.x, hi.y)), sample_picture(hi), f.x);
    return mix(a, b, f.y);
}

@compute @workgroup_size(16, 16)
fn over(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= size.xy)) { return; }
    let i = id.y * size.x + id.x;
    let fg = foreground(id.xy);
    output_image[i] = fg + (1.0 - fg.a) * video[i];
}
