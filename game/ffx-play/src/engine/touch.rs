//! Read the last game picture on the SDL thread. This is decoration only.
//! No input is sent, withheld or remapped by the cue.
use super::*;
use ffx_engine::menus::functions::{CURSOR, MENU_CURSOR, SHAPE, SPHERE_GRID_CURSOR};
use settings::Scene;

#[cfg(any(target_os = "ios", feature = "replay-checks"))]
pub fn cross_cue(scene: Scene, skip: bool) -> bool {
    let Some(&(start, size)) = RAM.get() else {
        return false;
    };
    // SAFETY: same lifetime and thread as scene_in_course().
    let ram = unsafe { std::slice::from_raw_parts(start as *const u8, size) };
    let messages = ffx_rewritten::engine_hooks::messages_image();
    ffx_rewritten::engine_hooks::with_calls(|calls| {
        available(ram, calls, !messages.is_empty(), scene, skip)
    })
}

// Private test builds report only the flags used by the assertions.
// Disabled in the iPad app and in ordinary desktop builds.
#[cfg(all(feature = "replay-checks", not(target_os = "ios")))]
pub fn replay_frame(vbl: u64, scene: Scene, skip: bool, suppressed: bool) {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ENABLED.get_or_init(|| {
        std::env::var("SINNER_REPLAY").as_deref() == Ok("1")
            && std::env::var_os("FFX_PLAY_NOSDL").is_some()
    }) || !active_value() {
        return;
    }
    let Some(&(start, size)) = RAM.get() else { return };
    // SAFETY: Called synchronously from the same frame hook as cross_cue.
    let ram = unsafe { std::slice::from_raw_parts(start as *const u8, size) };
    let place = word_value(ram, PLACE as u32) as u16;
    let battle = ram[BATTLE_STATE] != 0;
    let prompt = !suppressed && cross_cue(scene, skip);
    eprintln!("SINNER-REPLAY vbl={vbl} scene={scene:?} place={place} battle={} prompt={} paused={}",
        battle as u8, prompt as u8, game_in_pause() as u8);
}

fn available(ram: &[u8], calls: &[CallMenu], messages: bool, scene: Scene, skip: bool) -> bool {
    // A pause or frozen transition can retain the previous picture's
    // message pointers and cursor. Never consult those cached controls.
    if calls.iter().any(|c| c.function == SCENE_FROZEN) {
        return false;
    }
    let can_skip = skip && matches!(scene, Scene::Play | Scene::Page);
    if reading_video(ram).is_some() {
        return can_skip;
    }
    // These are the game's actual menu and target hands. Battle animations
    // and menu opening transitions have no selection to confirm.
    if calls.iter().any(|c| match c.function {
        CURSOR => matches!(c.a[0], 0 | 4 | 5),
        MENU_CURSOR | SPHERE_GRID_CURSOR => true,
        _ => false,
    }) {
        return true;
    }
    let battle = ram[BATTLE_STATE] != 0;
    if messages && ffx_engine::interface_text::confirm_window(ram, battle || scene == Scene::Page) {
        return true;
    }
    let place = word_value(ram, PLACE as u32) as u16;
    if battle
        || ram[REQUEST_BATTLE] != 0
        || word_value(ram, MENU_OPEN) != 0
        || sphere_grid::open_value(ram)
        || BLITZBALL.contains(&place)
    {
        return false;
    }
    let flags = word_value(ram, CONTROL);
    if flags & 0x80 == 0 {
        return false; // Map handoff.
    }
    if can_skip && flags & 0x1000_0000 != 0 {
        return true;
    }
    if scene != Scene::Player || !field_control(ram) || !characters::field_player_present(ram) {
        return false;
    }
    // The PAL Cross shape is identified before any controller art is
    // substituted. A guide never overrides proximity or facing.
    let prompt = messages && calls.iter().any(|c| c.function == SHAPE && c.a[1] == 609);
    minimap::field_action(ram, prompt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(r: &mut [u8], address: usize, value: u32) {
        r[address..address + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn draw(function: u32, mode: u32) -> CallMenu {
        let mut call = CallMenu {
            function,
            ..Default::default()
        };
        call.a[0] = mode;
        call
    }

    #[test]
    fn commands_and_targets_end_with_the_hand() {
        let mut ram = vec![0; 0x800000];
        ram[BATTLE_STATE] = 1;
        let cue = |calls: &[CallMenu]| available(&ram, calls, false, Scene::Player, true);
        assert!(!cue(&[]));
        for mode in [0, 4, 5] {
            assert!(cue(&[draw(CURSOR, mode)]));
        }
        assert!(!cue(&[draw(CURSOR, 3)]));
        assert!(cue(&[draw(MENU_CURSOR, 0)]));
        assert!(cue(&[draw(SPHERE_GRID_CURSOR, 0)]));
        assert!(!cue(&[draw(CURSOR, 0), draw(SCENE_FROZEN, 128)]));
        assert!(!cue(&[]));
    }

    #[test]
    fn visible_pages_choices_and_passive_captions() {
        let mut ram = vec![0; 0x800000];
        const W: usize = 0x8000;
        put(&mut ram, 0x668740, W as u32);
        ram[W] = 1;
        let cue = |r: &[u8], scene| available(r, &[], true, scene, false);
        for phase in [0, 1, 4] {
            ram[W + 0x2c] = phase;
            assert!(!cue(&ram, Scene::Page));
        }
        ram[W + 0x2c] = 2;
        assert!(cue(&ram, Scene::Page));
        assert!(!available(&ram, &[], false, Scene::Page, false));
        assert!(!cue(&ram, Scene::Player)); // Old page retained after handoff.
        ram[W + 0x1e] = 1;
        assert!(cue(&ram, Scene::Player));
        ram[W + 2] = 1;
        assert!(!cue(&ram, Scene::Player));
        ram[W + 2] = 0;
        ram[W + 0x1e] = 0;
        ram[W + 8] = 2;
        ram[W + 0xc] = 1;
        assert!(!cue(&ram, Scene::Page)); // Field guide.
        ram[W + 0x18] = 4;
        assert!(cue(&ram, Scene::Page)); // Blocking merchant greeting.
        ram[W + 0x24] = 5;
        assert!(!cue(&ram, Scene::Page)); // Timed subtitle.
        ram[W + 0x24] = 0;
        ram[W + 0x18] = 3;
        assert!(!cue(&ram, Scene::Page)); // Blitzball HUD.
        put(&mut ram, 0x668740, 0x7ffffa);
        assert!(!cue(&ram, Scene::Page));
    }

    #[test]
    fn skip_must_be_enabled_and_the_scene_must_be_live() {
        let mut ram = vec![0; 0x800000];
        let cue = |r: &[u8], scene, skip| available(r, &[], false, scene, skip);
        assert!(!cue(&ram, Scene::Play, true));
        put(&mut ram, CONTROL as usize, 0x1000_0089);
        assert!(!cue(&ram, Scene::Play, false));
        assert!(!cue(&ram, Scene::Doubt, true));
        assert!(cue(&ram, Scene::Play, true));
        put(&mut ram, CONTROL as usize, 0x1000_0009);
        assert!(!cue(&ram, Scene::Play, true));
        put(&mut ram, 0x0030_d410, 1);
        put(&mut ram, 0x0058_fe54, 0x10000);
        put(&mut ram, 0x606e4, 1);
        assert!(cue(&ram, Scene::Play, true));
        assert!(!available(
            &ram,
            &[draw(CURSOR, 0)],
            true,
            Scene::Play,
            false
        ));
    }
}
