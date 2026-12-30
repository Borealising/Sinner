//! Interface and text: quads grouped in logical 512x416 coordinates, sharp at any resolution.
//!
//! The `Vec<ElementInterface>` queue is filled either from RAM (script shapes: `shapes_from_ram`),
//! or by the game (hooks of the Imm* functions). A single vertex buffer is written per image; the
//! consecutive elements of the same atlas and the same blend go out in one call.
use crate::map::Image;
use crate::widescreen::Framing;
use crate::{bytes_value, Engine, FORMAT, DEPTH};
use ffx_assets::texture::{decode_rgba, palette_from_bytes};

/// Logical screen of the game (PAL and NTSC: same interface grid).
pub const SCREEN_LOGICAL: [f32; 2] = [512.0, 416.0];
/// Elements per image; 4 vertices each, indices on 16 bits.
pub const ELEMENTS_MAX: usize = 8192;
/// The GS centres its pixels on integers, the modern GPU on halves: position of a game vertex.
pub const GS_OFFSET: f32 = 0.5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlendInterface { Alpha, Additive, Subtractive }

/// An interface quad. It is the structure that the game's hooks fill in.
#[derive(Clone, Copy, Debug)]
pub struct ElementInterface {
    /// Index returned by `Interface::add_atlas` (`WHITE`: flat fill without texture).
    pub atlas: usize,
    /// Top-left, top-right, bottom-left, bottom-right, in logical pixels.
    pub corners: [[f32; 2]; 4],
    /// u0, v0, u1, v1 normalises.
    pub uv: [f32; 4],
    /// RGBA, 128 = 1.0; one per corner: top-left, top-right, bottom-left, bottom-right.
    pub colors: [[u8; 4]; 4],
    pub blend_value: BlendInterface,
    /// Visible area x0, y0, x1, y1 (right and bottom edges excluded), in logical pixels.
    pub slice_value: [u16; 4],
    /// True: the filtering does not spill onto the neighbours of the image in the atlas (sharpness at large scale).
    pub sharp_edges: bool,
    /// Depth 0..1 (1 = near) and writing; only used by `Interface::with_depth` (painted scenery).
    pub depth_value: (f32, bool),
    /// Keeps its place in a wide image (message windows).
    pub fixed: bool,
}

/// Default clipping: the whole screen.
pub const FULL_SCREEN: [u16; 4] = [0, 0, 512, 416];

/// Neutral atlas, always present: the colour of a flat fill comes out as is (255 = 1.0, alpha 128 = opaque).
pub const WHITE: usize = 0;

impl ElementInterface {
    /// Rectangle x0, y0, x1, y1 of an atlas.
    pub fn image(atlas: usize, [x0, y0, x1, y1]: [f32; 4], uv: [f32; 4], colors: [[u8; 4]; 4]) -> ElementInterface {
        ElementInterface { atlas, corners: [[x0, y0], [x1, y0], [x0, y1], [x1, y1]], uv, colors, blend_value: BlendInterface::Alpha, slice_value: FULL_SCREEN, sharp_edges: false, depth_value: (0.0, false), fixed: false }
    }
    pub fn flat_area(rect: [f32; 4], colors: [[u8; 4]; 4]) -> ElementInterface {
        ElementInterface::image(WHITE, rect, [0.5; 4], colors)
    }
    /// Flat or gradient quadrilateral; a triangle repeats its last vertex.
    pub fn shape(corners: [[f32; 2]; 4], colors: [[u8; 4]; 4]) -> ElementInterface {
        ElementInterface { corners, ..ElementInterface::flat_area([0.0; 4], colors) }
    }
    /// Moves the top edge by `dx` (italic).
    pub fn lean(mut self, dx: f32) -> ElementInterface {
        self.corners[0][0] += dx;
        self.corners[1][0] += dx;
        self
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InterfaceVertex { p: [f32; 2], uv: [f32; 2], c: [u8; 4], slice_value: [i16; 4], bounds: [u16; 4], z: f32 }

pub struct Interface {
    view_value: wgpu::BindGroup,
    /// Logical screen and width offset; rewritten when the format changes.
    uniform: (wgpu::Buffer, f32),
    /// [depth written][blend]
    tubes: [[wgpu::RenderPipeline; 3]; 2],
    /// Link, size in texels and texture (rewritten in place as long as the size does not change).
    atlas: Vec<(wgpu::BindGroup, [f32; 2], wgpu::Texture)>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// Calls of the prepared image: (atlas, blend, elements).
    calls: Vec<(usize, BlendInterface, bool, std::ops::Range<u32>)>,
    pack: AtlasPack,
}

/// Menu sheets replaced by the player's pack. `Image::name_value` says which pack image a sheet may take.
#[derive(Default)]
struct AtlasPack {
    /// Name wanted by each atlas.
    names: std::collections::HashMap<usize, ffx_packs::Name>,
    /// Loaded textures (palette animations come back to the same ones).
    images: std::collections::HashMap<ffx_packs::Name, wgpu::Texture>,
    /// Names being read.
    reading: std::collections::HashMap<u64, ffx_packs::Name>,
    loader: Option<ffx_packs::Loader>,
    /// Atlases showing a pack image: never rewritten in place.
    shown: std::collections::HashSet<usize>,
}

/// Pack textures kept at most.
const PACK_KEPT: usize = 48;

impl Interface {
    /// Drawn over the scene: no depth test nor write.
    pub fn new_data(m: &Engine) -> Interface { Interface::create_value(m, false) }

    /// Painted scenery: each element has its own depth, tested and (if requested) written outside the transparent pixels. A
    /// character thus goes behind a painted rock.
    pub fn with_depth(m: &Engine) -> Interface { Interface::create_value(m, true) }

    fn create_value(m: &Engine, deep: bool) -> Interface {
        let d = &m.device;
        let size_value = [SCREEN_LOGICAL[0], SCREEN_LOGICAL[1], 1.0, 0.0];
        let uniform = m.buffer_value(&size_value, wgpu::BufferUsages::UNIFORM);
        let view_value = d.create_bind_group(&wgpu::BindGroupDescriptor { label: None, layout: &m.plan_view,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }] });
        let code = d.create_shader_module(wgpu::include_wgsl!("interface.wgsl"));
        let plan = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[&m.plan_view, &m.plan_image], push_constant_ranges: &[] });
        let tube = |destination: wgpu::BlendFactor, operation: wgpu::BlendOperation, write_value: bool| {
            use wgpu::{BlendComponent as B, BlendFactor as F, BlendOperation as O};
            let blend = wgpu::BlendState { color: B { src_factor: F::SrcAlpha, dst_factor: destination, operation },
                alpha: B { src_factor: F::Zero, dst_factor: F::One, operation: O::Add } };
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None, layout: Some(&plan),
                vertex: wgpu::VertexState { module: &code, entry_point: Some("vertex_v"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<InterfaceVertex>() as u64, step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Sint16x4, 4 => Unorm16x4, 5 => Float32] }] },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH, depth_write_enabled: write_value,
                    depth_compare: if deep { wgpu::CompareFunction::GreaterEqual } else { wgpu::CompareFunction::Always }, stencil: Default::default(), bias: Default::default() }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &code, entry_point: Some(if write_value { "fragment_deep" } else { "fragment" }), compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: FORMAT, blend: Some(blend), write_mask: wgpu::ColorWrites::ALL })] }),
                multiview: None, cache: None,
            })
        };
        let tubes = [false, deep].map(|write_value| [tube(wgpu::BlendFactor::OneMinusSrcAlpha, wgpu::BlendOperation::Add, write_value),
            tube(wgpu::BlendFactor::One, wgpu::BlendOperation::Add, write_value), tube(wgpu::BlendFactor::One, wgpu::BlendOperation::ReverseSubtract, write_value)]);
        let mut list_value = Vec::with_capacity(ELEMENTS_MAX * 6);
        for q in 0..ELEMENTS_MAX as u16 {
            list_value.extend([0, 1, 2, 2, 1, 3].map(|i| 4 * q + i));
        }
        let indices = m.buffer_value(&list_value, wgpu::BufferUsages::INDEX);
        let vertices = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: (ELEMENTS_MAX * 4 * std::mem::size_of::<InterfaceVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let mut r = Interface { view_value, uniform: (uniform, 1.0), tubes, atlas: Vec::new(), vertices, indices, calls: Vec::new(), pack: Default::default() };
        r.add_atlas(m, &Image { width_value: 1, height_value: 1, rgba: vec![128; 4], key_value: Default::default(), name_value: None });
        r
    }

    /// Sends an image (only once); returns its index for `ElementInterface::atlas`.
    pub fn add_atlas(&mut self, m: &Engine, image: &Image) -> usize {
        self.atlas.push(Self::create_atlas(m, image));
        self.name_atlas(m, self.atlas.len() - 1, image.name_value);
        self.atlas.len() - 1
    }

    /// Changes the image of an atlas (new map, animated palette).
    pub fn replace_atlas(&mut self, m: &Engine, atlas: usize, image: &Image) {
        // Same pack image as before: nothing to upload.
        if image.name_value.is_some() && self.pack.names.get(&atlas) == image.name_value.as_ref() { return; }
        self.pack.names.remove(&atlas);
        let t = &self.atlas[atlas].2;
        // Animated palette, menu video: no GPU object re-created.
        if !self.pack.shown.remove(&atlas) && (t.width(), t.height()) == (image.width_value, image.height_value) && t.format() == wgpu::TextureFormat::Rgba8Unorm {
            Self::write_value(m, t, image);
        } else {
            self.atlas[atlas] = Self::create_atlas(m, image);
        }
        self.name_atlas(m, atlas, image.name_value);
    }

    /// Replaces an atlas by a pack image already sent.
    pub(crate) fn pose_hd(&mut self, m: &Engine, atlas: usize, t: &wgpu::Texture) {
        let [_, _, _, clamp_value] = m.links_hd(t);
        self.atlas[atlas] = (clamp_value, [t.width() as f32, t.height() as f32], t.clone());
        self.pack.shown.insert(atlas);
    }

    /// Shows the pack image of this name now, or asks for it.
    fn name_atlas(&mut self, m: &Engine, atlas: usize, name: Option<ffx_packs::Name>) {
        let (Some(name), Some(pack)) = (name, ffx_packs::active_value()) else { return };
        self.pack.names.insert(atlas, name);
        if let Some(t) = self.pack.images.get(&name).cloned() { return self.pose_hd(m, atlas, &t); }
        let key = ffx_packs::key(&name);
        if self.pack.reading.insert(key, name).is_some() { return; }
        let caps = m.pack_caps();
        self.pack.loader.get_or_insert_with(Default::default).request_value(key, move || pack.read_data(&name, caps));
    }

    /// Puts the pack images that have arrived on their atlases.
    fn receive_pack(&mut self, m: &Engine) {
        for (key, image) in self.pack.loader.as_mut().map(|l| l.received()).unwrap_or_default() {
            let (Some(name), Some(image)) = (self.pack.reading.remove(&key), image) else { continue };
            let t = m.texture_hd(&image);
            let waiting: Vec<usize> = self.pack.names.iter().filter(|(_, n)| **n == name).map(|(a, _)| *a).collect();
            for atlas in waiting { self.pose_hd(m, atlas, &t); }
            if self.pack.images.len() >= PACK_KEPT { self.pack.images.clear(); }
            self.pack.images.insert(name, t);
        }
    }

    fn create_atlas(m: &Engine, image: &Image) -> (wgpu::BindGroup, [f32; 2], wgpu::Texture) {
        let size_value = wgpu::Extent3d { width: image.width_value, height: image.height_value, depth_or_array_layers: 1 };
        let t = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: size_value, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm, usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, view_formats: &[] });
        Self::write_value(m, &t, image);
        let [_, _, _, clamp_value] = m.links_image(&t.create_view(&Default::default())); // 3: bound in S and T
        (clamp_value, [image.width_value as f32, image.height_value as f32], t)
    }

    fn write_value(m: &Engine, t: &wgpu::Texture, image: &Image) {
        m.file.write_texture(t.as_image_copy(), &image.rgba,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * image.width_value), rows_per_image: None }, t.size());
    }

    /// Writes the image's vertices (before `Engine::image` or during the pass).
    pub fn prepare(&mut self, m: &Engine, file: &[ElementInterface]) { self.prepare_framed(m, file, Framing::Center, 0) }

    /// Same, following the edges of a wide image; the last `fixes` elements stay in place.
    pub fn prepare_framed(&mut self, m: &Engine, file: &[ElementInterface], framing: Framing, fixes: usize) {
        self.receive_pack(m);
        let tighten = crate::hud_scale();
        if self.uniform.1 != tighten {
            self.uniform.1 = tighten;
            m.file.write_buffer(&self.uniform.0, 0, bytes_value(&[SCREEN_LOGICAL[0], SCREEN_LOGICAL[1], tighten, 0.0]));
        }
        let margin = (SCREEN_LOGICAL[0] / tighten - SCREEN_LOGICAL[0]) / 2.0;
        let mut gaps_value = crate::widescreen::gaps_value(&file[..file.len() - fixes.min(file.len())], framing, margin);
        gaps_value.resize(file.len(), [0.0; 2]);
        let mut v = Vec::with_capacity(file.len().min(ELEMENTS_MAX) * 4);
        self.calls.clear();
        for (n, e) in file.iter().take(ELEMENTS_MAX).enumerate() {
            let [u0, v0, u1, v1] = e.uv;
            let uv = [[u0, v0], [u1, v0], [u0, v1], [u1, v1]];
            // The filtering stays between the centres of the first and last texel.
            let size_value = self.atlas[e.atlas].1;
            let bounds = if e.sharp_edges {
                let clamp_value = |a: f32, b: f32, t: f32, sign: f32| ((if sign > 0.0 { a.min(b) } else { a.max(b) } + sign * 0.5 / t).clamp(0.0, 1.0) * 65535.0).round() as u16;
                [clamp_value(u0, u1, size_value[0], 1.0), clamp_value(v0, v1, size_value[1], 1.0), clamp_value(u0, u1, size_value[0], -1.0), clamp_value(v0, v1, size_value[1], -1.0)]
            } else { [0, 0, 65535, 65535] };
            let mut corners = e.corners;
            // Veil or band across the whole width of the screen: out to the edges of the wide image.
            if margin > 0.0 && e.atlas == WHITE && [0, 2].iter().all(|&k| corners[k][0] <= 0.5 && corners[k + 1][0] >= SCREEN_LOGICAL[0] - 1.5) {
                for k in [0, 2] { corners[k][0] -= margin; corners[k + 1][0] += margin; }
            }
            let gap = gaps_value[n];
            for k in [0, 2] { corners[k][0] += gap[0]; corners[k + 1][0] += gap[1]; }
            // Clipped at the original screen edge: none, the image may be wider.
            let [x0, y0, x1, y1] = e.slice_value.map(|v| v.min(i16::MAX as u16) as i16);
            let slice_value = [if x0 == 0 { i16::MIN } else { x0 + gap[0] as i16 }, y0, if x1 >= SCREEN_LOGICAL[0] as i16 { i16::MAX } else { x1 + gap[1] as i16 }, y1];
            v.extend((0..4).map(|k| InterfaceVertex { p: corners[k], uv: uv[k], c: e.colors[k], slice_value, bounds, z: e.depth_value.0 }));
            let n = n as u32;
            match self.calls.last_mut() {
                Some((a, mel, write_value, r)) if *a == e.atlas && *mel == e.blend_value && *write_value == e.depth_value.1 => r.end = n + 1,
                _ => self.calls.push((e.atlas, e.blend_value, e.depth_value.1, n..n + 1)),
            }
        }
        if !v.is_empty() {
            m.file.write_buffer(&self.vertices, 0, bytes_value(&v));
        }
    }

    /// Adds the prepared interface to the pass; returns the number of draw calls.
    pub fn draw_value(&self, p: &mut wgpu::RenderPass) -> usize { self.draw_between(p, 0..u32::MAX) }

    /// True if `draw_between(part)` would draw nothing: no need to open a pass.
    pub fn empty_between(&self, part: std::ops::Range<u32>) -> bool {
        self.calls.iter().all(|(_, _, _, r)| r.start.max(part.start) >= r.end.min(part.end))
    }

    /// Like `draw_value`, for a part of the prepared elements.
    pub fn draw_between(&self, p: &mut wgpu::RenderPass, part: std::ops::Range<u32>) -> usize {
        p.set_bind_group(0, &self.view_value, &[]);
        p.set_vertex_buffer(0, self.vertices.slice(..));
        p.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        for (a, blend_value, write_value, r) in &self.calls {
            let r = r.start.max(part.start)..r.end.min(part.end);
            if r.is_empty() { continue; }
            p.set_pipeline(&self.tubes[*write_value as usize][*blend_value as usize]);
            p.set_bind_group(1, &self.atlas[*a].0, &[]);
            p.draw_indexed(6 * r.start..6 * r.end, 0, 0..1);
        }
        self.calls.len()
    }
}

// --- Script shapes (credits, titles): ref/ffxdecomp/src/game/atel/atel_14C3A8.c, AtelExecDrawShape ---

/// `atelShapeSlots[128]` (include/ffx/atel_rumble.h:105).
const CASES_SHAPES: usize = 0x58e9e8;
const CASES_COUNT: usize = 128;
const CASE_SIZE: usize = 0x1c;
/// `g_AtelShapeTexture`: TIM2 of the shapes.
const POINTER_TEXTURE_SHAPES: usize = 0x58f7f0;
/// `g_AtelShapeEnable`.
const SHAPES_ACTIVES: usize = 0x58f7f4;
/// `g_AtelShapeBaseMatrix`: its translation is in GS coordinates, screen centred on 2048.
const SHAPES_MATRIX: usize = 0x30ba40;
const GS_CENTER: f32 = 2048.0;
/// ALPHA register of an additive blend (A=Cs, B=0, C=As, D=Cd).
const ALPHA_ADDITIVE: u8 = 0x48;
/// background - colour * alpha (blitzball score panels).
const ALPHA_SUBTRACTIVE: u8 = 0x42;

pub(crate) fn u8_(r: &[u8], a: usize) -> u8 { r.get(a & 0x1ff_ffff).copied().unwrap_or(0) }
pub(crate) fn u16_(r: &[u8], a: usize) -> u16 { u16::from_le_bytes([u8_(r, a), u8_(r, a + 1)]) }
pub(crate) fn u32_(r: &[u8], a: usize) -> u32 { u16_(r, a) as u32 | (u16_(r, a + 2) as u32) << 16 }

/// Image of the 8-bit TIM2 at the given address (16-byte file header, then image header).
pub fn image_tim2(ram: &[u8], address_value: usize) -> Option<Image> {
    let a = address_value & 0x1ff_ffff;
    if ram.get(a..a + 4)? != b"TIM2" {
        return None;
    }
    let image = a + 16;
    let (clut_size, image_size) = (u32_(ram, image + 4) as usize, u32_(ram, image + 8) as usize);
    let header = u16_(ram, image + 12) as usize;
    let (l, h) = (u16_(ram, image + 20) as usize, u16_(ram, image + 22) as usize);
    // Only the shapes' format is handled: 8-bit index, CT32 palette of 256 entries.
    if image_size != l * h || clut_size < 1024 {
        return None;
    }
    let start_data = image + header;
    let palette = palette_from_bytes(ram.get(start_data + image_size..start_data + image_size + 1024)?, true);
    let rgba = decode_rgba(ram.get(start_data..start_data + image_size)?, ffx_assets::vram::PSM_T8, l, h, Some(&palette))?;
    Some(Image { width_value: l as u32, height_value: h as u32, rgba, key_value: Default::default(), name_value: None })
}

/// Address of the shapes' TIM2 if the script displays them.
pub fn texture_shapes(ram: &[u8]) -> Option<usize> {
    let t = u32_(ram, POINTER_TEXTURE_SHAPES) as usize;
    (u32_(ram, SHAPES_ACTIVES) != 0 && t != 0).then_some(t)
}

/// Adds to the queue the sprites of the active shapes. `atlas`: that of `texture_shapes`.
/// Returns the number of sprites not handled (packet as quads or secondary palette).
pub fn shapes_from_ram(ram: &[u8], atlas: usize, file: &mut Vec<ElementInterface>) -> usize {
    let float = |a: usize| f32::from_bits(u32_(ram, a));
    let origin = [float(SHAPES_MATRIX + 48) - (GS_CENTER - SCREEN_LOGICAL[0] / 2.0),
        float(SHAPES_MATRIX + 52) - (GS_CENTER - SCREEN_LOGICAL[1] / 2.0)];
    let mut ignores = 0;
    for i in 0..CASES_COUNT {
        let case = CASES_SHAPES + CASE_SIZE * i;
        let animation = u32_(ram, case + 20) as usize;
        if u8_(ram, case) == 0 || animation == 0 {
            continue;
        }
        let brightness = u8_(ram, case + 1) as u32;
        let tint: [u32; 4] = std::array::from_fn(|k| if k < 3 { brightness * u8_(ram, case + 16 + k) as u32 / 255 } else { u8_(ram, case + 19) as u32 });
        if tint[3] == 0 {
            continue;
        }
        let pos = [u16_(ram, case + 4) as i16 as f32 + origin[0], u16_(ram, case + 6) as i16 as f32 + origin[1]];
        let ech = [u16_(ram, case + 8) as f32 / 256.0, u16_(ram, case + 10) as f32 / 256.0];
        // ShapeAnimation: images at +0x10, 8 bytes each, packet offset at the head.
        let packet = animation + u16_(ram, animation + 16 + 8 * u16_(ram, case + 12) as usize) as i16 as usize;
        let (flags_value, count_data) = (u16_(ram, packet), u16_(ram, packet + 2) as usize);
        if flags_value & 8 != 0 {
            ignores += count_data;
            continue;
        }
        let attributes_value = packet + u32_(ram, packet + 4) as usize;
        for s in 0..count_data.min(ELEMENTS_MAX) {
            let (som, att) = (packet + 0x20 + 16 * s, attributes_value + 8 * s);
            if u8_(ram, att + 7) != 0 {
                ignores += 1;
                continue;
            }
            let v: [f32; 8] = std::array::from_fn(|k| u16_(ram, som + 2 * k) as i16 as f32);
            // Vertices in 1/16 pixel; UV and size in 1/4096 of the texture.
            let rect = std::array::from_fn(|k| v[k] / 16.0 * ech[k & 1] + pos[k & 1] + GS_OFFSET);
            let (u0, v0) = (v[4] / 4096.0, v[5] / 4096.0);
            let color_value: [u8; 4] = std::array::from_fn(|k| (u8_(ram, att + k) as u32 * tint[k] / 128).min(255) as u8);
            let mut e = ElementInterface::image(atlas, rect, [u0, v0, u0 + v[6] / 4096.0, v0 + v[7] / 4096.0], [color_value; 4]);
            e.blend_value = match u8_(ram, att + 4) { ALPHA_ADDITIVE => BlendInterface::Additive, ALPHA_SUBTRACTIVE => BlendInterface::Subtractive, _ => e.blend_value };
            file.push(e);
        }
    }
    ignores
}
