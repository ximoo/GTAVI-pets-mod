//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------

/// Tracks the last colour modifier applied to the live blip so changes can remove the old one.
#[derive(Default)]
pub(crate) struct LivePetBlipOps {
    pub(crate) last_colour: u32,
}

impl pet_blip::PetBlipOps for LivePetBlipOps {
    fn available(&mut self) -> bool {
        crate::has_cap(crate::CAP_NATIVES)
    }

    fn add(&mut self, pos: Vector3, style: u32) -> i32 {
        let args = [style as u64, pack_vec3_xy(pos), pack_vec3_z(pos)];
        let r = crate::vise_native(BLIP_ADD_FOR_COORDS, &args);
        let id = r.i32(0);
        if id != 0 {
            self.last_colour = 0;
        }
        id
    }

    fn move_marker(&mut self, id: i32, pos: Vector3) -> bool {
        let args = [id as u32 as u64, pack_vec3_xy(pos), pack_vec3_z(pos)];
        crate::vise_native_bool(SET_BLIP_COORDS, &args)
    }

    fn remove(&mut self, id: i32) -> bool {
        if id == 0 {
            return false;
        }
        let mut cell = AlignedCell(id as u32 as u64);
        // SAFETY: `cell.0` is a 16-byte aligned stack u64 cell that outlives the call.
        let ok = crate::vise_native_bool(
            REMOVE_BLIP,
            &[(&mut cell.0 as *mut u64) as usize as u64],
        );
        if ok {
            self.last_colour = 0;
        }
        ok
    }

    fn colour_available(&mut self) -> bool {
        crate::has_cap(crate::CAP_NATIVES)
    }

    fn colour(&mut self, id: i32, colour: u32) -> bool {
        if self.last_colour == colour {
            return true;
        }
        if self.last_colour != 0 {
            let args = [id as u32 as u64, self.last_colour as u64];
            if !crate::vise_native_bool(BLIP_REMOVE_MODIFIER, &args) {
                return false;
            }
        }
        if colour != 0 {
            let args = [id as u32 as u64, colour as u64];
            if !crate::vise_native_bool(BLIP_ADD_MODIFIER, &args) {
                if self.last_colour != 0 {
                    let prev = [id as u32 as u64, self.last_colour as u64];
                    let _ = crate::vise_native_bool(BLIP_ADD_MODIFIER, &prev);
                }
                return false;
            }
        }
        self.last_colour = colour;
        true
    }

    fn log(&mut self, line: &str) {
        log_line(&format!("k9: {line}"));
    }
}

// ---------------------------------------------------------------------------
// whistle::WhistlePlatform (PlaySoundW on its own thread, as whistle.cpp)
