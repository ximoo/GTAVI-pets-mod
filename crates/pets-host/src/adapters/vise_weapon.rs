//! VISE host adapter for the carrying-and-receiving weapon handover chain.
//!
//! Only named symbols from `pets_abi::natives` are referenced. Every native cell layout follows
//! the authoritative GTA VI 1.0.2.1 nativedb (`D:/GTV/Victory/download/upstream/repos/mods/
//! gta6-mod-team/kit/ModDev/nativedb/natives-1794606036.json`): `args` is the total VM cell count
//! where `entity` = 2 cells, `vector3` = 2 packed cells (x|y, z), every scalar = 1 cell and every
//! out pointer = 1 cell; `ret` is not counted. Out-pointer buffers use 16-byte aligned stack cells
//! living across the synchronous call. All calls happen on the script tick thread, never from
//! `on_key` / `register_hud` callbacks. Software success for void natives (`ret == null`) is the
//! `VISE_OK` dispatch status; value-returning natives are checked through their result cell.

use pets_abi::natives::{ENTITY, WEAPON};
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::{self, Action, CapabilityState};
use pets_core::api::legacy::clearance::CM_PER_M;
use pets_core::api::legacy::interact::{
    HandoverConfig, HandoverPhase, HandoverState, WeaponSnapshot,
};
use pets_native::NativeResult;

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

/// Total VM cell counts per declared symbol (`args` in the 1.0.2.1 nativedb).
pub const WEAPON_SYMBOL_ARGS: [usize; 9] = [5, 2, 3, 3, 2, 14, 4, 8, 5];

/// `ATTACH_ENTITY_TO_ENTITY` boolean toggles (p9, useSoftPinning, collision, isPed) and vertex.
/// Structural defaults; semantics are not behaviour-verified on target (T6).
const ATTACH_TOGGLES: [u64; 4] = [1, 1, 1, 0];
const ATTACH_VERTEX: u64 = 0;

/// `DETACH_ENTITY` boolean toggles (applyVelocity, collideWithWorld).
const DETACH_VELOCITY: u64 = 0;
const DETACH_COLLIDE: u64 = 1;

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

/// Pack a float vector into the two VM cells used for `vector3` (`x|y`, `z`).
fn push_vec3_f32(cells: &mut Vec<u64>, x: f32, y: f32, z: f32) {
    let lo = x.to_bits() as u64 | ((y.to_bits() as u64) << 32);
    cells.push(lo);
    cells.push(z.to_bits() as u64);
}

/// Centimetre-declared offsets converted to metres and packed into two cells.
fn push_vec3_x100(cells: &mut Vec<u64>, v: &[i64; 3]) {
    push_vec3_f32(
        cells,
        v[0] as f32 / CM_PER_M,
        v[1] as f32 / CM_PER_M,
        v[2] as f32 / CM_PER_M,
    );
}

/// `WEAPON::GET_CURRENT_PED_WEAPON` — args=5: entity(2), out hash ptr(1), out int ptr(1), bool(1).
pub fn get_current_weapon_cells(
    player: (u64, u64),
    out_weapon: &mut AlignedScalarCell,
    out_extra: &mut AlignedScalarCell,
) -> Vec<u64> {
    vec![
        player.0,
        player.1,
        out_ptr(out_weapon),
        out_ptr(out_extra),
        0,
    ]
}

/// `ENTITY::ATTACH_ENTITY_TO_ENTITY` — args=14:
/// entity(2), entity(2), int bone(1), vector3 pos(2), vector3 rot(2), 4 bools(4), int(1).
pub fn attach_entity_cells(
    child: (u64, u64),
    parent: (u64, u64),
    bone: u64,
    offset_x100: &[i64; 3],
) -> Vec<u64> {
    let mut c = Vec::with_capacity(14);
    c.push(child.0);
    c.push(child.1);
    c.push(parent.0);
    c.push(parent.1);
    c.push(bone);
    push_vec3_x100(&mut c, offset_x100);
    push_vec3_f32(&mut c, 0.0, 0.0, 0.0);
    c.extend_from_slice(&ATTACH_TOGGLES);
    c.push(ATTACH_VERTEX);
    c
}

/// `ENTITY::DETACH_ENTITY` — args=4: entity(2), bool(1), bool(1).
pub fn detach_entity_cells(entity: (u64, u64)) -> Vec<u64> {
    vec![entity.0, entity.1, DETACH_VELOCITY, DETACH_COLLIDE]
}

/// `WEAPON::SET_CURRENT_PED_WEAPON` — args=8:
/// entity(2), uint weapon(1), bool equip(1), int(1), bool(1), bool(1), int(1).
pub fn set_current_weapon_cells(player: (u64, u64), weapon: u64) -> Vec<u64> {
    vec![player.0, player.1, weapon, 1, 0, 0, 0, 0]
}

/// `WEAPON::SET_PED_AMMO_BY_TYPE` — args=5: entity(2), uint weapon(1), int ammo(1), uint(1).
pub fn set_ped_ammo_cells(player: (u64, u64), weapon: u64, ammo: i32) -> Vec<u64> {
    vec![player.0, player.1, weapon, ammo as u32 as u64, 0]
}

/// `ENTITY::GET_ENTITY_COORDS` — args=3: entity(2), bool(1).
pub fn entity_coords_cells(entity: (u64, u64)) -> Vec<u64> {
    vec![entity.0, entity.1, 1]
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
/// Declarative out-pointer slots are zero here; the live dispatch substitutes real stack cells.
pub fn build_plan(cfg: &HandoverConfig, facts: &WeaponFacts) -> Option<WeaponCallPlan> {
    let mut calls = Vec::with_capacity(cfg.native_calls.len());
    for declared in &cfg.native_calls {
        let (symbol, hash) = resolve_weapon_native(declared)?;
        let cells = match symbol {
            "WEAPON::GET_CURRENT_PED_WEAPON" => {
                vec![facts.player.0, facts.player.1, 0, 0, 0]
            }
            "WEAPON::GET_SELECTED_PED_WEAPON"
            | "WEAPON::GET_WEAPON_OBJECT_FROM_PED" => vec![facts.player.0, facts.player.1],
            "WEAPON::GET_PED_AMMO_BY_TYPE" => vec![facts.player.0, facts.player.1, facts.weapon],
            "WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX" => {
                vec![facts.player.0, facts.player.1, 0]
            }
            "ENTITY::ATTACH_ENTITY_TO_ENTITY" => {
                attach_entity_cells(facts.weapon_entity, facts.pet, facts.bone as u64, &facts.offset_x100)
            }
            "ENTITY::DETACH_ENTITY" => detach_entity_cells(facts.weapon_entity),
            "WEAPON::SET_CURRENT_PED_WEAPON" => {
                set_current_weapon_cells(facts.player, facts.weapon)
            }
            "WEAPON::SET_PED_AMMO_BY_TYPE" => {
                set_ped_ammo_cells(facts.player, facts.weapon, facts.ammo)
            }
            _ => return None,
        };
        calls.push(WeaponCall { symbol, hash, cells });
    }
    Some(WeaponCallPlan { confirmed: cfg.signature_confirmed, calls })
}

fn emit_new(state: &HandoverState, from: usize) -> String {
    state.logs[from..].join("\n")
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

    /// Read the player's current weapon through the corrected 1.0.2.1 chain.
    /// `GET_CURRENT_PED_WEAPON` fills the hash out-cell; `GET_SELECTED_PED_WEAPON` (ret=uint) is
    /// the fallback when nothing is equipped; ammo comes from `GET_PED_AMMO_BY_TYPE` (ret=int);
    /// the weapon object is `GET_WEAPON_OBJECT_FROM_PED` (ret=entity) or the entity index.
    pub fn read_weapon(&self, player: (u64, u64)) -> WeaponSnapshot {
        let invoke = self.invoke;
        let mut cur = AlignedScalarCell::default();
        let mut extra = AlignedScalarCell::default();
        let cells = get_current_weapon_cells(player, &mut cur, &mut extra);
        if invoke(WEAPON::GET_CURRENT_PED_WEAPON, &cells).is_none() {
            return WeaponSnapshot::default();
        }
        let selected = invoke(WEAPON::GET_SELECTED_PED_WEAPON, &[player.0, player.1])
            .map(|r| r.u64(0))
            .unwrap_or(0);
        let weapon = if cur.0 != 0 { cur.0 } else { selected };
        if weapon == 0 {
            return WeaponSnapshot::default();
        }
        let ammo = invoke(WEAPON::GET_PED_AMMO_BY_TYPE, &[player.0, player.1, weapon])
            .map(|r| r.i32(0))
            .unwrap_or(0);
        let mut weapon_entity = invoke(WEAPON::GET_WEAPON_OBJECT_FROM_PED, &[player.0, player.1])
            .map(|r| {
                let e = r.entity();
                (e.a, e.b)
            })
            .unwrap_or((0, 0));
        if weapon_entity == (0, 0) {
            weapon_entity = invoke(
                WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX,
                &[player.0, player.1, 0],
            )
            .map(|r| {
                let e = r.entity();
                (e.a, e.b)
            })
            .unwrap_or((0, 0));
        }
        WeaponSnapshot { weapon, ammo, weapon_entity }
    }

    /// Dispatch `ATTACH_ENTITY_TO_ENTITY` for an observed weapon object and advance to `Carry`.
    fn attach_entity(
        &mut self,
        attached: (u64, u64),
        pet: (u64, u64),
        now_ms: u64,
        state: &mut HandoverState,
    ) -> String {
        let before = state.logs.len();
        let cfg = self.cfg.clone();
        let invoke = self.invoke;
        if attached == (0, 0) {
            self.last_reason = "attach_failed";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        let cells = attach_entity_cells(attached, pet, cfg.bone as u64, &cfg.offset_x100);
        // `ATTACH_ENTITY_TO_ENTITY` has ret=null: VISE_OK (`Some`) is the success signal.
        match invoke(ENTITY::ATTACH_ENTITY_TO_ENTITY, &cells) {
            Some(_) => {
                self.last_reason = "ready";
                state.on_attached(&cfg, attached, true, now_ms);
            }
            None => {
                self.last_reason = "attach_failed";
                state.fail(self.last_reason);
            }
        }
        emit_new(state, before)
    }

    /// Capability gate / empty weapon check / `Idle -> Fetch`, then confirmed attach chain.
    /// Reads the weapon through the corrected native chain after the signature gate.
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
        let read = self.read_weapon(player);
        if read.weapon == 0 {
            self.last_reason = "no_weapon";
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        let attached = if read.weapon_entity != (0, 0) { read.weapon_entity } else { state.weapon_entity };
        let _ = self.attach_entity(attached, pet, now_ms, state);
        emit_new(state, before)
    }

    /// Live entry for a key edge: capability gate (pure), signature/whitelist gate, one real
    /// weapon read, then `Idle -> Fetch -> Carry`. Never re-reads after the single read and never
    /// creates a ghost weapon when the read yields hash 0 or no weapon object entity.
    pub fn begin_live<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        uid: &str,
        pet: (u64, u64),
        player: (u64, u64),
        now_ms: u64,
        state: &mut HandoverState,
    ) -> String {
        self.last_reason = "none";
        if state.phase != HandoverPhase::Idle {
            return String::new();
        }
        let before = state.logs.len();
        let cfg = self.cfg.clone();
        let decision = capability::allow(caps, species, Action::FetchWeapon);
        if !decision.allowed {
            let _ = state.begin(
                caps, &cfg, species, uid, WeaponSnapshot::default(), pet, player, now_ms,
            );
            self.last_reason = state.reason;
            return emit_new(state, before);
        }
        let unknown = cfg.native_calls.iter().any(|s| resolve_weapon_native(s).is_none());
        if !cfg.signature_confirmed || unknown {
            let reason = if unknown { "unknown_symbol" } else { "signature_unconfirmed" };
            self.last_reason = reason;
            state.reset();
            state.uid = uid.to_string();
            state.species = species.to_string();
            state.pet = pet;
            state.player = player;
            state.fail(reason);
            return emit_new(state, before);
        }
        let snapshot = self.read_weapon(player);
        if !snapshot.usable() {
            let _ = state.begin(
                caps, &cfg, species, uid, WeaponSnapshot::default(), pet, player, now_ms,
            );
            self.last_reason = "no_weapon";
            return emit_new(state, before);
        }
        if !state.begin(caps, &cfg, species, uid, snapshot, pet, player, now_ms) {
            self.last_reason = state.reason;
            return emit_new(state, before);
        }
        let facts = facts_from_state(&cfg, state);
        if self.make_plan(&facts).is_none() {
            state.fail(self.last_reason);
            return emit_new(state, before);
        }
        let _ = self.attach_entity(snapshot.weapon_entity, pet, now_ms, state);
        emit_new(state, before)
    }

    /// Timeout sweep on the pure state machine (no native calls).
    pub fn tick(&mut self, now_ms: u64, state: &mut HandoverState) -> String {
        let before = state.logs.len();
        let cfg = self.cfg.clone();
        state.tick(&cfg, now_ms);
        emit_new(state, before)
    }

    /// Player-to-pet distance in centimetres via `ENTITY::GET_ENTITY_COORDS` (args=3).
    pub fn distance_cm(&self, a: (u64, u64), b: (u64, u64)) -> f32 {
        let invoke = self.invoke;
        let ca = invoke(ENTITY::GET_ENTITY_COORDS, &entity_coords_cells(a)).map(|r| r.vec3());
        let cb = invoke(ENTITY::GET_ENTITY_COORDS, &entity_coords_cells(b)).map(|r| r.vec3());
        match (ca, cb) {
            (Some(a), Some(b)) => {
                let dx = a.0 - b.0;
                let dy = a.1 - b.1;
                let dz = a.2 - b.2;
                (dx * dx + dy * dy + dz * dz).sqrt() * CM_PER_M
            }
            _ => f32::INFINITY,
        }
    }

    /// Confirmed detach + player receive chain; `Carry -> Done` only on real dispatch success.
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
        let chain = [
            (ENTITY::DETACH_ENTITY, detach_entity_cells(state.attached_entity)),
            (WEAPON::SET_CURRENT_PED_WEAPON, set_current_weapon_cells(player, weapon)),
            (WEAPON::SET_PED_AMMO_BY_TYPE, set_ped_ammo_cells(player, weapon, ammo)),
        ];
        for (hash, cells) in &chain {
            // All three are void natives (ret=null): VISE_OK dispatch is the success signal.
            if invoke(*hash, cells).is_none() {
                self.last_reason = "deliver_timeout";
                state.fail(self.last_reason);
                return emit_new(state, before);
            }
        }
        self.last_reason = "ready";
        state.finish_deliver(&cfg, player, ammo, true, now_ms);
        emit_new(state, before)
    }

    /// Return an attached weapon to the player without the state machine (disable cleanup).
    pub fn release_entity(
        &self,
        attached: (u64, u64),
        player: (u64, u64),
        weapon: u64,
        ammo: i32,
    ) -> bool {
        let invoke = self.invoke;
        if invoke(ENTITY::DETACH_ENTITY, &detach_entity_cells(attached)).is_none() {
            return false;
        }
        if invoke(WEAPON::SET_CURRENT_PED_WEAPON, &set_current_weapon_cells(player, weapon)).is_none() {
            return false;
        }
        invoke(WEAPON::SET_PED_AMMO_BY_TYPE, &set_ped_ammo_cells(player, weapon, ammo)).is_some()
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
        static CUR_WEAPON: RefCell<u64> = const { RefCell::new(0x123456789ABCDEF0) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        match id {
            WEAPON::GET_CURRENT_PED_WEAPON => {
                let hash = CUR_WEAPON.with(|w| *w.borrow());
                if let Some(p) = args.get(2).copied().filter(|p| *p != 0) {
                    // SAFETY: caller-owned 16-byte aligned stack cell lives across the call.
                    unsafe { *(p as *mut u64) = hash; }
                }
                if let Some(p) = args.get(3).copied().filter(|p| *p != 0) {
                    // SAFETY: second caller-owned aligned scalar cell.
                    unsafe { *(p as *mut u64) = 30; }
                }
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            WEAPON::GET_SELECTED_PED_WEAPON => {
                Some(NativeResult::from_vise_returns(&[CUR_WEAPON.with(|w| *w.borrow()), 0, 0, 0]))
            }
            WEAPON::GET_PED_AMMO_BY_TYPE => Some(NativeResult::from_vise_returns(&[30, 0, 0, 0])),
            WEAPON::GET_WEAPON_OBJECT_FROM_PED
            | WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX => {
                Some(NativeResult::from_vise_returns(&[11, 22, 0, 0]))
            }
            ENTITY::GET_ENTITY_COORDS => Some(NativeResult::from_vise_returns(&[0, 0, 0, 0])),
            _ => Some(NativeResult::from_vise_returns(&[1, 0, 0, 0])),
        }
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        CUR_WEAPON.with(|w| *w.borrow_mut() = 0x123456789ABCDEF0);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn recorded_hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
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
    fn plan_follows_config_order_and_matches_nativedb_args() {
        let cfg = HandoverConfig::embedded();
        let plan = build_plan(&cfg, &facts()).unwrap();
        assert!(plan.confirmed);
        assert_eq!(plan.calls.iter().map(|c| c.symbol).collect::<Vec<_>>(), WEAPON_SYMBOL_ORDER);
        assert_eq!(plan.calls.len(), 9);
        for (i, call) in plan.calls.iter().enumerate() {
            assert_eq!(call.cells.len(), WEAPON_SYMBOL_ARGS[i],
                "{} cells must equal nativedb args", call.symbol);
        }
        let attach = &plan.calls[5].cells;
        assert_eq!(attach[4], 0, "bone from config");
        assert_eq!(&attach[7..9], &[0u64, 0], "zero rotation vector3");
        assert_eq!(&attach[9..13], &[1, 1, 1, 0], "attach bool toggles");
        assert_eq!(attach[13], ATTACH_VERTEX);
        assert_eq!(plan.calls[6].cells, vec![11, 22, 0, 1], "detach entity + two bools");
        assert_eq!(plan.calls[7].cells.len(), 8);
        assert_eq!(plan.calls[8].cells, vec![5, 6, snap().weapon, 30, 0]);
    }

    #[test]
    fn cell_builders_match_nativedb_args_and_vector_packing() {
        let mut a = AlignedScalarCell::default();
        let mut b = AlignedScalarCell::default();
        let cur = get_current_weapon_cells((5, 6), &mut a, &mut b);
        assert_eq!(cur.len(), 5);
        assert_eq!(cur[0], 5);
        assert_eq!(cur[1], 6);
        assert_ne!(cur[2], 0);
        assert_ne!(cur[3], 0);
        assert_eq!(cur[4], 0);
        let attach = attach_entity_cells((11, 22), (3, 4), 4096, &[100, -50, 0]);
        assert_eq!(attach.len(), 14);
        assert_eq!(&attach[0..5], &[11, 22, 3, 4, 4096]);
        assert_eq!(attach[5], 1.0_f32.to_bits() as u64 | ((-0.5_f32).to_bits() as u64) << 32);
        assert_eq!(attach[6], 0.0_f32.to_bits() as u64);
        assert_eq!(detach_entity_cells((11, 22)), vec![11, 22, 0, 1]);
        assert_eq!(set_current_weapon_cells((5, 6), 99).len(), 8);
        assert_eq!(set_ped_ammo_cells((5, 6), 99, 30), vec![5, 6, 99, 30, 0]);
        assert_eq!(entity_coords_cells((5, 6)), vec![5, 6, 1]);
    }

    #[test]
    fn unconfirmed_signature_never_invokes_a_native() {
        reset();
        let mut cfg = HandoverConfig::embedded();
        cfg.signature_confirmed = false;
        let mut host = WeaponHost::with_config(cfg, recorder);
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
    fn confirmed_chain_emits_four_design_lines_and_calls_corrected_named_symbols() {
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
        assert_eq!(state.logs, [
            "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30",
            "interact: handover attached ent=11,22 bone=0",
            "interact: handover delivered to=5,6 ammo=30",
            "interact: handover done ok=1",
        ]);
        assert!(state.done_ok());
        assert!(!state.done_ok_without_delivered());
        assert_eq!(recorded_hashes(), vec![
            WEAPON::GET_CURRENT_PED_WEAPON,
            WEAPON::GET_SELECTED_PED_WEAPON,
            WEAPON::GET_PED_AMMO_BY_TYPE,
            WEAPON::GET_WEAPON_OBJECT_FROM_PED,
            ENTITY::ATTACH_ENTITY_TO_ENTITY,
            ENTITY::DETACH_ENTITY,
            WEAPON::SET_CURRENT_PED_WEAPON,
            WEAPON::SET_PED_AMMO_BY_TYPE,
        ]);
        let calls = recorded();
        let len_of = |id: u64| calls.iter().find(|(h, _)| *h == id).map(|(_, a)| a.len()).unwrap();
        assert_eq!(len_of(WEAPON::GET_CURRENT_PED_WEAPON), 5);
        assert_eq!(len_of(WEAPON::GET_SELECTED_PED_WEAPON), 2);
        assert_eq!(len_of(WEAPON::GET_PED_AMMO_BY_TYPE), 3);
        assert_eq!(len_of(WEAPON::GET_WEAPON_OBJECT_FROM_PED), 2);
        assert_eq!(len_of(ENTITY::ATTACH_ENTITY_TO_ENTITY), 14);
        assert_eq!(len_of(ENTITY::DETACH_ENTITY), 4);
        assert_eq!(len_of(WEAPON::SET_CURRENT_PED_WEAPON), 8);
        assert_eq!(len_of(WEAPON::SET_PED_AMMO_BY_TYPE), 5);
    }

    #[test]
    fn attach_failure_reports_attach_failed_and_never_delivers() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ENTITY::ATTACH_ENTITY_TO_ENTITY));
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

    #[test]
    fn begin_live_reads_once_then_attaches_and_delivers() {
        reset();
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        let b = host.begin_live(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), 1000, &mut state);
        assert_eq!(b, "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30\n\
            interact: handover attached ent=11,22 bone=0");
        assert_eq!(recorded_hashes(), vec![
            WEAPON::GET_CURRENT_PED_WEAPON,
            WEAPON::GET_SELECTED_PED_WEAPON,
            WEAPON::GET_PED_AMMO_BY_TYPE,
            WEAPON::GET_WEAPON_OBJECT_FROM_PED,
            ENTITY::ATTACH_ENTITY_TO_ENTITY,
        ]);
        let d = host.deliver(2000, &mut state);
        assert_eq!(d, "interact: handover delivered to=5,6 ammo=30\n\
            interact: handover done ok=1");
        assert!(state.done_ok());
    }

    #[test]
    fn begin_live_empty_weapon_never_attaches_or_creates_ghost() {
        reset();
        CUR_WEAPON.with(|w| *w.borrow_mut() = 0);
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        let line = host.begin_live(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), 1000, &mut state);
        assert_eq!(line, "interact: handover fail uid=u1 reason=no_weapon");
        assert!(!recorded_hashes().contains(&ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(!recorded_hashes().contains(&WEAPON::SET_CURRENT_PED_WEAPON));
        assert_eq!(state.weapon, 0);
        assert_eq!(state.phase, HandoverPhase::Fail);
    }

    #[test]
    fn begin_live_capability_denied_and_unconfirmed_call_no_native() {
        reset();
        let mut host = WeaponHost::with_config(confirmed_cfg(), recorder);
        let mut state = HandoverState::new();
        let line = host.begin_live(&CapabilityTable::embedded(), "cat", "u1", (3, 4), (5, 6), 1000, &mut state);
        assert!(line.starts_with("capability: denied species=cat action=fetch_weapon"));
        assert!(recorded_hashes().is_empty());

        reset();
        let mut cfg = HandoverConfig::embedded();
        cfg.signature_confirmed = false;
        let mut host = WeaponHost::with_config(cfg, recorder);
        let mut state = HandoverState::new();
        let line = host.begin_live(&CapabilityTable::embedded(), "dog", "u1", (3, 4), (5, 6), 1000, &mut state);
        assert_eq!(line, "interact: handover fail uid=u1 reason=signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn release_entity_detaches_and_returns_weapon() {
        reset();
        let host = WeaponHost::with_config(confirmed_cfg(), recorder);
        assert!(host.release_entity((11, 22), (5, 6), snap().weapon, 30));
        assert_eq!(recorded_hashes(), vec![
            ENTITY::DETACH_ENTITY,
            WEAPON::SET_CURRENT_PED_WEAPON,
            WEAPON::SET_PED_AMMO_BY_TYPE,
        ]);
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ENTITY::DETACH_ENTITY));
        assert!(!host.release_entity((11, 22), (5, 6), snap().weapon, 30));
    }

    #[test]
    fn distance_cm_uses_entity_coords_with_three_cell_args() {
        thread_local! {
            static COORDS: RefCell<Vec<(u64, u64, u64)>> = const { RefCell::new(Vec::new()) };
        }
        fn coords_rec(id: u64, args: &[u64]) -> Option<NativeResult> {
            if id == ENTITY::GET_ENTITY_COORDS {
                COORDS.with(|c| c.borrow_mut().push((args[0], args[1], args.len() as u64)));
                let (x, y, z): (f32, f32, f32) = if args[0] == 3 {
                    (0.0, 0.0, 0.0)
                } else {
                    (2.0, 0.0, 0.0)
                };
                let lo = x.to_bits() as u64 | ((y.to_bits() as u64) << 32);
                return Some(NativeResult::from_vise_returns(&[lo, z.to_bits() as u64, 0, 0]));
            }
            Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
        }
        let host = WeaponHost::with_config(confirmed_cfg(), coords_rec);
        let d = host.distance_cm((3, 4), (5, 6));
        assert!((d - 200.0).abs() < 0.01, "2 m = 200 cm, got {d}");
        COORDS.with(|c| assert!(c.borrow().iter().all(|(_, _, len)| *len == 3)));
    }
}
