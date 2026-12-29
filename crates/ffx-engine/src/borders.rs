//! Screen always filled in 16:9: images that exist only in 4:3 (painted scenery, films, title screen) get on each side
//! their own reflection, very blurred and darkened; the title screen, made of horizontal bands, is really extended. Everything is done on the GPU, in three tiny images.
use crate::{post::ParametersPost, Engine, FORMAT};

/// Format to hold, and size of the working images: reduction, horizontal blur, vertical blur.
const WIDE: f32 = 16.0 / 9.0;
const SIZES: [[u32; 2]; 3] = [[128, 96], [64, 48], [64, 48]];

pub struct Sides {
    frame_value: wgpu::Buffer,
    sent: [f32; 8],
    plan: wgpu::BindGroupLayout,
    filter_value: wgpu::Sampler,
    views: [wgpu::TextureView; 3],
    tubes: [wgpu::RenderPipeline; 4],
    /// Reading of each working image.
    links: [wgpu::BindGroup; 3],
    /// Reading of the image to surround: redone if it changes.
    source: Option<(wgpu::TextureView, wgpu::BindGroup)>,
}

/// Rectangle of the image and edges of the area to fill (fractions of the target); `None` if there is nothing to fill.
pub fn frame_value(target_value: [u32; 2], image: [u32; 2], aspect: f32) -> Option<([f32; 4], [f32; 2])> {
    let r = ParametersPost::rect_center(target_value, image, aspect);
    let l = ParametersPost::rect_center(target_value, image, WIDE);
    (l[2] > r[2] + 0.001).then_some((r, [l[0], l[0] + l[2]]))
}

impl Sides {
    pub fn new_value(m: &Engine, format: wgpu::TextureFormat) -> Sides {
        let d = &m.device;
        let code = d.create_shader_module(wgpu::include_wgsl!("borders.wgsl"));
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX, count: None,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } },
            wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } },
            wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) }] });
        let disposition = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan], push_constant_ranges: &[] });
        let tube = |vertex_value: &str, fragment: &str, format| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor { label: None, layout: Some(&disposition),
            vertex: wgpu::VertexState { module: &code, entry_point: Some(vertex_value), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(fragment), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None, cache: None });
        let tubes = [tube("full_vertex", "fragment_reduce", FORMAT), tube("full_vertex", "fragment_through", FORMAT), tube("full_vertex", "fragment_top", FORMAT), tube("sides_vertex", "fragment_sides", format)];
        let filter_value = d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default() });
        let frame_value = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let views = SIZES.map(|[width, height]| d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 }, mip_level_count: 1,
            sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[] })
            .create_view(&Default::default()));
        let links = std::array::from_fn(|k| link_value(m, &plan, &frame_value, &views[k], &filter_value));
        Sides { frame_value, sent: [0.0; 8], plan, filter_value, views, tubes, links, source: None }
    }

    /// Working images of `image`, to be made before the pass that calls `draw_value`.
    pub fn prepare(&mut self, m: &Engine, e: &mut wgpu::CommandEncoder, image: &wgpu::TextureView, (rect, edges): ([f32; 4], [f32; 2]), return_it: bool, title: u8) {
        let u = [rect[0], rect[1], rect[2], rect[3], edges[0], edges[1], return_it as u8 as f32, title as f32];
        if u != self.sent {
            m.file.write_buffer(&self.frame_value, 0, crate::bytes_value(&u));
            self.sent = u;
        }
        if self.source.as_ref().is_none_or(|s| s.0 != *image) {
            self.source = Some((image.clone(), link_value(m, &self.plan, &self.frame_value, image, &self.filter_value)));
        }
        let read_back = [&self.source.as_ref().unwrap().1, &self.links[0], &self.links[1]];
        for k in 0..3 {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.views[k], resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })], ..Default::default() });
            p.set_pipeline(&self.tubes[k]);
            p.set_bind_group(0, read_back[k], &[]);
            p.draw(0..3, 0..1);
        }
    }

    pub fn draw_value(&self, p: &mut wgpu::RenderPass) {
        p.set_pipeline(&self.tubes[3]);
        p.set_bind_group(0, if self.sent[7] != 0.0 { &self.source.as_ref().unwrap().1 } else { &self.links[2] }, &[]);
        p.draw(0..12, 0..1);
    }
}

fn link_value(m: &Engine, plan: &wgpu::BindGroupLayout, frame_value: &wgpu::Buffer, view_value: &wgpu::TextureView, filter_value: &wgpu::Sampler) -> wgpu::BindGroup {
    m.device.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: plan, entries: &[
        wgpu::BindGroupEntry { binding: 0, resource: frame_value.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view_value) },
        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(filter_value) }] })
}

#[cfg(test)]
mod tests {
    use super::frame_value;

    #[test]
    fn zone_a_fill() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let (r, b) = frame_value([1280, 720], [512, 416], 4.0 / 3.0).unwrap();
        assert!(near(r[0], 0.125) && near(r[2], 0.75) && near(b[0], 0.0) && near(b[1], 1.0));
        // Very wide screen: the 16:9 stays in the centre. 4:3 screen: nothing to fill.
        let (_, b) = frame_value([2560, 1080], [512, 416], 4.0 / 3.0).unwrap();
        assert!(near(b[0], 0.125) && near(b[1], 0.875));
        assert!(frame_value([640, 480], [512, 416], 4.0 / 3.0).is_none());
    }
}
