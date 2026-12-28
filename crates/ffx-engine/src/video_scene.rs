//! Video played INSIDE the scene (`g_MovieMode` 2: Luca's screens). The script requests it through the native 01b0
//! `MovieSetTexture`; the whole file is read into EE memory, and `MovieMemDecodeLoop` (movie_str.c) decodes one image
//! per turn into the GS texture 0x2F00 (128 x 64, 16 bits), read by the map's screen quads (maps 166, 169,
//! 170, 189, 193; see `TBP_FILM`).
//! Game thread: `TrackingFilm` copies the file once and records the image number (the game's decoding, for its part, produces
//! nothing without an IPU but advances this number). Engine thread: `ReaderFilm` decodes (IDEC, `ffx_fmv::decode_idec`) when the
//! number changes; the Y, Cb, Cr planes go as they are and a GPU pass converts them into the scenery texture.
use crate::map::{ImageKey, Image};
use crate::video::VideoLayer;
use crate::Engine;
use std::sync::Arc;

/// GS texture of the video in the scene (`MovieStartFromMemory` without the 0x400 bit of the flags).
pub const TBP_FILM: u16 = 0x2f00;
/// PSMCT16: the format requested by the flags 0x880 of the scripts.
pub const PSM_FILM: u8 = 2;

impl ImageKey {
    pub fn est_film(&self) -> bool { self.tbp == TBP_FILM && self.psm == PSM_FILM }
}

/// Screen off (opaque black) as long as no image is decoded.
pub(crate) fn image_off(width_value: u32, height_value: u32) -> Image {
    Image { width_value, height_value, rgba: [0, 0, 0, 128].repeat((width_value * height_value) as usize), key_value: ImageKey { tbp: TBP_FILM, cbp: 0, csa: 0, psm: PSM_FILM }, name_value: None }
}

const MODE: usize = 0x0030_d410; // g_MovieMode
const ACTIVE: usize = 0x0030_d408; // g_MovieMemActive
const WORK: usize = 0x0058_fe60; // g_MovieMemWork
/// Fields of `MovieWork` (types_core.h).
const BYTES: usize = 0xf7124;
const NUMBER: usize = 0xf713c;
const READY: usize = 0xf7144;
const BUFFER: usize = 0xf7160;
/// File header and that of each piece.
const IN_HEAD_FILM: usize = 0x20;
const IN_HEAD_PIECE: usize = 16;
const SIZE_MAX: usize = 16 << 20;

/// Video file in memory: `MovieHeader` header then one piece per image {?, bytes, images = 1, ?}.
pub struct Film {
    data_value: Vec<u8>,
    pub width_value: u32,
    pub height_value: u32,
    /// Precision of the continuous coefficient (`ipuControl`, bits 16-17).
    idp: u32,
    /// Start and end of the data of each image.
    images: Vec<(usize, usize)>,
}

fn word_value(d: &[u8], a: usize) -> u32 { d.get(a..a + 4).map_or(0, |o| u32::from_le_bytes(o.try_into().unwrap())) }

impl Film {
    pub fn read_data(data_value: Vec<u8>) -> Option<Film> {
        let size_value = word_value(&data_value, 0x0c);
        let (width_value, height_value) = (size_value & 0xffff, size_value >> 16);
        if width_value == 0 || height_value == 0 || width_value > 1024 || height_value > 1024 || width_value % 16 != 0 || height_value % 16 != 0 { return None; }
        let idp = word_value(&data_value, 0) >> 16 & 3;
        let mut images = Vec::new();
        let mut a = IN_HEAD_FILM;
        while a + IN_HEAD_PIECE <= data_value.len() {
            let (bytes_value, count_data) = (word_value(&data_value, a + 4) as usize, word_value(&data_value, a + 8));
            let start_data = a + IN_HEAD_PIECE;
            // images = 0xffffffff: end, the game restarts at the first piece.
            if count_data == u32::MAX || bytes_value == 0 || start_data + bytes_value > data_value.len() { break; }
            // Several images per piece: separated by a start code (no file noted does so).
            let mut d = start_data;
            for _ in 1..count_data.min(4096) {
                let Some(n) = data_value[d..start_data + bytes_value].windows(3).position(|o| o == [0, 0, 1]) else { break };
                images.push((d, d + n + 4));
                d += n + 4;
            }
            images.push((d, start_data + bytes_value));
            a = start_data + bytes_value;
        }
        (!images.is_empty()).then_some(Film { data_value, width_value, height_value, idp, images })
    }

    pub fn count_data(&self) -> usize { self.images.len() }

    /// Planes of image `n`, as the IDEC gives them before conversion.
    pub fn decode(&self, n: usize) -> Result<ffx_fmv::ImageYuv, String> {
        let (a, b) = *self.images.get(n).ok_or("frame outside the movie")?;
        ffx_fmv::decode_idec(&self.data_value[a..b], self.width_value, self.height_value, self.idp).map_err(|e| format!("image {n} : {} (bit {})", e.message, e.bit))
    }
}

/// What the game thread gives for an image.
#[derive(Clone)]
pub struct FilmState { pub film: Arc<Film>, pub image: usize }

/// Game thread side: keeps the copy of the file in progress.
#[derive(Default)]
pub struct TrackingFilm { address_value: usize, film: Option<Arc<Film>> }

impl TrackingFilm {
    pub fn reading(&mut self, ram: &[u8]) -> Option<FilmState> {
        if word_value(ram, MODE) != 2 || word_value(ram, ACTIVE) == 0 { return None; }
        let work_value = (word_value(ram, WORK) & 0x1ff_ffff) as usize;
        if work_value == 0 || word_value(ram, work_value + READY) == 0 { return None; }
        let (address_value, bytes_value) = ((word_value(ram, work_value + BUFFER) & 0x1ff_ffff) as usize, word_value(ram, work_value + BYTES) as usize);
        if address_value == 0 || bytes_value <= IN_HEAD_FILM || bytes_value > SIZE_MAX { return None; }
        let zone = ram.get(address_value..address_value + bytes_value)?;
        // Same address and same size: the start of the first image tells two films apart.
        let guard_value = self.address_value == address_value && self.film.as_ref().is_some_and(|f| f.data_value.len() == bytes_value && f.data_value[..0x80.min(bytes_value)] == zone[..0x80.min(bytes_value)]);
        if !guard_value {
            self.film = Film::read_data(zone.to_vec()).map(Arc::new);
            self.address_value = address_value;
        }
        let film = self.film.clone()?;
        // The counter advances after the image is sent to the texture.
        let image = (word_value(ram, work_value + NUMBER).saturating_sub(1) as usize).min(film.count_data() - 1);
        Some(FilmState { film, image })
    }
}

/// Engine thread side: decodes when the image changes.
#[derive(Default)]
pub struct ReaderFilm { shown_value: Option<(usize, usize)>, layer_value: Option<((u32, u32), VideoLayer)>, failures: u32 }

impl ReaderFilm {
    /// The scenery texture was recreated (map change).
    pub fn forget(&mut self) { self.shown_value = None; }

    /// Converts the film's image into the map's screen texture. An unreadable image keeps the previous one.
    pub fn show_value(&mut self, m: &Engine, screen: &wgpu::Texture, state_value: &FilmState) {
        let key_value = (Arc::as_ptr(&state_value.film) as usize, state_value.image);
        let dimensions = (state_value.film.width_value, state_value.film.height_value);
        if self.shown_value == Some(key_value) || (screen.width(), screen.height()) != dimensions { return; }
        self.shown_value = Some(key_value);
        match state_value.film.decode(state_value.image) {
            Ok(plans) => {
                if self.layer_value.as_ref().map(|c| c.0) != Some(dimensions) { self.layer_value = Some((dimensions, VideoLayer::new_film(m, dimensions.0, dimensions.1))); }
                let Some((_, layer_value)) = &self.layer_value else { return };
                layer_value.send_value(m, &plans);
                layer_value.convert(m, &screen.create_view(&Default::default()));
            }
            Err(e) => { self.failures += 1; if self.failures <= 3 { eprintln!("ENGINE in-scene video: {e}"); } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iso() -> String { std::env::var("FFX_ISO").unwrap_or_default() }
    /// Disc directory 0x31: the video with identifier `id` (0x68..0x78) is its file `id - 0x32`.
    const FOLDER: u32 = 16164;

    /// Processor reference: the IPU's `yuv2rgb`, then 16-bit output, alpha 128.
    fn reference(film: &Film, n: usize) -> Vec<u8> {
        let mut rgba = film.decode(n).unwrap().to_rgba().pixels;
        for p in rgba.chunks_exact_mut(4) {
            for c in &mut p[..3] { *c &= 0xf8; }
            p[3] = 128;
        }
        rgba
    }

    /// The GPU pass renders exactly the processor reference (Vulkan then GL).
    #[test]
    fn conversion_per_gpu() {
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&iso())) else { return eprintln!("no ISO: test skipped") };
        let film = Arc::new(Film::read_data(iso.read_data(FOLDER + 0x6a - 0x32).unwrap()).expect("film illisible"));
        for gles in [false, true] {
            let Ok(m) = Engine::new_value(gles) else { eprintln!("no GPU (gles {gles}): skipped"); continue };
            let screen = m.device.create_texture(&wgpu::TextureDescriptor { label: None, size: wgpu::Extent3d { width: 128, height: 64, depth_or_array_layers: 1 }, mip_level_count: 1,
                sample_count: 1, dimension: wgpu::TextureDimension::D2, format: crate::FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC, view_formats: &[] });
            let mut reader = ReaderFilm::default();
            for image in [200, 400] {
                reader.show_value(&m, &screen, &FilmState { film: film.clone(), image });
                let (gpu, cpu) = (m.reread(&screen), reference(&film, image));
                let gap = gpu.iter().zip(&cpu).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                let different = gpu.iter().zip(&cpu).filter(|(a, b)| a != b).count();
                eprintln!("{} frame {image}: {different} bytes differ, max gap {gap}", m.name_value);
                assert_eq!((gpu.len(), different), (cpu.len(), 0));
                if let Ok(folder_value) = std::env::var("FFX_TEST_PPM") {
                    let mut s = b"P6\n128 64\n255\n".to_vec();
                    s.extend(gpu.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                    std::fs::write(format!("{folder_value}/gpu_{gles}_{image}.ppm"), s).unwrap();
                }
            }
        }
    }

    /// All the films requested by the scripts, image by image. `FFX_TEST_PPM` = directory: three images written.
    #[test]
    fn disc_films() {
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&iso())) else { return eprintln!("no ISO: test skipped") };
        for id in [0x6au32, 0x6b, 0x6d, 0x72, 0x73, 0x74] {
            let film = Film::read_data(iso.read_data(FOLDER + id - 0x32).unwrap()).expect("film illisible");
            assert_eq!((film.width_value, film.height_value), (128, 64));
            let faults: Vec<String> = (0..film.count_data()).filter_map(|n| film.decode(n).err()).collect();
            eprintln!("movie {id:#x}: {} frames, {} unreadable {:?}", film.count_data(), faults.len(), faults.first());
            assert!(faults.is_empty());
            if let Ok(folder_value) = std::env::var("FFX_TEST_PPM") {
                for n in [0, film.count_data() / 3, film.count_data() * 2 / 3] {
                    let mut s = b"P6\n128 64\n255\n".to_vec();
                    s.extend(reference(&film, n).chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                    std::fs::write(format!("{folder_value}/film_{id:x}_{n}.ppm"), s).unwrap();
                }
            }
        }
    }

    /// The map with screens: a single film texture, at the films' size.
    #[test]
    fn maps_screens() {
        let Ok(mut iso) = ffx_assets::iso::Iso::open_data(std::path::Path::new(&iso())) else { return eprintln!("no ISO: test skipped") };
        for map_value in [166u32, 169, 170, 189, 193] {
            let (g, t) = (iso.read_data(10261 + 2 * map_value + 1).unwrap(), iso.read_data(10261 + 2 * map_value).unwrap());
            let p = crate::map::prepare(&g, &t).unwrap();
            let screens: Vec<(u32, u32)> = p.images.iter().filter(|i| i.key_value.est_film()).map(|i| (i.width_value, i.height_value)).collect();
            assert_eq!(screens, [(128, 64)], "map {map_value}");
        }
    }

    #[test]
    fn tracking_ram() {
        let mut ram = vec![0u8; 0x100_0000];
        let pose = |ram: &mut [u8], a: usize, v: u32| ram[a..a + 4].copy_from_slice(&v.to_le_bytes());
        let (work_value, film) = (0x10_0000, 0x40_0000);
        for (a, v) in [(MODE, 2), (ACTIVE, 1), (WORK, work_value as u32), (work_value + READY, 1), (work_value + BUFFER, film as u32), (work_value + BYTES, 0x70), (work_value + NUMBER, 2)] { pose(&mut ram, a, v); }
        pose(&mut ram, film + 0x0c, 64 << 16 | 128);
        for k in 0..2 { pose(&mut ram, film + 0x20 + 0x20 * k + 4, 16); pose(&mut ram, film + 0x20 + 0x20 * k + 8, 1); }
        pose(&mut ram, film + 0x68, u32::MAX);
        let mut tracking = TrackingFilm::default();
        let a = tracking.reading(&ram).unwrap();
        assert_eq!((a.film.count_data(), a.image), (2, 1));
        assert!(Arc::ptr_eq(&a.film, &tracking.reading(&ram).unwrap().film));
        pose(&mut ram, MODE, 1);
        assert!(tracking.reading(&ram).is_none());
    }
}
