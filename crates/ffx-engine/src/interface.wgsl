// Game interface: quads in logical 512x416 coordinates, texture x colour (1.0 coded 128 in the data).
struct Screen { size_v: vec4<f32> };   // xy: logical screen, z: width fraction (1 in 4:3)
@group(0) @binding(0) var<uniform> screen: Screen;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var filter_v: sampler;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) logical: vec2<f32>,
    @location(3) @interpolate(flat) slice: vec4<f32>,
    @location(4) @interpolate(flat) bounds: vec4<f32>,
};

@vertex fn vertex_v(@location(0) p: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>, @location(3) slice: vec4<i32>, @location(4) bounds: vec4<f32>, @location(5) z: f32) -> Output {
    var s: Output;
    s.position = vec4<f32>((p.x * 2.0 / screen.size_v.x - 1.0) * screen.size_v.z, 1.0 - p.y * 2.0 / screen.size_v.y, z, 1.0);
    s.uv = uv;
    s.color = c;
    s.logical = p;
    s.slice = vec4<f32>(slice);
    s.bounds = bounds;
    return s;
}

fn color(s: Output) -> vec4<f32> {
    let t = textureSample(image, filter_v, clamp(s.uv, s.bounds.xy, s.bounds.zw));
    let k = 255.0 / 128.0;
    let a = min(t.a * s.color.a * k * k, 1.0);
    // No `discard` (it hinders the elimination of hidden pixels): both blends multiply by the alpha,
    // a zero output leaves the target as it is.
    if (any(s.logical < s.slice.xy) || any(s.logical >= s.slice.zw)) { return vec4<f32>(0.0); }
    return vec4<f32>(min(t.rgb * s.color.rgb * k, vec3<f32>(1.0)), a);
}

// Painted scenery: a transparent pixel writes no depth (the game's alpha test != 0).
@fragment fn fragment_deep(s: Output) -> @location(0) vec4<f32> {
    let c = color(s);
    if (c.a < 1.0 / 128.0) { discard; }
    return c;
}

@fragment
fn fragment(s: Output) -> @location(0) vec4<f32> { return color(s); }
