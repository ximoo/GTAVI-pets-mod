//! VISE host adapter for saddle-bag attach/storage with honest backend semantics.
//!
//! Uses only named generated symbols from `pets_abi::natives`. `INVENTORY::_INVENTORY_TRANSFER_ITEM`
//! is deliberately absent from the symbol resolver and every plan: backend A stays disabled until
//! the real inventory endpoint has passed verification. Backend B attaches a real carried entity
//! to the declared mount attach point and must be presented as an attached carried item, never as
//! a car-trunk inventory. Every call's argument cells are packed per the authoritative nativedb
//! `args` (entity = 2 cells, vector3 = 2 cells, uint = 1 cell, bool = 1 cell).

use pets_abi::natives::ENTITY::{
    ATTACH_ENTITY_TO_ENTITY, DETACH_ENTITY, GET_ENTITY_ATTACHED_TO,
    _BLOCK_CARRIABLE_ATTACH_POINT, _GET_ALL_ATTACHED_ENTITIES, _UNSET_CARRIABLE_ATTACH_POINT,
};
use pets_abi::natives::INVENTORY::{
    _INVENTORY_CAN_OBJECT_HAVE_INVENTORY, _INVENTORY_CAN_VEHICLE_HAVE_INVENTORY,
};
use pets_abi::natives::OBJECT::GET_CLOSEST_OBJECT_OF_TYPE;
use pets_abi::natives::TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT;
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::{self, Action, CapabilityState};
use pets_core::api::legacy::clearance::{Vec3, CM_PER_M};
use pets_core::api::legacy::mount::MountConfig;
use pets_core::api::legacy::natives as core_natives;
use pets_core::api::legacy::pet as core_pet;
use pets_core::api::legacy::saddlebag::{
    Backend, SaddleAttachOutcome, SaddleBagHost, SaddleBagPolicy, SaddleItem, Slot,
};
use pets_native::NativeResult;

pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const SADDLEBAG_SYMBOL_ORDER: [&str; 9] = [
    "INVENTORY::_INVENTORY_CAN_OBJECT_HAVE_INVENTORY",
    "INVENTORY::_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY",
    "TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT",
    "ENTITY::ATTACH_ENTITY_TO_ENTITY",
    "ENTITY::DETACH_ENTITY",
    "ENTITY::_BLOCK_CARRIABLE_ATTACH_POINT",
    "ENTITY::_UNSET_CARRIABLE_ATTACH_POINT",
    "ENTITY::GET_ENTITY_ATTACHED_TO",
    "ENTITY::_GET_ALL_ATTACHED_ENTITIES",
];

/// Production invoker over the VISE native bridge (script tick only).
pub fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Deterministic token for declarative manifest strings (attach point / item id).
pub fn manifest_token(text: &str) -> u64 {
    let mut h = 14_695_981_039_346_656_037u64;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(1_099_511_628_211);
    }
    h
}

/// Named symbol -> authoritative generated hash. `_INVENTORY_TRANSFER_ITEM` is intentionally
/// excluded: no plan built here can ever dispatch an unverified inventory transfer.
pub fn resolve_saddlebag_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "INVENTORY::_INVENTORY_CAN_OBJECT_HAVE_INVENTORY" => {
            Some((SADDLEBAG_SYMBOL_ORDER[0], _INVENTORY_CAN_OBJECT_HAVE_INVENTORY))
        }
        "INVENTORY::_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY" => {
            Some((SADDLEBAG_SYMBOL_ORDER[1], _INVENTORY_CAN_VEHICLE_HAVE_INVENTORY))
        }
        "TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT" => {
            Some((SADDLEBAG_SYMBOL_ORDER[2], TASK_PLACE_CARRIED_ENTITY_ON_MOUNT))
        }
        "ENTITY::ATTACH_ENTITY_TO_ENTITY" => {
            Some((SADDLEBAG_SYMBOL_ORDER[3], ATTACH_ENTITY_TO_ENTITY))
        }
        "ENTITY::DETACH_ENTITY" => Some((SADDLEBAG_SYMBOL_ORDER[4], DETACH_ENTITY)),
        "ENTITY::_BLOCK_CARRIABLE_ATTACH_POINT" => {
            Some((SADDLEBAG_SYMBOL_ORDER[5], _BLOCK_CARRIABLE_ATTACH_POINT))
        }
        "ENTITY::_UNSET_CARRIABLE_ATTACH_POINT" => {
            Some((SADDLEBAG_SYMBOL_ORDER[6], _UNSET_CARRIABLE_ATTACH_POINT))
        }
        "ENTITY::GET_ENTITY_ATTACHED_TO" => {
            Some((SADDLEBAG_SYMBOL_ORDER[7], GET_ENTITY_ATTACHED_TO))
        }
        "ENTITY::_GET_ALL_ATTACHED_ENTITIES" => {
            Some((SADDLEBAG_SYMBOL_ORDER[8], _GET_ALL_ATTACHED_ENTITIES))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaddleBagCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaddleBagCallPlan {
    pub confirmed: bool,
    pub backend: Backend,
    pub confirm: Vec<SaddleBagCall>,
    pub attach: Vec<SaddleBagCall>,
    pub detach: Vec<SaddleBagCall>,
    pub status: Vec<SaddleBagCall>,
}

fn to_core_entity(pair: (u64, u64)) -> core_pet::Entity {
    core_pet::Entity::new(pair.0, pair.1)
}

fn valid_entity(pair: (u64, u64)) -> bool {
    pair.0 != 0 || pair.1 != 0
}

fn cm3_to_core(v: [i64; 3]) -> core_pet::Vector3 {
    core_pet::Vector3::make(
        v[0] as f32 / CM_PER_M,
        v[1] as f32 / CM_PER_M,
        v[2] as f32 / CM_PER_M,
    )
}

/// Per-symbol argument cells aligned with the authoritative nativedb `args`:
/// - `_INVENTORY_CAN_OBJECT_HAVE_INVENTORY(entity)` / `_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY(entity)`
///   `args=2` `[entity]` -> 2 cells (mount carrier).
/// - `_BLOCK_CARRIABLE_ATTACH_POINT(entity, uint)` `args=3` `[entity, uint]` -> carrier + point token.
/// - `TASK_PLACE_CARRIED_ENTITY_ON_MOUNT(entity, entity, int, float)` `args=6` -> carrier + item +
///   slot index + declarative task offset.
/// - `ATTACH_ENTITY_TO_ENTITY(entity, entity, int, vector3, vector3, bool, bool, bool, bool, int)`
///   `args=14` -> item + carrier + bone + pos (2) + rot (2) + 4 flags + p13.
/// - `DETACH_ENTITY(entity, bool, bool)` `args=4` -> item + false + false.
/// - `_UNSET_CARRIABLE_ATTACH_POINT(entity, uint)` `args=3` -> carrier + point token.
/// - `GET_ENTITY_ATTACHED_TO(entity)` `args=2` -> item entity (carrier when no item yet).
/// - `_GET_ALL_ATTACHED_ENTITIES(entity)` `args=2` -> carrier.
fn cells_for(
    symbol: &str,
    cfg: &MountConfig,
    slot: Slot,
    carrier: (u64, u64),
    item_entity: (u64, u64),
    point_token: u64,
) -> Option<Vec<u64>> {
    let mut c = Vec::new();
    match symbol {
        "INVENTORY::_INVENTORY_CAN_OBJECT_HAVE_INVENTORY"
        | "INVENTORY::_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY" => {
            core_natives::push_entity(&mut c, to_core_entity(carrier));
        }
        "ENTITY::_BLOCK_CARRIABLE_ATTACH_POINT" => {
            core_natives::push_entity(&mut c, to_core_entity(carrier));
            core_natives::push_u32(&mut c, point_token as u32);
        }
        "TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT" => {
            core_natives::push_entity(&mut c, to_core_entity(carrier));
            core_natives::push_entity(&mut c, to_core_entity(item_entity));
            core_natives::push_i32(&mut c, slot.index() as i32);
            core_natives::push_f32(&mut c, cfg.saddlebag_attach_task_offset as f32);
        }
        "ENTITY::ATTACH_ENTITY_TO_ENTITY" => {
            core_natives::push_entity(&mut c, to_core_entity(item_entity));
            core_natives::push_entity(&mut c, to_core_entity(carrier));
            core_natives::push_i32(&mut c, cfg.saddlebag_attach_bone as i32);
            core_natives::push_vec3(&mut c, cm3_to_core(cfg.saddlebag_attach_pos_cm));
            core_natives::push_vec3(&mut c, cm3_to_core(cfg.saddlebag_attach_rot_cm));
            for b in cfg.saddlebag_attach_flags {
                core_natives::push_bool(&mut c, b);
            }
            core_natives::push_i32(&mut c, cfg.saddlebag_attach_p13 as i32);
        }
        "ENTITY::DETACH_ENTITY" => {
            core_natives::push_entity(&mut c, to_core_entity(item_entity));
            core_natives::push_bool(&mut c, false);
            core_natives::push_bool(&mut c, false);
        }
        "ENTITY::_UNSET_CARRIABLE_ATTACH_POINT" => {
            core_natives::push_entity(&mut c, to_core_entity(carrier));
            core_natives::push_u32(&mut c, point_token as u32);
        }
        "ENTITY::GET_ENTITY_ATTACHED_TO" => {
            let probe = if valid_entity(item_entity) { item_entity } else { carrier };
            core_natives::push_entity(&mut c, to_core_entity(probe));
        }
        "ENTITY::_GET_ALL_ATTACHED_ENTITIES" => {
            core_natives::push_entity(&mut c, to_core_entity(carrier));
        }
        _ => return None,
    }
    Some(c)
}

/// Declarative plan construction; returns `None` for any unlisted symbol.
pub fn build_plan(
    cfg: &MountConfig,
    policy: &SaddleBagPolicy,
    slot: Slot,
    _item_id: &str,
    carrier: (u64, u64),
    item_entity: (u64, u64),
) -> Option<SaddleBagCallPlan> {
    let point_token = policy
        .attach_points
        .get(&slot)
        .map(|s| manifest_token(s))
        .unwrap_or_default();
    let pack = |declared: &[String]| -> Option<Vec<SaddleBagCall>> {
        declared
            .iter()
            .map(|name| {
                let (symbol, hash) = resolve_saddlebag_native(name)?;
                let cells = cells_for(symbol, cfg, slot, carrier, item_entity, point_token)?;
                Some(SaddleBagCall { symbol, hash, cells })
            })
            .collect()
    };
    Some(SaddleBagCallPlan {
        confirmed: cfg.signature_confirmed && policy.t16_verified
            && policy.backend() != Backend::Blocked,
        backend: policy.backend(),
        confirm: pack(&cfg.saddlebag_confirm_calls)?,
        attach: pack(&cfg.saddlebag_attach_calls)?,
        detach: pack(&cfg.saddlebag_detach_calls)?,
        status: pack(&cfg.saddlebag_status_calls)?,
    })
}

/// `OBJECT::GET_CLOSEST_OBJECT_OF_TYPE(pos, radius, model, bool, bool, bool)` `args=7`:
/// vector3 (2) + float (1) + uint (1) + 3 bools = 7 cells. Returns the entity pair when valid.
pub fn closest_object_of_type(
    invoke: NativeInvoke,
    at: Vec3,
    radius_cm: i64,
    model_hash: u64,
) -> Option<(u64, u64)> {
    let mut c = Vec::new();
    core_natives::push_vec3(&mut c, core_pet::Vector3::make(at.x, at.y, at.z));
    core_natives::push_f32(&mut c, radius_cm as f32 / CM_PER_M);
    core_natives::push_u32(&mut c, model_hash as u32);
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    core_natives::push_bool(&mut c, false);
    let r = invoke(GET_CLOSEST_OBJECT_OF_TYPE, &c)?;
    let e = r.entity();
    valid_entity((e.a, e.b)).then_some((e.a, e.b))
}

pub struct SaddleBagNativeHost {
    pub cfg: MountConfig,
    invoke: NativeInvoke,
    last_plan: Option<SaddleBagCallPlan>,
    last_reason: &'static str,
    carrier: (u64, u64),
    item_entity: (u64, u64),
    attached: Vec<(Slot, String, (u64, u64))>,
}

impl SaddleBagNativeHost {
    pub fn embedded(carrier: (u64, u64)) -> Self {
        Self::with_config(MountConfig::embedded(), carrier, production_invoke)
    }

    pub fn with_config(cfg: MountConfig, carrier: (u64, u64), invoke: NativeInvoke) -> Self {
        Self {
            cfg,
            invoke,
            last_plan: None,
            last_reason: "none",
            carrier,
            item_entity: (0, 0),
            attached: Vec::new(),
        }
    }

    /// Carried-item entity found by the live layer (backend B attaches this real entity).
    pub fn with_item(mut self, item_entity: (u64, u64)) -> Self {
        self.item_entity = item_entity;
        self
    }

    pub fn set_item_entity(&mut self, item_entity: (u64, u64)) {
        self.item_entity = item_entity;
    }

    pub fn last_plan(&self) -> Option<&SaddleBagCallPlan> { self.last_plan.as_ref() }
    pub fn last_reason(&self) -> &'static str { self.last_reason }
    pub fn attached(&self) -> &[(Slot, String, (u64, u64))] { &self.attached }

    /// Backend-A inventory capability probe. Even with a confirmed signature this never
    /// dispatches `_INVENTORY_TRANSFER_ITEM`; transfer remains blocked until verification.
    pub fn confirm_backend<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        policy: &SaddleBagPolicy,
    ) -> bool {
        let cap = capability::allow(caps, species, Action::SaddleBag);
        if !cap.allowed || policy.backend() == Backend::Blocked {
            self.last_reason = "backend_unverified";
            return false;
        }
        let Some(plan) = build_plan(&self.cfg, policy, Slot::L, "", self.carrier, self.item_entity)
        else {
            self.last_reason = "unknown_symbol";
            return false;
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return false;
        }
        let invoke = self.invoke;
        for call in &plan.confirm {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return false;
            };
            if !result.bool(0) {
                self.last_reason = "backend_unavailable";
                return false;
            }
        }
        self.last_reason = "ready";
        true
    }

    /// Slot conflict check through the declared read-only attach natives.
    pub fn slot_conflict(&mut self, policy: &SaddleBagPolicy, slot: Slot) -> bool {
        let Some(plan) = build_plan(&self.cfg, policy, slot, "", self.carrier, self.item_entity)
        else {
            return false;
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            return false;
        }
        let invoke = self.invoke;
        let mut conflict = false;
        for call in &plan.status {
            let Some(result) = invoke(call.hash, &call.cells) else {
                return true;
            };
            let e = result.entity();
            if result.bool(0) || valid_entity((e.a, e.b)) {
                conflict = true;
            }
        }
        conflict
    }
}

impl SaddleBagHost for SaddleBagNativeHost {
    fn attach(
        &mut self,
        policy: &SaddleBagPolicy,
        slot: Slot,
        item_id: &str,
    ) -> SaddleAttachOutcome {
        let backend = policy.backend();
        if backend == Backend::Blocked {
            self.last_reason = policy.block_reason();
            return SaddleAttachOutcome::PlanOnly { reason: policy.block_reason() };
        }
        let Some(plan) =
            build_plan(&self.cfg, policy, slot, item_id, self.carrier, self.item_entity)
        else {
            self.last_reason = "unknown_symbol";
            return SaddleAttachOutcome::Failed { reason: "unknown_symbol" };
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return SaddleAttachOutcome::PlanOnly { reason: "signature_unconfirmed" };
        }
        if backend == Backend::Inventory {
            // Backend A must never touch an unverified inventory transfer native.
            self.last_reason = "inventory_transfer_unverified";
            return SaddleAttachOutcome::PlanOnly { reason: "inventory_transfer_unverified" };
        }
        if !valid_entity(self.item_entity) {
            self.last_reason = "no_entity_returned";
            return SaddleAttachOutcome::Failed { reason: "no_entity_returned" };
        }
        let invoke = self.invoke;
        for call in &plan.attach {
            // Attach/attach-point natives return nothing: VISE_OK (`Some`) is success.
            if invoke(call.hash, &call.cells).is_none() {
                self.last_reason = "native_call_failed";
                return SaddleAttachOutcome::Failed { reason: "native_call_failed" };
            }
        }
        let ent = self.item_entity;
        self.attached.push((slot, item_id.to_string(), ent));
        self.last_reason = "attached";
        SaddleAttachOutcome::Attached { ent }
    }

    fn detach(&mut self, policy: &SaddleBagPolicy, item: &SaddleItem) -> bool {
        let Some(plan) = build_plan(
            &self.cfg,
            policy,
            item.slot,
            &item.item_id,
            self.carrier,
            item.entity,
        ) else {
            self.last_reason = "unknown_symbol";
            return false;
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return false;
        }
        let invoke = self.invoke;
        for call in &plan.detach {
            if invoke(call.hash, &call.cells).is_none() {
                self.last_reason = "native_call_failed";
                return false;
            }
        }
        self.attached
            .retain(|(s, id, _)| *s != item.slot || id != &item.item_id);
        self.last_reason = "detached";
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        Some(NativeResult::from_vise_returns(&[1, 777, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn recorded_hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn unconfirmed_cfg() -> MountConfig {
        let mut cfg = MountConfig::embedded();
        cfg.signature_confirmed = false;
        cfg
    }

    fn confirmed_policy(backend: &str) -> SaddleBagPolicy {
        let mounts = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNTS_JSON
            .replace("\"t16_verified\":false", "\"t16_verified\":true")
            .replace("\"backend\":\"unverified\"", &format!("\"backend\":\"{backend}\""));
        let cfg = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNT_JSON;
        pets_core::api::legacy::saddlebag::MountManifest::parse(&mounts, cfg).unwrap().bag
    }

    #[test]
    fn named_symbols_match_profile_and_transfer_native_is_absent() {
        assert_eq!(_INVENTORY_CAN_OBJECT_HAVE_INVENTORY, 0x35495A6A573B5D01);
        assert_eq!(_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY, 0x3BA6786D32DAC86E);
        assert_eq!(TASK_PLACE_CARRIED_ENTITY_ON_MOUNT, 0x1379A0B8ED06694C);
        assert_eq!(ATTACH_ENTITY_TO_ENTITY, 0x54F86920946442C7);
        assert_eq!(DETACH_ENTITY, 0x4071352C9B321629);
        assert_eq!(_BLOCK_CARRIABLE_ATTACH_POINT, 0x33CEBBB25F6FBF3B);
        assert_eq!(_UNSET_CARRIABLE_ATTACH_POINT, 0x242E33FEE038FB77);
        assert_eq!(GET_ENTITY_ATTACHED_TO, 0x75A99B7EA928EC77);
        assert_eq!(_GET_ALL_ATTACHED_ENTITIES, 0x2FAA28C16C830F1C);
        assert_eq!(resolve_saddlebag_native("INVENTORY::_INVENTORY_TRANSFER_ITEM"), None);
        for name in SADDLEBAG_SYMBOL_ORDER {
            assert!(resolve_saddlebag_native(name).is_some(), "{name}");
        }
    }

    #[test]
    fn plan_cells_align_with_nativedb_args_for_every_symbol() {
        let cfg = MountConfig::embedded();
        let policy = confirmed_policy("carried_entity");
        let item = (501u64, 601u64);
        let plan = build_plan(&cfg, &policy, Slot::L, "carried_entity:medkit", (11, 22), item)
            .unwrap();
        assert!(plan.confirmed);
        let token = manifest_token("saddlebag_left") as u32 as u64;
        assert_eq!(plan.confirm[0].symbol, "INVENTORY::_INVENTORY_CAN_OBJECT_HAVE_INVENTORY");
        assert_eq!(plan.confirm[0].cells, vec![11, 22]);
        assert_eq!(plan.confirm[1].symbol, "INVENTORY::_INVENTORY_CAN_VEHICLE_HAVE_INVENTORY");
        assert_eq!(plan.confirm[1].cells, vec![11, 22]);
        assert_eq!(plan.attach[0].symbol, "ENTITY::_BLOCK_CARRIABLE_ATTACH_POINT");
        assert_eq!(plan.attach[0].cells, vec![11, 22, token]);
        assert_eq!(plan.attach[1].symbol, "TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT");
        assert_eq!(plan.attach[1].cells, vec![11, 22, 501, 601, 0, 0]);
        assert_eq!(plan.attach[2].symbol, "ENTITY::ATTACH_ENTITY_TO_ENTITY");
        assert_eq!(plan.attach[2].cells.len(), 14);
        assert_eq!(&plan.attach[2].cells[0..5], &[501, 601, 11, 22, 0]);
        assert_eq!(&plan.attach[2].cells[5..9], &[0, 0, 0, 0]);
        assert_eq!(&plan.attach[2].cells[9..14], &[1, 0, 1, 0, 0]);
        assert_eq!(plan.detach[0].symbol, "ENTITY::DETACH_ENTITY");
        assert_eq!(plan.detach[0].cells, vec![501, 601, 0, 0]);
        assert_eq!(plan.detach[1].symbol, "ENTITY::_UNSET_CARRIABLE_ATTACH_POINT");
        assert_eq!(plan.detach[1].cells, vec![11, 22, token]);
        assert_eq!(plan.status[0].symbol, "ENTITY::GET_ENTITY_ATTACHED_TO");
        assert_eq!(plan.status[0].cells, vec![501, 601]);
        assert_eq!(plan.status[1].symbol, "ENTITY::_GET_ALL_ATTACHED_ENTITIES");
        assert_eq!(plan.status[1].cells, vec![11, 22]);
        assert_eq!(plan.attach[0].cells.len(), 3);
        assert_eq!(plan.attach[1].cells.len(), 6);
        assert_eq!(plan.attach[2].cells.len(), 14);
        assert_eq!(plan.detach[0].cells.len(), 4);
        assert_eq!(plan.detach[1].cells.len(), 3);
        assert_eq!(plan.status[0].cells.len(), 2);
        assert_eq!(plan.status[1].cells.len(), 2);
    }

    #[test]
    fn blocked_policy_builds_plan_but_invokes_nothing() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = SaddleBagPolicy::embedded();
        let plan = build_plan(&cfg, &policy, Slot::L, "carried_entity:medkit", (11, 22), (501, 601))
            .unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.backend, Backend::Blocked);
        assert_eq!(plan.confirm.len(), 2);
        assert_eq!(plan.attach.len(), 3);
        assert_eq!(plan.detach.len(), 2);
        assert_eq!(plan.status.len(), 2);
        let mut host = SaddleBagNativeHost::with_config(cfg, (11, 22), recorder).with_item((501, 601));
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::PlanOnly { reason: "backend_unverified" });
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn unconfirmed_signature_blocks_even_verified_policy_with_zero_calls() {
        reset();
        let cfg = unconfirmed_cfg();
        let mounts = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNTS_JSON
            .replace("\"t16_verified\":false", "\"t16_verified\":true")
            .replace("\"backend\":\"unverified\"", "\"backend\":\"carried_entity\"");
        let raw_cfg = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNT_JSON
            .replace("\"signature_confirmed\": true", "\"signature_confirmed\": false");
        let policy = pets_core::api::legacy::saddlebag::MountManifest::parse(&mounts, &raw_cfg)
            .unwrap().bag;
        assert_eq!(policy.backend(), Backend::Blocked);
        let plan = build_plan(&cfg, &policy, Slot::L, "carried_entity:medkit", (11, 22), (501, 601))
            .unwrap();
        assert!(!plan.confirmed);
        let mut host = SaddleBagNativeHost::with_config(cfg, (11, 22), recorder).with_item((501, 601));
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn confirmed_carried_entity_attach_and_detach_use_named_symbols() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder)
            .with_item((501, 601));
        assert_eq!(host.attach(&policy, Slot::R, "carried_entity:medkit"),
            SaddleAttachOutcome::Attached { ent: (501, 601) });
        assert_eq!(recorded_hashes(), vec![
            _BLOCK_CARRIABLE_ATTACH_POINT,
            TASK_PLACE_CARRIED_ENTITY_ON_MOUNT,
            ATTACH_ENTITY_TO_ENTITY,
        ]);
        let rec = recorded();
        assert_eq!(rec[0].1.len(), 3);
        assert_eq!(rec[1].1.len(), 6);
        assert_eq!(rec[2].1.len(), 14);
        assert_eq!(&rec[1].1[..4], &[11, 22, 501, 601]);
        assert_eq!(&rec[2].1[..4], &[501, 601, 11, 22]);
        assert_eq!(rec[0].1[2], manifest_token("saddlebag_right") as u32 as u64);
        let item = SaddleItem { slot: Slot::R, item_id: "carried_entity:medkit".into(), entity: (501, 601) };
        assert!(host.detach(&policy, &item));
        let rec = recorded();
        assert_eq!(rec[3].0, DETACH_ENTITY);
        assert_eq!(rec[3].1, vec![501, 601, 0, 0]);
        assert_eq!(rec[4].0, _UNSET_CARRIABLE_ATTACH_POINT);
        assert_eq!(rec[4].1, vec![11, 22, manifest_token("saddlebag_right") as u32 as u64]);
        assert!(host.attached().is_empty());
    }

    #[test]
    fn backend_a_never_dispatches_inventory_transfer_item() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = confirmed_policy("inventory");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder)
            .with_item((501, 601));
        let caps = pets_core::api::legacy::capability::CapabilityTable::embedded();
        assert!(host.confirm_backend(&caps, "horse", &policy));
        assert_eq!(recorded_hashes(), vec![
            _INVENTORY_CAN_OBJECT_HAVE_INVENTORY, _INVENTORY_CAN_VEHICLE_HAVE_INVENTORY,
        ]);
        assert!(recorded().iter().all(|(_, cells)| cells.len() == 2));
        assert_eq!(host.attach(&policy, Slot::L, "inventory_item:ammo"),
            SaddleAttachOutcome::PlanOnly { reason: "inventory_transfer_unverified" });
        assert_eq!(recorded_hashes().len(), 2, "no transfer native may ever be invoked");
    }

    #[test]
    fn native_failure_and_missing_entity_are_reported() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder)
            .with_item((501, 601));
        FAIL_AT.with(|f| *f.borrow_mut() = Some(TASK_PLACE_CARRIED_ENTITY_ON_MOUNT));
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::Failed { reason: "native_call_failed" });
        reset();
        let mut no_item = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder);
        assert_eq!(no_item.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::Failed { reason: "no_entity_returned" });
        assert!(recorded_hashes().is_empty(), "no native with a zero item entity");
        assert!(host.attached().is_empty());
    }

    #[test]
    fn slot_conflict_reads_only_declared_status_natives_when_confirmed() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg, (11, 22), recorder).with_item((501, 601));
        assert!(host.slot_conflict(&policy, Slot::L));
        assert_eq!(recorded_hashes(), vec![GET_ENTITY_ATTACHED_TO, _GET_ALL_ATTACHED_ENTITIES]);
        assert!(recorded().iter().all(|(_, cells)| cells.len() == 2));
    }

    #[test]
    fn closest_object_query_uses_seven_cells_and_valid_entity() {
        reset();
        let found = closest_object_of_type(recorder, Vec3::make(1.0, 2.0, 3.0), 200, 12345);
        assert_eq!(found, Some((1, 777)));
        let rec = recorded();
        assert_eq!(rec[0].0, GET_CLOSEST_OBJECT_OF_TYPE);
        assert_eq!(rec[0].1.len(), 7);
        assert_eq!(rec[0].1[2], 2.0_f32.to_bits() as u64);
        assert_eq!(rec[0].1[3], 12345);
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(GET_CLOSEST_OBJECT_OF_TYPE));
        assert_eq!(closest_object_of_type(recorder, Vec3::default(), 200, 12345), None);
    }
}
