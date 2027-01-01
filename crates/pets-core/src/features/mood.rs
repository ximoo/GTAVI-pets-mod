//! F2 emotion and needs loop built on the existing `BondedPet.hunger` / `affection` archive fields.
//!
//! `energy` is a runtime companion state derived when a pet enters play; hunger and affection
//! decay over time, rise on interaction/play, and together with the archetype produce a mood
//! token used by F4 action weighting, F5 scene reactions, F6 outfit linkage and F7 feedback.
//! All rates and thresholds come from [`crate::features::r#trait::CompanionTuning`].

use crate::bonding::BondedPet;
use crate::features::r#trait::{CompanionTuning, Trait, TraitProfile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mood {
    Content,
    Playful,
    Hungry,
    Lonely,
    Tired,
    Alert,
}

impl Mood {
    pub const ALL: [Self; 6] = [
        Self::Content, Self::Playful, Self::Hungry, Self::Lonely, Self::Tired, Self::Alert,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Content => "content",
            Self::Playful => "playful",
            Self::Hungry => "hungry",
            Self::Lonely => "lonely",
            Self::Tired => "tired",
            Self::Alert => "alert",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.key() == s.trim())
    }

    /// Existing translated HUD status key (no new locale strings, no anthropomorphic dialogue).
    pub fn hud_key(self) -> &'static str {
        match self {
            Self::Content => "status_following",
            Self::Playful => "status_petted",
            Self::Hungry => "status_obey_slow",
            Self::Lonely => "status_wait",
            Self::Tired => "status_obey_slow",
            Self::Alert => "status_attacking",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Needs {
    pub hunger: f32,
    pub affection: f32,
    pub energy: f32,
}

impl Needs {
    pub fn from_pet(pet: &BondedPet) -> Self {
        Self {
            hunger: pet.hunger,
            affection: pet.affection,
            energy: pet.affection,
        }
    }

    pub fn clamp(&mut self, max: f32) {
        self.hunger = self.hunger.clamp(0.0, max);
        self.affection = self.affection.clamp(0.0, max);
        self.energy = self.energy.clamp(0.0, max);
    }

    /// Advance one script tick; returns the current mood. Non-finite dt is ignored.
    pub fn tick(
        &mut self,
        dt_seconds: f32,
        trait_type: Trait,
        tuning: &CompanionTuning,
    ) -> Mood {
        if dt_seconds.is_finite() && dt_seconds > 0.0 {
            let profile = TraitProfile::of(trait_type, tuning);
            let hunger_drop = (tuning.hunger_decay_milli_per_s * profile.hunger_rate_milli) as f32
                / 1_000_000.0 * dt_seconds;
            let affection_drop = tuning.affection_decay_milli_per_s as f32 / 1000.0 * dt_seconds;
            let energy_rate = if self.hunger < tuning.mood_hungry_below {
                tuning.energy_decay_milli_per_s
            } else {
                -tuning.energy_regen_milli_per_s
            };
            let energy_delta = energy_rate as f32 / 1000.0 * dt_seconds;
            self.hunger -= hunger_drop;
            self.affection -= affection_drop;
            self.energy -= energy_delta;
            self.clamp(tuning.needs_max);
        }
        self.mood(tuning)
    }

    pub fn mood(&self, tuning: &CompanionTuning) -> Mood {
        if self.hunger < tuning.mood_hungry_below {
            Mood::Hungry
        } else if self.energy < tuning.mood_tired_below {
            Mood::Tired
        } else if self.affection < tuning.mood_lonely_below {
            Mood::Lonely
        } else if self.affection >= tuning.mood_playful_affection_above
            && self.energy >= tuning.mood_playful_energy_above
        {
            Mood::Playful
        } else {
            Mood::Content
        }
    }

    /// Apply a play/command reward expressed in manifest x10 integer units.
    pub fn reward(&mut self, affection_x10: i64, energy_cost_x10: i64, max: f32) {
        self.affection += affection_x10 as f32 / 10.0;
        self.energy -= energy_cost_x10 as f32 / 10.0;
        self.clamp(max);
    }

    pub fn feed(&mut self, hunger_x10: i64, affection_x10: i64, max: f32) {
        self.hunger += hunger_x10 as f32 / 10.0;
        self.affection += affection_x10 as f32 / 10.0;
        self.clamp(max);
    }

    pub fn apply_to_pet(&self, pet: &mut BondedPet) {
        pet.hunger = self.hunger;
        pet.affection = self.affection;
    }
}

/// ASCII telemetry line for F2 mood/needs transitions (no dialogue).
pub fn log_mood(uid: &str, trait_type: Trait, mood: Mood, hunger: f32, affection: f32, energy: f32) -> String {
    format!(
        "companion: mood uid={uid} trait={} mood={} hunger={:.1} affection={:.1} energy={:.1}",
        trait_type.key(), mood.key(), hunger, affection, energy
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonding::RosterState;

    fn pet() -> BondedPet {
        let mut p = BondedPet::new_world_adopt(
            "uid-1".into(), "Rex".into(), crate::breeds::Species::Dog,
            "shepherd".into(), 0, 0, 0,
        );
        p.state = RosterState::Active;
        p
    }

    #[test]
    fn mood_tokens_round_trip() {
        for m in Mood::ALL {
            assert_eq!(Mood::parse(m.key()), Some(m));
        }
        assert_eq!(Mood::parse("none"), None);
        assert_eq!(Mood::Hungry.hud_key(), "status_obey_slow");
        assert_eq!(Mood::Playful.hud_key(), "status_petted");
    }

    #[test]
    fn needs_decay_over_time_and_gluttonous_decays_faster() {
        let t = CompanionTuning::from_embedded();
        let mut a = Needs::from_pet(&pet());
        a.affection = 50.0;
        let mut b = a.clone();
        a.tick(10.0, Trait::Gluttonous, &t);
        b.tick(10.0, Trait::Bold, &t);
        assert!(a.hunger < b.hunger);
        assert!(a.affection < 100.0);
        assert_eq!(a.mood(&t), Mood::Content);
    }

    #[test]
    fn low_hunger_dominates_mood_priority() {
        let t = CompanionTuning::from_embedded();
        let n = Needs { hunger: 10.0, affection: 95.0, energy: 10.0 };
        assert_eq!(n.mood(&t), Mood::Hungry);
    }

    #[test]
    fn low_energy_and_low_affection_select_tired_and_lonely() {
        let t = CompanionTuning::from_embedded();
        assert_eq!(Needs { hunger: 80.0, affection: 80.0, energy: 5.0 }.mood(&t), Mood::Tired);
        assert_eq!(Needs { hunger: 80.0, affection: 5.0, energy: 80.0 }.mood(&t), Mood::Lonely);
    }

    #[test]
    fn high_affection_and_energy_select_playful() {
        let t = CompanionTuning::from_embedded();
        assert_eq!(Needs { hunger: 80.0, affection: 90.0, energy: 90.0 }.mood(&t), Mood::Playful);
    }

    #[test]
    fn reward_and_feed_clamp_to_manifest_maximum() {
        let t = CompanionTuning::from_embedded();
        let mut n = Needs { hunger: 90.0, affection: 90.0, energy: 20.0 };
        n.reward(t.interact_affection_x10, t.energy_decay_milli_per_s, t.needs_max);
        assert!(n.affection <= t.needs_max);
        assert!(n.energy >= 0.0);
        n.feed(t.feed_hunger_x10, t.interact_affection_x10, t.needs_max);
        assert_eq!(n.hunger, t.needs_max);
    }

    #[test]
    fn invalid_delta_does_not_mutate_needs() {
        let t = CompanionTuning::from_embedded();
        let mut n = Needs::from_pet(&pet());
        let before = n.clone();
        for dt in [f32::NAN, f32::INFINITY, -1.0, 0.0] {
            assert_eq!(n.tick(dt, Trait::Bold, &t), before.mood(&t));
            assert_eq!(n, before);
        }
    }

    #[test]
    fn apply_to_pet_writes_archive_fields() {
        let mut p = pet();
        let n = Needs { hunger: 42.5, affection: 77.0, energy: 60.0 };
        n.apply_to_pet(&mut p);
        assert_eq!(p.hunger, 42.5);
        assert_eq!(p.affection, 77.0);
    }

    #[test]
    fn mood_log_is_ascii_telemetry() {
        let line = log_mood("uid-1", Trait::Bold, Mood::Alert, 50.0, 60.0, 70.0);
        assert!(line.contains("trait=bold mood=alert hunger=50.0"));
        assert!(!line.chars().any(|c| c as u32 > 0x7f));
    }
}
