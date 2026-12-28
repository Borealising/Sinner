//! Game disc image: one ISO file, or its pieces `X.iso.001`, `X.iso.002`... (FAT32 card: 4 GB per file).

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::language_pack::{self, Source, Virtual};

/// Files laid end to end, read as one.
pub struct DiscValue {
    /// Start of the piece in the image, length, file.
    pieces: Vec<(u64, u64, File)>,
    position: u64,
    /// Language packs in use: the virtual disc and its open packs.
    language: Option<(Arc<Virtual>, Vec<File>)>,
    /// Read by the game itself: the translated files it reads are noted (see `language_pack::recent`).
    game: bool,
}

fn piece(path_value: &Path, rank: usize) -> PathBuf {
    let mut name_value = path_value.as_os_str().to_owned();
    name_value.push(format!(".{rank:03}"));
    name_value.into()
}

impl DiscValue {
    /// Opens `path_value`, or its numbered pieces if that file does not exist.
    pub fn open_data(path_value: impl AsRef<Path>) -> Result<DiscValue> {
        let mut disc = DiscValue::open_raw(path_value.as_ref())?;
        if let Some(v) = language_pack::virtual_for(path_value.as_ref()) {
            match v.packs.iter().map(File::open).collect() {
                Ok(f) => disc.language = Some((v, f)),
                Err(e) => eprintln!("LANGUAGE pack unreadable: {e}"),
            }
        }
        Ok(disc)
    }

    /// The game reads the disc through this one.
    pub fn for_the_game(mut self) -> DiscValue { self.game = true; self }

    /// The image as it is on the player's disc, without any language pack.
    pub(crate) fn open_raw(path_value: impl AsRef<Path>) -> Result<DiscValue> {
        let path_value = path_value.as_ref();
        let mut files = Vec::new();
        match File::open(path_value) {
            Ok(f) => files.push(f),
            Err(e) => {
                while let Ok(f) = File::open(piece(path_value, files.len() + 1)) { files.push(f); }
                if files.is_empty() { return Err(e); }
            }
        }
        let mut start_data = 0;
        let mut pieces = Vec::with_capacity(files.len());
        for f in files {
            let length_value = f.metadata()?.len();
            pieces.push((start_data, length_value, f));
            start_data += length_value;
        }
        Ok(DiscValue { pieces, position: 0, language: None, game: false })
    }

    /// Second handle on the same image.
    pub fn try_clone(&self) -> Result<DiscValue> {
        let pieces = self.pieces.iter().map(|(d, l, f)| Ok((*d, *l, f.try_clone()?))).collect::<Result<_>>()?;
        let language = match &self.language { Some((v, f)) => Some((v.clone(), f.iter().map(File::try_clone).collect::<Result<_>>()?)), None => None };
        Ok(DiscValue { pieces, position: self.position, language, game: self.game })
    }

    fn size_value(&self) -> u64 {
        if let Some((v, _)) = &self.language { return v.length; }
        self.pieces.last().map_or(0, |m| m.0 + m.1)
    }
}

impl DiscValue {
    /// Reads the image from `p`, at most up to the end of the current part.
    fn read_parts(&mut self, p: u64, buffer_value: &mut [u8]) -> Result<usize> {
        let Some((start_data, length_value, f)) = self.pieces.iter_mut().find(|m| p >= m.0 && p < m.0 + m.1) else { return Ok(0) };
        let rest = (*start_data + *length_value - p).min(buffer_value.len() as u64) as usize;
        f.seek(SeekFrom::Start(p - *start_data))?;
        f.read(&mut buffer_value[..rest])
    }
}

impl Read for DiscValue {
    fn read(&mut self, buffer_value: &mut [u8]) -> Result<usize> {
        let p = self.position;
        let n = match &mut self.language {
            None => self.read_parts(p, buffer_value)?,
            Some((v, packs)) => {
                let Some((source, left)) = v.at(p) else { return Ok(0) };
                let max = left.min(buffer_value.len() as u64) as usize;
                match source {
                    Source::Disc(d) => self.read_parts(d, &mut buffer_value[..max])?,
                    Source::Table(o) => { buffer_value[..max].copy_from_slice(&v.table[o as usize..][..max]); max }
                    Source::Sizes(o) => { let left = v.sizes.get(o as usize..).unwrap_or(&[]); let k = left.len().min(max); buffer_value[..k].copy_from_slice(&left[..k]); buffer_value[k..max].fill(0); max }
                    Source::Text(i, o) => {
                        if self.game { language_pack::note_read(v.number(i)); }
                        let part = v.part(i).filter(|q| o < q.bytes);
                        // After a version shorter than the longest one: zeros.
                        let Some(q) = part else { buffer_value[..max].fill(0); self.position += max as u64; return Ok(max) };
                        let max = max.min((q.bytes - o) as usize);
                        match q.pack {
                            None => self.read_parts(q.offset + o, &mut buffer_value[..max])?,
                            Some(k) => { packs[k].seek(SeekFrom::Start(q.offset + o))?; packs[k].read(&mut buffer_value[..max])? }
                        }
                    }
                }
            }
        };
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for DiscValue {
    fn seek(&mut self, target_value: SeekFrom) -> Result<u64> {
        let p = match target_value {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.position.checked_add_signed(d),
            SeekFrom::End(d) => self.size_value().checked_add_signed(d),
        };
        self.position = p.ok_or_else(|| Error::new(ErrorKind::InvalidInput, "position before the start of the disc"))?;
        Ok(self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_read_back_as_only_file() {
        let folder_value = std::env::temp_dir().join(format!("ffx_disc_{}", std::process::id()));
        std::fs::create_dir_all(&folder_value).unwrap();
        let iso = folder_value.join("X.iso");
        assert!(DiscValue::open_data(&iso).is_err());
        let bytes_value: Vec<u8> = (0..10_000u32).map(|i| (i * 7 >> 3) as u8).collect();
        std::fs::write(piece(&iso, 1), &bytes_value[..6144]).unwrap();
        std::fs::write(piece(&iso, 2), &bytes_value[6144..]).unwrap();
        let mut d = DiscValue::open_data(&iso).unwrap();
        assert_eq!(d.seek(SeekFrom::End(0)).unwrap(), 10_000);
        for (start_data, n) in [(0, 10_000), (6000, 300), (6144, 1), (6143, 2), (9000, 1000)] {
            d.seek(SeekFrom::Start(start_data as u64)).unwrap();
            let mut lu = vec![0; n];
            d.read_exact(&mut lu).unwrap();
            assert_eq!(lu, bytes_value[start_data..start_data + n]);
        }
        assert_eq!(d.read(&mut [0; 4]).unwrap(), 0);
        std::fs::remove_dir_all(&folder_value).unwrap();
    }
}
