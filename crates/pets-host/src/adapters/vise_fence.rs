//! VISE host adapter for the honest carry-back + fence hint / escort chain (§5.3).
//!
//! Blip and marker calls use only named symbols from `pets_abi::natives`. The 1.0.2.1
//! profile publishes hash/name/rva without argument-slot layouts, so candidate cells are
//! built declaratively from `config/fence.json` and execution is gated on
//! `native_plan.signature_confirmed` plus `fences.coordinates_confirmed`. Until both are
//! confirmed on target no native is invoked and no blip is claimed. The player performs
//! the sale through the native game flow; this adapter never touches currency.

use pets_abi::natives::{
    GRAPHICS::{_CREATE_MARKER, _REMOVE_MARKER},
    MAP::{BLIP_ADD_FOR_COORDS, REMOVE_BLIP, SET_BLIP_COORDS},
};
use pets_abi::VISE_OK;
use pets_core::api::legacy::fence::{
    hint_log, FenceConfig, FenceState, NearestFence, FENCE_SCHEMA_VERSION,
};
use pets_native::NativeResult;

use crate::log_line;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const FENCE_SYMBOL_ORDER: [&str; 5] = [
    "MAP::BLIP_ADD_FOR_COORDS",
    "MAP::SET_BLIP_COORDS",
    "MAP::REMOVE_BLIP",
    "GRAPHICS::_CREATE_MARKER",
    "GRAPHICS::_REMOVE_MARKER",
];

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash. No bare hashes appear here.
pub fn resolve_fence_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "MAP::BLIP_ADD_FOR_COORDS" => Some((FENCE_SYMBOL_ORDER[0], BLIP_ADD_FOR_COORDS)),
        "MAP::SET_BLIP_COORDS" => Some((FENCE_SYMBOL_ORDER[1], SET_BLIP_COORDS)),
        "MAP::REMOVE_BLIP" => Some((FENCE_SYMBOL_ORDER[2], REMOVE_BLIP)),
        "GRAPHICS::_CREATE_MARKER" => Some((FENCE_SYMBOL_ORDER[3], _CREATE_MARKER)),
        "GRAPHICS::_REMOVE_MARKER" => Some((FENCE_SYMBOL_ORDER[4], _REMOVE_MARKER)),
        _ => None,
    }
}

/// One declarative native call: authoritative symbol, generated hash and candidate cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceCallPlan {
    pub confirmed: bool,
    pub calls: Vec<FenceCall>,
}

const FENCE_HINT_SYMBOLS: [&str; 3] = [
    "MAP::BLIP_ADD_FOR_COORDS",
    "MAP::SET_BLIP_COORDS",
    "GRAPHICS::_CREATE_MARKER",
];

fn cells_for(symbol: &str, nearest: &NearestFence, cfg: &FenceConfig) -> Vec<u64> {
    // Preserve signed coordinates as two's-complement 64-bit cell bit patterns.
    let [x, y, z] = nearest.point.coords_cm.map(|v| (v as i64) as u64);
    match symbol {
        "MAP::BLIP_ADD_FOR_COORDS" => vec![x, y, z, cfg.display.blip_sprite],
        "MAP::SET_BLIP_COORDS" => vec![x, y, z, cfg.display.marker_id],
        "MAP::REMOVE_BLIP" | "GRAPHICS::_REMOVE_MARKER" => vec![cfg.display.marker_id],
        "GRAPHICS::_CREATE_MARKER" => vec![x, y, z, cfg.display.marker_type],
        _ => Vec::new(),
    }
}

fn build_declared_plan(
    cfg: &FenceConfig,
    declared: &[String],
    nearest: Option<&NearestFence>,
) -> Option<FenceCallPlan> {
    let mut calls = Vec::with_capacity(declared.len());
    for symbol in declared {
        let (symbol, hash) = resolve_fence_native(symbol)?;
        let cells = match nearest {
            Some(n) => cells_for(symbol, n, cfg),
            None => vec![cfg.display.marker_id],
        };
        calls.push(FenceCall { symbol, hash, cells });
    }
    let confirmed = cfg.native_plan.signature_confirmed
        && (!declared.iter().any(|s| FENCE_HINT_SYMBOLS.contains(&s.as_str()))
            || cfg.coordinates_confirmed);
    Some(FenceCallPlan { confirmed, calls })
}

/// Candidate hint plan in declared order (blip calls then marker calls) without invoking natives.
pub fn build_hint_plan(cfg: &FenceConfig, nearest: &NearestFence) -> Option<FenceCallPlan> {
    let mut declared = cfg.native_plan.blip_calls.clone();
    declared.extend(cfg.native_plan.marker_calls.iter().cloned());
    build_declared_plan(cfg, &declared, Some(nearest))
}

/// Candidate cleanup plan for the blip / marker owned by this hint.
pub fn build_clear_plan(cfg: &FenceConfig) -> Option<FenceCallPlan> {
    build_declared_plan(cfg, &cfg.native_plan.clear_calls, None)
}

/// Host-side hint executor; every attempted call is recorded for diagnostics.
pub struct FenceHost {
    pub cfg: FenceConfig,
    invoke: NativeInvoke,
    last_plan: Vec<FenceCall>,
    last_reason: &'static str,
}

impl FenceHost {
    pub fn embedded() -> Self {
        Self::with_config(FenceConfig::embedded(), production_invoke)
    }

    pub fn with_config(cfg: FenceConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke, last_plan: Vec::new(), last_reason: "none" }
    }

    pub fn last_plan(&self) -> &[FenceCall] {
        &self.last_plan
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    /// Apply the declared blip / marker chain for one already-selected nearest fence.
    /// Emits `interact: fence hint nearest=<name> dist=<m> blip=<0|1>`; `blip=1` only
    /// after every confirmed native call succeeded.
    pub fn apply_hint(
        &mut self,
        state: &mut FenceState,
        nearest: Option<&NearestFence>,
    ) -> Option<String> {
        let Some(nearest) = nearest else {
            state.set_blip(false);
            self.last_reason = "no_fence";
            return None;
        };
        self.last_reason = "unknown_symbol";
        let Some(plan) = build_hint_plan(&self.cfg, nearest) else {
            state.set_blip(false);
            let line = hint_log(nearest, false);
            log_line(&line);
            return Some(line);
        };
        self.last_plan = plan.calls.clone();
        let blip = if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            false
        } else {
            let invoke = self.invoke;
            let mut ok = true;
            for call in &plan.calls {
                let Some(result) = invoke(call.hash, &call.cells) else {
                    ok = false;
                    break;
                };
                if !result.bool(0) {
                    ok = false;
                    break;
                }
            }
            self.last_reason = if ok { "ready" } else { "native_call_failed" };
            ok
        };
        state.set_blip(blip);
        let line = hint_log(nearest, blip);
        log_line(&line);
        Some(line)
    }

    /// Remove the blip / marker created by `apply_hint` using declared cleanup calls.
    pub fn clear_hint(&mut self, state: &mut FenceState) -> String {
        self.last_reason = "unknown_symbol";
        let Some(plan) = build_clear_plan(&self.cfg) else {
            state.set_blip(false);
            return "fence: hint cleared ok=0 reason=unknown_symbol".to_string();
        };
        self.last_plan = plan.calls.clone();
        let ok = if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            false
        } else {
            let invoke = self.invoke;
            let mut ok = true;
            for call in &plan.calls {
                let Some(result) = invoke(call.hash, &call.cells) else {
                    ok = false;
                    break;
                };
                if !result.bool(0) {
                    ok = false;
                    break;
                }
            }
            self.last_reason = if ok { "ready" } else { "native_call_failed" };
            ok
        };
        state.set_blip(false);
        let line = format!("fence: hint cleared ok={} reason={}", ok as u8, self.last_reason);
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

    fn fixture() -> (FenceConfig, NearestFence) {
        let raw = pets_core::api::legacy::fence::EMBEDDED_FENCE_JSON
            .replace("\"items_confirmed\": false", "\"items_confirmed\": true")
            .replace("\"model_hashes\": []", "\"model_hashes\": [111]")
            .replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true")
            .replace("\"entries\": []",
                "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"pawnshop\", \"coords_cm\": [1200, -3400, 0]}]")
            .replace("\"signature_confirmed\": false", "\"signature_confirmed\": true")
            .replace("\"blip_sprite\": 0", "\"blip_sprite\": 7")
            .replace("\"marker_type\": 0", "\"marker_type\": 9")
            .replace("\"marker_id\": 0", "\"marker_id\": 11");
        let cfg = FenceConfig::parse(&raw).unwrap();
        let nearest = pets_core::api::legacy::fence::nearest_fence(&cfg, Default::default()).unwrap();
        (cfg, nearest)
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(BLIP_ADD_FOR_COORDS, 0x09692FFDAAB262AC);
        assert_eq!(SET_BLIP_COORDS, 0x1DC2B631B0098B0A);
        assert_eq!(REMOVE_BLIP, 0xB8555AB50D3C3625);
        assert_eq!(_CREATE_MARKER, 0x3EE3A8EDB00C611A);
        assert_eq!(_REMOVE_MARKER, 0xAD5DE3C4D6CD6A2C);
        assert_eq!(resolve_fence_native("MAP::BLIP_ADD_FOR_COORDS").unwrap().1, BLIP_ADD_FOR_COORDS);
        assert!(resolve_fence_native("MAP::UNKNOWN_BLIP").is_none());
    }

    #[test]
    fn embedded_config_declares_unconfirmed_plan_and_schema() {
        assert_eq!(FENCE_SCHEMA_VERSION, 1);
        let cfg = FenceConfig::embedded();
        let nearest = pets_core::api::legacy::fence::nearest_fence(&cfg, Default::default());
        assert!(nearest.is_none());
        assert!(!cfg.native_plan.signature_confirmed);
        assert!(cfg.load_log().contains("signature_confirmed=0"));
    }

    #[test]
    fn hint_plan_follows_config_order_and_declares_no_assumed_signature() {
        let mut raw = pets_core::api::legacy::fence::EMBEDDED_FENCE_JSON.to_string();
        raw = raw.replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true");
        raw = raw.replace("\"entries\": []",
            "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"fence\", \"coords_cm\": [1200, -3400, 0]}]");
        let cfg = FenceConfig::parse(&raw).unwrap();
        let nearest = pets_core::api::legacy::fence::nearest_fence(&cfg, Default::default()).unwrap();
        let plan = build_hint_plan(&cfg, &nearest).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.calls.len(), 3);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), vec![
            "MAP::BLIP_ADD_FOR_COORDS",
            "MAP::SET_BLIP_COORDS",
            "GRAPHICS::_CREATE_MARKER",
        ]);
        assert_eq!(plan.calls[0].cells, vec![1200u64, (-3400i64) as u64, 0, 0]);
        assert_eq!(plan.calls[0].cells[1], 0xFFFF_FFFF_FFFF_F2B8);
    }

    #[test]
    fn unconfirmed_signature_never_invokes_a_native() {
        reset();
        let (mut cfg, nearest) = fixture();
        cfg.native_plan.signature_confirmed = false;
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert_eq!(line, "interact: fence hint nearest=fence.place.a dist=36.1 blip=0");
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "signature_unconfirmed");
        assert!(!state.last_blip);
        assert_eq!(host.last_plan().len(), 3, "plan is constructed declaratively");
    }

    #[test]
    fn unconfirmed_coordinates_never_invokes_a_native() {
        reset();
        let (mut cfg, nearest) = fixture();
        cfg.coordinates_confirmed = false;
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert!(line.ends_with("blip=0"));
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "signature_unconfirmed");
    }

    #[test]
    fn confirmed_chain_invokes_named_symbols_and_reports_blip_1() {
        reset();
        let (cfg, nearest) = fixture();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert_eq!(line, "interact: fence hint nearest=fence.place.a dist=36.1 blip=1");
        assert_eq!(recorded_hashes(), vec![
            BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS, _CREATE_MARKER,
        ]);
        assert!(state.last_blip);
        assert_eq!(host.last_reason(), "ready");
    }

    #[test]
    fn native_status_failure_reports_blip_0_without_claiming_hint() {
        for hash in [BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS, _CREATE_MARKER] {
            reset();
            FAIL_AT.with(|f| *f.borrow_mut() = Some(hash));
            let (cfg, nearest) = fixture();
            let mut host = FenceHost::with_config(cfg, recorder);
            let mut state = FenceState::default();
            let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
            assert!(line.ends_with("blip=0"));
            assert_eq!(host.last_reason(), "native_call_failed");
            assert!(!state.last_blip);
            assert!(recorded_hashes().contains(&hash));
        }
    }

    #[test]
    fn false_result_cell_reports_blip_0() {
        reset();
        BOOL_FALSE_AT.with(|f| *f.borrow_mut() = Some(SET_BLIP_COORDS));
        let (cfg, nearest) = fixture();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert!(line.ends_with("blip=0"));
        assert_eq!(host.last_reason(), "native_call_failed");
        assert!(!state.last_blip);
        assert_eq!(recorded_hashes(), vec![BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS]);
    }

    #[test]
    fn undeclared_symbol_is_rejected_without_native_calls() {
        reset();
        let (mut cfg, nearest) = fixture();
        cfg.native_plan.blip_calls[0] = "MAP::UNKNOWN_BLIP".into();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert!(line.ends_with("blip=0"));
        assert_eq!(host.last_reason(), "unknown_symbol");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn cells_are_config_driven() {
        let (mut cfg, nearest) = fixture();
        cfg.display.blip_sprite = 42;
        cfg.display.marker_type = 17;
        cfg.display.marker_id = 99;
        let plan = build_hint_plan(&cfg, &nearest).unwrap();
        assert_eq!(plan.calls[0].cells, vec![1200u64, (-3400i64) as u64, 0, 42]);
        assert_eq!(plan.calls[1].cells, vec![1200u64, (-3400i64) as u64, 0, 99]);
        assert_eq!(plan.calls[2].cells, vec![1200u64, (-3400i64) as u64, 0, 17]);
    }

    #[test]
    fn clear_hint_uses_declared_removals_and_resets_blip() {
        reset();
        let (cfg, nearest) = fixture();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        host.apply_hint(&mut state, Some(&nearest));
        assert!(state.last_blip);
        assert_eq!(host.clear_hint(&mut state), "fence: hint cleared ok=1 reason=ready");
        assert_eq!(recorded_hashes()[3..], vec![REMOVE_BLIP, _REMOVE_MARKER]);
        assert!(!state.last_blip);
    }

    #[test]
    fn clear_hint_unconfirmed_never_invokes_native() {
        reset();
        let (mut cfg, _nearest) = fixture();
        cfg.native_plan.signature_confirmed = false;
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        state.set_blip(true);
        assert_eq!(host.clear_hint(&mut state),
            "fence: hint cleared ok=0 reason=signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
        assert!(!state.last_blip);
    }

    #[test]
    fn missing_fence_emits_no_hint_line() {
        reset();
        let (mut cfg, _) = fixture();
        cfg.fences.clear();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        assert_eq!(host.apply_hint(&mut state, None), None);
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "no_fence");
    }
}
