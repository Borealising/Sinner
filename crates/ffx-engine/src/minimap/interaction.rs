//! Read-only field cue for touch controls. Reuse the script actor layout
//! used by the map. The map itself need not be visible.
use super::{
    actor_counts, f32_, u16_, u32_, u8_, ACTOR_BACKGROUND, ACTOR_COMPLETE, ACTOR_LINE, SCRIPT_PLACE,
};

/// Check the player's facing and the active actors' talk volumes. The
/// game's last selected target is written *after* Cross and can be stale.
/// A visible Examine caption can also outlive the correct facing.
pub fn field_action(ram: &[u8], action_prompt: bool) -> bool {
    let id = u16_(ram, SCRIPT_PLACE + 0x0a) as usize;
    let base = crate::place(u32_(ram, SCRIPT_PLACE + 0x1c));
    let (full, backs, areas) = actor_counts(ram);
    let start = base + full * ACTOR_COMPLETE + backs * ACTOR_BACKGROUND;
    if base == 0 || id >= full || start + areas * ACTOR_LINE > ram.len().min(0x0200_0000) {
        return false;
    }
    let player = base + id * ACTOR_COMPLETE + ACTOR_BACKGROUND;
    let (x, y, z) = (
        f32_(ram, player),
        f32_(ram, player + 4),
        f32_(ram, player + 8),
    );
    let heading = f32_(ram, player + 0x34);
    let radius = f32_(ram, player + 0x1c);
    if ![x, y, z, heading, radius].iter().all(|v| v.is_finite()) || radius < 0.0 {
        return false;
    }
    let faces = |actor: usize, area: bool| {
        // BasicWork + 0xab bit 0 enables the action event. Movement-only
        // segments (including map exits) are not interactable objects.
        let flags = u32_(ram, actor + 0x34);
        if u8_(ram, actor + 0xab) & 1 == 0 || flags & 0x80 == 0 {
            return false;
        }
        if area {
            // A running area script can leave its volume in place even
            // after pickup. Its own action guide must still be on screen.
            if flags & 0x2000 != 0 || (flags & 0x800 != 0 && !action_prompt) {
                return false;
            }
        } else if u8_(ram, actor + 0xaa) == 0 || flags & 0x80220 != 0 {
            return false;
        }
        let p = actor + ACTOR_BACKGROUND;
        let dx = f32_(ram, p) - x;
        let dy = f32_(ram, p + 4) - y;
        let dz = f32_(ram, p + 8) - z;
        let height = f32_(ram, p + 0x2c);
        if !dy.is_finite() || !height.is_finite() || (height >= 0.0 && dy.abs() > height) {
            return false;
        }
        let distance = dx * dx + dz * dz;
        if !distance.is_finite() || distance == 0.0 {
            return false;
        }
        if area {
            // Prop interaction zones have local X/Z extents and a yaw.
            let (w, h) = (f32_(ram, p + 0x30), f32_(ram, p + 0x38));
            let angle = f32_(ram, p + 0x34);
            let reach = f32_(ram, p + 0x40);
            if ![w, h, angle, reach].iter().all(|v| v.is_finite())
                || w <= 0.0
                || h <= 0.0
                || reach < 0.0
            {
                return false;
            }
            let (sin, cos) = angle.sin_cos();
            if (dx * cos + dz * sin).abs() > w + reach || (dz * cos - dx * sin).abs() > h + reach {
                return false;
            }
        } else {
            let reach = f32_(ram, p + 0x40);
            if !reach.is_finite() || reach <= 0.0 || distance > (reach + radius).powi(2) {
                return false;
            }
        }
        let cone = f32_(ram, p + 0x3c);
        cone.is_finite() && cone > 0.0 && (dz.atan2(dx) - heading).cos() >= cone.cos()
    };
    (0..full).any(|i| i != id && faces(base + i * ACTOR_COMPLETE, false))
        || (0..areas).any(|i| faces(start + i * ACTOR_LINE, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x10000;
    const PLAYER: usize = BASE + ACTOR_BACKGROUND;
    const TARGET: usize = BASE + ACTOR_COMPLETE;
    const POS: usize = TARGET + ACTOR_BACKGROUND;

    fn put(r: &mut [u8], offset: usize, value: u32) {
        r[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn pair() -> Vec<u8> {
        let mut r = vec![0; SCRIPT_PLACE + 0x100];
        put(&mut r, SCRIPT_PLACE + 0x1c, BASE as u32);
        put(&mut r, SCRIPT_PLACE + 0xc, 2);
        put(&mut r, PLAYER + 0x1c, 2f32.to_bits());
        put(&mut r, TARGET + 0x34, 0x80);
        r[TARGET + 0xaa] = 1;
        r[TARGET + 0xab] = 1;
        put(&mut r, POS, 4f32.to_bits());
        put(&mut r, POS + 0x2c, 2f32.to_bits());
        put(&mut r, POS + 0x3c, 1f32.to_bits());
        put(&mut r, POS + 0x40, 5f32.to_bits());
        r
    }

    #[test]
    fn proximity_facing_and_active_event_are_all_required() {
        let mut r = pair();
        assert!(field_action(&r, false));
        for (offset, value) in [
            (PLAYER + 0x34, std::f32::consts::PI.to_bits()),
            (POS, 8f32.to_bits()),
            (POS + 4, 3f32.to_bits()),
            (POS + 8, f32::NAN.to_bits()),
            (POS + 0x40, f32::INFINITY.to_bits()),
            (TARGET + 0x34, 0x280),
            (TARGET + 0xaa, 1),
            (SCRIPT_PLACE + 0x1c, 0x1ff_ff00),
            (SCRIPT_PLACE + 0xc, u16::MAX as u32),
        ] {
            let old = u32_(&r, offset);
            put(&mut r, offset, value);
            assert!(!field_action(&r, true), "offset {offset:#x}");
            put(&mut r, offset, old);
        }
        assert!(!field_action(&[], false));
    }

    #[test]
    fn facing_a_prop_before_and_after_pickup() {
        let mut r = pair();
        put(&mut r, SCRIPT_PLACE + 0x14, 1);
        put(&mut r, POS + 0x30, 6f32.to_bits());
        put(&mut r, POS + 0x38, 3f32.to_bits());
        put(&mut r, POS + 0x40, 0);
        assert!(field_action(&r, false));
        put(&mut r, TARGET + 0x34, 0x880);
        assert!(field_action(&r, true));
        assert!(!field_action(&r, false));
        put(&mut r, PLAYER + 0x34, 1.5f32.to_bits());
        assert!(!field_action(&r, true));
        put(&mut r, PLAYER + 0x34, 0);
        put(&mut r, POS + 0x34, std::f32::consts::FRAC_PI_2.to_bits());
        assert!(!field_action(&r, true));
        put(&mut r, POS + 0x34, 0);
        put(&mut r, TARGET + 0x34, 0x2080);
        assert!(!field_action(&r, true));
    }
}
