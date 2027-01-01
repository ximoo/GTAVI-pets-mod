//! Live host for §5.7 乘骑. See `super` for the shared seam.
//!
//! Flow: key action → `capability::allow(caps, species, Action::Mount)` → read-only
//! `PED::GET_CARRIER_AS_MOUNT(player)` probe. There is **no** authoritative mount-establish
//! native in the 1.0.2.1 profile, so an unmounted request fails honestly with
//! `mount: enter fail uid=<uid> reason=no_mount_native` and zero mutating calls. When the game
//! reports the player is already carried by a mount, the action toggles dismount:
//! `PED::_REMOVE_PED_FROM_MOUNT(player, flag, flag)` (flags from `config/mount.json`) +
//! clearance-gated landing, then `mount: exit reason=<...> clearance=<ok|rejected>`.
//! Forced dismount runs on the script tick (pet gone, unfocused, pause menu, vehicle, interior)
//! and thresholds come from `config/mount.json` (`exit_timeout_frames`,
//! `dismount_restore_verify_frames`). `on_disable` only clears local state and marks
//! `pending_restore`; the next tick completes the restore. No attack path exists here and
//! `TASK_COMBAT_ANIMAL_*` are never dispatched.

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_mount::{
    invoke_dismount, player_in_vehicle, player_interior, production_invoke, query_mount_carrier,
    restore_player_coords, CarrierProbe, MountProbe, NativeInvoke,
};
use pets_core::api::legacy::capability::{self, Action};
use pets_core::api::legacy::clearance::{self, ClearanceThresholds};
use pets_core::api::legacy::mount::{
    enter_log, exit_log, MountConfig, MountExitConditions, MountExitReason, MountSnapshot,
    MountSubject,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Mounted,
    Disengage { reason: MountExitReason, exit_ticks: u32, restore_ticks: u32 },
}

/// Live controller for §5.7 乘骑.
pub struct MountLive {
    cfg: MountConfig,
    invoke: NativeInvoke,
    phase: Phase,
    mounted_uid: String,
    snapshot: Option<MountSnapshot>,
    pending_restore: bool,
}

impl MountLive {
    pub fn new() -> Self {
        Self::with_config(MountConfig::embedded(), production_invoke)
    }

    /// Test/override constructor; `invoke` must never be the production bridge in unit tests.
    pub fn with_config(cfg: MountConfig, invoke: NativeInvoke) -> Self {
        Self {
            cfg,
            invoke,
            phase: Phase::Idle,
            mounted_uid: String::new(),
            snapshot: None,
            pending_restore: false,
        }
    }

    fn subject(&self, ctx: &LiveCtx<'_>) -> MountSubject {
        MountSubject {
            uid: ctx.uid.clone(),
            species: ctx.species.clone(),
            carrier: ctx.pet_pair(),
            alive: ctx.pet.is_some(),
            is_animal: true,
            is_large_animal: true,
        }
    }

    /// Action while mounted: start the dismount transaction and run its first step.
    fn request_dismount(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        self.phase = Phase::Disengage {
            reason: MountExitReason::PlayerToggle,
            exit_ticks: 0,
            restore_ticks: 0,
        };
        self.pending_restore = false;
        self.step_disengage(ctx)
    }

    /// Try to establish the ride. Only read-only probes exist, so this fails honestly when the
    /// player is not already carried by a mount.
    fn try_enter(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let uid = ctx.uid.clone();
        if ctx.pet.is_none() || ctx.pet_pair() == (0, 0) {
            return vec![format!("mount: enter fail uid={uid} reason=pet_absent")];
        }
        match query_mount_carrier(&self.cfg, self.invoke, ctx.player) {
            CarrierProbe::Mounted(carrier) => {
                let mut probe = MountProbe::new(self.invoke);
                let player_pos = probe.coords_of(ctx.player);
                self.snapshot = Some(MountSnapshot {
                    player: ctx.player,
                    player_pos,
                    carrier,
                });
                self.mounted_uid = uid;
                self.phase = Phase::Mounted;
                self.pending_restore = false;
                vec![enter_log(&self.subject(ctx), carrier)]
            }
            CarrierProbe::NotMounted => {
                vec![format!("mount: enter fail uid={uid} reason=no_mount_native")]
            }
            CarrierProbe::Failed(reason) => {
                vec![format!("mount: enter fail uid={uid} reason={reason}")]
            }
        }
    }

    /// One dismount step: remove from mount → clearance-gated landing → fallback restore.
    fn step_disengage(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let Phase::Disengage { reason, exit_ticks, restore_ticks } = self.phase else {
            return Vec::new();
        };
        let exit_ticks = exit_ticks.saturating_add(1);
        let snapshot = self.snapshot.unwrap_or(MountSnapshot {
            player: ctx.player,
            player_pos: Default::default(),
            carrier: ctx.pet_pair(),
        });
        let mut logs = Vec::new();
        let removed = invoke_dismount(&self.cfg, self.invoke, &snapshot).is_ok();
        let mut probe = MountProbe::new(self.invoke);
        let target = snapshot
            .player_pos
            .add(self.cfg.landing_offset());
        let interior = if removed { player_interior(self.invoke, snapshot.player) } else { 0 };
        let clearance_ok = removed
            && clearance::finalize_landing(
                &mut probe,
                ctx.caps,
                &ctx.species,
                interior,
                snapshot.player,
                snapshot.player_pos,
                0,
                target,
                &ClearanceThresholds::embedded(),
                &mut logs,
            );
        // Only when the cleared landing was not written do we fall back to the original spot.
        let restored = clearance_ok
            || restore_player_coords(self.invoke, snapshot.player, snapshot.player_pos);
        let ok = removed && clearance_ok && restored;
        if !ok {
            logs.push(format!(
                "mount: forced restore uid={} reason={}",
                ctx.uid,
                reason.as_str()
            ));
        }
        let restore_ticks = if ok { restore_ticks.saturating_add(1) } else { 0 };
        let done = !ok
            || restore_ticks >= self.cfg.dismount_restore_verify_frames
            || exit_ticks >= self.cfg.exit_timeout_frames;
        if done {
            if !ok {
                logs.push(format!("mount: restore failed reason={}", reason.as_str()));
            }
            logs.push(exit_log(reason, ok));
            self.phase = Phase::Idle;
            self.snapshot = None;
            self.pending_restore = false;
        } else {
            self.phase = Phase::Disengage { reason, exit_ticks, restore_ticks };
        }
        logs
    }

    fn forced_conditions(&mut self, ctx: &LiveCtx<'_>) -> MountExitConditions {
        let mut c = MountExitConditions::default();
        c.pet_released = ctx.pet.is_none() || ctx.pet_pair() == (0, 0);
        c.companion_changed = ctx.uid != self.mounted_uid;
        c.window_unfocused = !ctx.foreground;
        c.pause_menu_open = ctx.ui_open;
        c.vehicle = player_in_vehicle(self.invoke, ctx.player);
        c.interior = player_interior(self.invoke, ctx.player) != 0;
        c
    }
}

impl LiveFeature for MountLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let decision = capability::allow(ctx.caps, &ctx.species, Action::Mount);
        if !decision.allowed {
            return vec![decision.log_line(&ctx.species, Action::Mount)];
        }
        match self.phase {
            Phase::Disengage { .. } => Vec::new(),
            Phase::Mounted => self.request_dismount(ctx),
            Phase::Idle => self.try_enter(ctx),
        }
    }

    fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        match self.phase {
            Phase::Idle => {
                if self.pending_restore {
                    self.pending_restore = false;
                    self.phase = Phase::Disengage {
                        reason: MountExitReason::ForceDismount,
                        exit_ticks: 0,
                        restore_ticks: 0,
                    };
                    return self.step_disengage(ctx);
                }
                Vec::new()
            }
            Phase::Mounted => {
                let conditions = self.forced_conditions(ctx);
                if let Some(reason) = conditions.first_reason() {
                    self.phase = Phase::Disengage { reason, exit_ticks: 0, restore_ticks: 0 };
                    return self.step_disengage(ctx);
                }
                Vec::new()
            }
            Phase::Disengage { .. } => self.step_disengage(ctx),
        }
    }

    fn on_disable(&mut self) -> Vec<String> {
        match self.phase {
            Phase::Idle => {
                if self.pending_restore {
                    return Vec::new();
                }
                Vec::new()
            }
            Phase::Mounted | Phase::Disengage { .. } => {
                // Local bookkeeping only: zero native calls on the off-tick disable path.
                self.phase = Phase::Idle;
                self.pending_restore = true;
                vec![format!(
                    "mount: disable uid={} pending_restore=1",
                    self.mounted_uid
                )]
            }
        }
    }

    fn is_active(&self) -> bool {
        !matches!(self.phase, Phase::Idle) || self.pending_restore
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::live::{LiveAction, LiveCtx, LiveOps};
    use pets_core::api::legacy::capability::CapabilityTable;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static CARRIER: RefCell<(u64, u64)> = const { RefCell::new((0, 0)) };
        static IN_VEHICLE: RefCell<bool> = const { RefCell::new(false) };
        static INTERIOR: RefCell<u64> = const { RefCell::new(0) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    use pets_abi::natives::{ENTITY, INTERIOR, MISC, PATH, PED, SHAPETEST};
    use pets_native::NativeResult;

    fn write_f32_slice(ptr: u64, vals: &[f32]) {
        let p = ptr as *mut f32;
        for (i, v) in vals.iter().enumerate() {
            // SAFETY (test only): the host probe passes stack out-cells for these natives.
            unsafe { p.add(i).write_unaligned(*v) };
        }
    }

    fn write_u64(ptr: u64, v: u64) {
        // SAFETY (test only): the host probe passes a stack out-cell for this native.
        unsafe { (ptr as *mut u64).write_unaligned(v) };
    }

    fn packed_vec3(x: f32, y: f32, z: f32) -> (u64, u64) {
        (
            x.to_bits() as u64 | ((y.to_bits() as u64) << 32),
            z.to_bits() as u64,
        )
    }

    /// Fake game bridge: records calls and answers like the game would for the probe path.
    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        let ret = match id {
            PED::GET_CARRIER_AS_MOUNT => {
                let c = CARRIER.with(|c| *c.borrow());
                (c.0, c.1)
            }
            ENTITY::GET_ENTITY_COORDS => packed_vec3(1.0, 2.0, 3.0),
            ENTITY::HAS_COLLISION_LOADED_AROUND_POSITION => (1, 0),
            PATH::GET_SAFE_COORD_FOR_PED => {
                // (vector3 coords, bool on_ground, ptr out Vec3, int flags) = 5 cells.
                let x = f32::from_bits(args[0] as u32);
                write_f32_slice(args[3], &[x, 0.0, 0.2]);
                (1, 0)
            }
            MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD => {
                write_f32_slice(args[2], &[0.0]);
                write_f32_slice(args[3], &[0.0, 0.0, 1.0]);
                (1, 0)
            }
            MISC::GET_MODEL_DIMENSIONS => {
                write_f32_slice(args[1], &[0.0, 0.0, 0.0]);
                write_f32_slice(args[2], &[0.0, 0.0, 0.0]);
                (1, 0)
            }
            SHAPETEST::START_SHAPE_TEST_CAPSULE => (7, 0),
            SHAPETEST::GET_SHAPE_TEST_RESULT => {
                write_u64(args[1], 0);
                write_f32_slice(args[2], &[0.0, 0.0, 0.0]);
                write_f32_slice(args[3], &[0.0, 0.0, 1.0]);
                write_u64(args[4], 0);
                write_u64(args[4] + 8, 0);
                (1, 0)
            }
            ENTITY::HAS_ENTITY_CLEAR_LOS_TO_COORD => (1, 0),
            ENTITY::SET_ENTITY_COORDS_NO_OFFSET => (1, 0),
            ENTITY::PLACE_ENTITY_ON_GROUND_PROPERLY => (1, 0),
            PED::_SET_PED_COLLISION_AVOIDANCE_RADIUS => (1, 0),
            PED::_REMOVE_PED_FROM_MOUNT => (1, 0),
            PED::IS_PED_IN_ANY_VEHICLE => (IN_VEHICLE.with(|v| *v.borrow()) as u64, 0),
            INTERIOR::GET_INTERIOR_FROM_ENTITY => (INTERIOR.with(|v| *v.borrow()), 0),
            _ => (1, 0),
        };
        Some(NativeResult::from_vise_returns(&[ret.0, ret.1, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        CARRIER.with(|c| *c.borrow_mut() = (0, 0));
        IN_VEHICLE.with(|v| *v.borrow_mut() = false);
        INTERIOR.with(|v| *v.borrow_mut() = 0);
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn recorded_calls(id: u64) -> Vec<Vec<u64>> {
        RECORDED.with(|r| {
            r.borrow()
                .iter()
                .filter(|(h, _)| *h == id)
                .map(|(_, c)| c.clone())
                .collect()
        })
    }

    fn caps() -> CapabilityTable {
        CapabilityTable::embedded()
    }

    fn ctx<'a>(caps: &'a CapabilityTable, species: &str) -> LiveCtx<'a> {
        LiveCtx {
            now_ms: 0,
            player: (100, 200),
            pet: Some((11, 22)),
            species: species.to_string(),
            uid: "horse-1".to_string(),
            name: "Bucephalus".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn live() -> MountLive {
        MountLive::with_config(MountConfig::embedded(), recorder)
    }

    #[test]
    fn non_mount_species_denied_with_zero_native_calls() {
        reset();
        let caps = caps();
        for species in ["dog", "cat", "bird", "alligator", "wildlife", "unknown"] {
            let mut m = live();
            let logs = m.on_action(&ctx(&caps, species));
            let reason = if species == "unknown" { "unknown_species" } else { "no_mount" };
            assert_eq!(logs, vec![format!(
                "capability: denied species={species} action=mount reason={reason}"
            )]);
            assert!(recorded_hashes().is_empty(), "{species}");
            assert!(!m.is_active());
        }
    }

    #[test]
    fn unmounted_horse_fails_honestly_no_mount_native_with_zero_mutating_calls() {
        reset();
        let caps = caps();
        let mut m = live();
        let logs = m.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec!["mount: enter fail uid=horse-1 reason=no_mount_native"]);
        // Only the read-only carrier probe ran; no mutating native was dispatched.
        assert_eq!(recorded_hashes(), vec![PED::GET_CARRIER_AS_MOUNT]);
        assert!(recorded_calls(PED::GET_CARRIER_AS_MOUNT)[0] == vec![100, 200]);
        assert!(!recorded_hashes().contains(&PED::_REMOVE_PED_FROM_MOUNT));
        assert!(!recorded_hashes().contains(&ENTITY::ATTACH_ENTITY_TO_ENTITY));
        assert!(!m.is_active());
    }

    #[test]
    fn already_mounted_adopts_state_then_dismounts_with_clearance() {
        reset();
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let caps = caps();
        let mut m = live();
        let logs = m.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec!["mount: enter uid=horse-1 species=horse carrier=11,22"]);
        assert!(m.is_active());
        // GET_ENTITY_COORDS(player, true) = 3 cells.
        let coords = recorded_calls(ENTITY::GET_ENTITY_COORDS);
        assert_eq!(coords, vec![vec![100, 200, 1]]);
        let logs = m.on_action(&ctx(&caps, "horse"));
        assert_eq!(
            recorded_calls(PED::_REMOVE_PED_FROM_MOUNT),
            vec![vec![100, 200, 0, 0]],
            "_REMOVE_PED_FROM_MOUNT(entity, bool, bool) = 4 cells"
        );
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=ok");
        assert!(logs.iter().any(|l| l == "k9: clearance: placed_on_ground e=(100, 200)"));
        assert!(!m.is_active());
        // Landing target = snapshot pos (1,2,3) + landing offset (0,-1.2,0); the fake
        // GET_SAFE_COORD_FOR_PED resolves it to (1.0, 0.0, 0.2).
        let writes = recorded_calls(ENTITY::SET_ENTITY_COORDS_NO_OFFSET);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].len(), 8);
        let landing = packed_vec3(1.0, 0.0, 0.2);
        assert_eq!(writes[0][2], landing.0);
        assert_eq!(writes[0][3], landing.1);
        // The safe-coord call received the offset landing target (1.0, 0.8, 3.0).
        let safe = recorded_calls(PATH::GET_SAFE_COORD_FOR_PED);
        assert_eq!(safe[0].len(), 5);
        let sx = f32::from_bits(safe[0][0] as u32);
        let sy = f32::from_bits((safe[0][0] >> 32) as u32);
        assert_eq!(sx, 1.0);
        assert!((sy - 0.8).abs() < 1e-6, "target y = 2.0 + (-1.2) = {sy}");
        assert_eq!(safe[0][1], 3.0_f32.to_bits() as u64);
        assert_eq!(safe[0][4], ClearanceThresholds::embedded().safe_coord_flags as u32 as u64);
    }

    #[test]
    fn forced_vehicle_dismount_with_rejected_clearance_restores_player() {
        reset();
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let caps = caps();
        let mut m = live();
        assert_eq!(m.on_action(&ctx(&caps, "horse")).len(), 1);
        IN_VEHICLE.with(|v| *v.borrow_mut() = true);
        FAIL_AT.with(|f| *f.borrow_mut() = Some(PATH::GET_SAFE_COORD_FOR_PED));
        let logs = m.tick(&ctx(&caps, "horse"));
        assert!(logs.iter().any(|l| l == "k9: clearance: landing rejected reason=safe_coord_failed"));
        assert_eq!(logs.last().unwrap(), "mount: exit reason=entered_vehicle clearance=rejected");
        assert!(logs.iter().any(|l| l == "mount: forced restore uid=horse-1 reason=entered_vehicle"));
        // Rejected landing → fallback restore writes the snapshot position back.
        let writes = recorded_calls(ENTITY::SET_ENTITY_COORDS_NO_OFFSET);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0][2], packed_vec3(1.0, 2.0, 3.0).0);
        assert_eq!(writes[0][3], packed_vec3(1.0, 2.0, 3.0).1);
        assert!(!m.is_active());
    }

    #[test]
    fn each_forced_source_dismounts_with_its_exact_reason() {
        reset();
        let caps = caps();
        let cases: Vec<(&str, Box<dyn Fn(&mut LiveCtx<'_>)>)> = vec![
            ("pause_menu_open", Box::new(|c| c.ui_open = true)),
            ("window_unfocused", Box::new(|c| c.foreground = false)),
            ("pet_released", Box::new(|c| c.pet = None)),
            ("companion_changed", Box::new(|c| c.uid = "horse-2".into())),
        ];
        for (expected, mutate) in cases {
            reset();
            CARRIER.with(|c| *c.borrow_mut() = (11, 22));
            let mut m = live();
            let base = ctx(&caps, "horse");
            assert_eq!(m.on_action(&base).len(), 1);
            let mut c2 = base.clone();
            mutate(&mut c2);
            let logs = m.tick(&c2);
            assert_eq!(
                logs.last().unwrap(),
                &format!("mount: exit reason={expected} clearance=ok"),
                "{expected}"
            );
            assert!(!m.is_active(), "{expected}");
        }
        // Vehicle and interior reasons come from native probes.
        reset();
        IN_VEHICLE.with(|v| *v.borrow_mut() = true);
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let mut m = live();
        let base = ctx(&caps, "horse");
        assert_eq!(m.on_action(&base).len(), 1);
        let logs = m.tick(&base);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=entered_vehicle clearance=ok");

        reset();
        INTERIOR.with(|v| *v.borrow_mut() = 7);
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let mut m = live();
        let base = ctx(&caps, "horse");
        assert_eq!(m.on_action(&base).len(), 1);
        let logs = m.tick(&base);
        // horse has can_enter_interior=false, so an interior landing is rejected honestly.
        assert!(logs.iter().any(|l| l
            == "capability: denied species=horse action=enter_interior reason=no_interior"));
        assert!(logs.iter().any(|l| l == "k9: clearance: landing rejected reason=no_interior"));
        assert_eq!(logs.last().unwrap(), "mount: exit reason=entered_interior clearance=rejected");
    }

    #[test]
    fn disable_is_local_only_and_next_tick_completes_restore() {
        reset();
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let caps = caps();
        let mut m = live();
        assert_eq!(m.on_action(&ctx(&caps, "horse")).len(), 1);
        RECORDED.with(|r| r.borrow_mut().clear());
        let logs = m.on_disable();
        assert_eq!(logs, vec!["mount: disable uid=horse-1 pending_restore=1"]);
        assert!(recorded_hashes().is_empty(), "on_disable never calls a native");
        assert!(m.is_active());
        let mut c2 = ctx(&caps, "horse");
        c2.enabled = false;
        let logs = m.tick(&c2);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=force_dismount clearance=ok");
        assert_eq!(recorded_calls(PED::_REMOVE_PED_FROM_MOUNT), vec![vec![100, 200, 0, 0]]);
        assert!(!m.is_active());
        assert!(m.on_disable().is_empty());
        assert!(!m.is_active());
    }

    #[test]
    fn exit_timeout_bounds_retries_and_is_config_driven() {
        reset();
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let caps = caps();
        let mut cfg = MountConfig::embedded();
        cfg.dismount_restore_verify_frames = 3;
        let mut m = MountLive::with_config(cfg, recorder);
        let base = ctx(&caps, "horse");
        assert_eq!(m.on_action(&base).len(), 1);
        let mut c2 = base.clone();
        c2.ui_open = true;
        // verify=3: tick 1 and 2 keep the transaction active (no exit line yet); tick 3 finishes.
        let logs = m.tick(&c2);
        assert!(!logs.iter().any(|l| l.starts_with("mount: exit ")));
        assert!(m.is_active());
        let logs = m.tick(&c2);
        assert!(!logs.iter().any(|l| l.starts_with("mount: exit ")));
        assert!(m.is_active());
        let logs = m.tick(&c2);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=pause_menu_open clearance=ok");
        assert!(!m.is_active());
    }

    #[test]
    fn no_attack_native_is_ever_dispatched_on_any_path() {
        reset();
        CARRIER.with(|c| *c.borrow_mut() = (11, 22));
        let caps = caps();
        let mut m = live();
        let base = ctx(&caps, "horse");
        let _ = m.on_action(&base);
        let _ = m.on_action(&base);
        let _ = m.tick(&base);
        let _ = m.on_disable();
        let _ = m.tick(&base);
        for id in recorded_hashes() {
            assert!(!crate::adapters::vise_mount::is_forbidden_combat_hash(id));
        }
        for forbidden in crate::adapters::vise_mount::FORBIDDEN_COMBAT_HASHES {
            assert!(
                !recorded_hashes().contains(&forbidden),
                "combat native {forbidden:#x} must never be dispatched"
            );
        }
        // The routed LiveAction reaches the same controller.
        let mut ops = LiveOps::new();
        let logs = ops.on_action(LiveAction::MountRide, &ctx(&caps, "dog"));
        assert_eq!(logs, vec!["capability: denied species=dog action=mount reason=no_mount"]);
    }
}
