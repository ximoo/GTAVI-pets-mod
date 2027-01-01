//! Wildlife recruiting : weaken a wild animal first, then calm it with repeated holds.
//!
//! Pure state machine: the pet tick feeds a [`WildObs`] snapshot and maps the returned
//! [`WildAction`] onto prompts, toasts and the existing adoption path.

use crate::config::Config;
use crate::i18n::Language;
use crate::pet::{Ped, PromptSpec};

/// Prompt key shown while the animal is still hostile or not yet subdued.
pub const PROMPT_KEY_WEAKEN: &str = "prompt_wild_weaken";
/// Prompt key shown while the animal can be calmed with a hold.
pub const PROMPT_KEY_TAME: &str = "prompt_wild_tame";

/// Tuning snapshot for the taming loop, taken from `Config`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WildTuning {
    pub hits: u8,
    pub hold_ms: u32,
    pub cooldown_ms: u32,
    pub weaken_frac: f32,
}

impl Default for WildTuning {
    fn default() -> Self {
        Self { hits: 3, hold_ms: 900, cooldown_ms: 600, weaken_frac: 0.35 }
    }
}

impl WildTuning {
    pub fn from_config(c: &Config) -> Self {
        Self {
            hits: c.wild_tame_hits.clamp(1, 10) as u8,
            hold_ms: c.wild_tame_hold_ms,
            cooldown_ms: c.wild_tame_cooldown_ms,
            weaken_frac: c.wild_weaken_frac,
        }
    }
}

/// Read-only view of the wild candidate's game state for the stage-1 check.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct WildSnapshot {
    pub alive: bool,
    pub hostile: bool,
    pub ragdoll: bool,
    pub writhe: bool,
    pub hp: i32,
    pub max_hp: i32,
}

/// Stage 1: an animal is subdued when it is alive, not fighting the player, and either
/// knocked down (ragdoll), writhing, or below the health threshold.
pub fn subdued(snap: &WildSnapshot, weaken_frac: f32) -> bool {
    if !snap.alive || snap.hostile {
        return false;
    }
    if snap.ragdoll || snap.writhe {
        return true;
    }
    snap.max_hp > 0 && snap.hp > 0 && snap.hp as f32 <= snap.max_hp as f32 * weaken_frac
}

/// Per-candidate taming progress; carried on `Pet.wild_tame`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TameState {
    pub ped: Ped,
    pub hits: u8,
    pub last_hit_at: u64,
}

/// One tick's observation of the wild candidate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WildObs {
    pub ped: Ped,
    pub usable: bool,
    pub subdued: bool,
    pub in_hold_range: bool,
    pub can_interact: bool,
    pub held_ms: u32,
    pub latch: bool,
    pub now_ms: u64,
}

/// Result of one state-machine tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WildAction {
    None,
    HintWeaken,
    Hold { hits: u8, progress_0_1000: u16 },
    Cooldown { hits: u8 },
    Hit { hits: u8 },
    Adopt,
}

pub fn step(st: &mut TameState, obs: &WildObs, tune: &WildTuning) -> WildAction {
    if st.ped != obs.ped {
        *st = TameState { ped: obs.ped, hits: 0, last_hit_at: 0 };
    }
    if !obs.usable {
        st.hits = 0;
        st.last_hit_at = 0;
        return WildAction::None;
    }
    if !obs.subdued {
        st.hits = 0;
        st.last_hit_at = 0;
        return WildAction::HintWeaken;
    }
    if !obs.in_hold_range || !obs.can_interact {
        return WildAction::None;
    }
    let need = tune.hits.max(1);
    let cooling = st.last_hit_at != 0
        && obs.now_ms.saturating_sub(st.last_hit_at) < u64::from(tune.cooldown_ms);
    if cooling {
        return WildAction::Cooldown { hits: st.hits };
    }
    let hold = tune.hold_ms.max(1);
    if obs.held_ms >= hold && !obs.latch {
        if st.hits < need {
            st.hits += 1;
            st.last_hit_at = obs.now_ms;
            if st.hits >= need {
                return WildAction::Adopt;
            }
            return WildAction::Hit { hits: st.hits };
        }
        return WildAction::Adopt;
    }
    let held = u64::from(obs.held_ms.min(hold));
    let progress = (held * 1000 / u64::from(hold)).min(1000) as u16;
    WildAction::Hold { hits: st.hits, progress_0_1000: progress }
}

/// `PromptSpec` for an action, `None` when nothing should be shown.
pub fn prompt_for(lang: Language, action: WildAction, tune: &WildTuning) -> Option<PromptSpec> {
    let total = tune.hits.max(1);
    match action {
        WildAction::None | WildAction::Adopt => None,
        WildAction::HintWeaken => Some(PromptSpec {
            key: PROMPT_KEY_WEAKEN,
            text: hint_label(lang).to_string(),
            progress_0_1000: 0,
            hold_ms: 0,
        }),
        WildAction::Hold { hits, progress_0_1000 } => Some(PromptSpec {
            key: PROMPT_KEY_TAME,
            text: prompt_tame_text(lang, hits, total),
            progress_0_1000,
            hold_ms: tune.hold_ms,
        }),
        WildAction::Cooldown { hits } | WildAction::Hit { hits } => Some(PromptSpec {
            key: PROMPT_KEY_TAME,
            text: prompt_tame_text(lang, hits, total),
            progress_0_1000: 0,
            hold_ms: tune.hold_ms,
        }),
    }
}

pub fn species_label(lang: Language) -> &'static str {
    match lang {
        Language::Tr => "Vahşi Hayvan",
        Language::En => "Wildlife",
        Language::Zh => "野生动物",
    }
}

pub fn no_outfit_label(lang: Language) -> &'static str {
    match lang {
        Language::Tr => "kullanılabilir yok",
        Language::En => "none available",
        Language::Zh => "无可用外观",
    }
}

pub fn hint_label(lang: Language) -> &'static str {
    match lang {
        Language::Tr => "Vahşi hayvan — önce onu zayıflat ya da yere ser",
        Language::En => "Wild animal — weaken or knock it down first",
        Language::Zh => "野兽仍有攻击性：先将其击倒或削弱",
    }
}

pub fn prompt_tame_text(lang: Language, done: u8, total: u8) -> String {
    match lang {
        Language::Tr => format!("Sakinleştirmek için E / X basılı tut ({done} / {total})"),
        Language::En => format!("Hold E / X to calm it ({done} / {total})"),
        Language::Zh => format!("按住 E / X 安抚（{done} / {total}）"),
    }
}

pub fn calm_label(lang: Language, done: u8, total: u8) -> String {
    match lang {
        Language::Tr => format!("Sakinleştirme ({done} / {total})"),
        Language::En => format!("Calming ({done} / {total})"),
        Language::Zh => format!("安抚（{done} / {total}）"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ped(n: u64) -> Ped {
        Ped::new(n, 1)
    }

    fn snap(alive: bool, hostile: bool, ragdoll: bool, writhe: bool, hp: i32, max_hp: i32) -> WildSnapshot {
        WildSnapshot { alive, hostile, ragdoll, writhe, hp, max_hp }
    }

    fn obs(p: Ped) -> WildObs {
        WildObs {
            ped: p,
            usable: true,
            subdued: true,
            in_hold_range: true,
            can_interact: true,
            held_ms: 0,
            latch: false,
            now_ms: 10_000,
        }
    }

    #[test]
    fn subdued_requires_alive_and_not_hostile() {
        let dead = snap(false, false, true, true, 0, 100);
        let hostile = snap(true, true, true, true, 10, 100);
        assert!(!subdued(&dead, 0.35));
        assert!(!subdued(&hostile, 0.35));
    }

    #[test]
    fn subdued_by_ragdoll_writhe_or_health() {
        let healthy = snap(true, false, false, false, 90, 100);
        assert!(!subdued(&healthy, 0.35));
        assert!(subdued(&snap(true, false, true, false, 90, 100), 0.35));
        assert!(subdued(&snap(true, false, false, true, 90, 100), 0.35));
        assert!(subdued(&snap(true, false, false, false, 35, 100), 0.35));
        assert!(!subdued(&snap(true, false, false, false, 36, 100), 0.35));
        // Zero health is death, never subdued.
        assert!(!subdued(&snap(true, false, false, false, 0, 100), 0.35));
        // Missing max health cannot trigger the health branch.
        assert!(!subdued(&snap(true, false, false, false, 1, 0), 0.35));
    }

    #[test]
    fn three_hits_adopt() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState::default();
        let mut at = 1_000u64;
        for round in 1..=3u8 {
            let o = WildObs { held_ms: tune.hold_ms, now_ms: at, ..obs(p) };
            let a = step(&mut st, &o, &tune);
            assert_eq!(st.ped, p);
            assert_eq!(st.hits, round);
            if round < 3 {
                assert_eq!(a, WildAction::Hit { hits: round });
            } else {
                assert_eq!(a, WildAction::Adopt);
            }
            at += u64::from(tune.cooldown_ms) + 1;
        }
        assert_eq!(st.hits, 3);
    }

    #[test]
    fn hold_progress_and_release_keeps_hits() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState::default();
        let o = WildObs { held_ms: 300, now_ms: 1_000, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Hold { hits: 0, progress_0_1000: 333 });
        let o = WildObs { held_ms: 899, now_ms: 1_500, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Hold { hits: 0, progress_0_1000: 998 });
        // Held long enough: one hit.
        let o = WildObs { held_ms: 900, now_ms: 2_000, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Hit { hits: 1 });
        // Releasing mid-hold after the cooldown: hits stay, progress restarts.
        let o = WildObs { held_ms: 200, now_ms: 3_000, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Hold { hits: 1, progress_0_1000: 222 });
        assert_eq!(st.hits, 1);
    }

    #[test]
    fn hostile_again_clears_hits_and_hints() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState { ped: p, hits: 2, last_hit_at: 500 };
        let o = WildObs { subdued: false, now_ms: 2_000, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::HintWeaken);
        assert_eq!(st.hits, 0);
        assert_eq!(st.last_hit_at, 0);
    }

    #[test]
    fn switch_target_resets_progress() {
        let tune = WildTuning::default();
        let mut st = TameState { ped: ped(1), hits: 2, last_hit_at: 100 };
        let o = WildObs { held_ms: 100, now_ms: 5_000, ..obs(ped(2)) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Hold { hits: 0, progress_0_1000: 111 });
        assert_eq!(st.ped, ped(2));
        assert_eq!(st.hits, 0);
    }

    #[test]
    fn out_of_range_or_cannot_interact_hides_prompt_but_keeps_hits() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState { ped: p, hits: 2, last_hit_at: 100 };
        let far = WildObs { in_hold_range: false, now_ms: 9_000, ..obs(p) };
        assert_eq!(step(&mut st, &far, &tune), WildAction::None);
        assert_eq!(st.hits, 2);
        let blocked = WildObs { can_interact: false, now_ms: 9_000, ..obs(p) };
        assert_eq!(step(&mut st, &blocked, &tune), WildAction::None);
        assert_eq!(st.hits, 2);
        // Back in range after the cooldown: still two hits, can finish.
        let o = WildObs { held_ms: 900, now_ms: 9_100, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::Adopt);
    }

    #[test]
    fn unusable_target_clears_everything() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState { ped: p, hits: 2, last_hit_at: 100 };
        let o = WildObs { usable: false, now_ms: 5_000, ..obs(p) };
        assert_eq!(step(&mut st, &o, &tune), WildAction::None);
        assert_eq!(st.hits, 0);
        assert_eq!(st.last_hit_at, 0);
    }

    #[test]
    fn cooldown_blocks_extra_hits() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState { ped: p, hits: 1, last_hit_at: 1_000 };
        let early = WildObs { held_ms: 900, now_ms: 1_000 + u64::from(tune.cooldown_ms) - 1, ..obs(p) };
        assert_eq!(step(&mut st, &early, &tune), WildAction::Cooldown { hits: 1 });
        assert_eq!(st.hits, 1);
        let ready = WildObs { held_ms: 900, now_ms: 1_000 + u64::from(tune.cooldown_ms), ..obs(p) };
        assert_eq!(step(&mut st, &ready, &tune), WildAction::Hit { hits: 2 });
    }

    #[test]
    fn latch_prevents_repeat_without_release() {
        let p = ped(7);
        let tune = WildTuning::default();
        let mut st = TameState { ped: p, hits: 1, last_hit_at: 500 };
        let held = WildObs { held_ms: 5_000, latch: true, now_ms: 5_000, ..obs(p) };
        assert_eq!(step(&mut st, &held, &tune), WildAction::Hold { hits: 1, progress_0_1000: 1000 });
        assert_eq!(st.hits, 1);
        // Release clears the latch; the next hold counts.
        let released = WildObs { held_ms: 900, latch: false, now_ms: 5_100, ..obs(p) };
        assert_eq!(step(&mut st, &released, &tune), WildAction::Hit { hits: 2 });
    }

    #[test]
    fn tuning_from_config_clamps_hits() {
        let mut c = Config::default();
        c.wild_tame_hits = 0;
        assert_eq!(WildTuning::from_config(&c).hits, 1);
        c.wild_tame_hits = 99;
        assert_eq!(WildTuning::from_config(&c).hits, 10);
        c.wild_tame_hits = 4;
        c.wild_tame_hold_ms = 1_234;
        c.wild_tame_cooldown_ms = 321;
        c.wild_weaken_frac = 0.5;
        let t = WildTuning::from_config(&c);
        assert_eq!(t, WildTuning { hits: 4, hold_ms: 1_234, cooldown_ms: 321, weaken_frac: 0.5 });
    }

    #[test]
    fn prompt_for_maps_actions() {
        let tune = WildTuning::default();
        for lang in [Language::En, Language::Tr, Language::Zh] {
            assert!(prompt_for(lang, WildAction::None, &tune).is_none());
            assert!(prompt_for(lang, WildAction::Adopt, &tune).is_none());

            let hint = prompt_for(lang, WildAction::HintWeaken, &tune).expect("hint prompt");
            assert_eq!(hint.key, PROMPT_KEY_WEAKEN);
            assert_eq!(hint.progress_0_1000, 0);
            assert_eq!(hint.hold_ms, 0);
            assert!(!hint.text.is_empty());

            let hold = prompt_for(lang, WildAction::Hold { hits: 1, progress_0_1000: 500 }, &tune)
                .expect("hold prompt");
            assert_eq!(hold.key, PROMPT_KEY_TAME);
            assert_eq!(hold.progress_0_1000, 500);
            assert_eq!(hold.hold_ms, tune.hold_ms);
            assert!(hold.text.contains("E / X"), "{}", hold.text);
            assert!(hold.text.contains("1 / 3"), "{}", hold.text);

            for action in [WildAction::Cooldown { hits: 2 }, WildAction::Hit { hits: 2 }] {
                let p = prompt_for(lang, action, &tune).expect("tame prompt");
                assert_eq!(p.key, PROMPT_KEY_TAME);
                assert_eq!(p.progress_0_1000, 0);
                assert_eq!(p.hold_ms, tune.hold_ms);
                assert!(p.text.contains("2 / 3"), "{}", p.text);
            }

            assert!(!species_label(lang).is_empty());
            assert!(!no_outfit_label(lang).is_empty());
            assert!(!calm_label(lang, 1, 3).is_empty());
        }
        assert_eq!(species_label(Language::Zh), "野生动物");
        assert_eq!(species_label(Language::En), "Wildlife");
        assert_eq!(no_outfit_label(Language::Zh), "无可用外观");
        assert!(calm_label(Language::Zh, 2, 3).contains("2 / 3"));
    }
}
