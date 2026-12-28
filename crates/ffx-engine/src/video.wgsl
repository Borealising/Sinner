// Cutscenes: Y, Cb, Cr planes (R8) -> colour, scaled by the quad.
// The same integer operations as ImageYuv::to_rgba (the PS2's IPU, `yuv2rgb_reference` of PCSX2),
// done in floats: all the products are exact and `floor` gives the arithmetic shift.

struct Frame {
    rect: vec4<f32>, // corners in clip coordinates: left, top, right, bottom
    recipe: vec4<u32>, // see `Recipe` (video.rs)
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var plan_y: texture_2d<f32>;
@group(0) @binding(2) var plan_cb: texture_2d<f32>;
@group(0) @binding(3) var plan_cr: texture_2d<f32>;
@group(0) @binding(4) var filter_y: sampler;
@group(0) @binding(5) var filter_chroma: sampler;
// Next image of the disc.
@group(0) @binding(6) var next_y: texture_2d<f32>;
@group(0) @binding(7) var next_cb: texture_2d<f32>;
@group(0) @binding(8) var next_cr: texture_2d<f32>;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn video_vertex(@builtin(vertex_index) i: u32) -> Output {
    let corner = vec2<f32>(f32(i & 1u), f32(i >> 1u));
    var s: Output;
    s.position = vec4<f32>(mix(frame.rect.xy, frame.rect.zw, corner), 0.0, 1.0);
    s.uv = corner;
    return s;
}

// Whether a line comes out on the same side as its two neighbours: the comb of two mixed instants.
fn comb_filter(c: f32, top: f32, bottom: f32) -> f32 {
    let gap_v = select(0.0, min(abs(c - top), abs(c - bottom)), (c - top) * (c - bottom) > 0.0);
    return gap_v - 0.5 * abs(top - bottom);
}

// The original film, 30 images per second, is spread by lines over the 25 of the PAL disc: three images in five mix
// two instants. The lines of the wanted instant are kept; the others come from the next disc image (`t2`), or from this one
// where nothing moves. What still makes a comb is redone from its neighbours.
fn plan(t: texture_2d<f32>, t2: texture_2d<f32>, f: sampler, uv: vec2<f32>) -> f32 {
    let recipe = frame.recipe.x;
    if (recipe == 0u) { return textureSampleLevel(t, f, uv, 0.0).r * 255.0; }
    let h = f32(textureDimensions(t).y);
    let y = uv.y * h - 0.5;
    let low = floor(y + 0.001);
    let rank_impair = abs(low - 2.0 * floor(low / 2.0)) > 0.5;
    // Is the line above the point to be redone? Two neighbouring lines have opposite parities: only one of them is.
    let over = rank_impair != (recipe == 2u);
    let line_v = select(low + 1.0, low, over);
    let c = textureSampleLevel(t, f, vec2<f32>(uv.x, (line_v + 0.5) / h), 0.0).r * 255.0;
    let u = textureSampleLevel(t, f, vec2<f32>(uv.x, (line_v - 0.5) / h), 0.0).r * 255.0;
    let d = textureSampleLevel(t, f, vec2<f32>(uv.x, (line_v + 1.5) / h), 0.0).r * 255.0;
    var chosen = c;
    if (recipe == 3u) {
        let s = textureSampleLevel(t2, f, vec2<f32>(uv.x, (line_v + 0.5) / h), 0.0).r * 255.0;
        chosen = mix(c, s, smoothstep(-4.0, 1.0, comb_filter(c, u, d) - comb_filter(s, u, d)));
    }
    let refaite = mix(chosen, (u + d) * 0.5, smoothstep(3.0, 10.0, comb_filter(chosen, u, d)));
    let k = clamp(y - low, 0.0, 1.0);
    return select(mix(u, refaite, k), mix(refaite, d, k), over);
}

// Colour is not split by lines: the disc's is the average of the two instants. Between two disc images, the average
// of the two falls on the instant of the stitched image.
fn tint(t: texture_2d<f32>, t2: texture_2d<f32>, uv: vec2<f32>) -> f32 {
    let c = textureSampleLevel(t, filter_chroma, uv, 0.0).r;
    if (frame.recipe.x != 3u) { return c * 255.0; }
    return (c + textureSampleLevel(t2, filter_chroma, uv, 0.0).r) * 127.5;
}

// Colour 0..255 of the point, from the 0..255 values of the planes.
fn color(plans: vec3<f32>) -> vec3<f32> {
    let y = floor(plans.x + 0.5);
    let cb = floor(plans.y + 0.5) - 128.0;
    let cr = floor(plans.z + 0.5) - 128.0;
    let lum = floor(149.0 * max(y - 16.0, 0.0) / 64.0);
    let red = floor(204.0 * cr / 64.0);
    let green = floor(-104.0 * cr / 64.0) + floor(-50.0 * cb / 64.0);
    let blue = floor(258.0 * cb / 64.0);
    let rgb = floor((vec3<f32>(lum + 1.0) + vec3<f32>(red, green, blue)) / 2.0);
    return clamp(rgb, vec3<f32>(0.0), vec3<f32>(255.0));
}

@fragment fn fragment_video(s: Output) -> @location(0) vec4<f32> {
    // Chroma has exactly half the luma: same normalised coordinates.
    let plans = vec3<f32>(plan(plan_y, next_y, filter_y, s.uv), tint(plan_cb, next_cb, s.uv), tint(plan_cr, next_cr, s.uv));
    return vec4<f32>(color(plans) / 255.0, 1.0);
}

// Screen in the scene: complete images, not interlaced. 16-bit output of the IPU (5 bits per channel), GS alpha 128 = opaque.
@fragment fn fragment_film(s: Output) -> @location(0) vec4<f32> {
    let plans = 255.0 * vec3<f32>(textureSampleLevel(plan_y, filter_y, s.uv, 0.0).r, textureSampleLevel(plan_cb, filter_chroma, s.uv, 0.0).r, textureSampleLevel(plan_cr, filter_chroma, s.uv, 0.0).r);
    return vec4<f32>(floor(color(plans) / 8.0) * 8.0 / 255.0, 128.0 / 255.0);
}
