//! VISE host adapter for the shared stealth enemy marking chain (§2.5 / §5.6).
//!
//! Applies real discoverable / entity-tag natives from `pets_abi::natives` in the order
//! declared by `config/mark.json`. The 1.0.2.1 native profile publishes hash/name/rva only
//! (no argument slot layout), so candidate cells are built declaratively from config values
//! and execution is gated on `native_chain.signature_confirmed`. Calibration of slot order
//! and arity is a runtime-config step; until confirmed no native is invoked and no
//! substitute marker is ever drawn.

use pets_abi::natives::{
    ENTITY::_ADD_ENTITY_TAG, ENTITY::_HAS_ENTITY_TAG,
    PLAYER::_MARK_DISCOVERABLE_DISCOVERED, PLAYER::_MARK_DISCOVERABLE_KNOWN,
};
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::CapabilityTable;
use pets_core::api::legacy::mark::{evaluate, MarkConfig, MarkState, MarkTarget};
use pets_native::NativeResult;

use crate::log_line;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
/// Production uses `crate::vise_native_status`; tests inject a deterministic recorder.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const MARK_SYMBOL_ORDER: [&str; 4] = [
    "ENTITY::_HAS_ENTITY_TAG",
    "ENTITY::_ADD_ENTITY_TAG",
    "PLAYER::_MARK_DISCOVERABLE_KNOWN",
    "PLAYER::_MARK_DISCOVERABLE_DISCOVERED",
];

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}
// A VISE_OK status proves dispatch only; `apply` also requires a truthy return cell from
// every write native before it may claim `ok=1` or insert the target into the dedup set.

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

/// One declarative native call: authoritative symbol, hash and candidate cells in
/// declaration order. Cell arity/slot semantics remain unconfirmed by the profile.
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
}

/// Build the candidate call plan from config + target observation, without calling natives.
/// Returns `None` if config declares a symbol outside the authoritative whitelist.
pub fn build_plan(cfg: &MarkConfig, target: &MarkTarget) -> Option<MarkCallPlan> {
    let mut calls = Vec::with_capacity(cfg.native_calls.len());
    for declared in &cfg.native_calls {
        let (symbol, hash) = resolve_mark_native(declared)?;
        let flag = match symbol {
            "PLAYER::_MARK_DISCOVERABLE_KNOWN" => cfg.known_flag,
            "PLAYER::_MARK_DISCOVERABLE_DISCOVERED" => cfg.discovered_flag,
            _ => 0,
        };
        calls.push(MarkCall {
            symbol,
            hash,
            cells: vec![target.ent.0, target.ent.1, cfg.tag_id, flag],
        });
    }
    Some(MarkCallPlan { confirmed: cfg.signature_confirmed, calls })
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

    /// Execute the declared native chain for one already-validated target and return the
    /// design log line. Capability / geometry / cooldown checks belong to `mark::evaluate`.
    pub fn apply(
        &mut self,
        pet_name: &str,
        target: &MarkTarget,
        now_ms: u64,
        state: &mut MarkState,
    ) -> String {
        self.last_reason = "unknown_symbol";
        let Some(plan) = build_plan(&self.cfg, target) else {
            let line = state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
            log_line(&line);
            return line;
        };
        self.last_plan = plan.calls.clone();
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            let line = state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
            log_line(&line);
            return line;
        }

        let invoke = self.invoke;
        for call in &plan.calls {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                let line = state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
                log_line(&line);
                return line;
            };
            if call.symbol == MARK_SYMBOL_ORDER[0] {
                if result.bool(0) {
                    self.last_reason = "already_tagged";
                    let line = state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
                    log_line(&line);
                    return line;
                }
            } else if !result.bool(0) {
                self.last_reason = "native_call_failed";
                let line = state.record_result(pet_name, target.ent, now_ms, false, self.last_reason);
                log_line(&line);
                return line;
            }
        }
        self.last_reason = "ready";
        let line = state.record_result(pet_name, target.ent, now_ms, true, self.last_reason);
        log_line(&line);
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static BOOL_FALSE_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static DEDUP_HIT: RefCell<bool> = const { RefCell::new(false) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if BOOL_FALSE_AT.with(|f| *f.borrow()) == Some(id) {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        let hit = DEDUP_HIT.with(|d| *d.borrow());
        if id == _HAS_ENTITY_TAG {
            return Some(NativeResult::from_vise_returns(&[hit as u64, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        BOOL_FALSE_AT.with(|f| *f.borrow_mut() = None);
        DEDUP_HIT.with(|d| *d.borrow_mut() = false);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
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
    fn plan_follows_config_order_and_declares_no_assumed_signature() {
        let cfg = MarkConfig::embedded();
        let plan = build_plan(&cfg, &sample()).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.calls.len(), 4);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), MARK_SYMBOL_ORDER);
        assert_eq!(plan.calls.iter().map(|c| c.hash).collect::<Vec<_>>(), vec![
            _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
            _MARK_DISCOVERABLE_DISCOVERED,
        ]);
        assert_eq!(plan.calls[0].cells, vec![4097, 8194, cfg.tag_id, 0]);
        assert_eq!(plan.calls[2].cells, vec![4097, 8194, cfg.tag_id, cfg.known_flag]);
        assert_eq!(plan.calls[3].cells, vec![4097, 8194, cfg.tag_id, cfg.discovered_flag]);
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
    fn confirmed_chain_invokes_four_named_symbols_in_order() {
        reset();
        DEDUP_HIT.with(|d| *d.borrow_mut() = false);
        let mut host = MarkHost::with_config(confirmed_cfg(), recorder);
        let mut state = MarkState::default();
        let line = host.apply("Mimi", &sample(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=1");
        assert_eq!(recorded_hashes(), vec![
            _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
            _MARK_DISCOVERABLE_DISCOVERED,
        ]);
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
    fn false_bool_from_each_write_native_is_reported_without_poisoning_dedup() {
        for (hash, expected) in [
            (_ADD_ENTITY_TAG, vec![_HAS_ENTITY_TAG, _ADD_ENTITY_TAG]),
            (_MARK_DISCOVERABLE_KNOWN, vec![_HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN]),
            (_MARK_DISCOVERABLE_DISCOVERED, vec![
                _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
                _MARK_DISCOVERABLE_DISCOVERED,
            ]),
        ] {
            reset();
            BOOL_FALSE_AT.with(|f| *f.borrow_mut() = Some(hash));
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
    fn tag_and_flags_are_config_driven() {
        let mut cfg = confirmed_cfg();
        cfg.tag_id = 424242;
        cfg.known_flag = 7;
        cfg.discovered_flag = 9;
        let plan = build_plan(&cfg, &sample()).unwrap();
        assert_eq!(plan.calls[1].cells[2], 424242);
        assert_eq!(plan.calls[2].cells[3], 7);
        assert_eq!(plan.calls[3].cells[3], 9);
    }

    #[test]
    fn core_decision_and_host_apply_share_one_capability_gate() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = confirmed_cfg();
        let mut state = MarkState::default();
        let mut host = MarkHost::with_config(cfg.clone(), recorder);
        let candidates = [sample()];

        let denied = evaluate(&caps, &cfg, &state, "Rex", "dog", &candidates, 1000);
        assert_eq!(denied.logs[0],
            "capability: denied species=dog action=stealth_mark reason=no_stealth_mark");
        assert!(denied.target.is_none());

        for (i, (species, ent)) in [("cat", (4097, 8194)), ("bird", (4100, 8200))]
            .into_iter().enumerate()
        {
            let now_ms = 1000 + (i as u64) * 2000;
            let mut t = sample();
            t.ent = ent;
            let decision = evaluate(&caps, &cfg, &state, "Mimi", species, &[t], now_ms);
            let target = decision.target.expect("allowed species reaches native chain");
            assert_eq!(host.apply("Mimi", &target, now_ms, &mut state),
                format!("stealth: mark pet=Mimi target={},{} ok=1", ent.0, ent.1));
        }
        assert_eq!(recorded_hashes().len(), 8);
    }
}
