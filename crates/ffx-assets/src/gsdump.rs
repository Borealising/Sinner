//! Reading a PCSX2 GS dump (`.gs` / `.gs.zst`) and replaying it on the VRAM model.
//!
//! Role (VERIFICATION, not engine): for each texture ACTUALLY used by a draw of the dump (active TEX0 at a
//! triggering vertex with TME), rebuild its content at the time of the draw: initial VRAM of the dump +
//! IMAGE transfers replayed in order. Output: the linear bytes of the texture (matching key with the ISO),
//! its CLUT bytes in storage order, and its RGBA as the GS would read it (comparison reference).
//! Format origin: `ds/natex46/data/oracle/gs2gsfr.py` (header 0xFFFFFFFF, PCSX2 state v9,
//! VRAM at offset 433 of the state, then packets: 0 = GIF, 1 = vsync, 2 = fifo, 3 = registers).

use std::collections::HashMap;
use std::process::Command;

use crate::vram::*;

/// VRAM offset in the PCSX2 state of the dump. iso2 measurement: 433 (value from iso1) was 8 bytes too far;
/// with 425 the preloaded textures (initial VRAM) of the dbp 12672 block (file 10293) are byte-for-byte
/// identical to the ISO (64,900 bytes out of 64,900), on all 8 dumps.
const OFFSET_VRAM_IN_STATE: usize = 425;

/// One texture used by at least one draw of the dump.
pub struct TextureUsed {
    pub tex0: u64,
    pub psm: u8,
    pub tbp: u32,
    pub tbw: u32,
    pub width_value: usize,
    pub height_value: usize,
    /// Linear bytes (equivalent IMAGE stream) of the image.
    pub linear: Vec<u8>,
    /// T4 texture only: bytes of the same VRAM area reread as a CT32 transfer of
    /// width/2 x height/4 words (the form in which the ISO stores the T4s of MAP1 containers, see `unfold.rs`).
    pub stream_ct32: Vec<u8>,
    /// For an indexed format: CLUT bytes in storage order (16x16 or 8x2 block, CT32/CT16).
    pub clut_stored: Vec<u8>,
    /// Indexed format in CT32: full 16x16 block (1024 bytes, storage order) read at `cbp`, to apply `csa` (texres).
    pub clut_block: Vec<u8>,
    pub cpsm: u8,
    pub cbp: u32,
    /// RGBA read as the GS does (swizzle + CLUT from the replayed VRAM).
    pub rgba_vram: Vec<u8>,
    pub vertices_count: u32,
    /// The image lies in the area of a render target (FRAME) of the dump.
    pub in_target: bool,
    /// Number of the last transfer that touched the area before use (None = initial VRAM).
    pub last_transfer: Option<usize>,
    /// Writers of the 256-byte blocks covered by the image: identifier (see `Vram::author`) -> number of blocks.
    pub authors: std::collections::BTreeMap<u32, usize>,
}

/// One IMAGE transfer host -> local.
pub struct Transfer {
    pub psm: u8,
    pub dbp: u32,
    pub dbw: u32,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub bytes_value: Vec<u8>,
}

pub struct Replay {
    pub textures: Vec<TextureUsed>,
    pub transfers: Vec<Transfer>,
    pub copies_locales: usize,
    pub vram_initial: Vec<u8>,
    /// Distinct FRAME_1/2 values seen in the dump (render targets: fbp, fbw, psm).
    pub frames: Vec<(u32, u32, u8)>,
}

fn read_file(path_value: &str) -> Vec<u8> {
    if path_value.ends_with(".zst") {
        let s = Command::new("zstd").args(["-dc", path_value]).output().expect("zstd");
        assert!(s.status.success(), "zstd a echoue");
        s.stdout
    } else {
        std::fs::read(path_value).expect("reading the dump")
    }
}

fn u32le(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}
fn u64le(d: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(d[o..o + 8].try_into().unwrap())
}

#[derive(Default)]
struct State {
    prim: u64,
    tex0: [u64; 2],
    frame: [u64; 2],
    bitblt: u64,
    trxpos: u64,
    trxreg: u64,
    /// host -> local transfer in progress (parameters + received bytes)
    in_course: Option<(Transfer, usize)>,
}

pub fn replay(path_value: &str) -> Replay {
    let d = read_file(path_value);
    assert_eq!(u32le(&d, 0), 0xFFFF_FFFF, "not a GS dump");
    let header_size = u32le(&d, 4) as usize;
    let state_size = u32le(&d, 12) as usize;
    let state_start = 8 + header_size;
    let state_value = &d[state_start..state_start + state_size];
    let mut o = state_start + state_size + 8192;
    let vram_init = state_value[OFFSET_VRAM_IN_STATE..OFFSET_VRAM_IN_STATE + VRAM_BYTES].to_vec();
    let mut vram = Vram::from_value(&vram_init);
    let mut e = State::default();
    let mut res = Replay { textures: vec![], transfers: vec![], copies_locales: 0, vram_initial: vram_init, frames: vec![] };
    let mut already: HashMap<(u64, usize), usize> = HashMap::new();
    let mut targets_value: Vec<(u32, u32)> = vec![];
    while o < d.len() {
        let t = d[o];
        o += 1;
        match t {
            0 => {
                let n = u32le(&d, o + 1) as usize;
                o += 5;
                process_gif(&d[o..o + n], &mut e, &mut vram, &mut res, &mut already, &mut targets_value);
                o += n;
            }
            1 => o += 1,
            2 => o += 4,
            3 => o += 8192,
            _ => panic!("unknown packet {t}"),
        }
    }
    res
}

fn process_gif(d: &[u8], e: &mut State, vram: &mut Vram, res: &mut Replay, already: &mut HashMap<(u64, usize), usize>, targets_value: &mut Vec<(u32, u32)>) {
    let mut o = 0;
    while o + 16 <= d.len() {
        let lo = u64le(d, o);
        let hi = u64le(d, o + 8);
        o += 16;
        let nloop = (lo & 0x7fff) as usize;
        let flg = (lo >> 58) & 3;
        let pre = (lo >> 46) & 1 != 0;
        let nreg = match (lo >> 60) as usize {
            0 => 16,
            n => n,
        };
        if flg == 0 && pre {
            e.prim = (lo >> 47) & 0x7ff;
        }
        let regs: Vec<u8> = (0..nreg).map(|i| ((hi >> (4 * i)) & 15) as u8).collect();
        match flg {
            0 => {
                for _ in 0..nloop {
                    for &r in &regs {
                        if o + 16 > d.len() {
                            return;
                        }
                        let v0 = u64le(d, o);
                        let v1 = u64le(d, o + 8);
                        o += 16;
                        match r {
                            0xE => write_register_value(e, vram, res, already, targets_value, (v1 & 0xff) as u8, v0),
                            0xF => {}
                            0 => e.prim = v0 & 0x7ff,
                            4 | 5 => {
                                if (v1 >> 47) & 1 == 0 {
                                    vertex_value(e, vram, res, already, targets_value);
                                }
                            }
                            6 | 7 => e.tex0[(r - 6) as usize] = v0,
                            _ => {}
                        }
                    }
                }
            }
            1 => {
                // register list: 2 64-bit data per quadword
                let total = nloop * nreg;
                for i in 0..total {
                    if o + 8 > d.len() {
                        return;
                    }
                    let v = u64le(d, o + 8 * (i & 1));
                    let r = regs[i % nreg];
                    match r {
                        0 => e.prim = v & 0x7ff,
                        4 | 5 => vertex_value(e, vram, res, already, targets_value),
                        6 | 7 => e.tex0[(r - 6) as usize] = v,
                        _ => {}
                    }
                    if i & 1 == 1 || i + 1 == total {
                        o += 16;
                    }
                }
            }
            _ => {
                let n = nloop * 16;
                let end_value = (o + n).min(d.len());
                if let Some((tr, received)) = e.in_course.as_mut() {
                    let expected = stream_size(tr);
                    let rest = expected.saturating_sub(*received);
                    let take_value = rest.min(end_value - o);
                    tr.bytes_value.extend_from_slice(&d[o..o + take_value]);
                    *received += take_value;
                }
                if let Some((tr, received)) = &e.in_course {
                    if *received >= stream_size(tr) {
                        let (tr, _) = e.in_course.take().unwrap();
                        vram.current = res.transfers.len() as u32 + 1;
                        vram.transfer(tr.psm, tr.dbp, tr.dbw, tr.x, tr.y, tr.w, tr.h, &tr.bytes_value);
                        res.transfers.push(tr);
                    }
                }
                o = end_value;
            }
        }
    }
}

fn stream_size(t: &Transfer) -> usize {
    let bits = bits_stream(t.psm).unwrap_or(32) as usize;
    (t.w * t.h * bits + 7) / 8
}

fn write_register_value(e: &mut State, vram: &mut Vram, res: &mut Replay, already: &mut HashMap<(u64, usize), usize>, targets_value: &mut Vec<(u32, u32)>, adr: u8, v: u64) {
    match adr {
        0x00 => e.prim = v & 0x7ff,
        0x04 | 0x05 => vertex_value(e, vram, res, already, targets_value),
        0x06 | 0x07 => e.tex0[(adr - 6) as usize] = v,
        0x4c | 0x4d => {
            e.frame[(adr - 0x4c) as usize] = v;
            let f = ((v & 0x1ff) as u32, ((v >> 16) & 0x3f) as u32, ((v >> 24) & 0x3f) as u8);
            if !res.frames.contains(&f) {
                res.frames.push(f);
            }
            let fbp = (v & 0x1ff) as u32;
            let fbw = ((v >> 16) & 0x3f) as u32;
            if !targets_value.contains(&(fbp, fbw)) {
                targets_value.push((fbp, fbw));
            }
        }
        0x50 => e.bitblt = v,
        0x51 => e.trxpos = v,
        0x52 => e.trxreg = v,
        0x53 => match v & 3 {
            0 => {
                let psm = ((e.bitblt >> 56) & 63) as u8;
                e.in_course = Some((
                    Transfer {
                        psm,
                        dbp: ((e.bitblt >> 32) & 0x3fff) as u32,
                        dbw: ((e.bitblt >> 48) & 63) as u32,
                        x: ((e.trxpos >> 32) & 0x7ff) as usize,
                        y: ((e.trxpos >> 48) & 0x7ff) as usize,
                        w: (e.trxreg & 0xfff) as usize,
                        h: ((e.trxreg >> 32) & 0xfff) as usize,
                        bytes_value: vec![],
                    },
                    0,
                ));
            }
            2 => {
                vram.current = COPY_LOCALE_BIT | res.copies_locales as u32;
                copy_locale(e, vram);
                res.copies_locales += 1;
            }
            _ => {}
        },
        _ => {}
    }
}

/// Local -> local transfer (TRXDIR 2): pixel-by-pixel copy (same source and destination format).
fn copy_locale(e: &State, vram: &mut Vram) {
    let sbp = (e.bitblt & 0x3fff) as u32;
    let sbw = ((e.bitblt >> 16) & 63) as u32;
    let spsm = ((e.bitblt >> 24) & 63) as u8;
    let dbp = ((e.bitblt >> 32) & 0x3fff) as u32;
    let dbw = ((e.bitblt >> 48) & 63) as u32;
    let dpsm = ((e.bitblt >> 56) & 63) as u8;
    let (sx, sy) = ((e.trxpos & 0x7ff) as usize, ((e.trxpos >> 16) & 0x7ff) as usize);
    let (dx, dy) = (((e.trxpos >> 32) & 0x7ff) as usize, ((e.trxpos >> 48) & 0x7ff) as usize);
    let (w, h) = ((e.trxreg & 0xfff) as usize, ((e.trxreg >> 32) & 0xfff) as usize);
    for y in 0..h {
        for x in 0..w {
            let v = vram.read_pixel(spsm, sbp, sbw, sx + x, sy + y);
            vram.write_pixel(dpsm, dbp, dbw, dx + x, dy + y, v);
        }
    }
}

/// Triggering vertex: if the primitive is textured, records the texture (once per
/// (TEX0, number of transfers already replayed)).
fn vertex_value(e: &mut State, vram: &mut Vram, res: &mut Replay, already: &mut HashMap<(u64, usize), usize>, targets_value: &mut Vec<(u32, u32)>) {
    if e.prim & 0x10 == 0 {
        return;
    }
    let ctxt = ((e.prim >> 9) & 1) as usize;
    let tex0 = e.tex0[ctxt];
    let key_value = (tex0, res.transfers.len());
    if let Some(&i) = already.get(&key_value) {
        res.textures[i].vertices_count += 1;
        return;
    }
    let psm = ((tex0 >> 20) & 63) as u8;
    if bits_stream(psm).is_none() {
        return;
    }
    let tbp = (tex0 & 0x3fff) as u32;
    let tbw = ((tex0 >> 14) & 63) as u32;
    let (tw, th) = (1usize << ((tex0 >> 26) & 15), 1usize << ((tex0 >> 30) & 15));
    let cbp = ((tex0 >> 37) & 0x3fff) as u32;
    let cpsm = ((tex0 >> 51) & 15) as u8;
    let csm2 = (tex0 >> 55) & 1 != 0;
    let csa = ((tex0 >> 56) & 31) as u32;
    let linear = vram.bytes_linear(psm, tbp, tbw, tw, th);
    let stream_ct32 = if psm == PSM_T4 { vram.bytes_linear(PSM_CT32, tbp, crate::unfold::dbw_ct32(tbw), tw / 2, th / 4) } else { vec![] };
    let mut clut_block: Vec<u8> = vec![];
    let (clut_stored, palette): (Vec<u8>, Option<Vec<[u8; 4]>>) = if is_indexed(psm) && !csm2 {
        let eight_value = matches!(psm, PSM_T8 | PSM_T8H);
        let cps = if cpsm == 0 || cpsm == 1 { PSM_CT32 } else { cpsm };
        let (cw, ch) = if eight_value { (16, 16) } else { (8, 2) };
        let bytes_px = if cps == PSM_CT32 { 4 } else { 2 };
        let mut st = Vec::with_capacity(cw * ch * bytes_px);
        for y in 0..ch {
            for x in 0..cw {
                let v = vram.read_pixel(cps, cbp, 1, x, y);
                st.extend_from_slice(&v.to_le_bytes()[..bytes_px]);
            }
        }
        if cps == PSM_CT32 {
            for y in 0..16 {
                for x in 0..16 {
                    clut_block.extend_from_slice(&vram.read_pixel(cps, cbp, 1, x, y).to_le_bytes());
                }
            }
        }
        let logical: Vec<[u8; 4]> = vram.clut(psm, cbp, cpsm, csa).into_iter().map(|c| rgba_color(cps, c)).collect();
        (st, Some(logical))
    } else {
        (vec![], None)
    };
    let rgba_vram = if is_indexed(psm) && palette.is_none() {
        vec![]
    } else {
        let mut out = vec![0u8; tw * th * 4];
        for y in 0..th {
            for x in 0..tw {
                let v = vram.read_pixel(psm, tbp, tbw, x, y);
                let px = match &palette {
                    Some(p) => p[v as usize & (p.len() - 1)],
                    None => rgba_color(psm, v),
                };
                out[(y * tw + x) * 4..(y * tw + x) * 4 + 4].copy_from_slice(&px);
            }
        }
        out
    };
    let mut authors = std::collections::BTreeMap::new();
    {
        let mut blocks = std::collections::HashSet::new();
        for y in 0..th {
            for x in 0..tw {
                if let Some(el) = crate::swizzle::elem_index(psm, tbp, tbw, x, y) {
                    blocks.insert(crate::swizzle::elem_byte(psm, el) / 256);
                }
            }
        }
        for b in blocks {
            *authors.entry(vram.author[b]).or_default() += 1;
        }
    }
    let in_target = targets_value.iter().any(|&(fbp, fbw)| {
        let start_data = fbp * 32;
        tbp >= start_data && tbp < start_data + fbw.max(1) * 32 * 8
    });
    res.textures.push(TextureUsed {
        tex0,
        psm,
        tbp,
        tbw,
        width_value: tw,
        height_value: th,
        linear,
        stream_ct32,
        clut_stored,
        clut_block,
        cpsm,
        cbp,
        rgba_vram,
        vertices_count: 1,
        in_target,
        last_transfer: res.transfers.len().checked_sub(1),
        authors,
    });
    already.insert(key_value, res.textures.len() - 1);
}
