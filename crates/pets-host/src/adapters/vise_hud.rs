//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------

impl hud_vis::Host for K9Host {
    fn now_ms(&mut self) -> u64 {
        tick_count()
    }

    fn take_key(&mut self, vk: i32) -> bool {
        self.poll_aux_keys();
        let now = tick_count();
        self.keys.take(vk, now)
    }

    fn ask(&mut self, native_id: u64) -> i32 {
        if !crate::native_exists(native_id) {
            return -1;
        }
        if self.raw_native(native_id, &[]).bool(0) {
            1
        } else {
            0
        }
    }

    fn in_game(&mut self) -> bool {
        natives::in_game(self)
    }

    fn player_valid(&mut self) -> bool {
        natives::player_ped(self).valid()
    }

    fn player_health(&mut self) -> i32 {
        let p = natives::player_ped(self);
        if p.valid() {
            natives::get_entity_health(self, p)
        } else {
            0
        }
    }

    fn player_stamina(&mut self) -> f32 {
        if !crate::native_exists(hud_vis::K_PED_STAMINA) {
            return -1.0;
        }
        let p = natives::player_ped(self);
        if !p.valid() {
            return -1.0;
        }
        let r = self.raw_native(hud_vis::K_PED_STAMINA, &[p.a, p.b]);
        f32::from_bits(r.u64(0) as u32)
    }

    fn ped_in_combat(&mut self) -> bool {
        let p = natives::player_ped(self);
        if !p.valid() {
            return false;
        }
        natives::is_ped_in_combat(self, p, Entity::default())
    }

    fn pet_mode(&mut self) -> menu::Mode {
        map_mode(pet::pet_state().mode)
    }

    fn pet_sniffing(&mut self) -> bool {
        pet::pet_sniff_info(self).is_some_and(|i| i.phase != 0)
    }

    fn pet_hurt(&mut self) -> bool {
        pet::pet_hurt(self)
    }

    fn set_visibility(&mut self, v: i32) {
        platform::overlay_set_visibility(&mut self.overlay, v);
    }
}


/// Pixel-space outline of a rounded rectangle (four 4-point corner arcs).
pub(crate) fn keycap_rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<f32> {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let corners = [
        (x + w - r, y + h - r, 0.0f32),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
        (x + w - r, y + r, 270.0),
    ];
    let mut pts = Vec::with_capacity(32);
    for (cx, cy, a0) in corners {
        for i in 0..4 {
            let a = (a0 + i as f32 * 30.0).to_radians();
            pts.push(cx + a.cos() * r);
            pts.push(cy + a.sin() * r);
        }
    }
    pts
}

/// Pixel-space outline of a circle with `n` segments.
pub(crate) fn keycap_circle(cx: f32, cy: f32, r: f32, n: usize) -> Vec<f32> {
    let mut pts = Vec::with_capacity(n * 2);
    for i in 0..n {
        let a = (i as f32) * std::f32::consts::TAU / n as f32;
        pts.push(cx + a.cos() * r);
        pts.push(cy + a.sin() * r);
    }
    pts
}
