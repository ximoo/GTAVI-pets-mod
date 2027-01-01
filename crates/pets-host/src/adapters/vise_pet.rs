//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------

impl natives::Host for K9Host {
    fn native_init(&mut self, id: u64) {
        self.nat_id = id;
        self.nat_buf.clear();
    }

    fn native_push64(&mut self, cell: u64) {
        self.nat_buf.push(cell);
    }

    fn native_call(&mut self) -> NativeRet {
        let id = self.nat_id;
        let args = mem::take(&mut self.nat_buf);
        let r = self.raw_native(id, &args);
        [r.u64(0), r.u64(1)]
    }

    fn native_exists(&mut self, id: u64) -> bool {
        crate::native_exists(id)
    }

    fn native_last_fault(&mut self) -> u32 {
        0
    }

    fn delete_entity_handle(&mut self, e: &mut Entity) {
        if !e.valid() {
            return;
        }
        let mut handle = *e;
        let _ = self.raw_native(natives::DELETE_ENTITY, &[ptr_of(&mut handle) as u64]);
        *e = Entity::default();
    }

    fn remove_blip(&mut self, blip: &mut i32) {
        if *blip == 0 {
            return;
        }
        let mut b = *blip;
        let _ = self.raw_native(natives::REMOVE_BLIP, &[ptr_of(&mut b) as u64]);
        *blip = 0;
    }

    fn delete_scenario_point_handle(&mut self, point: &mut Entity) {
        let mut p = *point;
        let _ = self.raw_native(natives::DELETE_SCENARIO_POINT, &[ptr_of(&mut p) as u64]);
        *point = Entity::default();
    }

    fn task_grapple_block(&mut self, block: &mut [u8; K_GRAPPLE_BLOCK]) -> bool {
        let _ = self.raw_native(natives::TASK_GRAPPLE, &[block.as_mut_ptr() as u64]);
        true
    }

    fn get_ground_z_and_normal(&mut self, pos: Vector3) -> (bool, f32, Vector3) {
        let mut gz = pos.z;
        let mut normal = Vector3::default();
        let mut cells = Vec::new();
        natives::push_vec3(&mut cells, pos);
        natives::push_ptr(&mut cells, ptr_of(&mut gz));
        natives::push_ptr(&mut cells, ptr_of(&mut normal));
        let r = self.raw_native(natives::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &cells);
        if (r.u64(0) & 0xFF) != 0 {
            (true, gz, normal)
        } else {
            (false, 0.0, Vector3::default())
        }
    }

    fn get_safe_coord_for_ped(&mut self, coords: Vector3, on_ground: bool, flags: i32) -> (bool, Vector3) {
        let mut pos = coords;
        let mut cells = Vec::new();
        natives::push_vec3(&mut cells, coords);
        natives::push_bool(&mut cells, on_ground);
        natives::push_ptr(&mut cells, ptr_of(&mut pos));
        natives::push_i32(&mut cells, flags);
        let r = self.raw_native(natives::GET_SAFE_COORD_FOR_PED, &cells);
        if (r.u64(0) & 0xFF) != 0 {
            (true, pos)
        } else {
            (false, Vector3::default())
        }
    }

    fn get_entity_player_is_free_aiming_at(&mut self, player: i32) -> (bool, Entity) {
        let mut out = Entity::default();
        let mut cells = Vec::new();
        natives::push_i32(&mut cells, player);
        natives::push_ptr(&mut cells, ptr_of(&mut out));
        let r = self.raw_native(natives::GET_ENTITY_PLAYER_IS_FREE_AIMING_AT, &cells);
        let ok = (r.u64(0) & 0xFF) != 0 && out.valid();
        (ok, out)
    }

    fn get_player_target_entity(&mut self, player: i32) -> (bool, Entity) {
        let mut out = Entity::default();
        let mut cells = Vec::new();
        natives::push_i32(&mut cells, player);
        natives::push_ptr(&mut cells, ptr_of(&mut out));
        let r = self.raw_native(natives::GET_PLAYER_TARGET_ENTITY, &cells);
        let ok = (r.u64(0) & 0xFF) != 0 && out.valid();
        (ok, out)
    }

    fn get_screen_coord_from_world_coord(&mut self, at: Vector3) -> (bool, f32, f32) {
        let mut sx = 0u64;
        let mut sy = 0u64;
        let mut cells = Vec::new();
        natives::push_vec3(&mut cells, at);
        natives::push_ptr(&mut cells, ptr_of(&mut sx));
        natives::push_ptr(&mut cells, ptr_of(&mut sy));
        let r = self.raw_native(natives::GET_SCREEN_COORD_FROM_WORLD_COORD, &cells);
        if (r.u64(0) & 0xFF) == 0 {
            return (false, 0.0, 0.0);
        }
        (true, f32::from_bits(sx as u32), f32::from_bits(sy as u32))
    }

    fn get_ped_nearby_peds(&mut self, p: Ped) -> Option<Vec<u8>> {
        let mut list = 0u64;
        let mut cells = Vec::new();
        natives::push_entity(&mut cells, p);
        natives::push_ptr(&mut cells, ptr_of(&mut list));
        natives::push_i32(&mut cells, -1);
        let _ = self.raw_native(natives::GET_PED_NEARBY_PEDS, &cells);
        if list == 0 {
            return None;
        }
        let base = list as usize as *const u8;
        // SAFETY: `list` is the game's list object, read before any further native call. The
        // header fields sit at fixed offsets (cp_natives.h) and are read unaligned; the entry
        // bytes are copied only when the header describes the known 16-byte layout.
        unsafe {
            let count = (base.add(0x08) as *const u32).read_unaligned();
            let capacity = (base.add(0x0c) as *const u32).read_unaligned();
            let stride = (base.add(0x10) as *const u32).read_unaligned();
            let plausible = stride == natives::K_NEARBY_ENTRY_SIZE
                && count <= capacity
                && capacity <= natives::K_NEARBY_MAX_CAPACITY;
            let need = if plausible {
                0x28usize + count as usize * stride as usize
            } else {
                0x28
            };
            Some(std::slice::from_raw_parts(base, need).to_vec())
        }
    }

    fn get_closest_ped(&mut self, pos: Vector3, radius: f32) -> (bool, Ped) {
        let mut out = Ped::default();
        let mut cells = Vec::new();
        natives::push_vec3(&mut cells, pos);
        natives::push_f32(&mut cells, radius);
        natives::push_bool(&mut cells, true);
        natives::push_bool(&mut cells, true);
        natives::push_ptr(&mut cells, ptr_of(&mut out));
        natives::push_i32(&mut cells, 0);
        natives::push_i32(&mut cells, 0);
        natives::push_i32(&mut cells, 0);
        natives::push_i32(&mut cells, 0);
        let r = self.raw_native(natives::GET_CLOSEST_PED, &cells);
        let ok = (r.u64(0) & 0xFF) != 0 && out.valid();
        (ok, out)
    }
}

// ---------------------------------------------------------------------------
// pet::Host (the companion state machine)
