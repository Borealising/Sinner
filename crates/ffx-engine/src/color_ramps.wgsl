// Gradient palette: `end_value` below the first bound, `start_data` beyond the second, blended between the two.
struct Ramp { start: vec4<f32>, end: vec4<f32>, bounds: vec4<f32> }
@group(0) @binding(0) var indices: texture_2d<f32>;
@group(0) @binding(1) var<uniform> r: Ramp;

@vertex fn vertex_v(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment fn fragment(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let i = round(textureLoad(indices, vec2<i32>(p.xy), 0).r * 255.0);
    let t = select(clamp((i - r.bounds.x) / max(r.bounds.y - r.bounds.x, 1.0), 0.0, 1.0), 1.0, i >= r.bounds.y);
    return floor(mix(r.end, r.start, t) + 0.001) / 255.0;
}
