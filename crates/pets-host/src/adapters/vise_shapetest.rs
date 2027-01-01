//! VISE SHAPETEST / PATH / MISC / ENTITY / PED adapter for `clearance::ClearanceProbe`.
//!
//! Every native id comes from the build-time generated `pets_abi::natives` symbol table (no bare
//! hashes); game out-pointers use 16-byte aligned stack cells. All calls are made on the script
//! thread via `K9Host::raw_native`, never from `on_key` / `register_hud` callbacks.

use super::*;
use std::sync::OnceLock;

use pets_abi::natives::{
    ENTITY, MISC, PATH, PED, SHAPETEST,
};
use pets_core::api::legacy::clearance::{
    ClearanceProbe, ClearanceThresholds, ShapeHit, Vec3,
};
use pets_core::api::legacy::natives as core_natives;

/// 16-byte aligned out-pointer cell (`f32[4]` for a 3-component game vector).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub(crate) struct AlignedVec3Cell {
    pub(crate) cells: [f32; 4],
}

impl Default for AlignedVec3Cell {
    fn default() -> Self {
        Self { cells: [0.0; 4] }
    }
}

impl AlignedVec3Cell {
    pub(crate) fn vec3(&self) -> Vec3 {
        Vec3::make(self.cells[0], self.cells[1], self.cells[2])
    }
}

/// 16-byte aligned scalar out-pointer cell.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub(crate) struct AlignedScalarCell(pub(crate) u64);

/// 16-byte aligned `Entity` out-pointer cell (`a, b`).
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub(crate) struct AlignedEntityCell {
    pub(crate) a: u64,
    pub(crate) b: u64,
}

fn to_core(v: Vec3) -> pet::Vector3 {
    pet::Vector3::make(v.x, v.y, v.z)
}

fn from_core(v: pet::Vector3) -> Vec3 {
    Vec3::make(v.x, v.y, v.z)
}

fn to_entity(pair: (u64, u64)) -> pet::Entity {
    pet::Entity::new(pair.0, pair.1)
}

/// `START_SHAPE_TEST_CAPSULE(start, end, radius, flags, ignore, options)` — 9 native args.
pub(crate) fn capsule_args(
    from: Vec3,
    to: Vec3,
    radius: f32,
    flags: i32,
    ignore: (u64, u64),
    opts: i32,
) -> Vec<u64> {
    let mut c = Vec::with_capacity(9);
    core_natives::push_vec3(&mut c, to_core(from));
    core_natives::push_vec3(&mut c, to_core(to));
    core_natives::push_f32(&mut c, radius);
    core_natives::push_i32(&mut c, flags);
    core_natives::push_entity(&mut c, to_entity(ignore));
    core_natives::push_i32(&mut c, opts);
    c
}

/// `START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE(start, end, flags, ignore, options)` — 8 args.
pub(crate) fn los_probe_args(
    from: Vec3,
    to: Vec3,
    flags: i32,
    ignore: (u64, u64),
    opts: i32,
) -> Vec<u64> {
    let mut c = Vec::with_capacity(8);
    core_natives::push_vec3(&mut c, to_core(from));
    core_natives::push_vec3(&mut c, to_core(to));
    core_natives::push_i32(&mut c, flags);
    core_natives::push_entity(&mut c, to_entity(ignore));
    core_natives::push_i32(&mut c, opts);
    c
}

/// `GET_SHAPE_TEST_RESULT(handle, &hit, &endCoord, &normal, &entity, traceMaterial)` — 6 args.
pub(crate) fn shape_result_args(
    handle: i32,
    hit: &mut AlignedScalarCell,
    end_coord: &mut AlignedVec3Cell,
    normal: &mut AlignedVec3Cell,
    entity: &mut AlignedEntityCell,
    trace_material: bool,
) -> Vec<u64> {
    let mut c = Vec::with_capacity(6);
    core_natives::push_i32(&mut c, handle);
    core_natives::push_ptr(&mut c, ptr_of(hit));
    core_natives::push_ptr(&mut c, ptr_of(end_coord));
    core_natives::push_ptr(&mut c, ptr_of(normal));
    core_natives::push_ptr(&mut c, ptr_of(entity));
    core_natives::push_bool(&mut c, trace_material);
    c
}

/// `GET_MODEL_DIMENSIONS(model, &min, &max)` — 3 args.
pub(crate) fn model_dims_args(
    model: u64,
    min: &mut AlignedVec3Cell,
    max: &mut AlignedVec3Cell,
) -> Vec<u64> {
    let mut c = Vec::with_capacity(3);
    c.push(model);
    core_natives::push_ptr(&mut c, ptr_of(min));
    core_natives::push_ptr(&mut c, ptr_of(max));
    c
}

/// Configured capsule/ground thresholds: `config/clearance.json` override, embedded fallback.
fn thresholds() -> &'static ClearanceThresholds {
    static THRESHOLDS: OnceLock<ClearanceThresholds> = OnceLock::new();
    THRESHOLDS.get_or_init(|| {
        let mut dirs = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.to_path_buf());
                if let Some(parent) = dir.parent() {
                    dirs.push(parent.to_path_buf());
                }
            }
        }
        dirs.push(std::env::current_dir().unwrap_or_default());
        for dir in dirs {
            if let Ok(text) = std::fs::read_to_string(dir.join("config").join("clearance.json")) {
                if let Some(cfg) = ClearanceThresholds::load(&text) {
                    crate::log_line(&cfg.log_line());
                    return cfg;
                }
            }
        }
        let cfg = ClearanceThresholds::embedded();
        crate::log_line(&format!("k9: clearance: config fallback embedded flags={}", cfg.shape_flags));
        cfg
    })
}

impl ClearanceProbe for K9Host {
    fn has_collision_loaded(&mut self, at: Vec3) -> bool {
        let cfg = thresholds();
        let mut c = Vec::with_capacity(2);
        core_natives::push_vec3(&mut c, to_core(at));
        core_natives::push_f32(&mut c, cfg.radius_max);
        let r = self.raw_native(ENTITY::HAS_COLLISION_LOADED_AROUND_POSITION, &c);
        (r.u64(0) & 0xFF) != 0
    }

    fn get_safe_coord_for_ped(&mut self, at: Vec3, flags: i32) -> Option<Vec3> {
        let (ok, pos) = natives::Host::get_safe_coord_for_ped(self, to_core(at), true, flags);
        if ok { Some(from_core(pos)) } else { None }
    }

    fn get_ground_z_and_normal(&mut self, at: Vec3) -> Option<(f32, Vec3)> {
        let (ok, gz, normal) = natives::Host::get_ground_z_and_normal(self, to_core(at));
        if ok { Some((gz, from_core(normal))) } else { None }
    }

    fn get_approx_floor(&mut self, at: Vec3) -> Option<f32> {
        let mut c = Vec::with_capacity(1);
        core_natives::push_vec3(&mut c, to_core(at));
        let r = self.raw_native(PATH::GET_APPROX_FLOOR_FOR_POINT, &c);
        let z = f32::from_bits(r.u64(0) as u32);
        if z.is_finite() { Some(z) } else { None }
    }

    fn has_entity_clear_los(&mut self, entity: (u64, u64), to: Vec3) -> bool {
        let mut c = Vec::with_capacity(2);
        core_natives::push_entity(&mut c, to_entity(entity));
        core_natives::push_vec3(&mut c, to_core(to));
        let r = self.raw_native(ENTITY::HAS_ENTITY_CLEAR_LOS_TO_COORD, &c);
        (r.u64(0) & 0xFF) != 0
    }

    fn get_model_dimensions(&mut self, model: u64) -> Option<(Vec3, Vec3)> {
        let mut min = AlignedVec3Cell::default();
        let mut max = AlignedVec3Cell::default();
        let c = model_dims_args(model, &mut min, &mut max);
        let _ = self.raw_native(MISC::GET_MODEL_DIMENSIONS, &c);
        let (a, b) = (min.vec3(), max.vec3());
        let finite = [a.x, a.y, a.z, b.x, b.y, b.z].iter().all(|v| v.is_finite());
        if finite && (b.x > a.x || b.y > a.y || b.z > a.z) {
            Some((a, b))
        } else {
            None
        }
    }

    fn start_shape_test_capsule(
        &mut self,
        from: Vec3,
        to: Vec3,
        radius: f32,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32 {
        let c = capsule_args(from, to, radius, flags, ignore, opts);
        self.raw_native(SHAPETEST::START_SHAPE_TEST_CAPSULE, &c).i32(0)
    }

    fn start_expensive_los(
        &mut self,
        from: Vec3,
        to: Vec3,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32 {
        let c = los_probe_args(from, to, flags, ignore, opts);
        self.raw_native(
            SHAPETEST::START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE,
            &c,
        ).i32(0)
    }

    fn get_shape_test_result(&mut self, handle: i32) -> Option<ShapeHit> {
        let mut hit = AlignedScalarCell::default();
        let mut end_coord = AlignedVec3Cell::default();
        let mut normal = AlignedVec3Cell::default();
        let mut entity = AlignedEntityCell::default();
        let c = shape_result_args(handle, &mut hit, &mut end_coord, &mut normal, &mut entity, true);
        let r = self.raw_native(SHAPETEST::GET_SHAPE_TEST_RESULT, &c);
        if r.u64(0) == 0 && hit.0 == 0 && end_coord.vec3() == Vec3::default() {
            return None;
        }
        Some(ShapeHit {
            hit: (hit.0 & 0xFF) != 0,
            end_coord: end_coord.vec3(),
            normal: normal.vec3(),
            entity: (entity.a, entity.b),
        })
    }

    fn set_coords_no_offset(&mut self, entity: (u64, u64), pos: Vec3) {
        core_natives::set_coords_no_offset(self, to_entity(entity), to_core(pos));
    }

    fn place_entity_on_ground(&mut self, entity: (u64, u64)) {
        let mut c = Vec::with_capacity(2);
        core_natives::push_entity(&mut c, to_entity(entity));
        core_natives::push_bool(&mut c, true);
        let _ = self.raw_native(ENTITY::PLACE_ENTITY_ON_GROUND_PROPERLY, &c);
    }

    fn set_ped_collision_avoidance_radius(&mut self, ped: (u64, u64), radius: f32) {
        let mut c = Vec::with_capacity(2);
        core_natives::push_entity(&mut c, to_entity(ped));
        core_natives::push_f32(&mut c, radius);
        let _ = self.raw_native(PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS, &c);
    }

    fn offset_from(&mut self, entity: (u64, u64), offset: Vec3) -> Vec3 {
        from_core(core_natives::offset_from(self, to_entity(entity), to_core(offset)))
    }

    fn coords(&mut self, entity: (u64, u64)) -> Vec3 {
        from_core(core_natives::coords(self, to_entity(entity)))
    }
}

/// Clearance-gated landing for vehicle exit, bag drop and dismount.
/// Emits every `k9: clearance:` criterion line through the core logger.
pub fn evaluate_landing(
    host: &mut K9Host,
    species: &str,
    target_interior: i32,
    pet: (u64, u64),
    model: u64,
    target: Vec3,
) -> bool {
    let cfg = thresholds();
    let caps = pets_core::state::active_capabilities();
    let pet_pos = ClearanceProbe::coords(host, pet);
    let mut logs = Vec::new();
    let ok = pets_core::api::legacy::clearance::finalize_landing(
        host, &caps, species, target_interior, pet, pet_pos, model, target, cfg, &mut logs,
    );
    pets_core::api::legacy::clearance::emit_logs(&logs);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_out_cells_are_16_byte_aligned_and_16_bytes() {
        assert_eq!(std::mem::align_of::<AlignedVec3Cell>(), 16);
        assert_eq!(std::mem::size_of::<AlignedVec3Cell>(), 16);
        assert_eq!(std::mem::align_of::<AlignedScalarCell>(), 16);
        assert_eq!(std::mem::size_of::<AlignedScalarCell>(), 16);
        assert_eq!(std::mem::align_of::<AlignedEntityCell>(), 16);
        assert_eq!(std::mem::size_of::<AlignedEntityCell>(), 16);
    }

    #[test]
    fn capsule_and_los_and_result_packing_matches_design_slots() {
        let from = Vec3::make(1.0, 2.0, 3.0);
        let to = Vec3::make(4.0, 5.0, 6.0);
        let cap = capsule_args(from, to, 0.35, 15, (10, 20), 0);
        assert_eq!(cap.len(), 9);
        assert_eq!(cap[0], 1.0_f32.to_bits() as u64 | ((2.0_f32.to_bits() as u64) << 32));
        assert_eq!(cap[1], 3.0_f32.to_bits() as u64);
        assert_eq!(cap[2], 4.0_f32.to_bits() as u64 | ((5.0_f32.to_bits() as u64) << 32));
        assert_eq!(cap[3], 6.0_f32.to_bits() as u64);
        assert_eq!(cap[4], 0.35_f32.to_bits() as u64);
        assert_eq!(cap[5], 15);
        assert_eq!(&cap[6..8], &[10, 20]);
        assert_eq!(cap[8], 0);

        let los = los_probe_args(from, to, 15, (10, 20), 0);
        assert_eq!(los.len(), 8);
        assert_eq!(los[4], 15);
        assert_eq!(&los[5..7], &[10, 20]);
        assert_eq!(los[7], 0);

        let mut hit = AlignedScalarCell::default();
        let mut end = AlignedVec3Cell::default();
        let mut normal = AlignedVec3Cell::default();
        let mut ent = AlignedEntityCell::default();
        let res = shape_result_args(7, &mut hit, &mut end, &mut normal, &mut ent, true);
        assert_eq!(res.len(), 6);
        assert_eq!(res[0], 7);
        assert_eq!(res[1], ptr_of(&mut hit) as u64);
        assert_eq!(res[2], ptr_of(&mut end) as u64);
        assert_eq!(res[3], ptr_of(&mut normal) as u64);
        assert_eq!(res[4], ptr_of(&mut ent) as u64);
        assert_eq!(res[5], 1);
    }

    #[test]
    fn model_dims_args_pack_model_and_two_aligned_pointers() {
        let mut min = AlignedVec3Cell::default();
        let mut max = AlignedVec3Cell::default();
        let c = model_dims_args(42, &mut min, &mut max);
        assert_eq!(c.len(), 3);
        assert_eq!(c[0], 42);
        assert_eq!(c[1], ptr_of(&mut min) as u64);
        assert_eq!(c[2], ptr_of(&mut max) as u64);
        min.cells = [-0.5, -0.7, 0.0, 0.0];
        assert_eq!(min.vec3(), Vec3::make(-0.5, -0.7, 0.0));
    }

    #[test]
    fn named_native_symbols_are_nonzero_and_distinct() {
        let ids = [
            SHAPETEST::START_SHAPE_TEST_CAPSULE,
            SHAPETEST::GET_SHAPE_TEST_RESULT,
            SHAPETEST::START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE,
            MISC::GET_MODEL_DIMENSIONS,
            ENTITY::HAS_COLLISION_LOADED_AROUND_POSITION,
            MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
            PATH::GET_SAFE_COORD_FOR_PED,
            PATH::GET_APPROX_FLOOR_FOR_POINT,
            ENTITY::HAS_ENTITY_CLEAR_LOS_TO_COORD,
            ENTITY::PLACE_ENTITY_ON_GROUND_PROPERLY,
            PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS,
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET,
        ];
        assert_eq!(ids.len(), 12);
        assert_eq!(ids.iter().filter(|&&i| i == 0).count(), 0);
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
    }

    #[test]
    fn clearance_thresholds_come_from_config_with_embedded_fallback() {
        let cfg = thresholds();
        assert!(cfg.radius_min > 0.0 && cfg.shape_flags > 0);
        assert_eq!(cfg, thresholds());
        assert!(ClearanceThresholds::load("{}").is_none());
    }
}
