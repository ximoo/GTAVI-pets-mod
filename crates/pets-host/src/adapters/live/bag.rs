//! Live host for §5.2 拿包. See `super` for the shared seam.
//!
//! Key edge (`CarryBag`, default key `Y`): when the pet is not carrying, capability gate
//! (`can_carry_bag`) → resolve `pickup.allowed_models` to hashes (`MISC::GET_HASH_KEY`) →
//! `OBJECT::GET_CLOSEST_OBJECT_OF_TYPE` per model within `pickup.max_distance_cm` → verify model,
//! distance and liveness → `BagState::begin_pickup` → resolve `attach.default_bone` to a bone
//! index at runtime (`ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME`) → `ENTITY::ATTACH_ENTITY_TO_ENTITY`
//! (nativedb args=14) → `interact: bag attached bone=<bone>`. Pressing again while carrying runs
//! the shared `clearance` landing gate and `ENTITY::DETACH_ENTITY` (args=4). No player inventory
//! write endpoint exists here (`INVENTORY::_INVENTORY_TRANSFER_ITEM` is never referenced).

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_bag::{attach_entity_cells, detach_entity_cells, NativeInvoke};
use pets_abi::natives::{ENTITY, MISC, OBJECT, PATH, PED, SHAPETEST};
use pets_abi::VISE_OK;
use pets_core::api::legacy::bag::{self, BagCandidate, BagConfig, BagState, DropSite, Phase};
use pets_core::api::legacy::capability::{self, Action};
use pets_core::api::legacy::clearance::{
    self, ClearanceProbe, ClearanceThresholds, ShapeHit, Vec3, CM_PER_M,
};
use pets_native::NativeResult;
use std::ffi::CString;

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct OutScalar(u64);

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct OutVec3([f32; 4]);

#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
struct OutEntity {
    a: u64,
    b: u64,
}

fn ptr_of<T>(cell: &mut T) -> u64 {
    (cell as *mut T) as usize as u64
}

fn push_vec3(c: &mut Vec<u64>, x: f32, y: f32, z: f32) {
    c.push(x.to_bits() as u64 | ((y.to_bits() as u64) << 32));
    c.push(z.to_bits() as u64);
}

fn decode_xy(cell0: u64, cell1: u64) -> (f32, f32, f32) {
    (
        f32::from_bits(cell0 as u32),
        f32::from_bits((cell0 >> 32) as u32),
        f32::from_bits(cell1 as u32),
    )
}

/// `clearance::ClearanceProbe` backed by the injected native invoker (all calls are corrected to
/// the 1.0.2.1 nativedb `args`). Used for the bag drop landing gate only.
struct LiveBagProbe {
    invoke: NativeInvoke,
}

impl ClearanceProbe for LiveBagProbe {
    fn has_collision_loaded(&mut self, at: Vec3) -> bool {
        // args=2: vector3(2)
        let mut c = Vec::with_capacity(2);
        push_vec3(&mut c, at.x, at.y, at.z);
        (self.invoke)(ENTITY::HAS_COLLISION_LOADED_AROUND_POSITION, &c)
            .map(|r| r.bool(0))
            .unwrap_or(false)
    }

    fn get_safe_coord_for_ped(&mut self, at: Vec3, flags: i32) -> Option<Vec3> {
        // args=5: vector3(2), bool onGround(1), out Vector3 ptr(1), int flags(1)
        let mut out = OutVec3::default();
        let mut c = Vec::with_capacity(5);
        push_vec3(&mut c, at.x, at.y, at.z);
        c.push(1);
        c.push(ptr_of(&mut out));
        c.push(flags as u32 as u64);
        let r = (self.invoke)(PATH::GET_SAFE_COORD_FOR_PED, &c)?;
        if !r.bool(0) {
            return None;
        }
        let v = Vec3::make(out.0[0], out.0[1], out.0[2]);
        (v.x.is_finite() && v.y.is_finite() && v.z.is_finite()).then_some(v)
    }

    fn get_ground_z_and_normal(&mut self, at: Vec3) -> Option<(f32, Vec3)> {
        // args=4: vector3(2), out float ptr(1), out Vector3 ptr(1)
        let mut gz = OutScalar::default();
        let mut normal = OutVec3::default();
        let mut c = Vec::with_capacity(4);
        push_vec3(&mut c, at.x, at.y, at.z);
        c.push(ptr_of(&mut gz));
        c.push(ptr_of(&mut normal));
        let r = (self.invoke)(MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &c)?;
        if !r.bool(0) {
            return None;
        }
        let z = f32::from_bits(gz.0 as u32);
        let n = Vec3::make(normal.0[0], normal.0[1], normal.0[2]);
        (z.is_finite() && n.x.is_finite() && n.y.is_finite() && n.z.is_finite())
            .then_some((z, n))
    }

    fn get_approx_floor(&mut self, at: Vec3) -> Option<f32> {
        // args=2: float x(1), float y(1)
        let c = vec![at.x.to_bits() as u64, at.y.to_bits() as u64];
        let r = (self.invoke)(PATH::GET_APPROX_FLOOR_FOR_POINT, &c)?;
        let z = r.f32(0);
        z.is_finite().then_some(z)
    }

    fn has_entity_clear_los(&mut self, entity: (u64, u64), to: Vec3) -> bool {
        // args=6: entity(2), vector3(2), bool(1), bool(1)
        let mut c = Vec::with_capacity(6);
        c.push(entity.0);
        c.push(entity.1);
        push_vec3(&mut c, to.x, to.y, to.z);
        c.push(1);
        c.push(1);
        (self.invoke)(ENTITY::HAS_ENTITY_CLEAR_LOS_TO_COORD, &c)
            .map(|r| r.bool(0))
            .unwrap_or(false)
    }

    fn get_model_dimensions(&mut self, model: u64) -> Option<(Vec3, Vec3)> {
        // args=3: uint model(1), out Vector3 ptr(1), out Vector3 ptr(1)
        let mut min = OutVec3::default();
        let mut max = OutVec3::default();
        let c = vec![model, ptr_of(&mut min), ptr_of(&mut max)];
        (self.invoke)(MISC::GET_MODEL_DIMENSIONS, &c)?;
        let a = Vec3::make(min.0[0], min.0[1], min.0[2]);
        let b = Vec3::make(max.0[0], max.0[1], max.0[2]);
        let finite = [a.x, a.y, a.z, b.x, b.y, b.z].iter().all(|v| v.is_finite());
        (finite && (b.x > a.x || b.y > a.y || b.z > a.z)).then_some((a, b))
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
        // args=9: vector3(2), vector3(2), float(1), int(1), entity(2), int(1)
        let mut c = Vec::with_capacity(9);
        push_vec3(&mut c, from.x, from.y, from.z);
        push_vec3(&mut c, to.x, to.y, to.z);
        c.push(radius.to_bits() as u64);
        c.push(flags as u32 as u64);
        c.push(ignore.0);
        c.push(ignore.1);
        c.push(opts as u32 as u64);
        (self.invoke)(SHAPETEST::START_SHAPE_TEST_CAPSULE, &c)
            .map(|r| r.i32(0))
            .unwrap_or(0)
    }

    fn get_shape_test_result(&mut self, handle: i32) -> Option<ShapeHit> {
        // args=6: int handle(1), out bool ptr(1), out Vector3 ptr(1), out Vector3 ptr(1),
        // out Entity ptr(1), bool traceMaterial(1)
        let mut hit = OutScalar::default();
        let mut end = OutVec3::default();
        let mut normal = OutVec3::default();
        let mut ent = OutEntity::default();
        let mut c = Vec::with_capacity(6);
        c.push(handle as u32 as u64);
        c.push(ptr_of(&mut hit));
        c.push(ptr_of(&mut end));
        c.push(ptr_of(&mut normal));
        c.push(ptr_of(&mut ent));
        c.push(1);
        let r = (self.invoke)(SHAPETEST::GET_SHAPE_TEST_RESULT, &c)?;
        let is_hit = (hit.0 & 0xFF) != 0;
        if r.u64(0) == 0 && !is_hit {
            return None;
        }
        Some(ShapeHit {
            hit: is_hit,
            end_coord: Vec3::make(end.0[0], end.0[1], end.0[2]),
            normal: Vec3::make(normal.0[0], normal.0[1], normal.0[2]),
            entity: (ent.a, ent.b),
        })
    }

    fn start_expensive_los(
        &mut self,
        from: Vec3,
        to: Vec3,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32 {
        // args=8: vector3(2), vector3(2), int(1), entity(2), int(1)
        let mut c = Vec::with_capacity(8);
        push_vec3(&mut c, from.x, from.y, from.z);
        push_vec3(&mut c, to.x, to.y, to.z);
        c.push(flags as u32 as u64);
        c.push(ignore.0);
        c.push(ignore.1);
        c.push(opts as u32 as u64);
        (self.invoke)(SHAPETEST::START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE, &c)
            .map(|r| r.i32(0))
            .unwrap_or(0)
    }

    fn set_coords_no_offset(&mut self, entity: (u64, u64), pos: Vec3) {
        // args=8: entity(2), vector3(2), bool(1), bool(1), bool(1), float(1)
        let mut c = Vec::with_capacity(8);
        c.push(entity.0);
        c.push(entity.1);
        push_vec3(&mut c, pos.x, pos.y, pos.z);
        c.push(0);
        c.push(0);
        c.push(0);
        c.push(0.0_f32.to_bits() as u64);
        let _ = (self.invoke)(ENTITY::SET_ENTITY_COORDS_NO_OFFSET, &c);
    }

    fn place_entity_on_ground(&mut self, entity: (u64, u64)) {
        // args=3: entity(2), bool(1)
        let _ = (self.invoke)(ENTITY::PLACE_ENTITY_ON_GROUND_PROPERLY, &[entity.0, entity.1, 1]);
    }

    fn set_ped_collision_avoidance_radius(&mut self, entity: (u64, u64), radius: f32) {
        // args=3: entity(2), float radius(1). The 1.0.2.1 nativedb entry is the unnamed
        // `_0x5024FE6DF99FBFD5` (namespace PED, ret=null, params [entity, float]); the
        // generated `PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS` constant carries that hash.
        let c = vec![entity.0, entity.1, radius.to_bits() as u64];
        let _ = (self.invoke)(PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS, &c);
    }

    fn offset_from(&mut self, entity: (u64, u64), offset: Vec3) -> Vec3 {
        // args=4: entity(2), vector3(2); ret=vector3
        let mut c = Vec::with_capacity(4);
        c.push(entity.0);
        c.push(entity.1);
        push_vec3(&mut c, offset.x, offset.y, offset.z);
        (self.invoke)(ENTITY::GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, &c)
            .map(|r| {
                let v = r.vec3();
                Vec3::make(v.0, v.1, v.2)
            })
            .unwrap_or_default()
    }

    fn coords(&mut self, entity: (u64, u64)) -> Vec3 {
        // args=3: entity(2), bool(1); ret=vector3
        let c = vec![entity.0, entity.1, 1];
        (self.invoke)(ENTITY::GET_ENTITY_COORDS, &c)
            .map(|r| {
                let v = r.vec3();
                Vec3::make(v.0, v.1, v.2)
            })
            .unwrap_or_default()
    }
}

/// Live controller for §5.2 拿包.
pub struct BagLive {
    cfg: BagConfig,
    state: BagState,
    invoke: NativeInvoke,
    model_hashes: Vec<(String, u64)>,
    pending_release: Option<(u64, u64)>,
}

impl BagLive {
    pub fn new() -> Self {
        Self::with_config(BagConfig::embedded(), production_invoke)
    }

    fn with_config(cfg: BagConfig, invoke: NativeInvoke) -> Self {
        let state = BagState::new(cfg.clone());
        Self { cfg, state, invoke, model_hashes: Vec::new(), pending_release: None }
    }

    /// Resolve every configured `pickup.allowed_models` name through `MISC::GET_HASH_KEY`
    /// (args=1: char* pointer) once and cache the non-zero hashes.
    fn resolve_models(&mut self) -> Vec<(String, u64)> {
        if self.model_hashes.is_empty() {
            for name in self.cfg.allowed_models.clone() {
                let Ok(c) = CString::new(name.as_str()) else { continue; };
                let ptr = c.as_ptr() as usize as u64;
                let hash = (self.invoke)(MISC::GET_HASH_KEY, &[ptr])
                    .map(|r| r.u64(0))
                    .unwrap_or(0);
                if hash != 0 {
                    self.model_hashes.push((name, hash));
                }
            }
        }
        self.model_hashes.clone()
    }

    fn coords(&self, ent: (u64, u64)) -> Option<(f32, f32, f32)> {
        let r = (self.invoke)(ENTITY::GET_ENTITY_COORDS, &[ent.0, ent.1, 1])?;
        let (x, y, z) = decode_xy(r.u64(0), r.u64(1));
        (x.is_finite() && y.is_finite() && z.is_finite()).then_some((x, y, z))
    }

    /// Runtime bone resolution `bone name -> bone index` via `GET_ENTITY_BONE_INDEX_BY_NAME`
    /// (args=3: entity(2), char* name(1); ret=int).
    fn bone_index(&self, pet: (u64, u64), bone_name: &str) -> Option<i32> {
        let c = CString::new(bone_name).ok()?;
        let ptr = c.as_ptr() as usize as u64;
        let r = (self.invoke)(ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME, &[pet.0, pet.1, ptr])?;
        let idx = r.i32(0);
        (idx > 0).then_some(idx)
    }

    fn pickup(&mut self, ctx: &LiveCtx<'_>, pet: (u64, u64)) -> Vec<String> {
        let cap = capability::allow(ctx.caps, &ctx.species, Action::CarryBag);
        if !cap.allowed {
            let log = clearance::capability_log(&cap, &ctx.species, Action::CarryBag);
            let reason = cap.reason;
            let _ = self.state.fail(reason);
            return vec![log, format!("interact: bag fail uid={} reason={}", ctx.uid, reason)];
        }
        let models = self.resolve_models();
        let Some(pet_pos) = self.coords(pet) else {
            let _ = self.state.fail("no_bag");
            return vec![format!("interact: bag fail uid={} reason=no_bag", ctx.uid)];
        };
        let radius_m = self.cfg.max_pickup_distance_cm as f32 / CM_PER_M;
        let mut candidates = Vec::new();
        for (name, hash) in models {
            // args=7: vector3 pos(2), float radius(1), uint model(1), 3 bools(3); ret=entity
            let mut cells = Vec::with_capacity(7);
            push_vec3(&mut cells, pet_pos.0, pet_pos.1, pet_pos.2);
            cells.push(radius_m.to_bits() as u64);
            cells.push(hash);
            cells.extend_from_slice(&[0, 0, 0]);
            let Some(r) = (self.invoke)(OBJECT::GET_CLOSEST_OBJECT_OF_TYPE, &cells) else {
                continue;
            };
            let e = r.entity();
            let ent = (e.a, e.b);
            if ent == (0, 0) {
                continue;
            }
            // args=2: entity(2); ret=uint model
            let model = (self.invoke)(ENTITY::GET_ENTITY_MODEL, &[ent.0, ent.1])
                .map(|r| r.u64(0))
                .unwrap_or(0);
            if model != hash {
                continue;
            }
            let Some(obj_pos) = self.coords(ent) else { continue };
            let dx = obj_pos.0 - pet_pos.0;
            let dy = obj_pos.1 - pet_pos.1;
            let dz = obj_pos.2 - pet_pos.2;
            let distance_cm = (dx * dx + dy * dy + dz * dz).sqrt() * CM_PER_M;
            if !distance_cm.is_finite() || distance_cm < 0.0
                || distance_cm > self.cfg.max_pickup_distance_cm as f32
            {
                continue;
            }
            let alive = if self.cfg.require_alive {
                // args=2: entity(2); ret=bool dead
                (self.invoke)(ENTITY::IS_ENTITY_DEAD, &[ent.0, ent.1])
                    .map(|r| !r.bool(0))
                    .unwrap_or(false)
            } else {
                true
            };
            candidates.push(BagCandidate {
                ent,
                model: hash,
                model_name: name,
                distance_cm,
                alive,
            });
        }
        if candidates.is_empty() {
            let _ = self.state.fail("no_bag");
            return vec![format!("interact: bag fail uid={} reason=no_bag", ctx.uid)];
        }
        let step = self.state.begin_pickup(ctx.caps, &ctx.species, &candidates, 0);
        if step.phase != Phase::Pickup {
            let reason = step.reason;
            return vec![format!("interact: bag fail uid={} reason={}", ctx.uid, reason)];
        }
        let mut out: Vec<String> = step
            .logs
            .iter()
            .filter(|l| l.starts_with("interact: "))
            .cloned()
            .collect();
        let bone_name = self.cfg.default_bone.clone();
        let Some(idx) = self.bone_index(pet, &bone_name) else {
            let _ = self.state.fail("unknown_bone");
            out.push(format!("interact: bag fail uid={} reason=unknown_bone", ctx.uid));
            return out;
        };
        let bag_ent = self.state.carried.unwrap_or((0, 0));
        let cells = attach_entity_cells(bag_ent, pet, idx as u64, &self.cfg.attach_offset_x100);
        // `ATTACH_ENTITY_TO_ENTITY` has ret=null: VISE_OK (`Some`) is the success signal.
        if (self.invoke)(ENTITY::ATTACH_ENTITY_TO_ENTITY, &cells).is_none() {
            let _ = self.state.fail("attach_failed");
            out.push(format!("interact: bag fail uid={} reason=attach_failed", ctx.uid));
            return out;
        }
        let attached = self.state.attach(&bone_name, true);
        if attached.phase != Phase::Carried {
            let reason = attached.reason;
            out.push(format!("interact: bag fail uid={} reason={}", ctx.uid, reason));
            return out;
        }
        out.extend(
            attached
                .logs
                .iter()
                .filter(|l| l.starts_with("interact: "))
                .cloned(),
        );
        out
    }

    fn detach(&mut self, ctx: &LiveCtx<'_>, pet: (u64, u64)) -> Vec<String> {
        let Some(bag_ent) = self.state.carried else {
            self.state.reset();
            return vec![format!("interact: bag fail uid={} reason=no_bag", ctx.uid)];
        };
        let Some(bag_pos) = self.coords(bag_ent) else {
            let _ = self.state.fail("no_bag");
            return vec![format!("interact: bag fail uid={} reason=no_bag", ctx.uid)];
        };
        let pet_pos = self.coords(pet).unwrap_or(bag_pos);
        let drop = DropSite {
            pos: Vec3::make(pet_pos.0, pet_pos.1, pet_pos.2),
            from: Vec3::make(bag_pos.0, bag_pos.1, bag_pos.2),
            target_interior: self.cfg.target_interior,
            distance_cm: 0.0,
        };
        let cap = capability::allow(ctx.caps, &ctx.species, Action::CarryBag);
        if !cap.allowed {
            let log = clearance::capability_log(&cap, &ctx.species, Action::CarryBag);
            let reason = cap.reason;
            let _ = self.state.fail(reason);
            return vec![log, bag::log_detached(drop.pos, false)];
        }
        let step = self.state.begin_detach(ctx.caps, &ctx.species, &drop, 0);
        if step.phase != Phase::Detach {
            let reason = step.reason;
            self.restore_carried();
            let mut out = step.logs;
            out.push(bag::log_detached(drop.pos, false));
            let _ = reason;
            return out;
        }
        let thresholds = ClearanceThresholds::embedded();
        let mut probe = LiveBagProbe { invoke: self.invoke };
        let mut criterion = Vec::new();
        let legal = bag::detach_clearance(
            &mut probe,
            ctx.caps,
            &ctx.species,
            bag_ent,
            self.state.model,
            &drop,
            &thresholds,
            &mut criterion,
        );
        let mut out = criterion;
        if !legal {
            let done = self.state.complete_detach(false, 0);
            out.extend(done.logs);
            self.restore_carried();
            return out;
        }
        // `DETACH_ENTITY` has ret=null: VISE_OK (`Some`) is the success signal.
        if (self.invoke)(ENTITY::DETACH_ENTITY, &detach_entity_cells(bag_ent)).is_none() {
            let done = self.state.complete_detach(false, 0);
            out.extend(done.logs);
            self.restore_carried();
            return out;
        }
        let done = self.state.complete_detach(true, 0);
        out.extend(done.logs);
        out
    }

    /// A rejected drop never detaches the bag: keep it carried so the next key edge retries.
    fn restore_carried(&mut self) {
        if self.state.carried.is_some() {
            self.state.phase = Phase::Carried;
            self.state.reason = "ready";
        }
    }
}

impl LiveFeature for BagLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        if !ctx.enabled {
            return Vec::new();
        }
        let Some(pet) = ctx.pet else {
            return vec![format!("interact: bag fail uid={} reason=no_pet", ctx.uid)];
        };
        if self.state.phase == Phase::Carried && self.state.carried.is_some() {
            return self.detach(ctx, pet);
        }
        match self.state.phase {
            Phase::Done | Phase::Fail => self.state.reset(),
            _ => {}
        }
        if self.state.phase != Phase::Idle {
            return Vec::new();
        }
        self.pickup(ctx, pet)
    }

    fn tick(&mut self, _ctx: &LiveCtx<'_>) -> Vec<String> {
        if let Some(bag_ent) = self.pending_release.take() {
            let ok = (self.invoke)(ENTITY::DETACH_ENTITY, &detach_entity_cells(bag_ent)).is_some();
            return vec![format!(
                "interact: bag released ent={},{} ok={}",
                bag_ent.0, bag_ent.1, ok as u8
            )];
        }
        Vec::new()
    }

    fn on_disable(&mut self) -> Vec<String> {
        if self.state.phase == Phase::Carried {
            if let Some(ent) = self.state.carried {
                self.pending_release = Some(ent);
            }
        }
        self.state.reset();
        Vec::new()
    }

    fn is_active(&self) -> bool {
        self.pending_release.is_some()
            || matches!(self.state.phase, Phase::Pickup | Phase::Detach)
            || (self.state.phase == Phase::Carried && self.state.carried.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::capability::CapabilityTable;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static BAG_PRESENT: RefCell<bool> = const { RefCell::new(true) };
        static COLLISION_LOADED: RefCell<bool> = const { RefCell::new(true) };
        static SHAPE_HIT: RefCell<bool> = const { RefCell::new(false) };
    }

    const BAG_ENT: (u64, u64) = (9001, 9002);
    const PET_ENT: (u64, u64) = (3, 4);
    const PET_POS: (f32, f32, f32) = (0.0, 0.0, 0.0);
    const BAG_POS: (f32, f32, f32) = (1.5, 0.0, 0.0);
    const MODEL_HASH: u64 = 0x0102_0304_0506_0708;
    const BONE_INDEX: i32 = 4096;

    fn write_u64(p: u64, v: u64) {
        // SAFETY: test recorder writes into the caller-owned aligned out cell for this call.
        unsafe { *(p as *mut u64) = v; }
    }

    fn write_f32(p: u64, v: f32) {
        // SAFETY: same as above; `OutVec3` cells are 16-byte aligned `[f32; 4]`.
        unsafe { *(p as *mut f32) = v; }
    }

    fn write_vec3(p: u64, v: (f32, f32, f32)) {
        write_f32(p, v.0);
        write_f32(p + 4, v.1);
        write_f32(p + 8, v.2);
    }

    fn pack(v: (f32, f32, f32)) -> [u64; 4] {
        [v.0.to_bits() as u64 | ((v.1.to_bits() as u64) << 32), v.2.to_bits() as u64, 0, 0]
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        match id {
            MISC::GET_HASH_KEY => Some(NativeResult::from_vise_returns(&[MODEL_HASH, 0, 0, 0])),
            OBJECT::GET_CLOSEST_OBJECT_OF_TYPE => {
                if BAG_PRESENT.with(|p| *p.borrow()) {
                    Some(NativeResult::from_vise_returns(&[BAG_ENT.0, BAG_ENT.1, 0, 0]))
                } else {
                    Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]))
                }
            }
            ENTITY::GET_ENTITY_MODEL => Some(NativeResult::from_vise_returns(&[MODEL_HASH, 0, 0, 0])),
            ENTITY::IS_ENTITY_DEAD => Some(NativeResult::from_vise_returns(&[0, 0, 0, 0])),
            ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME => {
                Some(NativeResult::from_vise_returns(&[BONE_INDEX as u64, 0, 0, 0]))
            }
            ENTITY::GET_ENTITY_COORDS => {
                let ent = (args[0], args[1]);
                let pos = if ent == PET_ENT {
                    PET_POS
                } else if ent == BAG_ENT {
                    BAG_POS
                } else {
                    (0.0, 0.0, 0.0)
                };
                Some(NativeResult::from_vise_returns(&pack(pos)))
            }
            ENTITY::HAS_COLLISION_LOADED_AROUND_POSITION => {
                let hit = COLLISION_LOADED.with(|c| *c.borrow());
                Some(NativeResult::from_vise_returns(&[hit as u64, 0, 0, 0]))
            }
            PATH::GET_SAFE_COORD_FOR_PED => {
                let (x, y, z) = decode_xy(args[0], args[1]);
                write_vec3(args[3], (x, y, z));
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD => {
                // Ground level under the probe point: the probe is sent at z + probe_height,
                // the game answers the ground z at that column (0.0 for the flat test ground).
                write_f32(args[2], 0.0);
                write_vec3(args[3], (0.0, 0.0, 1.0));
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            MISC::GET_MODEL_DIMENSIONS => {
                write_vec3(args[1], (-0.3, -0.2, 0.0));
                write_vec3(args[2], (0.3, 0.2, 0.5));
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            SHAPETEST::START_SHAPE_TEST_CAPSULE => {
                Some(NativeResult::from_vise_returns(&[7, 0, 0, 0]))
            }
            SHAPETEST::GET_SHAPE_TEST_RESULT => {
                let hit = SHAPE_HIT.with(|h| *h.borrow());
                write_u64(args[1], hit as u64);
                match (args[2], args[3]) {
                    (end, normal) => {
                        write_vec3(end, (0.0, 0.0, 0.0));
                        write_vec3(normal, (0.0, 0.0, 1.0));
                    }
                }
                write_u64(args[4], 0);
                write_u64(args[4] + 8, 0);
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            ENTITY::HAS_ENTITY_CLEAR_LOS_TO_COORD => {
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            PATH::GET_APPROX_FLOOR_FOR_POINT => Some(NativeResult::from_vise_returns(&[0, 0, 0, 0])),
            _ => Some(NativeResult::from_vise_returns(&[1, 0, 0, 0])),
        }
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        BAG_PRESENT.with(|p| *p.borrow_mut() = true);
        COLLISION_LOADED.with(|c| *c.borrow_mut() = true);
        SHAPE_HIT.with(|h| *h.borrow_mut() = false);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn ctx<'a>(caps: &'a CapabilityTable, pet: Option<(u64, u64)>, species: &str) -> LiveCtx<'a> {
        LiveCtx {
            now_ms: 1000,
            player: (5, 6),
            pet,
            species: species.to_string(),
            uid: "u1".to_string(),
            name: "Rex".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn live() -> BagLive {
        BagLive::with_config(BagConfig::embedded(), recorder)
    }

    #[test]
    fn pickup_then_detach_emits_design_lines_and_corrected_args() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live();
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert_eq!(out, vec![
            "interact: bag pickup model=duffle_bag_carriable ent=9001,9002".to_string(),
            "interact: bag attached bone=spine3".to_string(),
        ]);
        assert!(b.is_active());
        let calls = recorded();
        let len_of = |id: u64| calls.iter().find(|(h, _)| *h == id).map(|(_, a)| a.len()).unwrap();
        assert_eq!(len_of(MISC::GET_HASH_KEY), 1);
        assert_eq!(len_of(OBJECT::GET_CLOSEST_OBJECT_OF_TYPE), 7);
        assert_eq!(len_of(ENTITY::GET_ENTITY_MODEL), 2);
        assert_eq!(len_of(ENTITY::IS_ENTITY_DEAD), 2);
        assert_eq!(len_of(ENTITY::GET_ENTITY_BONE_INDEX_BY_NAME), 3);
        assert_eq!(len_of(ENTITY::ATTACH_ENTITY_TO_ENTITY), 14);
        assert_eq!(calls.last().unwrap().0, ENTITY::ATTACH_ENTITY_TO_ENTITY);

        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert!(out.iter().any(|l| l == "interact: bag detached at=(0.00,0.00,0.00) clearance=ok"),
            "unexpected detach logs: {out:?}");
        let calls = recorded();
        let detach = calls.iter().find(|(h, _)| *h == ENTITY::DETACH_ENTITY).unwrap();
        assert_eq!(detach.1.len(), 4);
        let len_of = |id: u64| calls.iter().find(|(h, _)| *h == id).map(|(_, a)| a.len()).unwrap();
        assert_eq!(len_of(ENTITY::SET_ENTITY_COORDS_NO_OFFSET), 8);
        assert_eq!(len_of(ENTITY::PLACE_ENTITY_ON_GROUND_PROPERLY), 3);
        assert_eq!(len_of(PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS), 3);
        let detach_idx = calls.iter().position(|(h, _)| *h == ENTITY::DETACH_ENTITY).unwrap();
        assert_eq!(detach_idx, calls.len() - 1, "DETACH_ENTITY must be the last call");
        assert!(!b.is_active());
        // No inventory transfer endpoint is ever referenced.
        assert!(!hashes().contains(&0x7145869C1D7EF209));
    }

    #[test]
    fn capability_denied_cat_calls_no_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live();
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "cat"));
        assert_eq!(out, vec![
            "capability: denied species=cat action=carry_bag reason=no_bag".to_string(),
            "interact: bag fail uid=u1 reason=no_bag".to_string(),
        ]);
        assert!(hashes().is_empty());
        assert!(!b.is_active());
    }

    #[test]
    fn no_pet_and_no_bag_branches_emit_fail_and_never_attach() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live();
        let out = b.on_action(&ctx(&caps, None, "dog"));
        assert_eq!(out, vec!["interact: bag fail uid=u1 reason=no_pet".to_string()]);
        assert!(hashes().is_empty());
        assert!(!b.is_active());

        reset();
        BAG_PRESENT.with(|p| *p.borrow_mut() = false);
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert_eq!(out, vec!["interact: bag fail uid=u1 reason=no_bag".to_string()]);
        assert!(!hashes().contains(&ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(!b.is_active());
    }

    #[test]
    fn clearance_rejected_never_detaches_and_keeps_bag_carried() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live();
        b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        COLLISION_LOADED.with(|c| *c.borrow_mut() = false);
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert!(out.iter().any(|l| l == "interact: bag detached at=(0.00,0.00,0.00) clearance=rejected"),
            "unexpected rejected logs: {out:?}");
        assert!(!hashes().contains(&ENTITY::DETACH_ENTITY));
        assert!(b.is_active(), "rejected drop keeps the bag carried for retry");
        assert_eq!(b.state.carried, Some(BAG_ENT));
        COLLISION_LOADED.with(|c| *c.borrow_mut() = true);
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert!(out.iter().any(|l| l == "interact: bag detached at=(0.00,0.00,0.00) clearance=ok"));
        assert!(!b.is_active());
    }

    #[test]
    fn attach_native_failure_never_claims_attached() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ENTITY::ATTACH_ENTITY_TO_ENTITY));
        let caps = CapabilityTable::embedded();
        let mut b = live();
        let out = b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        assert!(out.contains(&"interact: bag fail uid=u1 reason=attach_failed".to_string()));
        assert!(!out.iter().any(|l| l.contains("attached")));
        assert!(!b.is_active());
    }

    #[test]
    fn on_disable_is_native_free_and_next_tick_releases_bag() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live();
        b.on_action(&ctx(&caps, Some(PET_ENT), "dog"));
        let before = hashes().len();
        let out = b.on_disable();
        assert!(out.is_empty());
        assert_eq!(hashes().len(), before, "on_disable must not call natives");
        assert!(b.is_active());
        let mut disabled = ctx(&caps, Some(PET_ENT), "dog");
        disabled.enabled = false;
        let out = b.tick(&disabled);
        assert_eq!(out, vec!["interact: bag released ent=9001,9002 ok=1".to_string()]);
        let calls = recorded();
        assert_eq!(calls.len(), before + 1);
        assert_eq!(calls.last().unwrap().0, ENTITY::DETACH_ENTITY);
        assert_eq!(calls.last().unwrap().1.len(), 4);
        assert!(!b.is_active());
        assert!(b.tick(&disabled).is_empty());
    }
}
