//! VISE host adapter for the honest carry-back + fence hint / escort chain (§5.3).
//!
//! Blip calls use only named symbols from `pets_abi::natives`. Cell layouts follow the
//! authoritative GTA VI 1.0.2.1 nativedb (`args` = total VM cells; `entity` = 2, `vector3` = 2
//! packed cells x|y + z, scalars = 1, out pointer = 1; `ret` not counted):
//! `MAP::BLIP_ADD_FOR_COORDS` args=3 (uint sprite + vector3), `MAP::SET_BLIP_COORDS` args=3
//! (int blip handle returned by BLIP_ADD + vector3), `MAP::REMOVE_BLIP` args=1 (blip handle).
//! `GRAPHICS::_CREATE_MARKER` / `_REMOVE_MARKER` map to `unnamed` 1-cell db entries with no
//! trustworthy semantics, so the shipped `config/fence.json` declares no marker calls and the
//! hint chain is purely MAP blips. Execution is gated on `native_plan.signature_confirmed` plus
//! `fences.coordinates_confirmed`. The player performs the sale through the native game flow;
//! this adapter never touches currency.

use pets_abi::natives::{
    GRAPHICS::{_CREATE_MARKER, _REMOVE_MARKER},
    MAP::{BLIP_ADD_FOR_COORDS, REMOVE_BLIP, SET_BLIP_COORDS},
};
use pets_abi::VISE_OK;
use pets_core::api::legacy::clearance::CM_PER_M;
use pets_core::api::legacy::fence::{
    hint_log, FenceConfig, FenceState, NearestFence, FENCE_SCHEMA_VERSION,
};
use pets_native::NativeResult;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const FENCE_SYMBOL_ORDER: [&str; 5] = [
    "MAP::BLIP_ADD_FOR_COORDS",
    "MAP::SET_BLIP_COORDS",
    "MAP::REMOVE_BLIP",
    "GRAPHICS::_CREATE_MARKER",
    "GRAPHICS::_REMOVE_MARKER",
];

/// Total VM cell counts per declared symbol (`args` in the 1.0.2.1 nativedb).
pub const FENCE_SYMBOL_ARGS: [usize; 5] = [3, 3, 1, 1, 1];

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

const FENCE_HINT_SYMBOLS: [&str; 2] = [
    "MAP::BLIP_ADD_FOR_COORDS",
    "MAP::SET_BLIP_COORDS",
];

fn push_vec3_m(cells: &mut Vec<u64>, coords_cm: &[i64; 3]) {
    let x = coords_cm[0] as f32 / CM_PER_M;
    let y = coords_cm[1] as f32 / CM_PER_M;
    let z = coords_cm[2] as f32 / CM_PER_M;
    cells.push(x.to_bits() as u64 | ((y.to_bits() as u64) << 32));
    cells.push(z.to_bits() as u64);
}

fn cells_for(symbol: &str, nearest: Option<&NearestFence>, cfg: &FenceConfig, blip: i32) -> Vec<u64> {
    let blip_cell = (blip as i64) as u64;
    match symbol {
        // uint sprite + vector3 → 3 cells
        "MAP::BLIP_ADD_FOR_COORDS" => {
            let mut c = vec![cfg.display.blip_sprite];
            match nearest {
                Some(n) => push_vec3_m(&mut c, &n.point.coords_cm),
                None => c.extend_from_slice(&[0, 0]),
            }
            c
        }
        // int blip handle + vector3 → 3 cells
        "MAP::SET_BLIP_COORDS" => {
            let mut c = vec![blip_cell];
            match nearest {
                Some(n) => push_vec3_m(&mut c, &n.point.coords_cm),
                None => c.extend_from_slice(&[0, 0]),
            }
            c
        }
        "MAP::REMOVE_BLIP" => vec![blip_cell],
        "GRAPHICS::_CREATE_MARKER" => vec![cfg.display.marker_type],
        "GRAPHICS::_REMOVE_MARKER" => vec![cfg.display.marker_id],
        _ => Vec::new(),
    }
}

fn build_declared_plan(
    cfg: &FenceConfig,
    declared: &[String],
    nearest: Option<&NearestFence>,
) -> Option<FenceCallPlan> {
    let mut calls = Vec::with_capacity(declared.len());
    let static_blip = cfg.display.marker_id as i32;
    for symbol in declared {
        let (symbol, hash) = resolve_fence_native(symbol)?;
        let cells = cells_for(symbol, nearest, cfg, static_blip);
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
    /// Blip handle returned by `BLIP_ADD_FOR_COORDS`; `0` when no hint is owned.
    last_blip: i32,
}

impl FenceHost {
    pub fn embedded() -> Self {
        Self::with_config(FenceConfig::embedded(), production_invoke)
    }

    pub fn with_config(cfg: FenceConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke, last_plan: Vec::new(), last_reason: "none", last_blip: 0 }
    }

    pub fn last_plan(&self) -> &[FenceCall] {
        &self.last_plan
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    pub fn blip_handle(&self) -> i32 {
        self.last_blip
    }

    /// Dispatch one native through the injected invoker (`None` = non-OK VISE status).
    /// Used by `live::fence` for its read-only contraband observation.
    pub fn invoke_native(&self, id: u64, cells: &[u64]) -> Option<NativeResult> {
        (self.invoke)(id, cells)
    }

    /// Apply the declared blip / marker chain for one already-selected nearest fence.
    /// Emits `interact: fence hint nearest=<name> dist=<m> blip=<0|1>`; `blip=1` only
    /// after every confirmed native call succeeded. Returns the line; the caller logs it.
    pub fn apply_hint(
        &mut self,
        state: &mut FenceState,
        nearest: Option<&NearestFence>,
    ) -> Option<String> {
        let Some(nearest) = nearest else {
            state.set_blip(false);
            self.last_blip = 0;
            self.last_reason = "no_fence";
            return None;
        };
        let Some(declared_plan) = build_hint_plan(&self.cfg, nearest) else {
            state.set_blip(false);
            self.last_blip = 0;
            self.last_reason = "unknown_symbol";
            return Some(hint_log(nearest, false));
        };
        if !declared_plan.confirmed {
            self.last_plan = declared_plan.calls;
            state.set_blip(false);
            self.last_blip = 0;
            self.last_reason = "signature_unconfirmed";
            return Some(hint_log(nearest, false));
        }
        let mut declared = self.cfg.native_plan.blip_calls.clone();
        declared.extend(self.cfg.native_plan.marker_calls.iter().cloned());
        let invoke = self.invoke;
        let mut calls = Vec::with_capacity(declared.len());
        let mut blip = 0i32;
        let mut ok = true;
        for symbol in &declared {
            let Some((symbol, hash)) = resolve_fence_native(symbol) else {
                ok = false;
                break;
            };
            let cells = cells_for(symbol, Some(nearest), &self.cfg, blip);
            let result = invoke(hash, &cells);
            let success = match symbol {
                "MAP::BLIP_ADD_FOR_COORDS" => match result {
                    // ret=int: a non-zero blip handle proves the blip exists.
                    Some(r) if r.i32(0) != 0 => {
                        blip = r.i32(0);
                        true
                    }
                    _ => false,
                },
                "MAP::SET_BLIP_COORDS" => result.map(|r| r.bool(0)).unwrap_or(false),
                // void (ret=null) entries: VISE_OK dispatch is the success signal.
                _ => result.is_some(),
            };
            calls.push(FenceCall { symbol, hash, cells });
            if !success {
                ok = false;
                break;
            }
        }
        self.last_plan = calls;
        self.last_reason = if ok { "ready" } else { "native_call_failed" };
        self.last_blip = if ok { blip } else { 0 };
        state.set_blip(ok);
        Some(hint_log(nearest, ok))
    }

    /// Remove the blip created by `apply_hint` using the actual blip handle returned by the game.
    pub fn clear_hint(&mut self, state: &mut FenceState) -> String {
        let Some(plan) = build_clear_plan(&self.cfg) else {
            state.set_blip(false);
            self.last_blip = 0;
            self.last_reason = "unknown_symbol";
            return "fence: hint cleared ok=0 reason=unknown_symbol".to_string();
        };
        if !plan.confirmed {
            state.set_blip(false);
            self.last_reason = "signature_unconfirmed";
            return "fence: hint cleared ok=0 reason=signature_unconfirmed".to_string();
        }
        let handle = self.last_blip;
        if handle == 0 {
            state.set_blip(false);
            self.last_reason = "no_blip";
            return "fence: hint cleared ok=0 reason=no_blip".to_string();
        }
        let invoke = self.invoke;
        let mut calls = Vec::with_capacity(self.cfg.native_plan.clear_calls.len());
        let mut ok = true;
        for symbol in &self.cfg.native_plan.clear_calls {
            let Some((symbol, hash)) = resolve_fence_native(symbol) else {
                ok = false;
                break;
            };
            let cells = cells_for(symbol, None, &self.cfg, handle);
            let result = invoke(hash, &cells);
            calls.push(FenceCall { symbol, hash, cells });
            // `REMOVE_BLIP` is void and `_REMOVE_MARKER` is an unnamed int-returning entry:
            // both only report VISE_OK dispatch as success.
            if result.is_none() {
                ok = false;
                break;
            }
        }
        self.last_plan = calls;
        self.last_reason = if ok { "ready" } else { "native_call_failed" };
        self.last_blip = 0;
        state.set_blip(false);
        format!("fence: hint cleared ok={} reason={}", ok as u8, self.last_reason)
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
        static BLIP_HANDLE: RefCell<i32> = const { RefCell::new(1) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if BOOL_FALSE_AT.with(|f| *f.borrow()) == Some(id) {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == BLIP_ADD_FOR_COORDS {
            return Some(NativeResult::from_vise_returns(&[BLIP_HANDLE.with(|h| *h.borrow()) as u64, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        BOOL_FALSE_AT.with(|f| *f.borrow_mut() = None);
        BLIP_HANDLE.with(|h| *h.borrow_mut() = 1);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn recorded_hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn fixture() -> (FenceConfig, NearestFence) {
        let raw = pets_core::api::legacy::fence::EMBEDDED_FENCE_JSON
            .replace("\"items_confirmed\": false", "\"items_confirmed\": true")
            .replace("\"model_hashes\": []", "\"model_hashes\": [111]")
            .replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true")
            .replace("\"entries\": []",
                "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"pawnshop\", \"coords_cm\": [1200, -3400, 0]}]")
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
    fn embedded_config_declares_confirmed_map_blips_and_schema() {
        assert_eq!(FENCE_SCHEMA_VERSION, 1);
        let cfg = FenceConfig::embedded();
        let nearest = pets_core::api::legacy::fence::nearest_fence(&cfg, Default::default());
        assert!(nearest.is_none());
        assert!(cfg.native_plan.signature_confirmed);
        assert!(cfg.native_plan.marker_calls.is_empty());
        assert!(cfg.load_log().contains("signature_confirmed=1"));
        assert!(!cfg.items_confirmed);
        assert!(!cfg.coordinates_confirmed);
    }

    #[test]
    fn hint_plan_follows_config_order_and_matches_nativedb_args() {
        let mut raw = pets_core::api::legacy::fence::EMBEDDED_FENCE_JSON.to_string();
        raw = raw.replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true");
        raw = raw.replace("\"entries\": []",
            "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"fence\", \"coords_cm\": [1200, -3400, 0]}]");
        let cfg = FenceConfig::parse(&raw).unwrap();
        let nearest = pets_core::api::legacy::fence::nearest_fence(&cfg, Default::default()).unwrap();
        let plan = build_hint_plan(&cfg, &nearest).unwrap();
        assert!(plan.confirmed);
        assert_eq!(plan.calls.len(), 2);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), vec![
            "MAP::BLIP_ADD_FOR_COORDS",
            "MAP::SET_BLIP_COORDS",
        ]);
        assert_eq!(plan.calls[0].cells.len(), FENCE_SYMBOL_ARGS[0]);
        let packed = 12.0_f32.to_bits() as u64 | ((-34.0_f32).to_bits() as u64) << 32;
        assert_eq!(plan.calls[0].cells, vec![0, packed, 0]);
        assert_eq!(plan.calls[1].cells, vec![0, packed, 0]);
        let clear = build_clear_plan(&cfg).unwrap();
        assert_eq!(clear.calls.len(), 1);
        assert_eq!(clear.calls[0].cells.len(), FENCE_SYMBOL_ARGS[2]);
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
        assert_eq!(host.last_plan().len(), 2, "plan is constructed declaratively");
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
        assert_eq!(recorded_hashes(), vec![BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS]);
        assert!(state.last_blip);
        assert_eq!(host.last_reason(), "ready");
        assert_eq!(host.blip_handle(), 1);
        let calls = recorded();
        assert_eq!(calls[0].1.len(), 3);
        assert_eq!(calls[0].1[0], 7, "configured blip sprite");
        assert_eq!(calls[1].1.len(), 3);
        assert_eq!(calls[1].1[0], 1, "SET_BLIP_COORDS uses the returned blip handle");
    }

    #[test]
    fn native_status_failure_reports_blip_0_without_claiming_hint() {
        for hash in [BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS] {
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
            assert_eq!(host.blip_handle(), 0);
        }
    }

    #[test]
    fn zero_blip_handle_reports_blip_0() {
        reset();
        BLIP_HANDLE.with(|h| *h.borrow_mut() = 0);
        let (cfg, nearest) = fixture();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        let line = host.apply_hint(&mut state, Some(&nearest)).unwrap();
        assert!(line.ends_with("blip=0"));
        assert_eq!(host.last_reason(), "native_call_failed");
        assert_eq!(recorded_hashes(), vec![BLIP_ADD_FOR_COORDS]);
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
        let packed = 12.0_f32.to_bits() as u64 | ((-34.0_f32).to_bits() as u64) << 32;
        assert_eq!(plan.calls[0].cells, vec![42, packed, 0]);
        assert_eq!(plan.calls[1].cells, vec![99, packed, 0]);
    }

    #[test]
    fn clear_hint_uses_returned_blip_handle_and_resets_blip() {
        reset();
        let (cfg, nearest) = fixture();
        let mut host = FenceHost::with_config(cfg, recorder);
        let mut state = FenceState::default();
        host.apply_hint(&mut state, Some(&nearest));
        assert!(state.last_blip);
        assert_eq!(host.clear_hint(&mut state), "fence: hint cleared ok=1 reason=ready");
        assert_eq!(recorded_hashes()[2..], vec![REMOVE_BLIP]);
        let calls = recorded();
        assert_eq!(calls[2].1, vec![1], "REMOVE_BLIP gets the created blip handle");
        assert!(!state.last_blip);
        assert_eq!(host.blip_handle(), 0);
        assert_eq!(host.clear_hint(&mut state), "fence: hint cleared ok=0 reason=no_blip");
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
