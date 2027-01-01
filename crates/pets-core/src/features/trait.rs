//! F1 personality profile and the manifest-derived companion tuning shared by F2-F7.
//!
//! The four personality archetypes are drawn from OS randomness on first bonding and persisted in
//! `bonding.dat` under the pet's `[pet.N]` section: a companion keeps the same profile across
//! sessions, reloads and renames. Existing archives without a recorded trait are backfilled once
//! on first resolution. If no random source is available, the declared fallback token from
//! `config/play.json` is used with an explicit log line; `uid` is never hashed as a fake random
//! source. All rates, thresholds, XP curve and per-trait modifiers live in the signed declarative
//! asset manifests (`assets/anims/*.json`, `assets/audio/*.json`) — there are no business numbers
//! or species branches in code.

use std::collections::{BTreeMap, hash_map::RandomState};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::bonding::BondedPet;
use crate::features::assets::EMBEDDED_PACKS;
use crate::features::play::PlayConfig;
use crate::log;
use crate::persist::write_atomic;
use crate::ports_assets::{AssetError, Json};

/// Four personality archetypes (design §4 F1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trait {
    Clingy,
    Bold,
    Gluttonous,
    Curious,
}

impl Trait {
    pub const ALL: [Self; 4] = [Self::Clingy, Self::Bold, Self::Gluttonous, Self::Curious];

    /// Stable lowercase token used in logs (`play: begin ... trait=<t>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Clingy => "clingy",
            Self::Bold => "bold",
            Self::Gluttonous => "gluttonous",
            Self::Curious => "curious",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == s.trim())
    }
}

static DRAW_SEQ: AtomicU64 = AtomicU64::new(0);

/// OS-backed entropy draw; returns `None` when the platform clock cannot provide a timestamp.
pub fn random_source_available() -> bool {
    SystemTime::now().duration_since(UNIX_EPOCH).is_ok()
}

/// Draw one archetype from OS randomness (never from `uid`).
pub fn random_trait() -> Option<Trait> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64;
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(nanos);
    hasher.write_u64(DRAW_SEQ.fetch_add(1, Ordering::Relaxed));
    let entropy = hasher.finish();
    Some(Trait::ALL[(entropy as usize) % Trait::ALL.len()])
}

/// Declared fallback when no random source is available (strategy from `config/play.json`).
pub fn fallback_trait(cfg: &PlayConfig) -> Trait {
    Trait::parse(&cfg.trait_fallback).unwrap_or(Trait::Clingy)
}

/// Parse persisted `uid -> Trait` entries from `[pet.N]` sections of `bonding.dat`.
pub fn load_traits(text: &str, key: &str) -> BTreeMap<String, Trait> {
    let mut out = BTreeMap::new();
    let mut uid = String::new();
    let mut found_trait: Option<Trait> = None;
    let flush = |out: &mut BTreeMap<String, Trait>, uid: &mut String, t: &mut Option<Trait>| {
        if !uid.is_empty() {
            if let Some(t) = t.take() {
                out.insert(std::mem::take(uid), t);
            }
        }
        uid.clear();
        *t = None;
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut out, &mut uid, &mut found_trait);
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if k == "uid" {
            uid = v.to_owned();
        } else if k == key {
            found_trait = Trait::parse(v);
        }
    }
    flush(&mut out, &mut uid, &mut found_trait);
    out
}

/// Inject or replace the `trait=<key>` line inside the `[pet.N]` section matching `uid`.
/// Returns `None` when the uid has no section in the archive text.
pub fn assign_trait(text: &str, uid: &str, key: &str, trait_type: Trait) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut bounds: Vec<(usize, usize)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.trim().starts_with('[') && line.trim().ends_with(']') {
            if let Some(last) = bounds.last_mut() {
                last.1 = i;
            }
            bounds.push((i, lines.len()));
        }
    }
    let (start, end) = bounds.into_iter().find(|&(start, end)| {
        lines[start + 1..end].iter().any(|line| {
            line.trim().split_once('=')
                .is_some_and(|(k, v)| k.trim() == "uid" && v.trim() == uid)
        })
    })?;
    let key_eq = format!("{key}=");
    let uid_line = lines[start + 1..end].iter().position(|line| {
        line.trim().split_once('=')
            .is_some_and(|(k, v)| k.trim() == "uid" && v.trim() == uid)
    }).map(|i| start + 1 + i);
    let mut out: Vec<String> = lines[..start].iter().map(|line| (*line).to_owned()).collect();
    let mut replaced = false;
    for line in &lines[start..end] {
        if line.trim_start().starts_with(&key_eq) {
            if !replaced {
                out.push(format!("{key}={}", trait_type.key()));
                replaced = true;
            }
        } else {
            out.push((*line).to_owned());

        }
    }
    if !replaced {
        let insert_at = uid_line.map(|i| i + 1).unwrap_or(start).min(end);
        out.insert(insert_at, format!("{key}={}", trait_type.key()));
    }
    out.extend(lines[end..].iter().map(|line| (*line).to_owned()));
    let mut rendered = out.join("\n");
    if text.ends_with('\n') && !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    Some(rendered)
}

/// Re-apply recorded traits onto a freshly rendered `bonding.dat` text.
pub fn reapply_traits(rendered: &str, traits: &BTreeMap<String, Trait>, key: &str) -> String {
    let mut out = rendered.to_owned();
    for (uid, t) in traits {
        if let Some(next) = assign_trait(&out, uid, key, *t) {
            out = next;
        }
    }
    out
}

/// Existing bonding archive in the runtime search path, if any.
pub fn default_bonding_path() -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    dirs.push(std::env::current_dir().unwrap_or_default());
    dirs.into_iter().map(|d| crate::bonding::bonding_path(&d))
        .find(|p| p.is_file())
}

fn save_trait(path: &Path, uid: &str, key: &str, trait_type: Trait) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    let Some(next) = assign_trait(&text, uid, key, trait_type) else { return false };
    write_atomic(path, &next)
}

/// Resolve and persist a companion's personality against a concrete `bonding.dat` path.
/// Used at runtime initialization / recruitment so the trait survives reloads and renames.
pub fn ensure_trait_for(pet: &BondedPet, path: Option<&Path>) -> Trait {
    match path {
        Some(path) => trait_of(pet, Some(path)),
        None => trait_of(pet, default_bonding_path().as_deref()),
    }
}

/// Preserve persisted `[pet.N]` trait lines when `bonding.dat` is re-rendered from a `BondingFile`.
pub fn preserve_traits(path: &Path, rendered: &str) -> String {
    let key = PlayConfig::active().trait_archive_key.as_str();
    let Ok(text) = std::fs::read_to_string(path) else {
        return rendered.to_owned();
    };
    let traits = load_traits(&text, key);
    if traits.is_empty() {
        rendered.to_owned()
    } else {
        reapply_traits(rendered, &traits, key)
    }
}

/// Resolve the companion's personality: persisted archive value first, then one OS-random draw
/// written to `bonding.dat`, then the declared fallback (logged explicitly, never `uid` hashed).
pub fn trait_of(pet: &BondedPet, path: Option<&Path>) -> Trait {
    let cfg = PlayConfig::active();
    let key = cfg.trait_archive_key.as_str();
    if let Some(path) = path {
        if let Ok(text) = std::fs::read_to_string(path) {
            if let Some(t) = load_traits(&text, key).get(&pet.uid) {
                return *t;
            }
        }
        if let Some(t) = random_trait() {
            if save_trait(path, &pet.uid, key, t) {
                log(&format!("companion: trait assigned uid={} trait={} source=random", pet.uid, t.key()));
                return t;
            }
        }
    } else if let Some(t) = random_trait() {
        log(&format!("companion: trait assigned uid={} trait={} source=random", pet.uid, t.key()));
        return t;
    }
    let fallback = fallback_trait(cfg);
    log(&format!(
        "companion: trait random unavailable uid={} fallback={} strategy={}",
        pet.uid, fallback.key(), cfg.trait_fallback_strategy
    ));
    fallback
}

/// Parsed `constraints` blocks of the signed embedded packs, keyed by stable asset id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestConstraints {
    pub by_id: BTreeMap<String, Json>,
}

impl ManifestConstraints {
    pub fn from_embedded() -> Self {
        let mut by_id = BTreeMap::new();
        for raw in EMBEDDED_PACKS {
            if let Ok(root) = Json::parse(raw) {
                if let Some(entries) = root.array("entries") {
                    for entry in entries {
                        if let (Some(id), Some(c)) = (entry.string("id"), entry.get("constraints")) {
                            by_id.insert(id.to_owned(), c.clone());
                        }
                    }
                }
            }
        }
        Self { by_id }
    }

    pub fn from_pack_json(raw: &str) -> Result<Self, AssetError> {
        let root = Json::parse(raw)?;
        let mut by_id = BTreeMap::new();
        for entry in root.array("entries").ok_or(AssetError::SchemaMismatch)? {
            let id = entry.string("id").ok_or(AssetError::SchemaMismatch)?;
            let c = entry.get("constraints").cloned().unwrap_or_default();
            by_id.insert(id.to_owned(), c);
        }
        Ok(Self { by_id })
    }

    pub fn get(&self, id: &str) -> Option<&Json> {
        self.by_id.get(id)
    }

    /// Declared nested map inside one set entry's constraints.
    pub fn nested_map(
        &self,
        entry_id: &str,
        field: &str,
    ) -> Option<&std::collections::BTreeMap<String, Json>> {
        self.get(entry_id)?.get(field)?.as_object()
    }
}

/// All numeric tuning of the companion loop, read from `pets.anim.play.tuning` constraints.
#[derive(Clone, Debug, PartialEq)]
pub struct CompanionTuning {
    pub needs_max: f32,
    pub hunger_decay_milli_per_s: i64,
    pub affection_decay_milli_per_s: i64,
    pub energy_regen_milli_per_s: i64,
    pub energy_decay_milli_per_s: i64,
    pub mood_hungry_below: f32,
    pub mood_lonely_below: f32,
    pub mood_tired_below: f32,
    pub mood_playful_affection_above: f32,
    pub mood_playful_energy_above: f32,
    /// Cumulative within-level XP requirements for levels 1..N.
    pub bond_xp_curve: Vec<u32>,
    pub bond_level_max: u8,
    pub interact_affection_x10: i64,
    pub feed_hunger_x10: i64,
    pub trait_follow_x100: BTreeMap<String, i64>,
    pub trait_reaction_ms: BTreeMap<String, i64>,
    pub trait_hunger_milli: BTreeMap<String, i64>,
    pub outfit_category_play: String,
    pub outfit_category_scene: String,
    pub outfit_category_daily: String,
}

impl CompanionTuning {
    /// Stable set entry ids declared in `assets/anims/pets.embedded.anims.json`.
    pub const TUNING_ID: &'static str = "pets.anim.play.set";
    pub const PLAY_SET_ID: &'static str = "pets.anim.play.set";
    pub const SCENE_SET_ID: &'static str = "pets.anim.scene.set";

    pub fn from_embedded() -> Self {
        Self::from_constraints(&ManifestConstraints::from_embedded())
            .expect("embedded companion tuning must be valid")
    }

    pub fn from_constraints(c: &ManifestConstraints) -> Result<Self, AssetError> {
        let t = c.get(Self::TUNING_ID).and_then(|v| v.get("tuning")).ok_or(AssetError::SchemaMismatch)?;
        let int = |k: &str| t.integer(k).ok_or(AssetError::SchemaMismatch);
        let strg = |k: &str| t.string(k).ok_or(AssetError::SchemaMismatch).map(str::to_owned);
        let map = |k: &str| -> Result<BTreeMap<String, i64>, AssetError> {
            let obj = t.get(k).and_then(Json::as_object).ok_or(AssetError::SchemaMismatch)?;
            let mut out = BTreeMap::new();
            for (name, v) in obj {
                out.insert(name.clone(), v.as_i64().ok_or(AssetError::SchemaMismatch)?);
            }
            Ok(out)
        };
        let curve = t.array("bond_xp_curve")
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|v| v.as_i64().and_then(|n| u32::try_from(n).ok()).ok_or(AssetError::SchemaMismatch))
            .collect::<Result<Vec<_>, _>>()?;
        if curve.is_empty() || t.get("bond_level_max").and_then(Json::as_i64) != Some(curve.len() as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(Self {
            needs_max: int("needs_max")? as f32,
            hunger_decay_milli_per_s: int("hunger_decay_milli_per_s")?,
            affection_decay_milli_per_s: int("affection_decay_milli_per_s")?,
            energy_regen_milli_per_s: int("energy_regen_milli_per_s")?,
            energy_decay_milli_per_s: int("energy_decay_milli_per_s")?,
            mood_hungry_below: int("mood_hungry_below")? as f32,
            mood_lonely_below: int("mood_lonely_below")? as f32,
            mood_tired_below: int("mood_tired_below")? as f32,
            mood_playful_affection_above: int("mood_playful_affection_above")? as f32,
            mood_playful_energy_above: int("mood_playful_energy_above")? as f32,
            bond_xp_curve: curve,
            bond_level_max: int("bond_level_max")? as u8,
            interact_affection_x10: int("interact_affection_x10")?,
            feed_hunger_x10: int("feed_hunger_x10")?,
            trait_follow_x100: map("trait_follow_x100")?,
            trait_reaction_ms: map("trait_reaction_ms")?,
            trait_hunger_milli: map("trait_hunger_milli")?,
            outfit_category_play: strg("outfit_category_play")?,
            outfit_category_scene: strg("outfit_category_scene")?,
            outfit_category_daily: strg("outfit_category_daily")?,
        })
    }
}

/// Behavioural modifiers for one archetype; values come from `CompanionTuning`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraitProfile {
    pub trait_type: Trait,
    pub follow_distance_scale: f32,
    pub reaction_ms: i64,
    pub hunger_rate_milli: i64,
}

impl TraitProfile {
    pub fn of(trait_type: Trait, tuning: &CompanionTuning) -> Self {
        let key = trait_type.key();
        Self {
            trait_type,
            follow_distance_scale: tuning.trait_follow_x100.get(key).copied().unwrap_or(100) as f32 / 100.0,
            reaction_ms: tuning.trait_reaction_ms.get(key).copied().unwrap_or(0),
            hunger_rate_milli: tuning.trait_hunger_milli.get(key).copied().unwrap_or(100),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archetypes_have_stable_lowercase_tokens() {
        assert_eq!(Trait::Clingy.key(), "clingy");
        assert_eq!(Trait::Bold.key(), "bold");
        assert_eq!(Trait::Gluttonous.key(), "gluttonous");
        assert_eq!(Trait::Curious.key(), "curious");
        for t in Trait::ALL {
            assert_eq!(Trait::parse(t.key()), Some(t));
        }
        assert_eq!(Trait::parse("unknown"), None);
    }

    #[test]
    fn random_trait_is_drawn_from_os_entropy_and_covers_all_archetypes() {
        assert!(random_source_available());
        let mut seen = [false; 4];
        for _ in 0..200 {
            let t = random_trait().expect("random source");
            seen[Trait::ALL.iter().position(|x| *x == t).unwrap()] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn trait_is_persisted_in_bonding_dat_and_reused_across_sessions() {
        let cfg = PlayConfig::embedded();
        let text = "[pet.0]\nuid=legacy-1\nname=Rex\n[pet.1]\nuid=pet-0002\nname=Luna\n";
        assert_eq!(load_traits(text, &cfg.trait_archive_key).len(), 0);
        let updated = assign_trait(text, "pet-0002", &cfg.trait_archive_key, Trait::Bold).unwrap();
        assert!(updated.contains("uid=pet-0002\ntrait=bold\n"));
        let traits = load_traits(&updated, &cfg.trait_archive_key);
        assert_eq!(traits.get("pet-0002"), Some(&Trait::Bold));
        assert_eq!(traits.get("legacy-1"), None);
        let replaced = assign_trait(&updated, "pet-0002", &cfg.trait_archive_key, Trait::Curious).unwrap();
        assert_eq!(replaced.matches("trait=").count(), 1);
        assert_eq!(load_traits(&replaced, &cfg.trait_archive_key).get("pet-0002"), Some(&Trait::Curious));
        assert_eq!(assign_trait(text, "missing-uid", &cfg.trait_archive_key, Trait::Bold), None);
    }

    #[test]
    fn trait_of_backfills_archive_once_and_survives_re_render() {
        let dir = std::env::temp_dir().join(format!("pets-trait-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bonding.dat");
        let rendered = "[pet.0]\nuid=archive-1\nname=Rex\n";
        assert!(crate::persist::write_atomic(&path, rendered));
        let pet = crate::bonding::BondedPet::new_world_adopt(
            "archive-1".into(), "Rex".into(), crate::breeds::Species::Dog,
            "boxer".into(), 0, 0, 0,
        );
        let cfg = PlayConfig::embedded();
        let t1 = trait_of(&pet, Some(&path));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("{}={}", cfg.trait_archive_key, t1.key())));
        assert_eq!(load_traits(&text, &cfg.trait_archive_key).get("archive-1"), Some(&t1));
        assert_eq!(trait_of(&pet, Some(&path)), t1, "stable across reloads");
        let re_rendered = reapply_traits(rendered, &load_traits(&text, &cfg.trait_archive_key), &cfg.trait_archive_key);
        assert!(re_rendered.contains(&format!("{}={}", cfg.trait_archive_key, t1.key())));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fallback_trait_is_declared_and_never_uid_hashed() {
        let cfg = PlayConfig::embedded();
        assert_eq!(fallback_trait(&cfg).key(), cfg.trait_fallback);
        assert_eq!(cfg.trait_fallback_strategy, "declared_fallback");
    }

    #[test]
    fn embedded_constraints_parse_without_error() {
        let c = ManifestConstraints::from_embedded();
        assert!(c.get(CompanionTuning::TUNING_ID).and_then(|v| v.get("tuning")).is_some());
        assert!(c.nested_map(CompanionTuning::PLAY_SET_ID, "actions").is_some());
        assert!(c.nested_map(CompanionTuning::PLAY_SET_ID, "tricks").is_some());
        assert!(c.nested_map(CompanionTuning::SCENE_SET_ID, "reactions").is_some());
    }

    #[test]
    fn tuning_is_loaded_from_signed_manifest() {
        let t = CompanionTuning::from_embedded();
        assert_eq!(t.needs_max, 100.0);
        assert_eq!(t.bond_xp_curve.len(), t.bond_level_max as usize);
        assert!(t.bond_xp_curve.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(t.outfit_category_play, "Collar");
        assert_eq!(t.outfit_category_scene, "Vest");
        assert_eq!(t.outfit_category_daily, "Harness");
    }

    #[test]
    fn tuning_rejects_missing_entry() {
        let empty = ManifestConstraints::default();
        assert_eq!(CompanionTuning::from_constraints(&empty), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn trait_profile_reads_manifest_modifiers() {
        let t = CompanionTuning::from_embedded();
        let clingy = TraitProfile::of(Trait::Clingy, &t);
        let bold = TraitProfile::of(Trait::Bold, &t);
        assert!(clingy.follow_distance_scale < bold.follow_distance_scale);
        assert!(clingy.reaction_ms > bold.reaction_ms);
        assert!(TraitProfile::of(Trait::Gluttonous, &t).hunger_rate_milli > bold.hunger_rate_milli);
    }

    #[test]
    fn constraint_lookup_by_field_is_deterministic() {
        let c = ManifestConstraints::from_embedded();
        let actions = c.nested_map(CompanionTuning::PLAY_SET_ID, "actions").unwrap();
        assert_eq!(actions.get("pets.anim.play.sit").and_then(|v| v.string("kind")), Some("sit"));
        assert_eq!(actions.get("pets.anim.play.absent"), None);
    }
}
