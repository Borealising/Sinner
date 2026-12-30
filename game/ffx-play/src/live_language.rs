//! Changing the language of the texts while the game runs. The disc side is instant (`language_pack::select`); this
//! module replaces, in the game's memory, the translated files that it has already loaded: every language has the same
//! room there (see `language_pack`), and the game never writes into these files, apart from a few header words.
use ffx_assets::language_pack::{self as lp, Language};
use ps2_rt::Ctx;
use std::{collections::HashMap, sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed}};

/// Program address of the word that tells the game its language.
pub const LANGUAGE_WORD: usize = 0x0056_7eb0;
/// The game's copies of the file table (file 0 to 32767), of the first file number of each folder, and of the file sizes.
const FILE_TABLE: usize = 0x00a0_3180;
const FOLDERS: usize = FILE_TABLE + 0x2_0040;
const SIZES: usize = 0x00a2_3a00;
/// Files loaded once at boot and kept: fonts, sheets, names, helps, menus, battle texts.
const RESIDENT: [u32; 34] = [410, 414, 416, 417, 420, 421, 428, 434, 506, 7750, 7751, 7757, 7758, 7762, 7766, 7767, 7768, 7769, 7773, 7776,
    7869, 7870, 7872, 7873, 7874, 7875, 7876, 7877, 7878, 7879, 7880, 7881, 7894, 7895];

/// The font: letter sizes and shapes.
const FONT: u32 = 410;

/// Language in the game's memory (`Language::id`), 0: unknown yet.
static LOADED: AtomicU8 = AtomicU8::new(0);
/// The files in memory were loaded with the room that every language needs (see `language_pack::sizes`).
static ROOMY: AtomicBool = AtomicBool::new(false);
/// Language asked for by the player's settings.
static WANTED: AtomicU8 = AtomicU8::new(0);

/// `id`: the player's choice, 0 = the disc's language.
#[cfg(target_os="ios")]
pub fn preference() -> u8 { WANTED.load(Relaxed) }

pub fn want(id: u8) { WANTED.store(id, Relaxed); }

/// Language of the texts at this moment.
pub fn current() -> Language { Language::from_id(LOADED.load(Relaxed) as u32).or_else(wanted).unwrap_or(Language::English) }

/// Language of the game window: the player's choice at once, without waiting for the game to run again.
pub fn shown() -> Language {
    let (disc, packs) = crate::settings::languages();
    Language::from_id(WANTED.load(Relaxed) as u32).filter(|l| packs.contains(l)).or(*disc).unwrap_or_else(current)
}

fn word(c: &Ctx) -> u32 { u32::from_le_bytes(c.ram[LANGUAGE_WORD..LANGUAGE_WORD + 4].try_into().expect("four bytes")) }

fn wanted() -> Option<Language> {
    let choice = Language::from_id(WANTED.load(Relaxed) as u32);
    #[cfg(target_os="ios")]
    let choice = choice.filter(|l| crate::settings::languages().1.contains(l));
    choice.or_else(|| crate::settings::languages().0)
}

/// At boot, once the program is in memory: nothing else is loaded yet.
pub fn boot(c: &mut Ctx) {
    let Some(l) = wanted().filter(|&l| lp::select(l)) else { return };
    let Some((_, w)) = lp::active() else { return };
    c.ram[LANGUAGE_WORD..LANGUAGE_WORD + 4].copy_from_slice(&w.to_le_bytes());
    ffx_rewritten::eu_discs::set_extra_effect(l.has_extra_effect());
    LOADED.store(l.id(), Relaxed);
    ROOMY.store(true, Relaxed);
    eprintln!("LANGUAGE {}", l.name());
}

/// At every vertical blank: applies a change made in the menu.
pub fn tick(c: &mut Ctx) {
    let now = LOADED.load(Relaxed);
    if now == 0 { return; }
    let Some(to) = wanted().filter(|l| l.id() != now) else { return };
    let Some(from) = Language::from_id(now as u32) else { return };
    LOADED.store(to.id(), Relaxed);
    if lp::select(to) { change(c, from, to); }
}

/// A saved state holds the tables and the texts of the session that made it.
pub fn state_loaded(c: &mut Ctx, disc: &mut (impl std::io::Read + std::io::Seek)) {
    let Some(sizes) = lp::sizes() else { return };
    let from = lp::of_word(word(c));
    let mut table = vec![0; lp::TABLE_BYTES + 128];
    if disc.seek(std::io::SeekFrom::Start(280 * 2048)).and_then(|_| disc.read_exact(&mut table)).is_err() { return; }
    let (table, folders) = table.split_at(lp::TABLE_BYTES);
    // The first entries are the same in every language: without them the state has no table at this address.
    if c.ram[FILE_TABLE..FILE_TABLE + 48] != table[..48] { eprintln!("LANGUAGE: no file table found in this state, left as it is"); return; }
    c.ram[FILE_TABLE..FILE_TABLE + table.len()].copy_from_slice(table);
    if c.ram[FOLDERS..FOLDERS + 8] == folders[..8] { c.ram[FOLDERS..FOLDERS + folders.len()].copy_from_slice(folders); }
    ROOMY.store(c.ram[SIZES..SIZES + sizes.len()] == sizes[..], Relaxed);
    c.ram[SIZES..SIZES + sizes.len()].copy_from_slice(&sizes);
    let (Some(from), Some(to)) = (from, wanted()) else { return };
    lp::select(to);
    LOADED.store(to.id(), Relaxed);
    if from != to { change(c, from, to); }
}

/// Replaces the loaded files of `from` by those of `to`.
fn change(c: &mut Ctx, from: Language, to: Language) {
    let started = std::time::Instant::now();
    let mut numbers = RESIDENT.to_vec();
    numbers.extend(lp::recent());
    numbers.sort_unstable();
    numbers.dedup();
    let rooms = lp::sizes().unwrap_or_default();
    let new: HashMap<u32, Vec<u8>> = lp::contents(&numbers, to).into_iter().collect();
    let old = lp::contents(&numbers, from);
    let read = started.elapsed();
    let (mut done, mut kept) = (0, Vec::new());
    for (number, at) in find(&c.ram, &old) {
        let (Some(o), Some(n)) = (old.iter().find(|f| f.0 == number).map(|f| &f.1), new.get(&number)) else { continue };
        let room = rooms.get(3 * number as usize..).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize * 8);
        // A state from a session that did not reserve that room: only the zeros after the file are free.
        let free = || c.ram[at + o.len()..(at + room.max(o.len())).min(c.ram.len())].iter().take_while(|&&b| b == 0).count();
        if n.len() > o.len().next_multiple_of(16) && (n.len() > room || !ROOMY.load(Relaxed) && n.len() - o.len() > free()) { kept.push(number); continue; }
        // The game turns the offsets at the start of the font into addresses.
        let (o, n) = if number == FONT { (&placed(o, at), &placed(n, at)) } else { (o, n) };
        if replace(&mut c.ram[at..], o, n) { done += 1 } else { kept.push(number) }
    }
    if let Some((_, w)) = lp::active() { c.ram[LANGUAGE_WORD..LANGUAGE_WORD + 4].copy_from_slice(&w.to_le_bytes()); own_numbers(&mut c.ram, w); }
    ffx_rewritten::eu_discs::set_extra_effect(to.has_extra_effect());
    if !kept.is_empty() { crate::save_states::announce(crate::ui_text::pick(["Ancienne sauvegarde : certains textes changeront plus tard", "Old save: some texts will change later", "Alter Spielstand: manche Texte ändern sich später", "Vecchio salvataggio: alcuni testi cambieranno dopo", "Partida antigua: algunos textos cambiarán después"])); }
    eprintln!("LANGUAGE {} to {}: {done} loaded files replaced, kept until their next loading {kept:?}, {:.0} ms of reading, {:.0} ms in all", from.name(), to.name(), read.as_secs_f64() * 1e3, started.elapsed().as_secs_f64() * 1e3);
}

/// The game reads the language word at boot only, then uses these two copies (`TkInit`, `TOInitLanguage`).
fn own_numbers(ram: &mut [u8], word: u32) {
    const SAVED: usize = 0x0058_0e68;
    const TEXT: usize = 0x0068_f190;
    let id = word as u8;
    let text = match id { 6 => 2, 2..=5 => id + 1, _ => return };
    // Still zero: the game has not started its text module, and will read the new word.
    if ram[SAVED] != 0 { ram[SAVED] = id; }
    if ram[TEXT] != 0 { ram[TEXT] = text; }
}

/// The font file as the game leaves it in memory: its first sixteen words, offsets, become addresses.
fn placed(file: &[u8], at: usize) -> Vec<u8> {
    let mut f = file.to_vec();
    for w in f[..64].chunks_exact_mut(4) {
        let v = u32::from_le_bytes(w.try_into().expect("four bytes"));
        if v != 0 { w.copy_from_slice(&(v + at as u32).to_le_bytes()); }
    }
    f
}

/// Writes `new` over `old`, keeping what the game changed in it; false (nothing written) if a change lies in a part that moves.
fn replace(ram: &mut [u8], old: &[u8], new: &[u8]) -> bool {
    let moved = if old.len() == new.len() { old.len() } else { old.iter().zip(new).position(|(a, b)| a != b).unwrap_or(old.len().min(new.len())) };
    if ram[moved..old.len()] != old[moved..] { return false; }
    for i in 0..moved.min(new.len()) { if ram[i] == old[i] { ram[i] = new[i]; } }
    if new.len() > moved { ram[moved..new.len()].copy_from_slice(&new[moved..]); }
    if new.len() < old.len() { ram[new.len()..old.len()].fill(0); }
    true
}

/// At most 2 % of `file` differs. Stops as soon as the answer is known: most candidates are something else.
fn nearly_equal(file: &[u8], ram: &[u8]) -> bool {
    let mut left = file.len() / 50;
    for (x, y) in file.chunks(256).zip(ram.chunks(256)) {
        if x == &y[..x.len()] { continue; }
        let changed = x.iter().zip(y).filter(|(x, y)| x != y).count();
        if changed > left { return false; }
        left -= changed;
    }
    true
}

/// Where these files are in memory, nearly untouched. They start on 16-byte boundaries.
fn find(ram: &[u8], files: &[(u32, Vec<u8>)]) -> Vec<(u32, usize)> {
    let key = |b: &[u8]| u64::from_le_bytes(b[..8].try_into().expect("eight bytes"));
    // Three probes per file, on blocks that are not filler.
    let mut probes: HashMap<u64, Vec<(usize, usize)>> = HashMap::new();
    for (f, (_, b)) in files.iter().enumerate() {
        for part in 1..4 {
            let from = b.len() * part / 4 / 16 * 16;
            let block = b[from..].chunks_exact(16).position(|x| x[..8].iter().collect::<std::collections::HashSet<_>>().len() > 5);
            if let Some(k) = block { probes.entry(key(&b[from + 16 * k..])).or_default().push((f, from + 16 * k)); }
        }
    }
    let mut found = Vec::new();
    for at in (0..ram.len() - 16).step_by(16) {
        let Some(list) = probes.get(&key(&ram[at..])) else { continue };
        for &(f, offset) in list {
            let (number, b) = &files[f];
            let Some(start) = at.checked_sub(offset) else { continue };
            if start + b.len() > ram.len() || found.contains(&(*number, start)) { continue; }
            if nearly_equal(b, &ram[start..]) { found.push((*number, start)); }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn font_offsets_become_addresses() {
        let mut f = vec![0u8; 80];
        f[24..28].copy_from_slice(&64u32.to_le_bytes());
        f[64..68].copy_from_slice(&7u32.to_le_bytes());
        let p = placed(&f, 0xa6_b2f0);
        assert_eq!((&p[24..28], &p[28..32], &p[64..68]), (&0xa6_b330u32.to_le_bytes()[..], &[0u8; 4][..], &7u32.to_le_bytes()[..]));
    }

    #[test]
    fn files_are_found_and_replaced() {
        let old: Vec<u8> = (0..400u32).map(|i| (i * 7919 >> 3) as u8).collect();
        let mut new = old.clone();
        new.truncate(390);
        for b in &mut new[200..] { *b ^= 0x55; }
        let mut ram = vec![0u8; 4096];
        ram[1024..1424].copy_from_slice(&old);
        ram[1030] = 99; // changed by the game, before the texts
        let files = vec![(7, old.clone())];
        assert_eq!(find(&ram, &files), [(7, 1024)]);
        assert!(replace(&mut ram[1024..], &old, &new));
        assert_eq!((ram[1030], &ram[1031..1414], &ram[1414..1424]), (99, &new[7..], &[0u8; 10][..]));
        let before = ram.clone();
        ram[1024 + 300] ^= 1;
        assert!(!replace(&mut ram[1024..], &new, &old) && ram[1024..1324] == before[1024..1324]);
    }
}
