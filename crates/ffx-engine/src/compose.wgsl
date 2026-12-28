// One layer of a composed texture: source texture repeated, multiplied by the colour, nearest as in the game.
@group(0) @binding(0) var source: texture_2d<f32>;

struct Corner {
    @builtin(position) place: vec4<f32>,
    @location(0) @interpolate(flat) texels: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) weight: vec2<f32>,
}

@vertex fn vertex_v(@location(0) p: vec2<f32>, @location(1) texels: vec4<f32>, @location(2) color: vec4<f32>, @location(3) weight: vec2<f32>) -> Corner {
    return Corner(vec4<f32>(p, 0.0, 1.0), texels, color, weight);
}

@fragment fn fragment(c: Corner) -> @location(0) vec4<f32> {
    let t = vec2<i32>(floor(c.place.xy * c.texels.xy) + c.texels.zw) % vec2<i32>(textureDimensions(source));
    // 128 = 1 for the game's colour and alpha.
    let v = min(floor(textureLoad(source, t, 0) * 255.0 + 0.5) * c.color / 128.0, vec4<f32>(255.0));
    let weight = select(c.weight.x, v.a / 128.0, c.weight.x < 0.0);
    let rgb = v.rgb / 255.0 * select(1.0, weight, c.weight.y > 0.5);
    return vec4<f32>(rgb, min(weight, 1.0));
}
