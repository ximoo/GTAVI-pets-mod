//! Pure carrying-and-receiving handover state machine (Idle -> Fetch -> Carry -> Deliver -> Done/Fail).
//!
//! Scope is strictly "pet carries a weapon object and the player receives it": no autonomous
//! weapon pickup task is claimed. Capability and attack gates go through
//! `capability::allow(state, species, Action::FetchWeapon)` against `config/species.json`, with
//! no species branches here. Timing, bone and native-call declaration come from
//! `config/handover.json`; native out-pointer packing and dispatch belong to the host adapter.
//! Logging guarantees that `interact: handover done ok=1` is emitted only after a real
//! `interact: handover delivered` line, and that an empty weapon never creates a ghost entity.

use super::capability::{self, Action, CapabilityState};
use crate::ports_assets::Json;

pub const HANDOVER_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_HANDOVER_JSON: &str = include_str!("../../../../config/handover.json");

/// Declarative timing, attachment and native-chain metadata from `config/handover.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandoverConfig {
    pub schema_version: u32,
    pub attach_timeout_ms: u64,
    pub carry_timeout_ms: u64,
    pub deliver_timeout_ms: u64,
    /// Pet-to-player distance (cm) at which the carried weapon is handed back.
    pub deliver_distance_cm: u64,
    pub bone: u32,
    pub offset_x100: [i64; 3],
    pub detach_offset_x100: [i64; 3],
    pub signature_confirmed: bool,
    pub native_calls: Vec<String>,
}

impl HandoverConfig {
    pub fn parse(json: &str) -> Result<Self, &'static str> {
        let root = Json::parse(json).map_err(|_| "invalid handover json")?;
        if root.integer("schema_version") != Some(HANDOVER_SCHEMA_VERSION as i64) {
            return Err("unsupported handover schema");
        }
        let timing = root.get("timing").ok_or("missing timing")?;
        let attachment = root.get("attachment").ok_or("missing attachment")?;
        let chain = root.get("native_chain").ok_or("missing native_chain")?;
        let u64_field = |v: &Json, k: &str| -> Result<u64, &'static str> {
            let n = v.integer(k).ok_or("missing timing integer")?;
            u64::try_from(n).map_err(|_| "negative timing")
        };
        let triple = |v: &Json, k: &str| -> Result<[i64; 3], &'static str> {
            let arr = v.array(k).ok_or("missing offset array")?;
            if arr.len() != 3 {
                return Err("offset array must have 3 entries");
            }
            Ok([arr[0].as_i64().ok_or("bad offset")?,
                arr[1].as_i64().ok_or("bad offset")?,
                arr[2].as_i64().ok_or("bad offset")?])
        };
        let native_calls = chain.array("calls")
            .ok_or("missing native chain calls")?
            .iter()
            .map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
                .ok_or("bad native call symbol"))
            .collect::<Result<Vec<_>, _>>()?;
        let cfg = Self {
            schema_version: HANDOVER_SCHEMA_VERSION,
            attach_timeout_ms: u64_field(timing, "attach_timeout_ms")?,
            carry_timeout_ms: u64_field(timing, "carry_timeout_ms")?,
            deliver_timeout_ms: u64_field(timing, "deliver_timeout_ms")?,
            deliver_distance_cm: u64_field(timing, "deliver_distance_cm")?,
            bone: u32::try_from(attachment.integer("bone").ok_or("missing bone")?)
                .map_err(|_| "invalid bone")?,
            offset_x100: triple(attachment, "offset_x100")?,
            detach_offset_x100: triple(attachment, "detach_offset_x100")?,
            signature_confirmed: chain.boolean("signature_confirmed")
                .ok_or("missing signature_confirmed")?,
            native_calls,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_HANDOVER_JSON).expect("embedded handover config must be valid")
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.attach_timeout_ms == 0
            || self.carry_timeout_ms == 0
            || self.deliver_timeout_ms == 0
            || self.deliver_distance_cm == 0
            || self.native_calls.len() != 9
        {
            return Err("invalid handover config");
        }
        Ok(())
    }

    pub fn load_log(&self) -> String {
        format!(
            "interact: handover config schema={} signature_confirmed={} bone={}",
            self.schema_version, self.signature_confirmed as u8, self.bone
        )
    }
}

/// What the host observed about the player's weapon before a handover begins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WeaponSnapshot {
    pub weapon: u64,
    pub ammo: i32,
    pub weapon_entity: (u64, u64),
}

impl WeaponSnapshot {
    /// An empty weapon, negative ammo or missing weapon entity must never produce a ghost object.
    pub fn usable(&self) -> bool {
        self.weapon != 0 && self.ammo >= 0 && self.weapon_entity != (0, 0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HandoverPhase {
    #[default]
    Idle,
    Fetch,
    Carry,
    Deliver,
    Done,
    Fail,
}

/// Pure state of one handover attempt. Host adapters drive `begin`, `on_attached`,
/// `begin_deliver`, `finish_deliver` and `tick`; no native call happens in this module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandoverState {
    pub phase: HandoverPhase,
    pub uid: String,
    pub species: String,
    pub weapon: u64,
    pub ammo: i32,
    pub weapon_entity: (u64, u64),
    pub pet: (u64, u64),
    pub player: (u64, u64),
    pub bone: u32,
    pub attached_entity: (u64, u64),
    pub started_ms: u64,
    pub deliver_started_ms: Option<u64>,
    pub delivered: bool,
    pub reason: &'static str,
    pub logs: Vec<String>,
}

impl HandoverState {
    pub fn new() -> Self {
        Self { reason: "none", ..Self::default() }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn log_lines(&self) -> &[String] {
        &self.logs
    }

    pub fn emit_logs(&self) {
        for line in &self.logs {
            crate::log(line);
        }
    }

    /// `interact: handover done ok=1` is valid only when a real delivered line was logged.
    pub fn done_ok(&self) -> bool {
        self.phase == HandoverPhase::Done && self.delivered && self.has_delivered_line()
    }

    pub fn has_delivered_line(&self) -> bool {
        self.logs.iter().any(|l| l.starts_with("interact: handover delivered "))
    }

    pub fn done_ok_without_delivered(&self) -> bool {
        self.logs.iter().any(|l| l == "interact: handover done ok=1")
            && !self.has_delivered_line()
    }

    pub fn fail(&mut self, reason: &'static str) {
        self.phase = HandoverPhase::Fail;
        self.reason = reason;
        self.logs.push(format!("interact: handover fail uid={} reason={}", self.uid, reason));
    }

    /// Capability gate + empty-weapon check, then `Idle -> Fetch` with the exact begin line.
    pub fn begin<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        cfg: &HandoverConfig,
        species: &str,
        uid: &str,
        snapshot: WeaponSnapshot,
        pet: (u64, u64),
        player: (u64, u64),
        now_ms: u64,
    ) -> bool {
        if self.phase != HandoverPhase::Idle {
            return false;
        }
        self.reset();
        self.uid = uid.to_string();
        self.species = species.to_string();
        self.pet = pet;
        self.player = player;

        let decision = capability::allow(caps, species, Action::FetchWeapon);
        if !decision.allowed {
            self.logs.push(decision.log_line(species, Action::FetchWeapon));
            self.fail(decision.reason);
            return false;
        }
        if !snapshot.usable() {
            self.fail("no_weapon");
            return false;
        }
        self.weapon = snapshot.weapon;
        self.ammo = snapshot.ammo;
        self.weapon_entity = snapshot.weapon_entity;
        self.bone = cfg.bone;
        self.started_ms = now_ms;
        self.phase = HandoverPhase::Fetch;
        self.logs.push(format!(
            "interact: handover begin uid={} weapon=0x{:016X} ammo={}",
            uid, snapshot.weapon, snapshot.ammo
        ));
        true
    }

    /// `Fetch -> Carry` when the host confirms attachment of a real weapon entity.
    pub fn on_attached(
        &mut self,
        cfg: &HandoverConfig,
        attached: (u64, u64),
        ok: bool,
        now_ms: u64,
    ) -> bool {
        if self.phase != HandoverPhase::Fetch {
            return false;
        }
        if !ok || attached == (0, 0) || now_ms.saturating_sub(self.started_ms) > cfg.attach_timeout_ms {
            self.fail("attach_failed");
            return false;
        }
        self.attached_entity = attached;
        self.phase = HandoverPhase::Carry;
        self.logs.push(format!(
            "interact: handover attached ent={},{} bone={}",
            attached.0, attached.1, self.bone
        ));
        true
    }

    /// `Carry -> Deliver` once the pet reaches the player side.
    pub fn begin_deliver(&mut self, cfg: &HandoverConfig, now_ms: u64) -> bool {
        if self.phase != HandoverPhase::Carry {
            return false;
        }
        if now_ms.saturating_sub(self.started_ms) > cfg.carry_timeout_ms {
            self.fail("deliver_timeout");
            return false;
        }
        self.deliver_started_ms = Some(now_ms);
        self.phase = HandoverPhase::Deliver;
        true
    }

    /// `Deliver -> Done` only after a confirmed detach with matching target and ammo.
    pub fn finish_deliver(
        &mut self,
        cfg: &HandoverConfig,
        target: (u64, u64),
        ammo: i32,
        ok: bool,
        now_ms: u64,
    ) -> bool {
        if self.phase != HandoverPhase::Deliver {
            return false;
        }
        let started = self.deliver_started_ms.unwrap_or(self.started_ms);
        if !ok || target != self.player || ammo != self.ammo
            || now_ms.saturating_sub(started) > cfg.deliver_timeout_ms
        {
            self.fail("deliver_timeout");
            return false;
        }
        self.delivered = true;
        self.phase = HandoverPhase::Done;
        self.logs.push(format!(
            "interact: handover delivered to={},{} ammo={}",
            target.0, target.1, ammo
        ));
        self.logs.push("interact: handover done ok=1".to_string());
        true
    }

    /// Timeout sweep for every in-flight phase; returns true on a transition to `Fail`.
    pub fn tick(&mut self, cfg: &HandoverConfig, now_ms: u64) -> bool {
        match self.phase {
            HandoverPhase::Fetch if now_ms.saturating_sub(self.started_ms) > cfg.attach_timeout_ms => {
                self.fail("attach_failed");
                true
            }
            HandoverPhase::Carry if now_ms.saturating_sub(self.started_ms) > cfg.carry_timeout_ms => {
                self.fail("deliver_timeout");
                true
            }
            HandoverPhase::Deliver => {
                let started = self.deliver_started_ms.unwrap_or(self.started_ms);
                if now_ms.saturating_sub(started) > cfg.deliver_timeout_ms {
                    self.fail("deliver_timeout");
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    fn cfg() -> HandoverConfig {
        HandoverConfig::embedded()
    }

    fn snap() -> WeaponSnapshot {
        WeaponSnapshot { weapon: 0x123456789ABCDEF0, ammo: 30, weapon_entity: (11, 22) }
    }

    fn begin_ok(species: &str) -> HandoverState {
        let caps = CapabilityTable::embedded();
        let mut s = HandoverState::new();
        assert!(s.begin(&caps, &cfg(), species, "u1", snap(), (3, 4), (5, 6), 1000));
        s
    }

    fn complete(mut s: HandoverState) -> HandoverState {
        assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
        assert!(s.begin_deliver(&cfg(), 2000));
        assert!(s.finish_deliver(&cfg(), (5, 6), 30, true, 2100));
        s
    }

    #[test]
    fn embedded_config_parses_defaults_and_confirmed_signature() {
        let c = cfg();
        assert_eq!(c.schema_version, 1);
        assert_eq!(c.attach_timeout_ms, 1500);
        assert_eq!(c.carry_timeout_ms, 6000);
        assert_eq!(c.deliver_timeout_ms, 6000);
        assert_eq!(c.deliver_distance_cm, 250);
        assert_eq!(c.offset_x100, [0, 0, 0]);
        assert_eq!(c.detach_offset_x100, [0, -100, 0]);
        assert_eq!(c.native_calls.len(), 9);
        assert!(c.signature_confirmed);
        assert!(c.load_log().contains("signature_confirmed=1"));
    }

    #[test]
    fn unconfirmed_signature_is_still_parseable_and_rejects_zero_deliver_distance() {
        let raw = EMBEDDED_HANDOVER_JSON.replace("\"signature_confirmed\": true", "\"signature_confirmed\": false");
        let c = HandoverConfig::parse(&raw).unwrap();
        assert!(!c.signature_confirmed);
        let zero = EMBEDDED_HANDOVER_JSON.replace("\"deliver_distance_cm\": 250", "\"deliver_distance_cm\": 0");
        assert_eq!(HandoverConfig::parse(&zero), Err("invalid handover config"));
    }

    #[test]
    fn config_rejects_bad_schema_zero_timeout_and_wrong_chain_length() {
        assert_eq!(HandoverConfig::parse("{}"), Err("unsupported handover schema"));
        let bad = EMBEDDED_HANDOVER_JSON.replace("\"attach_timeout_ms\": 1500", "\"attach_timeout_ms\": 0");
        assert_eq!(HandoverConfig::parse(&bad), Err("invalid handover config"));
        let mut c = cfg();
        c.native_calls.pop();
        assert_eq!(c.validate(), Err("invalid handover config"));
    }

    #[test]
    fn config_override_changes_timing_without_code_change() {
        let raw = EMBEDDED_HANDOVER_JSON.replace("\"deliver_timeout_ms\": 6000", "\"deliver_timeout_ms\": 50");
        let c = HandoverConfig::parse(&raw).unwrap();
        assert_eq!(c.deliver_timeout_ms, 50);
    }

    #[test]
    fn capability_gate_data_driven_without_species_branch() {
        let caps = CapabilityTable::embedded();
        let mut s = HandoverState::new();
        assert!(!s.begin(&caps, &cfg(), "cat", "u1", snap(), (3, 4), (5, 6), 1000));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "no_fetch_weapon");
        assert_eq!(s.logs[0],
            "capability: denied species=cat action=fetch_weapon reason=no_fetch_weapon");
        assert_eq!(s.logs[1], "interact: handover fail uid=u1 reason=no_fetch_weapon");
        for species in ["bird", "horse", "alligator", "wildlife", "dragon"] {
            let mut s = HandoverState::new();
            assert!(!s.begin(&caps, &cfg(), species, "u1", snap(), (3, 4), (5, 6), 1000));
            assert_eq!(s.phase, HandoverPhase::Fail);
        }
    }

    #[test]
    fn empty_weapon_only_emits_no_weapon_fail_without_ghost_entity() {
        let caps = CapabilityTable::embedded();
        let mut s = HandoverState::new();
        assert!(!s.begin(&caps, &cfg(), "dog", "u1", WeaponSnapshot::default(), (3, 4), (5, 6), 1000));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "no_weapon");
        assert_eq!(s.weapon, 0);
        assert_eq!(s.ammo, 0);
        assert_eq!(s.weapon_entity, (0, 0));
        assert_eq!(s.attached_entity, (0, 0));
        assert!(!s.delivered);
        assert!(!s.done_ok());
        assert_eq!(s.logs, ["interact: handover fail uid=u1 reason=no_weapon"]);
    }

    #[test]
    fn missing_weapon_entity_or_negative_ammo_is_no_weapon() {
        let caps = CapabilityTable::embedded();
        for bad in [
            WeaponSnapshot { weapon: 99, ammo: -1, weapon_entity: (1, 2) },
            WeaponSnapshot { weapon: 99, ammo: 5, weapon_entity: (0, 0) },
        ] {
            assert!(!bad.usable());
            let mut s = HandoverState::new();
            assert!(!s.begin(&caps, &cfg(), "dog", "u1", bad, (3, 4), (5, 6), 0));
            assert_eq!(s.reason, "no_weapon");
            assert_eq!(s.logs.len(), 1);
        }
    }

    #[test]
    fn full_success_emits_four_exact_design_log_lines_in_order() {
        let s = complete(begin_ok("dog"));
        assert_eq!(s.phase, HandoverPhase::Done);
        assert!(s.done_ok());
        assert!(!s.done_ok_without_delivered());
        assert_eq!(s.logs, vec![
            "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30",
            "interact: handover attached ent=11,22 bone=0",
            "interact: handover delivered to=5,6 ammo=30",
            "interact: handover done ok=1",
        ]);
    }

    #[test]
    fn attach_failure_never_reaches_carry_or_done() {
        let mut s = begin_ok("dog");
        assert!(!s.on_attached(&cfg(), (11, 22), false, 1100));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "attach_failed");
        assert_eq!(s.logs.last().unwrap(), "interact: handover fail uid=u1 reason=attach_failed");
        assert!(!s.has_delivered_line());
        assert!(!s.done_ok());
    }

    #[test]
    fn zero_attached_entity_counts_as_attach_failed() {
        let mut s = begin_ok("dog");
        assert!(!s.on_attached(&cfg(), (0, 0), true, 1100));
        assert_eq!(s.reason, "attach_failed");
        assert_eq!(s.attached_entity, (0, 0));
        assert!(!s.done_ok());
    }

    #[test]
    fn fetch_timeout_fails_with_attach_failed() {
        let mut s = begin_ok("dog");
        assert!(!s.tick(&cfg(), 2500));
        assert!(s.tick(&cfg(), 2501));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "attach_failed");
        assert_eq!(s.logs.len(), 2);
    }

    #[test]
    fn carry_timeout_fails_with_deliver_timeout() {
        let mut s = begin_ok("dog");
        assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
        assert!(!s.tick(&cfg(), 7000));
        assert!(s.tick(&cfg(), 7001));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "deliver_timeout");
        assert!(!s.done_ok());
    }

    #[test]
    fn deliver_timeout_fails_with_deliver_timeout() {
        let mut s = begin_ok("dog");
        assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
        assert!(s.begin_deliver(&cfg(), 7000));
        assert!(!s.tick(&cfg(), 13000));
        assert!(s.tick(&cfg(), 13001));
        assert_eq!(s.phase, HandoverPhase::Fail);
        assert_eq!(s.reason, "deliver_timeout");
        assert!(!s.has_delivered_line());
        assert!(!s.done_ok());
    }

    #[test]
    fn delivery_with_wrong_target_or_ammo_fails_without_ok_line() {
        for (target, ammo) in [((9, 9), 30), ((5, 6), 29)] {
            let mut s = begin_ok("dog");
            assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
            assert!(s.begin_deliver(&cfg(), 2000));
            assert!(!s.finish_deliver(&cfg(), target, ammo, true, 2100));
            assert_eq!(s.phase, HandoverPhase::Fail);
            assert_eq!(s.reason, "deliver_timeout");
            assert!(!s.done_ok_without_delivered());
            assert!(!s.has_delivered_line());
        }
    }

    #[test]
    fn native_failure_on_deliver_never_logs_ok_1() {
        let mut s = begin_ok("dog");
        assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
        assert!(s.begin_deliver(&cfg(), 2000));
        assert!(!s.finish_deliver(&cfg(), (5, 6), 30, false, 2100));
        assert_eq!(s.reason, "deliver_timeout");
        assert!(!s.done_ok());
        assert!(!s.logs.iter().any(|l| l.contains("ok=1")));
    }

    #[test]
    fn phase_transitions_reject_out_of_order_calls() {
        let mut s = HandoverState::new();
        assert!(!s.on_attached(&cfg(), (1, 2), true, 10));
        assert!(!s.begin_deliver(&cfg(), 20));
        assert!(!s.finish_deliver(&cfg(), (5, 6), 30, true, 30));
        assert!(!s.tick(&cfg(), 40));
        assert!(s.begin(&CapabilityTable::embedded(), &cfg(), "dog", "u1", snap(), (3, 4), (5, 6), 1000));
        assert!(!s.begin(&CapabilityTable::embedded(), &cfg(), "dog", "u1", snap(), (3, 4), (5, 6), 1001));
        assert!(!s.begin_deliver(&cfg(), 1100));
        assert!(!s.finish_deliver(&cfg(), (5, 6), 30, true, 1100));
    }

    #[test]
    fn reset_allows_next_handover_with_clean_logs() {
        let mut s = complete(begin_ok("dog"));
        assert!(s.done_ok());
        s.reset();
        assert_eq!(s.phase, HandoverPhase::Idle);
        assert!(s.logs.is_empty());
        assert_eq!(s.reason, "none");
        assert!(!s.done_ok());
        let s2 = complete(begin_ok("dog"));
        assert_eq!(s2.logs.len(), 4);
    }

    #[test]
    fn no_done_ok_ever_appears_without_delivered_line() {
        let mut s = begin_ok("dog");
        assert!(s.on_attached(&cfg(), (11, 22), true, 1100));
        assert!(s.begin_deliver(&cfg(), 2000));
        assert!(!s.done_ok_without_delivered());
        assert!(s.finish_deliver(&cfg(), (5, 6), 30, true, 2100));
        let delivered = s.has_delivered_line();
        assert!(delivered);
        assert!(s.logs.iter().position(|l| l == "interact: handover done ok=1")
            .unwrap() > s.logs.iter().position(|l| l.starts_with("interact: handover delivered "))
            .unwrap());
    }
}
