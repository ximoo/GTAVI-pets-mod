//! Visual bag carrying state machine (Idle -> Pickup -> Carried -> Detach -> Done/Fail).
//!
//! Pure, offline-testable logic only. A nearby carriable bag entity is attached to a pet
//! mount bone and later placed at a legal drop point; the drop point uses the shared
//! `features/clearance` criterion (capability matrix plus capsule/slope/LOS clearance).
//! No player inventory write endpoint exists in this module: the observed inventory entry
//! count is snapshotted on pickup and checked unchanged before detaching, so a visual carry
//! can never silently mutate the player's inventory.

use super::capability::{self, Action, CapabilityState};
use super::clearance::{self, ClearanceProbe, ClearanceThresholds, Vec3};
use crate::ports_assets::{AssetError, Json};

pub const BAG_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_BAG_JSON: &str = include_str!("../../../../config/bag.json");

/// Declarative thresholds, allowed model names, mount bones and call order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BagConfig {
    pub schema_version: u32,
    pub max_pickup_distance_cm: u64,
    pub max_drop_distance_cm: u64,
    pub allowed_models: Vec<String>,
    pub require_alive: bool,
    pub mount_bones: Vec<String>,
    pub default_bone: String,
    /// Fixed attachment offset in centimetres (x, y, z) applied to the mount bone.
    pub attach_offset_x100: [i64; 3],
    pub target_interior: i32,
    pub signature_confirmed: bool,
    pub native_calls: Vec<String>,
}

fn string_array(v: &Json, key: &str) -> Result<Vec<String>, AssetError> {
    v.array(key)
        .ok_or(AssetError::SchemaMismatch)?
        .iter()
        .map(|item| {
            item.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or(AssetError::SchemaMismatch)
        })
        .collect()
}

fn u64_field(v: &Json, key: &str) -> Result<u64, AssetError> {
    let n = v.integer(key).ok_or(AssetError::SchemaMismatch)?;
    u64::try_from(n).map_err(|_| AssetError::SchemaMismatch)
}

impl BagConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(BAG_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let pickup = root.get("pickup").ok_or(AssetError::SchemaMismatch)?;
        let attach = root.get("attach").ok_or(AssetError::SchemaMismatch)?;
        let detach = root.get("detach").ok_or(AssetError::SchemaMismatch)?;
        let chain = root.get("native_chain").ok_or(AssetError::SchemaMismatch)?;
        let offset = attach.array("offset_x100").ok_or(AssetError::SchemaMismatch)?;
        if offset.len() != 3 {
            return Err(AssetError::SchemaMismatch);
        }
        let attach_offset_x100 = [
            offset[0].as_i64().ok_or(AssetError::SchemaMismatch)?,
            offset[1].as_i64().ok_or(AssetError::SchemaMismatch)?,
            offset[2].as_i64().ok_or(AssetError::SchemaMismatch)?,
        ];
        let cfg = Self {
            schema_version: BAG_SCHEMA_VERSION,
            max_pickup_distance_cm: u64_field(pickup, "max_distance_cm")?,
            max_drop_distance_cm: u64_field(detach, "max_drop_distance_cm")?,
            allowed_models: string_array(pickup, "allowed_models")?,
            require_alive: pickup.boolean("require_alive").ok_or(AssetError::SchemaMismatch)?,
            mount_bones: string_array(attach, "mount_bones")?,
            default_bone: attach.string("default_bone")
                .filter(|s| !s.is_empty())
                .ok_or(AssetError::SchemaMismatch)?
                .to_string(),
            attach_offset_x100,
            target_interior: i32::try_from(u64_field(detach, "target_interior")?)
                .map_err(|_| AssetError::SchemaMismatch)?,
            signature_confirmed: chain.boolean("signature_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            native_calls: string_array(chain, "calls")?,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_BAG_JSON).expect("embedded bag config must be valid")
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.max_pickup_distance_cm == 0
            || self.max_drop_distance_cm == 0
            || self.allowed_models.is_empty()
            || self.mount_bones.is_empty()
            || !self.mount_bones.contains(&self.default_bone)
            || self.native_calls.len() != 2
        {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(())
    }

    pub fn model_allowed(&self, model_name: &str) -> bool {
        self.allowed_models.iter().any(|m| m == model_name)
    }

    pub fn bone_allowed(&self, bone: &str) -> bool {
        self.mount_bones.iter().any(|b| b == bone)
    }

    pub fn load_log(&self) -> String {
        format!(
            "bag: loaded schema={} max_pickup_distance_cm={} max_drop_distance_cm={} signature_confirmed={}",
            self.schema_version, self.max_pickup_distance_cm, self.max_drop_distance_cm,
            self.signature_confirmed as u8
        )
    }
}

/// World observation of one nearby carriable bag supplied by the host.
#[derive(Clone, Debug, PartialEq)]
pub struct BagCandidate {
    pub ent: (u64, u64),
    pub model: u64,
    pub model_name: String,
    pub distance_cm: f32,
    pub alive: bool,
}

impl BagCandidate {
    pub fn valid_coords(&self) -> bool {
        self.distance_cm.is_finite() && self.distance_cm >= 0.0
    }

    pub fn model_label(&self) -> String {
        if self.model_name.is_empty() {
            format!("{:#018x}", self.model)
        } else {
            self.model_name.clone()
        }
    }
}

/// World observation of the requested drop site; `pos` is the candidate landing point
/// and `from` is the current position used as the capsule probe start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DropSite {
    pub pos: Vec3,
    pub from: Vec3,
    pub target_interior: i32,
    pub distance_cm: f32,
}

impl DropSite {
    pub fn valid_coords(&self) -> bool {
        self.pos.x.is_finite() && self.pos.y.is_finite() && self.pos.z.is_finite()
            && self.from.x.is_finite() && self.from.y.is_finite() && self.from.z.is_finite()
            && self.distance_cm.is_finite() && self.distance_cm >= 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Pickup,
    Carried,
    Detach,
    Done,
    Fail,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BagState {
    pub phase: Phase,
    pub cfg: BagConfig,
    pub reason: &'static str,
    pub carried: Option<(u64, u64)>,
    pub model: u64,
    pub model_name: String,
    pub mount_bone: String,
    pub drop_pos: Option<Vec3>,
    /// Player inventory entry count observed at pickup; never written by this module.
    pub inventory_count_snapshot: Option<usize>,
}

impl BagState {
    pub fn new(cfg: BagConfig) -> Self {
        Self {
            phase: Phase::Idle,
            cfg,
            reason: "idle",
            carried: None,
            model: 0,
            model_name: String::new(),
            mount_bone: String::new(),
            drop_pos: None,
            inventory_count_snapshot: None,
        }
    }

    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.reason = "idle";
        self.carried = None;
        self.model = 0;
        self.model_name.clear();
        self.mount_bone.clear();
        self.drop_pos = None;
        self.inventory_count_snapshot = None;
    }

    pub fn inventory_count_unchanged(&self, current: usize) -> bool {
        self.inventory_count_snapshot == Some(current)
    }

    pub fn fail(&mut self, reason: &'static str) -> BagStep {
        self.phase = Phase::Fail;
        self.reason = reason;
        self.drop_pos = None;
        BagStep { phase: self.phase, reason, logs: Vec::new() }
    }

    /// Capability gate + nearest eligible carriable bag; snapshots the inventory count.
    pub fn begin_pickup<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        candidates: &[BagCandidate],
        inventory_count: usize,
    ) -> BagStep {
        if self.phase != Phase::Idle {
            let step = self.fail("busy");
            return step;
        }
        let cap = capability::allow(caps, species, Action::CarryBag);
        if !cap.allowed {
            let log = clearance::capability_log(&cap, species, Action::CarryBag);
            let step = self.fail(cap.reason);
            return BagStep { logs: vec![log], ..step };
        }
        let cap_log = clearance::capability_log(&cap, species, Action::CarryBag);

        let nearest = candidates.iter()
            .filter(|c| c.valid_coords())
            .min_by(|a, b| a.distance_cm.total_cmp(&b.distance_cm));
        let eligible = candidates.iter()
            .filter(|c| {
                c.valid_coords()
                    && (!self.cfg.require_alive || c.alive)
                    && self.cfg.model_allowed(&c.model_name)
                    && c.distance_cm <= self.cfg.max_pickup_distance_cm as f32
            })
            .min_by(|a, b| a.distance_cm.total_cmp(&b.distance_cm));

        if let Some(picked) = eligible {
            self.phase = Phase::Pickup;
            self.reason = "ready";
            self.carried = Some(picked.ent);
            self.model = picked.model;
            self.model_name = picked.model_name.clone();
            self.mount_bone.clear();
            self.drop_pos = None;
            self.inventory_count_snapshot = Some(inventory_count);
            return BagStep {
                phase: self.phase,
                reason: self.reason,
                logs: vec![cap_log, log_pickup(&picked.model_label(), picked.ent)],
            };
        }

        let reason = match nearest {
            Some(c) if self.cfg.require_alive && !c.alive => "dead_target",
            Some(c) if !self.cfg.model_allowed(&c.model_name) => "unsupported_model",
            Some(c) if c.distance_cm > self.cfg.max_pickup_distance_cm as f32 => "out_of_range",
            _ => "no_candidates",
        };
        let step = self.fail(reason);
        BagStep {
            logs: vec![cap_log, format!("interact: bag pickup rejected reason={reason}")],
            ..step
        }
    }

    /// Transition to Carried only after the host confirms the attach call succeeded.
    pub fn attach(&mut self, bone: &str, native_ok: bool) -> BagStep {
        if self.phase != Phase::Pickup {
            return self.fail("invalid_phase");
        }
        if !self.cfg.bone_allowed(bone) {
            return self.fail("unknown_bone");
        }
        if !native_ok {
            return self.fail("attach_failed");
        }
        self.phase = Phase::Carried;
        self.reason = "ready";
        self.mount_bone = bone.to_string();
        BagStep { phase: self.phase, reason: self.reason, logs: vec![log_attached(bone)] }
    }

    /// Begin detach; any observed player inventory change forbids the drop.
    pub fn begin_detach<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        drop: &DropSite,
        inventory_count: usize,
    ) -> BagStep {
        if self.phase != Phase::Carried {
            return self.fail("invalid_phase");
        }
        if !self.inventory_count_unchanged(inventory_count) {
            return self.fail("inventory_changed");
        }
        if !drop.valid_coords() || drop.distance_cm > self.cfg.max_drop_distance_cm as f32 {
            return self.fail("drop_out_of_range");
        }
        let cap = capability::allow(caps, species, Action::CarryBag);
        if !cap.allowed {
            let log = clearance::capability_log(&cap, species, Action::CarryBag);
            let step = self.fail(cap.reason);
            return BagStep { logs: vec![log], ..step };
        }
        self.phase = Phase::Detach;
        self.reason = "ready";
        self.drop_pos = Some(drop.pos);
        BagStep { phase: self.phase, reason: self.reason, logs: Vec::new() }
    }

    /// Finalize detach using the shared clearance verdict; rejected drops never place
    /// the bag entity and leave the carried reference intact so no drift can occur.
    pub fn complete_detach(&mut self, clearance_ok: bool, inventory_count: usize) -> BagStep {
        if self.phase != Phase::Detach {
            return self.fail("invalid_phase");
        }
        let at = self.drop_pos.unwrap_or_default();
        if !self.inventory_count_unchanged(inventory_count) {
            let step = self.fail("inventory_changed");
            return BagStep { logs: vec![log_detached(at, false)], ..step };
        }
        if !clearance_ok {
            let step = self.fail("clearance_rejected");
            return BagStep { logs: vec![log_detached(at, false)], ..step };
        }
        self.phase = Phase::Done;
        self.reason = "clearance_ok";
        self.carried = None;
        self.mount_bone.clear();
        self.drop_pos = None;
        BagStep { phase: self.phase, reason: self.reason, logs: vec![log_detached(at, true)] }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BagStep {
    pub phase: Phase,
    pub reason: &'static str,
    pub logs: Vec<String>,
}

/// `interact: bag pickup model=<m> ent=<a,b>`
pub fn log_pickup(model: &str, ent: (u64, u64)) -> String {
    format!("interact: bag pickup model={model} ent={},{}", ent.0, ent.1)
}

/// `interact: bag attached bone=<bone>`
pub fn log_attached(bone: &str) -> String {
    format!("interact: bag attached bone={bone}")
}

/// `interact: bag detached at=(...) clearance=<ok|rejected>`
pub fn log_detached(pos: Vec3, ok: bool) -> String {
    let clearance = if ok { "ok" } else { "rejected" };
    format!(
        "interact: bag detached at=({:.2},{:.2},{:.2}) clearance={clearance}",
        pos.x, pos.y, pos.z
    )
}

/// Shared legal drop criterion: capability matrix (interior gate) + clearance probe
/// (collision stream, safe coord, ground normal, capsule and LOS). `bag_ent` is the
/// entity being placed; `from` is the capsule probe start.
pub fn detach_clearance<S: CapabilityState + ?Sized>(
    probe: &mut dyn ClearanceProbe,
    caps: &S,
    species: &str,
    bag_ent: (u64, u64),
    model: u64,
    drop: &DropSite,
    cfg: &ClearanceThresholds,
    logs: &mut Vec<String>,
) -> bool {
    clearance::finalize_landing(
        probe, caps, species, drop.target_interior, bag_ent, drop.from, model, drop.pos, cfg, logs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    fn candidate(ent: (u64, u64), dist: f32) -> BagCandidate {
        BagCandidate {
            ent,
            model: 0x1122334455667788,
            model_name: "duffle_bag_carriable".into(),
            distance_cm: dist,
            alive: true,
        }
    }

    fn drop_at(x: f32, y: f32, z: f32) -> DropSite {
        DropSite {
            pos: Vec3::make(x, y, z),
            from: Vec3::make(0.0, 0.0, 0.0),
            target_interior: 0,
            distance_cm: 120.0,
        }
    }

    fn full_cycle(inventory_count: usize) -> (BagState, Vec<String>) {
        let caps = CapabilityTable::embedded();
        let cfg = BagConfig::embedded();
        let mut st = BagState::new(cfg);
        let mut logs = Vec::new();
        logs.extend(st.begin_pickup(&caps, "dog", &[candidate((4097, 8194), 150.0)], inventory_count).logs);
        logs.extend(st.attach("spine3", true).logs);
        logs.extend(st.begin_detach(&caps, "dog", &drop_at(1.25, 2.5, 0.1), inventory_count).logs);
        logs.extend(st.complete_detach(true, inventory_count).logs);
        (st, logs)
    }

    #[test]
    fn embedded_config_parses_and_defaults_confirmed() {
        let cfg = BagConfig::embedded();
        assert_eq!(cfg.schema_version, BAG_SCHEMA_VERSION);
        assert_eq!(cfg.max_pickup_distance_cm, 300);
        assert_eq!(cfg.max_drop_distance_cm, 250);
        assert_eq!(cfg.allowed_models, ["duffle_bag_carriable"]);
        assert_eq!(cfg.mount_bones, ["spine3", "mouth"]);
        assert_eq!(cfg.default_bone, "spine3");
        assert_eq!(cfg.attach_offset_x100, [0, 0, 0]);
        assert!(cfg.signature_confirmed);
        assert_eq!(cfg.native_calls, [
            "ENTITY::ATTACH_ENTITY_TO_ENTITY",
            "ENTITY::DETACH_ENTITY",
        ]);
        assert!(cfg.load_log().contains("signature_confirmed=1"));
        assert_eq!(BagConfig::parse("{}"), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn missing_offset_and_unconfirmed_signature_handling() {
        let raw = EMBEDDED_BAG_JSON.replace("\"signature_confirmed\": true", "\"signature_confirmed\": false");
        assert!(!BagConfig::parse(&raw).unwrap().signature_confirmed);
        let bad = EMBEDDED_BAG_JSON.replace("\"offset_x100\": [0, 0, 0]", "\"offset_x100\": [0, 0]");
        assert_eq!(BagConfig::parse(&bad), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn config_override_changes_thresholds_without_code_change() {
        let raw = EMBEDDED_BAG_JSON.replace("\"max_distance_cm\": 300", "\"max_distance_cm\": 90");
        let cfg = BagConfig::parse(&raw).unwrap();
        assert_eq!(cfg.max_pickup_distance_cm, 90);
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(cfg);
        let step = st.begin_pickup(&caps, "dog", &[candidate((1, 2), 150.0)], 4);
        assert_eq!(step.reason, "out_of_range");
        assert_eq!(st.phase, Phase::Fail);
    }

    #[test]
    fn invalid_configs_are_rejected() {
        let mut cfg = BagConfig::embedded();
        cfg.default_bone = "tail".into();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = BagConfig::embedded();
        cfg.native_calls.clear();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = BagConfig::embedded();
        cfg.allowed_models.clear();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn capability_gate_allows_only_matrix_species() {
        let caps = CapabilityTable::embedded();
        let cfg = BagConfig::embedded();
        for species in ["dog"] {
            let mut st = BagState::new(cfg.clone());
            let step = st.begin_pickup(&caps, species, &[candidate((1, 2), 100.0)], 3);
            assert_eq!(st.phase, Phase::Pickup);
            assert_eq!(step.logs[0],
                "capability: allowed species=dog action=carry_bag reason=allowed");
        }
        for species in ["cat", "bird", "horse", "alligator", "wildlife", "unknown"] {
            let mut st = BagState::new(cfg.clone());
            let step = st.begin_pickup(&caps, species, &[candidate((1, 2), 100.0)], 3);
            assert_eq!(st.phase, Phase::Fail);
            assert!(st.carried.is_none());
            let expected_reason = if species == "unknown" { "unknown_species" } else { "no_bag" };
            assert_eq!(step.reason, expected_reason);
            assert_eq!(step.logs[0], format!(
                "capability: denied species={species} action=carry_bag reason={expected_reason}"
            ));
        }
    }

    #[test]
    fn selects_nearest_eligible_bag_and_prints_pickup_log() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        let candidates = [
            candidate((1, 1), 260.0),
            candidate((5, 6), 80.0),
            candidate((7, 8), 30.0),
        ];
        let mut wrong = candidate((9, 9), 10.0);
        wrong.model_name = "not_a_bag".into();
        let step = st.begin_pickup(&caps, "dog", &[wrong, candidates[0].clone(), candidates[1].clone()], 9);
        assert_eq!(st.carried, Some((5, 6)));
        assert_eq!(step.logs[1], "interact: bag pickup model=duffle_bag_carriable ent=5,6");
    }

    #[test]
    fn rejects_out_of_range_dead_and_unsupported_model() {
        let caps = CapabilityTable::embedded();
        let cfg = BagConfig::embedded();
        let far = BagState::new(cfg.clone());
        let mut st = far;
        assert_eq!(st.begin_pickup(&caps, "dog", &[candidate((1, 2), 301.0)], 3).reason,
            "out_of_range");
        st = BagState::new(cfg.clone());
        let mut dead = candidate((3, 4), 100.0);
        dead.alive = false;
        assert_eq!(st.begin_pickup(&caps, "dog", &[dead], 3).reason, "dead_target");
        st = BagState::new(cfg);
        let mut wrong = candidate((5, 6), 10.0);
        wrong.model_name = "ammo_box".into();
        assert_eq!(st.begin_pickup(&caps, "dog", &[wrong], 3).reason, "unsupported_model");
    }

    #[test]
    fn attaches_only_from_pickup_with_declared_bone_and_confirmed_call() {
        let caps = CapabilityTable::embedded();
        let cfg = BagConfig::embedded();
        let mut st = BagState::new(cfg.clone());
        assert_eq!(st.attach("spine3", true).reason, "invalid_phase");
        st.reset();
        st.begin_pickup(&caps, "dog", &[candidate((2, 3), 50.0)], 2);
        assert_eq!(st.attach("tail", true).reason, "unknown_bone");
        assert_eq!(st.phase, Phase::Fail);
        st.reset();
        st.begin_pickup(&caps, "dog", &[candidate((2, 3), 50.0)], 2);
        assert_eq!(st.attach("mouth", false).reason, "attach_failed");
        assert_eq!(st.phase, Phase::Fail);
        st.reset();
        st.begin_pickup(&caps, "dog", &[candidate((2, 3), 50.0)], 2);
        let step = st.attach("mouth", true);
        assert_eq!(st.phase, Phase::Carried);
        assert_eq!(step.logs, ["interact: bag attached bone=mouth"]);
    }

    #[test]
    fn full_lifecycle_emits_all_three_design_log_lines() {
        let (st, logs) = full_cycle(7);
        assert_eq!(st.phase, Phase::Done);
        assert_eq!(st.carried, None);
        assert_eq!(logs[1], "interact: bag pickup model=duffle_bag_carriable ent=4097,8194");
        assert_eq!(logs[2], "interact: bag attached bone=spine3");
        assert_eq!(logs[3], "interact: bag detached at=(1.25,2.50,0.10) clearance=ok");
    }

    #[test]
    fn player_inventory_entry_count_is_unchanged_across_full_cycle() {
        for count in [0usize, 1, 7, 42] {
            let (st, _) = full_cycle(count);
            assert_eq!(st.inventory_count_snapshot, Some(count));
            assert!(st.inventory_count_unchanged(count));
            assert!(!st.inventory_count_unchanged(count + 1));
        }
    }

    #[test]
    fn inventory_change_forbids_detach_without_dropping() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        st.begin_pickup(&caps, "dog", &[candidate((4, 5), 100.0)], 5);
        st.attach("spine3", true);
        assert_eq!(st.begin_detach(&caps, "dog", &drop_at(1.0, 2.0, 0.0), 6).reason,
            "inventory_changed");
        assert_eq!(st.phase, Phase::Fail);
        assert_eq!(st.carried, Some((4, 5)));
        assert_eq!(st.drop_pos, None);

        st.phase = Phase::Carried;
        st.reason = "ready";
        st.begin_detach(&caps, "dog", &drop_at(1.0, 2.0, 0.0), 5);
        let step = st.complete_detach(true, 6);
        assert_eq!(step.reason, "inventory_changed");
        assert_eq!(step.logs, ["interact: bag detached at=(1.00,2.00,0.00) clearance=rejected"]);
        assert_eq!(st.phase, Phase::Fail);
        assert_eq!(st.carried, Some((4, 5)));
        assert_eq!(st.drop_pos, None);
    }

    #[test]
    fn clearance_rejected_never_drops_or_drifts() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        st.begin_pickup(&caps, "dog", &[candidate((8, 9), 20.0)], 3);
        st.attach("spine3", true);
        st.begin_detach(&caps, "dog", &drop_at(3.0, 4.0, 0.5), 3);
        let step = st.complete_detach(false, 3);
        assert_eq!(step.reason, "clearance_rejected");
        assert_eq!(step.logs, ["interact: bag detached at=(3.00,4.00,0.50) clearance=rejected"]);
        assert_eq!(st.phase, Phase::Fail);
        assert_eq!(st.carried, Some((8, 9)));
        assert_eq!(st.drop_pos, None);
    }

    #[test]
    fn drop_out_of_range_and_invalid_phase_are_rejected() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        assert_eq!(st.begin_detach(&caps, "dog", &drop_at(0.0, 0.0, 0.0), 1).reason,
            "invalid_phase");
        st.reset();
        st.begin_pickup(&caps, "dog", &[candidate((1, 2), 10.0)], 1);
        st.attach("spine3", true);
        let mut far = drop_at(0.0, 0.0, 0.0);
        far.distance_cm = 251.0;
        assert_eq!(st.begin_detach(&caps, "dog", &far, 1).reason, "drop_out_of_range");
        assert_eq!(st.phase, Phase::Fail);
    }

    #[test]
    fn pickup_busy_rejects_second_request() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        st.begin_pickup(&caps, "dog", &[candidate((1, 2), 10.0)], 1);
        assert_eq!(st.begin_pickup(&caps, "dog", &[candidate((3, 4), 10.0)], 1).reason, "busy");
        assert_eq!(st.carried, Some((1, 2)));
    }

    #[test]
    fn failure_reasons_never_claim_attached_or_detached() {
        let caps = CapabilityTable::embedded();
        let mut st = BagState::new(BagConfig::embedded());
        let denied = st.begin_pickup(&caps, "cat", &[candidate((1, 2), 10.0)], 1);
        assert_eq!(denied.logs,
            ["capability: denied species=cat action=carry_bag reason=no_bag"]);
        assert!(denied.logs.iter().all(|l| !l.contains("attached") && !l.contains("detached")));
        let none = st.fail("no_candidates");
        assert!(none.logs.is_empty());
    }

    #[test]
    fn model_label_falls_back_to_hex_when_name_absent() {
        let mut c = candidate((1, 2), 10.0);
        c.model_name.clear();
        assert_eq!(c.model_label(), "0x1122334455667788");
        assert!(log_pickup(&c.model_label(), c.ent).starts_with("interact: bag pickup model=0x"));
    }
}
