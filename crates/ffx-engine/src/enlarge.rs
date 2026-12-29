//! Title screen and logos: these pictures are drawn for 512 columns. They are enlarged once, when they are loaded, with
//! crisp outlines instead of the blur of the GPU filter.
//!
//! A bicubic enlargement gives smooth outlines; the transition between the two colours of each outline is then narrowed.
//! Low contrasts (gradients, dithering) are left as they are: no visible step, no invented detail.
use crate::map::Image;

/// Enlargement on each side.
const FACTOR: usize = 4;
/// Share of the original width kept by an outline.
const NARROW: f32 = 0.42;
/// Contrast (0..255) from which an outline starts to be narrowed, and from which it is completely.
const CONTRAST: [f32; 2] = [20.0, 70.0];

/// Weights of the four neighbours (Catmull-Rom) at each position inside a source pixel.
fn weights() -> [(isize, [f32; 4]); FACTOR] {
    std::array::from_fn(|k| {
        let x = (k as f32 + 0.5) / FACTOR as f32 - 0.5;
        let (first, t) = (x.floor() as isize, x - x.floor());
        (first - 1, [t * (-0.5 + t * (1.0 - 0.5 * t)), 1.0 + t * t * (1.5 * t - 2.5), t * (0.5 + t * (2.0 - 1.5 * t)), t * t * (0.5 * t - 0.5)])
    })
}

/// Value of an outline narrowed between the extremes of its neighbourhood.
fn narrowed(value: f32, low: f32, high: f32) -> f32 {
    let range = high - low;
    let strength = ((range - CONTRAST[0]) / (CONTRAST[1] - CONTRAST[0])).clamp(0.0, 1.0);
    if strength == 0.0 { return value; }
    let t = (((value - low) / range - 0.5) / NARROW + 0.5).clamp(0.0, 1.0);
    value + strength * (low + range * t - value)
}

/// Line of four channels enlarged sideways.
type Line = Vec<[f32; 4]>;

fn wide_line(source: &[[f32; 4]], weights: &[(isize, [f32; 4]); FACTOR]) -> Line {
    let last = source.len() as isize - 1;
    let mut line = Vec::with_capacity(source.len() * FACTOR);
    for x in 0..source.len() as isize {
        for (first, w) in weights {
            let near: [[f32; 4]; 4] = std::array::from_fn(|k| source[(x + first + k as isize).clamp(0, last) as usize]);
            line.push(std::array::from_fn(|c| {
                let value = (0..4).map(|k| near[k][c] * w[k]).sum::<f32>();
                let (low, high) = near.iter().fold((f32::MAX, f32::MIN), |(l, h), n| (l.min(n[c]), h.max(n[c])));
                narrowed(value.clamp(low, high), low, high)
            }));
        }
    }
    line
}

/// The same picture, `FACTOR` times larger on each side.
pub fn crisp(image: &Image) -> Image {
    let (width, height) = (image.width_value as usize, image.height_value as usize);
    if width == 0 || height == 0 || image.rgba.len() < 4 * width * height { return Image { width_value: image.width_value, height_value: image.height_value, rgba: image.rgba.clone(), key_value: Default::default(), name_value: None }; }
    let weights = weights();
    // Colours weighted by the alpha: the hidden colour of transparent pixels must not tint the outlines.
    let lines: Vec<Line> = image.rgba.chunks_exact(4 * width).take(height).map(|row| {
        let source: Line = row.chunks_exact(4).map(|p| { let a = p[3] as f32 / 255.0; [p[0] as f32 * a, p[1] as f32 * a, p[2] as f32 * a, p[3] as f32] }).collect();
        wide_line(&source, &weights)
    }).collect();
    let mut rgba = Vec::with_capacity(4 * width * height * FACTOR * FACTOR);
    let last = height as isize - 1;
    for y in 0..height as isize {
        for (first, w) in &weights {
            let near: [&Line; 4] = std::array::from_fn(|k| &lines[(y + first + k as isize).clamp(0, last) as usize]);
            for x in 0..width * FACTOR {
                let p: [f32; 4] = std::array::from_fn(|c| {
                    let v: [f32; 4] = std::array::from_fn(|k| near[k][x][c]);
                    let value = v[0] * w[0] + v[1] * w[1] + v[2] * w[2] + v[3] * w[3];
                    let (low, high) = (v[0].min(v[1]).min(v[2]).min(v[3]), v[0].max(v[1]).max(v[2]).max(v[3]));
                    narrowed(value.clamp(low, high), low, high)
                });
                let a = p[3] / 255.0;
                let color = |v: f32| if a > 0.0 { (v / a).clamp(0.0, 255.0).round() as u8 } else { 0 };
                rgba.extend([color(p[0]), color(p[1]), color(p[2]), p[3].round() as u8]);
            }
        }
    }
    Image { width_value: (width * FACTOR) as u32, height_value: (height * FACTOR) as u32, rgba, key_value: Default::default(), name_value: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: u32, f: impl Fn(u32) -> [u8; 4]) -> Image {
        Image { width_value: width, height_value: 4, rgba: (0..4 * width).flat_map(|i| f(i % width)).collect(), key_value: Default::default(), name_value: None }
    }

    #[test]
    fn outlines_and_flat_areas() {
        let edge = crisp(&picture(8, |x| if x < 4 { [0, 0, 0, 128] } else { [255, 255, 255, 128] }));
        assert_eq!((edge.width_value, edge.height_value, edge.rgba.len()), (32, 16, 4 * 32 * 16));
        // Flat on both sides, at most two intermediate pixels, never outside the two colours.
        assert!((0..32).all(|x| edge.rgba[4 * x + 3] == 128));
        assert!((0..15).all(|x| edge.rgba[4 * x] == 0) && (17..32).all(|x| edge.rgba[4 * x] == 255));
        // A soft gradient stays a gradient.
        let soft = crisp(&picture(8, |x| [10 * x as u8, 0, 0, 255]));
        assert!((1..32).all(|x| (0..=4).contains(&(soft.rgba[4 * x] as i32 - soft.rgba[4 * x - 4] as i32))));
    }
}
