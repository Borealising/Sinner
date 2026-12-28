// Realistic shadows: for each pixel of the scene, its place in the world (depth), then what the light sees there.
// Two maps seen from the light: the scenery (wide, kept while nothing moves) and the characters (tight around them, so fine).
struct Map {
    sun: mat4x4<f32>,      // world -> map: xy in texels, z depth (1 = near the light)
    size: vec4<f32>,       // world height of a depth of 1; side of a texel; margin in depth; margin along the normal (world)
    relief: vec4<f32>,     // height that casts a full shadow; strength; side of the map in texels; 1 = map in use
};
struct Setting {
    world: mat4x4<f32>,    // (x, y, w, 1) of the clipping space -> world
    maps: array<Map, 2>,   // 0: scenery, 1: characters
    to: vec4<f32>,       // direction towards the light; w: strength
    tint: vec4<f32>,     // colour of the full shadow
    zone: vec4<f32>,       // where the scenery casts shadows: centre and radius (world); they fade out before the edge of the map
    z: vec4<f32>,          // depth = z.x + z.y / w; z.z: 1 = the characters also receive the shadows
};
@group(0) @binding(0) var<uniform> r: Setting;
@group(0) @binding(1) var scene: texture_2d<f32>;
@group(0) @binding(2) var map: texture_2d<f32>;
@group(0) @binding(3) var actors_v: texture_2d<f32>;

// Depth of the scenery alone, shiny and transparent floors included: the game draws them after the characters.
@group(0) @binding(4) var floors: texture_2d<f32>;

// OpenGL ES calls a depth texture unreadable unless its filter is "nearest", and only a sampler sets that here:
// without it, PowerVR reads 0 everywhere and no shadow is ever drawn.
@group(0) @binding(5) var nearest: sampler;
fn scene_depth(q: vec2<i32>) -> f32 { return textureSampleLevel(scene, nearest, (vec2<f32>(q) + 0.5) / vec2<f32>(textureDimensions(scene)), 0.0).r; }
fn floor_depth(q: vec2<i32>) -> f32 { return textureSampleLevel(floors, nearest, (vec2<f32>(q) + 0.5) / vec2<f32>(textureDimensions(floors)), 0.0).r; }
fn light_depth(k: i32, q: vec2<i32>) -> f32 {
    let uv = (vec2<f32>(q) + 0.5) / r.maps[k].relief.z;
    if (k == 0) { return textureSampleLevel(map, nearest, uv, 0.0).r; }
    return textureSampleLevel(actors_v, nearest, uv, 0.0).r;
}

// The nearest to the camera (greatest depth); without the characters if they do not receive shadow.
fn depth(q: vec2<i32>) -> f32 {
    let d = floor_depth(q);
    if (r.z.z > 0.5) { return max(d, scene_depth(q)); }
    return d;
}

@vertex fn full(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

fn place(p: vec2<i32>) -> vec3<f32> {
    let size_v = vec2<i32>(textureDimensions(scene));
    let q = clamp(p, vec2<i32>(0), size_v - 1);
    let w = r.z.y / (depth(q) - r.z.x);
    let screen = (vec2<f32>(q) + 0.5) / vec2<f32>(size_v) * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return (r.world * vec4<f32>(screen * w, w, 1.0)).xyz;
}

// Nearest neighbour in depth: the normal does not cross the contours.
fn slope_v(a: vec3<f32>, c: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    return select(b - c, c - a, dot(c - a, c - a) < dot(b - c, b - c));
}

struct Surface { position: vec3<f32>, normal: vec3<f32>, read: f32 };

// Where a map sees the surface, and how far the edge of the map is (0: outside).
struct Spot { at: vec3<f32>, slope: vec2<f32>, edge: f32 };
fn spot(k: i32, a: Surface) -> Spot {
    let m = r.maps[k];
    let s = (m.sun * vec4<f32>(a.position + a.normal * m.size.w, 1.0)).xyz;
    // Depth of the surface itself, one texel to the right and one texel down: a wide blur must not see the slope as an obstacle.
    let x = vec3<f32>(m.sun[0].x, m.sun[1].x, m.sun[2].x);
    let y = vec3<f32>(m.sun[0].y, m.sun[1].y, m.sun[2].y);
    let up = max(dot(a.normal, r.to.xyz), 0.2);
    let slope = -vec2<f32>(dot(a.normal, x) / dot(x, x), dot(a.normal, y) / dot(y, y)) / (up * m.size.x);
    let side = m.relief.z;
    var edge = smoothstep(0.01, 0.06, min(min(s.x, s.y), min(side - s.x, side - s.y)) / side) * smoothstep(0.0, 0.05, s.z);
    if (k == 0) {
        // The map moves by steps, this does not: no line that jumps across the picture.
        let d = (a.position - r.zone.xyz) / r.zone.w;
        let h = dot(d, r.to.xyz);
        edge *= (1.0 - smoothstep(0.75, 1.0, length(d - h * r.to.xyz))) * (1.0 - smoothstep(1.0, 1.45, -h));
    }
    return Spot(s, slope, select(edge, 0.0, m.relief.w < 0.5));
}

// Height of the obstacle above the surface at `d` texels, in world units; 0: the light gets through.
fn gap(k: i32, s: Spot, d: vec2<f32>) -> f32 {
    let m = r.maps[k];
    let t = vec2<i32>(floor(s.at.xy + d));
    let g = light_depth(k, t) - s.at.z - dot(s.slope, vec2<f32>(t) + 0.5 - s.at.xy);
    return select(0.0, g * m.size.x, g > m.size.z);
}

fn strength(k: i32, height: f32) -> f32 { let m = r.maps[k].relief; return smoothstep(m.x * 0.25, m.x, height); }

// Points spread evenly on a disc, turned by an angle that changes from one pixel to the next.
fn disc(i: i32, n: f32, turn: f32) -> vec2<f32> {
    let a = f32(i) * 2.399963 + turn;
    return vec2<f32>(cos(a), sin(a)) * sqrt((f32(i) + 0.5) / n);
}

fn hidden(k: i32, a: Surface, turn: f32) -> f32 {
    let s = spot(k, a);
    if (s.edge <= 0.0) { return 0.0; }
    let texel = r.maps[k].size.y;
    // How high is what hides the light: the sun is not a point, a high obstacle has a soft shadow.
    let search = clamp(0.5 / texel, 2.0, 12.0);
    var sum = 0.0;
    var count = 0.0;
    for (var i = 0; i < 16; i++) {
        let h = gap(k, s, disc(i, 16.0, turn) * search);
        if (h > 0.0) { sum += h; count += 1.0; }
    }
    if (count == 0.0) { return 0.0; }
    let width = clamp(0.035 * sum / count / texel, 1.5, 12.0);
    var dark = 0.0;
    for (var i = 0; i < 32; i++) { dark += strength(k, gap(k, s, disc(i, 32.0, turn) * width)); }
    return dark / 32.0 * s.edge * r.maps[k].relief.y;
}

fn shade(a: Surface, scenery: f32, actors: f32) -> vec4<f32> {
    let dark = (1.0 - (1.0 - scenery) * (1.0 - actors)) * a.read * r.to.w;
    return vec4<f32>(mix(vec3<f32>(1.0), r.tint.rgb, dark), 1.0);
}

// A character in front of the scenery keeps its picture.
fn covered(p: vec2<i32>, seen: f32) -> bool {
    let front = scene_depth(p);
    return front > 0.0 && r.z.y / (front - r.z.x) < r.z.y / (seen - r.z.x) - 0.12;
}

fn facing(c: vec3<f32>, across: vec3<f32>) -> Surface {
    var n = across / max(length(across), 1e-12);
    let eye = (r.world * vec4<f32>(0.0, 0.0, 0.0, 1.0)).xyz;
    if (dot(n, eye - c) < 0.0) { n = -n; }
    // A face turned away from the light is already dark in the game.
    return Surface(c, n, smoothstep(0.1, 0.5, dot(n, r.to.xyz)));
}

@fragment fn shadow(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(position.xy);
    let seen = depth(p);
    if (seen <= 0.0 || covered(p, seen)) { return vec4<f32>(1.0); }
    let c = place(p);
    let dx = slope_v(place(p - vec2<i32>(1, 0)), c, place(p + vec2<i32>(1, 0)));
    let dy = slope_v(place(p - vec2<i32>(0, 1)), c, place(p + vec2<i32>(0, 1)));
    let a = facing(c, cross(dx, dy));
    if (a.read <= 0.0) { return vec4<f32>(1.0); }
    let turn = 6.283185 * fract(52.9829189 * fract(dot(position.xy, vec2<f32>(0.06711056, 0.00583715))));
    return shade(a, hidden(0, a, turn), hidden(1, a, turn));
}

// Mobile version: 4x4 texels with fixed softness, a third of the depth reads.
fn hidden_light(k: i32, a: Surface) -> f32 {
    let s = spot(k, a);
    if (s.edge <= 0.0) { return 0.0; }
    let q = s.at.xy - 0.5;
    let f = q - floor(q);
    var dark = 0.0;
    for (var j = -1; j <= 2; j++) {
        for (var i = -1; i <= 2; i++) {
            let o = vec2<f32>(f32(i), f32(j)) - f;
            let d = max(vec2<f32>(2.0) - abs(o), vec2<f32>(0.0));
            dark += d.x * d.y * strength(k, gap(k, s, o));
        }
    }
    return dark / 16.0 * s.edge * r.maps[k].relief.y;
}

@fragment fn shadow_light(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = vec2<i32>(position.xy);
    let seen = depth(p);
    if (seen <= 0.0 || covered(p, seen)) { return vec4<f32>(1.0); }
    let c = place(p);
    let a = facing(c, cross(place(p + vec2<i32>(1, 0)) - c, place(p + vec2<i32>(0, 1)) - c));
    if (a.read <= 0.0) { return vec4<f32>(1.0); }
    return shade(a, hidden_light(0, a), hidden_light(1, a));
}
