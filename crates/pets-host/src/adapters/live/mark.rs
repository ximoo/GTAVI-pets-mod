//! Live host for §5.6/§2.5 标记敌人. See `super` for the shared seam.
//!
//! Key edge (`MarkEnemy`) → capability gate (`StealthMark`) → observation of the peds around
//! the live pet (`PED::GET_PED_NEARBY_PEDS`, `ENTITY::GET_ENTITY_COORDS` /
//! `ENTITY::GET_ENTITY_HEADING`, `PED::IS_PED_DEAD_OR_DYING`, `ENTITY::GET_ENTITY_HEALTH`,
//! `PED::IS_ANY_HOSTILE_PED_NEAR_POINT`) → shared `features/mark::evaluate` selection
//! (distance / cone / cooldown / alive-hostile / dedup) → `MarkHost::apply`, the real
//! tag / discoverable chain declared in `config/mark.json`. While that chain is unconfirmed
//! nothing is written and no substitute marker is ever drawn; failures always log `ok=0`.
//!
//! Bird-view linkage (`§5.6`) shares no state with `BirdLive`: `MarkLive` asks the game
//! `CAMERA::IS_GAMEPLAY_CAM_RENDERING()`. While the bird script camera renders, the gameplay
//! camera does not, so the same real marking chain also emits
//! `bird_view: mark target=<a,b> ok=<0|1> view=bird_fpv`. Both live files only meet in the
//! pure `features/mark` / `features/birdview` core modules.

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_mark::{MarkHost, NativeInvoke};
use pets_core::api::legacy::birdview;
use pets_core::api::legacy::capability::{self, Action};
use pets_core::api::legacy::mark::{self, MarkConfig, MarkState};

/// Live controller for §5.6/§2.5 标记敌人.
pub struct MarkLive {
    cfg: MarkConfig,
    host: MarkHost,
    state: MarkState,
}

impl Default for MarkLive {
    fn default() -> Self {
        Self::new()
    }
}

impl MarkLive {
    pub fn new() -> Self {
        Self::from_host(MarkHost::embedded())
    }

    fn from_host(host: MarkHost) -> Self {
        let cfg = host.cfg.clone();
        Self { cfg, host, state: MarkState::default() }
    }

    #[cfg(test)]
    fn with_config(cfg: MarkConfig, invoke: NativeInvoke) -> Self {
        Self::from_host(MarkHost::with_config(cfg, invoke))
    }

    fn reason_of(&self, target: (u64, u64)) -> Option<&'static str> {
        let attempt = self.state.last_attempt.as_ref().filter(|a| a.target == target)?;
        if attempt.ok {
            None
        } else {
            Some(attempt.reason)
        }
    }

    fn ok_of(&self, target: (u64, u64)) -> bool {
        self.state.last_attempt.as_ref().is_some_and(|a| a.target == target && a.ok)
    }
}

impl LiveFeature for MarkLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        if !ctx.enabled {
            return Vec::new();
        }
        // Capability gate first: a denied species never triggers even a read-only native.
        let cap = capability::allow(ctx.caps, &ctx.species, Action::StealthMark);
        if !cap.allowed {
            return vec![
                cap.log_line(&ctx.species, Action::StealthMark),
                mark::log_result(&ctx.name, (0, 0), false, cap.reason),
            ];
        }
        // Marking is performed by the live pet (cat prowling on foot, or the bird in its
        // shared first-person view); without a live pet there is nothing to observe from.
        let Some(pet) = ctx.pet else {
            return vec![mark::log_result(&ctx.name, (0, 0), false, "no_pet")];
        };

        // Recompute bird-view status from the game: no script cam (bird view) renders means
        // the gameplay camera renders normally.
        let bird_fpv = self.host.gameplay_cam_rendering() == Some(false);
        let candidates = self.host.probe(pet, ctx.player, Some(pet));
        let decision = mark::evaluate(
            ctx.caps, &self.cfg, &self.state, &ctx.name, &ctx.species, &candidates, ctx.now_ms,
        );

        let mut out = Vec::new();
        if let Some(target) = decision.target {
            let stealth_line = self.host.apply(&ctx.name, &target, ctx.now_ms, &mut self.state);
            let ok = self.ok_of(target.ent);
            let reason = self.reason_of(target.ent);
            // Same line order as `BirdViewController::mark`: bird-view line first, then the
            // shared stealth line, only while a script camera is actually rendering.
            if bird_fpv {
                out.push(birdview::mark_log(target.ent, ok, reason));
            }
            out.push(stealth_line);
        } else {
            let probe_ent = candidates.iter()
                .filter(|t| t.valid_coords())
                .min_by(|a, b| a.distance_cm.total_cmp(&b.distance_cm))
                .map(|t| t.ent)
                .unwrap_or((0, 0));
            out.extend(decision.logs.iter().cloned());
            if bird_fpv {
                out.push(birdview::mark_log(probe_ent, false, Some(decision.reason)));
            }
        }
        out
    }

    fn tick(&mut self, _ctx: &LiveCtx<'_>) -> Vec<String> {
        // Marking is a one-edge synchronous transaction; nothing is held across frames.
        Vec::new()
    }

    fn on_disable(&mut self) -> Vec<String> {
        // Local-only cleanup: dedup set and cooldown belong to the enabled session.
        self.state = MarkState::default();
        Vec::new()
    }

    fn is_active(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_abi::limits::NEARBY_PED_ENTRY_SIZE;
    use pets_abi::natives::{
        CAMERA::IS_GAMEPLAY_CAM_RENDERING,
        ENTITY::{GET_ENTITY_COORDS, GET_ENTITY_HEADING, GET_ENTITY_HEALTH},
        ENTITY::{_ADD_ENTITY_TAG, _HAS_ENTITY_TAG},
        PED::{GET_PED_NEARBY_PEDS, IS_ANY_HOSTILE_PED_NEAR_POINT, IS_PED_DEAD_OR_DYING},
        PLAYER::{_MARK_DISCOVERABLE_DISCOVERED, _MARK_DISCOVERABLE_KNOWN},
    };
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_native::NativeResult;
    use std::cell::RefCell;

    const PET: (u64, u64) = (0x1234, 0x5678);
    const PLAYER: (u64, u64) = (5, 6);
    const ENEMY: (u64, u64) = (0xAAAA, 0xBBBB);
    const ENEMY_TEXT: &str = "43690,48059";

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static NEARBY_LIST: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static HOSTILE: RefCell<bool> = const { RefCell::new(true) };
        static GAMEPLAY_CAM: RefCell<bool> = const { RefCell::new(true) };
        static HAS_TAG_CALLS: RefCell<u32> = const { RefCell::new(0) };
    }

    fn ped_list(peds: &[(u64, u64)]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x28 + peds.len() * 16];
        bytes[0x08..0x0c].copy_from_slice(&(peds.len() as u32).to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&(peds.len() as u32 + 4).to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&(NEARBY_PED_ENTRY_SIZE as u32).to_le_bytes());
        for (i, &(a, b)) in peds.iter().enumerate() {
            let o = 0x28 + i * 16;
            bytes[o..o + 8].copy_from_slice(&a.to_le_bytes());
            bytes[o + 8..o + 16].copy_from_slice(&b.to_le_bytes());
        }
        bytes
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if id == GET_PED_NEARBY_PEDS {
            let list = NEARBY_LIST.with(|l| l.borrow().as_ptr() as usize as u64);
            if let Some(slot) = args.get(2) {
                // SAFETY: the caller passed `&mut list` as `args[2]`.
                unsafe { *(*slot as usize as *mut u64) = list };
            }
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == GET_ENTITY_COORDS {
            let (x, y) = match (args[0], args[1]) {
                (a, b) if (a, b) == ENEMY => (0.0f32, 5.0f32),
                _ => (0.0f32, 0.0f32),
            };
            let xy = (x.to_bits() as u64) | ((y.to_bits() as u64) << 32);
            return Some(NativeResult::from_vise_returns(&[xy, 0, 0, 0]));
        }
        if id == GET_ENTITY_HEADING {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == GET_ENTITY_HEALTH {
            return Some(NativeResult::from_vise_returns(&[100, 0, 0, 0]));
        }
        if id == IS_PED_DEAD_OR_DYING {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == IS_ANY_HOSTILE_PED_NEAR_POINT {
            let h = HOSTILE.with(|h| *h.borrow());
            return Some(NativeResult::from_vise_returns(&[h as u64, 0, 0, 0]));
        }
        if id == IS_GAMEPLAY_CAM_RENDERING {
            let r = GAMEPLAY_CAM.with(|g| *g.borrow());
            return Some(NativeResult::from_vise_returns(&[r as u64, 0, 0, 0]));
        }
        if id == _HAS_ENTITY_TAG {
            let n = HAS_TAG_CALLS.with(|c| {
                let v = *c.borrow() + 1;
                *c.borrow_mut() = v;
                v
            });
            // First call is the pre-check (tag absent); the later call is the read-back.
            return Some(NativeResult::from_vise_returns(&[((n > 1) as u64), 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset(peds: &[(u64, u64)], hostile: bool, gameplay_cam: bool) {
        RECORDED.with(|r| r.borrow_mut().clear());
        let list = ped_list(peds);
        NEARBY_LIST.with(|l| *l.borrow_mut() = list);
        HOSTILE.with(|h| *h.borrow_mut() = hostile);
        GAMEPLAY_CAM.with(|g| *g.borrow_mut() = gameplay_cam);
        HAS_TAG_CALLS.with(|c| *c.borrow_mut() = 0);
    }

    fn hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn count(id: u64) -> usize {
        hashes().iter().filter(|h| **h == id).count()
    }

    fn ctx<'a>(
        caps: &'a CapabilityTable,
        pet: Option<(u64, u64)>,
        species: &str,
        now_ms: u64,
    ) -> LiveCtx<'a> {
        LiveCtx {
            now_ms,
            player: PLAYER,
            pet,
            species: species.to_string(),
            uid: "u1".to_string(),
            name: "Mimi".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn confirmed_cfg() -> MarkConfig {
        let mut cfg = MarkConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    fn live(cfg: MarkConfig) -> MarkLive {
        MarkLive::with_config(cfg, recorder)
    }

    #[test]
    fn capability_denied_species_is_native_free_even_under_bird_view() {
        reset(&[ENEMY], true, false);
        let caps = CapabilityTable::embedded();
        let mut m = live(MarkConfig::embedded());
        let out = m.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out, vec![
            "capability: denied species=dog action=stealth_mark reason=no_stealth_mark".to_string(),
            "stealth: mark pet=Mimi target=0,0 ok=0 reason=no_stealth_mark".to_string(),
        ]);
        assert!(hashes().is_empty(), "denial must not call any native");
        assert!(!m.is_active());
    }

    #[test]
    fn missing_live_pet_refuses_without_any_native() {
        reset(&[ENEMY], true, false);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let out = m.on_action(&ctx(&caps, None, "cat", 1000));
        assert_eq!(out, vec!["stealth: mark pet=Mimi target=0,0 ok=0 reason=no_pet".to_string()]);
        assert!(hashes().is_empty());
    }

    #[test]
    fn unconfirmed_shipped_chain_never_writes_and_never_claims_ok_1() {
        reset(&[ENEMY], true, true);
        let caps = CapabilityTable::embedded();
        let mut m = live(MarkConfig::embedded());
        let out = m.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(out, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=0 reason=signature_unconfirmed"
        )]);
        assert!(!out.iter().any(|l| l.contains("ok=1")));
        assert!(!out.iter().any(|l| l.starts_with("bird_view:")));
        // Observation reads happened, but zero tag / discoverable writes were dispatched.
        assert!(count(GET_PED_NEARBY_PEDS) == 1);
        assert_eq!(count(_ADD_ENTITY_TAG), 0);
        assert_eq!(count(_MARK_DISCOVERABLE_KNOWN), 0);
        assert_eq!(count(_MARK_DISCOVERABLE_DISCOVERED), 0);
        assert_eq!(count(_HAS_ENTITY_TAG), 0);
    }

    #[test]
    fn unconfirmed_chain_under_bird_view_logs_both_lines_with_failure_reason() {
        reset(&[ENEMY], true, false);
        let caps = CapabilityTable::embedded();
        let mut m = live(MarkConfig::embedded());
        let out = m.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec![
            format!("bird_view: mark target={ENEMY_TEXT} ok=0 view=bird_fpv reason=signature_unconfirmed"),
            format!("stealth: mark pet=Mimi target={ENEMY_TEXT} ok=0 reason=signature_unconfirmed"),
        ]);
        assert_eq!(count(_ADD_ENTITY_TAG), 0);
        assert_eq!(count(_HAS_ENTITY_TAG), 0);
    }

    #[test]
    fn bird_view_is_recomputed_from_script_cam_state_and_marks_through_real_chain() {
        reset(&[ENEMY], true, false);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let out = m.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec![
            format!("bird_view: mark target={ENEMY_TEXT} ok=1 view=bird_fpv"),
            format!("stealth: mark pet=Mimi target={ENEMY_TEXT} ok=1"),
        ]);
        let h = hashes();
        // Bird-view/script-cam state is recomputed first, from the game itself.
        assert_eq!(h[0], IS_GAMEPLAY_CAM_RENDERING);
        assert_eq!(&h[h.len() - 5..], &[
            _HAS_ENTITY_TAG, _ADD_ENTITY_TAG, _MARK_DISCOVERABLE_KNOWN,
            _MARK_DISCOVERABLE_DISCOVERED, _HAS_ENTITY_TAG,
        ]);
        assert_eq!(count(_ADD_ENTITY_TAG), 1);
    }

    #[test]
    fn cat_marking_outside_bird_view_has_no_bird_line_and_respects_cooldown_and_dedup() {
        reset(&[ENEMY], true, true);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let first = m.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(first, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=1"
        )]);
        assert!(!first.iter().any(|l| l.starts_with("bird_view:")));
        assert_eq!(count(_ADD_ENTITY_TAG), 1);

        // Inside the 1200 ms cooldown: rejected before any tag write.
        let cooling = m.on_action(&ctx(&caps, Some(PET), "cat", 1500));
        assert_eq!(cooling, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=0 reason=cooldown"
        )]);
        assert_eq!(count(_ADD_ENTITY_TAG), 1);

        // After the cooldown the already-tagged enemy is deduplicated, never re-tagged.
        let tagged = m.on_action(&ctx(&caps, Some(PET), "cat", 5000));
        assert_eq!(tagged, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=0 reason=already_tagged"
        )]);
        assert_eq!(count(_ADD_ENTITY_TAG), 1);
    }

    #[test]
    fn non_hostile_ped_is_rejected_without_any_tag_write() {
        reset(&[ENEMY], false, true);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let out = m.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(out, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=0 reason=not_hostile"
        )]);
        assert_eq!(count(_ADD_ENTITY_TAG), 0);
        assert_eq!(count(_MARK_DISCOVERABLE_KNOWN), 0);
    }

    #[test]
    fn on_disable_clears_local_dedup_state_without_natives() {
        reset(&[ENEMY], true, true);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let out = m.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert!(out[0].contains("ok=1"));
        let before = hashes().len();
        assert!(m.on_disable().is_empty());
        assert_eq!(hashes().len(), before, "on_disable must stay local-only");
        assert!(!m.is_active());
        HAS_TAG_CALLS.with(|c| *c.borrow_mut() = 0);
        // Fresh enabled session: the same enemy can be marked again after the cooldown.
        let again = m.on_action(&ctx(&caps, Some(PET), "cat", 5000));
        assert_eq!(again, vec![format!(
            "stealth: mark pet=Mimi target={ENEMY_TEXT} ok=1"
        )]);
        assert_eq!(count(_ADD_ENTITY_TAG), 2);
    }

    #[test]
    fn empty_nearby_list_logs_no_candidates_without_writes() {
        reset(&[], true, true);
        let caps = CapabilityTable::embedded();
        let mut m = live(confirmed_cfg());
        let out = m.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(out, vec!["stealth: mark pet=Mimi target=0,0 ok=0 reason=no_candidates".to_string()]);
        assert_eq!(count(_ADD_ENTITY_TAG), 0);
    }
}
