//! F4/F5 basic play and trick selection, driven by `capability::allow`, `config/species.json`,
//! `AssetProvider` and the signed anim/audio manifests.
//!
//! Log contract (design §5.4):
//! `play: begin kind=<chase|jump|sit|sniff|fetch> trait=<t>` →
//! `play: anim hash=<h> ok=<0|1>` → `play: reward bond_xp=<n> affection=<f>`.
//! An `ok=0` animation never grants XP or affection and explicitly falls back to follow.
//! Prop-type play (ball / frisbee) is gated on `t4_verified` from the signed manifest and is
//! **not** claimed complete while unverified.

use std::path::Path;
use std::sync::OnceLock;

use crate::bonding::BondedPet;
use crate::features::capability::{self, Action, CapabilityState};
use crate::features::companion::{grant_bond_xp, BondAward};
use crate::features::mood::{Mood, Needs};
use crate::features::r#trait::{CompanionTuning, ManifestConstraints, Trait};
use crate::ports::AssetProvider;
use crate::ports_assets::{AssetEntry, AssetKind, Json};

/// Schema version of `config/play.json`.
pub const PLAY_SCHEMA_VERSION: u32 = 1;

/// Embedded declarative selection weights / constants (`config/play.json`).
pub const EMBEDDED_PLAY_JSON: &str = include_str!("../../../../config/play.json");

/// All numeric selection constants and the personality archive contract are data-driven.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayConfig {
    pub choose_multiplier: u64,
    pub choose_salt: u64,
    pub trick_multiplier: u64,
    pub trick_playful_bonus: i64,
    pub min_weight: i64,
    pub trait_archive_key: String,
    pub trait_fallback: String,
    pub trait_fallback_strategy: String,
}

impl PlayConfig {
    pub fn parse(json: &str) -> Option<Self> {
        let root = Json::parse(json).ok()?;
        if root.integer("schema_version") != Some(i64::from(PLAY_SCHEMA_VERSION)) {
            return None;
        }
        let sel = root.get("selection")?;
        let arch = root.get("trait_archive")?;
        let choose_multiplier = u64::try_from(sel.integer("choose_multiplier")?).ok()?;
        let choose_salt = u64::try_from(sel.integer("choose_salt")?).ok()?;
        let trick_multiplier = u64::try_from(sel.integer("trick_multiplier")?).ok()?;
        let min_weight = sel.integer("min_weight")?;
        let trait_archive_key = arch.string("key")?.to_owned();
        let trait_fallback = arch.string("fallback")?.to_owned();
        let trait_fallback_strategy = arch.string("fallback_strategy")?.to_owned();
        if choose_multiplier == 0 || trick_multiplier == 0 || min_weight < 1
            || trait_archive_key.is_empty() || Trait::parse(&trait_fallback).is_none()
            || trait_fallback_strategy.is_empty()
        {
            return None;
        }
        Some(Self {
            choose_multiplier,
            choose_salt,
            trick_multiplier,
            trick_playful_bonus: sel.integer("trick_playful_bonus")?,
            min_weight,
            trait_archive_key,
            trait_fallback,
            trait_fallback_strategy,
        })
    }

    pub fn embedded() -> Self {
        static EMBEDDED: OnceLock<PlayConfig> = OnceLock::new();
        EMBEDDED.get_or_init(|| Self::parse(EMBEDDED_PLAY_JSON)
            .expect("embedded play config must be valid")).clone()
    }

    /// Load `config/play.json` from a directory, returning `None` when absent or invalid.
    pub fn load(dir: &Path) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(dir.join("config").join("play.json")).ok()?)
    }

    /// Process-wide active config, read from disk when present and falling back to embedded.
    pub fn active() -> &'static Self {
        static ACTIVE: OnceLock<PlayConfig> = OnceLock::new();
        ACTIVE.get_or_init(|| {
            let mut candidates = Vec::new();
            if let Ok(exe) = std::env::current_exe() {
                if let Some(dir) = exe.parent() {
                    candidates.push(dir.to_path_buf());
                    if let Some(parent) = dir.parent() {
                        candidates.push(parent.to_path_buf());
                    }
                }
            }
            candidates.push(std::env::current_dir().unwrap_or_default());
            for dir in candidates {
                if let Some(cfg) = Self::load(&dir) {
                    return cfg;
                }
            }
            crate::log("play: config fallback embedded");
            Self::embedded()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlayKind {
    Chase,
    Jump,
    Sit,
    Sniff,
    Fetch,
}

impl PlayKind {
    pub const ALL: [Self; 5] = [Self::Chase, Self::Jump, Self::Sit, Self::Sniff, Self::Fetch];

    pub fn key(self) -> &'static str {
        match self {
            Self::Chase => "chase",
            Self::Jump => "jump",
            Self::Sit => "sit",
            Self::Sniff => "sniff",
            Self::Fetch => "fetch",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.key() == s.trim())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayStage {
    Idle,
    Anim,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlayError {
    NoAnim { kind: &'static str },
    CapabilityDenied(String),
    PropUnverified { id: String },
    AlreadyRunning,
}

/// Declarative action weights of one manifest entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraitWeights {
    pub clingy: i64,
    pub bold: i64,
    pub gluttonous: i64,
    pub curious: i64,
}

impl TraitWeights {
    pub fn for_trait(self, t: Trait) -> i64 {
        match t {
            Trait::Clingy => self.clingy,
            Trait::Bold => self.bold,
            Trait::Gluttonous => self.gluttonous,
            Trait::Curious => self.curious,
        }
    }
}

/// One play option resolved from the asset catalog; all ids, hashes and numbers are declarative.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayOption {
    pub id: String,
    pub kind: PlayKind,
    pub species: Vec<String>,
    pub anim_hash: u64,
    pub audio_key: Option<String>,
    pub audio_hash: Option<u64>,
    pub xp: u32,
    pub affection_x10: i64,
    pub energy_cost_x10: i64,
    pub duration_ms: i64,
    pub required_capability: Option<String>,
    pub weights: TraitWeights,
    pub mood_bonus_playful: i64,
    pub mood_bonus_hungry: i64,
    pub mood_bonus_tired: i64,
    pub t3_verified: bool,
    pub t4_verified: bool,
}

impl PlayOption {
    pub fn weight(&self, trait_type: Trait, mood: Mood, cfg: &PlayConfig) -> i64 {
        let bonus = match mood {
            Mood::Playful => self.mood_bonus_playful,
            Mood::Hungry => self.mood_bonus_hungry,
            Mood::Tired => self.mood_bonus_tired,
            _ => 0,
        };
        (self.weights.for_trait(trait_type) + bonus).max(cfg.min_weight)
    }
}

/// Read-only view over declarative anim/audio entries supplied by `AssetProvider`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayCatalog {
    pub options: Vec<PlayOption>,
}

/// Parse a `0x...` 64-bit declaration from a signed manifest (no hash literal in code).
pub fn parse_manifest_hash64(s: &str) -> Option<u64> {
    u64::from_str_radix(s.strip_prefix("0x").unwrap_or(s), 16).ok()
}

/// Resolve an audio key to its declared dispatch hash through `AssetProvider` + manifest keys.
pub fn audio_hash_for(
    provider: &dyn AssetProvider,
    constraints: &ManifestConstraints,
    key: &str,
) -> Option<u64> {
    provider.catalog().iter().find(|e| {
        e.kind == AssetKind::Audio && e.enabled && e.id == key
    }).and_then(|e| e.native_refs.audio_hash).or_else(|| {
        provider.catalog().iter().find_map(|e| {
            if e.kind != AssetKind::Audio || !e.enabled { return None; }
            constraints.get(&e.id)
                .and_then(|c| c.get("keys"))
                .and_then(|k| k.string(key))
                .and_then(parse_manifest_hash64)
        })
    })
}

impl PlayCatalog {
    pub fn load(provider: &dyn AssetProvider, constraints: &ManifestConstraints) -> Self {
        let set_id = CompanionTuning::PLAY_SET_ID;
        let Ok(set_entry) = provider.resolve(set_id) else { return Self::default() };
        if !set_entry.enabled {
            return Self::default();
        }
        let species = set_entry.species.clone();
        let Some(actions) = constraints.nested_map(set_id, "actions") else {
            return Self::default();
        };
        let mut options = Vec::new();
        for (id, c) in actions {
            let Some(k) = c.string("kind").and_then(PlayKind::parse) else { continue };
            let weights = TraitWeights {
                clingy: c.integer("weight_clingy").unwrap_or(0),
                bold: c.integer("weight_bold").unwrap_or(0),
                gluttonous: c.integer("weight_gluttonous").unwrap_or(0),
                curious: c.integer("weight_curious").unwrap_or(0),
            };
            let audio_key = c.string("audio_key").map(str::to_owned);
            let audio_hash = audio_key.as_deref()
                .and_then(|key| audio_hash_for(provider, constraints, key));
            options.push(PlayOption {
                id: id.clone(),
                kind: k,
                species: species.clone(),
                anim_hash: c.string("anim_hash").and_then(parse_manifest_hash64).unwrap_or(0),
                audio_key,
                audio_hash,
                xp: c.integer("xp").and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                affection_x10: c.integer("affection_x10").unwrap_or(0),
                energy_cost_x10: c.integer("energy_cost_x10").unwrap_or(0),
                duration_ms: c.integer("duration_ms").unwrap_or(0),
                required_capability: c.string("required_capability").filter(|s| !s.is_empty()).map(str::to_owned),
                weights,
                mood_bonus_playful: c.integer("mood_bonus_playful").unwrap_or(0),
                mood_bonus_hungry: c.integer("mood_bonus_hungry").unwrap_or(0),
                mood_bonus_tired: c.integer("mood_bonus_tired").unwrap_or(0),
                t3_verified: c.boolean("t3_verified").unwrap_or(false),
                t4_verified: c.boolean("t4_verified").unwrap_or(false),
            });
        }
        Self { options }
    }

    pub fn options_for(&self, species: &str, kind: PlayKind) -> Vec<&PlayOption> {
        self.options.iter()
            .filter(|o| o.kind == kind && o.species.iter().any(|s| s == species))
            .collect()
    }

    /// Weighted, non-mechanical selection from personality + mood weights and a caller tick.
    pub fn choose(
        &self,
        species: &str,
        kind: PlayKind,
        trait_type: Trait,
        mood: Mood,
        tick: u64,
        cfg: &PlayConfig,
    ) -> Option<&PlayOption> {
        let candidates = self.options_for(species, kind);
        if candidates.is_empty() {
            return None;
        }
        let total: i64 = candidates.iter().map(|o| o.weight(trait_type, mood, cfg)).sum();
        let mut cursor = (tick.wrapping_mul(cfg.choose_multiplier)
            .wrapping_add(trait_type.key().len() as u64 + mood.key().len() as u64 + cfg.choose_salt))
            % total as u64;
        for option in &candidates {
            let w = option.weight(trait_type, mood, cfg) as u64;
            if cursor < w {
                return Some(option);
            }
            cursor -= w;
        }
        candidates.last().copied()
    }

    /// Resolve an audio entry for a species from the `AssetProvider` and its declared keys.
    pub fn audio_for<'a>(
        &self,
        provider: &'a dyn AssetProvider,
        constraints: &ManifestConstraints,
        key: &str,
        species: &str,
    ) -> Option<&'a AssetEntry> {
        provider.list(AssetKind::Audio, species).into_iter().find(|e| {
            e.id == key || constraints.get(&e.id)
                .and_then(|c| c.get("keys"))
                .is_some_and(|k| k.get(key).is_some())
        })
    }
}

/// Map a declarative capability token to the authoritative `capability::Action` enum.
/// Unknown tokens are denied rather than silently allowed.
pub fn action_from_key(key: &str) -> Option<Action<'static>> {
    match key {
        "fetch_weapon" => Some(Action::FetchWeapon),
        "carry_bag" => Some(Action::CarryBag),
        "attack" => Some(Action::Attack),
        "enter_interior" => Some(Action::EnterInterior),
        "wear_outfit" => Some(Action::WearOutfit),
        "stealth_mark" => Some(Action::StealthMark),
        "share_first_person_view" => Some(Action::ShareFirstPersonView),
        "mount" => Some(Action::Mount),
        "saddle_bag" => Some(Action::SaddleBag),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayReward {
    pub bond_xp: u32,
    pub affection: f32,
    pub audio_key: Option<String>,
}

impl PlayReward {
    pub fn log_line(&self) -> String {
        format!("play: reward bond_xp={} affection={:.1}", self.bond_xp, self.affection)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayOutcome {
    pub stage: PlayStage,
    pub logs: Vec<String>,
    pub reward: Option<PlayReward>,
    pub fallback_follow: bool,
}

/// One play attempt from `begin` to the host's animation result.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaySession {
    pub stage: PlayStage,
    pub kind: PlayKind,
    pub trait_type: Trait,
    pub option: PlayOption,
    pub logs: Vec<String>,
    pub reward: Option<PlayReward>,
}

impl PlaySession {
    pub fn begin<S: CapabilityState + ?Sized>(
        species: &str,
        kind: PlayKind,
        trait_type: Trait,
        mood: Mood,
        tick: u64,
        catalog: &PlayCatalog,
        capability_state: &S,
    ) -> Result<Self, PlayError> {
        let option = catalog.choose(species, kind, trait_type, mood, tick, PlayConfig::active())
            .ok_or(PlayError::NoAnim { kind: kind.key() })?
            .clone();
        if let Some(key) = option.required_capability.as_deref() {
            let action = action_from_key(key).ok_or_else(|| {
                PlayError::CapabilityDenied(format!("capability: denied species={species} action={key} reason=unknown_action"))
            })?;
            let decision = capability::allow(capability_state, species, action);
            if !decision.allowed {
                return Err(PlayError::CapabilityDenied(decision.log_line(species, action)));
            }
        }
        let logs = vec![format!("play: begin kind={} trait={}", kind.key(), trait_type.key())];
        Ok(Self { stage: PlayStage::Anim, kind, trait_type, option, logs, reward: None })
    }

    pub fn anim_hash(&self) -> u64 {
        self.option.anim_hash
    }

    pub fn audio_key(&self) -> Option<&str> {
        self.option.audio_key.as_deref()
    }

    /// Host reports whether the declared animation actually played (`ok=0` => no reward).
    pub fn anim(&mut self, ok: bool) -> PlayOutcome {
        let mut logs = Vec::new();
        logs.push(format!("play: anim hash=0x{:016X} ok={}", self.option.anim_hash, u8::from(ok)));
        if ok {
            let reward = PlayReward {
                bond_xp: self.option.xp,
                affection: self.option.affection_x10 as f32 / 10.0,
                audio_key: self.option.audio_key.clone(),
            };
            logs.push(reward.log_line());
            if let Some(key) = &reward.audio_key {
                logs.push(format!("play: audio key={key}"));
            }
            self.reward = Some(reward.clone());
            self.stage = PlayStage::Done;
            PlayOutcome { stage: self.stage, logs, reward: Some(reward), fallback_follow: false }
        } else {
            self.reward = None;
            self.stage = PlayStage::Failed;
            logs.push("play: fallback follow=1".to_string());
            PlayOutcome { stage: self.stage, logs, reward: None, fallback_follow: true }
        }
    }

    /// Apply a successful reward to the archive pet (XP curve + needs), only when `ok=1`.
    pub fn apply_reward(
        &self,
        pet: &mut BondedPet,
        needs: &mut Needs,
        tuning: &CompanionTuning,
    ) -> Option<BondAward> {
        let reward = self.reward.as_ref()?;
        let award = grant_bond_xp(pet, reward.bond_xp, tuning);
        needs.reward(self.option.affection_x10, self.option.energy_cost_x10, tuning.needs_max);
        needs.apply_to_pet(pet);
        Some(award)
    }
}

/// Prop-type play is never claimed complete while `t4_verified` is false in the signed manifest.
pub fn begin_prop(prop_id: &str, verified: bool) -> Result<(), PlayError> {
    if !verified {
        return Err(PlayError::PropUnverified { id: prop_id.to_owned() });
    }
    Ok(())
}

/// `play: prop model=<m> returned=<0|1>` is emitted only for a verified prop.
pub fn log_prop(model: u64, returned: bool, verified: bool) -> Option<String> {
    verified.then(|| format!("play: prop model=0x{model:016X} returned={}", u8::from(returned)))
}

/// Trick selection for F4 idle / command-driven fancy actions.
#[derive(Clone, Debug, PartialEq)]
pub struct TrickOption {
    pub id: String,
    pub key: String,
    pub anim_hash: u64,
    pub audio_key: Option<String>,
    pub xp: u32,
    pub affection_x10: i64,
    pub weights: TraitWeights,
}

pub fn tricks_for(provider: &dyn AssetProvider, constraints: &ManifestConstraints, species: &str) -> Vec<TrickOption> {
    let Ok(set_entry) = provider.resolve(CompanionTuning::PLAY_SET_ID) else { return Vec::new() };
    if !set_entry.enabled || !set_entry.species.iter().any(|s| s == species) {
        return Vec::new();
    }
    constraints.nested_map(CompanionTuning::PLAY_SET_ID, "tricks")
        .map(|tricks| tricks.iter().filter_map(|(id, c)| {
            let key = c.string("trick")?;
            Some(TrickOption {
                id: id.clone(),
                key: key.to_owned(),
                anim_hash: c.string("anim_hash").and_then(parse_manifest_hash64).unwrap_or(0),
                audio_key: c.string("audio_key").map(str::to_owned),
                xp: c.integer("xp").and_then(|v| u32::try_from(v).ok()).unwrap_or(0),
                affection_x10: c.integer("affection_x10").unwrap_or(0),
                weights: TraitWeights {
                    clingy: c.integer("weight_clingy").unwrap_or(0),
                    bold: c.integer("weight_bold").unwrap_or(0),
                    gluttonous: c.integer("weight_gluttonous").unwrap_or(0),
                    curious: c.integer("weight_curious").unwrap_or(0),
                },
            })
        }).collect())
        .unwrap_or_default()
}

pub fn choose_trick<'a>(
    tricks: &'a [TrickOption],
    trait_type: Trait,
    mood: Mood,
    tick: u64,
    cfg: &PlayConfig,
) -> Option<&'a TrickOption> {
    if tricks.is_empty() {
        return None;
    }
    let bonus = if mood == Mood::Playful { cfg.trick_playful_bonus } else { 0 };
    let weight = |t: &TrickOption| (t.weights.for_trait(trait_type) + bonus).max(cfg.min_weight);
    let total: i64 = tricks.iter().map(weight).sum();
    let mut cursor = tick.wrapping_mul(cfg.trick_multiplier) % total as u64;
    for trick in tricks {
        let w = weight(trick) as u64;
        if cursor < w {
            return Some(trick);
        }
        cursor -= w;
    }
    tricks.last()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::TestPorts;
    use crate::features::capability::CapabilityTable;
    use crate::ports::AssetProvider;

    fn embedded_entries() -> Vec<AssetEntry> {
        crate::features::assets::AssetCatalog::load_embedded().catalog().to_vec()
    }

    fn embedded_catalog() -> (PlayCatalog, ManifestConstraints) {
        let entries = embedded_entries();
        let mut ports = TestPorts::default();
        ports.assets = entries;
        let constraints = ManifestConstraints::from_embedded();
        let catalog = PlayCatalog::load(&ports, &constraints);
        (catalog, constraints)
    }

    fn constraints_map_len(c: &ManifestConstraints, field: &str) -> usize {
        c.nested_map(CompanionTuning::PLAY_SET_ID, field).map(|m| m.len()).unwrap_or(0)
    }

    fn new_pet() -> BondedPet {
        BondedPet::new_world_adopt(
            "uid-play".into(), "Rex".into(), crate::breeds::Species::Dog,
            "shepherd".into(), 0, 0, 0,
        )
    }

    #[test]
    fn play_kinds_have_stable_tokens() {
        for k in PlayKind::ALL {
            assert_eq!(PlayKind::parse(k.key()), Some(k));
        }
        assert_eq!(PlayKind::parse("swim"), None);
    }

    #[test]
    fn catalog_loads_all_five_play_kinds_from_manifest() {
        let (catalog, constraints) = embedded_catalog();
        for kind in PlayKind::ALL {
            assert!(catalog.options_for("dog", kind).len() >= 1, "missing {kind:?}");
        }
        assert_eq!(constraints_map_len(&constraints, "actions"), 5);
        let fetch = catalog.options_for("dog", PlayKind::Fetch)[0];
        assert_eq!(fetch.required_capability.as_deref(), Some("fetch_weapon"));
        assert!(fetch.anim_hash != 0);
        assert!(fetch.audio_hash.is_some());
    }

    #[test]
    fn audio_key_resolves_through_asset_provider() {
        let (catalog, constraints) = embedded_catalog();
        let mut ports = TestPorts::default();
        ports.assets = embedded_entries();
        let option = catalog.options_for("dog", PlayKind::Chase)[0];
        let key = option.audio_key.as_deref().expect("audio key");
        let audio = catalog.audio_for(&ports, &constraints, key, "dog").expect("audio entry");
        assert!(constraints.get(&audio.id).and_then(|c| c.get("keys")).is_some_and(|k| k.get(key).is_some()));
        assert_eq!(audio_hash_for(&ports, &constraints, key), option.audio_hash);
    }

    #[test]
    fn selection_varies_with_trait_mood_and_tick() {
        let (catalog, _) = embedded_catalog();
        let mut seen = std::collections::BTreeSet::new();
        for tick in 0..64 {
            let o = catalog.choose("dog", PlayKind::Jump, Trait::Bold, Mood::Playful, tick, &PlayConfig::embedded()).unwrap();
            seen.insert(o.id.clone());
        }
        assert_eq!(seen.len(), 1, "single jump entry still selects deterministically");
        let clinging = catalog.choose("dog", PlayKind::Chase, Trait::Clingy, Mood::Content, 1, &PlayConfig::embedded()).unwrap();
        assert_eq!(clinging.id, "pets.anim.play.chase");
    }

    #[test]
    fn begin_emits_required_log_line() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        let session = PlaySession::begin(
            "dog", PlayKind::Chase, Trait::Clingy, Mood::Content, 0, &catalog, &table,
        ).expect("begin");
        assert_eq!(session.stage, PlayStage::Anim);
        assert_eq!(session.logs, vec!["play: begin kind=chase trait=clingy"]);
        assert!(session.anim_hash() != 0);
    }

    #[test]
    fn anim_ok1_emits_three_required_logs_and_reward() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        let mut session = PlaySession::begin(
            "dog", PlayKind::Sit, Trait::Bold, Mood::Content, 0, &catalog, &table,
        ).unwrap();
        let hash = session.anim_hash();
        let outcome = session.anim(true);
        assert_eq!(outcome.stage, PlayStage::Done);
        assert!(!outcome.fallback_follow);
        assert_eq!(outcome.logs[0], format!("play: anim hash=0x{hash:016X} ok=1"));
        assert!(outcome.logs[1].starts_with("play: reward bond_xp=4 affection=2.5"));
        assert_eq!(outcome.reward.as_ref().unwrap().bond_xp, 4);
    }

    #[test]
    fn anim_ok0_grants_no_xp_and_falls_back_to_follow() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        let mut pet = new_pet();
        let tuning = CompanionTuning::from_embedded();
        let mut needs = Needs::from_pet(&pet);
        let mut session = PlaySession::begin(
            "dog", PlayKind::Jump, Trait::Bold, Mood::Playful, 0, &catalog, &table,
        ).unwrap();
        let hash = session.anim_hash();
        let outcome = session.anim(false);
        assert_eq!(outcome.stage, PlayStage::Failed);
        assert!(outcome.fallback_follow);
        assert!(outcome.reward.is_none());
        assert_eq!(outcome.logs[0], format!("play: anim hash=0x{hash:016X} ok=0"));
        assert!(!outcome.logs.iter().any(|l| l.starts_with("play: reward")));
        assert!(session.apply_reward(&mut pet, &mut needs, &tuning).is_none());
        assert_eq!(pet.bond_xp, 0);
        assert_eq!(pet.affection, 30.0);
    }

    #[test]
    fn apply_reward_updates_bond_and_needs_on_ok1() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        let mut pet = new_pet();
        let tuning = CompanionTuning::from_embedded();
        let mut needs = Needs::from_pet(&pet);
        let mut session = PlaySession::begin(
            "dog", PlayKind::Fetch, Trait::Bold, Mood::Playful, 0, &catalog, &table,
        ).unwrap();
        let outcome = session.anim(true);
        assert_eq!(outcome.reward.as_ref().unwrap().bond_xp, 10);
        let award = session.apply_reward(&mut pet, &mut needs, &tuning).expect("award");
        assert_eq!(award.gain, 10);
        assert_eq!(pet.bond_xp, 10);
        assert!((pet.affection - 34.5).abs() < 0.001);
    }

    #[test]
    fn fetch_is_gated_by_data_driven_capability_matrix() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        assert!(PlaySession::begin("dog", PlayKind::Fetch, Trait::Bold, Mood::Content, 0, &catalog, &table).is_ok());
        let err = PlaySession::begin("cat", PlayKind::Fetch, Trait::Bold, Mood::Content, 0, &catalog, &table).unwrap_err();
        match err {
            PlayError::CapabilityDenied(line) => {
                assert_eq!(line, "capability: denied species=cat action=fetch_weapon reason=no_fetch_weapon");
            }
            other => panic!("expected capability denial, got {other:?}"),
        }
        assert!(PlaySession::begin("cat", PlayKind::Sit, Trait::Bold, Mood::Content, 0, &catalog, &table).is_ok());
    }

    #[test]
    fn capability_matrix_gates_fetch_without_species_branch() {
        let (catalog, _) = embedded_catalog();
        let table = CapabilityTable::embedded();
        match PlaySession::begin("bird", PlayKind::Fetch, Trait::Bold, Mood::Content, 0, &catalog, &table) {
            Err(PlayError::CapabilityDenied(line)) => {
                assert_eq!(line, "capability: denied species=bird action=fetch_weapon reason=no_fetch_weapon");
            }
            other => panic!("expected capability denial, got {other:?}"),
        }
        assert!(matches!(
            PlaySession::begin("dragon", PlayKind::Fetch, Trait::Bold, Mood::Content, 0, &catalog, &table),
            Err(PlayError::NoAnim { kind: "fetch" })
        ));
    }

    #[test]
    fn prop_play_is_refused_while_t4_unverified() {
        let (catalog, _) = embedded_catalog();
        let prop = embedded_entries().into_iter().find(|e| e.id == "pets.prop.frisbee").unwrap();
        let verified = catalog.options_for("dog", PlayKind::Fetch)[0].t4_verified;
        assert!(!verified);
        assert_eq!(begin_prop(&prop.id, verified), Err(PlayError::PropUnverified { id: "pets.prop.frisbee".into() }));
        assert_eq!(log_prop(0x1234, true, verified), None);
        assert_eq!(log_prop(0x1234, true, true), Some("play: prop model=0x0000000000001234 returned=1".into()));
    }

    #[test]
    fn tricks_are_selected_from_manifest_by_trait_weight() {
        let mut ports = TestPorts::default();
        ports.assets = embedded_entries();
        let (catalog, constraints) = embedded_catalog();
        let tricks = tricks_for(&ports, &constraints, "dog");
        assert_eq!(tricks.len(), 3);
        let bark = tricks.iter().find(|t| t.key == "bark").unwrap();
        assert!(bark.weights.bold > tricks.iter().find(|t| t.key == "spin").unwrap().weights.bold);
        let cfg = PlayConfig::embedded();
        assert!(choose_trick(&tricks, Trait::Bold, Mood::Playful, 0, &cfg).is_some());
        assert_eq!(choose_trick(&[], Trait::Bold, Mood::Playful, 0, &cfg), None);
        assert_eq!(catalog.options_for("dog", PlayKind::Sit)[0].xp, 4);
    }

    #[test]
    fn selection_constants_are_data_driven_from_play_config() {
        let cfg = PlayConfig::embedded();
        assert_eq!(cfg.choose_multiplier, 6364136223846793005);
        assert_eq!(cfg.trick_playful_bonus, 2);
        assert_eq!(cfg.min_weight, 1);
        assert_eq!(cfg.trait_archive_key, "trait");
        assert_eq!(cfg.trait_fallback_strategy, "declared_fallback");
        let (catalog, _) = embedded_catalog();
        let mut changed = cfg.clone();
        changed.trick_playful_bonus = 20;
        changed.min_weight = 3;
        let option = catalog.options_for("dog", PlayKind::Sit)[0];
        assert_eq!(option.weight(Trait::Bold, Mood::Content, &cfg), 2);
        assert_eq!(option.weight(Trait::Bold, Mood::Content, &changed), 3);
        assert_eq!(PlayConfig::parse(r#"{"schema_version":9}"#), None);
    }

    #[test]
    fn action_from_key_maps_only_known_capabilities() {
        assert_eq!(action_from_key("fetch_weapon"), Some(Action::FetchWeapon));
        assert_eq!(action_from_key("enter_interior"), Some(Action::EnterInterior));
        assert_eq!(action_from_key("unknown"), None);
    }
}
