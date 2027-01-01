//! Data-driven mount state machine with forced-dismount safety and zero-attack hard constraint.
//!
//! Pure, offline-testable core logic: `Closed -> Mounting -> Mounted -> Dismounting -> Closed`,
//! capability gate via `features::capability`, landing via `features::clearance` and the
//! declarative native call plan in `config/mount.json`. Host-side native packing lives in
//! `pets-host`'s mount adapter. No species business branches and no hardcoded hashes or limits.

use crate::features::capability::{self, Action, CapabilityState, Decision};
use crate::features::clearance::{
    self, ClearanceProbe, ClearanceThresholds, Vec3, CM_PER_M,
};
use crate::ports_assets::{AssetError, Json};

pub const MOUNT_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_MOUNT_JSON: &str = include_str!("../../../../config/mount.json");

/// Declarative thresholds and named native call plan from `config/mount.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountConfig {
    pub schema_version: u32,
    pub exit_timeout_frames: u32,
    pub dismount_restore_verify_frames: u32,
    pub landing_offset_cm: [i64; 3],
    pub signature_confirmed: bool,
    pub mount_calls: Vec<String>,
    pub dismount_calls: Vec<String>,
    pub status_calls: Vec<String>,
    pub forbidden_attack_calls: Vec<String>,
    pub saddlebag_confirm_calls: Vec<String>,
    pub saddlebag_attach_calls: Vec<String>,
    pub saddlebag_detach_calls: Vec<String>,
    pub saddlebag_status_calls: Vec<String>,
    /// Bool flags passed after the ped entity to `PED::_REMOVE_PED_FROM_MOUNT(entity, bool, bool)`.
    pub dismount_flags: [bool; 2],
    /// Scan radius (centimetres) for a nearby whitelisted carried item at the player.
    pub saddlebag_store_radius_cm: i64,
    /// Allowed carried-item model hashes (decimal strings, parsed to `u64` at the call site).
    /// Empty means "no item table": storage fails honestly with `no_item_table`, zero natives.
    pub saddlebag_item_whitelist: Vec<String>,
    /// Bone index for `ENTITY::ATTACH_ENTITY_TO_ENTITY(..., int bone, ...)`.
    pub saddlebag_attach_bone: i64,
    /// Numeric value placed into the `float` slot of `TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT`.
    pub saddlebag_attach_task_offset: i64,
    /// Local attach offset (centimetres) converted to metres for `ATTACH_ENTITY_TO_ENTITY`.
    pub saddlebag_attach_pos_cm: [i64; 3],
    /// Local attach rotation (centimetres-as-degrees) converted 1:100 for the rot vector.
    pub saddlebag_attach_rot_cm: [i64; 3],
    /// Four trailing bool flags of `ATTACH_ENTITY_TO_ENTITY`.
    pub saddlebag_attach_flags: [bool; 4],
    /// Trailing int of `ATTACH_ENTITY_TO_ENTITY`.
    pub saddlebag_attach_p13: i64,
}

impl MountConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(MOUNT_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let state = root.get("state").ok_or(AssetError::SchemaMismatch)?;
        let landing = root.get("landing").ok_or(AssetError::SchemaMismatch)?;
        let plan = root.get("native_plan").ok_or(AssetError::SchemaMismatch)?;

        let field = |v: &Json, k: &str| -> Result<u32, AssetError> {
            let n = v.integer(k).ok_or(AssetError::SchemaMismatch)?;
            u32::try_from(n).map_err(|_| AssetError::SchemaMismatch)
        };
        let calls = |v: &Json, k: &str| -> Result<Vec<String>, AssetError> {
            v.array(k).ok_or(AssetError::SchemaMismatch)?
                .iter()
                .map(|item| item.as_str().filter(|s| !s.is_empty())
                    .map(str::to_string).ok_or(AssetError::SchemaMismatch))
                .collect()
        };
        let offset = landing.array("offset_cm").ok_or(AssetError::SchemaMismatch)?;
        if offset.len() != 3 {
            return Err(AssetError::SchemaMismatch);
        }
        let bag = root.get("saddlebag").ok_or(AssetError::SchemaMismatch)?;
        let int3 = |v: &Json, k: &str| -> Result<[i64; 3], AssetError> {
            let a = v.array(k).ok_or(AssetError::SchemaMismatch)?;
            if a.len() != 3 {
                return Err(AssetError::SchemaMismatch);
            }
            Ok([
                a[0].as_i64().ok_or(AssetError::SchemaMismatch)?,
                a[1].as_i64().ok_or(AssetError::SchemaMismatch)?,
                a[2].as_i64().ok_or(AssetError::SchemaMismatch)?,
            ])
        };
        let bools = |v: &Json, k: &str, n: usize| -> Result<Vec<bool>, AssetError> {
            let a = v.array(k).ok_or(AssetError::SchemaMismatch)?;
            if a.len() != n {
                return Err(AssetError::SchemaMismatch);
            }
            a.iter().map(|x| x.as_bool().ok_or(AssetError::SchemaMismatch)).collect()
        };
        let dismount_flags = bools(plan, "dismount_flags", 2)?;
        let attach_flags = bools(bag, "attach_flags", 4)?;
        let cfg = Self {
            schema_version: MOUNT_SCHEMA_VERSION,
            exit_timeout_frames: field(state, "exit_timeout_frames")?,
            dismount_restore_verify_frames: field(state, "dismount_restore_verify_frames")?,
            landing_offset_cm: [
                offset[0].as_i64().ok_or(AssetError::SchemaMismatch)?,
                offset[1].as_i64().ok_or(AssetError::SchemaMismatch)?,
                offset[2].as_i64().ok_or(AssetError::SchemaMismatch)?,
            ],
            signature_confirmed: plan.boolean("signature_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            mount_calls: calls(plan, "mount_calls")?,
            dismount_calls: calls(plan, "dismount_calls")?,
            status_calls: calls(plan, "status_calls")?,
            forbidden_attack_calls: calls(plan, "forbidden_attack_calls")?,
            saddlebag_confirm_calls: calls(plan, "saddlebag_confirm_calls")?,
            saddlebag_attach_calls: calls(plan, "saddlebag_attach_calls")?,
            saddlebag_detach_calls: calls(plan, "saddlebag_detach_calls")?,
            saddlebag_status_calls: calls(plan, "saddlebag_status_calls")?,
            dismount_flags: [dismount_flags[0], dismount_flags[1]],
            saddlebag_store_radius_cm: bag.integer("store_radius_cm")
                .ok_or(AssetError::SchemaMismatch)?,
            saddlebag_item_whitelist: calls(bag, "item_whitelist")?,
            saddlebag_attach_bone: bag.integer("attach_bone")
                .ok_or(AssetError::SchemaMismatch)?,
            saddlebag_attach_task_offset: bag.integer("attach_task_offset")
                .ok_or(AssetError::SchemaMismatch)?,
            saddlebag_attach_pos_cm: int3(bag, "attach_pos_cm")?,
            saddlebag_attach_rot_cm: int3(bag, "attach_rot_cm")?,
            saddlebag_attach_flags: [
                attach_flags[0], attach_flags[1], attach_flags[2], attach_flags[3],
            ],
            saddlebag_attach_p13: bag.integer("attach_p13")
                .ok_or(AssetError::SchemaMismatch)?,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_MOUNT_JSON).expect("embedded mount config must be valid")
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.exit_timeout_frames == 0
            || self.dismount_restore_verify_frames == 0
            || self.mount_calls.is_empty()
            || self.dismount_calls.is_empty()
            || self.status_calls.is_empty()
            || self.forbidden_attack_calls.is_empty()
            || self.saddlebag_confirm_calls.is_empty()
            || self.saddlebag_attach_calls.is_empty()
            || self.saddlebag_detach_calls.is_empty()
            || self.saddlebag_status_calls.is_empty()
            || self.saddlebag_store_radius_cm <= 0
            || self
                .saddlebag_item_whitelist
                .iter()
                .any(|m| m.parse::<u64>().is_err())
        {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(())
    }

    /// Whitelisted carried-item model hashes in declaration order (empty = no item table).
    pub fn saddlebag_model_hashes(&self) -> Vec<u64> {
        self.saddlebag_item_whitelist
            .iter()
            .filter_map(|m| m.parse::<u64>().ok())
            .collect()
    }

    pub fn load_log(&self) -> String {
        format!(
            "mount: loaded schema={} signature_confirmed={} forbidden_attack_calls={}",
            self.schema_version, self.signature_confirmed as u8,
            self.forbidden_attack_calls.len()
        )
    }

    /// Landing target offset in metres, derived from the centimetre manifest values.
    pub fn landing_offset(&self) -> Vec3 {
        Vec3::make(
            self.landing_offset_cm[0] as f32 / CM_PER_M,
            self.landing_offset_cm[1] as f32 / CM_PER_M,
            self.landing_offset_cm[2] as f32 / CM_PER_M,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountState {
    Closed,
    Mounting,
    Mounted,
    Dismounting,
}

impl MountState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Mounting => "mounting",
            Self::Mounted => "mounted",
            Self::Dismounting => "dismounting",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountExitReason {
    PlayerToggle,
    CompanionChanged,
    PetDied,
    PetReleased,
    EnteredInterior,
    EnteredVehicle,
    PauseMenuOpen,
    WindowUnfocused,
    ScriptException,
    SignatureUnconfirmed,
    EstablishFailed,
    ClearanceRejected,
    ForceDismount,
}

impl MountExitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlayerToggle => "player_toggle",
            Self::CompanionChanged => "companion_changed",
            Self::PetDied => "pet_died",
            Self::PetReleased => "pet_released",
            Self::EnteredInterior => "entered_interior",
            Self::EnteredVehicle => "entered_vehicle",
            Self::PauseMenuOpen => "pause_menu_open",
            Self::WindowUnfocused => "window_unfocused",
            Self::ScriptException => "script_exception",
            Self::SignatureUnconfirmed => "signature_unconfirmed",
            Self::EstablishFailed => "establish_failed",
            Self::ClearanceRejected => "clearance_rejected",
            Self::ForceDismount => "force_dismount",
        }
    }
}

/// Per-tick observations; any active flag forces dismount and player restoration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MountExitConditions {
    pub player_exit: bool,
    pub companion_changed: bool,
    pub pet_died: bool,
    pub pet_released: bool,
    pub interior: bool,
    pub vehicle: bool,
    pub pause_menu_open: bool,
    pub window_unfocused: bool,
    pub script_exception: bool,
}

impl MountExitConditions {
    pub fn first_reason(&self) -> Option<MountExitReason> {
        if self.script_exception {
            Some(MountExitReason::ScriptException)
        } else if self.window_unfocused {
            Some(MountExitReason::WindowUnfocused)
        } else if self.pause_menu_open {
            Some(MountExitReason::PauseMenuOpen)
        } else if self.pet_died {
            Some(MountExitReason::PetDied)
        } else if self.pet_released {
            Some(MountExitReason::PetReleased)
        } else if self.companion_changed {
            Some(MountExitReason::CompanionChanged)
        } else if self.interior {
            Some(MountExitReason::EnteredInterior)
        } else if self.vehicle {
            Some(MountExitReason::EnteredVehicle)
        } else if self.player_exit {
            Some(MountExitReason::PlayerToggle)
        } else {
            None
        }
    }
}

/// One observed candidate carrier and its capability-derived species label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountSubject {
    pub uid: String,
    pub species: String,
    pub carrier: (u64, u64),
    pub alive: bool,
    pub is_animal: bool,
    pub is_large_animal: bool,
}

impl MountSubject {
    pub fn is_valid(&self) -> bool {
        self.alive && (self.carrier.0 != 0 || self.carrier.1 != 0)
    }
}

/// Snapshot taken before establishing the mount so any anomaly can restore the player.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MountSnapshot {
    pub player: (u64, u64),
    pub player_pos: Vec3,
    pub carrier: (u64, u64),
}

impl MountSnapshot {
    pub fn valid(&self) -> bool {
        (self.player.0 != 0 || self.player.1 != 0)
            && self.player_pos.x.is_finite()
            && self.player_pos.y.is_finite()
            && self.player_pos.z.is_finite()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstablishOutcome {
    Active { carrier: (u64, u64) },
    PlanOnly { reason: &'static str },
    Failed { reason: &'static str },
}

/// Side effects injected into the pure controller; all native calls stay in the host adapter.
pub trait MountHost {
    fn snapshot(&mut self, subject: &MountSubject) -> MountSnapshot;
    fn establish(&mut self, cfg: &MountConfig, subject: &MountSubject) -> EstablishOutcome;
    fn remove_from_mount(&mut self, cfg: &MountConfig, snapshot: &MountSnapshot) -> bool;
    fn restore_player(&mut self, snapshot: &MountSnapshot) -> bool;
}

/// `mount: enter uid=<uid> species=<species> carrier=<a,b>`.
pub fn enter_log(subject: &MountSubject, carrier: (u64, u64)) -> String {
    format!(
        "mount: enter uid={} species={} carrier={},{}",
        subject.uid, subject.species, carrier.0, carrier.1
    )
}

/// `mount: exit reason=<...> clearance=<ok|rejected>`.
pub fn exit_log(reason: MountExitReason, clearance_ok: bool) -> String {
    format!(
        "mount: exit reason={} clearance={}",
        reason.as_str(),
        if clearance_ok { "ok" } else { "rejected" }
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttackGate {
    pub allowed: bool,
    pub reason: &'static str,
    pub log_line: String,
}

#[derive(Clone, Debug)]
pub struct MountController {
    pub cfg: MountConfig,
    pub state: MountState,
    pub subject: Option<MountSubject>,
    pub snapshot: Option<MountSnapshot>,
    pub exit_reason: Option<MountExitReason>,
    pub exit_frames: u32,
    pub restore_frames: u32,
}

impl MountController {
    pub fn with_config(cfg: MountConfig) -> Self {
        Self {
            cfg,
            state: MountState::Closed,
            subject: None,
            snapshot: None,
            exit_reason: None,
            exit_frames: 0,
            restore_frames: 0,
        }
    }

    pub fn embedded() -> Self {
        Self::with_config(MountConfig::embedded())
    }

    /// Data-driven `capability::allow(state, species, Action::Mount)`.
    pub fn available<S: CapabilityState + ?Sized>(&self, caps: &S, species: &str) -> Decision {
        capability::allow(caps, species, Action::Mount)
    }

    /// `can_attack=false` hard constraint: returns the exact denial line and never calls
    /// any combat native. Allowed only when the capability matrix enables attack.
    pub fn attack_gate<S: CapabilityState + ?Sized>(&self, caps: &S, species: &str) -> AttackGate {
        let decision = capability::allow(caps, species, Action::Attack);
        AttackGate {
            allowed: decision.allowed,
            reason: decision.reason,
            log_line: decision.log_line(species, Action::Attack),
        }
    }

    pub fn is_forbidden_combat_symbol(&self, symbol: &str) -> bool {
        self.cfg.forbidden_attack_calls.iter().any(|s| s == symbol)
    }

    /// Combat task gate used before any native dispatch; forbidden symbols are always
    /// refused for species with `can_attack=false` (notably horse).
    pub fn combat_native_callable<S: CapabilityState + ?Sized>(
        &self,
        caps: &S,
        species: &str,
        symbol: &str,
    ) -> bool {
        !self.is_forbidden_combat_symbol(symbol) && self.attack_gate(caps, species).allowed
    }

    /// `Closed -> Mounting -> Mounted` (or straight into forced `Dismounting`).
    pub fn enter<S, H>(
        &mut self,
        caps: &S,
        subject: &MountSubject,
        host: &mut H,
        probe: &mut dyn ClearanceProbe,
        clearance_cfg: &ClearanceThresholds,
        target_interior: i32,
        player_model: u64,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: MountHost + ?Sized,
    {
        if self.state != MountState::Closed {
            return Vec::new();
        }
        let cap = self.available(caps, &subject.species);
        if !cap.allowed {
            return vec![cap.log_line(&subject.species, Action::Mount)];
        }
        if !subject.is_valid() {
            return vec![format!(
                "mount: enter refused uid={} reason=invalid_subject", subject.uid
            )];
        }
        let snapshot = host.snapshot(subject);
        if !snapshot.valid() {
            return vec![format!(
                "mount: enter refused uid={} reason=invalid_snapshot", subject.uid
            )];
        }

        self.state = MountState::Mounting;
        self.subject = Some(subject.clone());
        self.snapshot = Some(snapshot);
        self.exit_frames = 0;
        self.restore_frames = 0;
        self.exit_reason = None;

        let outcome = host.establish(&self.cfg, subject);
        let observed_carrier = match &outcome {
            EstablishOutcome::Active { carrier } => *carrier,
            _ => subject.carrier,
        };
        let mut logs = vec![enter_log(subject, observed_carrier)];
        match outcome {
            EstablishOutcome::Active { carrier } => {
                self.state = MountState::Mounted;
                self.exit_reason = None;
                let mut subject = subject.clone();
                subject.carrier = carrier;
                self.subject = Some(subject);
            }
            EstablishOutcome::PlanOnly { reason } => {
                let exit_reason = if reason == "signature_unconfirmed" {
                    MountExitReason::SignatureUnconfirmed
                } else {
                    MountExitReason::EstablishFailed
                };
                self.begin_exiting(exit_reason);
                let mut subject = subject.clone();
                subject.carrier = (0, 0);
                self.subject = Some(subject);
                logs.extend(self.step_exiting(
                    caps, host, probe, clearance_cfg, target_interior, player_model,
                ));
            }
            EstablishOutcome::Failed { .. } => {
                self.begin_exiting(MountExitReason::EstablishFailed);
                let mut subject = subject.clone();
                subject.carrier = (0, 0);
                self.subject = Some(subject);
                logs.extend(self.step_exiting(
                    caps, host, probe, clearance_cfg, target_interior, player_model,
                ));
            }
        }
        logs
    }

    /// Explicit toggle / dismount request.
    pub fn request_dismount<S, H>(
        &mut self,
        caps: &S,
        host: &mut H,
        probe: &mut dyn ClearanceProbe,
        clearance_cfg: &ClearanceThresholds,
        target_interior: i32,
        player_model: u64,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: MountHost + ?Sized,
    {
        if self.state == MountState::Closed {
            return Vec::new();
        }
        self.begin_exiting(MountExitReason::PlayerToggle);
        self.step_exiting(caps, host, probe, clearance_cfg, target_interior, player_model)
    }

    /// Per-tick safety check: forced conditions always win over staying mounted.
    pub fn tick<S, H>(
        &mut self,
        conditions: &MountExitConditions,
        caps: &S,
        host: &mut H,
        probe: &mut dyn ClearanceProbe,
        clearance_cfg: &ClearanceThresholds,
        target_interior: i32,
        player_model: u64,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: MountHost + ?Sized,
    {
        if self.state == MountState::Closed {
            return Vec::new();
        }
        if let Some(reason) = conditions.first_reason() {
            self.begin_exiting(reason);
        }
        if self.state == MountState::Dismounting {
            self.step_exiting(caps, host, probe, clearance_cfg, target_interior, player_model)
        } else {
            Vec::new()
        }
    }

    /// Forced dismount on script exception or shutdown.
    pub fn force_exit<S, H>(
        &mut self,
        reason: MountExitReason,
        caps: &S,
        host: &mut H,
        probe: &mut dyn ClearanceProbe,
        clearance_cfg: &ClearanceThresholds,
        target_interior: i32,
        player_model: u64,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: MountHost + ?Sized,
    {
        if self.state == MountState::Closed {
            return Vec::new();
        }
        self.begin_exiting(reason);
        self.step_exiting(caps, host, probe, clearance_cfg, target_interior, player_model)
    }

    fn begin_exiting(&mut self, reason: MountExitReason) {
        if self.state != MountState::Dismounting {
            self.exit_frames = 0;
            self.restore_frames = 0;
            self.exit_reason = Some(reason);
            self.state = MountState::Dismounting;
        }
    }

    fn step_exiting<S, H>(
        &mut self,
        caps: &S,
        host: &mut H,
        probe: &mut dyn ClearanceProbe,
        clearance_cfg: &ClearanceThresholds,
        target_interior: i32,
        player_model: u64,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: MountHost + ?Sized,
    {
        self.exit_frames = self.exit_frames.saturating_add(1);
        let reason = self.exit_reason.unwrap_or(MountExitReason::ScriptException);
        let species = self.subject.as_ref()
            .map(|s| s.species.clone())
            .unwrap_or_default();
        let snapshot = self.snapshot.unwrap_or_default();

        let mut logs = Vec::new();
        let removed = host.remove_from_mount(&self.cfg, &snapshot);
        let target = snapshot.player_pos.add(self.cfg.landing_offset());
        let clearance_ok = removed && clearance::finalize_landing(
            probe,
            caps,
            &species,
            target_interior,
            snapshot.player,
            snapshot.player_pos,
            player_model,
            target,
            clearance_cfg,
            &mut logs,
        );
        // Always restore the original player position when anything fails; never leave the
        // player stuck on the mount.
        let restored = host.restore_player(&snapshot);
        let ok = clearance_ok && restored;
        if !ok {
            logs.push(format!(
                "mount: forced restore uid={} reason={}",
                self.subject.as_ref().map(|s| s.uid.as_str()).unwrap_or(""),
                reason.as_str()
            ));
        }
        if ok {
            self.restore_frames = self.restore_frames.saturating_add(1);
        } else {
            self.restore_frames = 0;
        }
        if !ok
            || self.restore_frames >= self.cfg.dismount_restore_verify_frames
            || self.exit_frames >= self.cfg.exit_timeout_frames
        {
            if !ok {
                logs.push(format!("mount: restore failed reason={}", reason.as_str()));
            }
            logs.push(exit_log(reason, ok));
            self.finish_exit();
            return logs;
        }
        logs
    }

    fn finish_exit(&mut self) {
        self.state = MountState::Closed;
        self.subject = None;
        self.snapshot = None;
        self.exit_reason = None;
        self.exit_frames = 0;
        self.restore_frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::{CapabilityRegistry, CapabilityTable};
    use crate::features::clearance::{ClearanceThresholds, ShapeHit};

    struct FakeMountHost {
        snapshot: MountSnapshot,
        establish: EstablishOutcome,
        remove_ok: bool,
        restore_ok: bool,
        establish_calls: usize,
        remove_calls: usize,
        restore_calls: usize,
        player_pos: Vec3,
    }

    impl FakeMountHost {
        fn confirmed() -> Self {
            Self {
                snapshot: MountSnapshot {
                    player: (100, 200),
                    player_pos: Vec3::make(1.0, 2.0, 0.0),
                    carrier: (11, 22),
                },
                establish: EstablishOutcome::Active { carrier: (11, 22) },
                remove_ok: true,
                restore_ok: true,
                establish_calls: 0,
                remove_calls: 0,
                restore_calls: 0,
                player_pos: Vec3::make(1.0, 2.0, 0.0),
            }
        }
    }

    impl MountHost for FakeMountHost {
        fn snapshot(&mut self, subject: &MountSubject) -> MountSnapshot {
            MountSnapshot { carrier: subject.carrier, ..self.snapshot }
        }
        fn establish(&mut self, _cfg: &MountConfig, _subject: &MountSubject) -> EstablishOutcome {
            self.establish_calls += 1;
            self.establish
        }
        fn remove_from_mount(&mut self, _cfg: &MountConfig, _snapshot: &MountSnapshot) -> bool {
            self.remove_calls += 1;
            self.remove_ok
        }
        fn restore_player(&mut self, snapshot: &MountSnapshot) -> bool {
            self.restore_calls += 1;
            if self.restore_ok {
                self.player_pos = snapshot.player_pos;
            }
            self.restore_ok
        }
    }

    struct FakeProbe {
        clear: bool,
        coords_writes: usize,
    }

    impl FakeProbe {
        fn clear() -> Self { Self { clear: true, coords_writes: 0 } }
    }

    impl ClearanceProbe for FakeProbe {
        fn has_collision_loaded(&mut self, _: Vec3) -> bool { true }
        fn get_safe_coord_for_ped(&mut self, at: Vec3, _: i32) -> Option<Vec3> { Some(at) }
        fn get_ground_z_and_normal(&mut self, _: Vec3) -> Option<(f32, Vec3)> {
            Some((0.0, Vec3::make(0.0, 0.0, 1.0)))
        }
        fn get_approx_floor(&mut self, _: Vec3) -> Option<f32> { Some(0.0) }
        fn has_entity_clear_los(&mut self, _: (u64, u64), _: Vec3) -> bool { true }
        fn get_model_dimensions(&mut self, _: u64) -> Option<(Vec3, Vec3)> { None }
        fn start_shape_test_capsule(&mut self, _: Vec3, _: Vec3, _: f32, _: i32, _: (u64, u64), _: i32) -> i32 {
            7
        }
        fn get_shape_test_result(&mut self, _: i32) -> Option<ShapeHit> {
            Some(ShapeHit {
                hit: !self.clear,
                end_coord: Vec3::make(1.0, 1.9, 0.25),
                normal: Vec3::make(0.0, 1.0, 0.0),
                entity: (7, 8),
            })
        }
        fn start_expensive_los(&mut self, _: Vec3, _: Vec3, _: i32, _: (u64, u64), _: i32) -> i32 {
            8
        }
        fn set_coords_no_offset(&mut self, _: (u64, u64), _: Vec3) { self.coords_writes += 1; }
        fn place_entity_on_ground(&mut self, _: (u64, u64)) {}
        fn set_ped_collision_avoidance_radius(&mut self, _: (u64, u64), _: f32) {}
        fn offset_from(&mut self, _: (u64, u64), _: Vec3) -> Vec3 { Vec3::default() }
        fn coords(&mut self, _: (u64, u64)) -> Vec3 { Vec3::default() }
    }

    fn subject(species: &str) -> MountSubject {
        MountSubject {
            uid: "horse-1".into(),
            species: species.into(),
            carrier: (11, 22),
            alive: true,
            is_animal: true,
            is_large_animal: true,
        }
    }

    fn confirmed_cfg() -> MountConfig {
        let mut cfg = MountConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    fn active_controller() -> (MountController, FakeMountHost) {
        let mut host = FakeMountHost::confirmed();
        let mut ctrl = MountController::with_config(confirmed_cfg());
        let mut probe = FakeProbe::clear();
        let logs = ctrl.enter(&CapabilityTable::embedded(), &subject("horse"), &mut host,
            &mut probe, &ClearanceThresholds::embedded(), 0, 99);
        assert_eq!(ctrl.state, MountState::Mounted);
        assert_eq!(logs[0], "mount: enter uid=horse-1 species=horse carrier=11,22");
        assert_eq!(host.establish_calls, 1);
        (ctrl, host)
    }

    #[test]
    fn embedded_config_declares_confirmed_cells_and_saddlebag_policy() {
        let cfg = MountConfig::embedded();
        assert_eq!(cfg.schema_version, 1);
        assert!(cfg.signature_confirmed, "cells are aligned with nativedb args");
        assert_eq!(cfg.exit_timeout_frames, 12);
        assert_eq!(cfg.dismount_restore_verify_frames, 1);
        assert_eq!(cfg.landing_offset_cm, [0, -120, 0]);
        assert_eq!(cfg.mount_calls.len(), 3);
        assert_eq!(cfg.dismount_calls.len(), 1);
        assert_eq!(cfg.forbidden_attack_calls.len(), 2);
        assert_eq!(cfg.dismount_flags, [false, false]);
        assert_eq!(cfg.saddlebag_store_radius_cm, 200);
        assert!(cfg.saddlebag_item_whitelist.is_empty());
        assert!(cfg.saddlebag_model_hashes().is_empty());
        assert_eq!(cfg.saddlebag_attach_bone, 0);
        assert_eq!(cfg.saddlebag_attach_task_offset, 0);
        assert_eq!(cfg.saddlebag_attach_pos_cm, [0, 0, 0]);
        assert_eq!(cfg.saddlebag_attach_rot_cm, [0, 0, 0]);
        assert_eq!(cfg.saddlebag_attach_flags, [true, false, true, false]);
        assert_eq!(cfg.saddlebag_attach_p13, 0);
        assert!(cfg.load_log().contains("signature_confirmed=1"));
        assert_eq!(MountConfig::parse("{}"), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn saddlebag_config_rejects_bad_radius_and_flag_arrays() {
        let bad_radius = EMBEDDED_MOUNT_JSON
            .replace("\"store_radius_cm\": 200", "\"store_radius_cm\": 0");
        assert_eq!(MountConfig::parse(&bad_radius), Err(AssetError::SchemaMismatch));
        let bad_flags = EMBEDDED_MOUNT_JSON.replace(
            "\"attach_flags\": [true, false, true, false]",
            "\"attach_flags\": [true]",
        );
        assert_eq!(MountConfig::parse(&bad_flags), Err(AssetError::SchemaMismatch));
        let bad_dismount = EMBEDDED_MOUNT_JSON.replace(
            "\"dismount_flags\": [false, false]",
            "\"dismount_flags\": [false]",
        );
        assert_eq!(MountConfig::parse(&bad_dismount), Err(AssetError::SchemaMismatch));
        let bad_whitelist = EMBEDDED_MOUNT_JSON
            .replace("\"item_whitelist\": []", "\"item_whitelist\": [\"not-a-hash\"]");
        assert_eq!(MountConfig::parse(&bad_whitelist), Err(AssetError::SchemaMismatch));
        let whitelist = EMBEDDED_MOUNT_JSON
            .replace("\"item_whitelist\": []", "\"item_whitelist\": [\"1234567\", \"89\"]");
        let cfg = MountConfig::parse(&whitelist).unwrap();
        assert_eq!(cfg.saddlebag_model_hashes(), vec![1234567, 89]);
    }

    #[test]
    fn config_override_changes_behavior_without_code_change() {
        let raw = EMBEDDED_MOUNT_JSON
            .replace("\"exit_timeout_frames\": 12", "\"exit_timeout_frames\": 3");
        let cfg = MountConfig::parse(&raw).unwrap();
        assert_eq!(cfg.exit_timeout_frames, 3);
        let mut bad = MountConfig::embedded();
        bad.dismount_restore_verify_frames = 0;
        assert_eq!(bad.validate(), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn capability_gate_admits_only_mount_species() {
        let caps = CapabilityTable::embedded();
        let mut probe = FakeProbe::clear();
        for species in ["dog", "cat", "bird", "alligator", "wildlife", "unknown"] {
            let mut ctrl = MountController::embedded();
            let mut host = FakeMountHost::confirmed();
            let logs = ctrl.enter(&caps, &subject(species), &mut host,
                &mut probe, &ClearanceThresholds::embedded(), 0, 99);
            assert_eq!(ctrl.state, MountState::Closed);
            assert_eq!(logs.len(), 1);
            assert_eq!(logs[0], format!(
                "capability: denied species={species} action=mount reason={}",
                if species == "unknown" { "unknown_species" } else { "no_mount" }
            ));
            assert_eq!(host.establish_calls, 0);
        }
    }

    #[test]
    fn invalid_subject_or_snapshot_does_not_establish() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = MountController::with_config(confirmed_cfg());
        let mut host = FakeMountHost::confirmed();
        let mut dead = subject("horse");
        dead.alive = false;
        let mut probe = FakeProbe::clear();
        assert_eq!(ctrl.enter(&caps, &dead, &mut host,
            &mut probe, &ClearanceThresholds::embedded(), 0, 99),
            vec!["mount: enter refused uid=horse-1 reason=invalid_subject"]);
        host.snapshot.player = (0, 0);
        assert_eq!(ctrl.enter(&caps, &subject("horse"), &mut host,
            &mut probe, &ClearanceThresholds::embedded(), 0, 99),
            vec!["mount: enter refused uid=horse-1 reason=invalid_snapshot"]);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(host.establish_calls, 0);
    }

    #[test]
    fn unconfirmed_signature_never_establishes_and_restores() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = MountController::embedded();
        let mut host = FakeMountHost::confirmed();
        host.establish = EstablishOutcome::PlanOnly { reason: "signature_unconfirmed" };
        let mut probe = FakeProbe::clear();
        let logs = ctrl.enter(&caps, &subject("horse"), &mut host,
            &mut probe, &ClearanceThresholds::embedded(), 0, 99);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(logs[0], "mount: enter uid=horse-1 species=horse carrier=11,22");
        assert_eq!(logs.last().unwrap(), "mount: exit reason=signature_unconfirmed clearance=ok");
        assert_eq!(host.remove_calls, 1);
        assert_eq!(host.restore_calls, 1);
    }

    #[test]
    fn establish_failure_forces_exit_and_restore() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = MountController::with_config(confirmed_cfg());
        let mut host = FakeMountHost::confirmed();
        host.establish = EstablishOutcome::Failed { reason: "native_failed" };
        let mut probe = FakeProbe::clear();
        let logs = ctrl.enter(&caps, &subject("horse"), &mut host,
            &mut probe, &ClearanceThresholds::embedded(), 0, 99);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=establish_failed clearance=ok");
        assert_eq!(host.restore_calls, 1);
    }

    #[test]
    fn request_dismount_runs_clearance_then_restores() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        let mut probe = FakeProbe::clear();
        let logs = ctrl.request_dismount(&caps, &mut host, &mut probe, &c, 0, 99);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(host.remove_calls, 1);
        assert_eq!(host.restore_calls, 1);
        assert_eq!(probe.coords_writes, 1);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=ok");
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: landing rejected") == false));
    }

    #[test]
    fn clearance_rejection_still_restores_player() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        let mut probe = FakeProbe { clear: false, coords_writes: 0 };
        let logs = ctrl.request_dismount(&caps, &mut host, &mut probe, &c, 0, 99);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(probe.coords_writes, 0);
        assert_eq!(host.restore_calls, 1);
        assert!(logs.iter().any(|l| l == "k9: clearance: landing rejected reason=capsule_blocked"));
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=rejected");
    }

    #[test]
    fn remove_failure_still_restores_player_without_writing_coords() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        host.remove_ok = false;
        let mut probe = FakeProbe::clear();
        let logs = ctrl.request_dismount(&caps, &mut host, &mut probe, &c, 0, 99);
        assert_eq!(ctrl.state, MountState::Closed);
        assert_eq!(probe.coords_writes, 0);
        assert_eq!(host.restore_calls, 1);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=rejected");
    }

    #[test]
    fn forced_tick_conditions_dismount_with_exact_reasons() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let cases = [
            (MountExitConditions { script_exception: true, ..Default::default() }, "script_exception"),
            (MountExitConditions { window_unfocused: true, ..Default::default() }, "window_unfocused"),
            (MountExitConditions { pause_menu_open: true, ..Default::default() }, "pause_menu_open"),
            (MountExitConditions { pet_died: true, ..Default::default() }, "pet_died"),
            (MountExitConditions { pet_released: true, ..Default::default() }, "pet_released"),
            (MountExitConditions { companion_changed: true, ..Default::default() }, "companion_changed"),
            (MountExitConditions { interior: true, ..Default::default() }, "entered_interior"),
            (MountExitConditions { vehicle: true, ..Default::default() }, "entered_vehicle"),
            (MountExitConditions { player_exit: true, ..Default::default() }, "player_toggle"),
        ];
        for (cond, expected) in cases {
            let (mut ctrl, mut host) = active_controller();
            let mut probe = FakeProbe::clear();
            let logs = ctrl.tick(&cond, &caps, &mut host, &mut probe, &c, 0, 99);
            assert_eq!(ctrl.state, MountState::Closed, "{expected}");
            assert_eq!(logs.last().unwrap(),
                &format!("mount: exit reason={expected} clearance=ok"));
            assert_eq!(host.restore_calls, 1);
        }
    }

    #[test]
    fn interior_landing_denied_for_horse_species() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        let mut probe = FakeProbe::clear();
        let logs = ctrl.request_dismount(&caps, &mut host, &mut probe, &c, 10, 99);
        assert!(logs.iter().any(|l| l ==
            "capability: denied species=horse action=enter_interior reason=no_interior"));
        assert_eq!(host.restore_calls, 1);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=rejected");
    }

    #[test]
    fn force_exit_restores_and_does_nothing_when_closed() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        let mut probe = FakeProbe::clear();
        let logs = ctrl.force_exit(MountExitReason::ForceDismount, &caps, &mut host, &mut probe, &c, 0, 99);
        assert_eq!(logs.last().unwrap(), "mount: exit reason=force_dismount clearance=ok");
        assert!(ctrl.force_exit(MountExitReason::ForceDismount, &caps, &mut host, &mut probe, &c, 0, 99).is_empty());
    }

    #[test]
    fn horse_attack_hard_constraint_denies_every_combat_native() {
        let caps = CapabilityRegistry::embedded();
        let ctrl = MountController::embedded();
        let gate = ctrl.attack_gate(&caps, "horse");
        assert!(!gate.allowed);
        assert_eq!(gate.reason, "no_attack");
        assert_eq!(gate.log_line,
            "capability: denied species=horse action=attack reason=no_attack");
        assert!(ctrl.is_forbidden_combat_symbol("TASK::TASK_COMBAT_ANIMAL_CHARGE_PED"));
        assert!(ctrl.is_forbidden_combat_symbol("TASK::TASK_COMBAT_ANIMAL_WARN"));
        for symbol in &ctrl.cfg.forbidden_attack_calls {
            assert!(!ctrl.combat_native_callable(&caps, "horse", symbol), "{symbol}");
            assert_eq!(ctrl.attack_gate(&caps, "horse").log_line,
                "capability: denied species=horse action=attack reason=no_attack");
        }
        assert!(!ctrl.combat_native_callable(&caps, "dog", "TASK::TASK_COMBAT_ANIMAL_WARN"));
        assert!(ctrl.combat_native_callable(&caps, "dog", "TASK::UNLISTED_TASK"));
    }

    #[test]
    fn cannot_enter_while_mounted_and_restore_failure_finishes_closed() {
        let caps = CapabilityTable::embedded();
        let c = ClearanceThresholds::embedded();
        let (mut ctrl, mut host) = active_controller();
        let mut enter_probe = FakeProbe::clear();
        assert!(ctrl.enter(&caps, &subject("horse"), &mut host,
            &mut enter_probe, &c, 0, 99).is_empty());
        assert_eq!(host.establish_calls, 1);
        host.restore_ok = false;
        let mut probe = FakeProbe::clear();
        let logs = ctrl.request_dismount(&caps, &mut host, &mut probe, &c, 0, 99);
        assert_eq!(ctrl.state, MountState::Closed, "anomaly never leaves the player stuck");
        assert_eq!(logs.last().unwrap(), "mount: exit reason=player_toggle clearance=rejected");
        assert_eq!(host.restore_calls, 1);
    }
}
