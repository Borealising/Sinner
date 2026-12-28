// Effects: one quad per instance, corners already in clip space; game modulation (128 = 1.0).
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var filter_v: sampler;

// True for the draws that write the depth: a zero-alpha pixel is rejected (the game's TEST_1: alpha > 0).
override WRITE: bool = false;

struct Passage {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // Distance fog: colour, then the share of that colour.
    @location(2) mist: vec4<f32>,
}

@vertex
fn vertex_v(@builtin(vertex_index) i: u32,
          @location(0) c0: vec4<f32>, @location(1) c1: vec4<f32>, @location(2) c2: vec4<f32>, @location(3) c3: vec4<f32>,
          @location(4) uv01: vec4<f32>, @location(5) uv23: vec4<f32>,
          @location(6) t0: vec4<f32>, @location(7) t1: vec4<f32>, @location(8) t2: vec4<f32>, @location(9) t3: vec4<f32>,
          @location(10) mist: vec4<f32>, @location(11) parts: vec4<f32>) -> Passage {
    var corners = array<vec4<f32>, 4>(c0, c1, c2, c3);
    var uv = array<vec2<f32>, 4>(uv01.xy, uv01.zw, uv23.xy, uv23.zw);
    var tints = array<vec4<f32>, 4>(t0, t1, t2, t3);
    return Passage(corners[i], uv[i], tints[i] * (255.0 / 128.0), vec4<f32>(mist.rgb, parts[i]));
}

// GS colour and alpha: texel x modulation, alpha coded 128 = 1.0 (up to 2.0).
fn module_gs(e: Passage) -> vec4<f32> {
    let t = textureSample(image, filter_v, e.uv);
    if WRITE && t.a * 255.0 * e.color.a < 0.99 { discard; }
    return vec4<f32>(mix(min(t.rgb * e.color.rgb, vec3<f32>(1.0)), e.mist.rgb, e.mist.a), t.a * (255.0 / 128.0) * e.color.a);
}

// The game computes in integers and truncates: colour = texel x modulation / 128, then x alpha / 128. Without this, the nearly
// black edges of the glows each add one level and draw a rectangle.
fn addition_integer(e: Passage) -> vec3<f32> {
    let t = textureSample(image, filter_v, e.uv) * 255.0;
    let c = floor(mix(min(floor(t.rgb * e.color.rgb + 0.01), vec3<f32>(255.0)), e.mist.rgb * 255.0, e.mist.a) + 0.01);
    let a = floor(t.a * e.color.a + 0.01);
    if WRITE && a == 0.0 { discard; }
    return floor(c * a / 128.0 + 0.01) / 255.0;
}

// Additive / subtractive: the alpha (which exceeds 1) is applied here, the blend adds as is.
@fragment
fn additive(e: Passage) -> @location(0) vec4<f32> {
    return vec4<f32>(addition_integer(e), 1.0);
}

@fragment
fn alpha(e: Passage) -> @location(0) vec4<f32> {
    let c = module_gs(e);
    return vec4<f32>(c.rgb, min(c.a, 1.0));
}

// Game alpha beyond 1 (up to 255/128): a * colour - (a - 1) * background, in three passes bounded to [0, 1].
// 1: background x |1 - a|; 2: layer - background where a > 1; 3: adds the layer (a <= 1) or what exceeded 1 in pass 2.
fn clamp_v(e: Passage) -> vec4<f32> {
    let c = module_gs(e);
    return vec4<f32>(c.rgb, min(c.a, 255.0 / 128.0));
}

@fragment
fn strong_background(e: Passage) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(abs(1.0 - clamp_v(e).a)), 1.0);
}

@fragment
fn strong_removal(e: Passage) -> @location(0) vec4<f32> {
    let c = clamp_v(e);
    if c.a <= 1.0 { discard; }
    return vec4<f32>(c.rgb * c.a, 1.0);
}

@fragment
fn strong_addition(e: Passage) -> @location(0) vec4<f32> {
    let c = clamp_v(e);
    let v = c.rgb * c.a;
    return vec4<f32>(select(max(v - 1.0, vec3<f32>(0.0)), v, c.a <= 1.0), 1.0);
}

// Previous image added or subtracted; the opacity comes from the modulation alone.
@fragment
fn screen_add(e: Passage) -> @location(0) vec4<f32> {
    let t = textureSample(image, filter_v, e.uv);
    return vec4<f32>(min(t.rgb * e.color.rgb, vec3<f32>(1.0)) * e.color.a, 1.0);
}

// Image already drawn, modulated; the opacity comes from the modulation alone.
@fragment
fn refraction(e: Passage) -> @location(0) vec4<f32> {
    let t = textureSample(image, filter_v, e.uv);
    return vec4<f32>(min(t.rgb * e.color.rgb, vec3<f32>(1.0)), min(e.color.a, 1.0));
}

// ALPHA 0x41: background + (background - layer) * a = (background - layer * a / (1 + a)) * (1 + a), each pass bounded to [0, 1] like the total.
@fragment
fn gap_removal(e: Passage) -> @location(0) vec4<f32> {
    let c = module_gs(e);
    return vec4<f32>(c.rgb * c.a / (1.0 + c.a), 1.0);
}

@fragment
fn gap_gain(e: Passage) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(min(module_gs(e).a, 1.0)), 1.0);
}
