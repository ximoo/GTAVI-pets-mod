//! §2.5 data-driven species capability matrix (schema v2) and pure `allow()` logic.
//!
//! Defaults live in `config/species.json` (embedded at compile time and overridable at runtime).
//! There are **no `if species == ...` business branches**: every decision is read from the loaded
//! table, and `EngineState.capabilities(species)` ( 接线) delegates to [`CapabilityState`].

use std::collections::BTreeMap;

use crate::ports_assets::{AssetError, Json};

pub const SPECIES_SCHEMA_VERSION: u32 = 2;

/// Embedded `config/species.json`; single source of truth for default capabilities.
pub const EMBEDDED_SPECIES_JSON: &str = include_str!("../../../../config/species.json");

/// One species' capability row (exact §2.5 schema v2 fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilitySpec {
    pub can_enter_interior: bool,
    pub allowed_ride: Vec<String>,
    pub can_carry_bag: bool,
    pub can_fetch_weapon: bool,
    pub can_stealth_mark: bool,
    pub can_share_first_person_view: bool,
    pub can_mount: bool,
    pub saddle_bag_slots: u32,
    pub can_attack: bool,
    pub can_wear_outfit: bool,
    pub recruit: String,
}

impl CapabilitySpec {
    pub const FIELDS: [&'static str; 11] = [
        "can_enter_interior", "allowed_ride", "can_carry_bag", "can_fetch_weapon",
        "can_stealth_mark", "can_share_first_person_view", "can_mount", "saddle_bag_slots",
        "can_attack", "can_wear_outfit", "recruit",
    ];

    fn from_json(v: &Json) -> Result<Self, AssetError> {
        let obj = v.as_object().ok_or(AssetError::SchemaMismatch)?;
        if obj.len() != Self::FIELDS.len() || Self::FIELDS.iter().any(|f| !obj.contains_key(*f)) {
            return Err(AssetError::SchemaMismatch);
        }
        let req_bool = |k: &str| -> Result<bool, AssetError> {
            obj.get(k).and_then(Json::as_bool).ok_or(AssetError::SchemaMismatch)
        };
        let allowed_ride = obj.get("allowed_ride").and_then(Json::as_array)
            .ok_or(AssetError::SchemaMismatch)?
            .iter().map(|x| {
                let s = x.as_str().ok_or(AssetError::SchemaMismatch)?;
                if s.is_empty() { Err(AssetError::SchemaMismatch) } else { Ok(s.to_string()) }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let saddle_bag_slots = obj.get("saddle_bag_slots").and_then(Json::as_i64)
            .ok_or(AssetError::SchemaMismatch)?;
        let saddle_bag_slots = u32::try_from(saddle_bag_slots)
            .map_err(|_| AssetError::SchemaMismatch)?;
        let recruit = obj.get("recruit").and_then(Json::as_str)
            .ok_or(AssetError::SchemaMismatch)?;
        if !matches!(recruit, "direct" | "conditional" | "subdue_and_calm") {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(Self {
            can_enter_interior: req_bool("can_enter_interior")?,
            allowed_ride,
            can_carry_bag: req_bool("can_carry_bag")?,
            can_fetch_weapon: req_bool("can_fetch_weapon")?,
            can_stealth_mark: req_bool("can_stealth_mark")?,
            can_share_first_person_view: req_bool("can_share_first_person_view")?,
            can_mount: req_bool("can_mount")?,
            saddle_bag_slots,
            can_attack: req_bool("can_attack")?,
            can_wear_outfit: req_bool("can_wear_outfit")?,
            recruit: recruit.to_string(),
        })
    }
}

/// Versioned capability table; `EngineState` owns one instance loaded from `config/species.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityTable {
    pub schema_version: u32,
    pub species: BTreeMap<String, CapabilitySpec>,
}

impl CapabilityTable {
    pub fn load(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        let schema_version = root.integer("schema_version")
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(AssetError::SchemaMismatch)?;
        if schema_version != SPECIES_SCHEMA_VERSION {
            return Err(AssetError::SchemaMismatch);
        }
        let obj = root.get("species").and_then(Json::as_object)
            .ok_or(AssetError::SchemaMismatch)?;
        if obj.is_empty() {
            return Err(AssetError::SchemaMismatch);
        }
        let mut species = BTreeMap::new();
        for (name, row) in obj {
            if name.is_empty() {
                return Err(AssetError::SchemaMismatch);
            }
            species.insert(name.clone(), CapabilitySpec::from_json(row)?);
        }
        Ok(Self { schema_version, species })
    }

    pub fn embedded() -> Self {
        Self::load(EMBEDDED_SPECIES_JSON).expect("embedded config/species.json must be schema v2")
    }

    pub fn get(&self, species: &str) -> Option<&CapabilitySpec> {
        self.species.get(species)
    }

    pub fn len(&self) -> usize {
        self.species.len()
    }

    pub fn is_empty(&self) -> bool {
        self.species.is_empty()
    }

    pub fn load_log(&self) -> String {
        format!("species: loaded schema={} entries={}", self.schema_version, self.len())
    }

    /// Data-driven capability view consumed by `allow()`; `EngineState` implements this trait
 /// ( 接线) so `EngineState.capabilities(species)` returns `&CapabilitySpec`.
    fn row(&self, species: &str) -> Option<&CapabilitySpec> {
        self.get(species)
    }
}

/// Partial capability override carried by a `species_patch` asset entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityPatch {
    pub can_enter_interior: Option<bool>,
    pub allowed_ride: Option<Vec<String>>,
    pub can_carry_bag: Option<bool>,
    pub can_fetch_weapon: Option<bool>,
    pub can_stealth_mark: Option<bool>,
    pub can_share_first_person_view: Option<bool>,
    pub can_mount: Option<bool>,
    pub saddle_bag_slots: Option<u32>,
    pub can_attack: Option<bool>,
    pub can_wear_outfit: Option<bool>,
    pub recruit: Option<String>,
}

impl CapabilityPatch {
    pub fn from_json(v: &Json) -> Result<Self, AssetError> {
        let obj = v.as_object().ok_or(AssetError::SchemaMismatch)?;
        for k in obj.keys() {
            if !CapabilitySpec::FIELDS.contains(&k.as_str()) {
                return Err(AssetError::SchemaMismatch);
            }
        }
        let mut p = Self::default();
        let bool_field = |k: &str| -> Result<Option<bool>, AssetError> {
            match obj.get(k) {
                None | Some(Json::Null) => Ok(None),
                Some(x) => x.as_bool().map(Some).ok_or(AssetError::SchemaMismatch),
            }
        };
        p.can_enter_interior = bool_field("can_enter_interior")?;
        p.can_carry_bag = bool_field("can_carry_bag")?;
        p.can_fetch_weapon = bool_field("can_fetch_weapon")?;
        p.can_stealth_mark = bool_field("can_stealth_mark")?;
        p.can_share_first_person_view = bool_field("can_share_first_person_view")?;
        p.can_mount = bool_field("can_mount")?;
        p.can_attack = bool_field("can_attack")?;
        p.can_wear_outfit = bool_field("can_wear_outfit")?;
        if let Some(x) = obj.get("allowed_ride") {
            let arr = x.as_array().ok_or(AssetError::SchemaMismatch)?;
            p.allowed_ride = Some(arr.iter().map(|e| {
                e.as_str().filter(|s| !s.is_empty())
                    .map(str::to_string).ok_or(AssetError::SchemaMismatch)
            }).collect::<Result<Vec<_>, _>>()?);
        }
        if let Some(x) = obj.get("saddle_bag_slots") {
            let n = x.as_i64().ok_or(AssetError::SchemaMismatch)?;
            p.saddle_bag_slots = Some(u32::try_from(n).map_err(|_| AssetError::SchemaMismatch)?);
        }
        if let Some(x) = obj.get("recruit") {
            let s = x.as_str().ok_or(AssetError::SchemaMismatch)?;
            if !matches!(s, "direct" | "conditional" | "subdue_and_calm") {
                return Err(AssetError::SchemaMismatch);
            }
            p.recruit = Some(s.to_string());
        }
        Ok(p)
    }
}

fn recruit_rank(r: &str) -> u8 {
    match r {
        "direct" => 0,
        "conditional" => 1,
        _ => 2,
    }
}

/// §12.6 / §2.5: patches may only **narrow** capabilities; never enable attack for a species
/// whose base `can_attack == false` (notably horse, cat, bird).
pub fn validate_patch(base: &CapabilityTable, species: &str, patch: &CapabilityPatch) -> Result<(), AssetError> {
    let row = base.get(species).ok_or(AssetError::SchemaMismatch)?;
    let narrower = |base_flag: bool, patch_flag: Option<bool>| -> Result<(), AssetError> {
        if patch_flag == Some(true) && !base_flag {
            Err(AssetError::CapabilityEscalation)
        } else {
            Ok(())
        }
    };
    narrower(row.can_enter_interior, patch.can_enter_interior)?;
    narrower(row.can_carry_bag, patch.can_carry_bag)?;
    narrower(row.can_fetch_weapon, patch.can_fetch_weapon)?;
    narrower(row.can_stealth_mark, patch.can_stealth_mark)?;
    narrower(row.can_share_first_person_view, patch.can_share_first_person_view)?;
    narrower(row.can_mount, patch.can_mount)?;
    narrower(row.can_attack, patch.can_attack)?;
    narrower(row.can_wear_outfit, patch.can_wear_outfit)?;
    if let Some(ride) = &patch.allowed_ride {
        if !ride.iter().all(|z| row.allowed_ride.contains(z)) {
            return Err(AssetError::CapabilityEscalation);
        }
    }
    if let Some(slots) = patch.saddle_bag_slots {
        if slots > row.saddle_bag_slots {
            return Err(AssetError::CapabilityEscalation);
        }
    }
    if let Some(r) = &patch.recruit {
        if recruit_rank(r) < recruit_rank(&row.recruit) {
            return Err(AssetError::CapabilityEscalation);
        }
    }
    Ok(())
}

/// Validate a `species_patch` asset entry's `constraints` object against the base table.
/// Accepts either `{"can_attack": true}` (entry species) or `{"capabilities": {"horse": {...}}}`.
pub fn validate_asset_patch(
    base: &CapabilityTable,
    species: &[String],
    constraints: &Json,
) -> Result<(), AssetError> {
    if let Some(caps) = constraints.get("capabilities") {
        let map = caps.as_object().ok_or(AssetError::SchemaMismatch)?;
        for (sp, patch_json) in map {
            validate_patch(base, sp, &CapabilityPatch::from_json(patch_json)?)?;
        }
        return Ok(());
    }
    if species.is_empty() {
        return Err(AssetError::SchemaMismatch);
    }
    let patch = CapabilityPatch::from_json(constraints)?;
    for sp in species {
        validate_patch(base, sp, &patch)?;
    }
    Ok(())
}

/// State view required by [`allow`]. `EngineState` implements this via its capability table.
pub trait CapabilityState {
    fn capabilities(&self, species: &str) -> Option<&CapabilitySpec>;
}

impl CapabilityState for CapabilityTable {
    fn capabilities(&self, species: &str) -> Option<&CapabilitySpec> {
        self.row(species)
    }
}

/// Capability-aware state wrapper for hosts that store the table inside a larger snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityRegistry {
    pub schema_version: u32,
    pub table: CapabilityTable,
}

impl CapabilityRegistry {
    pub fn embedded() -> Self {
        Self { schema_version: SPECIES_SCHEMA_VERSION, table: CapabilityTable::embedded() }
    }

    pub fn load(json: &str) -> Result<Self, AssetError> {
        let table = CapabilityTable::load(json)?;
        Ok(Self { schema_version: table.schema_version, table })
    }
}

impl CapabilityState for CapabilityRegistry {
    fn capabilities(&self, species: &str) -> Option<&CapabilitySpec> {
        self.table.row(species)
    }
}

/// Actions checked against the matrix; action keys match design log lines verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action<'a> {
    EnterInterior,
    Ride(&'a str),
    CarryBag,
    FetchWeapon,
    StealthMark,
    ShareFirstPersonView,
    Mount,
    SaddleBag,
    Attack,
    WearOutfit,
    Recruit,
}

impl<'a> Action<'a> {
    pub fn key(self) -> &'static str {
        match self {
            Action::EnterInterior => "enter_interior",
            Action::Ride(_) => "ride",
            Action::CarryBag => "carry_bag",
            Action::FetchWeapon => "fetch_weapon",
            Action::StealthMark => "stealth_mark",
            Action::ShareFirstPersonView => "share_first_person_view",
            Action::Mount => "mount",
            Action::SaddleBag => "saddle_bag",
            Action::Attack => "attack",
            Action::WearOutfit => "wear_outfit",
            Action::Recruit => "recruit",
        }
    }

    pub fn zone(self) -> Option<&'a str> {
        match self {
            Action::Ride(z) => Some(z),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub allowed: bool,
    pub reason: &'static str,
    pub zone: Option<String>,
}

impl Decision {
    fn allowed(zone: Option<String>) -> Self {
        Self { allowed: true, reason: "allowed", zone }
    }

    fn denied(reason: &'static str) -> Self {
        Self { allowed: false, reason, zone: None }
    }

    /// `capability: denied species=horse action=attack reason=no_attack` etc.
    pub fn log_line(&self, species: &str, action: Action<'_>) -> String {
        let verb = if self.allowed { "allowed" } else { "denied" };
        let mut line = format!("capability: {verb} species={species} action={} reason={}",
            action.key(), self.reason);
        if let Some(z) = &self.zone {
            line.push_str(&format!(" zone={z}"));
        }
        line
    }
}

/// Pure capability decision; reads only `state.capabilities(species)` (no species branching).
pub fn allow<S: CapabilityState + ?Sized>(state: &S, species: &str, action: Action<'_>) -> Decision {
    let Some(row) = state.capabilities(species) else {
        return Decision::denied("unknown_species");
    };
    match action {
        Action::EnterInterior => {
            if row.can_enter_interior { Decision::allowed(None) } else { Decision::denied("no_interior") }
        }
        Action::Ride(zone) => {
            if row.allowed_ride.iter().any(|z| z == zone) {
                Decision::allowed(Some(zone.to_string()))
            } else {
                Decision::denied("ride_not_allowed")
            }
        }
        Action::CarryBag => {
            if row.can_carry_bag { Decision::allowed(None) } else { Decision::denied("no_bag") }
        }
        Action::FetchWeapon => {
            if row.can_fetch_weapon { Decision::allowed(None) } else { Decision::denied("no_fetch_weapon") }
        }
        Action::StealthMark => {
            if row.can_stealth_mark { Decision::allowed(None) } else { Decision::denied("no_stealth_mark") }
        }
        Action::ShareFirstPersonView => {
            if row.can_share_first_person_view { Decision::allowed(None) } else { Decision::denied("no_fpv") }
        }
        Action::Mount => {
            if row.can_mount { Decision::allowed(None) } else { Decision::denied("no_mount") }
        }
        Action::SaddleBag => {
            if row.saddle_bag_slots > 0 { Decision::allowed(None) } else { Decision::denied("no_saddle_bag") }
        }
        Action::Attack => {
            if row.can_attack { Decision::allowed(None) } else { Decision::denied("no_attack") }
        }
        Action::WearOutfit => {
            if row.can_wear_outfit { Decision::allowed(None) } else { Decision::denied("no_outfit_label") }
        }
        Action::Recruit => {
            if row.recruit == "direct" { Decision::allowed(None) } else { Decision::denied("conditional_recruit") }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn embedded_schema_v2_matches_design_matrix() {
        let t = CapabilityTable::embedded();
        assert_eq!(t.schema_version, 2);
        assert_eq!(t.len(), 6);
        for name in ["dog", "cat", "bird", "horse", "alligator", "wildlife"] {
            assert!(t.get(name).is_some(), "missing {name}");
        }
        let bird = t.get("bird").unwrap();
        assert!(!bird.can_enter_interior);
        assert_eq!(bird.allowed_ride, ["TruckBed"]);
        assert!(bird.can_share_first_person_view);
        assert!(bird.can_stealth_mark);
        assert!(!bird.can_attack);
        let cat = t.get("cat").unwrap();
        assert!(!cat.can_carry_bag && !cat.can_fetch_weapon && cat.can_stealth_mark);
        assert!(!cat.can_attack);
        let horse = t.get("horse").unwrap();
        assert!(horse.can_mount);
        assert_eq!(horse.saddle_bag_slots, 2);
        assert!(horse.allowed_ride.is_empty());
        assert!(!horse.can_attack);
        assert_eq!(t.load_log(), "species: loaded schema=2 entries=6");
    }

    #[test]
    fn bird_interior_and_truckbed_exception() {
        let t = CapabilityTable::embedded();
        let d = allow(&t, "bird", Action::EnterInterior);
        assert!(!d.allowed);
        assert_eq!(d.log_line("bird", Action::EnterInterior),
            "capability: denied species=bird action=enter_interior reason=no_interior");
        let bed = allow(&t, "bird", Action::Ride("TruckBed"));
        assert!(bed.allowed);
        assert_eq!(bed.log_line("bird", Action::Ride("TruckBed")),
            "capability: allowed species=bird action=ride reason=allowed zone=TruckBed");
        assert!(!allow(&t, "bird", Action::Ride("Cabin")).allowed);
    }

    #[test]
    fn horse_attack_denied_with_exact_log_line() {
        let t = CapabilityRegistry::embedded();
        let d = allow(&t, "horse", Action::Attack);
        assert!(!d.allowed);
        assert_eq!(d.log_line("horse", Action::Attack),
            "capability: denied species=horse action=attack reason=no_attack");
        assert!(allow(&t, "horse", Action::Mount).allowed);
        assert!(allow(&t, "horse", Action::SaddleBag).allowed);
    }

    #[test]
    fn cat_bag_weapon_denied_stealth_allowed() {
        let t = CapabilityTable::embedded();
        assert!(!allow(&t, "cat", Action::CarryBag).allowed);
        assert!(!allow(&t, "cat", Action::FetchWeapon).allowed);
        assert!(allow(&t, "cat", Action::StealthMark).allowed);
        assert!(!allow(&t, "cat", Action::ShareFirstPersonView).allowed);
    }

    #[test]
    fn all_actions_data_driven_from_spec() {
        let t = CapabilityTable::embedded();
        for (name, row) in &t.species {
            assert_eq!(allow(&t, name, Action::EnterInterior).allowed, row.can_enter_interior);
            assert_eq!(allow(&t, name, Action::CarryBag).allowed, row.can_carry_bag);
            assert_eq!(allow(&t, name, Action::FetchWeapon).allowed, row.can_fetch_weapon);
            assert_eq!(allow(&t, name, Action::StealthMark).allowed, row.can_stealth_mark);
            assert_eq!(allow(&t, name, Action::ShareFirstPersonView).allowed, row.can_share_first_person_view);
            assert_eq!(allow(&t, name, Action::Mount).allowed, row.can_mount);
            assert_eq!(allow(&t, name, Action::SaddleBag).allowed, row.saddle_bag_slots > 0);
            assert_eq!(allow(&t, name, Action::Attack).allowed, row.can_attack);
            assert_eq!(allow(&t, name, Action::WearOutfit).allowed, row.can_wear_outfit);
            assert_eq!(allow(&t, name, Action::Recruit).allowed, row.recruit == "direct");
            for zone in ["Cabin", "TruckBed"] {
                assert_eq!(allow(&t, name, Action::Ride(zone)).allowed, row.allowed_ride.iter().any(|z| z == zone));
            }
        }
        assert_eq!(allow(&t, "dragon", Action::Attack).reason, "unknown_species");
    }

    #[test]
    fn config_override_changes_behavior_proving_no_hardcode() {
        let mut t = CapabilityTable::embedded();
        t.species.get_mut("bird").unwrap().can_enter_interior = true;
        t.species.get_mut("horse").unwrap().can_attack = true;
        assert!(allow(&t, "bird", Action::EnterInterior).allowed);
        assert!(allow(&t, "horse", Action::Attack).allowed);
    }

    #[test]
    fn patch_narrowing_is_allowed() {
        let t = CapabilityTable::embedded();
        let patch = CapabilityPatch::from_json(&Json::parse(
            r#"{"saddle_bag_slots":1,"allowed_ride":["Cabin"],"can_attack":false}"#
        ).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "horse", &patch), Err(AssetError::CapabilityEscalation)); // ride escalation
        let ok = CapabilityPatch::from_json(&Json::parse(r#"{"saddle_bag_slots":1}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "horse", &ok), Ok(()));
        let dog_ok = CapabilityPatch::from_json(&Json::parse(r#"{"can_attack":false,"allowed_ride":["Cabin"]}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "dog", &dog_ok), Ok(()));
    }

    #[test]
    fn patch_escalation_is_rejected_including_horse_attack() {
        let t = CapabilityTable::embedded();
        let patch = CapabilityPatch::from_json(&Json::parse(r#"{"can_attack":true}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "horse", &patch), Err(AssetError::CapabilityEscalation));
        assert_eq!(validate_patch(&t, "cat", &patch), Err(AssetError::CapabilityEscalation));
        assert_eq!(validate_patch(&t, "bird", &patch), Err(AssetError::CapabilityEscalation));
        assert_eq!(validate_patch(&t, "unknown", &patch), Err(AssetError::SchemaMismatch));
        let slots = CapabilityPatch::from_json(&Json::parse(r#"{"saddle_bag_slots":3}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "horse", &slots), Err(AssetError::CapabilityEscalation));
        let ride = CapabilityPatch::from_json(&Json::parse(r#"{"allowed_ride":["Cabin","TruckBed"]}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "bird", &ride), Err(AssetError::CapabilityEscalation));
        let recruit = CapabilityPatch::from_json(&Json::parse(r#"{"recruit":"direct"}"#).unwrap()).unwrap();
        assert_eq!(validate_patch(&t, "wildlife", &recruit), Err(AssetError::CapabilityEscalation));
    }

    #[test]
    fn asset_patch_constraints_validation() {
        let t = CapabilityTable::embedded();
        let bad = Json::parse(r#"{"can_attack":true}"#).unwrap();
        assert_eq!(validate_asset_patch(&t, &["horse".to_string()], &bad),
            Err(AssetError::CapabilityEscalation));
        let nested = Json::parse(r#"{"capabilities":{"horse":{"can_attack":true}}}"#).unwrap();
        assert_eq!(validate_asset_patch(&t, &[], &nested), Err(AssetError::CapabilityEscalation));
        let good = Json::parse(r#"{"capabilities":{"horse":{"saddle_bag_slots":1}}}"#).unwrap();
        assert_eq!(validate_asset_patch(&t, &[], &good), Ok(()));
    }

    #[test]
    fn schema_rejects_wrong_version_and_missing_fields() {
        assert_eq!(CapabilityTable::load(r#"{"schema_version":1,"species":{}}"#),
            Err(AssetError::SchemaMismatch));
        let mut v: BTreeMap<String, Json> = BTreeMap::new();
        v.insert("schema_version".into(), Json::Num(2));
        let mut bad: BTreeMap<String, Json> = BTreeMap::new();
        bad.insert("can_attack".into(), Json::Bool(false));
        v.insert("species".into(), Json::Obj([("dog".to_string(), Json::Obj(bad))].into_iter().collect()));
        assert_eq!(CapabilityTable::load(&Json::Obj(v).canonical()), Err(AssetError::SchemaMismatch));
    }
}
