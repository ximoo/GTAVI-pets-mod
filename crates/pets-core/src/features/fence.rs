//! Honest carry-back + fence hint / escort logic (§5.3).
//!
//! The pet carries a whitelisted carriable item back to the player (visual carry contract
//! shared with `features/bag`), then points at the nearest declared fence or pawnshop and
//! escorts the player while the transaction is performed through the game's native flow.
//! There is no sale, payout or balance mutation in this module: all thresholds, item
//! whitelists, location coordinates, text keys and native-plan declarations come from
//! `config/fence.json`. Species restrictions go through `capability::allow`.

use std::collections::BTreeMap;

use super::capability::{self, Action, CapabilityState, Decision};
use super::clearance::Vec3;
use crate::ports_assets::{AssetError, Json};

pub const FENCE_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_FENCE_JSON: &str = include_str!("../../../../config/fence.json");
pub const CM_PER_M: f32 = 100.0;

/// One declared fence / pawnshop location; coordinates are centimetre integers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencePoint {
    pub name_key: String,
    pub kind: String,
    pub coords_cm: [i64; 3],
}

impl FencePoint {
    fn from_json(v: &Json) -> Result<Self, AssetError> {
        let name_key = v.string("name_key").filter(|s| !s.is_empty())
            .ok_or(AssetError::SchemaMismatch)?.to_string();
        let kind = v.string("kind").filter(|s| !s.is_empty())
            .ok_or(AssetError::SchemaMismatch)?.to_string();
        let arr = v.array("coords_cm").ok_or(AssetError::SchemaMismatch)?;
        if arr.len() != 3 {
            return Err(AssetError::SchemaMismatch);
        }
        let mut coords_cm = [0i64; 3];
        for (i, cell) in arr.iter().enumerate() {
            coords_cm[i] = cell.as_i64().ok_or(AssetError::SchemaMismatch)?;
        }
        Ok(Self { name_key, kind, coords_cm })
    }

    pub fn pos(&self) -> Vec3 {
        Vec3::make(
            self.coords_cm[0] as f32 / CM_PER_M,
            self.coords_cm[1] as f32 / CM_PER_M,
            self.coords_cm[2] as f32 / CM_PER_M,
        )
    }

    /// Resolve the localized place label, falling back to the declared name key.
    pub fn label(&self, cfg: &FenceConfig, lang: &str) -> String {
        cfg.localize(lang, &self.name_key).unwrap_or_else(|| self.name_key.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextKeys {
    pub carried_hint: String,
    pub no_item: String,
    pub escort: String,
    pub no_fence: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayConfig {
    pub blip_sprite: u64,
    pub marker_type: u64,
    pub marker_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativePlan {
    pub signature_confirmed: bool,
    pub blip_calls: Vec<String>,
    pub marker_calls: Vec<String>,
    pub clear_calls: Vec<String>,
}

/// Declarative configuration loaded from `config/fence.json` (runtime override supported).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceConfig {
    pub schema_version: u32,
    pub items_confirmed: bool,
    pub contraband_models: Vec<u64>,
    pub contraband_keys: Vec<String>,
    pub require_carriable: bool,
    pub pickup_distance_cm: u64,
    pub escort_close_cm: u64,
    pub hint_refresh_ms: u64,
    pub escort_alert_radius_cm: u64,
    pub max_carried_items: usize,
    pub coordinates_confirmed: bool,
    pub fences: Vec<FencePoint>,
    pub text_keys: TextKeys,
    pub locales: BTreeMap<String, BTreeMap<String, String>>,
    pub display: DisplayConfig,
    pub native_plan: NativePlan,
}

fn string_list(v: &Json, key: &str) -> Result<Vec<String>, AssetError> {
    v.array(key)
        .ok_or(AssetError::SchemaMismatch)?
        .iter()
        .map(|x| x.as_str().filter(|s| !s.is_empty()).map(str::to_string)
            .ok_or(AssetError::SchemaMismatch))
        .collect()
}

fn u64_list(v: &Json, key: &str) -> Result<Vec<u64>, AssetError> {
    v.array(key)
        .ok_or(AssetError::SchemaMismatch)?
        .iter()
        .map(|x| u64::try_from(x.as_i64().ok_or(AssetError::SchemaMismatch)?)
            .map_err(|_| AssetError::SchemaMismatch))
        .collect()
}

impl FenceConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(FENCE_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let contraband = root.get("contraband").ok_or(AssetError::SchemaMismatch)?;
        let probe = root.get("probe").ok_or(AssetError::SchemaMismatch)?;
        let fences = root.get("fences").ok_or(AssetError::SchemaMismatch)?;
        let keys = root.get("text_keys").ok_or(AssetError::SchemaMismatch)?;
        let locales = root.get("locales").and_then(Json::as_object)
            .ok_or(AssetError::SchemaMismatch)?;
        let display = root.get("display").ok_or(AssetError::SchemaMismatch)?;
        let plan = root.get("native_plan").ok_or(AssetError::SchemaMismatch)?;

        let u64_field = |v: &Json, k: &str| -> Result<u64, AssetError> {
            let n = v.integer(k).ok_or(AssetError::SchemaMismatch)?;
            u64::try_from(n).map_err(|_| AssetError::SchemaMismatch)
        };
        let required_key = |k: &str| -> Result<String, AssetError> {
            keys.string(k).filter(|s| !s.is_empty()).map(str::to_string)
                .ok_or(AssetError::SchemaMismatch)
        };
        let text_keys = TextKeys {
            carried_hint: required_key("carried_hint")?,
            no_item: required_key("no_item")?,
            escort: required_key("escort")?,
            no_fence: required_key("no_fence")?,
        };
        let mut parsed_locales: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (lang, entries) in locales {
            let table = entries.as_object().ok_or(AssetError::SchemaMismatch)?;
            let mut parsed = BTreeMap::new();
            for (k, v) in table {
                parsed.insert(k.clone(), v.as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or(AssetError::SchemaMismatch)?.to_string());
            }
            parsed_locales.insert(lang.clone(), parsed);
        }
        let fence_entries = fences.array("entries").ok_or(AssetError::SchemaMismatch)?
            .iter().map(FencePoint::from_json)
            .collect::<Result<Vec<_>, _>>()?;
        let cfg = Self {
            schema_version: FENCE_SCHEMA_VERSION,
            items_confirmed: contraband.boolean("items_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            contraband_models: u64_list(contraband, "model_hashes")?,
            contraband_keys: string_list(contraband, "item_keys")?,
            require_carriable: contraband.boolean("require_carriable")
                .ok_or(AssetError::SchemaMismatch)?,
            pickup_distance_cm: u64_field(probe, "pickup_distance_cm")?,
            escort_close_cm: u64_field(probe, "escort_close_cm")?,
            hint_refresh_ms: u64_field(probe, "hint_refresh_ms")?,
            escort_alert_radius_cm: u64_field(probe, "escort_alert_radius_cm")?,
            max_carried_items: usize::try_from(u64_field(probe, "max_carried_items")?)
                .map_err(|_| AssetError::SchemaMismatch)?,
            coordinates_confirmed: fences.boolean("coordinates_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            fences: fence_entries,
            text_keys,
            locales: parsed_locales,
            display: DisplayConfig {
                blip_sprite: u64_field(display, "blip_sprite")?,
                marker_type: u64_field(display, "marker_type")?,
                marker_id: u64_field(display, "marker_id")?,
            },
            native_plan: NativePlan {
                signature_confirmed: plan.boolean("signature_confirmed")
                    .ok_or(AssetError::SchemaMismatch)?,
                blip_calls: string_list(plan, "blip_calls")?,
                marker_calls: string_list(plan, "marker_calls")?,
                clear_calls: string_list(plan, "clear_calls")?,
            },
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_FENCE_JSON).expect("embedded fence config must be valid")
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.pickup_distance_cm == 0
            || self.escort_close_cm == 0
            || self.hint_refresh_ms == 0
            || self.escort_alert_radius_cm == 0
            || self.max_carried_items == 0
            || self.native_plan.blip_calls.is_empty()
            || self.native_plan.clear_calls.is_empty()
            || !self.text_keys.carried_hint.starts_with("fence.")
            || !self.text_keys.no_item.starts_with("fence.")
        {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(())
    }

    pub fn load_log(&self) -> String {
        format!(
            "fence: loaded schema={} items={} fences={} items_confirmed={} coordinates_confirmed={} signature_confirmed={}",
            self.schema_version,
            self.contraband_models.len() + self.contraband_keys.len(),
            self.fences.len(),
            self.items_confirmed as u8,
            self.coordinates_confirmed as u8,
            self.native_plan.signature_confirmed as u8
        )
    }

    /// Resolve a declared i18n key for `lang`. No text literals live in Rust source.
    pub fn localize(&self, lang: &str, key: &str) -> Option<String> {
        self.locales.get(lang)?.get(key).cloned()
    }

    /// Render the carried-back hint or empty-hand notice using configured templates.
    pub fn message(&self, lang: &str, key: &str, place: Option<&str>) -> Option<String> {
        let template = self.localize(lang, key)?;
        if let (Some(place), true) = (place, template.contains("%s")) {
            Some(template.replacen("%s", place, 1))
        } else {
            Some(template)
        }
    }

    pub fn contraband_allowed(&self, model: u64, key: &str, carriable: bool) -> bool {
        if self.require_carriable && !carriable {
            return false;
        }
        self.contraband_models.contains(&model)
            || (!key.is_empty() && self.contraband_keys.iter().any(|k| k == key))
    }
}

/// World observation of one potential carried item supplied by the host on the script tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FenceItem {
    pub model: u64,
    pub key: String,
    pub ent: (u64, u64),
    pub carriable: bool,
    pub distance_cm: u64,
}

impl FenceItem {
    pub fn valid(&self) -> bool {
        self.model != 0 || !self.key.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NearestFence {
    pub point: FencePoint,
    pub distance_m: f32,
}

/// Horizontal distance in metres from `from` (metres) to the nearest declared fence point.
pub fn nearest_fence(cfg: &FenceConfig, from: Vec3) -> Option<NearestFence> {
    let origin = from.horizontal();
    cfg.fences.iter()
        .map(|point| NearestFence {
            distance_m: origin.dist(point.pos().horizontal()),
            point: point.clone(),
        })
        .min_by(|a, b| a.distance_m.total_cmp(&b.distance_m))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EscortPhase {
    #[default]
    Idle,
    Carrying,
    Hinting,
    Escorting,
}

/// Pure escort state; the host never mutates player cash or inventory here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FenceState {
    pub phase: EscortPhase,
    pub carried: Vec<FenceItem>,
    pub active_fence: Option<String>,
    pub last_hint_ms: Option<u64>,
    pub last_blip: bool,
}

impl FenceState {
    pub fn has_carried(&self) -> bool {
        !self.carried.is_empty()
    }

    pub fn contains_ent(&self, ent: (u64, u64)) -> bool {
        self.carried.iter().any(|i| i.ent == ent)
    }

    /// Record the blip outcome reported by the host (never fabricates a blip).
    pub fn set_blip(&mut self, blip: bool) {
        self.last_blip = blip;
    }

    /// Call only after the host detaches the visually carried item.
    pub fn clear_carried(&mut self) {
        self.carried.clear();
        self.active_fence = None;
        self.last_hint_ms = None;
        self.last_blip = false;
        self.phase = EscortPhase::Idle;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FenceStep {
    pub capability: Decision,
    pub phase: EscortPhase,
    pub picked_up: Vec<FenceItem>,
    pub nearest: Option<NearestFence>,
    pub blip_requested: bool,
    pub text_key: String,
    pub logs: Vec<String>,
    pub reason: &'static str,
}

/// `interact: contraband carried item=<m> ent=<a,b>`
pub fn carried_log(item: &FenceItem) -> String {
    format!("interact: contraband carried item={} ent={},{}",
        item.model, item.ent.0, item.ent.1)
}

/// `interact: fence hint nearest=<name> dist=<m> blip=<0|1>`
pub fn hint_log(nearest: &NearestFence, blip: bool) -> String {
    format!("interact: fence hint nearest={} dist={:.1} blip={}",
        nearest.point.name_key, nearest.distance_m, blip as u8)
}

/// One pure tick: capability gate, pickup whitelist, nearest fence distance and escort phase.
/// Capability denies carry for species whose matrix sets `can_carry_bag=false` (no species branch).
pub fn step<S: CapabilityState + ?Sized>(
    caps: &S,
    cfg: &FenceConfig,
    state: &mut FenceState,
    species: &str,
    observed: &[FenceItem],
    player_pos: Vec3,
    now_ms: u64,
) -> FenceStep {
    let cap = capability::allow(caps, species, Action::CarryBag);
    if !cap.allowed {
        let cap_log = cap.log_line(species, Action::CarryBag);
        let reason = cap.reason;
        return FenceStep {
            capability: cap,
            phase: state.phase,
            picked_up: Vec::new(),
            nearest: None,
            blip_requested: false,
            text_key: cfg.text_keys.no_item.clone(),
            logs: vec![cap_log],
            reason,
        };
    }

    let mut logs = Vec::new();
    let mut picked_up = Vec::new();
    for item in observed {
        if state.carried.len() >= cfg.max_carried_items {
            break;
        }
        if !item.valid()
            || item.distance_cm > cfg.pickup_distance_cm
            || state.contains_ent(item.ent)
            || !cfg.contraband_allowed(item.model, &item.key, item.carriable)
        {
            continue;
        }
        logs.push(carried_log(item));
        state.carried.push(item.clone());
        picked_up.push(item.clone());
    }

    if !state.has_carried() {
        state.phase = EscortPhase::Idle;
        state.active_fence = None;
        return FenceStep {
            capability: cap,
            phase: EscortPhase::Idle,
            picked_up,
            nearest: None,
            blip_requested: false,
            text_key: cfg.text_keys.no_item.clone(),
            logs,
            reason: "no_item",
        };
    }

    if picked_up.is_empty() {
        state.phase = EscortPhase::Carrying;
    }

    let Some(nearest) = nearest_fence(cfg, player_pos) else {
        state.phase = EscortPhase::Carrying;
        state.active_fence = None;
        return FenceStep {
            capability: cap,
            phase: EscortPhase::Carrying,
            picked_up,
            nearest: None,
            blip_requested: false,
            text_key: cfg.text_keys.no_fence.clone(),
            logs,
            reason: "no_fence",
        };
    };

    let refresh = state.last_hint_ms
        .is_none_or(|last| now_ms.saturating_sub(last) >= cfg.hint_refresh_ms);
    let blip_requested = refresh;
    if refresh {
        state.last_hint_ms = Some(now_ms);
    }
    state.active_fence = Some(nearest.point.name_key.clone());
    let close = nearest.distance_m * CM_PER_M <= cfg.escort_close_cm as f32;
    state.phase = if close { EscortPhase::Escorting } else { EscortPhase::Hinting };
    let text_key = if close {
        cfg.text_keys.escort.clone()
    } else {
        cfg.text_keys.carried_hint.clone()
    };
    FenceStep {
        capability: cap,
        phase: state.phase,
        picked_up,
        nearest: Some(nearest),
        blip_requested,
        text_key,
        logs,
        reason: if close { "escort" } else { "hint" },
    }
}

/// True when the player is inside the alert radius of the active fence during escort.
pub fn escort_alert(cfg: &FenceConfig, state: &FenceState, player_pos: Vec3) -> bool {
    if state.phase != EscortPhase::Escorting {
        return false;
    }
    nearest_fence(cfg, player_pos)
        .is_some_and(|n| n.distance_m * CM_PER_M <= cfg.escort_alert_radius_cm as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    fn caps() -> CapabilityTable {
        CapabilityTable::embedded()
    }

    fn override_json() -> String {
        let mut v = EMBEDDED_FENCE_JSON.to_string();
        v = v.replace("\"items_confirmed\": false", "\"items_confirmed\": true");
        v = v.replace("\"model_hashes\": []", "\"model_hashes\": [111, 222]");
        v = v.replace("\"item_keys\": []", "\"item_keys\": [\"contraband.package\"]");
        v = v.replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true");
        v = v.replace("\"entries\": []",
            "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"pawnshop\", \"coords_cm\": [1000, 0, 0]}, \
             {\"name_key\": \"fence.place.b\", \"kind\": \"fence\", \"coords_cm\": [-3000, 4000, 0]}]");
        v
    }

    fn item(model: u64, ent: (u64, u64), dist: u64) -> FenceItem {
        FenceItem { model, key: String::new(), ent, carriable: true, distance_cm: dist }
    }

    #[test]
    fn embedded_config_declares_unconfirmed_references_and_exact_honest_text() {
        let cfg = FenceConfig::embedded();
        assert_eq!(cfg.schema_version, FENCE_SCHEMA_VERSION);
        assert!(!cfg.items_confirmed);
        assert!(!cfg.coordinates_confirmed);
        assert!(cfg.native_plan.signature_confirmed);
        assert!(cfg.native_plan.marker_calls.is_empty());
        assert_eq!(cfg.native_plan.blip_calls, ["MAP::BLIP_ADD_FOR_COORDS", "MAP::SET_BLIP_COORDS"]);
        assert_eq!(cfg.native_plan.clear_calls, ["MAP::REMOVE_BLIP"]);
        assert!(cfg.fences.is_empty());
        assert!(cfg.contraband_models.is_empty());
        assert_eq!(
            cfg.message("zh", &cfg.text_keys.carried_hint, Some("当铺")).as_deref(),
            Some("已带回可销赃物，前往 当铺 交易")
        );
        assert_eq!(
            cfg.message("zh", &cfg.text_keys.no_item, None).as_deref(),
            Some("没有可带回的物品")
        );
        assert!(!cfg.message("zh", &cfg.text_keys.carried_hint, None).unwrap().contains("¥"));
        assert_eq!(cfg.load_log(),
            "fence: loaded schema=1 items=0 fences=0 items_confirmed=0 coordinates_confirmed=0 signature_confirmed=1");
    }

    #[test]
    fn invalid_configs_are_rejected() {
        assert_eq!(FenceConfig::parse("{}"), Err(AssetError::SchemaMismatch));
        assert_eq!(FenceConfig::parse(&EMBEDDED_FENCE_JSON.replace(
            "\"schema_version\": 1", "\"schema_version\": 2")), Err(AssetError::SchemaMismatch));
        assert_eq!(FenceConfig::parse(&EMBEDDED_FENCE_JSON.replace(
            "\"pickup_distance_cm\": 300", "\"pickup_distance_cm\": 0")), Err(AssetError::SchemaMismatch));
        assert_eq!(FenceConfig::parse(&override_json().replace(
            "\"coords_cm\": [1000, 0, 0]", "\"coords_cm\": [1000, 0]")), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn whitelist_requires_confirmed_model_or_key_and_carriable() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        assert!(cfg.contraband_allowed(111, "", true));
        assert!(cfg.contraband_allowed(0, "contraband.package", true));
        assert!(!cfg.contraband_allowed(999, "unknown", true));
        assert!(!cfg.contraband_allowed(111, "", false));
        let mut strict = cfg.clone();
        strict.require_carriable = false;
        assert!(strict.contraband_allowed(111, "", false));
    }

    #[test]
    fn nearest_fence_uses_configured_coordinates_and_picks_minimum() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let near = nearest_fence(&cfg, Vec3::make(0.0, 0.0, 0.0)).unwrap();
        assert_eq!(near.point.name_key, "fence.place.a");
        assert!((near.distance_m - 10.0).abs() < 1e-4);
        let other = nearest_fence(&cfg, Vec3::make(-40.0, 40.0, 0.0)).unwrap();
        assert_eq!(other.point.name_key, "fence.place.b");
        assert_eq!(nearest_fence(&FenceConfig::embedded(), Vec3::default()), None);
    }

    #[test]
    fn empty_hand_returns_no_item_key_and_no_log() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let d = step(&caps(), &cfg, &mut state, "dog", &[], Vec3::default(), 1000);
        assert_eq!(d.reason, "no_item");
        assert_eq!(d.text_key, cfg.text_keys.no_item);
        assert!(d.logs.is_empty());
        assert_eq!(state.phase, EscortPhase::Idle);
        assert!(!d.blip_requested);
    }

    #[test]
    fn whitelisted_pickup_emits_carried_log_and_enters_hinting() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let observed = [item(111, (10, 20), 120), item(999, (30, 40), 100)];
        let d = step(&caps(), &cfg, &mut state, "dog", &observed, Vec3::default(), 1000);
        assert_eq!(d.logs, vec!["interact: contraband carried item=111 ent=10,20"]);
        assert_eq!(d.picked_up.len(), 1);
        assert_eq!(state.phase, EscortPhase::Hinting);
        assert_eq!(d.nearest.as_ref().unwrap().point.name_key, "fence.place.a");
        assert!(d.blip_requested);
        assert_eq!(d.text_key, cfg.text_keys.carried_hint);
        assert_eq!(hint_log(d.nearest.as_ref().unwrap(), false),
            "interact: fence hint nearest=fence.place.a dist=10.0 blip=0");
    }

    #[test]
    fn carried_ent_is_not_picked_up_twice_and_capacity_is_config_driven() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let first = [item(111, (10, 20), 100)];
        step(&caps(), &cfg, &mut state, "dog", &first, Vec3::default(), 1000);
        let dup = step(&caps(), &cfg, &mut state, "dog", &first, Vec3::default(), 2000);
        assert!(dup.picked_up.is_empty());
        assert!(dup.logs.is_empty());
        assert_eq!(state.carried.len(), 1);

        let cfg_two = FenceConfig::parse(&override_json()
            .replace("\"max_carried_items\": 1", "\"max_carried_items\": 2")).unwrap();
        let second = [item(222, (11, 21), 100)];
        let d = step(&caps(), &cfg_two, &mut state, "dog", &second, Vec3::default(), 3000);
        assert_eq!(d.picked_up.len(), 1);
        assert_eq!(state.carried.len(), 2);
    }

    #[test]
    fn capability_denies_non_bag_species_without_pickup_or_hint() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let observed = [item(111, (10, 20), 50)];
        for species in ["cat", "bird", "horse", "alligator", "wildlife", "unknown"] {
            let d = step(&caps(), &cfg, &mut state, species, &observed, Vec3::default(), 1000);
            assert!(!d.capability.allowed);
            assert!(d.picked_up.is_empty());
            assert!(d.logs[0].starts_with("capability: denied species="));
            assert!(d.logs[0].contains("action=carry_bag"));
            assert!(!d.blip_requested);
        }
        assert!(!state.has_carried());
    }

    #[test]
    fn hint_refresh_throttles_native_blip_requests() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let first = step(&caps(), &cfg, &mut state, "dog",
            &[item(111, (1, 2), 50)], Vec3::default(), 1000);
        assert!(first.blip_requested);
        state.set_blip(true);
        assert!(state.last_blip);
        let second = step(&caps(), &cfg, &mut state, "dog", &[], Vec3::default(), 1500);
        assert!(!second.blip_requested);
        assert_eq!(second.reason, "hint");
        let third = step(&caps(), &cfg, &mut state, "dog", &[], Vec3::default(), 2500);
        assert!(third.blip_requested);
    }

    #[test]
    fn near_fence_enters_escorting_with_alert_and_escort_text() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        step(&caps(), &cfg, &mut state, "dog",
            &[item(111, (1, 2), 50)], Vec3::make(10.0, 0.0, 0.0), 1000);
        assert_eq!(state.phase, EscortPhase::Escorting);
        assert!(escort_alert(&cfg, &state, Vec3::make(10.0, 0.0, 0.0)));
        assert!(!escort_alert(&cfg, &state, Vec3::make(100.0, 0.0, 0.0)));
        let d = step(&caps(), &cfg, &mut state, "dog", &[],
            Vec3::make(10.0, 0.0, 0.0), 3000);
        assert_eq!(d.text_key, cfg.text_keys.escort);
        assert_eq!(cfg.message("zh", &d.text_key, None).as_deref(),
            Some("正在护送，请按游戏原生流程交易"));
    }

    #[test]
    fn no_confirmed_fences_produces_no_hint_and_no_blip() {
        let cfg = FenceConfig::embedded();
        let mut state = FenceState::default();
        let mut raw = EMBEDDED_FENCE_JSON.to_string();
        raw = raw.replace("\"items_confirmed\": false", "\"items_confirmed\": true");
        raw = raw.replace("\"model_hashes\": []", "\"model_hashes\": [111]");
        let cfg_item = FenceConfig::parse(&raw).unwrap();
        let d = step(&caps(), &cfg_item, &mut state, "dog",
            &[item(111, (5, 6), 50)], Vec3::default(), 1000);
        assert_eq!(d.reason, "no_fence");
        assert_eq!(d.text_key, cfg.text_keys.no_fence);
        assert!(d.nearest.is_none());
        assert!(!d.blip_requested);
        assert_eq!(state.phase, EscortPhase::Carrying);
        assert!(state.has_carried());
    }

    #[test]
    fn clear_carried_resets_escort_state_after_host_detach() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        step(&caps(), &cfg, &mut state, "dog",
            &[item(111, (5, 6), 50)], Vec3::default(), 1000);
        state.set_blip(true);
        state.clear_carried();
        assert_eq!(state.phase, EscortPhase::Idle);
        assert!(!state.has_carried());
        assert!(!state.last_blip);
        assert!(state.active_fence.is_none());
        assert!(state.last_hint_ms.is_none());
        assert!(!escort_alert(&cfg, &state, Vec3::default()));
    }

    #[test]
    fn key_based_item_observation_and_non_carriable_rejection() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut keyed = item(0, (7, 8), 50);
        keyed.key = "contraband.package".into();
        let mut state = FenceState::default();
        let d = step(&caps(), &cfg, &mut state, "dog", &[keyed.clone()], Vec3::default(), 1000);
        assert_eq!(d.logs, vec!["interact: contraband carried item=0 ent=7,8"]);
        state.clear_carried();
        let mut not_carriable = keyed;
        not_carriable.carriable = false;
        let d2 = step(&caps(), &cfg, &mut state, "dog", &[not_carriable], Vec3::default(), 2000);
        assert_eq!(d2.reason, "no_item");
        assert!(d2.logs.is_empty());
    }

    #[test]
    fn out_of_range_and_invalid_observations_are_ignored() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        let mut state = FenceState::default();
        let far = item(111, (1, 2), 301);
        let invalid = item(0, (3, 4), 10);
        let d = step(&caps(), &cfg, &mut state, "dog", &[far, invalid], Vec3::default(), 1000);
        assert_eq!(d.reason, "no_item");
        assert!(d.logs.is_empty());
    }

    #[test]
    fn localized_messages_fall_back_to_key_without_fabricating_text() {
        let cfg = FenceConfig::parse(&override_json()).unwrap();
        assert_eq!(cfg.message("en", "fence.place.a", None).as_deref(), None);
        assert_eq!(cfg.localize("zh", "missing.key"), None);
        assert_eq!(cfg.message("zh", &cfg.text_keys.carried_hint, Some("fence.place.a"))
            .as_deref(), Some("已带回可销赃物，前往 fence.place.a 交易"));
    }
}
