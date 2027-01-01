//! VISE host adapter for mount probing/dismount, the clearance probe and the zero-attack gate.
//!
//! Uses only named generated symbols from `pets_abi::natives`. There is **no** authoritative
//! mount-establish native in the 1.0.2.1 profile (`HORSE`/`SADDLE` have zero named entries), so
//! `establish` only runs read-only probes (`GET_IS_ANIMAL`, `_GET_IS_LARGE_ANIMAL`,
//! `GET_CARRIER_AS_MOUNT`) and then fails honestly with `no_mount_native`. Dismount uses
//! `PED::_REMOVE_PED_FROM_MOUNT(entity, bool, bool)` (4 cells, flags from `config/mount.json`).
//! `TASK_COMBAT_ANIMAL_*` symbols are resolved solely to **refuse** them with zero native calls.
//! Every call's argument cells are packed per the authoritative nativedb `args` (vector3 = 2
//! cells, entity = 2 cells, out pointers = 1 cell).

use pets_abi::natives::ENTITY::{
    GET_ENTITY_COORDS, GET_IS_ANIMAL, GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS,
    HAS_COLLISION_LOADED_AROUND_POSITION, HAS_ENTITY_CLEAR_LOS_TO_COORD,
    PLACE_ENTITY_ON_GROUND_PROPERLY, SET_ENTITY_COORDS_NO_OFFSET, _GET_IS_LARGE_ANIMAL,
};
use pets_abi::natives::INTERIOR::GET_INTERIOR_FROM_ENTITY;
use pets_abi::natives::MISC::{GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, GET_MODEL_DIMENSIONS};
use pets_abi::natives::PATH::{GET_APPROX_FLOOR_FOR_POINT, GET_SAFE_COORD_FOR_PED};
use pets_abi::natives::PED::{
    GET_CARRIER_AS_MOUNT, IS_PED_IN_ANY_VEHICLE, _REMOVE_PED_FROM_MOUNT,
    _SET_PED_COLLISION_AVOIDANCE_RADIUS,
};
use pets_abi::natives::SHAPETEST::{
    GET_SHAPE_TEST_RESULT, START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE, START_SHAPE_TEST_CAPSULE,
};
use pets_abi::natives::TASK::{TASK_COMBAT_ANIMAL_CHARGE_PED, TASK_COMBAT_ANIMAL_WARN};
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::{self, Action, CapabilityState};
use pets_core::api::legacy::clearance::{ClearanceProbe, ShapeHit, Vec3};
use pets_core::api::legacy::mount::{
    EstablishOutcome, MountConfig, MountHost, MountSnapshot, MountSubject,
};
use pets_core::api::legacy::natives as core_natives;
use pets_core::api::legacy::pet as core_pet;
use pets_native::NativeResult;

use super::vise_shapetest::{
    capsule_args, los_probe_args, shape_result_args, AlignedEntityCell, AlignedScalarCell,
    AlignedVec3Cell,
};

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const MOUNT_SYMBOL_ORDER: [&str; 4] = [
    "ENTITY::GET_IS_ANIMAL",
    "ENTITY::_GET_IS_LARGE_ANIMAL",
    "PED::GET_CARRIER_AS_MOUNT",
    "PED::_REMOVE_PED_FROM_MOUNT",
];

pub const FORBIDDEN_COMBAT_SYMBOLS: [&str; 2] = [
    "TASK::TASK_COMBAT_ANIMAL_CHARGE_PED",
    "TASK::TASK_COMBAT_ANIMAL_WARN",
];

/// Hashes exist only for explicit refusal; no executor path ever dispatches them.
pub const FORBIDDEN_COMBAT_HASHES: [u64; 2] = [
    TASK_COMBAT_ANIMAL_CHARGE_PED,
    TASK_COMBAT_ANIMAL_WARN,
];

/// Production invoker over the VISE native bridge (script tick only).
pub fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash; no bare hashes appear here.
pub fn resolve_mount_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "ENTITY::GET_IS_ANIMAL" => Some((MOUNT_SYMBOL_ORDER[0], GET_IS_ANIMAL)),
        "ENTITY::_GET_IS_LARGE_ANIMAL" => Some((MOUNT_SYMBOL_ORDER[1], _GET_IS_LARGE_ANIMAL)),
        "PED::GET_CARRIER_AS_MOUNT" => Some((MOUNT_SYMBOL_ORDER[2], GET_CARRIER_AS_MOUNT)),
        "PED::_REMOVE_PED_FROM_MOUNT" => Some((MOUNT_SYMBOL_ORDER[3], _REMOVE_PED_FROM_MOUNT)),
        _ => None,
    }
}

/// True only for combat-animal tasks that are forbidden for non-attacking species.
pub fn is_forbidden_combat_hash(hash: u64) -> bool {
    FORBIDDEN_COMBAT_HASHES.contains(&hash)
}

pub fn resolve_forbidden_combat_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "TASK::TASK_COMBAT_ANIMAL_CHARGE_PED" => {
            Some((FORBIDDEN_COMBAT_SYMBOLS[0], TASK_COMBAT_ANIMAL_CHARGE_PED))
        }
        "TASK::TASK_COMBAT_ANIMAL_WARN" => {
            Some((FORBIDDEN_COMBAT_SYMBOLS[1], TASK_COMBAT_ANIMAL_WARN))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountCallPlan {
    pub confirmed: bool,
    pub mount: Vec<MountCall>,
    pub dismount: Vec<MountCall>,
    pub status: Vec<MountCall>,
}

fn entity_cells(e: (u64, u64)) -> Vec<u64> {
    vec![e.0, e.1]
}

fn pack_declared(
    declared: &[String],
    cells: impl Fn(&str) -> Option<Vec<u64>>,
) -> Option<Vec<MountCall>> {
    declared
        .iter()
        .map(|name| {
            let (symbol, hash) = resolve_mount_native(name)?;
            let cells = cells(symbol)?;
            Some(MountCall { symbol, hash, cells })
        })
        .collect()
}

/// Per-symbol argument cells for the read-only mount probes (`mount_calls`).
/// `GET_IS_ANIMAL(entity)` / `_GET_IS_LARGE_ANIMAL(entity)` / `GET_CARRIER_AS_MOUNT(entity)`:
/// nativedb `args=2`, params `[entity]` -> 2 cells.
fn mount_call_cells(symbol: &str, subject: &MountSubject) -> Option<Vec<u64>> {
    match symbol {
        "ENTITY::GET_IS_ANIMAL" | "ENTITY::_GET_IS_LARGE_ANIMAL"
        | "PED::GET_CARRIER_AS_MOUNT" => Some(entity_cells(subject.carrier)),
        _ => None,
    }
}

/// `PED::_REMOVE_PED_FROM_MOUNT(entity, bool, bool)`: nativedb `args=4`, params `[entity,bool,bool]`
/// -> 2 entity cells + the two declarative bool flags from `config/mount.json` (`dismount_flags`).
fn dismount_call_cells(symbol: &str, snapshot: &MountSnapshot, cfg: &MountConfig) -> Option<Vec<u64>> {
    match symbol {
        "PED::_REMOVE_PED_FROM_MOUNT" => {
            let mut c = entity_cells(snapshot.player);
            core_natives::push_bool(&mut c, cfg.dismount_flags[0]);
            core_natives::push_bool(&mut c, cfg.dismount_flags[1]);
            Some(c)
        }
        _ => None,
    }
}

/// `PED::GET_CARRIER_AS_MOUNT(entity)`: nativedb `args=2`, params `[entity]` -> the queried
/// entity is the player, so a valid returned entity means "the player is currently carried by
/// this mount".
fn status_call_cells(symbol: &str, snapshot: &MountSnapshot) -> Option<Vec<u64>> {
    match symbol {
        "PED::GET_CARRIER_AS_MOUNT" => Some(entity_cells(snapshot.player)),
        _ => None,
    }
}

/// Declarative plan construction; returns `None` if config declares an unlisted symbol.
pub fn build_plan(
    cfg: &MountConfig,
    subject: &MountSubject,
    snapshot: &MountSnapshot,
) -> Option<MountCallPlan> {
    Some(MountCallPlan {
        confirmed: cfg.signature_confirmed,
        mount: pack_declared(&cfg.mount_calls, |s| mount_call_cells(s, subject))?,
        dismount: pack_declared(&cfg.dismount_calls, |s| dismount_call_cells(s, snapshot, cfg))?,
        status: pack_declared(&cfg.status_calls, |s| status_call_cells(s, snapshot))?,
    })
}

/// Outcome of the read-only mount-carrier probe on the player entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarrierProbe {
    /// The game reports a valid carrier/mount entity for the player.
    Mounted((u64, u64)),
    /// The native succeeded and reported no carrier: the player is on foot.
    NotMounted,
    /// The probe could not run (unconfirmed signature, unknown symbol, native failure).
    Failed(&'static str),
}

/// `status_calls` probe: `PED::GET_CARRIER_AS_MOUNT(player)`. Zero calls when unconfirmed.
pub fn query_mount_carrier(cfg: &MountConfig, invoke: NativeInvoke, player: (u64, u64)) -> CarrierProbe {
    let snapshot = MountSnapshot { player, player_pos: Vec3::default(), carrier: player };
    let subject = MountSubject {
        uid: String::new(),
        species: String::new(),
        carrier: player,
        alive: true,
        is_animal: false,
        is_large_animal: false,
    };
    let Some(plan) = build_plan(cfg, &subject, &snapshot) else {
        return CarrierProbe::Failed("unknown_symbol");
    };
    if !plan.confirmed {
        return CarrierProbe::Failed("signature_unconfirmed");
    }
    for call in &plan.status {
        let Some(result) = invoke(call.hash, &call.cells) else {
            return CarrierProbe::Failed("native_call_failed");
        };
        let e = result.entity();
        if e.a != 0 || e.b != 0 {
            return CarrierProbe::Mounted((e.a, e.b));
        }
    }
    CarrierProbe::NotMounted
}

/// `PED::_REMOVE_PED_FROM_MOUNT(player, flag0, flag1)` through the declarative dismount plan.
/// None of these natives returns a value, so success is `status == VISE_OK` (invoker `Some`).
pub fn invoke_dismount(
    cfg: &MountConfig,
    invoke: NativeInvoke,
    snapshot: &MountSnapshot,
) -> Result<(), &'static str> {
    let subject = MountSubject {
        uid: String::new(),
        species: String::new(),
        carrier: snapshot.carrier,
        alive: true,
        is_animal: true,
        is_large_animal: true,
    };
    let Some(plan) = build_plan(cfg, &subject, snapshot) else {
        return Err("unknown_symbol");
    };
    if !plan.confirmed {
        return Err("signature_unconfirmed");
    }
    for call in &plan.dismount {
        if invoke(call.hash, &call.cells).is_none() {
            return Err("native_call_failed");
        }
    }
    Ok(())
}

/// `PED::IS_PED_IN_ANY_VEHICLE(entity, bool, bool, bool)`: nativedb `args=5` -> 2 + 3 bool cells.
pub fn player_in_vehicle(invoke: NativeInvoke, player: (u64, u64)) -> bool {
    let mut c = entity_cells(player);
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    invoke(IS_PED_IN_ANY_VEHICLE, &c).is_some_and(|r| r.bool(0))
}

/// `INTERIOR::GET_INTERIOR_FROM_ENTITY(entity)`: nativedb `args=2` -> 2 entity cells. `0` = outdoors.
pub fn player_interior(invoke: NativeInvoke, player: (u64, u64)) -> i32 {
    invoke(GET_INTERIOR_FROM_ENTITY, &entity_cells(player)).map_or(0, |r| r.i32(0))
}

/// `ENTITY::SET_ENTITY_COORDS_NO_OFFSET(entity, vector3, bool, bool, bool, float)`: nativedb
/// `args=8` -> 2 entity + 2 vector3 + 3 bool + 1 float = 8 cells. `true` when VISE accepted it.
pub fn restore_player_coords(invoke: NativeInvoke, player: (u64, u64), pos: Vec3) -> bool {
    let mut c = entity_cells(player);
    core_natives::push_vec3(&mut c, core_pet::Vector3::make(pos.x, pos.y, pos.z));
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    core_natives::push_f32(&mut c, 0.0);
    invoke(SET_ENTITY_COORDS_NO_OFFSET, &c).is_some()
}

pub struct MountNativeHost {
    pub cfg: MountConfig,
    invoke: NativeInvoke,
    last_plan: Option<MountCallPlan>,
    last_reason: &'static str,
    player: (u64, u64),
    player_pos: Vec3,
    mounted: bool,
    carrier: (u64, u64),
}

impl MountNativeHost {
    pub fn embedded(player: (u64, u64), player_pos: Vec3) -> Self {
        Self::with_config(MountConfig::embedded(), player, player_pos, production_invoke)
    }

    pub fn with_config(
        cfg: MountConfig,
        player: (u64, u64),
        player_pos: Vec3,
        invoke: NativeInvoke,
    ) -> Self {
        Self {
            cfg,
            invoke,
            last_plan: None,
            last_reason: "none",
            player,
            player_pos,
            mounted: false,
            carrier: (0, 0),
        }
    }

    pub fn last_plan(&self) -> Option<&MountCallPlan> { self.last_plan.as_ref() }
    pub fn last_reason(&self) -> &'static str { self.last_reason }
    pub fn mounted(&self) -> bool { self.mounted }
    pub fn carrier(&self) -> (u64, u64) { self.carrier }

    /// Hard attack gate: refusal is logged through `capability::allow` and no combat native
    /// is ever dispatched. Returns the exact `capability: denied ...` log line when denied.
    pub fn combat_gate<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        symbol: &str,
    ) -> Option<String> {
        let forbidden_combat = resolve_forbidden_combat_native(symbol)
            .is_some_and(|(_, hash)| is_forbidden_combat_hash(hash));
        let decision = capability::allow(caps, species, Action::Attack);
        let is_mount = capability::allow(caps, species, Action::Mount).allowed;
        if decision.allowed && !(forbidden_combat && is_mount) {
            return None;
        }
        self.last_reason = "no_attack";
        Some(decision.log_line(species, Action::Attack))
    }
}

impl MountHost for MountNativeHost {
    fn snapshot(&mut self, subject: &MountSubject) -> MountSnapshot {
        MountSnapshot {
            player: self.player,
            player_pos: self.player_pos,
            carrier: subject.carrier,
        }
    }

    /// Read-only probes only; no authoritative mount-establish native exists in the profile, so
    /// a confirmed plan always ends in `Failed { reason: "no_mount_native" }` (honest failure).
    fn establish(&mut self, cfg: &MountConfig, subject: &MountSubject) -> EstablishOutcome {
        let snapshot = MountSnapshot {
            player: self.player,
            player_pos: self.player_pos,
            carrier: subject.carrier,
        };
        let Some(plan) = build_plan(cfg, subject, &snapshot) else {
            self.last_reason = "unknown_symbol";
            return EstablishOutcome::Failed { reason: "unknown_symbol" };
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return EstablishOutcome::PlanOnly { reason: "signature_unconfirmed" };
        }
        let invoke = self.invoke;
        for call in &plan.mount {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return EstablishOutcome::Failed { reason: "native_call_failed" };
            };
            match call.symbol {
                "ENTITY::GET_IS_ANIMAL" => {
                    if !result.bool(0) {
                        self.last_reason = "not_animal";
                        return EstablishOutcome::Failed { reason: "not_animal" };
                    }
                }
                "ENTITY::_GET_IS_LARGE_ANIMAL" => {
                    if !result.bool(0) {
                        self.last_reason = "not_large_animal";
                        return EstablishOutcome::Failed { reason: "not_large_animal" };
                    }
                }
                "PED::GET_CARRIER_AS_MOUNT" => {
                    let e = result.entity();
                    if e.a != 0 || e.b != 0 {
                        self.carrier = (e.a, e.b);
                    }
                }
                _ => {}
            }
        }
        self.last_reason = "no_mount_native";
        EstablishOutcome::Failed { reason: "no_mount_native" }
    }

    fn remove_from_mount(&mut self, cfg: &MountConfig, snapshot: &MountSnapshot) -> bool {
        let subject = MountSubject {
            uid: String::new(),
            species: String::new(),
            carrier: snapshot.carrier,
            alive: true,
            is_animal: true,
            is_large_animal: true,
        };
        if let Some(plan) = build_plan(cfg, &subject, snapshot) {
            self.last_plan = Some(plan);
        }
        match invoke_dismount(cfg, self.invoke, snapshot) {
            Ok(()) => {
                self.mounted = false;
                self.carrier = (0, 0);
                self.last_reason = "dismounted";
                true
            }
            Err(reason) => {
                self.last_reason = reason;
                false
            }
        }
    }

    fn restore_player(&mut self, snapshot: &MountSnapshot) -> bool {
        let mut c = entity_cells(snapshot.player);
        core_natives::push_vec3(&mut c, core_pet::Vector3::make(
            snapshot.player_pos.x, snapshot.player_pos.y, snapshot.player_pos.z,
        ));
        core_natives::push_bool(&mut c, false);
        core_natives::push_bool(&mut c, false);
        core_natives::push_bool(&mut c, false);
        core_natives::push_f32(&mut c, 0.0);
        let restored = (self.invoke)(SET_ENTITY_COORDS_NO_OFFSET, &c).is_some();
        if restored {
            self.player_pos = snapshot.player_pos;
            self.mounted = false;
            self.carrier = (0, 0);
            self.last_reason = "restored";
        } else {
            self.last_reason = "native_call_failed";
        }
        restored
    }
}

fn to_core(v: Vec3) -> core_pet::Vector3 {
    core_pet::Vector3::make(v.x, v.y, v.z)
}

fn to_core_entity(pair: (u64, u64)) -> core_pet::Entity {
    core_pet::Entity::new(pair.0, pair.1)
}

/// `ClearanceProbe` over the VISE bridge for the live mount host (which has no `K9Host` ref).
/// Every argument list follows the authoritative nativedb `args`.
pub struct MountProbe {
    invoke: NativeInvoke,
}

impl MountProbe {
    pub fn new(invoke: NativeInvoke) -> Self {
        Self { invoke }
    }

    pub fn coords_of(&mut self, entity: (u64, u64)) -> Vec3 {
        self.coords(entity)
    }
}

impl ClearanceProbe for MountProbe {
    fn has_collision_loaded(&mut self, at: Vec3) -> bool {
        let mut c = Vec::new();
        core_natives::push_vec3(&mut c, to_core(at));
        (self.invoke)(HAS_COLLISION_LOADED_AROUND_POSITION, &c)
            .is_some_and(|r| r.bool(0))
    }

    fn get_safe_coord_for_ped(&mut self, at: Vec3, flags: i32) -> Option<Vec3> {
        let mut out = AlignedVec3Cell::default();
        let mut c = Vec::new();
        core_natives::push_vec3(&mut c, to_core(at));
        core_natives::push_bool(&mut c, true);
        core_natives::push_ptr(&mut c, crate::pet_host::ptr_of(&mut out));
        core_natives::push_i32(&mut c, flags);
        let r = (self.invoke)(GET_SAFE_COORD_FOR_PED, &c)?;
        if r.bool(0) { Some(out.vec3()) } else { None }
    }

    fn get_ground_z_and_normal(&mut self, at: Vec3) -> Option<(f32, Vec3)> {
        let mut gz = AlignedScalarCell::default();
        let mut normal = AlignedVec3Cell::default();
        let mut c = Vec::new();
        core_natives::push_vec3(&mut c, to_core(at));
        core_natives::push_ptr(&mut c, crate::pet_host::ptr_of(&mut gz));
        core_natives::push_ptr(&mut c, crate::pet_host::ptr_of(&mut normal));
        let r = (self.invoke)(GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &c)?;
        if !r.bool(0) {
            return None;
        }
        Some((f32::from_bits(gz.0 as u32), normal.vec3()))
    }

    fn get_approx_floor(&mut self, at: Vec3) -> Option<f32> {
        let mut c = Vec::new();
        core_natives::push_f32(&mut c, at.x);
        core_natives::push_f32(&mut c, at.y);
        let r = (self.invoke)(GET_APPROX_FLOOR_FOR_POINT, &c)?;
        let z = r.f32(0);
        z.is_finite().then_some(z)
    }

    fn has_entity_clear_los(&mut self, entity: (u64, u64), to: Vec3) -> bool {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(entity));
        core_natives::push_vec3(&mut c, to_core(to));
        core_natives::push_bool(&mut c, false);
        core_natives::push_bool(&mut c, false);
        (self.invoke)(HAS_ENTITY_CLEAR_LOS_TO_COORD, &c).is_some_and(|r| r.bool(0))
    }

    fn get_model_dimensions(&mut self, model: u64) -> Option<(Vec3, Vec3)> {
        let mut min = AlignedVec3Cell::default();
        let mut max = AlignedVec3Cell::default();
        let mut c = Vec::new();
        core_natives::push_u32(&mut c, model as u32);
        core_natives::push_ptr(&mut c, crate::pet_host::ptr_of(&mut min));
        core_natives::push_ptr(&mut c, crate::pet_host::ptr_of(&mut max));
        let _ = (self.invoke)(GET_MODEL_DIMENSIONS, &c)?;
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
        (self.invoke)(START_SHAPE_TEST_CAPSULE, &c).map_or(0, |r| r.i32(0))
    }

    fn get_shape_test_result(&mut self, handle: i32) -> Option<ShapeHit> {
        let mut hit = AlignedScalarCell::default();
        let mut end_coord = AlignedVec3Cell::default();
        let mut normal = AlignedVec3Cell::default();
        let mut entity = AlignedEntityCell::default();
        let c = shape_result_args(handle, &mut hit, &mut end_coord, &mut normal, &mut entity, true);
        let r = (self.invoke)(GET_SHAPE_TEST_RESULT, &c)?;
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

    fn start_expensive_los(
        &mut self,
        from: Vec3,
        to: Vec3,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32 {
        let c = los_probe_args(from, to, flags, ignore, opts);
        (self.invoke)(START_EXPENSIVE_SYNCHRONOUS_SHAPE_TEST_LOS_PROBE, &c).map_or(0, |r| r.i32(0))
    }

    fn set_coords_no_offset(&mut self, entity: (u64, u64), pos: Vec3) {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(entity));
        core_natives::push_vec3(&mut c, to_core(pos));
        core_natives::push_bool(&mut c, false);
        core_natives::push_bool(&mut c, false);
        core_natives::push_bool(&mut c, false);
        core_natives::push_f32(&mut c, 0.0);
        let _ = (self.invoke)(SET_ENTITY_COORDS_NO_OFFSET, &c);
    }

    fn place_entity_on_ground(&mut self, entity: (u64, u64)) {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(entity));
        core_natives::push_bool(&mut c, true);
        let _ = (self.invoke)(PLACE_ENTITY_ON_GROUND_PROPERLY, &c);
    }

    fn set_ped_collision_avoidance_radius(&mut self, ped: (u64, u64), radius: f32) {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(ped));
        core_natives::push_f32(&mut c, radius);
        let _ = (self.invoke)(_SET_PED_COLLISION_AVOIDANCE_RADIUS, &c);
    }

    fn offset_from(&mut self, entity: (u64, u64), offset: Vec3) -> Vec3 {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(entity));
        core_natives::push_vec3(&mut c, to_core(offset));
        let Some(r) = (self.invoke)(GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS, &c) else {
            return Vec3::default();
        };
        let (x, y, z) = r.vec3();
        Vec3::make(x, y, z)
    }

    fn coords(&mut self, entity: (u64, u64)) -> Vec3 {
        let mut c = Vec::new();
        core_natives::push_entity(&mut c, to_core_entity(entity));
        core_natives::push_bool(&mut c, true);
        let Some(r) = (self.invoke)(GET_ENTITY_COORDS, &c) else {
            return Vec3::default();
        };
        let (x, y, z) = r.vec3();
        Vec3::make(x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        /// First two return cells (bool low byte / entity pair / vec3 cells).
        static RET: RefCell<(u64, u64)> = const { RefCell::new((1, 0)) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        let ret = RET.with(|r| *r.borrow());
        Some(NativeResult::from_vise_returns(&[ret.0, ret.1, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        RET.with(|r| *r.borrow_mut() = (1, 0));
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn recorded_hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn subject() -> MountSubject {
        MountSubject {
            uid: "horse-1".into(),
            species: "horse".into(),
            carrier: (11, 22),
            alive: true,
            is_animal: true,
            is_large_animal: true,
        }
    }

    fn snapshot() -> MountSnapshot {
        MountSnapshot {
            player: (100, 200),
            player_pos: Vec3::make(1.0, 2.0, 0.0),
            carrier: (11, 22),
        }
    }

    fn unconfirmed_cfg() -> MountConfig {
        let mut cfg = MountConfig::embedded();
        cfg.signature_confirmed = false;
        cfg
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(GET_CARRIER_AS_MOUNT, 0x697685707DB9A009);
        assert_eq!(_REMOVE_PED_FROM_MOUNT, 0x3AE77C56ACC848DE);
        assert_eq!(GET_IS_ANIMAL, 0x0BAB99D665EFF0E3);
        assert_eq!(_GET_IS_LARGE_ANIMAL, 0xCE42637BF7010096);
        assert_eq!(TASK_COMBAT_ANIMAL_CHARGE_PED, 0x30660C9711C55BEB);
        assert_eq!(TASK_COMBAT_ANIMAL_WARN, 0x8499F169069F0C2A);
        assert_eq!(resolve_mount_native("PED::GET_CARRIER_AS_MOUNT").unwrap().1, GET_CARRIER_AS_MOUNT);
        assert_eq!(resolve_mount_native("PED::_REMOVE_PED_FROM_MOUNT").unwrap().1, _REMOVE_PED_FROM_MOUNT);
        assert_eq!(resolve_mount_native("ENTITY::GET_IS_ANIMAL").unwrap().1, GET_IS_ANIMAL);
        assert_eq!(resolve_mount_native("ENTITY::_GET_IS_LARGE_ANIMAL").unwrap().1, _GET_IS_LARGE_ANIMAL);
        assert!(resolve_mount_native("TASK::TASK_COMBAT_ANIMAL_WARN").is_none());
        assert!(is_forbidden_combat_hash(TASK_COMBAT_ANIMAL_CHARGE_PED));
        assert!(is_forbidden_combat_hash(TASK_COMBAT_ANIMAL_WARN));
    }

    #[test]
    fn plan_cells_align_with_nativedb_args_for_every_symbol() {
        let cfg = MountConfig::embedded();
        let plan = build_plan(&cfg, &subject(), &snapshot()).unwrap();
        assert!(plan.confirmed);
        let cells = |calls: &[MountCall], i: usize| -> (u64, Vec<u64>) {
            (calls[i].hash, calls[i].cells.clone())
        };
        // GET_IS_ANIMAL(entity) args=2, _GET_IS_LARGE_ANIMAL(entity) args=2,
        // GET_CARRIER_AS_MOUNT(entity) args=2.
        assert_eq!(cells(&plan.mount, 0), (GET_IS_ANIMAL, vec![11, 22]));
        assert_eq!(cells(&plan.mount, 1), (_GET_IS_LARGE_ANIMAL, vec![11, 22]));
        assert_eq!(cells(&plan.mount, 2), (GET_CARRIER_AS_MOUNT, vec![11, 22]));
        // _REMOVE_PED_FROM_MOUNT(entity, bool, bool) args=4.
        assert_eq!(cells(&plan.dismount, 0), (_REMOVE_PED_FROM_MOUNT, vec![100, 200, 0, 0]));
        // status GET_CARRIER_AS_MOUNT(player) args=2.
        assert_eq!(cells(&plan.status, 0), (GET_CARRIER_AS_MOUNT, vec![100, 200]));
        let mut flagged = MountConfig::embedded();
        flagged.dismount_flags = [true, false];
        let plan = build_plan(&flagged, &subject(), &snapshot()).unwrap();
        assert_eq!(plan.dismount[0].cells, vec![100, 200, 1, 0]);
    }

    #[test]
    fn unconfirmed_signature_builds_plan_with_zero_native_calls() {
        reset();
        let cfg = unconfirmed_cfg();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        let outcome = host.establish(&cfg, &subject());
        assert_eq!(outcome, EstablishOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_plan().unwrap().mount.len(), 3);
        assert_eq!(host.last_plan().unwrap().dismount.len(), 1);
        assert!(!host.remove_from_mount(&cfg, &snapshot()));
        assert_eq!(host.last_reason(), "signature_unconfirmed");
        assert_eq!(query_mount_carrier(&cfg, recorder, (100, 200)), CarrierProbe::Failed("signature_unconfirmed"));
        assert!(recorded_hashes().is_empty());
        assert!(!host.mounted());
    }

    #[test]
    fn confirmed_establish_probes_named_symbols_and_fails_no_mount_native() {
        reset();
        let cfg = MountConfig::embedded();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "no_mount_native" });
        assert_eq!(recorded(), vec![
            (GET_IS_ANIMAL, vec![11, 22]),
            (_GET_IS_LARGE_ANIMAL, vec![11, 22]),
            (GET_CARRIER_AS_MOUNT, vec![11, 22]),
        ]);
        assert_eq!(host.last_reason(), "no_mount_native");
        assert!(!host.mounted(), "no native ever mounts the player");
    }

    #[test]
    fn non_animal_probe_results_fail_without_mounting() {
        reset();
        RET.with(|r| *r.borrow_mut() = (0, 0));
        let cfg = MountConfig::embedded();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "not_animal" });
        assert_eq!(recorded_hashes(), vec![GET_IS_ANIMAL]);
        assert!(!host.mounted());
    }

    #[test]
    fn dismount_invokes_remove_ped_from_mount_with_four_cells() {
        reset();
        let cfg = MountConfig::embedded();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert!(host.remove_from_mount(&cfg, &snapshot()));
        assert_eq!(recorded(), vec![(_REMOVE_PED_FROM_MOUNT, vec![100, 200, 0, 0])]);
        assert_eq!(host.last_reason(), "dismounted");
        reset();
        assert!(host.restore_player(&snapshot()));
        let rec = recorded();
        assert_eq!(rec[0].0, SET_ENTITY_COORDS_NO_OFFSET);
        assert_eq!(rec[0].1.len(), 8);
        assert_eq!(&rec[0].1[..2], &[100, 200]);
        assert_eq!(rec[0].1[2], 1.0_f32.to_bits() as u64 | ((2.0_f32.to_bits() as u64) << 32));
        assert_eq!(rec[0].1[3], 0);
    }

    #[test]
    fn native_failure_reports_failed_without_mounting() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(GET_CARRIER_AS_MOUNT));
        let cfg = MountConfig::embedded();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "native_call_failed" });
        assert!(!host.mounted());
        assert_eq!(recorded_hashes(), vec![GET_IS_ANIMAL, _GET_IS_LARGE_ANIMAL, GET_CARRIER_AS_MOUNT]);
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(_REMOVE_PED_FROM_MOUNT));
        assert!(!host.remove_from_mount(&cfg, &snapshot()));
        assert_eq!(host.last_reason(), "native_call_failed");
    }

    #[test]
    fn carrier_probe_cells_and_outcomes() {
        reset();
        RET.with(|r| *r.borrow_mut() = (0, 0));
        let cfg = MountConfig::embedded();
        assert_eq!(query_mount_carrier(&cfg, recorder, (100, 200)), CarrierProbe::NotMounted);
        assert_eq!(recorded(), vec![(GET_CARRIER_AS_MOUNT, vec![100, 200])]);
        reset();
        RET.with(|r| *r.borrow_mut() = (55, 66));
        assert_eq!(query_mount_carrier(&cfg, recorder, (100, 200)), CarrierProbe::Mounted((55, 66)));
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(GET_CARRIER_AS_MOUNT));
        assert_eq!(query_mount_carrier(&cfg, recorder, (100, 200)), CarrierProbe::Failed("native_call_failed"));
    }

    #[test]
    fn vehicle_and_interior_probes_use_nativedb_cell_counts() {
        reset();
        assert!(player_in_vehicle(recorder, (100, 200)));
        assert_eq!(recorded(), vec![(IS_PED_IN_ANY_VEHICLE, vec![100, 200, 0, 0, 0])]);
        reset();
        RET.with(|r| *r.borrow_mut() = (7, 0));
        assert_eq!(player_interior(recorder, (100, 200)), 7);
        assert_eq!(recorded(), vec![(GET_INTERIOR_FROM_ENTITY, vec![100, 200])]);
        reset();
        RET.with(|r| *r.borrow_mut() = (0, 0));
        assert!(!player_in_vehicle(recorder, (100, 200)));
    }

    #[test]
    fn clearance_probe_packs_nativedb_args_and_decodes_returns() {
        reset();
        let mut probe = MountProbe::new(recorder);
        // GET_ENTITY_COORDS(entity, bool) args=3.
        let xy = 1.5_f32.to_bits() as u64 | ((2.5_f32.to_bits() as u64) << 32);
        RET.with(|r| *r.borrow_mut() = (xy, 3.5_f32.to_bits() as u64));
        assert_eq!(probe.coords((100, 200)), Vec3::make(1.5, 2.5, 3.5));
        assert_eq!(recorded()[0], (GET_ENTITY_COORDS, vec![100, 200, 1]));
        // HAS_COLLISION_LOADED_AROUND_POSITION(vector3) args=2.
        reset();
        assert!(probe.has_collision_loaded(Vec3::make(1.0, 2.0, 3.0)));
        assert_eq!(recorded()[0].1.len(), 2);
        // HAS_ENTITY_CLEAR_LOS_TO_COORD(entity, vector3, bool, bool) args=6.
        reset();
        assert!(probe.has_entity_clear_los((100, 200), Vec3::make(1.0, 2.0, 3.0)));
        assert_eq!(recorded()[0].1.len(), 6);
        // START_SHAPE_TEST_CAPSULE 9 args, LOS probe 8 args.
        reset();
        assert_eq!(probe.start_shape_test_capsule(Vec3::default(), Vec3::default(), 0.3, 15, (1, 2), 0), 1);
        assert_eq!(recorded()[0].1.len(), 9);
        reset();
        assert_eq!(probe.start_expensive_los(Vec3::default(), Vec3::default(), 15, (1, 2), 0), 1);
        assert_eq!(recorded()[0].1.len(), 8);
        // GET_APPROX_FLOOR_FOR_POINT(float, float) args=2.
        reset();
        RET.with(|r| *r.borrow_mut() = (0.5_f32.to_bits() as u64, 0));
        assert_eq!(probe.get_approx_floor(Vec3::make(1.0, 2.0, 3.0)), Some(0.5));
        assert_eq!(recorded()[0].1.len(), 2);
    }

    #[test]
    fn combat_gate_denies_horse_with_zero_combat_native_calls() {
        reset();
        let caps = pets_core::api::legacy::capability::CapabilityRegistry::embedded();
        let mut host = MountNativeHost::embedded((100, 200), Vec3::make(1.0, 2.0, 0.0));
        for symbol in FORBIDDEN_COMBAT_SYMBOLS {
            assert_eq!(host.combat_gate(&caps, "horse", symbol),
                Some("capability: denied species=horse action=attack reason=no_attack".to_string()));
        }
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "no_attack");
        assert_eq!(host.combat_gate(&caps, "dog", FORBIDDEN_COMBAT_SYMBOLS[0]), None);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn undeclared_symbol_fails_without_native_calls() {
        reset();
        let mut cfg = MountConfig::embedded();
        cfg.mount_calls.push("ENTITY::UNKNOWN_MOUNT".into());
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "unknown_symbol" });
        assert!(recorded_hashes().is_empty());
    }
}
