//! VISE host adapter for the carrying-and-receiving weapon handover chain.
//!
//! Only named symbols from `pets_abi::natives` are referenced. The authoritative 1.0.2.1
//! profile publishes hash/name/rva only (no argument-slot layout), so candidate cells are built
//! declaratively from `config/handover.json` and execution is gated on
//! `native_chain.signature_confirmed`. While unconfirmed the adapter constructs the plan and
//! invokes no native; out-pointer buffers use 16-byte aligned stack cells. All calls happen on
//! the script tick thread, never from `on_key` / `register_hud` callbacks.

use pets_abi::natives::{ENTITY, WEAPON};
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::CapabilityState;
use pets_core::api::legacy::interact::{
    HandoverConfig, HandoverPhase, HandoverState, WeaponSnapshot,
};
use pets_native::NativeResult;

use crate::log_line;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
/// Production uses `crate::vise_native_status`; tests inject a deterministic recorder.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const WEAPON_SYMBOL_ORDER: [&str; 9] = [
    "WEAPON::GET_CURRENT_PED_WEAPON",
    "WEAPON::GET_SELECTED_PED_WEAPON",
    "WEAPON::GET_PED_AMMO_BY_TYPE",
    "WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX",
    "WEAPON::GET_WEAPON_OBJECT_FROM_PED",
    "ENTITY::ATTACH_ENTITY_TO_ENTITY",
    "ENTITY::DETACH_ENTITY",
    "WEAPON::SET_CURRENT_PED_WEAPON",
    "WEAPON::SET_PED_AMMO_BY_TYPE",
];

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash. No bare hashes appear here.
pub fn resolve_weapon_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "WEAPON::GET_CURRENT_PED_WEAPON" => Some((WEAPON_SYMBOL_ORDER[0], WEAPON::GET_CURRENT_PED_WEAPON)),
        "WEAPON::GET_SELECTED_PED_WEAPON" => Some((WEAPON_SYMBOL_ORDER[1], WEAPON::GET_SELECTED_PED_WEAPON)),
        "WEAPON::GET_PED_AMMO_BY_TYPE" => Some((WEAPON_SYMBOL_ORDER[2], WEAPON::GET_PED_AMMO_BY_TYPE)),
        "WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX" => {
            Some((WEAPON_SYMBOL_ORDER[3], WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX))
        }
        "WEAPON::GET_WEAPON_OBJECT_FROM_PED" => {
            Some((WEAPON_SYMBOL_ORDER[4], WEAPON::GET_WEAPON_OBJECT_FROM_PED))
        }
        "ENTITY::ATTACH_ENTITY_TO_ENTITY" => Some((WEAPON_SYMBOL_ORDER[5], ENTITY::ATTACH_ENTITY_TO_ENTITY)),
        "ENTITY::DETACH_ENTITY" => Some((WEAPON_SYMBOL_ORDER[6], ENTITY::DETACH_ENTITY)),
        "WEAPON::SET_CURRENT_PED_WEAPON" => Some((WEAPON_SYMBOL_ORDER[7], WEAPON::SET_CURRENT_PED_WEAPON)),
        "WEAPON::SET_PED_AMMO_BY_TYPE" => Some((WEAPON_SYMBOL_ORDER[8], WEAPON::SET_PED_AMMO_BY_TYPE)),
        _ => None,
    }
}

/// 16-byte aligned scalar out-parameter cell for game natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct AlignedScalarCell(pub u64);

/// 16-byte aligned `Entity` out-parameter cell (`a, b`) for game natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct AlignedEntityCell {
    pub a: u64,
    pub b: u64,
}

impl AlignedEntityCell {
    pub fn pair(&self) -> (u64, u64) {
        (self.a, self.b)
    }
}

/// Address of a caller-owned aligned out cell; kept alive across the synchronous call.
fn out_ptr<T>(cell: &mut T) -> u64 {
    (cell as *mut T) as usize as u64
}

/// Facts used to build candidate cells and confirmed dispatch arguments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeaponFacts {
    pub player: (u64, u64),
    pub pet: (u64, u64),
    pub weapon: u64,
    pub ammo: i32,
    pub weapon_entity: (u64, u64),
    pub bone: u32,
    pub offset_x100: [i64; 3],
    pub detach_offset_x100: [i64; 3],
}

/// One declarative native call: authoritative symbol, hash and candidate cells in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeaponCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeaponCallPlan {
    pub confirmed: bool,
    pub calls: Vec<WeaponCall>,
}

/// Build the candidate call plan from config + facts without calling natives.
/// Returns `None` if config declares a symbol outside the authoritative whitelist.
pub fn build_plan(cfg: &HandoverConfig, facts: &WeaponFacts) -> Option<WeaponCallPlan> {
    let mut calls = Vec::with_capacity(cfg.native_calls.len());
    for declared in &cfg.native_calls {
        let (symbol, hash) = resolve_weapon_native(declared)?;
        let cells = match symbol {
            "WEAPON::GET_CURRENT_PED_WEAPON"
            | "WEAPON::GET_SELECTED_PED_WEAPON"
            | "WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX"
            | "WEAPON::GET_WEAPON_OBJECT_FROM_PED" => {
                vec![facts.player.0, facts.player.1, facts.weapon, 0]
            }
            "WEAPON::GET_PED_AMMO_BY_TYPE"
            | "WEAPON::SET_CURRENT_PED_WEAPON"
            | "WEAPON::SET_PED_AMMO_BY_TYPE" => {
                vec![facts.player.0, facts.player.1, facts.weapon, facts.ammo as u64]
            }
            "ENTITY::ATTACH_ENTITY_TO_ENTITY" => {
                let mut c = vec![
                    facts.weapon_entity.0, facts.weapon_entity.1,
                    facts.pet.0, facts.pet.1, facts.bone as u64,
                ];
                c.extend(facts.offset_x100.iter().map(|v| *v as u64));
                c
            }
            "ENTITY::DETACH_ENTITY" => {
                let mut c = vec![facts.weapon_entity.0, facts.weapon_entity.1];
                c.extend(facts.detach_offset_x100.iter().map(|v| *v as u64));
                c
            }
            _ => return None,
        };
        calls.push(WeaponCall { symbol, hash, cells });
    }
    Some(WeaponCallPlan { confirmed: cfg.signature_confirmed, calls })
}

fn emit_new(state: &HandoverState, from: usize) -> String {
    let mut joined = String::new();
    for line in &state.logs[from..] {
        log_line(line);
        if !joined.is_empty() {
            joined.push('\n');
        }
        joined.push_str(line);
    }
    joined
}

fn facts_from_state(cfg: &HandoverConfig, state: &HandoverState) -> WeaponFacts {
    WeaponFacts {
        player: state.player,
        pet: state.pet,
        weapon: state.weapon,
        ammo: state.ammo,
        weapon_entity: state.weapon_entity,
        bone: cfg.bone,
        offset_x100: cfg.offset_x100,
        detach_offset_x100: cfg.detach_offset_x100,
    }
}

/// Host-side handover executor over the pure `HandoverState` machine.
pub struct WeaponHost {
    pub cfg: HandoverConfig,
    invoke: NativeInvoke,
    last_plan: Vec<WeaponCall>,
    last_reason: &'static str,
}

impl WeaponHost {
    pub fn embedded() -> Self {
        Self::with_config(HandoverConfig::embedded(), production_invoke)
    }

    pub fn with_config(cfg: HandoverConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke, last_plan: Vec::new(), last_reason: "none" }
    }

    pub fn last_plan(&self) -> &[WeaponCall] {
        &self.last_plan
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    fn make_plan(&mut self, facts: &WeaponFacts) -> Option<WeaponCallPlan> {
        self.last_reason = "unknown_symbol";
        let plan = build_plan(&self.cfg, facts)?;
        self.last_plan = plan.calls.clone();
        Some(plan)
    }

    /// Capability gate / empty weapon check / `Idle -> Fetch`, then confirmed attach chain.
    pub fn begin<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        uid: &str,
        pet: (u64, u64),
        player: (u64, u64),
        snapshot: WeaponSnapshot,
        now_ms: u64,
        state: &mut HandoverState,
    ) -> String {
        self.last_reason = "none";
        if state.phase != HandoverPhase::Idle {
            return String::new();
        }
        let before = state.logs.len();
        let cfg = self.cfg.clone();
        if !state.begin(caps, &cfg, species, uid, snapshot, pet, player, now_ms) {
            self.last_reason = state.reason;
            return emit_new(state, before);
        }
        let facts = facts_from_state(&cfg, state);
        let Some(plan) = self.make_plan(&facts) else {
            state.fail(self.last_reason);
            return emit_new(state, before);
        };
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }

        let invoke = self.invoke;
        let mut cur_weapon = AlignedScalarCell::default();
        let mut selected_weapon = AlignedScalarCell::default();
        let mut ammo_cell = AlignedScalarCell::default();
        let mut weapon_ent = AlignedEntityCell::default();
        let mut object_ent = AlignedEntityCell::default();
        let read_calls = [
            (WEAPON::GET_CURRENT_PED_WEAPON, vec![player.0, player.1, out_ptr(&mut cur_weapon)]),
            (WEAPON::GET_SELECTED_PED_WEAPON, vec![player.0, player.1, out_ptr(&mut selected_weapon)]),
            (WEAPON::GET_PED_AMMO_BY_TYPE, vec![player.0, player.1, selected_weapon.0, out_ptr(&mut ammo_cell)]),
            (WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX, vec![player.0, player.1, out_ptr(&mut weapon_ent)]),
            (WEAPON::GET_WEAPON_OBJECT_FROM_PED, vec![player.0, player.1, out_ptr(&mut object_ent)]),
        ];
        for (hash, cells) in &read_calls {
            if invoke(*hash, cells).is_none() {
                self.last_reason = "no_weapon";
                state.fail(self.last_reason);
                return emit_new(state, before);
            }
        }
        if cur_weapon.0 == 0 {
            self.last_reason = "no_weapon";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        let attached = if object_ent.pair() != (0, 0) { object_ent.pair() } else { weapon_ent.pair() };
        if attached == (0, 0) {
            self.last_reason = "attach_failed";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        let attach_cells = vec![
            attached.0, attached.1, pet.0, pet.1, cfg.bone as u64,
            cfg.offset_x100[0] as u64, cfg.offset_x100[1] as u64, cfg.offset_x100[2] as u64,
        ];
        match invoke(ENTITY::ATTACH_ENTITY_TO_ENTITY, &attach_cells) {
            Some(r) if r.bool(0) => {
                self.last_reason = "ready";
                state.on_attached(&cfg, attached, true, now_ms);
            }
            _ => {
                self.last_reason = "attach_failed";
                state.fail(self.last_reason);
            }
        }
        emit_new(state, before)
    }

    /// Timeout sweep on the pure state machine (no native calls).
    pub fn tick(&mut self, now_ms: u64, state: &mut HandoverState) -> String {
        let before = state.logs.len();
        let cfg = self.cfg.clone();
        state.tick(&cfg, now_ms);
        emit_new(state, before)
    }

    /// Confirmed detach + player receive chain; `Carry -> Done` only on real success.
    pub fn deliver(&mut self, now_ms: u64, state: &mut HandoverState) -> String {
        let before = state.logs.len();
        if state.phase != HandoverPhase::Carry {
            return String::new();
        }
        let cfg = self.cfg.clone();
        let facts = facts_from_state(&cfg, state);
        let Some(plan) = self.make_plan(&facts) else {
            state.fail(self.last_reason);
            return emit_new(state, before);
        };
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        if !state.begin_deliver(&cfg, now_ms) {
            self.last_reason = state.reason;
            return emit_new(state, before);
        }
        let invoke = self.invoke;
        let weapon = state.weapon;
        let ammo = state.ammo;
        let player = state.player;
        let detach_cells = vec![
            state.attached_entity.0, state.attached_entity.1,
            cfg.detach_offset_x100[0] as u64,
            cfg.detach_offset_x100[1] as u64,
            cfg.detach_offset_x100[2] as u64,
        ];
        let chain = [
            (ENTITY::DETACH_ENTITY, detach_cells),
            (WEAPON::SET_CURRENT_PED_WEAPON, vec![player.0, player.1, weapon, ammo as u64]),
            (WEAPON::SET_PED_AMMO_BY_TYPE, vec![player.0, player.1, weapon, ammo as u64]),
        ];
        for (hash, cells) in &chain {
            match invoke(*hash, cells) {
                Some(r) if r.bool(0) => {}
                _ => {
                    self.last_reason = "deliver_timeout";
                    state.fail(self.last_reason);
                    return emit_new(state, before);
                }
            }
        }
        self.last_reason = "ready";
        state.finish_deliver(&cfg, player, ammo, true, now_ms);
        emit_new(state, before)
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
        static FALSE_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if FALSE_AT.with(|f| *f.borrow()) == Some(id) {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        // SAFETY: the candidate out-pointers are caller-owned 16-byte aligned stack cells
        // (`AlignedScalarCell` / `AlignedEntityCell`) that stay live for this call.
        unsafe {
            let cell = |idx: usize| -> Option<*mut u64> {
                args.get(idx).copied().filter(|p| *p != 0).map(|p| p as *mut u64)
            };
            match id {
                WEAPON::GET_CURRENT_PED_WEAPON | WEAPON::GET_SELECTED_PED_WEAPON => {
                    if let Some(p) = cell(2) { *p = 0x123456789ABCDEF0; }
                }
                WEAPON::GET_PED_AMMO_BY_TYPE => {
                    if let Some(p) = cell(3) { *p = 30; }
                }
                WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX
                | WEAPON::GET_WEAPON_OBJECT_FROM_PED => {
                    if let Some(p) = cell(2) { *p = 11; *p.add(1) = 22; }
                }
                _ => {}
            }
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        FALSE_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn confirmed_cfg() -> HandoverConfig {
        let mut cfg = HandoverConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    fn snap() -> WeaponSnapshot {
        WeaponSnapshot { weapon: 0x123456789ABCDEF0, ammo: 30, weapon_entity: (11, 22) }
    }

    fn facts() -> WeaponFacts {
        WeaponFacts {
            player: (5, 6),
            pet: (3, 4),
            weapon: snap().weapon,
            ammo: 30,
            weapon_entity: (11, 22),
            bone: 0,
            offset_x100: [0, 0, 0],
            detach_offset_x100: [0, -100, 0],
        }
    }

    fn ok_chain() -> [String; 4] {
        [
            "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30".into(),
            "interact: handover attached ent=11,22 bone=0".into(),
            "interact: handover delivered to=5,6 ammo=30".into(),
            "interact: handover done ok=1".into(),
        ]
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(WEAPON::GET_CURRENT_PED_WEAPON, 0x465FE2ABC5781BB4);
        assert_eq!(WEAPON::GET_SELECTED_PED_WEAPON, 0xA8FED2547BDA3A0F);
        assert_eq!(WEAPON::GET_PED_AMMO_BY_TYPE, 0xAA86B93EC62DDFCE);
        assert_eq!(WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX, 0x650F4A03C4C6F56C);
        assert_eq!(WEAPON::GET_WEAPON_OBJECT_FROM_PED, 0x4BFA2EE339598764);
        assert_eq!(ENTITY::ATTACH_ENTITY_TO_ENTITY, 0x54F86920946442C7);
        assert_eq!(ENTITY::DETACH_ENTITY, 0x4071352C9B321629);
        assert_eq!(WEAPON::SET_CURRENT_PED_WEAPON, 0xAB6883F352096D4D);
        assert_eq!(WEAPON::SET_PED_AMMO_BY_TYPE, 0xEE189281A02E1E0F);
        for (i, s) in WEAPON_SYMBOL_ORDER.iter().enumerate() {
            assert_eq!(resolve_weapon_native(s).unwrap().0, WEAPON_SYMBOL_ORDER[i]);
        }
        assert!(resolve_weapon_native("ENTITY::DELETE_ENTITY").is_none());
    }

    #[test]
    fn aligned_out_cells_have_16_byte_alignment() {
        assert_eq!(std::mem::align_of::<AlignedEntityCell>(), 16);
        assert_eq!(std::mem::size_of::<AlignedEntityCell>(), 16);
        assert_eq!(std::mem::align_of::<AlignedScalarCell>(), 16);
        let mut e = AlignedEntityCell { a: 4097, b: 8194 };
        assert_eq!(e.pair(), (4097, 8194));
        let p = out_ptr(&mut e);
        assert_ne!(p, 0);
    }

    #[test]
    fn plan_follows_config_order_and_declares_no_assumed_signature() {
        let cfg = HandoverConfig::embedded();
        let plan = build_plan(&cfg, &facts()).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), WEAPON_SYMBOL_ORDER);
        assert_eq!(plan.calls.len(), 9);
        assert_eq!(plan.calls[5].cells[4], 0, "bone from config, unconfirmed slot layout");
    }

    #[test]
    fn unconfirmed_signature_never_invokes_a_native() {
        reset();
        let mut host = WeaponHost::with_config(HandoverConfig::embedded(), recorder);
        let mut state = HandoverState::new();
        let line = host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6),
            snap(), 1000, &mut state);
        assert_eq!(line, "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30\n\
            interact: handover fail uid=u1 reason=signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_plan().len(), 9);
        assert!(!state.has_delivered_line());
        assert!(!state.done_ok());
    }

    #[test]
    fn empty_weapon_only_emits_no_weapon_without_native_calls() {
        for confirmed in [false, true] {
            reset();
            let mut cfg = HandoverConfig::embedded();
            cfg.signature_confirmed = confirmed;
            let mut host = WeaponHost::with_config(cfg, recorder);
            let mut state = HandoverState::new();
            let line = host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6),
                WeaponSnapshot::default(), 1000, &mut state);
            assert_eq!(line, "interact: handover fail uid=u1 reason=no_weapon");
            assert!(recorded_hashes().is_empty());
            assert_eq!(state.weapon, 0);
            assert!(!state.done_ok());
        }
    }

    #[test]
    fn capability_denied_never_calls_native_or_creates_ghost_weapon() {
        reset();
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        let line = host.begin(&CapabilityTable::embedded(), "cat", "u1", (3, 4), (5, 6),
            snap(), 1000, &mut state);
        assert_eq!(line, "capability: denied species=cat action=fetch_weapon reason=no_fetch_weapon\n\
            interact: handover fail uid=u1 reason=no_fetch_weapon");
        assert!(recorded_hashes().is_empty());
        assert_eq!(state.weapon, 0);
    }

    #[test]
    fn confirmed_chain_emits_four_design_lines_and_calls_nine_named_symbols() {
        reset();
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        let b = host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6),
            snap(), 1000, &mut state);
        let d = host.deliver(2000, &mut state);
        assert_eq!(b, "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30\n\
            interact: handover attached ent=11,22 bone=0");
        assert_eq!(d, "interact: handover delivered to=5,6 ammo=30\n\
            interact: handover done ok=1");
        assert_eq!(state.logs, ok_chain());
        assert!(state.done_ok());
        assert!(!state.done_ok_without_delivered());
        assert_eq!(recorded_hashes(), vec![
            WEAPON::GET_CURRENT_PED_WEAPON,
            WEAPON::GET_SELECTED_PED_WEAPON,
            WEAPON::GET_PED_AMMO_BY_TYPE,
            WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX,
            WEAPON::GET_WEAPON_OBJECT_FROM_PED,
            ENTITY::ATTACH_ENTITY_TO_ENTITY,
            ENTITY::DETACH_ENTITY,
            WEAPON::SET_CURRENT_PED_WEAPON,
            WEAPON::SET_PED_AMMO_BY_TYPE,
        ]);
    }

    #[test]
    fn attach_failure_reports_attach_failed_and_never_delivers() {
        reset();
        FALSE_AT.with(|f| *f.borrow_mut() = Some(ENTITY::ATTACH_ENTITY_TO_ENTITY));
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), snap(), 1000, &mut state);
        assert_eq!(state.reason, "attach_failed");
        assert!(host.deliver(2000, &mut state).is_empty());
        assert!(!state.has_delivered_line());
        assert!(!state.done_ok());
        assert_eq!(recorded_hashes().last(), Some(&ENTITY::ATTACH_ENTITY_TO_ENTITY));
    }

    #[test]
    fn native_status_failure_during_deliver_never_logs_ok_1() {
        for hash in [ENTITY::DETACH_ENTITY, WEAPON::SET_CURRENT_PED_WEAPON, WEAPON::SET_PED_AMMO_BY_TYPE] {
            reset();
            FAIL_AT.with(|f| *f.borrow_mut() = Some(hash));
            let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
            let mut state = HandoverState::new();
            host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), snap(), 1000, &mut state);
            let line = host.deliver(2000, &mut state);
            assert!(line.contains("reason=deliver_timeout"));
            assert_eq!(state.reason, "deliver_timeout");
            assert!(!state.has_delivered_line());
            assert!(!state.done_ok());
            assert!(!state.logs.iter().any(|l| l.contains("ok=1")));
        }
    }

    #[test]
    fn undeclared_symbol_is_rejected_without_native_calls() {
        reset();
        let mut cfg = confirmed_cfg();
        cfg.native_calls[2] = "ENTITY::UNKNOWN_WEAPON".into();
        let mut host = WeaponHost::with_config(cfg, recorder);
        let mut state = HandoverState::new();
        let line = host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6),
            snap(), 1000, &mut state);
        assert_eq!(line, "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30\n\
            interact: handover fail uid=u1 reason=unknown_symbol");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn deliver_timeout_runs_in_state_machine_without_extra_native_calls() {
        reset();
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        host.begin(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), snap(), 1000, &mut state);
        let calls_after_begin = recorded_hashes().len();
        let line = host.tick(9000, &mut state);
        assert_eq!(line, "interact: handover fail uid=u1 reason=deliver_timeout");
        assert_eq!(recorded_hashes().len(), calls_after_begin);
        assert!(!state.done_ok());
    }
}
