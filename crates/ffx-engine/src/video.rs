//! ISO cutscenes: MPEG-2 decoding (ffx-fmv) on a separate thread, colour conversion and scaling
//! on the GPU. The processor only decodes and sends three byte planes per image.
use crate::{Engine, FORMAT, DEPTH};
use ffx_fmv::{Decoder, StreamVideo, ImageYuv, IsoFmv};
use std::path::Path;
use std::sync::mpsc::{sync_channel, Receiver};
use std::sync::{Arc, OnceLock};

/// Images per second in PAL: the game converts its image numbers to the 30 i/s base of the scripts by
/// `image * 30 / 25` (MovieGetFrameNoScaled, 0x158958).
pub const PACE: f64 = 25.0;
/// Images per second of the original film, before it was put on the PAL disc.
pub const PACE_FILM: f64 = 30.0;

/// What the disc holds for one image of the original film. Five disc images carry six, written by fields
/// (even | odd lines): 0|0 1|1 3|2 4|3 5|4.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum Recipe {
    /// The disc image, as it is.
    Whole = 0,
    /// Only the even lines are from this image of the film.
    Pairs = 1,
    /// Only the odd lines.
    Odd = 2,
    /// Even lines of this disc image, odd lines of the next one.
    Stitched = 3,
}

/// Disc image and recipe for image `k` of the original film (30 per second).
pub fn recipe(k: i64) -> (i64, Recipe) {
    let (disc, r) = [(0, Recipe::Whole), (1, Recipe::Whole), (2, Recipe::Odd), (2, Recipe::Stitched), (3, Recipe::Stitched), (4, Recipe::Pairs)][k.rem_euclid(6) as usize];
    (k.div_euclid(6) * 5 + disc, r)
}

/// Whole images at the disc rate: no pattern.
const INTEGER: i64 = -1;
/// Films that do not follow the pattern from their first image: (first disc image, rank where the pattern starts or `INTEGER`).
/// Measured on all the images of all the films (`ffx-fmv/examples/frames_value.rs`, runs/phases.py): these films have been re-edited.
const EXCEPTIONS: [(u32, &[(i64, i64)]); 16] = [
    (16139, &[(0, INTEGER)]), (16141, &[(0, 0), (202, INTEGER)]), (16147, &[(0, INTEGER)]),
    (16159, &[(0, 0), (487, INTEGER), (984, 0), (1172, INTEGER), (1379, 0)]), (16163, &[(0, INTEGER)]), (16165, &[(0, INTEGER)]),
    (16171, &[(0, 0), (420, 3), (838, 1)]), (16181, &[(0, INTEGER), (959, 0), (2142, INTEGER)]), (16183, &[(0, INTEGER), (437, 3)]),
    (16185, &[(0, INTEGER)]), (16187, &[(0, INTEGER)]), (16189, &[(0, INTEGER), (536, 3)]), (16209, &[(0, 0), (10857, INTEGER)]),
    (16215, &[(0, INTEGER), (144, 0)]), (16250, &[(0, INTEGER)]), (16252, &[(0, INTEGER)]),
];

/// Disc image and recipe to show `time_value` seconds after the start of the film, according to its pieces; `n` alone = image as it is.
fn a_show(pieces: &[(i64, i64)], time_value: f64) -> (i64, Recipe) {
    // The margin absorbs the rounding of `n / PACE * PACE`.
    let disc = (time_value.max(0.0) * PACE + 1e-6) as i64;
    let k = pieces.iter().rposition(|m| m.0 <= disc).unwrap_or(0);
    let (start_data, rank) = pieces[k];
    if rank == INTEGER { return (disc, Recipe::Whole); }
    // A piece may start in the middle of the pattern: this one starts from the last image of that rank modulo 5, at the latest at the start.
    let depart = start_data - (start_data - rank).rem_euclid(5);
    let (n, r) = recipe(((time_value - depart as f64 / PACE) * PACE_FILM + 1e-6) as i64);
    let n = n + depart;
    // First image of a piece: its odd lines end an image of the film whose even lines are in the other plane.
    if n < start_data { return (start_data, Recipe::Odd); }
    // Last image of a piece: the next one is from another plane.
    let end_value = pieces.get(k + 1).map_or(i64::MAX, |m| m.0);
    if r == Recipe::Stitched && n + 1 >= end_value { return (n, Recipe::Pairs); }
    (n, r)
}

/// An image to show: the disc's, the next one if the recipe asks for it, and how to assemble them.
pub struct Mounting { pub key_value: i64, pub number_value: i64, pub image: Arc<ImageYuv>, pub next: Option<Arc<ImageYuv>>, pub recipe: Recipe }

/// Decoded images waiting between the decoding thread and the display.
pub const ADVANCE: usize = 3;

/// A video being played. Dropping it stops its decoding thread.
pub struct Video {
    pub width_value: u32,
    pub height_value: u32,
    reception: Receiver<Arc<ImageYuv>>,
    current_value: Option<Arc<ImageYuv>>,
    /// Next image, already output by the decoder for an assembly.
    next: Option<Arc<ImageYuv>>,
    pieces: &'static [(i64, i64)],
    /// Number (from 0) of the current image.
    number_value: i64,
    finished: bool,
}

impl Video {
    /// `file_value`: index in the disc table (16115..16254).
    pub fn open_data(iso: &Path, file_value: u32) -> Result<Video, String> {
        let mut stream_value = StreamVideo::open_data(IsoFmv::open_data(iso).map_err(|e| e.to_string())?, file_value)?;
        let (width_value, height_value) = stream_value.size_value();
        let (sending, reception) = sync_channel(ADVANCE);
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                let mut decoder = Decoder::default();
                loop {
                    let packet = match stream_value.image_next() {
                        Ok(Some(p)) => p,
                        Ok(None) => return,
                        Err(e) => return eprintln!("video {file_value}: read: {e}"),
                    };
                    let image = match decoder.decode(&packet) {
                        Ok(i) => i,
                        // Unreadable packet: the previous image stays displayed, the rate is kept.
                        Err(e) => {
                            eprintln!("video {file_value} : {e}");
                            match decoder.shown_data() {
                                Some(p) => p.clone(),
                                None => continue,
                            }
                        }
                    };
                    if sending.send(image).is_err() {
                        return; // video fermee
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Video { width_value, height_value, reception, current_value: None, next: None, pieces: EXCEPTIONS.iter().find(|e| e.0 == file_value).map_or(&[(0, 0)], |e| e.1), number_value: -1, finished: false })
    }

    /// Image to display `time_value` seconds after the start; `None` once the video is over. The time never goes
    /// back. Waits for the decoder only if it is more than `ADVANCE` images behind.
    pub fn image_a(&mut self, time_value: f64) -> Option<&ImageYuv> {
        // The margin absorbs the rounding of `n / PACE * PACE`.
        let wanted_value = (time_value.max(0.0) * PACE + 1e-6) as i64;
        while !self.finished && self.number_value < wanted_value {
            match self.next.take().map_or_else(|| self.reception.recv(), Ok) {
                Ok(i) => {
                    self.current_value = Some(i);
                    self.number_value += 1;
                }
                Err(_) => self.finished = true,
            }
        }
        // The last image stays displayed for its duration.
        if self.finished && wanted_value > self.number_value {
            return None;
        }
        self.current_value.as_deref()
    }

    /// Image of the original film to show `time_value` seconds after the start; `None` once the video is over.
    pub fn mounting_a(&mut self, time_value: f64) -> Option<Mounting> {
        let (number_value, mut recipe) = a_show(self.pieces, time_value);
        self.image_a(number_value as f64 / PACE)?;
        if recipe == Recipe::Stitched {
            if self.next.is_none() { self.next = self.reception.recv().ok(); }
            // Last disc image: no continuation to stitch.
            if self.next.is_none() { recipe = Recipe::Pairs; }
        }
        Some(Mounting { key_value: self.number_value * 4 + recipe as i64, number_value: self.number_value, image: self.current_value.clone()?, next: self.next.clone().filter(|_| recipe == Recipe::Stitched), recipe })
    }

    /// Number of the image returned by `image_a`: only send the planes to the GPU if it changes.
    pub fn number_value(&self) -> i64 {
        self.number_value
    }

    pub fn finished(&self) -> bool {
        self.finished
    }
}

/// Both movie passes use the same shader and layout. Keep the pipelines on
/// the engine that owns their device, independently of any movie or size.
pub(super) struct Pipelines {
    code: wgpu::ShaderModule,
    plan: wgpu::BindGroupLayout,
    layout: wgpu::PipelineLayout,
    fullscreen: OnceLock<wgpu::RenderPipeline>,
    in_scene: OnceLock<wgpu::RenderPipeline>,
}

enum Output { Fullscreen, InScene }

impl Pipelines {
    fn get(m: &Engine) -> &Self {
        m.video_pipelines.get_or_init(|| Self::new(&m.device))
    }

    fn new(d: &wgpu::Device) -> Self {
        let code = d.create_shader_module(wgpu::include_wgsl!("video.wgsl"));
        let image = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false } };
        let sampler = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, count: None, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering) };
        let plan = d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[
            wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, count: None,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None } },
            image(1), image(2), image(3), sampler(4), sampler(5), image(6), image(7), image(8)] });
        let layout = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&plan], push_constant_ranges: &[] });
        Self { code, plan, layout, fullscreen: OnceLock::new(), in_scene: OnceLock::new() }
    }

    fn pipeline(&self, d: &wgpu::Device, output: Output) -> &wgpu::RenderPipeline {
        let (slot, fragment, depth_value) = match output {
            Output::Fullscreen => (&self.fullscreen, "fragment_video", true),
            Output::InScene => (&self.in_scene, "fragment_film", false),
        };
        slot.get_or_init(|| d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, layout: Some(&self.layout),
            vertex: wgpu::VertexState { module: &self.code, entry_point: Some("video_vertex"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            // In the engine's common pass: neither depth test nor depth write.
            depth_stencil: depth_value.then(|| wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: false, depth_compare: wgpu::CompareFunction::Always,
                stencil: Default::default(), bias: Default::default() }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState { module: &self.code, entry_point: Some(fragment), compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview: None, cache: None,
        }))
    }
}

/// GPU layer: three R8 textures filled at each image, and a quad.
pub struct VideoLayer {
    width_value: u32,
    height_value: u32,
    tube: wgpu::RenderPipeline,
    frame_value: wgpu::Buffer,
    /// Two disc images: each is sent only once, whether it serves as the image or as the continuation.
    plans: [[wgpu::Texture; 3]; 2],
    /// Number of the image in each set of planes.
    content_value: std::cell::Cell<[i64; 2]>,
    current: std::cell::Cell<(usize, Recipe)>,
    /// Per current plane set: [chroma nearest (1:1, like the IPU), smoothed chroma (image enlarged or reduced)].
    links: [[wgpu::BindGroup; 2]; 2],
}

impl VideoLayer {
    /// Build the two render pipelines without allocating frame textures.
    /// Callers that skip warm-up still create each variant only on demand.
    pub fn prepare(m: &Engine) {
        let pipelines = Pipelines::get(m);
        pipelines.pipeline(&m.device, Output::Fullscreen);
        pipelines.pipeline(&m.device, Output::InScene);
    }

    /// One layer per video size (640x416 or 512x416).
    pub fn new_data(m: &Engine, width_value: u32, height_value: u32) -> VideoLayer {
        Self::build_value(m, width_value, height_value, Output::Fullscreen)
    }

    /// Conversion to a map texture (video screens in the scene): 16-bit output, GS alpha, no depth.
    pub fn new_film(m: &Engine, width_value: u32, height_value: u32) -> VideoLayer {
        Self::build_value(m, width_value, height_value, Output::InScene)
    }

    /// Separate pass that converts the sent planes into the whole `view_value` texture, the size of the film.
    pub fn convert(&self, m: &Engine, view_value: &wgpu::TextureView) {
        let mut e = m.device.create_command_encoder(&Default::default());
        {
            let mut p = e.begin_render_pass(&wgpu::RenderPassDescriptor { label: None, color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: view_value, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
                ..Default::default() });
            self.draw_value(m, &mut p, [0.0, 0.0, self.width_value as f32, self.height_value as f32], [self.width_value, self.height_value]);
        }
        m.file.submit([e.finish()]);
    }

    fn build_value(m: &Engine, width_value: u32, height_value: u32, output: Output) -> VideoLayer {
        let d = &m.device;
        let pipelines = Pipelines::get(m);
        let tube = pipelines.pipeline(d, output).clone();
        let texture = |l, h| {
            d.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: l, height: h, depth_or_array_layers: 1 }, mip_level_count: 1,
                sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] })
        };
        let plans: [[wgpu::Texture; 3]; 2] = std::array::from_fn(|_| [texture(width_value, height_value), texture(width_value / 2, height_value / 2), texture(width_value / 2, height_value / 2)]);
        let filter_value = |f| d.create_sampler(&wgpu::SamplerDescriptor { mag_filter: f, min_filter: f, ..Default::default() });
        let (near, linear) = (filter_value(wgpu::FilterMode::Nearest), filter_value(wgpu::FilterMode::Linear));
        let frame_value = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: 32, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let views: [[wgpu::TextureView; 3]; 2] = std::array::from_fn(|j| std::array::from_fn(|i| plans[j][i].create_view(&Default::default())));
        let links = [0, 1].map(|j: usize| [&near, &linear].map(|chroma| {
            d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &pipelines.plan, entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: frame_value.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&views[j][0]) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&views[j][1]) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&views[j][2]) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&linear) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(chroma) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&views[1 - j][0]) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&views[1 - j][1]) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::TextureView(&views[1 - j][2]) }] })
        }));
        VideoLayer { width_value, height_value, tube, frame_value, plans, links, content_value: [-1; 2].into(), current: (0, Recipe::Whole).into() }
    }

    /// A whole image, alone.
    pub fn send_value(&self, m: &Engine, image: &ImageYuv) {
        self.fill_value(m, 0, image);
        self.content_value.set([-1; 2]);
        self.current.set((0, Recipe::Whole));
    }

    /// Prepares an assembly, before the pass that draws it: only the images not yet sent are sent.
    pub fn mount(&self, m: &Engine, mounting: &Mounting) {
        let mut content_value = self.content_value.get();
        for (n, image) in [(mounting.number_value, Some(&mounting.image)), (mounting.number_value + 1, mounting.next.as_ref())] {
            let j = n as usize % 2;
            if let (Some(i), true) = (image, content_value[j] != n) { self.fill_value(m, j, i); content_value[j] = n; }
        }
        self.content_value.set(content_value);
        self.current.set((mounting.number_value as usize % 2, mounting.recipe));
    }

    /// Sends the planes of the image as they are (about 400 KB).
    fn fill_value(&self, m: &Engine, game: usize, image: &ImageYuv) {
        assert_eq!((image.width_value, image.height_value), (self.width_value, self.height_value), "layer created for another size");
        for (texture, bytes_value) in self.plans[game].iter().zip([&image.y, &image.cb, &image.cr]) {
            let size_value = texture.size();
            m.file.write_texture(texture.as_image_copy(), bytes_value, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size_value.width), rows_per_image: None }, size_value);
        }
    }

    /// Adds the video to the pass, in `rect` = [x, y, width, height] in pixels of a target `target_value`.
    /// Only once per image (a single uniform).
    pub fn draw_value(&self, m: &Engine, p: &mut wgpu::RenderPass, rect: [f32; 4], target_value: [u32; 2]) {
        let [x, y, l, h] = rect;
        let (cl, ch) = (target_value[0] as f32, target_value[1] as f32);
        let corners = [x / cl * 2.0 - 1.0, 1.0 - y / ch * 2.0, (x + l) / cl * 2.0 - 1.0, 1.0 - (y + h) / ch * 2.0];
        let (game, recipe) = self.current.get();
        m.file.write_buffer(&self.frame_value, 0, crate::bytes_value(&corners));
        m.file.write_buffer(&self.frame_value, 16, crate::bytes_value(&[recipe as u32, 0, 0, 0]));
        let a_scale = l != self.width_value as f32 || h != self.height_value as f32;
        p.set_pipeline(&self.tube);
        p.set_bind_group(0, &self.links[game][a_scale as usize], &[]);
        p.draw(0..4, 0..1);
    }
}

#[cfg(test)]
mod trials {
    use super::*;

    #[test]
    fn warmed_movie_pipelines_render_and_survive_size_changes() {
        let m = match Engine::new_value(false) {
            Ok(m) => m,
            Err(e) if e == "no GPU" => { eprintln!("no GPU: skipped"); return; }
            Err(e) => panic!("movie test initialization failed: {e}"),
        };
        eprintln!("Movie pipeline test on {}", m.name_value);
        assert!(m.video_pipelines.get().is_none());
        VideoLayer::prepare(&m);
        let cache = m.video_pipelines.get().unwrap();
        let fullscreen = cache.fullscreen.get().unwrap().clone();
        let in_scene = cache.in_scene.get().unwrap().clone();
        assert_ne!(fullscreen, in_scene);
        VideoLayer::prepare(&m);

        for (w, h) in [(640, 416), (128, 64)] {
            let n = (w * h) as usize;
            let image = ImageYuv {
                width_value: w, height_value: h,
                y: (0..n).map(|i| (16 + i % 220) as u8).collect(),
                cb: vec![96; n / 4], cr: vec![172; n / 4],
            };
            let target = m.device.create_texture(&wgpu::TextureDescriptor {
                label: None, size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let movie = VideoLayer::new_data(&m, w, h);
            assert_eq!(movie.tube, fullscreen);
            movie.send_value(&m, &image);
            m.image(&view, &m.depth_value(w, h), |pass| {
                movie.draw_value(&m, pass, [0.0, 0.0, w as f32, h as f32], [w, h]);
            });
            let mut expected = image.to_rgba().pixels;
            assert!(m.reread(&target) == expected, "fullscreen {w}x{h}");

            let film = VideoLayer::new_film(&m, w, h);
            assert_eq!(film.tube, in_scene);
            film.send_value(&m, &image);
            film.convert(&m, &view);
            for pixel in expected.chunks_exact_mut(4) {
                for c in &mut pixel[..3] { *c &= 0xf8; }
                pixel[3] = 128;
            }
            assert!(m.reread(&target) == expected, "in-scene {w}x{h}");
        }
    }

    #[test]
    fn five_disc_images_in_font_six() {
        use Recipe::*;
        let r: Vec<_> = (0..8).map(recipe).collect();
        assert_eq!(r, [(0, Whole), (1, Whole), (2, Odd), (2, Stitched), (3, Stitched), (4, Pairs), (5, Whole), (6, Whole)]);
        // A film re-edited: each piece starts again on its pattern, the time never goes back there and follows that of the disc.
        for (_, m) in EXCEPTIONS {
            let mut before_value = 0;
            for v in 0..6000 {
                let (n, r) = a_show(m, v as f64 / 50.0);
                assert!(n >= before_value && (n - v / 2).abs() <= 1, "{m:?} vbl {v} : {n} {r:?}");
                before_value = n;
            }
        }
        assert_eq!(a_show(&[(0, 0), (420, 3), (838, 1)], 423.0 / PACE), (423, Whole));
        // The 420 piece starts at the third rank of the pattern: its two fields are never shown together.
        assert_eq!([420, 421, 422].map(|d| a_show(&[(0, 0), (420, 3), (838, 1)], d as f64 / PACE)), [(420, Odd), (420, Stitched), (421, Stitched)]);
        assert_eq!(a_show(&[(0, 0), (420, 3), (838, 1)], 425.0 / PACE + 0.02), (425, Stitched));
        // Never later than the disc itself would have shown the next image: the decoder does not wait.
        for k in 0..600 {
            let (n, r) = recipe(k);
            assert!(n + (r == Stitched) as i64 <= (k as f64 / PACE_FILM * PACE).ceil() as i64 + 1, "image {k}");
        }
    }
}
