//! Live host for §5.1 递枪. See `super` for the shared seam.
//!
//! Key edge (`HandoverWeapon`, default key `T`) → capability gate → one real weapon read over the
//! corrected 1.0.2.1 nativedb chain → `ATTACH_ENTITY_TO_ENTITY` on the pet bone → on the next
//! script tick, once the pet is within `timing.deliver_distance_cm` of the player,
//! `DETACH_ENTITY` + `SET_CURRENT_PED_WEAPON` + `SET_PED_AMMO_BY_TYPE`. Every native call happens
//! either in `on_action` (script input tick) or in `tick`; `on_disable` only clears local state
//! and the pending release is completed by the following `tick`.

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_weapon::{NativeInvoke, WeaponHost};
use pets_core::api::legacy::interact::{HandoverConfig, HandoverPhase, HandoverState};

#[derive(Clone, Copy)]
struct PendingRelease {
    attached: (u64, u64),
    player: (u64, u64),
    weapon: u64,
    ammo: i32,
}

/// Live controller for §5.1 递枪.
pub struct HandoverLive {
    host: WeaponHost,
    state: HandoverState,
    pending_release: Option<PendingRelease>,
}

impl HandoverLive {
    pub fn new() -> Self {
        Self::from_host(WeaponHost::embedded())
    }

    fn from_host(host: WeaponHost) -> Self {
        Self { host, state: HandoverState::new(), pending_release: None }
    }

    #[cfg(test)]
    fn with_config(cfg: HandoverConfig, invoke: NativeInvoke) -> Self {
        Self::from_host(WeaponHost::with_config(cfg, invoke))
    }

    fn split_lines(joined: &str) -> Vec<String> {
        if joined.is_empty() {
            Vec::new()
        } else {
            joined.split('\n').map(str::to_string).collect()
        }
    }
}

impl LiveFeature for HandoverLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        if !ctx.enabled {
            return Vec::new();
        }
        let Some(pet) = ctx.pet else {
            let mut out = Vec::new();
            if matches!(
                self.state.phase,
                HandoverPhase::Fetch | HandoverPhase::Carry | HandoverPhase::Deliver
            ) {
                if self.state.attached_entity != (0, 0) {
                    self.pending_release = Some(PendingRelease {
                        attached: self.state.attached_entity,
                        player: self.state.player,
                        weapon: self.state.weapon,
                        ammo: self.state.ammo,
                    });
                }
                out.push(format!("interact: handover fail uid={} reason=no_pet", ctx.uid));
                self.state.reset();
            } else {
                out.push(format!("interact: handover fail uid={} reason=no_pet", ctx.uid));
            }
            return out;
        };
        match self.state.phase {
            HandoverPhase::Idle => {}
            HandoverPhase::Done | HandoverPhase::Fail => self.state.reset(),
            _ => return Vec::new(),
        }
        let joined = self.host.begin_live(
            ctx.caps,
            &ctx.species,
            &ctx.uid,
            pet,
            ctx.player,
            ctx.now_ms,
            &mut self.state,
        );
        Self::split_lines(&joined)
    }

    fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(p) = self.pending_release.take() {
            let ok = self.host.release_entity(p.attached, p.player, p.weapon, p.ammo);
            out.push(format!(
                "interact: handover released ent={},{} ok={}",
                p.attached.0, p.attached.1, ok as u8
            ));
            return out;
        }
        if !ctx.enabled {
            return out;
        }
        if !matches!(
            self.state.phase,
            HandoverPhase::Fetch | HandoverPhase::Carry | HandoverPhase::Deliver
        ) {
            return out;
        }
        let swept = self.host.tick(ctx.now_ms, &mut self.state);
        out.extend(Self::split_lines(&swept));
        if self.state.phase != HandoverPhase::Carry {
            return out;
        }
        let Some(pet) = ctx.pet else {
            let before = self.state.logs.len();
            self.state.fail("no_pet");
            out.extend(self.state.logs[before..].iter().cloned());
            return out;
        };
        let distance_cm = self.host.distance_cm(pet, ctx.player);
        if distance_cm <= self.host.cfg.deliver_distance_cm as f32 {
            let joined = self.host.deliver(ctx.now_ms, &mut self.state);
            out.extend(Self::split_lines(&joined));
        }
        out
    }

    fn on_disable(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let active = matches!(
            self.state.phase,
            HandoverPhase::Fetch | HandoverPhase::Carry | HandoverPhase::Deliver
        );
        if active {
            if self.state.attached_entity != (0, 0) {
                self.pending_release = Some(PendingRelease {
                    attached: self.state.attached_entity,
                    player: self.state.player,
                    weapon: self.state.weapon,
                    ammo: self.state.ammo,
                });
            }
            out.push(format!("interact: handover fail uid={} reason=disabled", self.state.uid));
        }
        self.state.reset();
        out
    }

    fn is_active(&self) -> bool {
        matches!(
            self.state.phase,
            HandoverPhase::Fetch | HandoverPhase::Carry | HandoverPhase::Deliver
        ) || self.pending_release.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_abi::natives::{ENTITY, WEAPON};
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_native::NativeResult;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static CUR_WEAPON: RefCell<u64> = const { RefCell::new(0x123456789ABCDEF0) };
        static PLAYER_X: RefCell<f32> = const { RefCell::new(10.0) };
    }

    fn pack_vec3(x: f32, y: f32, z: f32) -> [u64; 4] {
        let lo = x.to_bits() as u64 | ((y.to_bits() as u64) << 32);
        [lo, z.to_bits() as u64, 0, 0]
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        match id {
            WEAPON::GET_CURRENT_PED_WEAPON => {
                let hash = CUR_WEAPON.with(|w| *w.borrow());
                if let Some(p) = args.get(2).copied().filter(|p| *p != 0) {
                    // SAFETY: caller-owned 16-byte aligned stack cell lives across the call.
                    unsafe { *(p as *mut u64) = hash; }
                }
                if let Some(p) = args.get(3).copied().filter(|p| *p != 0) {
                    // SAFETY: second caller-owned aligned scalar cell.
                    unsafe { *(p as *mut u64) = 30; }
                }
                Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
            }
            WEAPON::GET_SELECTED_PED_WEAPON => {
                Some(NativeResult::from_vise_returns(&[CUR_WEAPON.with(|w| *w.borrow()), 0, 0, 0]))
            }
            WEAPON::GET_PED_AMMO_BY_TYPE => Some(NativeResult::from_vise_returns(&[30, 0, 0, 0])),
            WEAPON::GET_WEAPON_OBJECT_FROM_PED
            | WEAPON::GET_CURRENT_PED_WEAPON_ENTITY_INDEX => {
                Some(NativeResult::from_vise_returns(&[11, 22, 0, 0]))
            }
            ENTITY::GET_ENTITY_COORDS => {
                let x = if args[0] == 5 { PLAYER_X.with(|v| *v.borrow()) } else { 0.0 };
                Some(NativeResult::from_vise_returns(&pack_vec3(x, 0.0, 0.0)))
            }
            _ => Some(NativeResult::from_vise_returns(&[1, 0, 0, 0])),
        }
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        CUR_WEAPON.with(|w| *w.borrow_mut() = 0x123456789ABCDEF0);
        PLAYER_X.with(|v| *v.borrow_mut() = 10.0);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn ctx<'a>(caps: &'a CapabilityTable, pet: Option<(u64, u64)>, species: &str, now_ms: u64) -> LiveCtx<'a> {
        LiveCtx {
            now_ms,
            player: (5, 6),
            pet,
            species: species.to_string(),
            uid: "u1".to_string(),
            name: "Rex".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn live() -> HandoverLive {
        HandoverLive::with_config(HandoverConfig::embedded(), recorder)
    }

    #[test]
    fn full_chain_emits_four_design_lines_and_native_sequence() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        let out = h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        assert_eq!(out, vec![
            "interact: handover begin uid=u1 weapon=0x123456789ABCDEF0 ammo=30".to_string(),
            "interact: handover attached ent=11,22 bone=0".to_string(),
        ]);
        assert!(h.is_active());
        assert_eq!(hashes(), vec![
            WEAPON::GET_CURRENT_PED_WEAPON,
            WEAPON::GET_SELECTED_PED_WEAPON,
            WEAPON::GET_PED_AMMO_BY_TYPE,
            WEAPON::GET_WEAPON_OBJECT_FROM_PED,
            ENTITY::ATTACH_ENTITY_TO_ENTITY,
        ]);
        // Pet is 10 m away: tick stays in Carry and only reads coords.
        assert!(h.tick(&ctx(&caps, Some((3, 4)), "dog", 1100)).is_empty());
        assert!(h.is_active());
        PLAYER_X.with(|v| *v.borrow_mut() = 1.0);
        let out = h.tick(&ctx(&caps, Some((3, 4)), "dog", 1200));
        assert_eq!(out, vec![
            "interact: handover delivered to=5,6 ammo=30".to_string(),
            "interact: handover done ok=1".to_string(),
        ]);
        assert!(!h.is_active());
        assert_eq!(hashes()[5..], [
            ENTITY::GET_ENTITY_COORDS,
            ENTITY::GET_ENTITY_COORDS,
            ENTITY::GET_ENTITY_COORDS,
            ENTITY::GET_ENTITY_COORDS,
            ENTITY::DETACH_ENTITY,
            WEAPON::SET_CURRENT_PED_WEAPON,
            WEAPON::SET_PED_AMMO_BY_TYPE,
        ]);
        let calls = recorded();
        let len_of = |id: u64| calls.iter().find(|(h, _)| *h == id).map(|(_, a)| a.len()).unwrap();
        assert_eq!(len_of(WEAPON::GET_CURRENT_PED_WEAPON), 5);
        assert_eq!(len_of(WEAPON::GET_SELECTED_PED_WEAPON), 2);
        assert_eq!(len_of(WEAPON::GET_PED_AMMO_BY_TYPE), 3);
        assert_eq!(len_of(WEAPON::GET_WEAPON_OBJECT_FROM_PED), 2);
        assert_eq!(len_of(ENTITY::ATTACH_ENTITY_TO_ENTITY), 14);
        assert_eq!(len_of(ENTITY::DETACH_ENTITY), 4);
        assert_eq!(len_of(WEAPON::SET_CURRENT_PED_WEAPON), 8);
        assert_eq!(len_of(WEAPON::SET_PED_AMMO_BY_TYPE), 5);
        assert_eq!(len_of(ENTITY::GET_ENTITY_COORDS), 3);
    }

    #[test]
    fn no_pet_logs_fail_without_any_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        let out = h.on_action(&ctx(&caps, None, "dog", 1000));
        assert_eq!(out, vec!["interact: handover fail uid=u1 reason=no_pet".to_string()]);
        assert!(hashes().is_empty());
        assert!(!h.is_active());
        assert!(h.tick(&ctx(&caps, None, "dog", 1100)).is_empty());
        assert!(hashes().is_empty());
    }

    #[test]
    fn empty_weapon_never_attaches_or_creates_ghost() {
        reset();
        CUR_WEAPON.with(|w| *w.borrow_mut() = 0);
        let caps = CapabilityTable::embedded();
        let mut h = live();
        let out = h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        assert_eq!(out, vec!["interact: handover fail uid=u1 reason=no_weapon".to_string()]);
        assert!(!hashes().contains(&ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(!hashes().contains(&WEAPON::SET_CURRENT_PED_WEAPON));
        assert!(!hashes().contains(&ENTITY::DETACH_ENTITY));
        assert!(!h.is_active());
    }

    #[test]
    fn capability_denied_species_calls_no_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        let out = h.on_action(&ctx(&caps, Some((3, 4)), "cat", 1000));
        assert_eq!(out, vec![
            "capability: denied species=cat action=fetch_weapon reason=no_fetch_weapon".to_string(),
            "interact: handover fail uid=u1 reason=no_fetch_weapon".to_string(),
        ]);
        assert!(hashes().is_empty());
        assert!(!h.is_active());
    }

    #[test]
    fn carry_timeout_fails_in_tick_without_ok_1() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        let out = h.tick(&ctx(&caps, Some((3, 4)), "dog", 7100));
        assert_eq!(out, vec!["interact: handover fail uid=u1 reason=deliver_timeout".to_string()]);
        assert!(!h.is_active());
        assert!(!out.iter().any(|l| l.contains("ok=1")));
    }

    #[test]
    fn deliver_native_failure_never_logs_ok_1() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        PLAYER_X.with(|v| *v.borrow_mut() = 1.0);
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ENTITY::DETACH_ENTITY));
        let out = h.tick(&ctx(&caps, Some((3, 4)), "dog", 1200));
        assert!(out.iter().any(|l| l.contains("reason=deliver_timeout")));
        assert!(!out.iter().any(|l| l.contains("ok=1")));
        assert!(!out.iter().any(|l| l.starts_with("interact: handover delivered")));
    }

    #[test]
    fn on_disable_is_native_free_and_next_tick_completes_release() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        let before = hashes().len();
        let out = h.on_disable();
        assert_eq!(out, vec!["interact: handover fail uid=u1 reason=disabled".to_string()]);
        assert_eq!(hashes().len(), before, "on_disable must not call natives");
        assert!(h.is_active(), "pending release keeps the feature active");
        let mut disabled = ctx(&caps, Some((3, 4)), "dog", 1100);
        disabled.enabled = false;
        let out = h.tick(&disabled);
        assert_eq!(out, vec!["interact: handover released ent=11,22 ok=1".to_string()]);
        assert_eq!(hashes()[before..], [
            ENTITY::DETACH_ENTITY,
            WEAPON::SET_CURRENT_PED_WEAPON,
            WEAPON::SET_PED_AMMO_BY_TYPE,
        ]);
        assert!(!h.is_active());
        assert!(h.tick(&disabled).is_empty());
    }

    #[test]
    fn next_press_after_done_starts_a_clean_attempt() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut h = live();
        h.on_action(&ctx(&caps, Some((3, 4)), "dog", 1000));
        PLAYER_X.with(|v| *v.borrow_mut() = 1.0);
        h.tick(&ctx(&caps, Some((3, 4)), "dog", 1200));
        assert!(!h.is_active());
        PLAYER_X.with(|v| *v.borrow_mut() = 10.0);
        let out = h.on_action(&ctx(&caps, Some((3, 4)), "dog", 2000));
        assert_eq!(out.len(), 2);
        assert!(out[0].starts_with("interact: handover begin uid=u1"));
        assert!(h.is_active());
    }
}
