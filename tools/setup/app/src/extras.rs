//! The optional files: texts in other languages and Japanese voices, extracted from the player's other disc images.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub use openfayth_disc_converter::disc::{check, Disc, Failure, Kind};
use openfayth_disc_converter::disc::{already_converted, convert, Step};

/// Writes into `out` the files that are not there yet. `progress`: 0 to 1 over all of them.
pub fn add(discs: &[Disc], out: &Path, cancel: &AtomicBool, log: &mut dyn Write, progress: &mut dyn FnMut(f32)) -> Result<(), Failure> {
    let total = discs.iter().map(|d| d.size).sum::<u64>().max(1) as f32;
    let mut before = 0.0;
    for disc in discs {
        let name = disc.kind.file_name();
        if already_converted(disc.kind, out) {
            let _ = writeln!(log, "{name}: already there");
        } else {
            let share = disc.size as f32;
            convert(disc, out, cancel, |step, f| progress((before + share * if step == Step::Extracting { 0.95 * f } else { 0.95 }) / total))?;
            let _ = writeln!(log, "{name}: written from {}", disc.path.display());
        }
        before += disc.size as f32;
        progress(before / total);
    }
    Ok(())
}
