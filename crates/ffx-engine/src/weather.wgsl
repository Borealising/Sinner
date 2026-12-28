// Lens halos: quads of the effects layer, alpha multiplied by the VISIBLE share of the source.
// The scene's depth is read here (vertex), in a pass that does not attach it (OpenGL ES 3).
@group(0) @binding(0) var depth: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler; // without it OpenGL ES may read 0 from a depth texture (PowerVR)
@group(1) @binding(0) var image: texture_2d<f32>;
@group(1) @binding(1) var filter_v: sampler;

struct Passage {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
}

// Share of the rectangle measured by the game where the source is in front of the scene. `source`: xy in normalised coordinates,
// z depth (grows when approaching); `rect`: normalised half-sides, measurement points in x and y (0: no measurement).
fn visible(source: vec4<f32>, rect: vec4<f32>) -> f32 {
    let nx = i32(rect.z);
    let ny = i32(rect.w);
    if nx <= 0 || ny <= 0 { return 1.0; }
    let size_v = vec2<f32>(textureDimensions(depth));
    var n = 0.0;
    for (var j = 0; j < ny; j++) {
        for (var i = 0; i < nx; i++) {
            let p = source.xy + ((vec2<f32>(f32(i), f32(j)) + 0.5) / rect.zw * 2.0 - 1.0) * rect.xy;
            // Off the screen: counts as masked, like the game's window.
            if abs(p.x) >= 1.0 || abs(p.y) >= 1.0 { continue; }
            let t = vec2<i32>(vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5) * size_v);
            if textureSampleLevel(depth, nearest, (vec2<f32>(t) + 0.5) / size_v, 0.0).x < source.z { n += 1.0; }
        }
    }
    return n / f32(nx * ny);
}

@vertex
fn vertex_v(@builtin(vertex_index) i: u32,
          @location(0) c0: vec4<f32>, @location(1) c1: vec4<f32>, @location(2) c2: vec4<f32>, @location(3) c3: vec4<f32>,
          @location(4) uv01: vec4<f32>, @location(5) uv23: vec4<f32>,
          @location(6) t0: vec4<f32>, @location(7) t1: vec4<f32>, @location(8) t2: vec4<f32>, @location(9) t3: vec4<f32>,
          @location(10) source: vec4<f32>, @location(11) rect: vec4<f32>) -> Passage {
    var corners = array<vec4<f32>, 4>(c0, c1, c2, c3);
    var uv = array<vec2<f32>, 4>(uv01.xy, uv01.zw, uv23.xy, uv23.zw);
    var tints = array<vec4<f32>, 4>(t0, t1, t2, t3);
    var color = tints[i] * (255.0 / 128.0);
    let part = visible(source, rect);
    color.a *= part;
    var position = corners[i];
    // Source fully masked: degenerate quad, no pixel.
    if part <= 0.0 { position = vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    return Passage(position, uv[i], color);
}

fn module_gs(e: Passage) -> vec4<f32> {
    let t = textureSample(image, filter_v, e.uv);
    return vec4<f32>(min(t.rgb * e.color.rgb, vec3<f32>(1.0)), t.a * (255.0 / 128.0) * e.color.a);
}

// The game computes in integers and truncates: colour = texel x modulation / 128, then x alpha / 128. Without this, the nearly
// black edges of the glows each add one level and draw a rectangle.
fn addition_integer(e: Passage) -> vec3<f32> {
    let t = textureSample(image, filter_v, e.uv) * 255.0;
    let c = min(floor(t.rgb * e.color.rgb + 0.01), vec3<f32>(255.0));
    let a = floor(t.a * e.color.a + 0.01);
    return floor(c * a / 128.0 + 0.01) / 255.0;
}

@fragment
fn additive(e: Passage) -> @location(0) vec4<f32> {
    return vec4<f32>(addition_integer(e), 1.0);
}

@fragment
fn alpha(e: Passage) -> @location(0) vec4<f32> {
    let c = module_gs(e);
    return vec4<f32>(c.rgb, min(c.a, 1.0));
}
