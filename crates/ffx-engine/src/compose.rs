//! Textures that the effect scripts compose layer by layer (invocations: scrolling reflections), then carried
//! by the spell's models. The game draws them off the screen on each frame; here one GPU pass per texture.
use crate::effects::{Effects, Sprite, Textures};
use crate::spells::CallSpell;
use crate::Engine;
use std::collections::HashMap;

/// u8 *op_tex_draw_to_frame_packet(packet, Oef2Texture *, destination, test, rank, texel x, texel y, color, blend, fixed)
pub const OP_TEX_DRAW_TO_FRAME: u32 = 0x002c_fa20;
/// Bytes that the game writes into its packet: the function returns the next one.
pub const PACKET: u32 = 0x130;
/// Ranks of the list of these draws (g_OpWotBucket).
const RANKS: i32 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    /// Address of the composed texture, as in the TEX0 of the models.
    pub tbp: u32,
    pub size_value: [u32; 2],
    pub source: u64,
    pub texel: [i32; 2],
    pub color_value: [u8; 4],
    /// Game blend: (A - B) * C + D, two bits each, and fixed value.
    pub blend_value: u8,
    pub fixed: u8,
    rank: i32,
}

/// Game side, at the entry of the function. `arguments`: a1..a7 then the two bytes of the stack.
pub fn note(arguments: [u32; 9], lw: impl Fn(u32) -> u32) -> CallSpell {
    let texture = arguments[0];
    let data_value = [lw(texture), lw(texture + 4), lw(texture + 8)].into_iter().chain(arguments).flat_map(u32::to_le_bytes).collect();
    CallSpell { function: OP_TEX_DRAW_TO_FRAME, object: 0, data_value, copy: Vec::new() }
}

/// Layers of the composed textures made by these calls, in the game's order.
pub fn layers(calls: &[CallSpell]) -> Vec<Layer> {
    let mut v: Vec<Layer> = calls.iter().filter(|a| a.function == OP_TEX_DRAW_TO_FRAME).filter_map(|a| {
        let m = |i: usize| a.data_value.get(4 * i..4 * i + 4).map_or(0, |o| u32::from_le_bytes(o.try_into().unwrap()));
        let size_value = [m(2) >> 16 & 0xff, m(2) >> 24].map(|t| t << 4);
        if size_value.contains(&0) { return None; }
        Some(Layer { tbp: m(4) & 0x3fe0, size_value, source: m(0) as u64 | (m(1) as u64) << 32, texel: [m(7) as i32, m(8) as i32], color_value: m(9).to_le_bytes(),
            blend_value: m(10) as u8, fixed: m(11) as u8, rank: (m(6) as i32).clamp(0, RANKS - 1) })
    }).collect();
    v.sort_by_key(|c| c.rank);
    v
}

/// True if this TEX0 designates a composed texture (direct colours, at its address).
pub fn aim(tex0: u64, tbp: u32) -> bool { tex0 as u32 & 0x3fff == tbp && tex0 >> 20 & 0x3f == 0 }

#[derive(Clone, Copy, PartialEq)]
enum Mode { Replace, AddValue, Module, Mix, Remove }
const MODES: [Mode; 5] = [Mode::Replace, Mode::AddValue, Mode::Module, Mode::Mix, Mode::Remove];

/// Game blend -> mode, and true if the source is multiplied by the weight C.
fn mode(m: u8) -> (Mode, bool) {
    match (m & 3, m >> 2 & 3, m >> 6 & 3) {
        (0, 1, 1) => (Mode::Mix, true),
        (1, 2.., 0) => (Mode::Module, false),
        (2.., 0, 1) => (Mode::Remove, true),
        (0, 2.., 1) => (Mode::AddValue, true),
        (0, 2.., 2..) => (Mode::Replace, true),
        (_, _, 0) => (Mode::Replace, false),
        _ => (Mode::AddValue, true),
    }
}

struct Target { view_value: wgpu::TextureView, size_value: [u32; 2], new_now: bool }
pub struct Compositions {
    tubes: Vec<wgpu::RenderPipeline>, plan: wgpu::BindGroupLayout, sources: HashMap<u64, Option<(wgpu::BindGroup, [u32; 2])>>, targets_value: HashMap<u32, Target>,
    vertices: Option<wgpu::Buffer>,
}
/// Position, texels per pixel, offset, colour, then (fixed weight or -1, source multiplied).
const WORDS: usize = 12;

impl Compositions {
    pub fn new_item(m: &Engine) -> Compositions {
        let d = &m.device;
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("compose"), source: wgpu::ShaderSource::Wgsl(include_str!("compose.wgsl").into()) });
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } }] });
        let disposition = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan], push_constant_ranges: &[] });
        use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as O};
        // Weight in alpha (1 = 128 in the game); the constant rescales it to the game's texture scale.
        let alpha = BlendComponent { src_factor: F::Constant, dst_factor: F::Zero, operation: O::Add };
        let tubes = MODES.map(|mode| {
            let (dst_factor, operation) = match mode {
                Mode::Replace => (F::Zero, O::Add), Mode::AddValue => (F::One, O::Add), Mode::Module => (F::SrcAlpha, O::Add),
                Mode::Mix => (F::OneMinusSrcAlpha, O::Add), Mode::Remove => (F::One, O::ReverseSubtract) };
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: Some("compose"), layout: Some(&disposition),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                    array_stride: 4 * WORDS as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x4, 2 => Float32x4, 3 => Float32x2] }] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview: None, cache: None,
                fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fragment"), compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: crate::FORMAT, write_mask: wgpu::ColorWrites::ALL,
                        blend: Some(wgpu::BlendState { color: BlendComponent { src_factor: F::One, dst_factor, operation }, alpha }) })] }) })
        }).into();
        Compositions { tubes, plan, sources: HashMap::new(), targets_value: HashMap::new(), vertices: None }
    }

    /// To call when the module's textures change.
    pub fn forget(&mut self) { self.sources.clear(); self.targets_value.clear(); }

    /// Composes the textures of the image and gives them to the spell draws that carry them. Before `Effects::prepare`.
    pub fn pose(&mut self, m: &Engine, textures: &Textures, layers: &[Layer], sprites: &[Sprite], effects_value: &mut Effects) {
        self.compose(m, textures, layers);
        let mut placed = std::collections::HashSet::new();
        for s in sprites.iter().filter(|s| s.tex0 >> 20 & 0x3f == 0) {
            if let Some(c) = self.targets_value.get(&(s.tex0 as u32 & 0x3fff)).filter(|_| placed.insert(s.tex0)) { effects_value.pose_image(m, textures, s.tex0, &c.view_value, c.size_value.map(|t| t as f32)); }
        }
    }

    fn compose(&mut self, m: &Engine, textures: &Textures, layers: &[Layer]) {
        if layers.is_empty() { return; }
        let mut bytes_value = Vec::with_capacity(layers.len() * 3 * 4 * WORDS);
        // (destination, source, mode) of each solid triangle.
        let mut drawings = Vec::with_capacity(layers.len());
        for c in layers {
            let plan = &self.plan;
            let source = self.sources.entry(c.source).or_insert_with(|| textures.decode(c.source).map(|i| {
                let t = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: i.width_value, height: i.height_value, depth_or_array_layers: 1 }, mip_level_count: 1,
                    sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
                m.file.write_texture(t.as_image_copy(), &i.rgba, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * i.width_value), rows_per_image: None }, t.size());
                (m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: plan, entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t.create_view(&Default::default())) }] }), [i.width_value, i.height_value])
            }));
            let Some((_, dimensions)) = source else { continue };
            if self.targets_value.get(&c.tbp).is_none_or(|k| k.size_value != c.size_value) {
                let t = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: c.size_value[0], height: c.size_value[1], depth_or_array_layers: 1 }, mip_level_count: 1,
                    sample_count: 1, dimension: wgpu::TextureDimension::D2, format: crate::FORMAT, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] });
                self.targets_value.insert(c.tbp, Target { view_value: t.create_view(&Default::default()), size_value: c.size_value, new_now: true });
            }
            let (mode, multiply) = mode(c.blend_value);
            let weight = if c.blend_value >> 4 & 3 >= 2 { c.fixed as f32 / 128.0 } else { -1.0 };
            let per_pixel = [0, 1].map(|k| dimensions[k] as f32 / c.size_value[k] as f32);
            for corner in [[-1.0f32, 1.0], [3.0, 1.0], [-1.0, -3.0]] {
                let words_value = corner.into_iter().chain(per_pixel).chain([0, 1].map(|k| c.texel[k].rem_euclid(dimensions[k] as i32) as f32))
                    .chain(c.color_value.map(|v| v as f32)).chain([weight, multiply as u32 as f32]);
                bytes_value.extend(words_value.flat_map(f32::to_le_bytes));
            }
            drawings.push((c.tbp, c.source, MODES.iter().position(|v| *v == mode).unwrap()));
        }
        if drawings.is_empty() { return; }
        if self.vertices.as_ref().is_none_or(|s| s.size() < bytes_value.len() as u64) {
            self.vertices = Some(m.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (bytes_value.len() as u64).next_power_of_two(), usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }));
        }
        let vertices = self.vertices.as_ref().unwrap();
        m.file.write_buffer(vertices, 0, &bytes_value);
        let mut e = m.device.create_command_encoder(&Default::default());
        for (tbp, target_value) in self.targets_value.iter_mut().filter(|(t, _)| drawings.iter().any(|d| d.0 == **t)) {
            let load = if std::mem::take(&mut target_value.new_now) { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &target_value.view_value, resolve_target: None, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } })] });
            p.set_blend_constant(wgpu::Color { r: 0.0, g: 0.0, b: 0.0, a: 128.0 / 255.0 });
            p.set_vertex_buffer(0, vertices.slice(..));
            for (n, (_, source, mode)) in drawings.iter().enumerate().filter(|(_, d)| d.0 == *tbp) {
                let Some(Some((links, _))) = self.sources.get(source) else { continue };
                p.set_pipeline(&self.tubes[*mode]);
                p.set_bind_group(0, links, &[]);
                p.draw(3 * n as u32..3 * n as u32 + 3, 0..1);
            }
        }
        m.file.submit([e.finish()]);
    }
}

#[cfg(test)]
mod trials {
    use super::*;
    fn call(tbp: u32, rank: u32, blend_value: u32) -> CallSpell {
        note([0x100, tbp, 3, rank, 0x15, 0xffff_ffff, 0x4080_1030, blend_value, 0], |a| [0xdd30_b4c0, 0x4007_7905, 0x0808_0000][(a as usize - 0x100) / 4])
    }
    #[test]
    fn layers_in_game_order() {
        let v = layers(&[call(0x1b00, 9, 0x09), call(0x1a00, 8, 0x88), call(0x1a00, 8, 0x48)]);
        assert_eq!(v.iter().map(|c| (c.tbp, c.blend_value)).collect::<Vec<_>>(), [(0x1a00, 0x88), (0x1a00, 0x48), (0x1b00, 0x09)]);
        assert_eq!((v[0].size_value, v[0].texel, v[0].color_value, v[0].source), ([128, 128], [21, -1], [0x30, 0x10, 0x80, 0x40], 0x4007_7905_dd30_b4c0));
        assert!(aim(0x5_dc00_9a00, 0x1a00) && !aim(0x5_dc00_9a00, 0x1b00) && !aim(0x4007_7905_dd30_ba00, 0x3a00));
    }
    #[test]
    fn game_blends() {
        assert!(mode(0x88) == (Mode::Replace, true) && mode(0x48) == (Mode::AddValue, true) && mode(0x09) == (Mode::Module, false));
        assert!(mode(0x44) == (Mode::Mix, true) && mode(0x42) == (Mode::Remove, true) && mode(0x0a) == (Mode::Replace, false));
    }
}
