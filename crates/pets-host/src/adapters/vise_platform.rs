//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------
// platform::Host / platform::ViceHook (ViceHook draws, spawn and win32 windows)
// ---------------------------------------------------------------------------

impl platform::Host for K9Host {
    fn now_ms(&mut self) -> u64 {
        tick_count()
    }

    fn current_process_id(&mut self) -> u32 {
        // SAFETY: plain value query.
        unsafe { win::GetCurrentProcessId() }
    }

    fn game_window(&mut self) -> Hwnd {
        find_game_window()
    }

    fn foreground_window(&mut self) -> Hwnd {
        // SAFETY: plain value query.
        unsafe { win::GetForegroundWindow() }
    }

    fn is_window_visible(&mut self, h: Hwnd) -> bool {
        if h.is_null() {
            return false;
        }
        // SAFETY: `h` is a window handle; IsWindowVisible only reads it.
        unsafe { win::IsWindowVisible(h) != 0 }
    }

    fn window_process_id(&mut self, h: Hwnd) -> u32 {
        if h.is_null() {
            return 0;
        }
        let mut pid = 0u32;
        // SAFETY: `h` is a window handle and `pid` is a valid out pointer for the call.
        unsafe { win::GetWindowThreadProcessId(h, &mut pid) };
        pid
    }

    fn draw_rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgba: u32) {
        crate::draw::rect(x, y, w, h, rgba);
    }

    fn draw_poly(&mut self, xy: &[f32], rgba: u32) {
        crate::draw::poly(xy, rgba);
    }

    fn draw_text_font(
        &mut self,
        utf8: &str,
        x: f32,
        y: f32,
        size: f32,
        rgba: u32,
        align: i32,
        font: i32,
    ) {
        crate::draw::text(utf8, x, y, size, rgba, align, font);
    }

    fn spawn_ped(&mut self, model: u64, pos: Vector3, heading: f32) -> Option<Ped> {
        if self.spawn_ticket.is_some() {
            // A ticket is already in flight; the state machine polls it from `spawn_tick`.
            return None;
        }
        let args = [model, pack_vec3_xy(pos), pack_vec3_z(pos), heading.to_bits() as u64];
        let r = crate::vise_native(VISE_CREATE_PED, &args);
        if r.u64(0) == 0 || r.u64(1) == 0 {
            return None;
        }
        let ticket = r.u64(1);
        self.spawn_ticket = Some(PendingSpawn {
            ticket,
            model,
            pos,
            at: tick_count(),
        });
        log_line(&format!(
            "spawn: VISE::_CREATE_PED queued ticket={ticket} model=0x{model:016X} heading={heading:.2}"
        ));
        None
    }

    fn give_weapon(&mut self, ped: Ped, weapon: u32) -> bool {
        if self.weapon_hash == 0 {
            if let Some(h) = crate::host() {
                if let Some(resolve) = h.resolve_native_name {
                    let mut hash = 0u64;
                    // SAFETY: `GIVE_WEAPON_TO_PED_NAME` is a live NUL-free UTF-8 view and
                    // `hash` is a valid out pointer for the synchronous call.
                    let st = unsafe {
                        resolve(
                            h.ctx,
                            vise_str_view_t::from_bytes(GIVE_WEAPON_TO_PED_NAME),
                            &mut hash,
                        )
                    };
                    if st == pets_abi::VISE_OK && hash != 0 {
                        self.weapon_hash = hash;
                    }
                }
            }
        }
        if self.weapon_hash == 0 {
            return false;
        }
        crate::vise_native_bool(
            self.weapon_hash,
            &[ped.a, ped.b, weapon as u64, 250, 1],
        )
    }
}

