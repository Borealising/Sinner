//! Images of the player's pack: DDS (DXT1/3/5, BC7, 32-bit uncompressed) and PNG. The folder is untrusted: every size and offset is
//! checked, and anything odd leaves the disc texture in place.
use crate::Name;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{mpsc::{Receiver, Sender}, Arc, RwLock}};
use twox_hash::xxhash3_64::Hasher;

pub struct Pack { files: HashMap<Name, PathBuf>, /** Test mode: every name asked for, none of them served. */ probe: Option<std::sync::Mutex<std::collections::BTreeSet<Name>>> }

/// Pixel layout of a loaded image.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format { Rgba8, Bc1, Bc2, Bc3, Bc7 }

impl Format {
    /// Block side in pixels and bytes per block.
    pub fn block(self) -> (usize, usize) { match self { Format::Rgba8 => (1, 4), Format::Bc1 => (4, 8), _ => (4, 16) } }
    fn size(self, w: usize, h: usize) -> usize { let (side, bytes) = self.block(); w.div_ceil(side) * h.div_ceil(side) * bytes }
}

/// What the graphics chip can take.
#[derive(Clone, Copy, Debug)]
pub struct Caps { /** Reads BC textures natively. */ pub bc: bool, /** Largest side kept. */ pub max_size: u32 }

/// An image and its smaller versions, from the largest down.
pub struct ImageHd { pub width_value: u32, pub height_value: u32, pub format: Format, pub levels_value: Vec<Vec<u8>> }

/// Largest side accepted in a file, and largest file read.
const MAX_SIDE: u32 = 8192;
const MAX_FILE: u64 = 384 << 20;

static ACTIVE: RwLock<Option<Arc<Pack>>> = RwLock::new(None);

/// Chooses the pack folder (`None`: disc textures). Returns the number of images found.
pub fn rule(folder_value: Option<&Path>) -> usize {
    let p = folder_value.map(Pack::open_data).filter(|p| !p.files.is_empty());
    let n = p.as_ref().map_or(0, |p| p.files.len());
    *ACTIVE.write().unwrap() = p.map(Arc::new);
    n
}

/// Test mode (no real pack at hand): every name the engine looks up is noted, then `write_probe` makes a marked image for each.
pub fn rule_probe() { *ACTIVE.write().unwrap() = Some(Arc::new(Pack { files: HashMap::new(), probe: Some(Default::default()) })); }

/// Writes a 512x512 checkerboard under each noted name, alternately as DXT1 DDS and as PNG. Returns how many.
pub fn write_probe(dir: &Path) -> std::io::Result<usize> {
    let Some(pack) = active_value() else { return Ok(0) };
    let Some(probe) = &pack.probe else { return Ok(0) };
    std::fs::create_dir_all(dir)?;
    const SIDE: usize = 512;
    let names = probe.lock().unwrap();
    for (n, &(t, p)) in names.iter().enumerate() {
        let color: [u8; 4] = [[255, 0, 255, 128], [0, 255, 255, 128], [255, 255, 0, 128], [0, 255, 0, 128]][t as usize % 4];
        let dark = [color[0] / 4, color[1] / 4, color[2] / 4, 128];
        let at = |x: usize, y: usize| if (x / 32 + y / 32) % 2 == 0 { color } else { dark };
        let name = format!("{t:016x}-{p:016x}-00005913");
        if n % 2 == 0 {
            let mut d = vec![0u8; 128];
            d[..4].copy_from_slice(b"DDS ");
            for (o, v) in [(4, 124u32), (12, SIDE as u32), (16, SIDE as u32), (80, 4)] { d[o..o + 4].copy_from_slice(&v.to_le_bytes()); }
            d[84..88].copy_from_slice(b"DXT1");
            for y in (0..SIDE).step_by(4) {
                for x in (0..SIDE).step_by(4) {
                    let c = at(x, y);
                    let c = ((c[0] as u16 >> 3) << 11 | (c[1] as u16 >> 2) << 5 | c[2] as u16 >> 3).to_le_bytes();
                    d.extend_from_slice(&[c[0], c[1], c[0], c[1], 0, 0, 0, 0]);
                }
            }
            std::fs::write(dir.join(name + ".dds"), d)?;
        } else {
            let pixels: Vec<u8> = (0..SIDE * SIDE).flat_map(|i| at(i % SIDE, i / SIDE)).collect();
            let mut e = png::Encoder::new(std::fs::File::create(dir.join(name + ".png"))?, SIDE as u32, SIDE as u32);
            e.set_color(png::ColorType::Rgba);
            e.write_header()?.write_image_data(&pixels)?;
        }
    }
    Ok(names.len())
}

pub fn active_value() -> Option<Arc<Pack>> { ACTIVE.read().unwrap().clone() }

impl Pack {
    /// Every `<texture>-<palette>[-r<region>]-<format>.dds|png` of the folder and its sub-folders (PCSX2 `dumps` folders excepted).
    /// Same name twice: a `replacements` folder wins, then DDS over PNG, then the shallower path, then alphabetical order.
    pub fn open_data(folder_value: &Path) -> Pack {
        let mut found: HashMap<Name, ((bool, bool, usize), PathBuf)> = HashMap::new();
        let mut todo = vec![(folder_value.to_path_buf(), 0, false)];
        while let Some((d, depth, replacements)) = todo.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let path = e.path();
                let lower = e.file_name().to_string_lossy().to_ascii_lowercase();
                if e.file_type().is_ok_and(|t| t.is_dir()) {
                    if depth < 6 && lower != "dumps" { todo.push((path, depth + 1, replacements || lower == "replacements")); }
                    continue;
                }
                let dds = lower.ends_with(".dds");
                if !dds && !lower.ends_with(".png") { continue; }
                let mut m = lower[..lower.len() - 4].split('-').map(|m| u64::from_str_radix(m, 16));
                let (Some(Ok(t)), Some(Ok(p))) = (m.next(), m.next()) else { continue };
                let rank = (!replacements, !dds, depth);
                match found.get(&(t, p)) {
                    Some((r, other)) if (*r, other) <= (rank, &path) => {}
                    _ => { found.insert((t, p), (rank, path)); }
                }
            }
        }
        Pack { files: found.into_iter().map(|(n, (_, p))| (n, p)).collect(), probe: None }
    }

    pub fn contains_value(&self, n: &Name) -> bool {
        match &self.probe { Some(noted) => { noted.lock().unwrap().insert(*n); true } None => self.files.contains_key(n) }
    }

    fn read(&self, n: &Name) -> Option<Vec<u8>> {
        if self.probe.is_some() { self.contains_value(n); }
        let path = self.files.get(n)?;
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE { return None; }
        std::fs::read(path).ok()
    }

    /// Image with its smaller versions.
    pub fn read_data(&self, n: &Name, caps: Caps) -> Option<ImageHd> { load(&self.read(n)?, caps, true, None) }

    /// Image patched by `edit` before the smaller versions are made; `edit` returns false to give the image up.
    pub fn read_touched_up(&self, n: &Name, caps: Caps, reductions: bool, mut edit: impl FnMut(Format, &mut [u8], usize, usize) -> bool) -> Option<ImageHd> {
        load(&self.read(n)?, caps, reductions, Some(&mut edit))
    }

    /// First zone (x, y, width, height) of the texture that holds the pack's image; the whole image is also searched, stored in blocks.
    pub fn find_value(&self, t: &crate::Texture, zones: &[[usize; 4]]) -> Option<(Name, [usize; 4])> {
        if t.indices.len() < t.width_value * t.height_value { return None; }
        let palette = crate::fingerprint_palette(t.palette);
        zones.iter().filter(|&&[x, y, l, h]| l > 0 && h > 0 && x + l <= t.width_value && y + h <= t.height_value).find_map(|&z| {
            let [x, y, l, h] = z;
            let texels: Vec<u8> = (y..y + h).flat_map(|v| t.indices[v * t.width_value + x..][..l].iter().copied()).collect();
            let n = (Hasher::oneshot(&texels), palette);
            if self.contains_value(&n) { return Some((n, z)); }
            if (l, h) != (t.width_value, t.height_value) || !l.is_power_of_two() || !h.is_power_of_two() { return None; }
            let n = (crate::fingerprint_texels(t), palette);
            self.contains_value(&n).then_some((n, z))
        })
    }

    /// Several images at once, on the free cores.
    pub fn read_all(&self, names_value: &[Option<Name>], caps: Caps) -> Vec<Option<ImageHd>> {
        let threads_value = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
        let next_value = std::sync::atomic::AtomicUsize::new(0);
        let mut output: Vec<Option<ImageHd>> = names_value.iter().map(|_| None).collect();
        let read_back: Vec<_> = std::thread::scope(|s| {
            let f: Vec<_> = (0..threads_value).map(|_| s.spawn(|| {
                let mut v = vec![];
                loop {
                    let k = next_value.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(n) = names_value.get(k) else { return v };
                    if let Some(i) = n.as_ref().and_then(|n| self.read_data(n, caps)) { v.push((k, i)); }
                }
            })).collect();
            f.into_iter().flat_map(|f| f.join().unwrap_or_default()).collect()
        });
        for (k, i) in read_back { output[k] = Some(i); }
        output
    }
}

struct Raw { format: Format, w: usize, h: usize, levels: Vec<Vec<u8>> }

fn read_dds(d: &[u8]) -> Option<Raw> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if d.get(..4)? != b"DDS " || u(4)? != 124 { return None; }
    let (h, w) = (u(12)?, u(16)?);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE { return None; }
    let (w, h) = (w as usize, h as usize);
    let mut start = 128;
    // Channel byte positions of an uncompressed image (red, green, blue, alpha).
    let mut channels = [Some(0), Some(1), Some(2), Some(3)];
    let format = if u(80)? & 4 != 0 {
        match d.get(84..88)? {
            b"DXT1" => Format::Bc1,
            b"DXT3" => Format::Bc2,
            b"DXT5" => Format::Bc3,
            b"DX10" => {
                start = 148;
                if u(132)? != 3 || u(140)? > 1 { return None; } // 2D, single image
                match u(128)? {
                    70..=72 => Format::Bc1, 73..=75 => Format::Bc2, 76..=78 => Format::Bc3, 97..=99 => Format::Bc7,
                    27..=29 => Format::Rgba8,
                    87 | 90 | 91 => { channels = [Some(2), Some(1), Some(0), Some(3)]; Format::Rgba8 }
                    _ => return None,
                }
            }
            _ => return None,
        }
    } else {
        if u(80)? & 0x40 == 0 || u(88)? != 32 { return None; }
        for (k, c) in channels.iter_mut().enumerate() {
            let mask = u(92 + 4 * k)?;
            *c = match mask { 0xff => Some(0), 0xff00 => Some(1), 0xff_0000 => Some(2), 0xff00_0000 => Some(3), 0 if k == 3 => None, _ => return None };
        }
        if u(80)? & 1 == 0 { channels[3] = None; }
        Format::Rgba8
    };
    if format != Format::Rgba8 && (w % 4 != 0 || h % 4 != 0) { return None; }
    let count = (u(28)? as usize).clamp(1, w.max(h).ilog2() as usize + 1);
    let mut levels: Vec<Vec<u8>> = vec![];
    for n in 0..count {
        let size = format.size((w >> n).max(1), (h >> n).max(1));
        let Some(bytes) = d.get(start..start + size) else { break };
        levels.push(bytes.to_vec());
        start += size;
    }
    if levels.is_empty() { return None; }
    if format == Format::Rgba8 && channels != [Some(0), Some(1), Some(2), Some(3)] {
        for p in levels.iter_mut().flat_map(|l| l.chunks_exact_mut(4)) {
            let s = [p[0], p[1], p[2], p[3]];
            for k in 0..4 { p[k] = channels[k].map_or(128, |c| s[c]); }
        }
    }
    Some(Raw { format, w, h, levels })
}

fn read_png(d: &[u8]) -> Option<Raw> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(d));
    let (w, h) = { let i = decoder.read_header_info().ok()?; (i.width, i.height) };
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE { return None; }
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut data).ok()?;
    let data = data.get(..info.buffer_size())?;
    // Without an alpha channel the image is opaque (128 on the GS).
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 128]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 128]).collect(),
        png::ColorType::Indexed => return None,
    };
    let (w, h) = (w as usize, h as usize);
    (rgba.len() == w * h * 4).then(|| Raw { format: Format::Rgba8, w, h, levels: vec![rgba] })
}

/// Software decoding of BC1/2/3 for chips without BC.
fn to_rgba(format: Format, data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0; w * h * 4];
    let across = w.div_ceil(4);
    for (n, b) in data.chunks_exact(format.block().1).enumerate() {
        let pixels = match format {
            Format::Bc1 => decode_color(b, true),
            Format::Bc2 => {
                let alpha = u64::from_le_bytes(b[..8].try_into().unwrap());
                let mut p = decode_color(&b[8..], false);
                for (i, p) in p.iter_mut().enumerate() { p[3] = (alpha >> (4 * i) & 15) as u8 * 17; }
                p
            }
            _ => decode_block(b),
        };
        for (i, p) in pixels.iter().enumerate() {
            let (x, y) = (n % across * 4 + i % 4, n / across * 4 + i / 4);
            if x < w && y < h { out[(y * w + x) * 4..][..4].copy_from_slice(p); }
        }
    }
    out
}

fn decompress(raw: &mut Raw) -> Option<()> {
    if raw.format == Format::Rgba8 { return Some(()); }
    if raw.format == Format::Bc7 {
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| eprintln!("texture pack: BC7 images are ignored, this graphics chip cannot read them"));
        return None;
    }
    for (n, level) in raw.levels.iter_mut().enumerate() { *level = to_rgba(raw.format, level, (raw.w >> n).max(1), (raw.h >> n).max(1)); }
    raw.format = Format::Rgba8;
    Some(())
}

/// One half-size level made from another (BC3 and RGBA8 only).
fn halve(format: Format, level: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    if format == Format::Bc3 {
        let pixels = if w % 4 == 0 && h % 4 == 0 && w >= 4 && h >= 4 { reduce_bc3(level, w, h) } else {
            let full: Vec<Pixel> = to_rgba(format, level, w, h).chunks_exact(4).map(|p| p.try_into().unwrap()).collect();
            reduce(&full, w, h)
        };
        return encode(&pixels, nw, nh);
    }
    let pixels: Vec<Pixel> = level.chunks_exact(4).map(|p| p.try_into().unwrap()).collect();
    reduce(&pixels, w, h).concat()
}

type Edit<'a> = &'a mut dyn FnMut(Format, &mut [u8], usize, usize) -> bool;

/// Decodes a DDS or PNG file into something the chip can take.
pub fn load(d: &[u8], caps: Caps, reductions: bool, edit: Option<Edit>) -> Option<ImageHd> {
    let mut raw = if d.starts_with(b"DDS ") { read_dds(d)? } else { read_png(d)? };
    if !caps.bc { decompress(&mut raw)?; }
    // BC1 and BC2 blocks are not patched in place.
    if edit.is_some() && matches!(raw.format, Format::Bc1 | Format::Bc2) { decompress(&mut raw)?; }
    // Too large for the chip: start at a smaller level.
    let max = caps.max_size.max(4) as usize;
    while raw.w.max(raw.h) > max {
        if raw.levels.len() == 1 {
            if !matches!(raw.format, Format::Rgba8 | Format::Bc3) { return None; }
            raw.levels[0] = halve(raw.format, &raw.levels[0], raw.w, raw.h);
        } else { raw.levels.remove(0); }
        (raw.w, raw.h) = ((raw.w / 2).max(1), (raw.h / 2).max(1));
    }
    if raw.format != Format::Rgba8 && (raw.w % 4 != 0 || raw.h % 4 != 0) { return None; }
    if let Some(edit) = edit {
        let before = raw.levels[0].clone();
        if !edit(raw.format, &mut raw.levels[0], raw.w, raw.h) { return None; }
        if before != raw.levels[0] { raw.levels.truncate(1); }
    }
    // Missing smaller versions are made here, for the two formats this module can write.
    if reductions && raw.levels.len() == 1 && matches!(raw.format, Format::Rgba8 | Format::Bc3) {
        let (mut w, mut h) = (raw.w, raw.h);
        while w > 1 || h > 1 {
            let next = halve(raw.format, raw.levels.last()?, w, h);
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            raw.levels.push(next);
        }
    }
    Some(ImageHd { width_value: raw.w as u32, height_value: raw.h as u32, format: raw.format, levels_value: raw.levels })
}

/// Lays a `[x, y, w, h]` patch, given in original texels, over an HD image `factor` times the original size.
/// False when this format or factor cannot take it.
pub fn pose(format: Format, base: &mut [u8], width: usize, factor: usize, [x, y, l, h]: [usize; 4], rgba: &[[u8; 4]]) -> bool {
    if factor == 0 || rgba.len() < l * h || (x + l) * factor > width { return false; }
    // HD pixel position between the centres of neighbouring texels, in 2*factor steps.
    let sample = |i: usize, j: usize| -> Pixel {
        let s = 2 * factor;
        let axis = |v: usize, max: usize| { let v = (2 * v + 1).saturating_sub(factor).min((max - 1) * s); (v / s, (v / s + 1).min(max - 1), (v % s) as u32) };
        let ((a, b, f), (c, d, g)) = (axis(i, l), axis(j, h));
        let s = s as u32;
        std::array::from_fn(|k| { let v = |u: usize, w: usize| rgba[w * l + u][k] as u32; (((v(a, c) * (s - f) + v(b, c) * f) * (s - g) + (v(a, d) * (s - f) + v(b, d) * f) * g + s * s / 2) / (s * s)) as u8 })
    };
    match format {
        Format::Rgba8 => {
            if (y + h) * factor * width * 4 > base.len() { return false; }
            for j in 0..h * factor { for i in 0..l * factor { base[((y * factor + j) * width + x * factor + i) * 4..][..4].copy_from_slice(&sample(i, j)); } }
        }
        Format::Bc3 if factor == 4 => {
            if (y + h) * 16 * (width / 4) > base.len() { return false; }
            for j in 0..h {
                for i in 0..l {
                    let block: [Pixel; 16] = std::array::from_fn(|p| sample(i * 4 + p % 4, j * 4 + p / 4));
                    base[((y + j) * (width / 4) + x + i) * 16..][..16].copy_from_slice(&encode_block(&block));
                }
            }
        }
        _ => return false,
    }
    true
}

/// Ignores the image's alpha: 128 (opaque) everywhere. BC7 is left as is.
pub fn opaque(format: Format, base: &mut [u8]) {
    match format {
        Format::Bc3 => for b in base.chunks_exact_mut(16) { b[..8].copy_from_slice(&[128, 128, 0, 0, 0, 0, 0, 0]); },
        Format::Rgba8 => for p in base.chunks_exact_mut(4) { p[3] = 128; },
        _ => {}
    }
}

/// Reads off the drawing thread, one at a time in the order asked.
pub struct Loader { requests: Sender<(u64, Request)>, received: std::sync::Mutex<Receiver<(u64, Option<ImageHd>)>>, expected_value: usize }

type Request = Box<dyn FnOnce() -> Option<ImageHd> + Send>;

impl Default for Loader {
    fn default() -> Loader {
        let (requests, a_read) = std::sync::mpsc::channel::<(u64, Request)>();
        let (read_back, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || for (key_value, read_data) in a_read {
            let image = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read_data)).ok().flatten();
            if read_back.send((key_value, image)).is_err() { return; }
        });
        Loader { requests, received: received.into(), expected_value: 0 }
    }
}

impl Loader {
    pub fn request_value(&mut self, key_value: u64, read_data: impl FnOnce() -> Option<ImageHd> + Send + 'static) {
        if self.requests.send((key_value, Box::new(read_data))).is_ok() { self.expected_value += 1; }
    }

    /// Images arrived since the last call.
    pub fn received(&mut self) -> Vec<(u64, Option<ImageHd>)> {
        if self.expected_value == 0 { return vec![]; }
        let received = self.received.get_mut().unwrap();
        let v: Vec<_> = received.try_iter().collect();
        self.expected_value -= v.len();
        v
    }
}

/// Key of a name in a `Loader`.
pub fn key(n: &Name) -> u64 { n.0 ^ n.1.rotate_left(1) }

type Pixel = [u8; 4];


fn color_value(c: u16) -> [u16; 3] {
    let (r, v, b) = (c >> 11, c >> 5 & 63, c & 31);
    [r << 3 | r >> 2, v << 2 | v >> 4, b << 3 | b >> 2]
}

fn decode_block(b: &[u8]) -> [Pixel; 16] {
    let (a0, a1) = (b[0] as u16, b[1] as u16);
    let alphas: [u8; 8] = std::array::from_fn(|i| (match i as u16 {
        0 => a0, 1 => a1,
        i if a0 > a1 => ((8 - i) * a0 + (i - 1) * a1) / 7,
        6 => 0, 7 => 255,
        i => ((6 - i) * a0 + (i - 1) * a1) / 5,
    }) as u8);
    let bits = (0..6).fold(0u64, |v, i| v | (b[2 + i] as u64) << (8 * i));
    let color = decode_color(&b[8..16], false);
    std::array::from_fn(|i| { let [r, v, bl, _] = color[i]; [r, v, bl, alphas[(bits >> (3 * i) & 7) as usize]] })
}

/// BC1 colour block; `punch_through` enables the 3-colour + transparent mode (DXT1 only). Opaque alpha is 128, as on the GS.
fn decode_color(b: &[u8], punch_through: bool) -> [Pixel; 16] {
    let (v0, v1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (c0, c1) = (color_value(v0), color_value(v1));
    let three = punch_through && v0 <= v1;
    let tints: [Pixel; 4] = std::array::from_fn(|i| {
        if three && i == 3 { return [0; 4]; }
        let c: [u8; 3] = std::array::from_fn(|k| (match i { 0 => c0[k], 1 => c1[k], 2 if three => (c0[k] + c1[k]) / 2, 2 => (2 * c0[k] + c1[k]) / 3, _ => (c0[k] + 2 * c1[k]) / 3 }) as u8);
        [c[0], c[1], c[2], 128]
    });
    let ranks = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    std::array::from_fn(|i| tints[(ranks >> (2 * i) & 3) as usize])
}

fn average(p: [Pixel; 4]) -> Pixel { std::array::from_fn(|k| (p.iter().map(|p| p[k] as u16).sum::<u16>() / 4) as u8) }

/// Half of a BC3 image, block by block: the whole image is never decompressed.
fn reduce_bc3(d: &[u8], l: usize, h: usize) -> Vec<Pixel> {
    let mut s = vec![[0; 4]; l * h / 4];
    for (n, b) in d.chunks_exact(16).enumerate() {
        let (bx, by, p) = (n % (l / 4), n / (l / 4), decode_block(b));
        for q in 0..4 {
            let (x, y) = (q % 2, q / 2);
            let o = y * 8 + x * 2;
            s[(by * 2 + y) * (l / 2) + bx * 2 + x] = average([p[o], p[o + 1], p[o + 4], p[o + 5]]);
        }
    }
    s
}

fn reduce(p: &[Pixel], l: usize, h: usize) -> Vec<Pixel> {
    let (nl, nh) = ((l / 2).max(1), (h / 2).max(1));
    (0..nl * nh).map(|n| {
        let (x, y) = (n % nl * 2, n / nl * 2);
        let read_data = |x: usize, y: usize| p[y.min(h - 1) * l + x.min(l - 1)];
        average([read_data(x, y), read_data(x + 1, y), read_data(x, y + 1), read_data(x + 1, y + 1)])
    }).collect()
}

fn encode(p: &[Pixel], l: usize, h: usize) -> Vec<u8> {
    let mut s = Vec::with_capacity(l.div_ceil(4) * h.div_ceil(4) * 16);
    for by in 0..h.div_ceil(4) {
        for bx in 0..l.div_ceil(4) {
            s.extend(encode_block(&std::array::from_fn(|i| p[(by * 4 + i / 4).min(h - 1) * l + (bx * 4 + i % 4).min(l - 1)])));
        }
    }
    s
}

/// Bounds = extremes of the block along the colour diagonal, oriented according to the variations of red and blue against green.
fn encode_block(p: &[Pixel; 16]) -> [u8; 16] {
    let (mut min, mut max) = ([255u8; 4], [0u8; 4]);
    for q in p { for k in 0..4 { min[k] = min[k].min(q[k]); max[k] = max[k].max(q[k]); } }
    let middle: [i32; 3] = std::array::from_fn(|k| (min[k] as i32 + max[k] as i32) / 2);
    let direction_value = |k: usize| p.iter().map(|q| (q[k] as i32 - middle[k]) * (q[1] as i32 - middle[1])).sum::<i32>() < 0;
    let (mut top_value, mut bottom) = (max, min);
    for k in [0, 2] { if direction_value(k) { std::mem::swap(&mut top_value[k], &mut bottom[k]); } }
    let tighten = |c: Pixel| (c[0] as u16 * 31 + 127) / 255 << 11 | (c[1] as u16 * 63 + 127) / 255 << 5 | (c[2] as u16 * 31 + 127) / 255;
    let (mut c0, mut c1) = (tighten(top_value), tighten(bottom));
    if c0 < c1 { std::mem::swap(&mut c0, &mut c1); }
    let (d0, d1) = (color_value(c0).map(i32::from), color_value(c1).map(i32::from));
    let axis_value: [i32; 3] = std::array::from_fn(|k| d0[k] - d1[k]);
    let length_value = axis_value.iter().map(|a| a * a).sum::<i32>();
    let (mut ranks_value, mut bits) = (0u32, 0u64);
    let gap = max[3] as i32 - min[3] as i32;
    for (i, q) in p.iter().enumerate() {
        if length_value > 0 {
            let t = (0..3).map(|k| (q[k] as i32 - d1[k]) * axis_value[k]).sum::<i32>();
            let n = ((3 * t + length_value / 2).max(0) / length_value).min(3);
            ranks_value |= [1, 3, 2, 0][n as usize] << (2 * i);
        }
        if gap > 0 {
            let n = (((q[3] - min[3]) as i32 * 7 + gap / 2) / gap) as usize;
            bits |= [1u64, 7, 6, 5, 4, 3, 2, 0][n] << (3 * i);
        }
    }
    let mut s = [0u8; 16];
    (s[0], s[1]) = (max[3], min[3]);
    s[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
    s[8..10].copy_from_slice(&c0.to_le_bytes());
    s[10..12].copy_from_slice(&c1.to_le_bytes());
    s[12..].copy_from_slice(&ranks_value.to_le_bytes());
    s
}

#[cfg(test)]
mod trials {
    use super::*;
    const BC: Caps = Caps { bc: true, max_size: 8192 };
    const NO_BC: Caps = Caps { bc: false, max_size: 1024 };

    #[test]
    fn gradient_encode_then_reread() {
        let p: [Pixel; 16] = std::array::from_fn(|i| [40 + 10 * i as u8, 200 - 8 * i as u8, 90, 8 * i as u8]);
        for (a, b) in p.iter().zip(decode_block(&encode_block(&p))) { for k in 0..4 { assert!(a[k].abs_diff(b[k]) < 30, "{a:?} {b:?}"); } }
        let uni = [[17, 130, 66, 128]; 16];
        for b in decode_block(&encode_block(&uni)) { assert!((0..4).all(|k| uni[0][k].abs_diff(b[k]) < 5), "{b:?}"); }
    }

    fn dds(fourcc: &[u8; 4], w: u8, h: u8, body: usize) -> Vec<u8> {
        let mut d = vec![0u8; 128 + body];
        d[..4].copy_from_slice(b"DDS "); d[4] = 124; d[80] = 4; d[84..88].copy_from_slice(fourcc); d[12] = h; d[16] = w;
        d
    }

    #[test]
    fn dds_formats_levels_and_refusals() {
        let sizes = |i: &ImageHd| i.levels_value.iter().map(Vec::len).collect::<Vec<_>>();
        let d = dds(b"DXT5", 16, 8, 128);
        assert_eq!(sizes(&load(&d, BC, true, None).unwrap()), [128, 32, 16, 16, 16]);
        assert!(load(&d[..200], BC, true, None).is_none());
        assert!(load(&dds(b"DXT5", 15, 8, 128), BC, true, None).is_none());
        assert_eq!(load(&dds(b"DXT1", 8, 8, 32), BC, true, None).unwrap().format, Format::Bc1);
        assert_eq!(load(&dds(b"DXT3", 8, 8, 64), NO_BC, false, None).unwrap().levels_value[0].len(), 256);
        // Supplied mip levels are kept.
        let mut d = dds(b"DXT1", 8, 8, 32 + 8 + 8 + 8); d[28] = 4;
        assert_eq!(sizes(&load(&d, BC, true, None).unwrap()), [32, 8, 8, 8]);
        let mut d = dds(b"DX10", 8, 8, 20 + 64); d[128] = 98; d[132] = 3; d[140] = 1;
        assert_eq!(load(&d, BC, true, None).unwrap().format, Format::Bc7);
        assert!(load(&d, NO_BC, true, None).is_none());
        for cut in 0..d.len() { let _ = load(&d[..cut], BC, true, None); }
    }

    #[test]
    fn png_read_reduced_and_damaged() {
        let mut d = vec![];
        { let mut e = png::Encoder::new(&mut d, 8, 4); e.set_color(png::ColorType::Rgb); e.write_header().unwrap().write_image_data(&[90; 96]).unwrap(); }
        let i = load(&d, BC, true, None).unwrap();
        assert_eq!((i.width_value, i.height_value, i.levels_value.len(), &i.levels_value[0][..4]), (8, 4, 4, &[90, 90, 90, 128][..]));
        assert_eq!(load(&d, Caps { bc: true, max_size: 4 }, false, None).unwrap().width_value, 4);
        assert!(load(&d[..40], BC, true, None).is_none());
        assert!(load(b"not an image", BC, true, None).is_none());
    }

    #[test]
    fn folder_priorities() {
        let d = std::env::temp_dir().join(format!("ffx-pack-{}", std::process::id()));
        for sub in ["SCES-50491/replacements/a", "SCES-50491/dumps", "other"] { std::fs::create_dir_all(d.join(sub)).unwrap(); }
        for f in ["other/1-2-13.dds", "SCES-50491/replacements/a/1-2-13.png", "SCES-50491/dumps/3-4-13.png", "5-6-r000100020003-00005913.PNG", "readme.txt"] { std::fs::write(d.join(f), b"").unwrap(); }
        let p = Pack::open_data(&d);
        assert!(p.files[&(1, 2)].ends_with("replacements/a/1-2-13.png"));
        assert!(!p.contains_value(&(3, 4)) && p.contains_value(&(5, 6)));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
