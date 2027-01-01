//! Shared stealth enemy marking chain for every species whose capability matrix grants
//! `StealthMark` (design §2.5 / §5.6).
//!
//! Pure, offline-testable decision logic only: capability gate, distance / view-cone /
//! cooldown filtering, alive + hostile + target-type validation and deduplication.
//! Probe thresholds, tag identity and the declared native call order all live in
//! `config/mark.json`; there are no species branches and no hardcoded limits.
//! Real tag / discoverable / blip effects are performed by the host adapter, never by
//! drawing a substitute marker.

use std::collections::BTreeSet;

use crate::features::capability::{self, Action, CapabilityState};
use crate::ports_assets::{AssetError, Json};

pub const MARK_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_MARK_JSON: &str = include_str!("../../../../config/mark.json");

/// Declarative probe thresholds and native-chain declaration from `config/mark.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkConfig {
    pub schema_version: u32,
    pub max_distance_cm: u64,
    pub cone_half_angle_deg: u64,
    pub cooldown_ms: u64,
    pub max_targets_per_attempt: usize,
    pub require_alive: bool,
    pub require_hostile: bool,
    pub min_target_hp: i64,
    pub hostile_probe_radius_cm: u64,
    pub target_types: Vec<String>,
    pub tag_name: String,
    pub tag_id: u64,
    pub known_flag: u64,
    pub discovered_flag: u64,
    pub signature_confirmed: bool,
    pub readback_call: String,
    pub native_calls: Vec<String>,
}

impl MarkConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(MARK_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let probe = root.get("probe").ok_or(AssetError::SchemaMismatch)?;
        let tag = root.get("tag").ok_or(AssetError::SchemaMismatch)?;
        let chain = root.get("native_chain").ok_or(AssetError::SchemaMismatch)?;

        let u64_field = |v: &Json, k: &str| -> Result<u64, AssetError> {
            let n = v.integer(k).ok_or(AssetError::SchemaMismatch)?;
            u64::try_from(n).map_err(|_| AssetError::SchemaMismatch)
        };
        let bool_field = |v: &Json, k: &str| -> Result<bool, AssetError> {
            v.boolean(k).ok_or(AssetError::SchemaMismatch)
        };
        let max_distance_cm = u64_field(probe, "max_distance_cm")?;
        let cone_half_angle_deg = u64_field(probe, "cone_half_angle_deg")?;
        let cooldown_ms = u64_field(probe, "cooldown_ms")?;
        let max_targets_per_attempt =
            usize::try_from(u64_field(probe, "max_targets_per_attempt")?)
                .map_err(|_| AssetError::SchemaMismatch)?;
        let min_target_hp = probe.integer("min_target_hp").ok_or(AssetError::SchemaMismatch)?;
        let hostile_probe_radius_cm = u64_field(probe, "hostile_probe_radius_cm")?;
        let target_types = probe.array("target_types")
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
                .ok_or(AssetError::SchemaMismatch))
            .collect::<Result<Vec<_>, _>>()?;
        let native_calls = chain.array("calls")
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
                .ok_or(AssetError::SchemaMismatch))
            .collect::<Result<Vec<_>, _>>()?;

        let readback_call = chain.string("readback").filter(|s| !s.is_empty())
            .ok_or(AssetError::SchemaMismatch)?.to_string();
        let cfg = Self {
            schema_version: MARK_SCHEMA_VERSION,
            max_distance_cm,
            cone_half_angle_deg,
            cooldown_ms,
            max_targets_per_attempt,
            require_alive: bool_field(probe, "require_alive")?,
            require_hostile: bool_field(probe, "require_hostile")?,
            min_target_hp,
            hostile_probe_radius_cm,
            target_types,
            tag_name: tag.string("name").filter(|s| !s.is_empty())
                .ok_or(AssetError::SchemaMismatch)?.to_string(),
            tag_id: u64_field(tag, "id")?,
            known_flag: u64_field(tag, "known")?,
            discovered_flag: u64_field(tag, "discovered")?,
            signature_confirmed: bool_field(chain, "signature_confirmed")?,
            readback_call,
            native_calls,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_MARK_JSON).expect("embedded mark config must be valid")
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.max_distance_cm == 0
            || self.hostile_probe_radius_cm == 0
            || self.cone_half_angle_deg == 0
            || self.cone_half_angle_deg > 180
            || self.max_targets_per_attempt == 0
            || self.target_types.is_empty()
            || self.native_calls.len() != 4
            || self.readback_call.is_empty()
            || self.tag_id == 0
        {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(())
    }

    pub fn target_type_allowed(&self, target_type: &str) -> bool {
        self.target_types.iter().any(|t| t == target_type)
    }

    pub fn load_log(&self) -> String {
        format!(
            "mark: loaded schema={} max_distance_cm={} cone_half_angle_deg={} cooldown_ms={} signature_confirmed={}",
            self.schema_version, self.max_distance_cm, self.cone_half_angle_deg,
            self.cooldown_ms, self.signature_confirmed as u8
        )
    }
}

/// World observation of one candidate enemy supplied by the host on the script tick.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkTarget {
    pub ent: (u64, u64),
    pub distance_cm: f32,
    pub angle_deg: f32,
    pub hp: i64,
    pub alive: bool,
    pub hostile: bool,
    pub target_type: String,
    pub already_tagged: bool,
}

impl MarkTarget {
    pub fn valid_coords(&self) -> bool {
        self.distance_cm.is_finite() && self.angle_deg.is_finite()
            && self.distance_cm >= 0.0 && self.angle_deg >= 0.0
    }
}

/// Bounded dedup and cooldown state for one marking link; never draws or invents a blip.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkState {
    pub tagged: BTreeSet<(u64, u64)>,
    pub last_mark_ms: Option<u64>,
    pub last_attempt: Option<MarkAttempt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkAttempt {
    pub pet_name: String,
    pub target: (u64, u64),
    pub ok: bool,
    pub reason: &'static str,
}

impl MarkAttempt {
    pub fn log_line(&self) -> String {
        log_result(&self.pet_name, self.target, self.ok, self.reason)
    }
}

/// `stealth: mark pet=<name> target=<a,b> ok=<0|1>` (+ ` reason=<...>` on failure).
pub fn log_result(pet_name: &str, target: (u64, u64), ok: bool, reason: &'static str) -> String {
    if ok {
        format!("stealth: mark pet={pet_name} target={},{} ok=1", target.0, target.1)
    } else {
        format!("stealth: mark pet={pet_name} target={},{} ok=0 reason={reason}",
            target.0, target.1)
    }
}

impl MarkState {
    pub fn is_tagged(&self, ent: (u64, u64)) -> bool {
        self.tagged.contains(&ent)
    }

    pub fn in_cooldown(&self, cfg: &MarkConfig, now_ms: u64) -> bool {
        self.last_mark_ms
            .is_some_and(|last| now_ms.saturating_sub(last) < cfg.cooldown_ms)
    }

    /// Record the outcome of one host attempt. Only a confirmed native success enters the
    /// dedup set; a failure still starts the cooldown to avoid native-call spam.
    pub fn record_result(
        &mut self,
        pet_name: &str,
        target: (u64, u64),
        now_ms: u64,
        ok: bool,
        reason: &'static str,
    ) -> String {
        self.last_mark_ms = Some(now_ms);
        if ok {
            self.tagged.insert(target);
        }
        self.last_attempt = Some(MarkAttempt {
            pet_name: pet_name.to_string(),
            target,
            ok,
            reason,
        });
        log_result(pet_name, target, ok, reason)
    }
}

/// Pure decision: capability, cooldown, candidate validity and nearest-in-cone selection.
/// Does not mutate [`MarkState`]; the host calls [`MarkState::record_result`] after the
/// real native chain reports its outcome.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkDecision {
    pub capability: capability::Decision,
    pub target: Option<MarkTarget>,
    pub reason: &'static str,
    pub logs: Vec<String>,
}

fn classify_rejection(cfg: &MarkConfig, state: &MarkState, t: &MarkTarget) -> &'static str {
    if cfg.require_alive && (!t.alive || t.hp < cfg.min_target_hp) {
        "dead_target"
    } else if cfg.require_hostile && !t.hostile {
        "not_hostile"
    } else if !cfg.target_type_allowed(&t.target_type) {
        "unsupported_target_type"
    } else if t.already_tagged || state.is_tagged(t.ent) {
        "already_tagged"
    } else if t.distance_cm > cfg.max_distance_cm as f32 {
        "out_of_range"
    } else if t.angle_deg > cfg.cone_half_angle_deg as f32 {
        "outside_cone"
    } else {
        "no_candidates"
    }
}

pub fn evaluate<S: CapabilityState + ?Sized>(
    caps: &S,
    cfg: &MarkConfig,
    state: &MarkState,
    pet_name: &str,
    species: &str,
    candidates: &[MarkTarget],
    now_ms: u64,
) -> MarkDecision {
    let cap = capability::allow(caps, species, Action::StealthMark);
    if !cap.allowed {
        let reason = cap.reason;
        let cap_log = cap.log_line(species, Action::StealthMark);
        return MarkDecision {
            capability: cap,
            target: None,
            reason,
            logs: vec![cap_log, log_result(pet_name, (0, 0), false, reason)],
        };
    }

    let nearest = candidates.iter()
        .filter(|t| t.valid_coords())
        .min_by(|a, b| a.distance_cm.total_cmp(&b.distance_cm));
    let probe_target = nearest.map(|t| t.ent).unwrap_or((0, 0));

    if state.in_cooldown(cfg, now_ms) {
        return MarkDecision {
            capability: cap,
            target: None,
            reason: "cooldown",
            logs: vec![log_result(pet_name, probe_target, false, "cooldown")],
        };
    }

    let mut eligible: Vec<&MarkTarget> = candidates.iter()
        .filter(|t| {
            t.valid_coords()
                && (!cfg.require_alive || (t.alive && t.hp >= cfg.min_target_hp))
                && (!cfg.require_hostile || t.hostile)
                && cfg.target_type_allowed(&t.target_type)
                && !t.already_tagged
                && !state.is_tagged(t.ent)
                && t.distance_cm <= cfg.max_distance_cm as f32
                && t.angle_deg <= cfg.cone_half_angle_deg as f32
        })
        .collect();
    eligible.sort_by(|a, b| a.distance_cm.total_cmp(&b.distance_cm));
    eligible.truncate(cfg.max_targets_per_attempt);

    if let Some(target) = eligible.first() {
        return MarkDecision {
            capability: cap,
            target: Some((*target).clone()),
            reason: "ready",
            logs: Vec::new(),
        };
    }

    let reason = nearest
        .map(|t| classify_rejection(cfg, state, t))
        .unwrap_or("no_candidates");
    MarkDecision {
        capability: cap,
        target: None,
        reason,
        logs: vec![log_result(pet_name, probe_target, false, reason)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    fn target(ent: (u64, u64), dist: f32, angle: f32) -> MarkTarget {
        MarkTarget {
            ent,
            distance_cm: dist,
            angle_deg: angle,
            hp: 100,
            alive: true,
            hostile: true,
            target_type: "hostile_ped".into(),
            already_tagged: false,
        }
    }

    #[test]
    fn embedded_config_parses_and_defaults_unconfirmed() {
        let cfg = MarkConfig::embedded();
        assert_eq!(cfg.schema_version, 1);
        assert_eq!(cfg.max_distance_cm, 2500);
        assert_eq!(cfg.cone_half_angle_deg, 45);
        assert_eq!(cfg.cooldown_ms, 1200);
        assert_eq!(cfg.target_types, ["hostile_ped", "suspicious_ped"]);
        assert_eq!(cfg.native_calls, [
            "ENTITY::_HAS_ENTITY_TAG",
            "ENTITY::_ADD_ENTITY_TAG",
            "PLAYER::_MARK_DISCOVERABLE_KNOWN",
            "PLAYER::_MARK_DISCOVERABLE_DISCOVERED",
        ]);
        assert_eq!(cfg.readback_call, "ENTITY::_HAS_ENTITY_TAG");
        assert_eq!(cfg.hostile_probe_radius_cm, 150);
        assert!(!cfg.signature_confirmed);
        assert!(cfg.load_log().contains("signature_confirmed=0"));
        assert_eq!(MarkConfig::parse("{}"), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn config_override_changes_probe_without_code_change() {
        let raw = EMBEDDED_MARK_JSON.replace("\"max_distance_cm\": 2500", "\"max_distance_cm\": 900");
        let cfg = MarkConfig::parse(&raw).unwrap();
        assert_eq!(cfg.max_distance_cm, 900);
        let caps = CapabilityTable::embedded();
        let d = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat",
            &[target((1, 2), 1200.0, 0.0)], 5000);
        assert_eq!(d.reason, "out_of_range");
    }

    #[test]
    fn capability_gate_admits_only_matrix_species() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let candidates = [target((10, 20), 300.0, 5.0)];
        for species in ["cat", "bird"] {
            let d = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", species, &candidates, 1000);
            assert!(d.capability.allowed);
            assert_eq!(d.target.as_ref().map(|t| t.ent), Some((10, 20)));
            assert!(d.logs.is_empty());
        }
        for species in ["dog", "horse", "alligator", "wildlife", "unknown"] {
            let d = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", species, &candidates, 1000);
            assert!(!d.capability.allowed);
            assert!(d.target.is_none());
            assert_eq!(d.logs[0], format!(
                "capability: denied species={species} action=stealth_mark reason={}",
                if species == "unknown" { "unknown_species" } else { "no_stealth_mark" }
            ));
            assert_eq!(d.logs[1],
                format!("stealth: mark pet=Mimi target=0,0 ok=0 reason={}", d.reason));
        }
    }

    #[test]
    fn selects_nearest_valid_target_within_distance_and_cone() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let candidates = [
            target((3, 4), 1800.0, 10.0),
            target((5, 6), 400.0, 20.0),
            target((7, 8), 100.0, 60.0),
        ];
        let d = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "bird", &candidates, 1000);
        assert_eq!(d.reason, "ready");
        assert_eq!(d.target.unwrap().ent, (5, 6));
    }

    #[test]
    fn rejects_out_of_range_and_outside_cone_with_exact_log() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let far = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat",
            &[target((1, 2), 2501.0, 0.0)], 1000);
        assert_eq!(far.reason, "out_of_range");
        assert_eq!(far.logs[0], "stealth: mark pet=Mimi target=1,2 ok=0 reason=out_of_range");

        let wide = evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat",
            &[target((9, 9), 100.0, 46.0)], 1000);
        assert_eq!(wide.reason, "outside_cone");
        assert_eq!(wide.logs[0], "stealth: mark pet=Mimi target=9,9 ok=0 reason=outside_cone");
    }

    #[test]
    fn rejects_dead_non_hostile_and_unknown_target_type() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let mut dead = target((1, 1), 100.0, 0.0);
        dead.alive = false;
        assert_eq!(evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat", &[dead], 1000).reason,
            "dead_target");

        let mut friendly = target((2, 2), 100.0, 0.0);
        friendly.hostile = false;
        assert_eq!(evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat", &[friendly], 1000).reason,
            "not_hostile");

        let mut unknown = target((3, 3), 100.0, 0.0);
        unknown.target_type = "civilian_ped".into();
        assert_eq!(evaluate(&caps, &cfg, &MarkState::default(), "Mimi", "cat", &[unknown], 1000).reason,
            "unsupported_target_type");
    }

    #[test]
    fn deduplicates_existing_tags_and_local_state() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let mut state = MarkState::default();
        let mut t = target((4, 8), 200.0, 0.0);
        t.already_tagged = true;
        assert_eq!(evaluate(&caps, &cfg, &state, "Mimi", "cat", &[t.clone()], 1000).reason,
            "already_tagged");
        t.already_tagged = false;
        assert!(state.record_result("Mimi", t.ent, 1000, true, "ready")
            .ends_with("ok=1"));
        assert!(state.is_tagged(t.ent));
        assert_eq!(evaluate(&caps, &cfg, &state, "Mimi", "bird", &[t], 5000).reason,
            "already_tagged");
    }

    #[test]
    fn failure_never_poisons_dedup_set_but_starts_cooldown() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let mut state = MarkState::default();
        let line = state.record_result("Mimi", (11, 22), 1000, false, "native_failed");
        assert_eq!(line, "stealth: mark pet=Mimi target=11,22 ok=0 reason=native_failed");
        assert!(!state.is_tagged((11, 22)));
        assert_eq!(evaluate(&caps, &cfg, &state, "Mimi", "cat",
            &[target((11, 22), 100.0, 0.0)], 1500).reason, "cooldown");
        assert_eq!(evaluate(&caps, &cfg, &state, "Mimi", "cat",
            &[target((11, 22), 100.0, 0.0)], 2200).reason, "ready");
    }

    #[test]
    fn native_call_failed_reason_never_marks_target_as_tagged() {
        let cfg = MarkConfig::embedded();
        let mut state = MarkState::default();
        let line = state.record_result("Mimi", (77, 88), 3000, false, "native_call_failed");
        assert_eq!(line, "stealth: mark pet=Mimi target=77,88 ok=0 reason=native_call_failed");
        assert!(!state.is_tagged((77, 88)));
        assert_eq!(state.last_attempt.as_ref().unwrap().reason, "native_call_failed");
        assert!(state.in_cooldown(&cfg, 3500));
    }

    #[test]
    fn cooldown_and_missing_candidates_are_reported() {
        let caps = CapabilityTable::embedded();
        let cfg = MarkConfig::embedded();
        let mut state = MarkState::default();
        assert_eq!(evaluate(&caps, &cfg, &state, "Mimi", "cat", &[], 1000).reason,
            "no_candidates");
        state.last_mark_ms = Some(100);
        let d = evaluate(&caps, &cfg, &state, "Mimi", "cat",
            &[target((6, 7), 250.0, 0.0)], 500);
        assert_eq!(d.reason, "cooldown");
        assert_eq!(d.logs[0], "stealth: mark pet=Mimi target=6,7 ok=0 reason=cooldown");
    }

    #[test]
    fn invalid_config_and_invalid_coords_are_rejected() {
        let mut cfg = MarkConfig::embedded();
        cfg.cone_half_angle_deg = 0;
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = MarkConfig::embedded();
        cfg.native_calls.clear();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = MarkConfig::embedded();
        cfg.readback_call.clear();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = MarkConfig::embedded();
        cfg.hostile_probe_radius_cm = 0;
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        let mut nan = target((1, 2), 100.0, 0.0);
        nan.distance_cm = f32::NAN;
        assert!(!nan.valid_coords());
        let caps = CapabilityTable::embedded();
        assert_eq!(evaluate(&caps, &MarkConfig::embedded(), &MarkState::default(),
            "Mimi", "cat", &[nan], 1000).reason, "no_candidates");
    }

    #[test]
    fn attempt_log_line_matches_design_format() {
        let a = MarkAttempt { pet_name: "小白".into(), target: (4097, 8194), ok: true, reason: "ready" };
        assert_eq!(a.log_line(), "stealth: mark pet=小白 target=4097,8194 ok=1");
        let b = MarkAttempt { pet_name: "小白".into(), target: (4097, 8194), ok: false, reason: "not_hostile" };
        assert_eq!(b.log_line(), "stealth: mark pet=小白 target=4097,8194 ok=0 reason=not_hostile");
    }
}
