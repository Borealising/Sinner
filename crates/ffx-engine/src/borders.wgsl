// Sides of a 4:3 image shown in 16:9: the image itself, mirrored at the edge, very blurred and darkened.
struct Frame {
    image: vec4<f32>, // rectangle of the image in the target, uv 0..1 (y downwards)
    edges: vec4<f32>, // left and right of the area to fill; z: 1 = target flipped (OpenGL screen); w: 1 = title screen, 2 = logo on a plain background
};
@group(0) @binding(0) var<uniform> c: Frame;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var filter_v: sampler;

struct Output {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) far: f32, // 0 at the image, 1 at the screen edge
    @location(2) title: f32,
};

@vertex fn full_vertex(@builtin(vertex_index) i: u32) -> Output {
    let corner = vec2<f32>(f32((i & 1u) * 2u), f32((i >> 1u) * 2u));
    var s: Output;
    s.position = vec4<f32>(corner.x * 2.0 - 1.0, 1.0 - corner.y * 2.0, 0.0, 1.0);
    s.uv = corner;
    s.far = 0.0;
    s.title = 0.0;
    return s;
}

// Reduction: average of 16 reads spread over the destination pixel.
@fragment fn fragment_reduce(s: Output) -> @location(0) vec4<f32> {
    let step_v = vec2<f32>(1.0 / 128.0, 1.0 / 96.0);
    var t = vec3<f32>(0.0);
    for (var k = 0u; k < 16u; k++) {
        let d = (vec2<f32>(f32(k & 3u), f32(k >> 2u)) - 1.5) * 0.25;
        t += textureSampleLevel(source, filter_v, s.uv + d * step_v, 0.0).rgb;
    }
    return vec4<f32>(t / 16.0, 1.0);
}

fn blurred(uv: vec2<f32>, step_v: vec2<f32>) -> vec4<f32> {
    var t = vec3<f32>(0.0);
    var total = 0.0;
    for (var k = -5; k <= 5; k++) {
        let weight = exp(-f32(k * k) / 12.5);
        t += textureSampleLevel(source, filter_v, uv + f32(k) * step_v, 0.0).rgb * weight;
        total += weight;
    }
    return vec4<f32>(t / total, 1.0);
}
@fragment fn fragment_through(s: Output) -> @location(0) vec4<f32> { return blurred(s.uv, vec2<f32>(1.0 / 64.0, 0.0)); }
@fragment fn fragment_top(s: Output) -> @location(0) vec4<f32> { return blurred(s.uv, vec2<f32>(0.0, 1.0 / 48.0)); }

// Two rectangles, from the screen edge to the image edge.
@vertex fn sides_vertex(@builtin(vertex_index) i: u32) -> Output {
    var corners = array<vec2<f32>, 6>(vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(0.0, 1.0), vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0));
    let corner = corners[i % 6u];
    let right = i >= 6u;
    // Title screen and logos: the last columns of the image are darker, the sides cover them.
    let inside = select(0.0, 3.0 / 512.0, c.edges.w > 0.5) * c.image.z;
    let couture = select(c.image.x + inside, c.image.x + c.image.z - inside, right);
    let x = mix(couture, select(c.edges.x, c.edges.y, right), corner.x);
    let y = c.image.y + corner.y * c.image.w;
    let gap_v = (abs(x - couture) + inside) / c.image.z;
    var s: Output;
    s.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - mix(y, 1.0 - y, c.edges.z) * 2.0, 0.0, 1.0);
    s.uv = vec2<f32>(select(gap_v, 1.0 - gap_v, right), corner.y);
    s.far = corner.x;
    s.title = c.edges.w;
    return s;
}

// Title screen, read from the image itself: the metal band goes on as its reflection, every line and flat area as its last pixel.
const BAND: vec2<f32> = vec2<f32>(0.1625, 0.4935);
const CLEAR: f32 = 0.174;
@fragment fn fragment_sides(s: Output) -> @location(0) vec4<f32> {
    if (s.title > 0.5) {
        if (s.title < 1.5 && s.uv.y > BAND.x && s.uv.y < BAND.y) {
            // A logo overlaps the first lines of the band: the lines below replace them. Away from the seam, the
            // reflection is turned upside down, so that no symmetry shows.
            let y = select(s.uv.y, 2.0 * CLEAR - s.uv.y, s.uv.y < CLEAR);
            let near = textureSampleLevel(source, filter_v, vec2<f32>(s.uv.x, y), 0.0).rgb;
            let turned = textureSampleLevel(source, filter_v, vec2<f32>(s.uv.x, BAND.y + CLEAR - y), 0.0).rgb;
            let gap_v = min(s.uv.x, 1.0 - s.uv.x);
            return vec4<f32>(mix(near, turned, smoothstep(0.008, 0.09, gap_v)), 1.0);
        }
        let x = select(3.5 / 512.0, 1.0 - 3.5 / 512.0, s.uv.x > 0.5);
        return vec4<f32>(textureSampleLevel(source, filter_v, vec2<f32>(x, s.uv.y), 0.0).rgb, 1.0);
    }
    let edge_v = textureSampleLevel(source, filter_v, s.uv, 0.0).rgb;
    // A white background (logos, lightning) stays white up to the screen edge.
    let white = smoothstep(0.8, 0.98, min(edge_v.r, min(edge_v.g, edge_v.b)));
    let color = edge_v * mix(mix(0.7, 0.4, s.far), 1.0, white);
    // Half-level noise: no visible steps in a gradient this smooth.
    let noise_v = fract(52.9829189 * fract(dot(floor(s.position.xy), vec2<f32>(0.06711056, 0.00583715)))) - 0.5;
    return vec4<f32>(color + noise_v / 255.0, 1.0);
}
