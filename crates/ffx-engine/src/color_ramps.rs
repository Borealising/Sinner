//! Gradient palettes of the effects (`KeMdl_MkTkClut`: intro logo, spell appearances and disappearances).
//! The game rebuilds the palette on each frame; here the index image stays on the GPU and a pass applies the gradient to it.
use crate::effects::{Effects, Textures};
use crate::Engine;
use std::collections::HashMap;

/// void KeMdl_MkTkClut(u32 start, u32 end, u32 *palette, float value)
pub const KE_MDL_MK_TK_CLUT: u32 = 0x0028_2b88;
/// CBP of the fabricated TEX0s: one per draw with a gradient palette.
const CBP: u64 = 0x3f00;
/// Different gradients in an image; beyond that, the disc palette is used.
pub const MAX: usize = 64;

/// `tex0`: texture of the model; `make`: TEX0 of the sprites to draw; `parameters`: start colour, end colour, value (f32).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp { pub tex0: u64, pub make: u64, pub parameters: [u32; 3] }

pub fn make(tex0: u64, rank: usize) -> u64 { tex0 & !(0x3fff << 37) | (CBP + rank as u64) << 37 }

/// Indices between which the colour goes from `end_value` to `start_data` (fixed colours on either side).
fn bounds(value: f32) -> [f32; 2] {
    let n = value as i32;
    if n < 0 { [0.0, (n.max(-256) + 256) as f32] } else { [n.min(255) as f32, 256.0] }
}

struct Target { view_value: wgpu::TextureView, link_value: wgpu::BindGroup, buffer_value: wgpu::Buffer, source: (u64, [u32; 2]), parameters: [u32; 3] }

pub struct Ramps { tube: wgpu::RenderPipeline, plan: wgpu::BindGroupLayout, indices: HashMap<u64, Option<(wgpu::TextureView, [u32; 2])>>, targets_value: Vec<Target> }

impl Ramps {
    pub fn new_item(m: &Engine) -> Ramps {
        let d = &m.device;
        let shader = d.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("ramps"), source: wgpu::ShaderSource::Wgsl(include_str!("color_ramps.wgsl").into()) });
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } }] });
        let disposition = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan], push_constant_ranges: &[] });
        let tube = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: Some("ramps"), layout: Some(&disposition),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(), multiview: None, cache: None,
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fragment"), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: crate::FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })] }) });
        Ramps { tube, plan, indices: HashMap::new(), targets_value: Vec::new() }
    }

    /// To call when the module's textures change.
    pub fn forget(&mut self) { self.indices.clear(); self.targets_value.clear(); }

    fn texture(m: &Engine, [l, h]: [u32; 2], format: wgpu::TextureFormat, usage: wgpu::TextureUsages) -> wgpu::Texture {
        m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: l, height: h, depth_or_array_layers: 1 }, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format, usage: usage | wgpu::TextureUsages::TEXTURE_BINDING, view_formats: &[] })
    }

    /// Builds the images of the current frame and hands them to the spell layer. Before `Effects::prepare`.
    pub fn pose(&mut self, m: &Engine, textures: &Textures, ramps: &[Ramp], layer_value: &mut Effects) {
        let mut e = None;
        for (k, r) in ramps.iter().enumerate() {
            let indices = self.indices.entry(r.tex0).or_insert_with(|| textures.indices(r.tex0).map(|(l, h, bytes_value)| {
                let t = Self::texture(m, [l, h], wgpu::TextureFormat::R8Unorm, wgpu::TextureUsages::COPY_DST);
                m.file.write_texture(t.as_image_copy(), bytes_value, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(l), rows_per_image: None }, t.size());
                (t.create_view(&Default::default()), [l, h])
            }));
            let Some((view_value, size_value)) = indices else { continue };
            // A rank may be missing (texture absent): the targets still follow one another.
            let place = k.min(self.targets_value.len());
            let source = (r.tex0, *size_value);
            let mut a_do = false;
            if self.targets_value.get(place).is_none_or(|c| c.source != source) {
                let buffer_value = m.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                let link_value = m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &self.plan, entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view_value) },
                    wgpu::BindGroupEntry { binding: 1, resource: buffer_value.as_entire_binding() }] });
                let c = Target { view_value: Self::texture(m, *size_value, crate::FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default()), link_value, buffer_value, source, parameters: r.parameters };
                if place < self.targets_value.len() { self.targets_value[place] = c } else { self.targets_value.push(c) }
                a_do = true;
            }
            let c = &mut self.targets_value[place];
            if a_do || c.parameters != r.parameters {
                c.parameters = r.parameters;
                let color_value = |v: u32| v.to_le_bytes().map(|o| o as f32);
                let b = bounds(f32::from_bits(r.parameters[2]));
                let words_value: Vec<u8> = color_value(r.parameters[0]).into_iter().chain(color_value(r.parameters[1])).chain([b[0], b[1], 0.0, 0.0]).flat_map(f32::to_le_bytes).collect();
                m.file.write_buffer(&c.buffer_value, 0, &words_value);
                let e = e.get_or_insert_with(|| m.device.create_command_encoder(&Default::default()));
                let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &c.view_value, resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })] });
                p.set_pipeline(&self.tube);
                p.set_bind_group(0, &c.link_value, &[]);
                p.draw(0..3, 0..1);
            }
            layer_value.pose_image(m, textures, r.make, &c.view_value, size_value.map(|t| t as f32));
        }
        if let Some(e) = e { m.file.submit([e.finish()]); }
    }
}

#[cfg(test)]
mod trials {
    use super::*;
    #[test]
    fn gradient_bounds() {
        assert_eq!(bounds(0.0), [0.0, 256.0]);
        assert_eq!(bounds(300.0), [255.0, 256.0]);
        assert_eq!(bounds(100.7), [100.0, 256.0]);
        assert_eq!(bounds(-56.9), [0.0, 200.0]);
        assert_eq!(bounds(-900.0), [0.0, 0.0]);
    }
    #[test]
    fn tex0_make() {
        let t = make(0x3100 | 0x35c4 << 37 | 9 << 26, 3);
        assert_eq!((t & 0x3fff, t >> 37 & 0x3fff, t >> 26 & 15), (0x3100, 0x3f03, 9));
    }
}
