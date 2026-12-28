struct View {
    clip: mat4x4<f32>,      // map world -> clipping space
    fog: vec4<f32>,  // rgb, floor (0..1)
    slope_v: vec4<f32>,       // x: slope per unit of w
    factor: vec4<f32>,     // scene tint: vertex colour * factor + addition
    addition: vec4<f32>,
};
@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var filter_v: sampler;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) mist: f32,
};

@vertex fn vertex_v(@location(0) p: vec3<f32>, @location(1) uv: vec2<f32>, @location(2) c: vec4<f32>) -> Output {
    var s: Output;
    s.position = view.clip * vec4<f32>(p, 1.0);
    s.uv = uv;
    s.color = clamp(c * view.factor + view.addition, vec4<f32>(0.0), vec4<f32>(1.0));
    s.mist = clamp(1.0 + s.position.w * view.slope_v.x, view.fog.w, 1.0);
    return s;
}

// Two entry points rather than an `override` constant: under OpenGL ES, wgpu 24 confuses the variants of one entry point.
@fragment fn fragment(s: Output) -> @location(0) vec4<f32> { return tint(s, textureSample(image, filter_v, s.uv), 1.0); }
@fragment fn fragment_mist(s: Output) -> @location(0) vec4<f32> { return tint(s, textureSample(image, filter_v, s.uv), s.mist); }

// The game's data encode 1.0 as 128: the texture x colour product is therefore doubled.
fn tint(s: Output, t: vec4<f32>, mist: f32) -> vec4<f32> {
    let k = 255.0 / 128.0;
    let a = min(t.a * s.color.a * k, 1.0);
    if (a <= 0.0) { discard; }
    let c = min(t.rgb * s.color.rgb * k, vec3<f32>(1.0));
    return vec4<f32>(mix(view.fog.rgb, c, mist), min(a * k, 1.0));
}
