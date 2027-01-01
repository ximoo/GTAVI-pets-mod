//! VISE host adapter for saddle-bag attach/storage with honest backend semantics.
//!
//! Uses only named generated symbols from `pets_abi::natives`. `INVENTORY::_INVENTORY_TRANSFER_ITEM`
//! is deliberately absent from the symbol resolver and every plan: backend A stays disabled until
//! the real inventory endpoint has passed verification. Backend B attaches real carried entities
//! to declared mount attach points and must be presented as attached carried items, never as a
//! car-trunk inventory. Candidate argument cells are declarative while `signature_confirmed` is
//! false, so no native is invoked in that mode.

use pets_abi::natives::ENTITY::{
    ATTACH_ENTITY_TO_ENTITY, DETACH_ENTITY, GET_ENTITY_ATTACHED_TO,
    _BLOCK_CARRIABLE_ATTACH_POINT, _GET_ALL_ATTACHED_ENTITIES, _UNSET_CARRIABLE_ATTACH_POINT,
};
use pets_abi::natives::INVENTORY::{
    _INVENTORY_CAN_OBJECT_HAVE_INVENTORY, _INVENTORY_CAN_VEHICLE_HAVE_INVENTORY,
};
use pets_abi::natives::TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT;
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::{self, Action, CapabilityState};
use pets_core::api::legacy::mount::MountConfig;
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

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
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

/// Declarative plan construction; returns `None` for any unlisted symbol.
pub fn build_plan(
    cfg: &MountConfig,
    policy: &SaddleBagPolicy,
    slot: Slot,
    item_id: &str,
    carrier: (u64, u64),
) -> Option<SaddleBagCallPlan> {
    let point_token = policy.attach_points.get(&slot)
        .map(|s| manifest_token(s))
        .unwrap_or_default();
    let item_token = manifest_token(item_id);
    let call_cells = vec![
        carrier.0, carrier.1, slot.index() as u64, point_token, item_token,
    ];
    let status_cells = vec![carrier.0, carrier.1, slot.index() as u64, point_token];
    let pack = |declared: &[String], cells: &[u64]| -> Option<Vec<SaddleBagCall>> {
        declared.iter().map(|name| {
            let (symbol, hash) = resolve_saddlebag_native(name)?;
            Some(SaddleBagCall { symbol, hash, cells: cells.to_vec() })
        }).collect()
    };
    Some(SaddleBagCallPlan {
        confirmed: cfg.signature_confirmed && policy.t16_verified
            && policy.backend() != Backend::Blocked,
        backend: policy.backend(),
        confirm: pack(&cfg.saddlebag_confirm_calls, &call_cells)?,
        attach: pack(&cfg.saddlebag_attach_calls, &call_cells)?,
        detach: pack(&cfg.saddlebag_detach_calls, &call_cells)?,
        status: pack(&cfg.saddlebag_status_calls, &status_cells)?,
    })
}

pub struct SaddleBagNativeHost {
    pub cfg: MountConfig,
    invoke: NativeInvoke,
    last_plan: Option<SaddleBagCallPlan>,
    last_reason: &'static str,
    carrier: (u64, u64),
    attached: Vec<(Slot, String, (u64, u64))>,
}

impl SaddleBagNativeHost {
    pub fn embedded(carrier: (u64, u64)) -> Self {
        Self::with_config(MountConfig::embedded(), carrier, production_invoke)
    }

    pub fn with_config(cfg: MountConfig, carrier: (u64, u64), invoke: NativeInvoke) -> Self {
        Self {
            cfg, invoke, last_plan: None, last_reason: "none", carrier, attached: Vec::new(),
        }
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
        let Some(plan) = build_plan(&self.cfg, policy, Slot::L, "", self.carrier) else {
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
        let Some(plan) = build_plan(&self.cfg, policy, slot, "", self.carrier) else {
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
            if result.bool(0) {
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
        let Some(plan) = build_plan(&self.cfg, policy, slot, item_id, self.carrier) else {
            self.last_reason = "unknown_symbol";
            return SaddleAttachOutcome::Failed { reason: "unknown_symbol" };
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return SaddleAttachOutcome::PlanOnly { reason: "signature_unconfirmed" };
        }
        let invoke = self.invoke;
        if backend == Backend::Inventory {
            // Backend A must never touch an unverified inventory transfer native.
            self.last_reason = "inventory_transfer_unverified";
            return SaddleAttachOutcome::PlanOnly { reason: "inventory_transfer_unverified" };
        }
        let mut ent = (0u64, 0u64);
        for call in &plan.attach {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return SaddleAttachOutcome::Failed { reason: "native_call_failed" };
            };
            if !result.bool(0) {
                self.last_reason = "native_call_failed";
                return SaddleAttachOutcome::Failed { reason: "native_call_failed" };
            }
            let e = result.entity();
            if e.a != 0 && e.b != 0 {
                ent = (e.a, e.b);
            }
        }
        if ent.0 == 0 && ent.1 == 0 {
            self.last_reason = "no_entity_returned";
            return SaddleAttachOutcome::Failed { reason: "no_entity_returned" };
        }
        self.attached.push((slot, item_id.to_string(), ent));
        self.last_reason = "attached";
        SaddleAttachOutcome::Attached { ent }
    }

    fn detach(&mut self, policy: &SaddleBagPolicy, item: &SaddleItem) -> bool {
        let Some(plan) = build_plan(&self.cfg, policy, item.slot, &item.item_id, self.carrier)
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
        for call in &plan.detach {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return false;
            };
            if !result.bool(0) {
                self.last_reason = "native_call_failed";
                return false;
            }
        }
        self.attached.retain(|(s, id, _)| *s != item.slot || id != &item.item_id);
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
        static NO_ENTITY: RefCell<bool> = const { RefCell::new(false) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        let no_ent = NO_ENTITY.with(|v| *v.borrow());
        Some(NativeResult::from_vise_returns(&[1, if no_ent { 0 } else { 777 }, 0, 0]))
        // With no_ent=true the first cell stays truthy while the entity pair is (0, 0).
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        NO_ENTITY.with(|v| *v.borrow_mut() = false);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn confirmed_cfg() -> MountConfig {
        let mut cfg = MountConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    fn confirmed_policy(backend: &str) -> SaddleBagPolicy {
        let mounts = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNTS_JSON
            .replace("\"t16_verified\":false", "\"t16_verified\":true")
            .replace("\"backend\":\"unverified\"", &format!("\"backend\":\"{backend}\""));
        let cfg = pets_core::api::legacy::saddlebag::EMBEDDED_MOUNT_JSON
            .replace("\"signature_confirmed\": false", "\"signature_confirmed\": true");
        pets_core::api::legacy::saddlebag::MountManifest::parse(&mounts, &cfg).unwrap().bag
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
    fn blocked_policy_builds_plan_but_invokes_nothing() {
        reset();
        let cfg = MountConfig::embedded();
        let policy = SaddleBagPolicy::embedded();
        let plan = build_plan(&cfg, &policy, Slot::L, "carried_entity:medkit", (11, 22)).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.backend, Backend::Blocked);
        assert_eq!(plan.confirm.len(), 2);
        assert_eq!(plan.attach.len(), 3);
        assert_eq!(plan.detach.len(), 2);
        assert_eq!(plan.status.len(), 2);
        let mut host = SaddleBagNativeHost::with_config(cfg, (11, 22), recorder);
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn confirmed_carried_entity_attach_and_detach_use_named_symbols() {
        reset();
        let cfg = confirmed_cfg();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder);
        assert_eq!(host.attach(&policy, Slot::R, "carried_entity:medkit"),
            SaddleAttachOutcome::Attached { ent: (1, 777) });
        assert_eq!(recorded_hashes(), vec![
            _BLOCK_CARRIABLE_ATTACH_POINT,
            TASK_PLACE_CARRIED_ENTITY_ON_MOUNT,
            ATTACH_ENTITY_TO_ENTITY,
        ]);
        let item = SaddleItem { slot: Slot::R, item_id: "carried_entity:medkit".into(), entity: (1, 777) };
        assert!(host.detach(&policy, &item));
        assert_eq!(recorded_hashes()[3..], [DETACH_ENTITY, _UNSET_CARRIABLE_ATTACH_POINT]);
        assert!(host.attached().is_empty());
    }

    #[test]
    fn backend_a_never_dispatches_inventory_transfer_item() {
        reset();
        let cfg = confirmed_cfg();
        let policy = confirmed_policy("inventory");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder);
        let caps = pets_core::api::legacy::capability::CapabilityTable::embedded();
        assert!(host.confirm_backend(&caps, "horse", &policy));
        assert_eq!(recorded_hashes(), vec![
            _INVENTORY_CAN_OBJECT_HAVE_INVENTORY, _INVENTORY_CAN_VEHICLE_HAVE_INVENTORY,
        ]);
        assert_eq!(host.attach(&policy, Slot::L, "inventory_item:ammo"),
            SaddleAttachOutcome::PlanOnly { reason: "inventory_transfer_unverified" });
        assert_eq!(recorded_hashes().len(), 2, "no transfer native may ever be invoked");
    }

    #[test]
    fn native_failure_and_missing_entity_are_reported() {
        reset();
        let cfg = confirmed_cfg();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg.clone(), (11, 22), recorder);
        FAIL_AT.with(|f| *f.borrow_mut() = Some(TASK_PLACE_CARRIED_ENTITY_ON_MOUNT));
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::Failed { reason: "native_call_failed" });
        reset();
        NO_ENTITY.with(|v| *v.borrow_mut() = true);
        assert_eq!(host.attach(&policy, Slot::L, "carried_entity:medkit"),
            SaddleAttachOutcome::Failed { reason: "no_entity_returned" });
        assert!(host.attached().is_empty());
    }

    #[test]
    fn slot_conflict_reads_only_declared_status_natives_when_confirmed() {
        reset();
        let cfg = confirmed_cfg();
        let policy = confirmed_policy("carried_entity");
        let mut host = SaddleBagNativeHost::with_config(cfg, (11, 22), recorder);
        assert!(host.slot_conflict(&policy, Slot::L));
        assert_eq!(recorded_hashes(), vec![GET_ENTITY_ATTACHED_TO, _GET_ALL_ATTACHED_ENTITIES]);
    }
}
