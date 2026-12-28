//! Reading a video packet by packet: the largest files (587 MB, index 16209) must
//! never be loaded whole. Same cutting rules as `conteneur::slice_complete`.

use crate::audio::PacketAudio;
use crate::container::{in_head_a, PacketFile, PacketVideo, TypeImage, SIZE_IN_HEAD};
use crate::iso::IsoFmv;

/// Disc reading by block.
const BLOCK: usize = 1 << 20;
/// Bytes kept in advance: well more than an audio packet (31 KB) followed by an intra image.
const ADVANCE: usize = 2 << 20;

pub struct StreamVideo {
    iso: IsoFmv,
    index: u32,
    /// Bytes read from the file and not yet consumed (`buffer_value[start_data..]`).
    buffer_value: Vec<u8>,
    start_data: usize,
    read_back: u64,
    file_end: bool,
    /// Dimensions in macroblocks (bytes 11 and 12 of the first header).
    l16: u8,
    h16: u8,
    /// Video following an audio packet, returned at the call after.
    in_wait: Option<PacketVideo>,
}

impl StreamVideo {
    pub fn open_data(iso: IsoFmv, index: u32) -> Result<StreamVideo, String> {
        let input = iso.inputs.get(index as usize).ok_or("file outside table")?;
        if input.compressed || input.separator {
            return Err(format!("file {index} is not a video"));
        }
        let mut f = StreamVideo { iso, index, buffer_value: Vec::new(), start_data: 0, read_back: 0, file_end: false, l16: 0, h16: 0, in_wait: None };
        f.fill_value().map_err(|e| e.to_string())?;
        let d = &f.buffer_value;
        if d.len() < SIZE_IN_HEAD || in_head_a(d, 0, d[11], d[12]).is_none() {
            return Err(format!("file {index} is not a video"));
        }
        (f.l16, f.h16) = (d[11], d[12]);
        Ok(f)
    }

    /// Width and height in pixels.
    pub fn size_value(&self) -> (u32, u32) {
        ((self.l16 as u32) << 4, (self.h16 as u32) << 4)
    }

    fn fill_value(&mut self) -> std::io::Result<()> {
        while !self.file_end && self.buffer_value.len() - self.start_data < ADVANCE {
            self.buffer_value.drain(..self.start_data);
            self.start_data = 0;
            let n = self.buffer_value.len();
            self.buffer_value.resize(n + BLOCK, 0);
            let lu = self.iso.read_slice(self.index, self.read_back, &mut self.buffer_value[n..])?;
            self.buffer_value.truncate(n + lu);
            self.read_back += lu as u64;
            self.file_end = lu == 0;
        }
        Ok(())
    }

    /// Next packet in file order; `None` at the end.
    pub fn next_value(&mut self) -> std::io::Result<Option<PacketFile>> {
        if let Some(v) = self.in_wait.take() {
            return Ok(Some(PacketFile::Video(v)));
        }
        self.fill_value()?;
        let d = &self.buffer_value[self.start_data..];
        let mut depart = 0;
        let size_value = loop {
            if depart + SIZE_IN_HEAD + 4 > d.len() {
                return Ok(None);
            }
            if let Some((t, _)) = in_head_a(d, depart, self.l16, self.h16) {
                break t;
            }
            depart += 1;
        };
        let e = &d[depart..depart + SIZE_IN_HEAD];
        let video = PacketVideo {
            type_image: match e[8] {
                0 => TypeImage::Intra,
                _ => TypeImage::Interleaved,
            },
            macroblocks_codes: u32::from_le_bytes([e[4], e[5], e[6], e[7]]),
            quantizer: e[9],
            quantizer_again: e[10],
            width_value: (e[11] as u32) << 4,
            height_value: (e[12] as u32) << 4,
            flags_value: e[15],
            payload: d[depart + SIZE_IN_HEAD..depart + SIZE_IN_HEAD + size_value - 4].to_vec(),
        };
        // Interval before the header: zero padding or audio packet.
        let audio = d[..depart].iter().any(|&b| b != 0).then(|| PacketAudio::analyse(&d[..depart]));
        self.start_data += depart + SIZE_IN_HEAD + size_value;
        Ok(Some(match audio {
            Some(a) => {
                self.in_wait = Some(video);
                PacketFile::Audio(a)
            }
            None => PacketFile::Video(video),
        }))
    }

    /// Next video image, audio ignored.
    pub fn image_next(&mut self) -> std::io::Result<Option<PacketVideo>> {
        while let Some(p) = self.next_value()? {
            if let PacketFile::Video(v) = p {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }
}
