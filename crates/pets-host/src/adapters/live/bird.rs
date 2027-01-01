//! Live host for §5.6 飞鸟第一人称视野. See `super` for the shared seam.
//!
//! Key edge (`BirdViewToggle`) → capability gate (`ShareFirstPersonView`, plus the
//! reload-scoped disable after a failed restore) → live-subject probes
//! (`ENTITY::IS_ENTITY_DEAD`, `ENTITY::_GET_IS_BIRD`) → gameplay FOV snapshot
//! (`CAMERA::GET_GAMEPLAY_CAM_FOV`) → `features/birdview` controller → `CameraHost` chain
//! (`CAMERA::CREATE_CAMERA`, `ATTACH_CAM_TO_PED_BONE`, `SET_CAM_FOV`, `RENDER_SCRIPT_CAMS`)
//! → `Exiting` restore chain (`STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP`, `SET_CAM_FOV`,
//! `DESTROY_CAM`). All argument cells and the exit timeout come from `config/birdview.json`.
//!
//! Every script tick while `Active` watches the forced-exit conditions: toggle key again,
//! pet released / died, companion or protagonist change, player or pet inside an interior
//! or vehicle, pause menu open, window unfocused and the native first-person aim camera.
//! `on_disable` only records that a restore is pending; the following `tick` (even while
//! `enabled == false`) performs the real native release. If the restore never succeeds the
//! controller times out, logs `bird_view: restore failed reason=<...>` and disables the
//! capability until reload; [`BirdLive::release_pending`] keeps retrying the declared exit
//! chain from the script tick so the player is never left inside the bird camera.

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_camera::CameraHost;
use pets_core::api::legacy::birdview::{
    BirdSubject, BirdViewHost, BirdViewState, BirdViewController, ExitConditions, ExitReason,
    ViewSnapshot,
};
use pets_core::api::legacy::capability::Action;

/// Live controller for §5.6 飞鸟第一人称视野.
pub struct BirdLive {
    ctrl: BirdViewController,
    host: CameraHost,
    /// Set by `on_disable` while a session exists; the next script tick restores the camera.
    needs_restore: bool,
    /// Player entity observed when the session entered; a change forces `Exiting`.
    player: Option<(u64, u64)>,
    /// Snapshot of the entered session, kept for the post-timeout release watchdog.
    release_snapshot: Option<ViewSnapshot>,
}

impl Default for BirdLive {
    fn default() -> Self {
        Self::new()
    }
}

impl BirdLive {
    pub fn new() -> Self {
        Self::from_host(BirdViewController::embedded(), CameraHost::embedded())
    }

    fn from_host(ctrl: BirdViewController, host: CameraHost) -> Self {
        Self { ctrl, host, needs_restore: false, player: None, release_snapshot: None }
    }

    #[cfg(test)]
    fn with_config(
        cfg: pets_core::api::legacy::birdview::BirdViewConfig,
        mark_cfg: pets_core::api::legacy::mark::MarkConfig,
        invoke: crate::adapters::vise_camera::NativeInvoke,
    ) -> Self {
        let host = CameraHost::with_config(cfg.clone(), mark_cfg, invoke);
        Self::from_host(BirdViewController::with_config(cfg), host)
    }

    /// Native liveness / bird probes. Only allowed when the camera plan signature is
    /// confirmed; an unconfirmed plan may not call any native, so the subject stays invalid
    /// and `enter` refuses it without touching the game.
    fn observe_subject(&self, ctx: &LiveCtx<'_>, pet: (u64, u64)) -> BirdSubject {
        let (alive, is_bird) = if self.host.signature_confirmed() {
            (self.host.probe_dead(pet) == Some(false), self.host.probe_is_bird(pet) == Some(true))
        } else {
            (false, false)
        };
        BirdSubject {
            uid: ctx.uid.clone(),
            species: ctx.species.clone(),
            ent: pet,
            alive,
            is_bird,
        }
    }

    /// Clear per-session bookkeeping once the controller is closed and the host has really
    /// released its camera. Leaves `release_snapshot` in place while the host still believes
    /// a script camera exists (post-timeout watchdog).
    fn settle(&mut self) {
        if self.ctrl.state == BirdViewState::Closed {
            self.needs_restore = false;
            self.player = None;
            if !self.host.script_cams_active() {
                self.release_snapshot = None;
            }
        }
    }

    /// Post-timeout watchdog: the controller has given up (Closed + `disabled_until_reload`)
    /// while the host still believes a script camera was created / rendering. Keep issuing
    /// the declared exit chain once per script tick until the camera is really released, then
    /// report recovery. Never re-enters and never touches global post-FX / pause-menu state.
    fn release_pending(&mut self) -> Vec<String> {
        if self.ctrl.state != BirdViewState::Closed || !self.host.script_cams_active() {
            return Vec::new();
        }
        let Some(snapshot) = self.release_snapshot else {
            return Vec::new();
        };
        if self.host.restore(&self.ctrl.cfg, &snapshot) {
            self.release_snapshot = None;
            return vec!["bird_view: release recovered restored=1".to_string()];
        }
        Vec::new()
    }

    fn exit_conditions(&self, ctx: &LiveCtx<'_>) -> ExitConditions {
        let mut cond = ExitConditions {
            pause_menu_open: ctx.ui_open,
            window_unfocused: !ctx.foreground,
            pet_released: ctx.pet.is_none(),
            protagonist_changed: self.player.is_some_and(|p| p != ctx.player),
            ..ExitConditions::default()
        };
        let Some(subject) = self.ctrl.subject.clone() else {
            return cond;
        };
        cond.companion_changed = ctx.uid != subject.uid
            || ctx.species != subject.species
            || ctx.pet.is_some_and(|p| p != subject.ent);
        if !self.host.signature_confirmed() {
            return cond;
        }
        // Authoritative native probes; a failed read is never treated as a positive event.
        cond.pet_died = self.host.probe_dead(subject.ent) == Some(true);
        cond.native_first_person_aim = self.host.probe_aim_cam_active() == Some(true);
        let player_inside = self.host.probe_interior(ctx.player).is_some_and(|id| id != 0);
        let pet_inside = self.host.probe_interior(subject.ent).is_some_and(|id| id != 0);
        cond.interior = player_inside || pet_inside;
        let player_vehicle = self.host.probe_in_vehicle(ctx.player) == Some(true);
        let pet_vehicle = self.host.probe_in_vehicle(subject.ent) == Some(true);
        cond.vehicle = player_vehicle || pet_vehicle;
        cond
    }

    fn toggle_off(&mut self) -> Vec<String> {
        let reason = if self.needs_restore {
            ExitReason::Disable
        } else {
            ExitReason::PlayerToggle
        };
        let mut out = self.ctrl.force_exit(reason, &mut self.host);
        self.settle();
        out.extend(self.release_pending());
        out
    }
}

impl LiveFeature for BirdLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let mut out = self.release_pending();
        if !ctx.enabled {
            return out;
        }
        if self.ctrl.state != BirdViewState::Closed {
            out.extend(self.toggle_off());
            return out;
        }
        // Capability gate before any native call (including the read-only probes). This also
        // blocks a new session after a restore timeout (`disabled_until_reload`).
        let cap = self.ctrl.available(ctx.caps, &ctx.species);
        if !cap.allowed {
            out.push(cap.log_line(&ctx.species, Action::ShareFirstPersonView));
            return out;
        }
        if self.release_snapshot.is_some() {
            // A previous camera release is still pending: never stack a new session on an
            // unreleased script camera.
            out.push(format!("bird_view: enter refused uid={} reason=release_pending", ctx.uid));
            return out;
        }
        let Some(pet) = ctx.pet.filter(|p| *p != (0, 0)) else {
            out.push(format!("bird_view: enter refused uid={} reason=no_pet", ctx.uid));
            return out;
        };

        let subject = self.observe_subject(ctx, pet);
        if subject.is_valid() {
            if self.host.signature_confirmed() {
                // Snapshot the real gameplay FOV so the session records what it replaces.
                if self.host.capture_gameplay_fov().is_none() {
                    out.push(format!(
                        "bird_view: enter refused uid={} reason=fov_unavailable", subject.uid
                    ));
                    return out;
                }
            } else {
                // Declarative plan only: no native may be called, so use the configured
                // placeholder snapshot FOV.
                let fov = self.ctrl.cfg.declarative_snapshot_fov_deg as f32;
                self.host.prime_declarative_fov(fov);
            }
        }
        out.extend(self.ctrl.enter(ctx.caps, &subject, &mut self.host));
        if self.ctrl.state != BirdViewState::Closed {
            self.needs_restore = false;
            self.player = Some(ctx.player);
            self.release_snapshot = self.ctrl.snapshot;
        }
        out
    }

    fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let mut out = self.release_pending();
        if self.ctrl.state == BirdViewState::Closed {
            self.settle();
            return out;
        }
        if self.needs_restore || !ctx.enabled {
            // Shutdown / disable restore: `on_disable` is local-only, the real native release
            // runs here on the script tick even while `enabled == false`.
            out.extend(self.ctrl.force_exit(ExitReason::Disable, &mut self.host));
            self.settle();
            out.extend(self.release_pending());
            return out;
        }
        let conditions = self.exit_conditions(ctx);
        out.extend(self.ctrl.tick(&conditions, &mut self.host));
        self.settle();
        out.extend(self.release_pending());
        out
    }

    fn on_disable(&mut self) -> Vec<String> {
        // Local state only: never call a native off the script tick.
        if self.ctrl.state != BirdViewState::Closed {
            self.needs_restore = true;
        }
        Vec::new()
    }

    fn is_active(&self) -> bool {
        self.ctrl.state != BirdViewState::Closed
            || self.needs_restore
            || self.release_snapshot.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_abi::natives::{
        CAMERA::{
            ATTACH_CAM_TO_PED_BONE, CREATE_CAMERA, DESTROY_CAM, GET_GAMEPLAY_CAM_FOV,
            IS_FIRST_PERSON_AIM_CAM_ACTIVE, RENDER_SCRIPT_CAMS, SET_CAM_FOV,
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP,
        },
        ENTITY::{IS_ENTITY_DEAD, _GET_IS_BIRD},
        INTERIOR::GET_INTERIOR_FROM_ENTITY,
        PED::IS_PED_IN_ANY_VEHICLE,
    };
    use pets_core::api::legacy::birdview::BirdViewConfig;
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::mark::MarkConfig;
    use pets_native::NativeResult;
    use std::cell::RefCell;

    const PLAYER: (u64, u64) = (5, 6);
    const PET: (u64, u64) = (11, 22);
    const CAM: u64 = 4097;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static GAMEPLAY_FOV: RefCell<f32> = const { RefCell::new(72.0) };
        static AIM_ACTIVE: RefCell<bool> = const { RefCell::new(false) };
        static DEAD: RefCell<bool> = const { RefCell::new(false) };
        static IS_BIRD: RefCell<bool> = const { RefCell::new(true) };
        static PLAYER_INTERIOR: RefCell<i32> = const { RefCell::new(0) };
        static PET_INTERIOR: RefCell<i32> = const { RefCell::new(0) };
        static PLAYER_IN_VEHICLE: RefCell<bool> = const { RefCell::new(false) };
        static PET_IN_VEHICLE: RefCell<bool> = const { RefCell::new(false) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if id == CREATE_CAMERA {
            return Some(NativeResult::from_vise_returns(&[CAM, 0, 0, 0]));
        }
        if id == GET_GAMEPLAY_CAM_FOV {
            let bits = GAMEPLAY_FOV.with(|f| f.borrow().to_bits()) as u64;
            return Some(NativeResult::from_vise_returns(&[bits, 0, 0, 0]));
        }
        if id == IS_FIRST_PERSON_AIM_CAM_ACTIVE {
            let v = AIM_ACTIVE.with(|b| *b.borrow()) as u64;
            return Some(NativeResult::from_vise_returns(&[v, 0, 0, 0]));
        }
        if id == IS_ENTITY_DEAD {
            let v = DEAD.with(|b| *b.borrow()) as u64;
            return Some(NativeResult::from_vise_returns(&[v, 0, 0, 0]));
        }
        if id == _GET_IS_BIRD {
            let v = IS_BIRD.with(|b| *b.borrow()) as u64;
            return Some(NativeResult::from_vise_returns(&[v, 0, 0, 0]));
        }
        if id == GET_INTERIOR_FROM_ENTITY {
            let on_player = args.first() == Some(&PLAYER.0) && args.get(1) == Some(&PLAYER.1);
            let v = if on_player {
                PLAYER_INTERIOR.with(|b| *b.borrow())
            } else {
                PET_INTERIOR.with(|b| *b.borrow())
            };
            return Some(NativeResult::from_vise_returns(&[v as u32 as u64, 0, 0, 0]));
        }
        if id == IS_PED_IN_ANY_VEHICLE {
            let on_player = args.first() == Some(&PLAYER.0) && args.get(1) == Some(&PLAYER.1);
            let v = if on_player {
                PLAYER_IN_VEHICLE.with(|b| *b.borrow())
            } else {
                PET_IN_VEHICLE.with(|b| *b.borrow())
            };
            return Some(NativeResult::from_vise_returns(&[v as u64, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        GAMEPLAY_FOV.with(|f| *f.borrow_mut() = 72.0);
        AIM_ACTIVE.with(|b| *b.borrow_mut() = false);
        DEAD.with(|b| *b.borrow_mut() = false);
        IS_BIRD.with(|b| *b.borrow_mut() = true);
        PLAYER_INTERIOR.with(|b| *b.borrow_mut() = 0);
        PET_INTERIOR.with(|b| *b.borrow_mut() = 0);
        PLAYER_IN_VEHICLE.with(|b| *b.borrow_mut() = false);
        PET_IN_VEHICLE.with(|b| *b.borrow_mut() = false);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn hashes() -> Vec<u64> {
        recorded().iter().map(|(id, _)| *id).collect()
    }

    fn count_hash(id: u64) -> usize {
        hashes().iter().filter(|h| **h == id).count()
    }

    fn args_of(id: u64) -> Vec<u64> {
        recorded().iter().find(|(h, _)| *h == id).map(|(_, a)| a.clone()).unwrap_or_default()
    }

    fn last_args_of(id: u64) -> Vec<u64> {
        recorded().iter().rev().find(|(h, _)| *h == id).map(|(_, a)| a.clone()).unwrap_or_default()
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
            uid: "7".to_string(),
            name: "Mimi".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn live(confirmed: bool) -> BirdLive {
        let mut cfg = BirdViewConfig::embedded();
        cfg.signature_confirmed = confirmed;
        BirdLive::with_config(cfg, MarkConfig::embedded(), recorder)
    }

    fn enter_bird(b: &mut BirdLive, caps: &CapabilityTable) {
        let out = b.on_action(&ctx(caps, Some(PET), "bird", 1000));
        assert_eq!(out.len(), 1, "enter should emit exactly the enter line: {out:?}");
        assert!(out[0].starts_with("bird_view: enter uid=7 species=bird"));
        assert!(b.is_active());
    }

    fn assert_clean_exit(b: &mut BirdLive, ctx: &LiveCtx<'_>, reason: &str) {
        let before = hashes().len();
        let out = b.tick(ctx);
        assert_eq!(out, vec![format!("bird_view: exit reason={reason} restored=1 frames=1")]);
        let h = hashes();
        let n = h.len();
        // Watchdog probe reads precede the three exit calls on the same script tick.
        assert_eq!(&h[n - 3..], &[
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
        assert_eq!(n - before, 9, "six probe reads + three exit calls");
        assert!(!b.is_active());
    }

    #[test]
    fn confirmed_toggle_enters_with_authoritative_chain_and_exits_cleanly() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = BirdViewConfig::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec![
            "bird_view: enter uid=7 species=bird cam=4097,0 prev_view=default fov=72".to_string()
        ]);
        assert!(b.is_active());
        assert_eq!(hashes(), vec![
            IS_ENTITY_DEAD, _GET_IS_BIRD, GET_GAMEPLAY_CAM_FOV,
            CREATE_CAMERA, ATTACH_CAM_TO_PED_BONE, SET_CAM_FOV, RENDER_SCRIPT_CAMS,
        ]);
        assert_eq!(args_of(IS_ENTITY_DEAD), vec![11, 22]);
        assert_eq!(args_of(_GET_IS_BIRD), vec![11, 22]);
        assert!(args_of(GET_GAMEPLAY_CAM_FOV).is_empty());
        assert_eq!(args_of(CREATE_CAMERA), vec![cfg.cam_type_hash, 1]);
        assert_eq!(args_of(ATTACH_CAM_TO_PED_BONE), vec![
            CAM, 11, 22, cfg.head_bone_index as u64, 0, 0, 1,
        ]);
        assert_eq!(args_of(SET_CAM_FOV), vec![CAM, 95f32.to_bits() as u64]);
        assert_eq!(args_of(RENDER_SCRIPT_CAMS), vec![
            1, 1, cfg.script_cam_blend_frames as u64, 1, 1, 0,
        ]);

        // Quiet tick: still active, only the forced-exit watchdog probes ran.
        let before_tick = hashes().len();
        assert!(b.tick(&ctx(&caps, Some(PET), "bird", 1100)).is_empty());
        assert!(b.is_active());
        assert_eq!(&hashes()[before_tick..], &[
            IS_ENTITY_DEAD, IS_FIRST_PERSON_AIM_CAM_ACTIVE, GET_INTERIOR_FROM_ENTITY,
            GET_INTERIOR_FROM_ENTITY, IS_PED_IN_ANY_VEHICLE, IS_PED_IN_ANY_VEHICLE,
        ]);

        // Toggle again: full restore chain and the exit line.
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1200));
        assert_eq!(out, vec!["bird_view: exit reason=player_toggle restored=1 frames=1".to_string()]);
        assert!(!b.is_active());
        let n = hashes().len();
        assert_eq!(&hashes()[n - 3..], &[
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
        let blend_bits = (cfg.script_cam_blend_frames as f32).to_bits() as u64;
        assert_eq!(last_args_of(STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP),
            vec![1, blend_bits, 0, 1]);
        assert_eq!(last_args_of(SET_CAM_FOV), vec![CAM, 72f32.to_bits() as u64]);
        assert_eq!(last_args_of(DESTROY_CAM), vec![CAM, 0]);
        // Closed session: further ticks are silent and native-free.
        let quiet = hashes().len();
        assert!(b.tick(&ctx(&caps, Some(PET), "bird", 1300)).is_empty());
        assert_eq!(hashes().len(), quiet);
    }

    #[test]
    fn cat_toggle_is_denied_without_any_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(out, vec![
            "capability: denied species=cat action=share_first_person_view reason=no_fpv".to_string()
        ]);
        assert!(hashes().is_empty(), "capability denial must not call any native");
        assert!(!b.is_active());
    }

    #[test]
    fn missing_pet_is_refused_without_any_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, None, "bird", 1000));
        assert_eq!(out, vec!["bird_view: enter refused uid=7 reason=no_pet".to_string()]);
        assert!(hashes().is_empty());
        assert!(!b.is_active());
    }

    #[test]
    fn non_bird_and_dead_pets_are_refused_before_any_camera_native() {
        reset();
        IS_BIRD.with(|b| *b.borrow_mut() = false);
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec!["bird_view: enter refused uid=7 reason=invalid_subject".to_string()]);
        assert_eq!(hashes(), vec![IS_ENTITY_DEAD, _GET_IS_BIRD]);
        assert!(!b.is_active());

        reset();
        DEAD.with(|b| *b.borrow_mut() = true);
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec!["bird_view: enter refused uid=7 reason=invalid_subject".to_string()]);
        assert_eq!(hashes(), vec![IS_ENTITY_DEAD, _GET_IS_BIRD]);
        assert!(!b.is_active());
    }

    #[test]
    fn unconfirmed_signature_never_calls_a_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(false);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec!["bird_view: enter refused uid=7 reason=invalid_subject".to_string()]);
        assert!(hashes().is_empty());
        assert!(!b.is_active());
        assert!(b.tick(&ctx(&caps, Some(PET), "bird", 1100)).is_empty());
        assert!(hashes().is_empty());
    }

    #[test]
    fn missing_gameplay_fov_refuses_enter_without_creating_a_camera() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(GET_GAMEPLAY_CAM_FOV));
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec!["bird_view: enter refused uid=7 reason=fov_unavailable".to_string()]);
        assert_eq!(hashes(), vec![IS_ENTITY_DEAD, _GET_IS_BIRD, GET_GAMEPLAY_CAM_FOV]);
        assert!(!b.is_active());
    }

    #[test]
    fn enter_native_failure_never_leaves_the_camera_and_closes() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ATTACH_CAM_TO_PED_BONE));
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        let out = b.on_action(&ctx(&caps, Some(PET), "bird", 1000));
        assert_eq!(out, vec![
            "bird_view: enter uid=7 species=bird cam=0,0 prev_view=default fov=72".to_string(),
            "bird_view: exit reason=prepare_failed restored=1 frames=1".to_string(),
        ]);
        assert!(!b.is_active());
        let h = hashes();
        assert!(h.contains(&DESTROY_CAM));
        assert_eq!(&h[h.len() - 3..], &[
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
    }

    #[test]
    fn window_ui_and_native_aim_each_force_exit_and_restore() {
        reset();
        let caps = CapabilityTable::embedded();

        let mut b = live(true);
        enter_bird(&mut b, &caps);
        let mut c = ctx(&caps, Some(PET), "bird", 1100);
        c.foreground = false;
        assert_clean_exit(&mut b, &c, "window_unfocused");

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        let mut c = ctx(&caps, Some(PET), "bird", 1100);
        c.ui_open = true;
        assert_clean_exit(&mut b, &c, "pause_menu_open");

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        AIM_ACTIVE.with(|v| *v.borrow_mut() = true);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "bird", 1100), "native_first_person_aim");
    }

    #[test]
    fn pet_released_dead_and_companion_change_each_force_exit() {
        let caps = CapabilityTable::embedded();

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, None, "bird", 1100), "pet_released");

        // Live snapshot drops a dead pet (`pet == None`) and the subject probe confirms death.
        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        DEAD.with(|v| *v.borrow_mut() = true);
        assert_clean_exit(&mut b, &ctx(&caps, None, "bird", 1100), "pet_died");

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        let mut c = ctx(&caps, Some(PET), "bird", 1100);
        c.uid = "8".to_string();
        assert_clean_exit(&mut b, &c, "companion_changed");

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some((11, 23)), "bird", 1100), "companion_changed");

        reset();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "dog", 1100), "companion_changed");
    }

    #[test]
    fn protagonist_change_forces_exit() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        let mut c = ctx(&caps, Some(PET), "bird", 1100);
        c.player = (7, 8);
        assert_clean_exit(&mut b, &c, "protagonist_changed");
    }

    #[test]
    fn interior_and_vehicle_on_pet_or_player_each_force_exit() {
        let caps = CapabilityTable::embedded();

        reset();
        PLAYER_INTERIOR.with(|v| *v.borrow_mut() = 120);
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "bird", 1100), "entered_interior");

        reset();
        PET_INTERIOR.with(|v| *v.borrow_mut() = 55);
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "bird", 1100), "entered_interior");

        reset();
        PLAYER_IN_VEHICLE.with(|v| *v.borrow_mut() = true);
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "bird", 1100), "entered_vehicle");

        reset();
        PET_IN_VEHICLE.with(|v| *v.borrow_mut() = true);
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        assert_clean_exit(&mut b, &ctx(&caps, Some(PET), "bird", 1100), "entered_vehicle");
    }

    #[test]
    fn failed_restore_logs_times_out_disables_and_watchdog_finishes_release() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = BirdViewConfig::embedded();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        FAIL_AT.with(|f| *f.borrow_mut() = Some(DESTROY_CAM));
        let mut c = ctx(&caps, Some(PET), "bird", 1100);
        c.foreground = false;
        for _ in 0..cfg.exit_timeout_frames - 1 {
            assert!(b.tick(&c).is_empty());
            assert!(b.is_active());
        }
        let out = b.tick(&c);
        assert_eq!(out, vec![
            "bird_view: restore failed reason=window_unfocused".to_string(),
            format!("bird_view: exit reason=restore_timeout restored=0 frames={}",
                cfg.exit_timeout_frames),
        ]);
        assert!(b.ctrl.disabled_until_reload);
        // Camera object was never destroyed: the release stays pending.
        assert!(b.host.script_cams_active());
        assert!(b.is_active());

        // Capability stays disabled until reload: no new session is started. The only
        // natives on this edge are the release watchdog's retry of the exit chain.
        let before = hashes().len();
        let denied = b.on_action(&ctx(&caps, Some(PET), "bird", 1400));
        assert_eq!(denied, vec![
            "capability: denied species=bird action=share_first_person_view reason=disabled_until_reload"
                .to_string()
        ]);
        assert_eq!(&hashes()[before..], &[
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
        assert_eq!(count_hash(CREATE_CAMERA), 1, "no second camera was ever created");

        // Once the game accepts the natives again, the watchdog frees the camera from the
        // script tick even while the feature is disabled.
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        let mut disabled = ctx(&caps, Some(PET), "bird", 1500);
        disabled.enabled = false;
        let out = b.tick(&disabled);
        assert_eq!(out, vec!["bird_view: release recovered restored=1".to_string()]);
        assert!(!b.host.script_cams_active());
        assert!(!b.is_active());
        assert!(b.tick(&disabled).is_empty());
    }

    #[test]
    fn on_disable_is_local_only_and_next_tick_restores_while_disabled() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        enter_bird(&mut b, &caps);
        let before = hashes().len();
        assert!(b.on_disable().is_empty());
        assert_eq!(hashes().len(), before, "on_disable must not call natives");
        assert!(b.is_active(), "pending restore keeps the feature active");

        let mut c = ctx(&caps, None, "bird", 1100);
        c.enabled = false;
        let out = b.tick(&c);
        assert_eq!(out, vec!["bird_view: exit reason=disable restored=1 frames=1".to_string()]);
        assert_eq!(&hashes()[before..], &[
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
        assert!(!b.is_active());
        assert!(b.tick(&c).is_empty());
        assert_eq!(hashes().len(), before + 3);
    }

    #[test]
    fn on_disable_while_closed_is_inert() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut b = live(true);
        assert!(b.on_disable().is_empty());
        assert!(!b.is_active());
        assert!(b.tick(&ctx(&caps, Some(PET), "bird", 1000)).is_empty());
        assert!(hashes().is_empty());
    }
}
