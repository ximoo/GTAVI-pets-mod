//! VISE host adapter for the shared stealth enemy marking chain (§2.5 / §5.6).
//!
//! Applies the discoverable / entity-tag natives from `pets_abi::natives` in the order
//! declared by `config/mark.json`. Every argument cell list is built per symbol from the
//! authoritative 1.0.2.1 signature (`args` / `params` of the nativedb and the typed ViceHook
//! SDK `natives.h`) so the cell count matches the VM contract:
//!
//! - `ENTITY::_HAS_ENTITY_TAG(Entity, int)` / `ENTITY::_ADD_ENTITY_TAG(Entity, int)` -> 3 cells
//! - `PLAYER::_MARK_DISCOVERABLE_KNOWN(int, int, int)` -> 3 int cells
//! - `PLAYER::_MARK_DISCOVERABLE_DISCOVERED(int, int, int)` -> 3 int cells
//!
//! Both discoverable natives return `void` and their three `int` slots carry no published
//! meaning, so the chain stays gated on `native_chain.signature_confirmed` (shipped `false`):
//! while unconfirmed no native is invoked and no substitute marker is ever drawn. Success is
//! only reported after the read-back (`native_chain.readback`) confirms the tag really exists.

use pets_abi::limits::{NEARBY_PED_ENTRY_SIZE, NEARBY_PED_LIST_MAX_CAPACITY};
use pets_abi::natives::{
    CAMERA::IS_GAMEPLAY_CAM_RENDERING,
    ENTITY::{GET_ENTITY_COORDS, GET_ENTITY_HEADING, GET_ENTITY_HEALTH},
    ENTITY::{_ADD_ENTITY_TAG, _HAS_ENTITY_TAG},
    PED::{GET_PED_NEARBY_PEDS, IS_ANY_HOSTILE_PED_NEAR_POINT, IS_PED_DEAD_OR_DYING},
    PLAYER::{_MARK_DISCOVERABLE_DISCOVERED, _MARK_DISCOVERABLE_KNOWN},
};
use pets_abi::VISE_OK;
use pets_core::api::legacy::mark::{MarkConfig, MarkState, MarkTarget};
use pets_native::NativeResult;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
/// Production uses `crate::vise_native_status`; tests inject a deterministic recorder.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const MARK_SYMBOL_ORDER: [&str; 4] = [
    "ENTITY::_HAS_ENTITY_TAG",
    "ENTITY::_ADD_ENTITY_TAG",
    "PLAYER::_MARK_DISCOVERABLE_KNOWN",
    "PLAYER::_MARK_DISCOVERABLE_DISCOVERED",
];

/// `GET_PED_NEARBY_PEDS` list object header: `+0x08` count, `+0x0c` capacity, `+0x10` stride,
/// `+0x28` entries (same layout as `crates/pets-core/src/natives.rs:763`).
const NEARBY_LIST_COUNT_OFFSET: usize = 0x08;
const NEARBY_LIST_SLOTS_OFFSET: usize = 0x0c;
const NEARBY_LIST_STRIDE_OFFSET: usize = 0x10;
const NEARBY_LIST_ENTRIES_OFFSET: usize = 0x28;

/// Centimetres per metre for engine coordinates (unit conversion, not a tunable threshold).
const CM_PER_M: f32 = 100.0;

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash. No bare hashes appear here.
pub fn resolve_mark_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "ENTITY::_HAS_ENTITY_TAG" => Some((MARK_SYMBOL_ORDER[0], _HAS_ENTITY_TAG)),
        "ENTITY::_ADD_ENTITY_TAG" => Some((MARK_SYMBOL_ORDER[1], _ADD_ENTITY_TAG)),
        "PLAYER::_MARK_DISCOVERABLE_KNOWN" => Some((MARK_SYMBOL_ORDER[2], _MARK_DISCOVERABLE_KNOWN)),
        "PLAYER::_MARK_DISCOVERABLE_DISCOVERED" => Some((MARK_SYMBOL_ORDER[3], _MARK_DISCOVERABLE_DISCOVERED)),
        _ => None,
    }
}

/// One declarative native call: authoritative symbol, hash and argument cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkCallPlan {
    pub confirmed: bool,
    pub calls: Vec<MarkCall>,
    /// Post-condition check (`_HAS_ENTITY_TAG`) re-run after the write chain.
    pub readback: MarkCall,
}

/// Argument cells for one symbol, matching the authoritative VM arity.
/// `None` for symbols outside the whitelist.
pub fn mark_cells(symbol: &str, cfg: &MarkConfig, target: &MarkTarget) -> Option<Vec<u64>> {
    match symbol {
        "ENTITY::_HAS_ENTITY_TAG" | "ENTITY::_ADD_ENTITY_TAG" => {
            Some(vec![target.ent.0, target.ent.1, cfg.tag_id])
        }
        // (int, int, int) with no published slot meaning: config-driven placeholders, the
        // whole chain remains `signature_confirmed = false` until T13 confirms them.
        "PLAYER::_MARK_DISCOVERABLE_KNOWN" => Some(vec![cfg.tag_id, cfg.known_flag, 0]),
        "PLAYER::_MARK_DISCOVERABLE_DISCOVERED" => Some(vec![cfg.tag_id, cfg.discovered_flag, 0]),
        _ => None,
    }
}

fn build_call(symbol_name: &str, cfg: &MarkConfig, target: &MarkTarget) -> Option<MarkCall> {
    let (symbol, hash) = resolve_mark_native(symbol_name)?;
    let cells = mark_cells(symbol, cfg, target)?;
    Some(MarkCall { symbol, hash, cells })
}

/// Build the candidate call plan from config + target observation, without calling natives.
/// Returns `None` if config declares a symbol outside the authoritative whitelist.
pub fn build_plan(cfg: &MarkConfig, target: &MarkTarget) -> Option<MarkCallPlan> {
    let mut calls = Vec::with_capacity(cfg.native_calls.len());
    for declared in &cfg.native_calls {
        calls.push(build_call(declared, cfg, target)?);
    }
    let readback = build_call(&cfg.readback_call, cfg, target)?;
    Some(MarkCallPlan { confirmed: cfg.signature_confirmed, calls, readback })
}

fn pack_xy(x: f32, y: f32) -> u64 {
    (x.to_bits() as u64) | ((y.to_bits() as u64) << 32)
}

/// Difference between the origin heading and the direction to `to`, in `[0, 180]` degrees.
fn angle_between_deg(origin_heading_deg: f32, from: (f32, f32), to: (f32, f32)) -> f32 {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let planar = (dx * dx + dy * dy).sqrt();
    if planar <= f32::EPSILON {
        return 0.0;
    }
    // GTA heading: 0 deg = +Y (north), clockwise positive.
    let h = origin_heading_deg.to_radians();
    let fx = -h.sin();
    let fy = h.cos();
    let cos = ((dx * fx + dy * fy) / planar).clamp(-1.0, 1.0);
    cos.acos().to_degrees()
}

/// Host-side marking executor; every attempted call is recorded for diagnostics.
pub struct MarkHost {
    pub cfg: MarkConfig,
    invoke: NativeInvoke,
    last_plan: Vec<MarkCall>,
    last_reason: &'static str,
}

impl MarkHost {
    pub fn embedded() -> Self {
        Self::with_config(MarkConfig::embedded(), production_invoke)
    }

    pub fn with_config(cfg: MarkConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke, last_plan: Vec::new(), last_reason: "none" }
    }

    pub fn last_plan(&self) -> &[MarkCall] {
        &self.last_plan
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    pub fn signature_confirmed(&self) -> bool {
        self.cfg.signature_confirmed
    }

    /// Execute the declared native chain for one already-validated target and return the
    /// design log line. Capability / geometry / cooldown checks belong to `mark::evaluate`.
    /// The returned line is not logged here: the live runner logs whatever it forwards.
    pub fn apply(
        &mut self,
        pet_name: &str,
        target: &MarkTarget,
        now_ms: u64,
        state: &mut MarkState,
    ) -> String {
        self.last_reason = "unknown_symbol";
        let Some(plan) = build_plan(&self.cfg, target) else {
            return state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
        };
        self.last_plan = plan.calls.clone();
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
        }

        let invoke = self.invoke;
        for call in &plan.calls {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
            };
            if call.symbol == MARK_SYMBOL_ORDER[0] && result.bool(0) {
                self.last_reason = "already_tagged";
                return state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
            }
        }
        // The write natives return void, so dispatch alone cannot prove the tag exists.
        // Read the tag back and only report success when the game confirms it.
        let readback_ok = invoke(plan.readback.hash, &plan.readback.cells)
            .map(|r| r.bool(0))
            .unwrap_or(false);
        if !readback_ok {
            self.last_reason = "tag_verify_failed";
            return state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
        }
        self.last_reason = "ready";
        state.record_result(pet_name, target.ent, now_ms, true, self.last_reason)
    }

    /// `CAMERA::IS_GAMEPLAY_CAM_RENDERING()`: false while a script camera renders instead.
    pub fn gameplay_cam_rendering(&self) -> Option<bool> {
        (self.invoke)(IS_GAMEPLAY_CAM_RENDERING, &[]).map(|r| r.bool(0))
    }

    fn entity_coords(&self, ent: (u64, u64)) -> Option<(f32, f32, f32)> {
        let r = (self.invoke)(GET_ENTITY_COORDS, &[ent.0, ent.1, 1])?;
        let (x, y, z) = r.vec3();
        (x.is_finite() && y.is_finite() && z.is_finite()).then_some((x, y, z))
    }

    fn entity_heading(&self, ent: (u64, u64)) -> Option<f32> {
        let h = (self.invoke)(GET_ENTITY_HEADING, &[ent.0, ent.1])?.f32(0);
        h.is_finite().then_some(h)
    }

    fn entity_health(&self, ent: (u64, u64)) -> Option<i64> {
        (self.invoke)(GET_ENTITY_HEALTH, &[ent.0, ent.1]).map(|r| r.i64(0))
    }

    fn ped_dead_or_dying(&self, ent: (u64, u64)) -> Option<bool> {
        (self.invoke)(IS_PED_DEAD_OR_DYING, &[ent.0, ent.1, 0]).map(|r| r.bool(0))
    }

    fn hostile_near_point(&self, reference: (u64, u64), pos: (f32, f32, f32)) -> Option<bool> {
        let radius_m = self.cfg.hostile_probe_radius_cm as f32 / CM_PER_M;
        let cells = [
            reference.0,
            reference.1,
            pack_xy(pos.0, pos.1),
            pos.2.to_bits() as u64,
            radius_m.to_bits() as u64,
        ];
        (self.invoke)(IS_ANY_HOSTILE_PED_NEAR_POINT, &cells).map(|r| r.bool(0))
    }

    /// `PED::GET_PED_NEARBY_PEDS(origin, &list, -1)` with `list` decoded through the bounded
    /// layout check (16-byte entries, count <= capacity <= 4096).
    fn nearby_peds(&self, origin: (u64, u64)) -> Vec<(u64, u64)> {
        let mut list: u64 = 0;
        let cells = [
            origin.0,
            origin.1,
            (&mut list as *mut u64) as usize as u64,
            (-1i64) as u64,
        ];
        if ((self.invoke)(GET_PED_NEARBY_PEDS, &cells)).is_none() || list == 0 {
            return Vec::new();
        }
        // SAFETY: `list` is the game-owned ped-list object written by the synchronous native
        // call. The header is read first; entries are only read when the header advertises
        // the known 16-byte layout with a bounded count, and the read length is derived from
        // that validated count (<= 4096 entries).
        unsafe {
            let base = list as usize as *const u8;
            let count = (base.add(NEARBY_LIST_COUNT_OFFSET) as *const u32).read_unaligned();
            let capacity = (base.add(NEARBY_LIST_SLOTS_OFFSET) as *const u32).read_unaligned();
            let stride = (base.add(NEARBY_LIST_STRIDE_OFFSET) as *const u32).read_unaligned();
            if stride != NEARBY_PED_ENTRY_SIZE
                || count > capacity
                || capacity > NEARBY_PED_LIST_MAX_CAPACITY
            {
                return Vec::new();
            }
            let need = NEARBY_LIST_ENTRIES_OFFSET
                .saturating_add(count as usize * NEARBY_PED_ENTRY_SIZE as usize);
            let bytes = std::slice::from_raw_parts(base, need);
            let word = |off: usize| -> u64 {
                let mut b = [0u8; 8];
                b.copy_from_slice(&bytes[off..off + 8]);
                u64::from_le_bytes(b)
            };
            (0..count as usize)
                .map(|i| {
                    let o = NEARBY_LIST_ENTRIES_OFFSET + i * NEARBY_PED_ENTRY_SIZE as usize;
                    (word(o), word(o + 8))
                })
                .filter(|&(a, b)| a != 0 || b != 0)
                .collect()
        }
    }

    /// Observe every ped near `origin` and describe it for `mark::evaluate`.
    /// Any ped whose liveness / coordinates cannot be read is skipped; hostility comes from
    /// `PED::IS_ANY_HOSTILE_PED_NEAR_POINT(player, ped_pos, hostile_probe_radius_cm)`.
    pub fn probe(
        &self,
        origin: (u64, u64),
        player: (u64, u64),
        pet: Option<(u64, u64)>,
    ) -> Vec<MarkTarget> {
        let (Some(origin_pos), Some(origin_heading)) =
            (self.entity_coords(origin), self.entity_heading(origin))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for ent in self.nearby_peds(origin) {
            if ent == origin || ent == player || Some(ent) == pet {
                continue;
            }
            if self.ped_dead_or_dying(ent) != Some(false) {
                continue;
            }
            let Some(pos) = self.entity_coords(ent) else {
                continue;
            };
            let dx = pos.0 - origin_pos.0;
            let dy = pos.1 - origin_pos.1;
            let dz = pos.2 - origin_pos.2;
            let distance_cm = (dx * dx + dy * dy + dz * dz).sqrt() * CM_PER_M;
            let angle_deg =
                angle_between_deg(origin_heading, (origin_pos.0, origin_pos.1), (pos.0, pos.1));
            let hostile = self.hostile_near_point(player, pos).unwrap_or(false);
            out.push(MarkTarget {
                ent,
                distance_cm,
                angle_deg,
                hp: self.entity_health(ent).unwrap_or(0),
                alive: true,
                hostile,
                target_type: if hostile { "hostile_ped".into() } else { "neutral_ped".into() },
                already_tagged: false,
            });
        }
        out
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
        static DEDUP_HIT: RefCell<bool> = const { RefCell::new(false) };
        static HAS_TAG_CALLS: RefCell<u32> = const { RefCell::new(0) };
        static READBACK_OK: RefCell<bool> = const { RefCell::new(true) };
        static NEARBY_LIST: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static HOSTILE: RefCell<bool> = const { RefCell::new(true) };
        static DEAD_PED: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if id == _HAS_ENTITY_TAG {
            if DEDUP_HIT.with(|d| *d.borrow()) {
                return Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]));
            }
            let n = HAS_TAG_CALLS.with(|c| {
                let v = *c.borrow() + 1;
                *c.borrow_mut() = v;
                v
            });
            // first call is the pre-check (tag absent), later calls are read-backs
            let ok = n > 1 && READBACK_OK.with(|o| *o.borrow());
            return Some(NativeResult::from_vise_returns(&[ok as u64, 0, 0, 0]));
        }
        if id == GET_PED_NEARBY_PEDS {
            let list = NEARBY_LIST.with(|l| {
                let b = l.borrow();
                if b.is_empty() { 0u64 } else { b.as_ptr() as usize as u64 }
            });
            if let Some(slot) = args.get(2) {
                // SAFETY: the caller passed `&mut list` as `args[2]`.
                unsafe { *(*slot as usize as *mut u64) = list };
            }
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == GET_ENTITY_COORDS {
            let (x, y, z) = match args[0] {
                0xAAAA => (0.0f32, 5.0f32, 0.0f32),
                0xBBBB => (0.0f32, 40.0f32, 0.0f32),
                _ => (0.0f32, 0.0f32, 0.0f32),
            };
            let xy = (x.to_bits() as u64) | ((y.to_bits() as u64) << 32);
            return Some(NativeResult::from_vise_returns(&[xy, z.to_bits() as u64, 0, 0]));
        }
        if id == GET_ENTITY_HEADING {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == GET_ENTITY_HEALTH {
            return Some(NativeResult::from_vise_returns(&[100, 0, 0, 0]));
        }
        if id == IS_PED_DEAD_OR_DYING {
            let dead = DEAD_PED.with(|d| *d.borrow()) == Some(args[0]);
            return Some(NativeResult::from_vise_returns(&[dead as u64, 0, 0, 0]));
        }
        if id == IS_ANY_HOSTILE_PED_NEAR_POINT {
            let h = HOSTILE.with(|h| *h.borrow());
            return Some(NativeResult::from_vise_returns(&[h as u64, 0, 0, 0]));
        }
        if id == IS_GAMEPLAY_CAM_RENDERING {
            return Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        DEDUP_HIT.with(|d| *d.borrow_mut() = false);
        HAS_TAG_CALLS.with(|c| *c.borrow_mut() = 0);
        READBACK_OK.with(|o| *o.borrow_mut() = true);
        NEARBY_LIST.with(|l| l.borrow_mut().clear());
        HOSTILE.with(|h| *h.borrow_mut() = true);
        DEAD_PED.with(|d| *d.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn recorded_calls() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    /// Build a fake `GET_PED_NEARBY_PEDS` list object: header (count/capacity/stride) + entries.
    fn ped_list(peds: &[(u64, u64)]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x28 + peds.len() * 16];
        bytes[0x08..0x0c].copy_from_slice(&(peds.len() as u32).to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(peds.len() as u32 + 4).to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&16u32.to_le_bytes());
        for (i, &(a, b)) in peds.iter().enumerate() {
            let o = 0x28 + i * 16;
            bytes[o..o + 8].copy_from_slice(&a.to_le_bytes());
            bytes[o + 8..o + 16].copy_from_slice(&b.to_le_bytes());
        }
        bytes
    }

    fn sample() -> MarkTarget {
        MarkTarget {
            ent: (4097, 8194),
            distance_cm: 350.0,
            angle_deg: 8.0,
            hp: 80,
            alive: true,
            hostile: true,
            target_type: "hostile_ped".into(),
            already_tagged: false,
        }
    }

    fn confirmed_cfg() -> MarkConfig {
        let mut cfg = MarkConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(pets_abi::natives::ENTITY::_HAS_ENTITY_TAG, 0x2E3C18BC20C353DB);
        assert_eq!(pets_abi::natives::ENTITY::_ADD_ENTITY_TAG, 0xCB597BC119FC3BCE);
        assert_eq!(pets_abi::natives::PLAYER::_MARK_DISCOVERABLE_KNOWN, 0xC4ED6B529523720E);
        assert_eq!(pets_abi::natives::PLAYER::_MARK_DISCOVERABLE_DISCOVERED, 0x99F1DCCA3222B48B);
        assert_eq!(resolve_mark_native("ENTITY::_HAS_ENTITY_TAG").unwrap().1, _HAS_ENTITY_TAG);
        assert_eq!(resolve_mark_native("ENTITY::_ADD_ENTITY_TAG").unwrap().1, _ADD_ENTITY_TAG);
        assert_eq!(resolve_mark_native("PLAYER::_MARK_DISCOVERABLE_KNOWN").unwrap().1,
            _MARK_DISCOVERABLE_KNOWN);
        assert_eq!(resolve_mark_native("PLAYER::_MARK_DISCOVERABLE_DISCOVERED").unwrap().1,
            _MARK_DISCOVERABLE_DISCOVERED);
        assert!(resolve_mark_native("ENTITY::DELETE_ENTITY").is_none());
    }

    #[test]
    fn plan_cells_match_authoritative_arity_per_symbol() {
        let cfg = MarkConfig::embedded();
        let plan = build_plan(&cfg, &sample()).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.calls.len(), 4);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), MARK_SYMBOL_ORDER);
        assert_eq!(plan.calls.iter().map(|c| c.hash).collect::<Vec<_>>(), vec![
            _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
            _MARK_DISCOVERABLE_DISCOVERED,
        ]);
        // args: _HAS_ENTITY_TAG=3 [entity,int], _ADD_ENTITY_TAG=3 [entity,int]
        assert_eq!(plan.calls[0].cells, vec![4097, 8194, cfg.tag_id]);
        assert_eq!(plan.calls[1].cells, vec![4097, 8194, cfg.tag_id]);
        // args: _MARK_DISCOVERABLE_* = 3 ints each
        assert_eq!(plan.calls[2].cells, vec![cfg.tag_id, cfg.known_flag, 0]);
        assert_eq!(plan.calls[3].cells, vec![cfg.tag_id, cfg.discovered_flag, 0]);
        for call in plan.calls.iter().chain(std::iter::once(&plan.readback)) {
            assert_eq!(call.cells.len(), 3, "{} arity", call.symbol);
        }
        assert_eq!(plan.readback.symbol, MARK_SYMBOL_ORDER[0]);
        assert_eq!(plan.readback.cells, vec![4097, 8194, cfg.tag_id]);
    }

    #[test]
    fn unconfirmed_signature_never_invokes_a_native() {
        reset();
        let mut host = MarkHost::with_config(MarkConfig::embedded(), recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_plan().len(), 4, "plan is still constructed declaratively");
        assert!(!state.is_tagged((4097, 8194)));
    }

    #[test]
    fn confirmed_chain_invokes_named_symbols_in_order_with_readback() {
        reset();
        let mut host = MarkHost::with_config(confirmed_cfg(), recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=1");
        assert_eq!(recorded_hashes(), vec![
            _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
            _MARK_DISCOVERABLE_DISCOVERED, _HAS_ENTITY_TAG,
        ]);
        let calls = recorded_calls();
        assert_eq!(calls[0].1, vec![4097, 8194, 73481291]);
        assert_eq!(calls[1].1, vec![4097, 8194, 73481291]);
        assert_eq!(calls[2].1, vec![73481291, 1, 0]);
        assert_eq!(calls[3].1, vec![73481291, 1, 0]);
        assert_eq!(calls[4].1, vec![4097, 8194, 73481291]);
        assert!(state.is_tagged((4097, 8194)));
        assert_eq!(state.last_attempt.as_ref().unwrap().reason, "ready");
    }

    #[test]
    fn native_dedup_hit_short_circuits_before_any_tag_write() {
        reset();
        DEDUP_HIT.with(|d| *d.borrow_mut() = true);
        let mut host = MarkHost::with_config(confirmed_cfg(), recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=already_tagged");
        assert_eq!(recorded_hashes(), vec![_HAS_ENTITY_TAG]);
        assert!(!state.is_tagged((4097, 8194)));
    }

    #[test]
    fn readback_without_tag_is_never_reported_as_success() {
        reset();
        READBACK_OK.with(|o| *o.borrow_mut() = false);
        let mut host = MarkHost::with_config(confirmed_cfg(), recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=tag_verify_failed");
        assert_eq!(recorded_hashes().len(), 5);
        assert!(!state.is_tagged((4097, 8194)));
        assert_eq!(host.last_reason(), "tag_verify_failed");
    }

    #[test]
    fn native_status_failure_is_reported_without_poisoning_dedup() {
        for (hash, expected) in [
            (_ADD_ENTITY_TAG, vec![_HAS_ENTITY_TAG, _ADD_ENTITY_TAG]),
            (_MARK_DISCOVERABLE_KNOWN, vec![_HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN]),
            (_MARK_DISCOVERABLE_DISCOVERED, vec![
                _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
                _MARK_DISCOVERABLE_DISCOVERED,
            ]),
        ] {
            reset();
            FAIL_AT.with(|f| *f.borrow_mut() = Some(hash));
            let mut host = MarkHost::with_config(confirmed_cfg(), recorder);
            let mut state = MarkState::default();
            let line = host.apply("Mimi", &sample(), 1000, &mut state);
            assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=native_call_failed");
            assert_eq!(recorded_hashes(), expected);
            assert!(!state.is_tagged((4097, 8194)));
            assert_eq!(host.last_reason(), "native_call_failed");
        }
    }

    #[test]
    fn undeclared_symbol_is_rejected_without_native_calls() {
        reset();
        let mut cfg = confirmed_cfg();
        cfg.native_calls[2] = "ENTITY::UNKNOWN_MARK".into();
        let mut host = MarkHost::with_config(cfg, recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=unknown_symbol");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn undeclared_readback_is_rejected_without_native_calls() {
        reset();
        let mut cfg = confirmed_cfg();
        cfg.readback_call = "ENTITY::UNKNOWN_READBACK".into();
        let mut host = MarkHost::with_config(cfg, recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=unknown_symbol");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn tag_and_flags_are_config_driven() {
        let mut cfg = confirmed_cfg();
        cfg.tag_id = 424242;
        cfg.known_flag = 7;
        cfg.discovered_flag = 9;
        let plan = build_plan(&cfg, &sample()).unwrap();
        assert_eq!(plan.calls[1].cells[2], 424242);
        assert_eq!(plan.calls[2].cells, vec![424242, 7, 0]);
        assert_eq!(plan.calls[3].cells, vec![424242, 9, 0]);
    }

    #[test]
    fn core_decision_and_host_apply_share_one_capability_gate() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = confirmed_cfg();
        let mut state = MarkState::default();
        let mut host = MarkHost::with_config(cfg.clone(), recorder);
        let candidates = [sample()];

        let denied = pets_core::api::legacy::mark::evaluate(
            &caps, &cfg, &state, "Rex", "dog", &candidates, 1000);
        assert_eq!(denied.logs[0],
            "capability: denied species=dog action=stealth_mark reason=no_stealth_mark");
        assert!(denied.target.is_none());
        assert!(recorded_hashes().is_empty(), "denial never reaches the natives");

        for (i, (species, ent)) in [("cat", (4097, 8194)), ("bird", (4100, 8200))]
            .into_iter().enumerate()
        {
            reset();
            let now_ms = 1000 + (i as u64) * 2000;
            let mut t = sample();
            t.ent = ent;
            let decision = pets_core::api::legacy::mark::evaluate(
                &caps, &cfg, &state, "Mimi", species, &[t], now_ms);
            let target = decision.target.expect("allowed species reaches native chain");
            assert_eq!(host.apply("Mimi", &target, now_ms, &mut state),
                format!("stealth: mark pet=Mimi target={},{} ok=1", ent.0, ent.1));
            assert_eq!(recorded_hashes().len(), 5);
        }
    }

    #[test]
    fn probe_reads_nearby_list_and_describes_hostile_in_cone() {
        reset();
        // origin pet (0x100, 0x200) at (0,0) heading 0 (+Y); ped 0xAAAA at (0,5) hostile,
        // ped 0xBBBB at (0,40) beyond max_distance_cm.
        NEARBY_LIST.with(|l| {
            *l.borrow_mut() = ped_list(&[(0xAAAA, 1), (0xBBBB, 1), (0x100, 0x200), (0, 0)]);
        });
        let host = MarkHost::with_config(confirmed_cfg(), recorder);
        let out = host.probe((0x100, 0x200), (0x50, 0x60), Some((0x100, 0x200)));
        assert_eq!(out.len(), 2, "origin/pet/zero entries are skipped");
        assert_eq!(out[0].ent, (0xAAAA, 1));
        assert!((out[0].distance_cm - 500.0).abs() < 0.01);
        assert!(out[0].angle_deg.abs() < 0.01);
        assert!(out[0].hostile);
        assert_eq!(out[0].target_type, "hostile_ped");
        assert_eq!(out[0].hp, 100);
        assert_eq!(out[1].ent, (0xBBBB, 1));
        assert!((out[1].distance_cm - 4000.0).abs() < 0.01);
        // GET_PED_NEARBY_PEDS must be called with exactly 4 cells [ent.a, ent.b, &list, -1]
        let nearby = recorded_calls().into_iter().find(|(id, _)| *id == GET_PED_NEARBY_PEDS).unwrap();
        assert_eq!(nearby.1.len(), 4);
        assert_eq!(nearby.1[0], 0x100);
        assert_eq!(nearby.1[1], 0x200);
        assert_eq!(nearby.1[3], u64::MAX);
        let find = |id: u64| recorded_calls().into_iter().find(|(h, _)| *h == id).unwrap().1;
        assert_eq!(find(GET_ENTITY_HEADING).len(), 2);
        assert_eq!(find(GET_ENTITY_HEALTH).len(), 2);
        assert_eq!(find(IS_PED_DEAD_OR_DYING).len(), 3);
        assert_eq!(find(GET_ENTITY_COORDS).len(), 3);
        assert_eq!(find(IS_ANY_HOSTILE_PED_NEAR_POINT).len(), 5);
        assert_eq!(find(IS_ANY_HOSTILE_PED_NEAR_POINT)[0], 0x50);
        assert_eq!(find(IS_ANY_HOSTILE_PED_NEAR_POINT)[1], 0x60);
    }

    #[test]
    fn probe_skips_dead_peds_and_unverified_hostility_is_not_hostile() {
        reset();
        NEARBY_LIST.with(|l| *l.borrow_mut() = ped_list(&[(0xAAAA, 1)]));
        DEAD_PED.with(|d| *d.borrow_mut() = Some(0xAAAA));
        let host = MarkHost::with_config(confirmed_cfg(), recorder);
        assert!(host.probe((0x100, 0x200), (0x50, 0x60), None).is_empty());

        reset();
        HOSTILE.with(|h| *h.borrow_mut() = false);
        NEARBY_LIST.with(|l| *l.borrow_mut() = ped_list(&[(0xAAAA, 1)]));
        let host = MarkHost::with_config(confirmed_cfg(), recorder);
        let out = host.probe((0x100, 0x200), (0x50, 0x60), None);
        assert_eq!(out.len(), 1);
        assert!(!out[0].hostile);
        assert_eq!(out[0].target_type, "neutral_ped");
    }

    #[test]
    fn probe_rejects_unknown_list_layout_without_reading_entries() {
        reset();
        NEARBY_LIST.with(|l| {
            let mut bytes = ped_list(&[(0xAAAA, 1)]);
            bytes[0x10..0x14].copy_from_slice(&8u32.to_le_bytes());
            *l.borrow_mut() = bytes;
        });
        let host = MarkHost::with_config(confirmed_cfg(), recorder);
        assert!(host.probe((0x100, 0x200), (0x50, 0x60), None).is_empty());
    }

    #[test]
    fn gameplay_cam_rendering_probe_uses_zero_cells() {
        reset();
        let host = MarkHost::with_config(confirmed_cfg(), recorder);
        assert_eq!(host.gameplay_cam_rendering(), Some(true));
        let calls = recorded_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, IS_GAMEPLAY_CAM_RENDERING);
        assert!(calls[0].1.is_empty());
    }

    #[test]
    fn angle_helper_matches_heading_orientation() {
        assert!(angle_between_deg(0.0, (0.0, 0.0), (0.0, 5.0)).abs() < 0.01);
        assert!((angle_between_deg(0.0, (0.0, 0.0), (5.0, 0.0)) - 90.0).abs() < 0.01);
        assert!((angle_between_deg(0.0, (0.0, 0.0), (0.0, -5.0)) - 180.0).abs() < 0.01);
        assert_eq!(angle_between_deg(0.0, (1.0, 1.0), (1.0, 1.0)), 0.0);
        let xy = pack_xy(1.5, -2.5);
        assert_eq!(f32::from_bits(xy as u32), 1.5);
        assert_eq!(f32::from_bits((xy >> 32) as u32), -2.5);
    }
}
