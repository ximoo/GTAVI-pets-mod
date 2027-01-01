//! VISE host adapter for visual bag carrying (attach to mount bone, carry, detach at a
//! clearance-validated drop point).
//!
//! Only named symbols from `pets_abi::natives` are used; no player-inventory write endpoint
//! exists here. The native profile publishes hash/name/rva only (no argument slot layout),
//! so candidate cells are built declaratively from config and execution is gated on
//! `native_chain.signature_confirmed`. Until slots are confirmed, `build_plan` constructs the
//! plan without invoking any native and no runtime availability is claimed.

use pets_abi::natives::ENTITY::{ATTACH_ENTITY_TO_ENTITY, DETACH_ENTITY};
use pets_abi::VISE_OK;
use pets_core::api::legacy::bag::{
    self, BagConfig, BagState, BagStep, DropSite,
};
use pets_core::api::legacy::capability::CapabilityState;
use pets_core::api::legacy::clearance::{ClearanceProbe, ClearanceThresholds, CM_PER_M};
use pets_native::NativeResult;

use crate::log_line;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const BAG_SYMBOL_ORDER: [&str; 2] = [
    "ENTITY::ATTACH_ENTITY_TO_ENTITY",
    "ENTITY::DETACH_ENTITY",
];

/// Total VM cell counts per declared symbol (`args` in the 1.0.2.1 nativedb).
pub const BAG_SYMBOL_ARGS: [usize; 2] = [14, 4];

/// `ATTACH_ENTITY_TO_ENTITY` boolean toggles (p9, useSoftPinning, collision, isPed) and vertex.
/// Structural defaults; semantics are not behaviour-verified on target.
const ATTACH_TOGGLES: [u64; 4] = [1, 1, 1, 0];
const ATTACH_VERTEX: u64 = 0;

/// `DETACH_ENTITY` boolean toggles (applyVelocity, collideWithWorld).
const DETACH_VELOCITY: u64 = 0;
const DETACH_COLLIDE: u64 = 1;

fn push_vec3_x100(cells: &mut Vec<u64>, v: &[i64; 3]) {
    let x = v[0] as f32 / CM_PER_M;
    let y = v[1] as f32 / CM_PER_M;
    let z = v[2] as f32 / CM_PER_M;
    cells.push(x.to_bits() as u64 | ((y.to_bits() as u64) << 32));
    cells.push(z.to_bits() as u64);
}

fn push_vec3_f32(cells: &mut Vec<u64>, x: f32, y: f32, z: f32) {
    cells.push(x.to_bits() as u64 | ((y.to_bits() as u64) << 32));
    cells.push(z.to_bits() as u64);
}

/// `ENTITY::ATTACH_ENTITY_TO_ENTITY` — args=14: entity(2), entity(2), int bone(1),
/// vector3 pos(2), vector3 rot(2), 4 bools(4), int vertex(1).
pub fn attach_entity_cells(
    bag_ent: (u64, u64),
    pet_ent: (u64, u64),
    bone: u64,
    offset_x100: &[i64; 3],
) -> Vec<u64> {
    let mut c = Vec::with_capacity(14);
    c.push(bag_ent.0);
    c.push(bag_ent.1);
    c.push(pet_ent.0);
    c.push(pet_ent.1);
    c.push(bone);
    push_vec3_x100(&mut c, offset_x100);
    push_vec3_f32(&mut c, 0.0, 0.0, 0.0);
    c.extend_from_slice(&ATTACH_TOGGLES);
    c.push(ATTACH_VERTEX);
    c
}

/// `ENTITY::DETACH_ENTITY` — args=4: entity(2), bool(1), bool(1).
pub fn detach_entity_cells(bag_ent: (u64, u64)) -> Vec<u64> {
    vec![bag_ent.0, bag_ent.1, DETACH_VELOCITY, DETACH_COLLIDE]
}

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash. No bare hashes appear here.
pub fn resolve_bag_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "ENTITY::ATTACH_ENTITY_TO_ENTITY" => Some((BAG_SYMBOL_ORDER[0], ATTACH_ENTITY_TO_ENTITY)),
        "ENTITY::DETACH_ENTITY" => Some((BAG_SYMBOL_ORDER[1], DETACH_ENTITY)),
        _ => None,
    }
}

/// One declarative native call: authoritative symbol, hash and candidate cells in
/// declaration order. Cell arity/slot semantics remain unconfirmed by the profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BagCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BagCallPlan {
    pub confirmed: bool,
    pub calls: Vec<BagCall>,
}

/// Build the candidate call plan from config + observation, without calling natives.
/// Returns `None` if config declares a symbol outside the authoritative whitelist.
pub fn build_plan(
    cfg: &BagConfig,
    bag_ent: (u64, u64),
    pet_ent: (u64, u64),
    bone: u64,
    drop: &DropSite,
) -> Option<BagCallPlan> {
    let _ = drop;
    let mut calls = Vec::with_capacity(cfg.native_calls.len());
    for declared in &cfg.native_calls {
        let (symbol, hash) = resolve_bag_native(declared)?;
        let cells = if symbol == BAG_SYMBOL_ORDER[0] {
            attach_entity_cells(bag_ent, pet_ent, bone, &cfg.attach_offset_x100)
        } else {
            detach_entity_cells(bag_ent)
        };
        calls.push(BagCall { symbol, hash, cells });
    }
    Some(BagCallPlan { confirmed: cfg.signature_confirmed, calls })
}

/// Host-side carrying executor; every planned call is recorded for diagnostics.
pub struct BagHost {
    pub cfg: BagConfig,
    invoke: NativeInvoke,
    last_plan: Vec<BagCall>,
    last_reason: &'static str,
}

impl BagHost {
    pub fn embedded() -> Self {
        Self::with_config(BagConfig::embedded(), production_invoke)
    }

    pub fn with_config(cfg: BagConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke, last_plan: Vec::new(), last_reason: "none" }
    }

    pub fn last_plan(&self) -> &[BagCall] {
        &self.last_plan
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    /// Attach an already-picked-up bag to the declared bone. No native is invoked while
    /// the parameter slots are unconfirmed, and no attached log is emitted in that case.
    pub fn apply_attach(
        &mut self,
        state: &mut BagState,
        pet_ent: (u64, u64),
        bone_name: &str,
        bone: u64,
    ) -> BagStep {
        self.last_reason = "unknown_symbol";
        let Some(bag_ent) = state.carried else {
            self.last_reason = "no_bag";
            return state.fail(self.last_reason);
        };
        let Some(plan) = build_plan(&self.cfg, bag_ent, pet_ent, bone, &DropSite::default()) else {
            let step = state.fail(self.last_reason);
            log_line(&format!("bag: attach rejected reason={}", self.last_reason));
            return step;
        };
        self.last_plan = plan.calls.clone();
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            let step = state.fail(self.last_reason);
            log_line(&format!("bag: attach plan only reason={}", self.last_reason));
            return step;
        }
        let attach = plan.calls.iter()
            .find(|c| c.symbol == BAG_SYMBOL_ORDER[0])
            .expect("declared plan contains attach call");
        let invoke = self.invoke;
        // `ATTACH_ENTITY_TO_ENTITY` has ret=null: VISE_OK (`Some`) is the success signal.
        if invoke(attach.hash, &attach.cells).is_none() {
            self.last_reason = "native_call_failed";
            let step = state.fail(self.last_reason);
            log_line(&format!("bag: attach rejected reason={}", self.last_reason));
            return step;
        }
        self.last_reason = "ready";
        let step = state.attach(bone_name, true);
        for line in &step.logs {
            log_line(line);
        }
        step
    }

    /// Detach at a drop point validated by the shared `clearance` criterion. Clearance
    /// and inventory invariance are checked before the detach native; a rejected drop
    /// leaves the carried reference untouched so the bag never drifts.
    pub fn apply_detach<S: CapabilityState + ?Sized>(
        &mut self,
        probe: &mut dyn ClearanceProbe,
        caps: &S,
        species: &str,
        state: &mut BagState,
        drop: &DropSite,
        inventory_count: usize,
        clearance_cfg: &ClearanceThresholds,
    ) -> BagStep {
        self.last_reason = "unknown_symbol";
        let Some(bag_ent) = state.carried else {
            self.last_reason = "no_bag";
            return state.fail(self.last_reason);
        };
        let Some(plan) = build_plan(&self.cfg, bag_ent, (0, 0), 0, drop) else {
            let step = state.fail(self.last_reason);
            log_line(&format!("bag: detach rejected reason={}", self.last_reason));
            return step;
        };
        self.last_plan = plan.calls.clone();
        let mut begin = state.begin_detach(caps, species, drop, inventory_count);
        if begin.phase != bag::Phase::Detach {
            self.last_reason = begin.reason;
            for line in &begin.logs {
                log_line(line);
            }
            let rejected = bag::log_detached(drop.pos, false);
            log_line(&rejected);
            begin.logs.push(rejected);
            return begin;
        }
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            let step = state.complete_detach(false, inventory_count);
            for line in &step.logs {
                log_line(line);
            }
            return step;
        }

        let mut criterion_logs = Vec::new();
        let legal = bag::detach_clearance(
            probe, caps, species, bag_ent, state.model, drop, clearance_cfg, &mut criterion_logs,
        );
        for line in &criterion_logs {
            log_line(line);
        }
        if !legal {
            self.last_reason = "clearance_rejected";
            let step = state.complete_detach(false, inventory_count);
            for line in &step.logs {
                log_line(line);
            }
            return step;
        }

        let detach = plan.calls.iter()
            .find(|c| c.symbol == BAG_SYMBOL_ORDER[1])
            .expect("declared plan contains detach call");
        let invoke = self.invoke;
        // `DETACH_ENTITY` has ret=null: VISE_OK (`Some`) is the success signal.
        if invoke(detach.hash, &detach.cells).is_none() {
            self.last_reason = "native_call_failed";
            let mut step = state.fail(self.last_reason);
            step.logs.push(bag::log_detached(drop.pos, false));
            log_line(&step.logs[0]);
            return step;
        }
        self.last_reason = "clearance_ok";
        let step = state.complete_detach(true, inventory_count);
        for line in &step.logs {
            log_line(line);
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::bag::{BagCandidate, Phase};
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::clearance::{ShapeHit, Vec3};
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static BOOL_FALSE_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if BOOL_FALSE_AT.with(|f| *f.borrow()) == Some(id) {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        BOOL_FALSE_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    struct FakeProbe {
        loaded: bool,
        ground: Option<(f32, Vec3)>,
        los: bool,
        hit: bool,
        placed: Vec<(u64, u64)>,
    }

    impl FakeProbe {
        fn clear() -> Self {
            Self {
                loaded: true,
                ground: Some((0.0, Vec3::make(0.0, 0.0, 1.0))),
                los: true,
                hit: false,
                placed: Vec::new(),
            }
        }
    }

    impl ClearanceProbe for FakeProbe {
        fn has_collision_loaded(&mut self, _: Vec3) -> bool { self.loaded }
        fn get_safe_coord_for_ped(&mut self, at: Vec3, _: i32) -> Option<Vec3> { Some(at) }
        fn get_ground_z_and_normal(&mut self, _: Vec3) -> Option<(f32, Vec3)> { self.ground }
        fn get_approx_floor(&mut self, _: Vec3) -> Option<f32> { Some(0.0) }
        fn has_entity_clear_los(&mut self, _: (u64, u64), _: Vec3) -> bool { self.los }
        fn get_model_dimensions(&mut self, _: u64) -> Option<(Vec3, Vec3)> { None }
        fn start_shape_test_capsule(&mut self, _: Vec3, _: Vec3, _: f32, _: i32, _: (u64, u64), _: i32) -> i32 { 7 }
        fn get_shape_test_result(&mut self, _: i32) -> Option<ShapeHit> {
            Some(ShapeHit { hit: self.hit, ..ShapeHit::default() })
        }
        fn start_expensive_los(&mut self, _: Vec3, _: Vec3, _: i32, _: (u64, u64), _: i32) -> i32 { 7 }
        fn set_coords_no_offset(&mut self, _: (u64, u64), _: Vec3) {}
        fn place_entity_on_ground(&mut self, ent: (u64, u64)) { self.placed.push(ent); }
        fn set_ped_collision_avoidance_radius(&mut self, _: (u64, u64), _: f32) {}
        fn offset_from(&mut self, _: (u64, u64), offset: Vec3) -> Vec3 { offset }
        fn coords(&mut self, _: (u64, u64)) -> Vec3 { Vec3::default() }
    }

    fn cfg_confirmed() -> BagConfig {
        let mut cfg = BagConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    fn picked(cfg: BagConfig, inventory_count: usize) -> BagState {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(cfg);
        let c = BagCandidate {
            ent: (4097, 8194),
            model: 0x0102030405060708,
            model_name: "duffle_bag_carriable".into(),
            distance_cm: 120.0,
            alive: true,
        };
        st.begin_pickup(&caps, "dog", &[c], inventory_count);
        st
    }

    fn drop_site() -> DropSite {
        DropSite {
            pos: Vec3::make(1.0, 2.0, 0.0),
            from: Vec3::make(0.0, 0.0, 0.0),
            target_interior: 0,
            distance_cm: 120.0,
        }
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(pets_abi::natives::ENTITY::ATTACH_ENTITY_TO_ENTITY, 0x54F86920946442C7);
        assert_eq!(pets_abi::natives::ENTITY::DETACH_ENTITY, 0x4071352C9B321629);
        assert_eq!(resolve_bag_native(BAG_SYMBOL_ORDER[0]).unwrap().1, ATTACH_ENTITY_TO_ENTITY);
        assert_eq!(resolve_bag_native(BAG_SYMBOL_ORDER[1]).unwrap().1, DETACH_ENTITY);
        assert!(resolve_bag_native("ENTITY::DELETE_ENTITY").is_none());
    }

    #[test]
    fn plan_follows_config_order_and_matches_nativedb_args() {
        let cfg = BagConfig::embedded();
        let drop = drop_site();
        let plan = build_plan(&cfg, (4097, 8194), (11, 22), 8192, &drop).unwrap();
        assert!(plan.confirmed);
        assert_eq!(plan.calls.len(), 2);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), BAG_SYMBOL_ORDER);
        assert_eq!(plan.calls[0].hash, ATTACH_ENTITY_TO_ENTITY);
        assert_eq!(plan.calls[0].cells.len(), BAG_SYMBOL_ARGS[0]);
        assert_eq!(&plan.calls[0].cells[0..5], &[4097, 8194, 11, 22, 8192]);
        assert_eq!(&plan.calls[0].cells[7..9], &[0, 0], "zero rotation vector3");
        assert_eq!(&plan.calls[0].cells[9..13], &[1, 1, 1, 0], "attach bool toggles");
        assert_eq!(plan.calls[0].cells[13], 0, "attach vertex cell");
        assert_eq!(plan.calls[1].hash, DETACH_ENTITY);
        assert_eq!(plan.calls[1].cells, vec![4097, 8194, 0, 1]);
        let mut unconfirmed = cfg.clone();
        unconfirmed.signature_confirmed = false;
        assert!(!build_plan(&unconfirmed, (4097, 8194), (11, 22), 8192, &drop).unwrap().confirmed);
    }

    #[test]
    fn unconfirmed_signature_never_invokes_attach_native() {
        reset();
        let mut cfg = BagConfig::embedded();
        cfg.signature_confirmed = false;
        let mut host = BagHost::with_config(cfg.clone(), recorder);
        let mut st = picked(cfg, 3);
        let step = host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        assert_eq!(step.reason, "signature_unconfirmed");
        assert_eq!(st.phase, Phase::Fail);
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_plan().len(), 2);
        assert!(step.logs.is_empty());
    }

    #[test]
    fn unconfirmed_signature_never_invokes_detach_native() {
        reset();
        let mut cfg = BagConfig::embedded();
        cfg.signature_confirmed = false;
        let mut host = BagHost::with_config(cfg.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg, 3);
        st.attach("spine3", true);
        let mut probe = FakeProbe::clear();
        let step = host.apply_detach(&mut probe, &caps, "dog", &mut st, &drop_site(), 3,
            &ClearanceThresholds::embedded());
        assert_eq!(step.logs, ["interact: bag detached at=(1.00,2.00,0.00) clearance=rejected"]);
        assert_eq!(st.carried, Some((4097, 8194)));
        assert!(probe.placed.is_empty());
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "signature_unconfirmed");
    }

    #[test]
    fn confirmed_attach_invokes_named_symbol_and_emits_attached_log() {
        reset();
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let mut st = picked(cfg_confirmed(), 3);
        let step = host.apply_attach(&mut st, (11, 22), "mouth", 4096);
        assert_eq!(step.logs, ["interact: bag attached bone=mouth"]);
        assert_eq!(st.phase, Phase::Carried);
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY]);
        assert_eq!(recorded_hashes().len(), 1);
    }

    #[test]
    fn attach_native_status_failure_never_claims_attached() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ATTACH_ENTITY_TO_ENTITY));
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let mut st = picked(cfg_confirmed(), 3);
        let step = host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        assert_eq!(st.phase, Phase::Fail);
        assert!(step.logs.is_empty());
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY]);
    }

    #[test]
    fn confirmed_detach_after_legal_clearance_emits_ok_log() {
        reset();
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg_confirmed(), 4);
        host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        let mut probe = FakeProbe::clear();
        let step = host.apply_detach(&mut probe, &caps, "dog", &mut st, &drop_site(), 4,
            &ClearanceThresholds::embedded());
        assert_eq!(step.phase, Phase::Done);
        assert_eq!(step.logs, ["interact: bag detached at=(1.00,2.00,0.00) clearance=ok"]);
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY, DETACH_ENTITY]);
        assert_eq!(probe.placed, vec![(4097, 8194)]);
    }

    #[test]
    fn blocked_clearance_never_invokes_detach_or_places_bag() {
        reset();
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg_confirmed(), 4);
        host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        let mut probe = FakeProbe::clear();
        probe.hit = true;
        let step = host.apply_detach(&mut probe, &caps, "dog", &mut st, &drop_site(), 4,
            &ClearanceThresholds::embedded());
        assert_eq!(step.logs, ["interact: bag detached at=(1.00,2.00,0.00) clearance=rejected"]);
        assert_eq!(st.carried, Some((4097, 8194)));
        assert!(probe.placed.is_empty());
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY]);
        assert_eq!(host.last_reason(), "clearance_rejected");
    }

    #[test]
    fn capability_denial_rejects_detach_before_native() {
        reset();
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg_confirmed(), 4);
        host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        let mut probe = FakeProbe::clear();
        let mut drop = drop_site();
        drop.target_interior = 1;
        let step = host.apply_detach(&mut probe, &caps, "bird", &mut st, &drop, 4,
            &ClearanceThresholds::embedded());
        assert!(step.logs.iter().any(|l| l == "interact: bag detached at=(1.00,2.00,0.00) clearance=rejected"));
        assert!(probe.placed.is_empty());
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY]);
    }

    #[test]
    fn inventory_change_forbids_detach_native() {
        reset();
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg_confirmed(), 4);
        host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        let mut probe = FakeProbe::clear();
        let step = host.apply_detach(&mut probe, &caps, "dog", &mut st, &drop_site(), 5,
            &ClearanceThresholds::embedded());
        assert_eq!(step.reason, "inventory_changed");
        assert_eq!(st.carried, Some((4097, 8194)));
        assert!(probe.placed.is_empty());
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY]);
    }

    #[test]
    fn undeclared_symbol_is_rejected_without_native_calls() {
        reset();
        let mut cfg = cfg_confirmed();
        cfg.native_calls[1] = "INVENTORY::UNDECLARED".into();
        let mut host = BagHost::with_config(cfg, recorder);
        let mut st = picked(cfg_confirmed(), 3);
        let step = host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        assert_eq!(step.reason, "unknown_symbol");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn detach_native_failure_never_reports_ok() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(DETACH_ENTITY));
        let mut host = BagHost::with_config(cfg_confirmed(), recorder);
        let caps = CapabilityTable::embedded();
        let mut st = picked(cfg_confirmed(), 4);
        host.apply_attach(&mut st, (11, 22), "spine3", 8192);
        let mut probe = FakeProbe::clear();
        let step = host.apply_detach(&mut probe, &caps, "dog", &mut st, &drop_site(), 4,
            &ClearanceThresholds::embedded());
        assert_eq!(step.reason, "native_call_failed");
        assert_eq!(host.last_reason(), "native_call_failed");
        assert_eq!(recorded_hashes(), vec![ATTACH_ENTITY_TO_ENTITY, DETACH_ENTITY]);
        assert_eq!(step.logs, ["interact: bag detached at=(1.00,2.00,0.00) clearance=rejected"]);
    }
}
