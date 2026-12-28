//! Launcher interface: SDL2 loaded dynamically, smooth TrueType text and help bubbles.
//!
//! Role: display an original home page, navigate with mouse/keyboard/gamepad, show
//! a simple explanation when hovering over each option, and
//! return the chosen options. `FFX_LAUNCHER_CAPTURE` mode: one picture, a PNG,
//! immediate output; `FFX_LAUNCHER_CAPTURE_HOVER=N` forces the bubble of option N.
//!
//! Inputs: resolved [`Value`], SDL events, optional `lanceur_fond.png` background,
//! real size of the window (resizing and HiDPI).
//! Outputs: [`ResultUi`] (choice + edited values) or a PNG.
//!
//! Origin: SDL2 via `libloading` like `main.rs:184-255`; text rendering by
//! `font.rs` (fontdue + embedded DejaVu); the window is recreated at the real
//! size in pixels (`SDL_GetWindowSizeInPixels`), not a stretched picture.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::mem::ManuallyDrop;
use std::path::Path;

use libloading::Library;

use super::layout::{self, Rect};
use super::options::{Category, Kind, OptionDef, Value, CATALOGUE};
use super::font as text_value;

// --- SDL 2.0 constants ------------------------------------------------------
const SDL_INIT_VIDEO: u32 = 0x0000_0020;
const SDL_INIT_GAMECONTROLLER: u32 = 0x0000_2000;
const SDL_WINDOW_SHOWN: u32 = 0x0000_0004;
const SDL_WINDOW_FULLSCREEN_DESKTOP: u32 = 0x1000_1000;
const SDL_TEXTUREACCESS_STREAMING: c_int = 1;
/// RGBA8888 = ABGR8888 on little-endian (same as `main.rs:55`).
const SDL_PIXELFORMAT_RGBA8888: u32 = if cfg!(target_endian = "little") { 0x1676_2004 } else { 0x1646_2004 };
const SDL_QUIT: u32 = 0x0000_0100;
const SDL_MOUSEMOTION: u32 = 0x0000_0400;
const SDL_MOUSEBUTTONDOWN: u32 = 0x0000_0401;
const SDL_TEXTINPUT: u32 = 0x0000_0420;
// SDL scancodes (as in `main.rs:60-76`).
const SC_RETURN_VALUE: usize = 40;
const SC_ECHAP: usize = 41;
const SC_CLEAR: usize = 42;
const SC_TAB: usize = 43;
const SC_RIGHT: usize = 79;
const SC_LEFT: usize = 80;
const SC_BOTTOM: usize = 81;
const SC_TOP: usize = 82;
const SC_SPACE: usize = 44;
// SDL_GameController buttons (as in `main.rs:78-92`).
const GC_A: c_int = 0;
const GC_B: c_int = 1;
const GC_SHOULDER_G: c_int = 9;
const GC_SHOULDER_D: c_int = 10;
const GC_DUP: c_int = 11;
const GC_DBAS: c_int = 12;
const GC_DLEFT: c_int = 13;
const GC_DRIGHT: c_int = 14;
const GC_AXIS_X: c_int = 0;
const GC_AXIS_Y: c_int = 1;

/// Reference logical resolution; the real resolution may be different.
const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
/// Text size at the reference resolution (user request).
const PX_TITLE: f32 = 40.0;
const PX_OPTION: f32 = 20.0;
const PX_HELP: f32 = 17.0;
const PX_TECHNIQUE: f32 = 14.0;
/// Colours of the launcher.
const OR: [u8; 4] = [255, 214, 130, 255];
const WHITE: [u8; 4] = [232, 238, 248, 255];
const BLUE_CLEAR: [u8; 4] = [150, 210, 255, 255];
const BLUE_PALE: [u8; 4] = [185, 220, 255, 255];
/// Dimming factor of the background under the panels.
const DARK: u8 = 3;

type FnInit = unsafe extern "C" fn(u32) -> c_int;
type FnErr = unsafe extern "C" fn() -> *const c_char;
type FnWindow = unsafe extern "C" fn(*const c_char, c_int, c_int, c_int, c_int, u32) -> *mut c_void;
type FnRenderer = unsafe extern "C" fn(*mut c_void, c_int, u32) -> *mut c_void;
type FnTexture = unsafe extern "C" fn(*mut c_void, u32, c_int, c_int, c_int) -> *mut c_void;
type FnUpdate = unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, c_int) -> c_int;
type FnCopy = unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, *const c_void) -> c_int;
type FnVoid = unsafe extern "C" fn(*mut c_void);
type FnRet1 = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnPresent = unsafe extern "C" fn(*mut c_void);
type FnPoll = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnKeys = unsafe extern "C" fn(*mut c_int) -> *const u8;
type FnSize = unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int);
type FnMouse = unsafe extern "C" fn(*mut c_int, *mut c_int) -> u32;
type FnDelay = unsafe extern "C" fn(u32);
type FnRetI = unsafe extern "C" fn() -> c_int;
type FnIsGc = unsafe extern "C" fn(c_int) -> c_int;
type FnGcOpen = unsafe extern "C" fn(c_int) -> *mut c_void;
type FnGcButton = unsafe extern "C" fn(*mut c_void, c_int) -> u8;
type FnGcAxis = unsafe extern "C" fn(*mut c_void, c_int) -> i16;

/// Opaque SDL event: only the fields used are read.
#[repr(align(8))]
struct SdlEvent {
    raw_value: [u8; 64],
}

impl SdlEvent {
    fn type_event(&self) -> u32 { u32::from_ne_bytes(self.raw_value[0..4].try_into().unwrap()) }
    fn button_mouse(&self) -> u8 { self.raw_value[13] }
    fn x(&self) -> i32 { i32::from_ne_bytes(self.raw_value[16..20].try_into().unwrap()) }
    fn y(&self) -> i32 { i32::from_ne_bytes(self.raw_value[20..24].try_into().unwrap()) }
    fn text_grabbed(&self) -> String {
        let end_value = self.raw_value[12..44].iter().position(|b| *b == 0).unwrap_or(32);
        String::from_utf8_lossy(&self.raw_value[12..12 + end_value]).into_owned()
    }
}

/// SDL2 loaded dynamically; the library stays mapped until the end of the
/// process (as in `main.rs:130-136`).
struct Sdl {
    _lib: ManuallyDrop<Library>,
    win: *mut c_void,
    ren: *mut c_void,
    tex: *mut c_void,
    tex_l: i32,
    tex_h: i32,
    gc: *mut c_void,
    f_poll: FnPoll,
    f_keys: FnKeys,
    f_update: FnUpdate,
    f_copy: FnCopy,
    f_present: FnPresent,
    f_clear: FnRet1,
    f_delay: FnDelay,
    f_size: FnSize,
    f_size_pixels: Option<FnSize>,
    f_create_texture: FnTexture,
    f_mouse: FnMouse,
    f_gc_button: FnGcButton,
    f_gc_axis: FnGcAxis,
    f_destroy_window: FnVoid,
    f_destroy_renderer: FnVoid,
    f_destroy_texture: FnVoid,
    buttons_prec: [u8; 512],
    pad_prec: [u8; 16],
}

fn sym<T: Copy>(lib: &Library, name_value: &[u8]) -> Result<T, String> {
    unsafe {
        lib.get::<T>(name_value).map(|s| *s)
            .map_err(|e| format!("missing SDL2 symbol {}: {e}", String::from_utf8_lossy(name_value)))
    }
}

impl Sdl {
    /// Opens the window and a texture at the real dimensions of the drawable area.
    fn open_data(full_screen: bool) -> Result<Self, String> {
        let names_value = ["libSDL2-2.0.so.0", "libSDL2-2.0.so", "SDL2.dll", "libSDL2.dylib"];
        let mut lib = None;
        let mut last_data = String::new();
        for n in names_value {
            match unsafe { Library::new(n) } {
                Ok(l) => { lib = Some(l); break; }
                Err(e) => last_data = format!("{n}: {e}"),
            }
        }
        let lib = ManuallyDrop::new(lib.ok_or_else(|| format!("SDL2 not found ({last_data})"))?);
        unsafe {
            let init: FnInit = sym(&lib, b"SDL_Init\0")?;
            let err: FnErr = sym(&lib, b"SDL_GetError\0")?;
            if init(SDL_INIT_VIDEO | SDL_INIT_GAMECONTROLLER) != 0 {
                let p = err();
                return Err(format!("SDL_Init : {}", if p.is_null() { "?".into() } else { CStr::from_ptr(p).to_string_lossy() }));
            }
            let create_window: FnWindow = sym(&lib, b"SDL_CreateWindow\0")?;
            let create_renderer: FnRenderer = sym(&lib, b"SDL_CreateRenderer\0")?;
            let create_texture: FnTexture = sym(&lib, b"SDL_CreateTexture\0")?;
            let title = CString::new("Final Fantasy X — Launcher").unwrap();
            let flags = SDL_WINDOW_SHOWN | if full_screen { SDL_WINDOW_FULLSCREEN_DESKTOP } else { 0 };
            let win = create_window(title.as_ptr(), 0x1FFF_0000, 0x1FFF_0000, WIDTH as c_int, HEIGHT as c_int, flags);
            if win.is_null() { return Err("SDL_CreateWindow impossible".into()); }
            let ren = create_renderer(win, -1, 0);
            if ren.is_null() { return Err("SDL_CreateRenderer impossible".into()); }
            let f_size: FnSize = sym(&lib, b"SDL_GetWindowSize\0")?;
            let f_size_pixels = sym::<FnSize>(&lib, b"SDL_GetWindowSizeInPixels\0").ok();
            let (pw, ph) = pixels_size(win, f_size, f_size_pixels);
            let f_create_texture = create_texture;
            let tex = f_create_texture(ren, SDL_PIXELFORMAT_RGBA8888, SDL_TEXTUREACCESS_STREAMING, pw as c_int, ph as c_int);
            if tex.is_null() { return Err("SDL_CreateTexture impossible".into()); }
            let gc = open_pad(&lib);
            let f_poll = sym(&lib, b"SDL_PollEvent\0")?;
            let f_keys = sym(&lib, b"SDL_GetKeyboardState\0")?;
            let f_update = sym(&lib, b"SDL_UpdateTexture\0")?;
            let f_copy = sym(&lib, b"SDL_RenderCopy\0")?;
            let f_present = sym(&lib, b"SDL_RenderPresent\0")?;
            let f_clear = sym(&lib, b"SDL_RenderClear\0")?;
            let f_delay = sym(&lib, b"SDL_Delay\0")?;
            let f_mouse = sym(&lib, b"SDL_GetMouseState\0")?;
            let f_gc_button = sym(&lib, b"SDL_GameControllerGetButton\0")?;
            let f_gc_axis = sym(&lib, b"SDL_GameControllerGetAxis\0")?;
            let f_destroy_window = sym(&lib, b"SDL_DestroyWindow\0")?;
            let f_destroy_renderer = sym(&lib, b"SDL_DestroyRenderer\0")?;
            let f_destroy_texture = sym(&lib, b"SDL_DestroyTexture\0")?;
            Ok(Sdl {
                _lib: lib, win, ren, tex, tex_l: pw as c_int, tex_h: ph as c_int, gc,
                f_poll, f_keys, f_update, f_copy, f_present, f_clear, f_delay, f_size,
                f_size_pixels, f_create_texture, f_mouse, f_gc_button, f_gc_axis,
                f_destroy_window, f_destroy_renderer, f_destroy_texture,
                buttons_prec: [0u8; 512], pad_prec: [0u8; 16],
            })
        }
    }

    /// Real dimensions of the drawable area (HiDPI) and of the window (mouse).
    fn dimensions(&self) -> (usize, usize, usize, usize) {
        let (pw, ph) = pixels_size(self.win, self.f_size, self.f_size_pixels);
        let (mut ww, mut hh) = (0, 0);
        unsafe { (self.f_size)(self.win, &mut ww, &mut hh) };
        (pw, ph, ww.max(1) as usize, hh.max(1) as usize)
    }

    /// Recreates the texture if the window has been resized.
    fn resize(&mut self, pw: usize, ph: usize) {
        if pw as c_int == self.tex_l && ph as c_int == self.tex_h { return; }
        unsafe {
            (self.f_destroy_texture)(self.tex);
            self.tex = (self.f_create_texture)(self.ren, SDL_PIXELFORMAT_RGBA8888,
                SDL_TEXTUREACCESS_STREAMING, pw as c_int, ph as c_int);
            self.tex_l = pw as c_int;
            self.tex_h = ph as c_int;
        }
    }

    /// Mouse position in logical 1280×720 coordinates.
    fn mouse_logical(&self, ww: usize, hh: usize) -> Option<(f32, f32)> {
        let (mut x, mut y) = (0, 0);
        unsafe { (self.f_mouse)(&mut x, &mut y) };
        if x < 0 || y < 0 || x as usize > ww || y as usize > hh { return None; }
        Some((x as f32 * WIDTH as f32 / ww as f32,
              y as f32 * HEIGHT as f32 / hh as f32))
    }

    /// Sends the RGBA buffer to the texture and presents it on screen.
    fn present(&mut self, rgba: &[u8]) {
        unsafe {
            (self.f_clear)(self.ren);
            (self.f_update)(self.tex, std::ptr::null(), rgba.as_ptr() as *const c_void, (self.tex_l as usize * 4) as c_int);
            (self.f_copy)(self.ren, self.tex, std::ptr::null(), std::ptr::null());
            (self.f_present)(self.ren);
        }
    }

    fn close_value(&mut self) {
        unsafe {
            (self.f_destroy_renderer)(self.ren);
            (self.f_destroy_window)(self.win);
        }
    }

    /// Reads the inputs and only returns the rising edges.
    fn inputs(&mut self) -> Inputs {
        let mut e = Inputs::default();
        unsafe {
            let p = (self.f_keys)(std::ptr::null_mut());
            if !p.is_null() {
                for sc in [SC_TOP, SC_BOTTOM, SC_LEFT, SC_RIGHT, SC_RETURN_VALUE, SC_ECHAP, SC_TAB, SC_SPACE] {
                    let now = *p.add(sc);
                    if now != 0 && self.buttons_prec[sc] == 0 {
                        match sc {
                            SC_TOP => e.top_value = true,
                            SC_BOTTOM => e.bottom = true,
                            SC_LEFT => e.left_value = true,
                            SC_RIGHT => e.right_value = true,
                            SC_RETURN_VALUE | SC_SPACE => e.valid = true,
                            SC_ECHAP => e.cancel = true,
                            SC_TAB => e.tab = true,
                            _ => {}
                        }
                    }
                    self.buttons_prec[sc] = now;
                }
                let now = *p.add(SC_CLEAR);
                if now != 0 && self.buttons_prec[SC_CLEAR] == 0 { e.clear = true; }
                self.buttons_prec[SC_CLEAR] = now;
            }
            let mut ev = SdlEvent { raw_value: [0u8; 64] };
            while (self.f_poll)(&mut ev as *mut SdlEvent as *mut c_void) != 0 {
                match ev.type_event() {
                    SDL_QUIT => e.quit = true,
                    SDL_MOUSEMOTION => {}
                    SDL_MOUSEBUTTONDOWN if ev.button_mouse() == 1 => e.click = Some((ev.x(), ev.y())),
                    SDL_TEXTINPUT => e.text_value.push_str(&ev.text_grabbed()),
                    _ => {}
                }
            }
            if !self.gc.is_null() {
                let b = |i: c_int| (self.f_gc_button)(self.gc, i);
                let x = (self.f_gc_axis)(self.gc, GC_AXIS_X);
                let y = (self.f_gc_axis)(self.gc, GC_AXIS_Y);
                let current = [
                    b(GC_A), b(GC_B), b(GC_SHOULDER_G), b(GC_SHOULDER_D), b(GC_DUP), b(GC_DBAS),
                    b(GC_DLEFT), b(GC_DRIGHT), (x > 8192) as u8, (x < -8192) as u8,
                    (y > 8192) as u8, (y < -8192) as u8, 0, 0, 0, 0,
                ];
                let front = |i: usize| current[i] != 0 && self.pad_prec[i] == 0;
                if front(0) { e.valid = true; }
                if front(1) { e.cancel = true; }
                if front(2) || front(3) { e.tab = true; }
                if front(4) || front(11) { e.top_value = true; }
                if front(5) || front(10) { e.bottom = true; }
                if front(6) || front(9) { e.left_value = true; }
                if front(7) || front(8) { e.right_value = true; }
                self.pad_prec = current;
            }
        }
        e
    }
}

/// Size of the drawable area: `SDL_GetWindowSizeInPixels` if available
/// (SDL ≥ 2.24, HiDPI), otherwise the window size.
fn pixels_size(win: *mut c_void, f_size: FnSize, f_size_pixels: Option<FnSize>) -> (usize, usize) {
    let (mut w, mut h) = (0, 0);
    unsafe {
        if let Some(f) = f_size_pixels {
            f(win, &mut w, &mut h);
            if w > 0 && h > 0 { return (w as usize, h as usize); }
        }
        (f_size)(win, &mut w, &mut h);
    }
    (w.max(1) as usize, h.max(1) as usize)
}

/// Opens the first gamepad detected (as in `main.rs:268-285`).
fn open_pad(lib: &Library) -> *mut c_void {
    unsafe {
        let num: FnRetI = match sym(lib, b"SDL_NumJoysticks\0") { Ok(f) => f, Err(_) => return std::ptr::null_mut() };
        let est_gc: FnIsGc = match sym(lib, b"SDL_IsGameController\0") { Ok(f) => f, Err(_) => return std::ptr::null_mut() };
        let open: FnGcOpen = match sym(lib, b"SDL_GameControllerOpen\0") { Ok(f) => f, Err(_) => return std::ptr::null_mut() };
        for i in 0..num() {
            if est_gc(i) != 0 {
                let gc = open(i);
                if !gc.is_null() { return gc; }
            }
        }
    }
    std::ptr::null_mut()
}

#[derive(Default)]
struct Inputs {
    quit: bool,
    top_value: bool,
    bottom: bool,
    left_value: bool,
    right_value: bool,
    valid: bool,
    cancel: bool,
    tab: bool,
    clear: bool,
    text_value: String,
    click: Option<(i32, i32)>,
}

/// Original background: midnight-blue gradient, water reflections and animated light bubbles.
/// No picture from the game is used.
fn background_procedural(buf: &mut [u8], w: usize, h: usize, image: u64) {
    for y in 0..h {
        let t = y as f64 / h as f64;
        let r = (5.0 + 12.0 * (1.0 - t)) as u8;
        let g = (12.0 + 30.0 * (1.0 - t)) as u8;
        let b = (38.0 + 78.0 * (1.0 - t)) as u8;
        for x in 0..w {
            let o = (y * w + x) * 4;
            buf[o] = r; buf[o + 1] = g; buf[o + 2] = b; buf[o + 3] = 255;
        }
    }
    for y in h / 2..h {
        let phase = y as f64 * 0.09 + image as f64 * 0.02;
        let lum = (18.0 * (1.0 + phase.sin())).max(0.0) as u8;
        for x in 0..w {
            let o = (y * w + x) * 4;
            buf[o + 1] = buf[o + 1].saturating_add(lum / 2);
            buf[o + 2] = buf[o + 2].saturating_add(lum);
        }
    }
    const RADIUS: usize = 46;
    for i in 0..14u64 {
        const SPACING: u64 = 97;
        let seed_value = i * SPACING;
        let cx = ((seed_value * 13) % (w.saturating_sub(2 * RADIUS)).max(1) as u64) as usize + RADIUS;
        let cy = ((seed_value * 7 + image * (1 + i % 3)) % (h.saturating_sub(2 * RADIUS)).max(1) as u64) as usize + RADIUS;
        for dy in -(RADIUS as i32)..=(RADIUS as i32) {
            let y = (cy as i32 + dy) as usize;
            if y >= h { continue; }
            let dxmax = ((RADIUS * RADIUS) as f64 - (dy * dy) as f64).sqrt() as i32;
            for dx in -dxmax..=dxmax {
                let x = (cx as i32 + dx) as usize;
                if x >= w { continue; }
                let d2 = (dx * dx + dy * dy) as f64 / (RADIUS * RADIUS) as f64;
                let lightning = ((1.0 - d2) * 90.0) as u8;
                let o = (y * w + x) * 4;
                buf[o] = buf[o].saturating_add(lightning / 4);
                buf[o + 1] = buf[o + 1].saturating_add(lightning / 2);
                buf[o + 2] = buf[o + 2].saturating_add(lightning);
            }
        }
    }
}

/// Loads and resizes `lanceur_fond.png` to the real size, darkened for readability.
fn background_import(path_value: &Path, w: usize, h: usize) -> Option<Vec<u8>> {
    use png::ColorType;
    let file_value = std::fs::File::open(path_value).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file_value));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let size_value = reader.output_buffer_size()?;
    let mut raw_value = vec![0u8; size_value];
    let info = reader.next_frame(&mut raw_value).ok()?;
    let sw = info.width as usize;
    let sh = info.height as usize;
    if sw == 0 || sh == 0 || sw > 8192 || sh > 8192 { return None; }
    let para = info.color_type.samples();
    let mut src = vec![0u8; sw * sh * 4];
    for i in 0..sw * sh {
        let s = i * para;
        if s + para > raw_value.len() { break; }
        let (r, g, b) = match info.color_type {
            ColorType::Rgb | ColorType::Rgba => (raw_value[s], raw_value[s + 1], raw_value[s + 2]),
            ColorType::Grayscale | ColorType::GrayscaleAlpha => (raw_value[s], raw_value[s], raw_value[s]),
            ColorType::Indexed => return None,
        };
        let d = i * 4;
        src[d] = r; src[d + 1] = g; src[d + 2] = b; src[d + 3] = 255;
    }
    let mut dst = vec![0u8; w * h * 4];
    for y in 0..h {
        let sy = (y * sh) / h;
        for x in 0..w {
            let sx = (x * sw) / w;
            let s = (sy * sw + sx) * 4;
            let d = (y * w + x) * 4;
            dst[d] = src[s] / DARK;
            dst[d + 1] = src[s + 1] / DARK;
            dst[d + 2] = src[s + 2] / DARK;
            dst[d + 3] = 255;
        }
    }
    Some(dst)
}

/// Darkens an area (background of the panels).
fn darken(buf: &mut [u8], w: usize, h: usize, zone: Rect, factor: u8) {
    for y in zone.y..(zone.y + zone.h).min(h) {
        for x in zone.x..(zone.x + zone.l).min(w) {
            let o = (y * w + x) * 4;
            buf[o] /= factor;
            buf[o + 1] /= factor;
            buf[o + 2] /= factor;
        }
    }
}

/// Writes an RGBA buffer as a PNG.
pub fn write_png(path_value: &Path, w: usize, h: usize, rgba: &[u8]) -> Result<(), String> {
    let file_value = std::fs::File::create(path_value).map_err(|e| format!("{:?}: {e}", path_value))?;
    let mut encoder = png::Encoder::new(file_value, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().map_err(|e| e.to_string())?
        .write_image_data(rgba).map_err(|e| e.to_string())
}

/// Logical rectangle converted to real pixels.
fn rect_pixels(r: Rect, sx: f32, sy: f32) -> Rect {
    Rect {
        x: (r.x as f32 * sx).floor() as usize,
        y: (r.y as f32 * sy).floor() as usize,
        l: ((r.l as f32 * sx).ceil() as usize).max(1),
        h: ((r.h as f32 * sy).ceil() as usize).max(1),
    }
}

/// Cuts a value that is too long for the label, using the vector font.
fn truncate_value(s: &str, place: f32, pixels: f32) -> String {
    if text_value::text_width(s, pixels, false) <= place { return s.to_string(); }
    let mut output = String::new();
    for ch in s.chars() {
        if text_value::text_width(&output, pixels, false) + text_value::text_width(&ch.to_string(), pixels, false) + 10.0 > place { break; }
        output.push(ch);
    }
    output.push('…');
    output
}

/// Splits a text into lines for a bubble or the description.
fn lines_value(text_src: &str, width_value: f32, pixels: f32, bold: bool, maximum: usize) -> Vec<String> {
    let mut result = Vec::new();
    let mut current_value = String::new();
    for word_value in text_src.split_whitespace() {
        let trial = if current_value.is_empty() { word_value.to_string() } else { format!("{current_value} {word_value}") };
        if text_value::text_width(&trial, pixels, bold) > width_value && !current_value.is_empty() {
            result.push(std::mem::take(&mut current_value));
            if result.len() == maximum { return result; }
            current_value = word_value.to_string();
        } else {
            current_value = trial;
        }
    }
    if !current_value.is_empty() { result.push(current_value); }
    result.truncate(maximum);
    result
}

/// Extracts a thumbnail of the displayed picture (nearest-neighbour sampling).
fn thumbnail(source: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let sy = (y * sh) / dh;
        for x in 0..dw {
            let sx = (x * sw) / dw;
            let s = (sy * sw + sx) * 4;
            let d = (y * dw + x) * 4;
            out[d..d + 4].copy_from_slice(&source[s..s + 4]);
        }
    }
    out
}

/// Categories shown in the tabs (Advanced reachable, but not the initial one).
const TABS: [Category; 6] = [
    Category::Display, Category::Performances, Category::Sound,
    Category::Controls, Category::Files, Category::Advance,
];
fn zones_tabs(d: &layout::Disposition) -> Vec<Rect> {
    let l = d.panel.l / TABS.len();
    (0..TABS.len()).map(|i| Rect { x: d.panel.x + i * l, y: d.panel.y + 4, l, h: 26 }).collect()
}

/// Result returned to `main`.
pub struct ResultUi {
    pub play_value: bool,
    pub values_value: Vec<(String, String)>,
}

/// Draws the complete picture (real resolution, vector text, hover bubble).
#[allow(clippy::too_many_arguments)]
fn rendering(background: &Option<Vec<u8>>, image: u64, values_value: &[Value], options: &[&'static OptionDef],
         d: &layout::Disposition, tab_value: usize, selection: usize,
         edition: Option<&(usize, String)>, hover: Option<usize>, mouse: Option<(f32, f32)>,
         pw: usize, ph: usize) -> Vec<u8> {
    let sx = pw as f32 / WIDTH as f32;
    let sy = ph as f32 / HEIGHT as f32;
    let px_title = PX_TITLE * sy;
    let px_option = PX_OPTION * sy;
    let px_help = PX_HELP * sy;
    let px_tech = PX_TECHNIQUE * sy;
    let mut buf = vec![0u8; pw * ph * 4];
    match background {
        Some(img) => buf.copy_from_slice(img),
        None => background_procedural(&mut buf, pw, ph, image),
    }
    let miniature = thumbnail(&buf, pw, ph, (d.preview.l as f32 * sx).ceil() as usize,
                             (d.preview.h as f32 * sy).ceil() as usize);

    let r_panel = rect_pixels(d.panel, sx, sy);
    let r_description = rect_pixels(d.description, sx, sy);
    let r_play = rect_pixels(d.button_play, sx, sy);
    let r_quit = rect_pixels(d.button_quit, sx, sy);
    darken(&mut buf, pw, ph, r_panel, DARK);
    darken(&mut buf, pw, ph, r_description, DARK);
    darken(&mut buf, pw, ph, r_play, DARK);
    darken(&mut buf, pw, ph, r_quit, DARK);

    // Title 40 px (bold) and subtitle 17 px.
    text_value::trace_text(&mut buf, pw, ph, d.title.x as f32 * sx, d.title.y as f32 * sy + px_title * 0.85,
        "Final Fantasy X — native port", OR, px_title, true);
    text_value::trace_text(&mut buf, pw, ph, d.title.x as f32 * sx,
        d.title.y as f32 * sy + px_title * 1.45,
        "Choose your options, then Play", BLUE_PALE, PX_HELP * sy, false);

    for (i, zone) in zones_tabs(d).iter().enumerate() {
        let r = rect_pixels(*zone, sx, sy);
        let active_value = i == tab_value;
        text_value::fill_rect(&mut buf, pw, ph, r.x, r.y, r.l, r.h,
            if active_value { [40, 80, 150, 255] } else { [20, 32, 60, 255] });
        text_value::rounded_frame(&mut buf, pw, ph, r.x, r.y, r.l, r.h, 6.0 * sy, 1.0 * sy,
            if active_value { OR } else { [70, 95, 135, 255] });
        text_value::trace_text(&mut buf, pw, ph, r.x as f32 + 6.0 * sx,
            r.y as f32 + (r.h as f32) * 0.72, TABS[i].title(),
            if active_value { OR } else { WHITE }, px_help, active_value);
    }

    for (i, o) in options.iter().enumerate() {
        let r = rect_pixels(d.lines_value[i], sx, sy);
        let active_value = i == selection;
        if active_value {
            let background_line = rect_pixels(Rect { x: d.lines_value[i].x.saturating_sub(8), y: d.lines_value[i].y,
                l: d.lines_value[i].l + 16, h: d.lines_value[i].h }, sx, sy);
            text_value::fill_rect(&mut buf, pw, ph, background_line.x, background_line.y, background_line.l, background_line.h, [30, 55, 100, 255]);
        }
        let value = values_value.iter().find(|v| v.name_value == o.name_value).map(|v| v.text_value.as_str()).unwrap_or(o.default_value);
        let color_value = if active_value { OR } else { WHITE };
        let case_x = r.x + (4.0 * sx) as usize;
        let case_y = r.y + (2.0 * sy) as usize;
        let side_value = (18.0 * sy) as usize;
        if o.kind_value == Kind::Case {
            text_value::rounded_frame(&mut buf, pw, ph, case_x, case_y, side_value, side_value, 4.0 * sy, 1.6 * sy, color_value);
            if value == "1" {
                text_value::trace_text(&mut buf, pw, ph, case_x as f32 + 3.0 * sx,
                    case_y as f32 + side_value as f32 * 0.86, "✓", OR, px_option * 0.9, true);
            }
        }
        let text_x = r.x as f32 + 30.0 * sx;
        let line_y = r.y as f32 + r.h as f32 * 0.75;
        let label = if let Some((idx, txt)) = edition {
            if *idx == i { format!("{} {}_", o.label, txt) } else { o.label.to_string() }
        } else { o.label.to_string() };
        text_value::trace_text(&mut buf, pw, ph, text_x, line_y, &label, color_value, px_option, active_value);
        if o.kind_value != Kind::Case {
            let raw_value = if value.is_empty() { "(absent)" } else { value };
            let start_data = text_x + text_value::text_width(&label, px_option, active_value) + 14.0 * sx;
            let place = (r.x + r.l) as f32 - start_data - 8.0 * sx;
            let val = truncate_value(raw_value, place, px_option);
            text_value::trace_text(&mut buf, pw, ph, (r.x + r.l) as f32 - text_value::text_width(&val, px_option, false) - 6.0 * sx,
                line_y, &val, BLUE_CLEAR, px_option, false);
        }
    }

    // "Preview" panel: thumbnail of the background actually displayed.
    let r_preview = rect_pixels(d.preview, sx, sy);
    for y in 0..r_preview.h {
        for x in 0..r_preview.l {
            let s = (y * r_preview.l + x) * 4;
            let o = ((r_preview.y + y) * pw + r_preview.x + x) * 4;
            if s + 4 <= miniature.len() { buf[o..o + 4].copy_from_slice(&miniature[s..s + 4]); }
        }
    }
    text_value::rounded_frame(&mut buf, pw, ph, r_preview.x, r_preview.y, r_preview.l, r_preview.h, 8.0 * sy, 1.6 * sy, [110, 150, 200, 255]);
    text_value::fill_rect(&mut buf, pw, ph, r_preview.x + 2, r_preview.y + 2,
        r_preview.l.saturating_sub(4), (28.0 * sy) as usize, [10, 16, 34, 255]);
    text_value::trace_text(&mut buf, pw, ph, r_preview.x as f32 + 8.0 * sx,
        r_preview.y as f32 + 20.0 * sy, "Background preview", OR, px_help, true);

    // Description of the selected option over 2 to 3 lines.
    let text_desc = match options.get(selection) {
        Some(o) => {
            let v = values_value.iter().find(|x| x.name_value == o.name_value)
                .map(|x| if x.text_value.is_empty() { "(absent)".to_string() } else { x.text_value.clone() })
                .unwrap_or_else(|| o.default_value.to_string());
            format!("{} — {} Current value: {} (default: {}).",
                o.label, o.help, v, if o.default_value.is_empty() { "absent" } else { o.default_value })
        }
        None => "Up/Down: choose · Left/Right: change · Tab: category · Enter/Cross: Play · Esc: Quit".into(),
    };
    for (i, line_value) in lines_value(&text_desc, ((d.description.l as f32 * sx) - 12.0) * 0.72, px_help, false, 3).iter().enumerate() {
        text_value::trace_text(&mut buf, pw, ph, r_description.x as f32 + 8.0 * sx,
            r_description.y as f32 + (px_help * 1.2) + i as f32 * text_value::line_height(px_help),
            line_value, BLUE_PALE, px_help, false);
    }

    for (i, (r_log, txt)) in [(d.button_play, "Play"), (d.button_quit, "Quit")].into_iter().enumerate() {
        let r = rect_pixels(r_log, sx, sy);
        let active_value = selection == options.len() + i;
        text_value::rounded_frame(&mut buf, pw, ph, r.x, r.y, r.l, r.h, 8.0 * sy, 2.0 * sy,
            if active_value { OR } else { [110, 140, 180, 255] });
        let lt = text_value::text_width(txt, px_option, active_value);
        text_value::trace_text(&mut buf, pw, ph, r.x as f32 + (r.l as f32 - lt) / 2.0,
            r.y as f32 + r.h as f32 * 0.72, txt,
            if active_value { OR } else { WHITE }, px_option, active_value);
    }

    // Help bubble on hover (mouse or keyboard/gamepad focus).
    if let Some(index) = hover.filter(|i| *i < options.len()) {
        draw_bubble(&mut buf, pw, ph, sx, sy, options[index], mouse, &d.lines_value[index],
                      px_help, px_tech, index);
    }
    buf
}

/// Draws the bubble "What it changes for you" near the cursor.
fn draw_bubble(buf: &mut [u8], pw: usize, ph: usize, sx: f32, sy: f32, option: &OptionDef,
                 mouse: Option<(f32, f32)>, line_value: &Rect, px_help: f32, px_tech: f32, index: usize) {
    let log_width = 460.0f32;
    let simple = lines_value(option.help_simple, log_width - 28.0, px_help, false, 4);
    let technique = lines_value(&format!("Technique : {}", option.help), log_width - 28.0, px_tech, false, 3);
    let count_value = simple.len() + technique.len();
    let log_height = 62.0 + count_value as f32 * text_value::line_height(px_help) + 6.0;
    let (an_x, an_y) = match mouse {
        Some((x, y)) => (x + 20.0, y + 14.0),
        None => ((line_value.x + line_value.l) as f32 - log_width - 10.0, line_value.y as f32 - 8.0),
    };
    let x = (an_x.clamp(8.0, WIDTH as f32 - log_width - 8.0) * sx).floor() as usize;
    let y = (an_y.clamp(8.0, HEIGHT as f32 - log_height - 8.0) * sy).floor() as usize;
    let l = (log_width * sx).ceil() as usize;
    let h = (log_height * sy).ceil() as usize;
    if x + l > pw || y + h > ph { return; }
    text_value::fill_rounded(buf, pw, ph, x, y, l, h, 12.0 * sy, [12, 22, 44, 245]);
    text_value::rounded_frame(buf, pw, ph, x, y, l, h, 12.0 * sy, 1.8 * sy, OR);
    text_value::trace_text(buf, pw, ph, x as f32 + 14.0 * sx, y as f32 + 22.0 * sy,
        "What this changes for you", OR, px_tech, true);
    let mut curs = y as f32 + 22.0 * sy + text_value::line_height(px_help);
    for text_line in &simple {
        text_value::trace_text(buf, pw, ph, x as f32 + 14.0 * sx, curs, text_line, WHITE, px_help, false);
        curs += text_value::line_height(px_help);
    }
    curs += 6.0;
    for text_line in &technique {
        text_value::trace_text(buf, pw, ph, x as f32 + 14.0 * sx, curs, text_line, [150, 185, 225, 255], px_tech, false);
        curs += text_value::line_height(px_tech);
    }
    let _ = index;
}

/// Interface loop. Returns `(play_value=true, values_value=empty)` if SDL is absent.
pub fn loop_value(values_init: &[Value]) -> ResultUi {
    let mut values_value: Vec<Value> = values_init.to_vec();
    let (full_screen, path_background) = slots_background();
    let mut sdl = match Sdl::open_data(full_screen) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("LAUNCHER interface unavailable ({e}): starting directly");
            return ResultUi { play_value: true, values_value: Vec::new() };
        }
    };
    let mut background: Option<Vec<u8>> = None;
    let mut last_pixels = (0usize, 0usize);
    let mut tab_value = 0usize;
    let mut selection = 0usize;
    let mut edition: Option<(usize, String)> = None;
    let mut image = 0u64;
    loop {
        let (pw, ph, ww, hh) = sdl.dimensions();
        if (pw, ph) != last_pixels {
            sdl.resize(pw, ph);
            background = path_background.as_deref().and_then(|p| background_import(p, pw, ph));
            last_pixels = (pw, ph);
        }
        let category = TABS[tab_value];
        let options: Vec<&'static OptionDef> = CATALOGUE.iter().filter(|o| o.category == category).collect();
        let n = options.len() + 2;
        let available = layout::compute(WIDTH, HEIGHT, n);
        let mouse = sdl.mouse_logical(ww, hh);
        let hover = mouse.and_then(|(x, y)| available.lines_value.iter().position(|r| r.contains_value(x as usize, y as usize)));
        let hover_effective = hover.or(Some(selection).filter(|_| edition.is_none()));
        let view_value = rendering(&background, image, &values_value, &options, &available, tab_value, selection,
                        edition.as_ref(), hover_effective, mouse, pw, ph);
        sdl.present(&view_value);
        image = image.wrapping_add(1);
        let e = sdl.inputs();
        if e.quit || e.cancel {
            if edition.is_some() { edition = None; continue; }
            sdl.close_value();
            return ResultUi { play_value: false, values_value: Vec::new() };
        }
        if let Some((x, y)) = e.click {
            let lx = x as f32 * WIDTH as f32 / ww as f32;
            let ly = y as f32 * HEIGHT as f32 / hh as f32;
            let mut process = false;
            for (i, r) in zones_tabs(&available).iter().enumerate() {
                if r.contains_value(lx as usize, ly as usize) { tab_value = i; selection = 0; edition = None; process = true; }
            }
            if !process {
                for (i, r) in available.lines_value.iter().enumerate() {
                    if r.contains_value(lx as usize, ly as usize) {
                        if i >= options.len() {
                            sdl.close_value();
                            return ResultUi { play_value: i == options.len(), values_value: modified_value(&values_value) };
                        }
                        selection = i;
                        edition = None;
                        process = true;
                        // A click ticks, unticks or moves to the next value.
                        if options[i].kind_value == Kind::Text {
                            let idx = values_value.iter().position(|v| v.name_value == options[i].name_value).unwrap_or(0);
                            edition = Some((idx, values_value[idx].text_value.clone()));
                        } else {
                            change_value(&mut values_value, options[i], true, false);
                        }
                    }
                }
            }
            if process { continue; }
        }
        if e.tab {
            tab_value = (tab_value + 1) % TABS.len();
            selection = 0;
            edition = None;
            continue;
        }
        if e.top_value && edition.is_none() { selection = selection.saturating_sub(1); continue; }
        if e.bottom && edition.is_none() { selection = (selection + 1).min(n - 1); continue; }
        if let Some((idx, txt)) = edition.as_mut() {
            if !e.text_value.is_empty() { txt.push_str(&e.text_value); }
            if e.clear { txt.pop(); }
            if e.valid {
                if let Some(v) = values_value.get_mut(*idx) { v.text_value = txt.clone(); }
            }
        }
        if e.valid {
            edition = None;
            sdl.close_value();
            return ResultUi { play_value: true, values_value: modified_value(&values_value) };
        }
        if edition.is_some() { unsafe { (sdl.f_delay)(28) }; continue; }
        if selection < options.len() && (e.left_value || e.right_value) {
            change_value(&mut values_value, options[selection], e.right_value, e.left_value);
            if options[selection].kind_value == Kind::Text {
                let name_value = options[selection].name_value;
                let idx = values_value.iter().position(|v| v.name_value == name_value).unwrap_or(0);
                edition = Some((idx, values_value[idx].text_value.clone()));
            }
        }
        unsafe { (sdl.f_delay)(28) };
    }
}

fn modified_value(values_value: &[Value]) -> Vec<(String, String)> {
    values_value.iter().map(|v| (v.name_value.to_string(), v.text_value.clone())).collect()
}

/// Cycles an option (cycle, tick box, or enters editing for a text).
fn change_value(values_value: &mut [Value], o: &'static OptionDef, right_value: bool, _left: bool) {
    let Some(v) = values_value.iter_mut().find(|v| v.name_value == o.name_value) else { return; };
    match o.kind_value {
        Kind::Cycle => {
            let i = o.values_value.iter().position(|x| *x == v.text_value).unwrap_or(0);
            let step = if right_value { 1 } else { o.values_value.len() - 1 };
            v.text_value = o.values_value[(i + step) % o.values_value.len()].to_string();
        }
        Kind::Case => {
            const CHECK: &str = "1";
            const UNCHECK: &str = "0";
            let check_value = if o.presence { v.text_value.is_empty() || v.text_value == UNCHECK } else { v.text_value == UNCHECK };
            v.text_value = if check_value { CHECK } else { if o.presence { "" } else { UNCHECK } }.to_string();
        }
        Kind::Text => {}
    }
}

/// Background file and full screen, read before the window is opened.
fn slots_background() -> (bool, Option<std::path::PathBuf>) {
    let full_value = std::env::var("FFX_PLAY_FULLSCREEN").map(|v| v == "1").unwrap_or(false);
    let path_value = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("launcher_background.png")));
    (full_value, path_value)
}

/// Capture mode: a single picture, written as PNG, then a clean exit.
pub fn capture_unique(path_value: &Path, values_init: &[Value]) -> ! {
    let mut sdl = match Sdl::open_data(false) {
        Ok(s) => s,
        Err(e) => { eprintln!("LAUNCHER capture failed: {e}"); unsafe { dry_output(1) } }
    };
    let (pw, ph, _, _) = sdl.dimensions();
    let (_, path_background) = slots_background();
    let background = path_background.as_deref().and_then(|p| background_import(p, pw, ph));
    let tab_value = std::env::var("FFX_LAUNCHER_CAPTURE_TAB").ok()
        .and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0).min(TABS.len() - 1);
    let options: Vec<&'static OptionDef> = CATALOGUE.iter().filter(|o| o.category == TABS[tab_value]).collect();
    let d = layout::compute(WIDTH, HEIGHT, options.len() + 2);
    let hover = std::env::var("FFX_LAUNCHER_CAPTURE_HOVER").ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|i| *i < options.len());
    let mouse = hover.map(|i| {
        let r = d.lines_value[i];
        (r.x as f32 + r.l as f32 * 0.4, r.y as f32 + r.h as f32 / 2.0)
    });
    let image = rendering(&background, 0, values_init, &options, &d, tab_value, hover.unwrap_or(0),
                      None, hover, mouse, pw, ph);
    match write_png(path_value, pw, ph, &image) {
        Ok(()) => eprintln!("LAUNCHER capture PNG -> {}", path_value.display()),
        Err(e) => eprintln!("LAUNCHER capture PNG failed: {e}"),
    }
    sdl.close_value();
    unsafe { dry_output(0) }
}

/// libc `_exit`, as `main.rs:1291-1295`: no late SDL destructors.
extern "C" {
    #[link_name = "_exit"]
    fn dry_output(code: c_int) -> !;
}
