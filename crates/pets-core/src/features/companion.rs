//! Companion loop orchestration: F3 bond growth, F5 scene reactions, F6 outfit linkage and
//! F7 feedback layer (design §4).
//!
//! Every decision reads the data-driven capability matrix via `capability::allow`, manifests via
//! `AssetProvider` / `PetOutfitProvider` and [`CompanionTuning`]. No species `if` branch, no
//! hardcoded native hash, no anthropomorphic dialogue: feedback is a short translated status
//! plus ASCII telemetry containing the companion's free-form name.

use std::path::Path;

use crate::bonding::BondedPet;
use crate::features::capability::{self, Action, CapabilityState};
use crate::features::mood::{Mood, Needs};
use crate::features::r#trait::{CompanionTuning, ManifestConstraints, Trait};
use crate::hud::HudState;
use crate::i18n::{tr, Language};
use crate::ports::AssetProvider;
use crate::ports_assets::PetOutfitProvider;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BondAward {
    pub gain: u32,
    pub level_before: u8,
    pub level_after: u8,
    pub xp_before: u8,
    pub xp_after: u8,
    pub leveled_up: bool,
}

/// F3: add XP to the existing archive fields using the manifest XP curve.
pub fn grant_bond_xp(pet: &mut BondedPet, gain: u32, tuning: &CompanionTuning) -> BondAward {
    let level_before = pet.bond_level.min(tuning.bond_level_max);
    let xp_before = pet.bond_xp;
    let mut level = level_before;
    let mut remaining = u32::from(xp_before).saturating_add(gain);
    while level < tuning.bond_level_max {
        let need = tuning.bond_xp_curve[level as usize];
        if remaining < need {
            break;
        }
        remaining -= need;
        level += 1;
    }
    if level >= tuning.bond_level_max {
        remaining = tuning.bond_xp_curve[tuning.bond_xp_curve.len() - 1];
    }
    pet.bond_level = level;
    pet.bond_xp = remaining.min(u8::MAX as u32) as u8;
    BondAward {
        gain,
        level_before,
        level_after: level,
        xp_before,
        xp_after: pet.bond_xp,
        leveled_up: level > level_before,
    }
}

pub fn log_bond_up(uid: &str, name: &str, level: u8) -> String {
    format!("companion: bond up uid={uid} name={name} level={level}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SceneEvent {
    EnterVehicle,
    ExitVehicle,
    EnterInterior,
    Gunshot,
    Explosion,
    OtherDog,
    ShopPass,
}

impl SceneEvent {
    pub const ALL: [Self; 7] = [
        Self::EnterVehicle, Self::ExitVehicle, Self::EnterInterior, Self::Gunshot,
        Self::Explosion, Self::OtherDog, Self::ShopPass,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::EnterVehicle => "enter_vehicle",
            Self::ExitVehicle => "exit_vehicle",
            Self::EnterInterior => "enter_interior",
            Self::Gunshot => "gunshot",
            Self::Explosion => "explosion",
            Self::OtherDog => "other_dog",
            Self::ShopPass => "shop_pass",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.key() == s.trim())
    }

    /// Capability checked before a scene reaction; data-driven, never a species branch.
    pub fn required_capability(self) -> Option<Action<'static>> {
        match self {
            Self::EnterInterior => Some(Action::EnterInterior),
            Self::Gunshot => Some(Action::Attack),
            _ => None,
        }
    }

    fn hud_key(self, denied: bool) -> &'static str {
        if denied {
            return "status_staying";
        }
        match self {
            Self::EnterVehicle => "status_vehicle",
            Self::ExitVehicle => "status_following",
            Self::EnterInterior => "status_following",
            Self::Gunshot | Self::Explosion | Self::OtherDog => "status_attacking",
            Self::ShopPass => "status_petted",
        }
    }
}

/// F6 result: declared category + candidate native look id, gated by `Action::WearOutfit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitLink {
    pub category: String,
    pub outfit_id: Option<String>,
    pub verified: bool,
    pub reason: &'static str,
    pub log: String,
}

impl OutfitLink {
    pub fn denied(decision: &capability::Decision, species: &str, category: &str) -> Self {
        Self {
            category: category.to_owned(),
            outfit_id: None,
            verified: false,
            reason: decision.reason,
            log: decision.log_line(species, Action::WearOutfit),
        }
    }
}

/// Choose a declared outfit category from mood/scene (mapping itself from tuning JSON).
pub fn outfit_category(
    mood: Mood,
    scene: Option<SceneEvent>,
    tuning: &CompanionTuning,
) -> String {
    let is_play = mood == Mood::Playful
        || matches!(scene, Some(SceneEvent::ShopPass | SceneEvent::OtherDog));
    let is_scene = matches!(
        scene,
        Some(SceneEvent::Gunshot | SceneEvent::Explosion | SceneEvent::EnterInterior)
    );
    if is_play {
        tuning.outfit_category_play.clone()
    } else if is_scene {
        tuning.outfit_category_scene.clone()
    } else {
        tuning.outfit_category_daily.clone()
    }
}

/// F6: link mood/scene to a native look entry; unverified entries are reported as such.
pub fn resolve_outfit_link<S: CapabilityState + ?Sized>(
    state: &S,
    outfits: &dyn PetOutfitProvider,
    species: &str,
    mood: Mood,
    scene: Option<SceneEvent>,
    tuning: &CompanionTuning,
) -> OutfitLink {
    let category = outfit_category(mood, scene, tuning);
    let decision = capability::allow(state, species, Action::WearOutfit);
    if !decision.allowed {
        return OutfitLink::denied(&decision, species, &category);
    }
    let mut candidate = None;
    for view in outfits.outfit_catalog() {
        if !view.entry.enabled || !view.species.iter().any(|s| s == species) {
            continue;
        }
        if view.category.key() == category && view.verified {
            candidate = Some((view.id.to_owned(), true));
            break;
        }
        if view.category.key() == category && candidate.is_none() {
            candidate = Some((view.id.to_owned(), false));
        }
    }
    let (outfit_id, verified) = candidate.unwrap_or((String::new(), false));
    let log = format!(
        "companion: outfit link species={species} category={category} id={} verified={}",
        if outfit_id.is_empty() { "none" } else { &outfit_id },
        u8::from(verified)
    );
    OutfitLink { category, outfit_id: if outfit_id.is_empty() { None } else { Some(outfit_id) }, verified, reason: "declared", log }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneReaction {
    pub scene: SceneEvent,
    pub trait_type: Trait,
    pub mood: Mood,
    pub anim_hash: Option<u64>,
    pub anim_ok: bool,
    pub anim_reason: &'static str,
    pub audio_key: Option<String>,
    pub audio_hash: Option<u64>,
    pub denied_capability: Option<String>,
    pub hud_key: &'static str,
    pub logs: Vec<String>,
    pub outfit_link: OutfitLink,
}

/// F5: pick a manifest-declared reaction for a world event under the capability matrix.
/// `native_play_ok` is a real native playback success receipt; without `t3_verified`,
/// `t4_verified` and that receipt the animation is reported as `ok=0 reason=anim_unverified`
/// and never grants XP.
pub fn react_to_scene<S: CapabilityState + ?Sized>(
    state: &S,
    provider: &dyn AssetProvider,
    outfits: &dyn PetOutfitProvider,
    constraints: &ManifestConstraints,
    species: &str,
    scene: SceneEvent,
    trait_type: Trait,
    mood: Mood,
    tuning: &CompanionTuning,
    native_play_ok: bool,
) -> SceneReaction {
    let mut denied_capability = None;
    let mut logs = Vec::new();
    if let Some(action) = scene.required_capability() {
        let decision = capability::allow(state, species, action);
        if !decision.allowed {
            let line = decision.log_line(species, action);
            logs.push(line.clone());
            denied_capability = Some(line);
        }
    }
    let reaction = constraints.nested_map(CompanionTuning::SCENE_SET_ID, "reactions")
        .and_then(|map| map.get(scene.key()));
    let set_t3 = constraints.get(CompanionTuning::SCENE_SET_ID)
        .and_then(|c| c.boolean("t3_verified")).unwrap_or(false);
    let (anim_hash, audio_key, audio_hash, t3_verified, t4_verified) = match reaction {
        Some(c) => {
            let anim_hash = c.string("anim_hash")
                .and_then(crate::features::play::parse_manifest_hash64);
            let audio_key = c.string("audio_key").map(str::to_owned);
            let audio_hash = audio_key.as_deref().and_then(|key| {
                crate::features::play::audio_hash_for(provider, constraints, key)
            });
            (
                anim_hash,
                audio_key,
                audio_hash,
                c.boolean("t3_verified").unwrap_or(set_t3),
                c.boolean("t4_verified").unwrap_or(false),
            )
        }
        None => (None, None, None, set_t3, false),
    };
    let anim_ok = anim_hash.is_some() && t3_verified && t4_verified && native_play_ok;
    let anim_reason = if anim_ok { "verified" } else { "anim_unverified" };
    let hud_key = scene.hud_key(denied_capability.is_some());
    let mut reaction_mood = mood;
    if matches!(scene, SceneEvent::Gunshot | SceneEvent::Explosion | SceneEvent::OtherDog) {
        reaction_mood = Mood::Alert;
    }
    match anim_hash {
        Some(h) if anim_ok => logs.push(format!(
            "companion: scene event={} trait={} mood={} anim=0x{h:016X} ok=1",
            scene.key(), trait_type.key(), reaction_mood.key()
        )),
        Some(h) => logs.push(format!(
            "companion: scene event={} trait={} mood={} anim=0x{h:016X} ok=0 reason={anim_reason}",
            scene.key(), trait_type.key(), reaction_mood.key()
        )),
        None => logs.push(format!(
            "companion: scene event={} trait={} mood={} anim=none ok=0 reason={anim_reason}",
            scene.key(), trait_type.key(), reaction_mood.key()
        )),
    }
    let outfit_link = resolve_outfit_link(state, outfits, species, reaction_mood, Some(scene), tuning);
    logs.push(outfit_link.log.clone());
    SceneReaction {
        scene,
        trait_type,
        mood: reaction_mood,
        anim_hash,
        anim_ok,
        anim_reason,
        audio_key,
        audio_hash,
        denied_capability,
        hud_key,
        logs,
        outfit_link,
    }
}

/// F7: short, non-dialogue feedback keyed by the companion's free-form name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanionFeedback {
    pub pet_name: String,
    pub trait_type: Trait,
    pub mood: Mood,
    /// `None` when no archive level is available; never fabricated as `0`.
    pub bond_level: Option<u8>,
    pub hud_key: &'static str,
    pub audio_key: Option<String>,
    pub log: String,
}

impl CompanionFeedback {
    pub fn new(
        name: &str,
        trait_type: Trait,
        mood: Mood,
        bond_level: u8,
        hud_key: &'static str,
        audio_key: Option<String>,
    ) -> Self {
        Self::from_archive(Some(name), trait_type, mood, Some(bond_level), hud_key, audio_key)
    }

    /// Build feedback from the `BondedPet` archive; missing name or level stays `unknown`.
    pub fn from_archive(
        name: Option<&str>,
        trait_type: Trait,
        mood: Mood,
        bond_level: Option<u8>,
        hud_key: &'static str,
        audio_key: Option<String>,
    ) -> Self {
        let pet_name = name.filter(|s| !s.trim().is_empty()).unwrap_or("unknown").to_owned();
        let bond = bond_level.map(|b| b.to_string()).unwrap_or_else(|| "unknown".to_owned());
        let log = format!(
            "companion: feedback pet={pet_name} trait={} mood={} bond={bond} audio={} hud={hud_key}",
            trait_type.key(),
            mood.key(),
            audio_key.as_deref().unwrap_or("none")
        );
        Self {
            pet_name,
            trait_type,
            mood,
            bond_level,
            hud_key,
            audio_key,
            log,
        }
    }

    pub fn hud_label(&self, lang: Language) -> String {
        tr(lang, self.hud_key).to_owned()
    }

    pub fn apply_to_hud(&self, hud: &mut HudState, lang: Language) -> bool {
        crate::hud::hud_apply_companion_feedback(hud, &self.hud_label(lang), false)
    }
}

/// Runtime aggregate of F1/F2/F3 for one companion; `BondedPet` remains the archive truth.
#[derive(Clone, Debug, PartialEq)]
pub struct CompanionState {
    pub uid: String,
    pub name: Option<String>,
    pub bond_level: Option<u8>,
    pub trait_type: Trait,
    pub needs: Needs,
    pub mood: Mood,
    pub last_scene: Option<SceneEvent>,
    pub feedback: Option<CompanionFeedback>,
}

impl CompanionState {
    pub fn from_pet(pet: &BondedPet) -> Self {
        Self::from_pet_in(pet, crate::features::r#trait::default_bonding_path().as_deref())
    }

    /// Build runtime companion state against an explicit `bonding.dat` path (runtime single truth).
    pub fn from_pet_in(pet: &BondedPet, path: Option<&Path>) -> Self {
        let trait_type = crate::features::r#trait::ensure_trait_for(pet, path);
        let needs = Needs::from_pet(pet);
        let tuning = CompanionTuning::from_embedded();
        let mood = needs.mood(&tuning);
        Self {
            uid: pet.uid.clone(),
            name: (!pet.name.trim().is_empty()).then(|| pet.name.clone()),
            bond_level: Some(pet.bond_level),
            trait_type,
            needs,
            mood,
            last_scene: None,
            feedback: None,
        }
    }

    /// Refresh the archive-backed name and level from a `BondedPet` / `BondingFile` entry.
    pub fn sync_from_pet(&mut self, pet: &BondedPet) {
        self.name = (!pet.name.trim().is_empty()).then(|| pet.name.clone());
        self.bond_level = Some(pet.bond_level);
    }

    pub fn tick(&mut self, dt_seconds: f32, tuning: &CompanionTuning) -> Mood {
        self.mood = self.needs.tick(dt_seconds, self.trait_type, tuning);
        self.mood
    }

    pub fn on_bond_award(&mut self, pet: &BondedPet, award: &BondAward) -> Option<CompanionFeedback> {
        let hud_key = if award.leveled_up { "bond_up_fmt" } else { self.mood.hud_key() };
        self.sync_from_pet(pet);
        let feedback = CompanionFeedback::from_archive(
            self.name.as_deref(), self.trait_type, self.mood, self.bond_level, hud_key, None,
        );
        self.feedback = Some(feedback.clone());
        Some(feedback)
    }

    pub fn on_scene(&mut self, reaction: &SceneReaction) -> CompanionFeedback {
        self.mood = reaction.mood;
        self.last_scene = Some(reaction.scene);
        let feedback = CompanionFeedback::from_archive(
            self.name.as_deref(),
            self.trait_type,
            self.mood,
            self.bond_level,
            reaction.hud_key,
            reaction.audio_key.clone(),
        );
        self.feedback = Some(feedback.clone());
        feedback
    }

    /// Refresh from the archive before building scene feedback (single truth: `BondingFile`).
    pub fn on_scene_with_pet(&mut self, pet: &BondedPet, reaction: &SceneReaction) -> CompanionFeedback {
        self.sync_from_pet(pet);
        self.on_scene(reaction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::TestPorts;
    use crate::breeds::Species;
    use crate::features::assets::AssetCatalog;
    use crate::features::capability::CapabilityTable;
    use crate::features::mood::Mood;

    fn pet() -> BondedPet {
        BondedPet::new_world_adopt("uid-c1".into(), "Rex".into(), Species::Dog, "boxer".into(), 0, 0, 0)
    }

    #[test]
    fn xp_curve_levels_up_and_carries_remainder() {
        let mut p = pet();
        let t = CompanionTuning::from_embedded();
        let award = grant_bond_xp(&mut p, 25, &t);
        assert!(award.leveled_up);
        assert_eq!(award.level_after, 1);
        assert_eq!(p.bond_xp, 5);
        assert_eq!(p.bond_level, 1);
        let second = grant_bond_xp(&mut p, 50, &t);
        assert!(second.leveled_up);
        assert_eq!(p.bond_level, 2);
        assert_eq!(p.bond_xp, 5);
    }

    #[test]
    fn xp_curve_caps_at_manifest_max_level() {
        let mut p = pet();
        let t = CompanionTuning::from_embedded();
        grant_bond_xp(&mut p, 1000, &t);
        assert_eq!(p.bond_level, t.bond_level_max);
        assert_eq!(u32::from(p.bond_xp), t.bond_xp_curve[t.bond_xp_curve.len() - 1]);
        let award = grant_bond_xp(&mut p, 50, &t);
        assert!(!award.leveled_up);
        assert_eq!(p.bond_level, t.bond_level_max);
    }

    #[test]
    fn log_bond_up_is_ascii_with_name() {
        assert_eq!(log_bond_up("uid", "Rex", 2), "companion: bond up uid=uid name=Rex level=2");
    }

    #[test]
    fn scene_events_have_stable_tokens_and_capabilities() {
        for e in SceneEvent::ALL {
            assert_eq!(SceneEvent::parse(e.key()), Some(e));
        }
        assert_eq!(SceneEvent::EnterInterior.required_capability(), Some(Action::EnterInterior));
        assert_eq!(SceneEvent::Gunshot.required_capability(), Some(Action::Attack));
        assert_eq!(SceneEvent::ShopPass.required_capability(), None);
    }

    #[test]
    fn scene_reaction_resolves_anim_and_audio_from_manifests() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        let reaction = react_to_scene(
            &table, &ports, &catalog, &constraints, "dog", SceneEvent::Gunshot,
            Trait::Bold, Mood::Content, &t, false,
        );
        assert_eq!(reaction.mood, Mood::Alert);
        assert!(reaction.anim_hash.is_some());
        assert_eq!(reaction.audio_key.as_deref(), Some("pets.audio.bark"));
        assert!(reaction.audio_hash.is_some());
        assert!(reaction.denied_capability.is_none());
        assert!(reaction.logs.iter().any(|l| l.starts_with("companion: scene event=gunshot")));
    }

    #[test]
    fn interior_scene_reports_capability_denial_without_species_branch() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        let reaction = react_to_scene(
            &table, &ports, &catalog, &constraints, "bird", SceneEvent::EnterInterior,
            Trait::Curious, Mood::Content, &t, false,
        );
        assert_eq!(
            reaction.denied_capability.as_deref(),
            Some("capability: denied species=bird action=enter_interior reason=no_interior")
        );
        assert_eq!(reaction.hud_key, "status_staying");
    }

    #[test]
    fn gunshot_reaction_for_no_attack_species_logs_capability_denial() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        let reaction = react_to_scene(
            &table, &ports, &catalog, &constraints, "horse", SceneEvent::Gunshot,
            Trait::Bold, Mood::Content, &t, false,
        );
        assert_eq!(
            reaction.denied_capability.as_deref(),
            Some("capability: denied species=horse action=attack reason=no_attack")
        );
    }

    #[test]
    fn outfit_category_follows_mood_and_scene_from_tuning() {
        let t = CompanionTuning::from_embedded();
        assert_eq!(outfit_category(Mood::Playful, None, &t), "Collar");
        assert_eq!(outfit_category(Mood::Content, Some(SceneEvent::Gunshot), &t), "Vest");
        assert_eq!(outfit_category(Mood::Content, None, &t), "Harness");
    }

    #[test]
    fn outfit_link_is_denied_for_species_without_wear_outfit() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let t = CompanionTuning::from_embedded();
        let link = resolve_outfit_link(&table, &catalog, "cat", Mood::Playful, None, &t);
        assert_eq!(link.outfit_id, None);
        assert_eq!(link.reason, "no_outfit_label");
        assert!(link.log.starts_with("capability: denied species=cat action=wear_outfit"));
    }

    #[test]
    fn outfit_link_reports_unverified_native_look_honestly() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let t = CompanionTuning::from_embedded();
        let link = resolve_outfit_link(&table, &catalog, "dog", Mood::Content, None, &t);
        assert_eq!(link.category, "Harness");
        // All native looks are t5_verified=false, so none may be claimed verified.
        assert!(!link.verified);
        assert!(link.log.contains("verified=0"));
    }

    #[test]
    fn feedback_is_ascii_telemetry_and_updates_hud_status() {
        let mut p = pet();
        let t = CompanionTuning::from_embedded();
        let award = grant_bond_xp(&mut p, 10, &t);
        let mut cs = CompanionState::from_pet(&p);
        let fb = cs.on_bond_award(&p, &award).expect("feedback");
        assert!(fb.log.contains("pet=Rex"));
        assert!(!fb.log.chars().any(|c| c as u32 > 0x7f));
        assert_eq!(fb.log, format!("companion: feedback pet=Rex trait={} mood={} bond=0 audio=none hud={}",
            cs.trait_type.key(), cs.mood.key(), cs.mood.hud_key()));
        let mut hud = HudState::new();
        hud.present = true;
        assert!(fb.apply_to_hud(&mut hud, Language::En));
        assert!(!hud.status_label.is_empty());
    }

    #[test]
    fn companion_state_tick_updates_mood_from_needs() {
        let mut p = pet();
        p.hunger = 10.0;
        let mut cs = CompanionState::from_pet(&p);
        let t = CompanionTuning::from_embedded();
        assert_eq!(cs.tick(1.0, &t), Mood::Hungry);
        assert_eq!(cs.needs.mood(&t), Mood::Hungry);
    }

    #[test]
    fn scene_feedback_uses_reaction_audio_and_hud_key() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        let reaction = react_to_scene(
            &table, &ports, &catalog, &constraints, "dog", SceneEvent::Gunshot,
            Trait::Bold, Mood::Content, &t, false,
        );
        let mut cs = CompanionState::from_pet(&pet());
        let fb = cs.on_scene(&reaction);
        assert_eq!(fb.audio_key.as_deref(), Some("pets.audio.bark"));
        assert_eq!(fb.hud_key, "status_attacking");
        assert_eq!(cs.mood, Mood::Alert);
        assert!(fb.log.contains("pet=Rex") && fb.log.contains("bond=0"));
        assert!(!fb.log.contains("uid-c1"));
    }

    #[test]
    fn scene_feedback_reads_real_name_and_bond_level_from_archive() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        let reaction = react_to_scene(
            &table, &ports, &catalog, &constraints, "dog", SceneEvent::Gunshot,
            Trait::Bold, Mood::Content, &t, false,
        );
        let mut p = pet();
        p.name = "小白".to_owned();
        p.bond_level = 2;
        let mut cs = CompanionState::from_pet(&p);
        let fb = cs.on_scene_with_pet(&p, &reaction);
        assert_eq!(fb.pet_name, "小白");
        assert_eq!(fb.bond_level, Some(2));
        assert!(fb.log.contains("pet=小白") && fb.log.contains("bond=2"));
        assert!(!fb.log.contains("bond=0"));
    }

    #[test]
    fn scene_feedback_does_not_fabricate_name_or_level_without_archive() {
        let mut cs = CompanionState::from_pet(&pet());
        cs.name = None;
        cs.bond_level = None;
        let reaction = SceneReaction {
            scene: SceneEvent::ShopPass,
            trait_type: Trait::Bold,
            mood: Mood::Content,
            anim_hash: None,
            anim_ok: false,
            anim_reason: "anim_unverified",
            audio_key: None,
            audio_hash: None,
            denied_capability: None,
            hud_key: "status_petted",
            logs: Vec::new(),
            outfit_link: OutfitLink::denied(
                &capability::allow(&CapabilityTable::embedded(), "dog", Action::WearOutfit),
                "dog", "Harness",
            ),
        };
        let fb = cs.on_scene(&reaction);
        assert_eq!(fb.pet_name, "unknown");
        assert_eq!(fb.bond_level, None);
        assert!(fb.log.contains("pet=unknown") && fb.log.contains("bond=unknown"));
        assert!(!fb.log.contains("uid-c1"));
    }

    #[test]
    fn scene_anim_is_unverified_without_manifest_flags_and_native_receipt() {
        let table = CapabilityTable::embedded();
        let catalog = AssetCatalog::load_embedded();
        let constraints = ManifestConstraints::from_embedded();
        let mut ports = TestPorts::default();
        ports.assets = catalog.catalog().to_vec();
        let t = CompanionTuning::from_embedded();
        for native_ok in [false, true] {
            let reaction = react_to_scene(
                &table, &ports, &catalog, &constraints, "dog", SceneEvent::Gunshot,
                Trait::Bold, Mood::Content, &t, native_ok,
            );
            assert!(!reaction.anim_ok, "manifest t3/t4 are false");
            assert_eq!(reaction.anim_reason, "anim_unverified");
            assert!(reaction.logs.iter().any(|l| l.contains("ok=0 reason=anim_unverified")));
            assert!(!reaction.logs.iter().any(|l| l.contains("ok=1")));
        }
    }
}
