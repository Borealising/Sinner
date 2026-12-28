//! Warns the engine as soon as the game reads a file from disk: a map is then prepared on another core, before it is displayed.
use std::{collections::HashMap, sync::{mpsc, Mutex}};

static LISTEN: Mutex<Option<(HashMap<u32, u32>, mpsc::Sender<u32>)>> = Mutex::new(None);

/// Receives the index of each file in `tracked` (start sector, index) when the game starts reading it.
pub fn listen(tracked: impl Iterator<Item = (u32, u32)>) -> mpsc::Receiver<u32> {
    let (sending, received) = mpsc::channel();
    *LISTEN.lock().unwrap() = Some((tracked.collect(), sending));
    received
}

/// The game reads from this sector.
pub fn note(sector_value: u32) {
    if let Some((tracked, sending)) = &*LISTEN.lock().unwrap() { if let Some(&f) = tracked.get(&sector_value) { let _ = sending.send(f); } }
}
