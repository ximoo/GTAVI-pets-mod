//! Shared first-person bird view state machine and forced-exit safety (design §2.5 / §5.6).
//!
//! Pure, offline-testable logic: capability gate, active-subject validation, camera
//! snapshot / restore bookkeeping and the declarative native call plan declaration.
//! Thresholds, FOV, dead-zone, bone index and native call names live in
//! `config/birdview.json`; there are no species branches or hardcoded limits.
//! Enemy marking reuses the shared `features/mark` chain, so every successful mark
//! produces real discoverable / entity-tag / blip state and never a drawn substitute.
//! Global post-processing is never touched here.

use crate::features::capability::{self, Action, CapabilityState, Decision};
use crate::features::mark::{self, MarkConfig, MarkState, MarkTarget};
use crate::model::{PortError, ViewMode};
use crate::ports_assets::{AssetError, Json};

pub const BIRDVIEW_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_BIRDVIEW_JSON: &str = include_str!("../../../../config/birdview.json");

/// Declarative camera / restore thresholds and native call names from `config/birdview.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BirdViewConfig {
    pub schema_version: u32,
    pub exit_timeout_frames: u32,
    pub restore_verify_frames: u32,
    pub bird_fov_deg: u32,
    pub min_fov_deg: u32,
    pub max_fov_deg: u32,
    pub head_bone_index: u32,
    pub aim_deadzone_deg: u32,
    pub script_cam_blend_frames: u32,
    pub attach_offset_cm: [i64; 3],
    pub cam_type_hash: u64,
    pub cam_create_bool: bool,
    pub attach_bool: bool,
    pub render_ease: bool,
    pub declarative_snapshot_fov_deg: u32,
    pub signature_confirmed: bool,
    pub enter_calls: Vec<String>,
    pub exit_calls: Vec<String>,
    pub status_calls: Vec<String>,
}

impl BirdViewConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(BIRDVIEW_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let restore = root.get("restore").ok_or(AssetError::SchemaMismatch)?;
        let camera = root.get("camera").ok_or(AssetError::SchemaMismatch)?;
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
        let offset = camera.array("attach_offset_cm").ok_or(AssetError::SchemaMismatch)?;
        if offset.len() != 3 {
            return Err(AssetError::SchemaMismatch);
        }
        let attach_offset_cm = [
            offset[0].as_i64().ok_or(AssetError::SchemaMismatch)?,
            offset[1].as_i64().ok_or(AssetError::SchemaMismatch)?,
            offset[2].as_i64().ok_or(AssetError::SchemaMismatch)?,
        ];
        let cfg = Self {
            schema_version: BIRDVIEW_SCHEMA_VERSION,
            exit_timeout_frames: field(restore, "exit_timeout_frames")?,
            restore_verify_frames: field(restore, "restore_verify_frames")?,
            bird_fov_deg: field(camera, "bird_fov_deg")?,
            min_fov_deg: field(camera, "min_fov_deg")?,
            max_fov_deg: field(camera, "max_fov_deg")?,
            head_bone_index: field(camera, "head_bone_index")?,
            aim_deadzone_deg: field(camera, "aim_deadzone_deg")?,
            script_cam_blend_frames: field(camera, "script_cam_blend_frames")?,
            attach_offset_cm,
            cam_type_hash: camera.integer("cam_type_hash")
                .and_then(|n| u64::try_from(n).ok()).ok_or(AssetError::SchemaMismatch)?,
            cam_create_bool: camera.boolean("cam_create_bool").ok_or(AssetError::SchemaMismatch)?,
            attach_bool: camera.boolean("attach_bool").ok_or(AssetError::SchemaMismatch)?,
            render_ease: camera.boolean("render_ease").ok_or(AssetError::SchemaMismatch)?,
            declarative_snapshot_fov_deg: field(camera, "declarative_snapshot_fov_deg")?,
            signature_confirmed: plan.boolean("signature_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            enter_calls: calls(plan, "enter_calls")?,
            exit_calls: calls(plan, "exit_calls")?,
            status_calls: calls(plan, "status_calls")?,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_BIRDVIEW_JSON).expect("embedded bird view config must be valid")
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.exit_timeout_frames == 0
            || self.restore_verify_frames == 0
            || self.min_fov_deg == 0
            || self.bird_fov_deg < self.min_fov_deg
            || self.bird_fov_deg > self.max_fov_deg
            || self.declarative_snapshot_fov_deg == 0
            || self.enter_calls.is_empty()
            || self.exit_calls.is_empty()
            || self.status_calls.is_empty()
        {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(())
    }

    pub fn load_log(&self) -> String {
        format!(
            "bird_view: loaded schema={} exit_timeout_frames={} bird_fov_deg={} signature_confirmed={}",
            self.schema_version, self.exit_timeout_frames, self.bird_fov_deg,
            self.signature_confirmed as u8
        )
    }
}

/// Snapshot of the original player camera taken when entering `Preparing`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewSnapshot {
    pub view_mode: ViewMode,
    pub fov: f32,
    pub cam_handle: (u64, u64),
    pub bird_fov: f32,
}

impl ViewSnapshot {
    pub fn valid(&self) -> bool {
        self.fov.is_finite() && self.fov > 0.0
            && self.bird_fov.is_finite() && self.bird_fov > 0.0
    }
}

pub fn view_mode_name(mode: ViewMode) -> &'static str {
    match mode {
        ViewMode::Default => "default",
        ViewMode::FirstPerson => "first_person",
        ViewMode::Scripted => "scripted",
    }
}

/// Validated live subject for one shared-view session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BirdSubject {
    pub uid: String,
    pub species: String,
    pub ent: (u64, u64),
    pub alive: bool,
    pub is_bird: bool,
}

impl BirdSubject {
    pub fn is_valid(&self) -> bool {
        self.alive && self.is_bird && (self.ent.0 != 0 || self.ent.1 != 0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BirdViewState {
    Closed,
    Preparing,
    Active,
    Exiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitReason {
    PlayerToggle,
    ProtagonistChanged,
    CompanionChanged,
    PetDied,
    PetReleased,
    EnteredInterior,
    EnteredVehicle,
    PauseMenuOpen,
    NativeFirstPersonAim,
    WindowUnfocused,
    ScriptException,
    SignatureUnconfirmed,
    PrepareFailed,
    RestoreTimeout,
    Disable,
}

impl ExitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PlayerToggle => "player_toggle",
            Self::ProtagonistChanged => "protagonist_changed",
            Self::CompanionChanged => "companion_changed",
            Self::PetDied => "pet_died",
            Self::PetReleased => "pet_released",
            Self::EnteredInterior => "entered_interior",
            Self::EnteredVehicle => "entered_vehicle",
            Self::PauseMenuOpen => "pause_menu_open",
            Self::NativeFirstPersonAim => "native_first_person_aim",
            Self::WindowUnfocused => "window_unfocused",
            Self::ScriptException => "script_exception",
            Self::SignatureUnconfirmed => "signature_unconfirmed",
            Self::PrepareFailed => "prepare_failed",
            Self::RestoreTimeout => "restore_timeout",
            Self::Disable => "disable",
        }
    }
}

/// Per-tick world / input observations; any active flag forces `Exiting`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExitConditions {
    pub player_exit: bool,
    pub protagonist_changed: bool,
    pub companion_changed: bool,
    pub pet_died: bool,
    pub pet_released: bool,
    pub interior: bool,
    pub vehicle: bool,
    pub pause_menu_open: bool,
    pub native_first_person_aim: bool,
    pub window_unfocused: bool,
    pub script_exception: bool,
}

impl ExitConditions {
    /// Highest-priority forced-exit condition, checked before any other action.
    pub fn first_reason(&self) -> Option<ExitReason> {
        if self.script_exception {
            Some(ExitReason::ScriptException)
        } else if self.window_unfocused {
            Some(ExitReason::WindowUnfocused)
        } else if self.pause_menu_open {
            Some(ExitReason::PauseMenuOpen)
        } else if self.native_first_person_aim {
            Some(ExitReason::NativeFirstPersonAim)
        } else if self.pet_died {
            Some(ExitReason::PetDied)
        } else if self.pet_released {
            Some(ExitReason::PetReleased)
        } else if self.protagonist_changed {
            Some(ExitReason::ProtagonistChanged)
        } else if self.companion_changed {
            Some(ExitReason::CompanionChanged)
        } else if self.interior {
            Some(ExitReason::EnteredInterior)
        } else if self.vehicle {
            Some(ExitReason::EnteredVehicle)
        } else if self.player_exit {
            Some(ExitReason::PlayerToggle)
        } else {
            None
        }
    }
}

/// Core camera port contract used by the shared-view controller; `ports.rs` is untouched.
pub trait CameraPort {
    fn view_mode(&self) -> ViewMode;
    fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError>;
    fn fov(&self) -> f32;
    fn set_fov(&mut self, fov: f32) -> Result<(), PortError>;
    fn cam_handle(&self) -> (u64, u64);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BeginOutcome {
    Active { cam: (u64, u64) },
    PlanOnly { reason: &'static str },
    Failed { reason: &'static str },
}

/// Host side effects injected into the pure controller.
pub trait BirdViewHost: CameraPort {
    /// Prepare the camera; with unconfirmed argument slots this must only build a plan.
    fn begin(&mut self, cfg: &BirdViewConfig, subject: &BirdSubject) -> BeginOutcome;
    /// Idempotent restore of view mode, FOV and script camera deletion.
    fn restore(&mut self, cfg: &BirdViewConfig, snapshot: &ViewSnapshot) -> bool;
    /// Forward one validated target through the shared stealth marking chain.
    fn apply_mark(
        &mut self,
        pet_name: &str,
        target: &MarkTarget,
        now_ms: u64,
        state: &mut MarkState,
    ) -> String;
}

/// `bird_view: enter uid=<uid> species=<species> cam=<a,b> prev_view=<v> fov=<n>`.
pub fn enter_log(subject: &BirdSubject, snapshot: ViewSnapshot) -> String {
    format!(
        "bird_view: enter uid={} species={} cam={},{} prev_view={} fov={:.0}",
        subject.uid, subject.species, snapshot.cam_handle.0, snapshot.cam_handle.1,
        view_mode_name(snapshot.view_mode), snapshot.fov
    )
}

/// `bird_view: exit reason=<...> restored=<0|1> frames=<n>`.
pub fn exit_log(reason: ExitReason, restored: bool, frames: u32) -> String {
    format!(
        "bird_view: exit reason={} restored={} frames={}",
        reason.as_str(), restored as u8, frames
    )
}

/// `bird_view: mark target=<a,b> ok=<0|1> view=bird_fpv`.
pub fn mark_log(target: (u64, u64), ok: bool, reason: Option<&'static str>) -> String {
    let mut line = format!(
        "bird_view: mark target={},{} ok={} view=bird_fpv",
        target.0, target.1, ok as u8
    );
    if let Some(r) = reason {
        line.push_str(&format!(" reason={r}"));
    }
    line
}

#[derive(Clone, Debug)]
pub struct BirdViewController {
    pub cfg: BirdViewConfig,
    pub state: BirdViewState,
    pub subject: Option<BirdSubject>,
    pub snapshot: Option<ViewSnapshot>,
    pub cam: (u64, u64),
    pub exit_reason: Option<ExitReason>,
    pub exit_frames: u32,
    pub restored_frames: u32,
    pub disabled_until_reload: bool,
    pub mark_state: MarkState,
}

impl BirdViewController {
    pub fn with_config(cfg: BirdViewConfig) -> Self {
        Self {
            cfg,
            state: BirdViewState::Closed,
            subject: None,
            snapshot: None,
            cam: (0, 0),
            exit_reason: None,
            exit_frames: 0,
            restored_frames: 0,
            disabled_until_reload: false,
            mark_state: MarkState::default(),
        }
    }

    pub fn embedded() -> Self {
        Self::with_config(BirdViewConfig::embedded())
    }

    /// Capability gate plus reload-scoped disable after a failed camera restore.
    pub fn available<S: CapabilityState + ?Sized>(
        &self,
        caps: &S,
        species: &str,
    ) -> Decision {
        if self.disabled_until_reload {
            return Decision {
                allowed: false,
                reason: "disabled_until_reload",
                zone: None,
            };
        }
        capability::allow(caps, species, Action::ShareFirstPersonView)
    }

    /// `Closed -> Preparing -> Active` (or straight into `Exiting` when the host cannot
    /// create a real camera). Never leaves a locked camera on refusal.
    pub fn enter<S: CapabilityState + ?Sized, H: BirdViewHost + ?Sized>(
        &mut self,
        caps: &S,
        subject: &BirdSubject,
        host: &mut H,
    ) -> Vec<String> {
        if self.state != BirdViewState::Closed {
            return Vec::new();
        }
        let cap = self.available(caps, &subject.species);
        if !cap.allowed {
            return vec![cap.log_line(&subject.species, Action::ShareFirstPersonView)];
        }
        if !subject.is_valid() {
            return vec![format!(
                "bird_view: enter refused uid={} reason=invalid_subject", subject.uid
            )];
        }
        let snapshot = ViewSnapshot {
            view_mode: host.view_mode(),
            fov: host.fov(),
            cam_handle: host.cam_handle(),
            bird_fov: self.cfg.bird_fov_deg as f32,
        };
        if !snapshot.valid() {
            return vec![format!(
                "bird_view: enter refused uid={} reason=invalid_snapshot", subject.uid
            )];
        }

        self.state = BirdViewState::Preparing;
        self.subject = Some(subject.clone());
        self.snapshot = Some(snapshot);
        self.cam = snapshot.cam_handle;
        self.exit_frames = 0;
        self.restored_frames = 0;
        let outcome = host.begin(&self.cfg, subject);
        let enter_snapshot = match &outcome {
            BeginOutcome::Active { cam } => ViewSnapshot { cam_handle: *cam, ..snapshot },
            _ => snapshot,
        };
        let mut logs = vec![enter_log(subject, enter_snapshot)];

        match outcome {
            BeginOutcome::Active { cam } => {
                self.state = BirdViewState::Active;
                self.cam = cam;
            }
            BeginOutcome::PlanOnly { reason } => {
                let exit_reason = if reason == "signature_unconfirmed" {
                    ExitReason::SignatureUnconfirmed
                } else {
                    ExitReason::PrepareFailed
                };
                self.begin_exiting(exit_reason);
                logs.extend(self.step_exiting(host));
            }
            BeginOutcome::Failed { .. } => {
                self.begin_exiting(ExitReason::PrepareFailed);
                logs.extend(self.step_exiting(host));
            }
        }
        logs
    }

    /// Mark one enemy through the shared `features/mark` chain; only valid while `Active`.
    pub fn mark<S: CapabilityState + ?Sized, H: BirdViewHost + ?Sized>(
        &mut self,
        caps: &S,
        mark_cfg: &MarkConfig,
        pet_name: &str,
        candidates: &[MarkTarget],
        now_ms: u64,
        host: &mut H,
    ) -> Vec<String> {
        if self.state != BirdViewState::Active {
            return Vec::new();
        }
        let Some(subject) = self.subject.clone() else {
            return Vec::new();
        };
        let decision = mark::evaluate(
            caps, mark_cfg, &self.mark_state, pet_name, &subject.species, candidates, now_ms,
        );
        if let Some(target) = decision.target {
            let stealth_line = host.apply_mark(pet_name, &target, now_ms, &mut self.mark_state);
            let attempt = self.mark_state.last_attempt.as_ref()
                .filter(|a| a.target == target.ent);
            let ok = attempt.is_some_and(|a| a.ok);
            let reason = if ok { None } else { Some(attempt.map(|a| a.reason).unwrap_or("error")) };
            vec![mark_log(target.ent, ok, reason), stealth_line]
        } else {
            let probe = candidates.iter()
                .find(|t| t.valid_coords())
                .map(|t| t.ent)
                .unwrap_or((0, 0));
            let mut logs = Vec::new();
            if !decision.capability.allowed {
                logs.push(decision.capability.log_line(&subject.species, Action::StealthMark));
            }
            logs.push(mark::log_result(pet_name, probe, false, decision.reason));
            logs.push(mark_log(probe, false, Some(decision.reason)));
            logs
        }
    }

    /// Per-tick safety check: any forced condition wins and drives `Exiting`.
    pub fn tick<H: BirdViewHost + ?Sized>(
        &mut self,
        conditions: &ExitConditions,
        host: &mut H,
    ) -> Vec<String> {
        if self.state == BirdViewState::Closed {
            return Vec::new();
        }
        if let Some(reason) = conditions.first_reason() {
            self.begin_exiting(reason);
        }
        if self.state == BirdViewState::Exiting {
            self.step_exiting(host)
        } else {
            Vec::new()
        }
    }

    /// Explicit forced exit (script exception, shutdown, etc.).
    pub fn force_exit<H: BirdViewHost + ?Sized>(
        &mut self,
        reason: ExitReason,
        host: &mut H,
    ) -> Vec<String> {
        if self.state == BirdViewState::Closed {
            return Vec::new();
        }
        self.begin_exiting(reason);
        self.step_exiting(host)
    }

    fn begin_exiting(&mut self, reason: ExitReason) {
        if self.state != BirdViewState::Exiting {
            self.exit_frames = 0;
            self.restored_frames = 0;
            self.exit_reason = Some(reason);
            self.state = BirdViewState::Exiting;
        }
    }

    fn step_exiting<H: BirdViewHost + ?Sized>(&mut self, host: &mut H) -> Vec<String> {
        self.exit_frames = self.exit_frames.saturating_add(1);
        let reason = self.exit_reason.unwrap_or(ExitReason::ScriptException);
        let snapshot = self.snapshot.unwrap_or(ViewSnapshot {
            view_mode: host.view_mode(),
            fov: host.fov(),
            cam_handle: host.cam_handle(),
            bird_fov: self.cfg.bird_fov_deg as f32,
        });
        if host.restore(&self.cfg, &snapshot) {
            self.restored_frames = self.restored_frames.saturating_add(1);
        } else {
            self.restored_frames = 0;
        }
        if self.restored_frames >= self.cfg.restore_verify_frames {
            let line = exit_log(reason, true, self.exit_frames);
            self.finish_exit(host, &snapshot, true);
            return vec![line];
        }
        if self.exit_frames >= self.cfg.exit_timeout_frames {
            self.disabled_until_reload = true;
            let lines = vec![
                format!("bird_view: restore failed reason={}", reason.as_str()),
                exit_log(ExitReason::RestoreTimeout, false, self.exit_frames),
            ];
            self.finish_exit(host, &snapshot, false);
            return lines;
        }
        Vec::new()
    }

    fn finish_exit<H: BirdViewHost + ?Sized>(
        &mut self,
        host: &mut H,
        snapshot: &ViewSnapshot,
        restored: bool,
    ) {
        if !restored {
            let _ = host.set_view_mode(snapshot.view_mode);
            let _ = host.set_fov(snapshot.fov);
        }
        self.state = BirdViewState::Closed;
        self.subject = None;
        self.snapshot = None;
        self.cam = (0, 0);
        self.exit_reason = None;
        self.exit_frames = 0;
        self.restored_frames = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeCamera {
        view_mode: ViewMode,
        fov: f32,
        cam: (u64, u64),
        begin_outcome: Option<BeginOutcome>,
        restore_results: VecDeque<bool>,
        begin_calls: usize,
        restore_calls: usize,
        local_restore_calls: usize,
    }

    impl CameraPort for FakeCamera {
        fn view_mode(&self) -> ViewMode { self.view_mode }
        fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError> {
            self.view_mode = mode;
            self.local_restore_calls += 1;
            Ok(())
        }
        fn fov(&self) -> f32 { self.fov }
        fn set_fov(&mut self, fov: f32) -> Result<(), PortError> {
            if !fov.is_finite() || fov <= 0.0 { return Err(PortError::InvalidArgument); }
            self.fov = fov;
            self.local_restore_calls += 1;
            Ok(())
        }
        fn cam_handle(&self) -> (u64, u64) { self.cam }
    }

    impl BirdViewHost for FakeCamera {
        fn begin(&mut self, cfg: &BirdViewConfig, _subject: &BirdSubject) -> BeginOutcome {
            self.begin_calls += 1;
            if let Some(outcome) = self.begin_outcome.clone() {
                return outcome;
            }
            self.view_mode = ViewMode::FirstPerson;
            self.fov = cfg.bird_fov_deg as f32;
            self.cam = (4097, 8194);
            BeginOutcome::Active { cam: self.cam }
        }
        fn restore(&mut self, cfg: &BirdViewConfig, snapshot: &ViewSnapshot) -> bool {
            self.restore_calls += 1;
            let ok = self.restore_results.pop_front().unwrap_or(true);
            if ok {
                self.view_mode = snapshot.view_mode;
                self.fov = snapshot.fov;
                self.cam = snapshot.cam_handle;
            }
            let _ = cfg;
            ok
        }
        fn apply_mark(
            &mut self,
            pet_name: &str,
            target: &MarkTarget,
            now_ms: u64,
            state: &mut MarkState,
        ) -> String {
            state.record_result(pet_name, target.ent, now_ms, true, "ready")
        }
    }

    fn subject() -> BirdSubject {
        BirdSubject {
            uid: "7".into(),
            species: "bird".into(),
            ent: (11, 22),
            alive: true,
            is_bird: true,
        }
    }

    fn active_controller() -> (BirdViewController, FakeCamera) {
        let mut host = FakeCamera { view_mode: ViewMode::Default, fov: 72.0, ..Default::default() };
        let mut ctrl = BirdViewController::embedded();
        let logs = ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host);
        assert_eq!(ctrl.state, BirdViewState::Active);
        assert_eq!(logs[0],
            "bird_view: enter uid=7 species=bird cam=4097,8194 prev_view=default fov=72");
        (ctrl, host)
    }

    fn target() -> MarkTarget {
        MarkTarget {
            ent: (4097, 8194),
            distance_cm: 300.0,
            angle_deg: 5.0,
            hp: 100,
            alive: true,
            hostile: true,
            target_type: "hostile_ped".into(),
            already_tagged: false,
        }
    }

    #[test]
    fn embedded_config_parses_and_declares_confirmed_plan() {
        let cfg = BirdViewConfig::embedded();
        assert_eq!(cfg.schema_version, 1);
        assert_eq!(cfg.exit_timeout_frames, 12);
        assert_eq!(cfg.bird_fov_deg, 95);
        assert_eq!(cfg.attach_offset_cm, [0, 0, 0]);
        assert_eq!(cfg.cam_type_hash, 26_379_945);
        assert!(cfg.cam_create_bool);
        assert!(cfg.attach_bool);
        assert!(cfg.render_ease);
        assert_eq!(cfg.declarative_snapshot_fov_deg, 60);
        assert!(cfg.signature_confirmed);
        assert_eq!(cfg.enter_calls.len(), 4);
        assert_eq!(cfg.exit_calls.len(), 3);
        assert!(cfg.load_log().contains("signature_confirmed=1"));
        assert_eq!(BirdViewConfig::parse("{}"), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn config_override_changes_timeout_without_code_change() {
        let raw = EMBEDDED_BIRDVIEW_JSON
            .replace("\"exit_timeout_frames\": 12", "\"exit_timeout_frames\": 3");
        let cfg = BirdViewConfig::parse(&raw).unwrap();
        assert_eq!(cfg.exit_timeout_frames, 3);
    }

    #[test]
    fn invalid_config_is_rejected() {
        let mut cfg = BirdViewConfig::embedded();
        cfg.bird_fov_deg = 10;
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = BirdViewConfig::embedded();
        cfg.exit_timeout_frames = 0;
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = BirdViewConfig::embedded();
        cfg.exit_calls.clear();
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
        cfg = BirdViewConfig::embedded();
        cfg.declarative_snapshot_fov_deg = 0;
        assert_eq!(cfg.validate(), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn capability_gate_admits_only_matrix_species() {
        let caps = CapabilityTable::embedded();
        for species in ["dog", "cat", "horse", "alligator", "wildlife", "unknown"] {
            let mut subj = subject();
            subj.species = species.into();
            let mut ctrl = BirdViewController::embedded();
            let mut host = FakeCamera { view_mode: ViewMode::Default, fov: 72.0, ..Default::default() };
            let logs = ctrl.enter(&caps, &subj, &mut host);
            assert_eq!(ctrl.state, BirdViewState::Closed);
            assert_eq!(logs.len(), 1);
            assert!(logs[0].starts_with(&format!(
                "capability: denied species={species} action=share_first_person_view reason="
            )));
            assert_eq!(host.begin_calls, 0);
        }
    }

    #[test]
    fn enter_snapshots_original_view_mode_and_fov() {
        let (ctrl, host) = active_controller();
        let snap = ctrl.snapshot.unwrap();
        assert_eq!(snap.view_mode, ViewMode::Default);
        assert_eq!(snap.fov, 72.0);
        assert_eq!(snap.bird_fov, 95.0);
        assert_eq!(host.view_mode, ViewMode::FirstPerson);
        assert_eq!(host.fov, 95.0);
        assert_eq!(ctrl.cam, (4097, 8194));
    }

    #[test]
    fn invalid_subject_or_snapshot_never_enters_preparing() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = BirdViewController::embedded();
        let mut host = FakeCamera { view_mode: ViewMode::Default, fov: 72.0, ..Default::default() };
        let mut dead = subject();
        dead.alive = false;
        assert_eq!(ctrl.enter(&caps, &dead, &mut host)[0],
            "bird_view: enter refused uid=7 reason=invalid_subject");
        let mut not_bird = subject();
        not_bird.is_bird = false;
        assert_eq!(ctrl.enter(&caps, &not_bird, &mut host)[0],
            "bird_view: enter refused uid=7 reason=invalid_subject");
        host.fov = f32::NAN;
        assert_eq!(ctrl.enter(&caps, &subject(), &mut host)[0],
            "bird_view: enter refused uid=7 reason=invalid_snapshot");
        assert_eq!(ctrl.state, BirdViewState::Closed);
    }

    #[test]
    fn unconfirmed_signature_exits_immediately_and_restores() {
        let mut host = FakeCamera {
            view_mode: ViewMode::Default,
            fov: 72.0,
            begin_outcome: Some(BeginOutcome::PlanOnly { reason: "signature_unconfirmed" }),
            ..Default::default()
        };
        let mut ctrl = BirdViewController::embedded();
        let logs = ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host);
        assert_eq!(ctrl.state, BirdViewState::Closed);
        assert_eq!(logs[0], "bird_view: enter uid=7 species=bird cam=0,0 prev_view=default fov=72");
        assert_eq!(logs[1], "bird_view: exit reason=signature_unconfirmed restored=1 frames=1");
        assert_eq!(host.view_mode, ViewMode::Default);
        assert_eq!(host.fov, 72.0);
        assert!(!ctrl.disabled_until_reload);
    }

    #[test]
    fn prepare_failure_exits_and_restores() {
        let mut host = FakeCamera {
            view_mode: ViewMode::Default,
            fov: 72.0,
            begin_outcome: Some(BeginOutcome::Failed { reason: "native_failed" }),
            ..Default::default()
        };
        let mut ctrl = BirdViewController::embedded();
        let logs = ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host);
        assert_eq!(ctrl.state, BirdViewState::Closed);
        assert_eq!(logs[1], "bird_view: exit reason=prepare_failed restored=1 frames=1");
        assert_eq!(host.view_mode, ViewMode::Default);
    }

    #[test]
    fn mark_in_active_reuses_shared_chain_and_logs_both_lines() {
        let (mut ctrl, mut host) = active_controller();
        let logs = ctrl.mark(&CapabilityTable::embedded(), &MarkConfig::embedded(),
            "Mimi", &[target()], 1000, &mut host);
        assert_eq!(logs, vec![
            "bird_view: mark target=4097,8194 ok=1 view=bird_fpv",
            "stealth: mark pet=Mimi target=4097,8194 ok=1",
        ]);
        assert!(ctrl.mark_state.is_tagged((4097, 8194)));
    }

    #[test]
    fn mark_denied_emits_capability_and_failure_logs() {
        let mut caps = CapabilityTable::embedded();
        caps.species.get_mut("bird").unwrap().can_stealth_mark = false;
        let (mut ctrl, mut host) = active_controller();
        let logs = ctrl.mark(&caps, &MarkConfig::embedded(), "Mimi", &[target()], 1000, &mut host);
        assert_eq!(logs[0],
            "capability: denied species=bird action=stealth_mark reason=no_stealth_mark");
        assert_eq!(logs[1], "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=no_stealth_mark");
        assert_eq!(logs[2], "bird_view: mark target=4097,8194 ok=0 view=bird_fpv reason=no_stealth_mark");
    }

    #[test]
    fn mark_outside_active_emits_nothing() {
        let mut ctrl = BirdViewController::embedded();
        let mut host = FakeCamera::default();
        assert!(ctrl.mark(&CapabilityTable::embedded(), &MarkConfig::embedded(),
            "Mimi", &[target()], 1000, &mut host).is_empty());
    }

    fn assert_forced_exit(conditions: ExitConditions, expected: ExitReason) {
        let (mut ctrl, mut host) = active_controller();
        let logs = ctrl.tick(&conditions, &mut host);
        assert_eq!(ctrl.state, BirdViewState::Closed, "reason={expected:?}");
        assert_eq!(logs, vec![format!(
            "bird_view: exit reason={} restored=1 frames=1", expected.as_str()
        )]);
        assert_eq!(host.view_mode, ViewMode::Default);
        assert_eq!(host.fov, 72.0);
        assert_eq!(host.cam, (0, 0));
    }

    #[test]
    fn player_toggle_force_exit_restores_camera() {
        assert_forced_exit(ExitConditions { player_exit: true, ..Default::default() },
            ExitReason::PlayerToggle);
    }

    #[test]
    fn protagonist_changed_force_exit_restores_camera() {
        assert_forced_exit(ExitConditions { protagonist_changed: true, ..Default::default() },
            ExitReason::ProtagonistChanged);
    }

    #[test]
    fn companion_changed_force_exit_restores_camera() {
        assert_forced_exit(ExitConditions { companion_changed: true, ..Default::default() },
            ExitReason::CompanionChanged);
    }

    #[test]
    fn pet_died_force_exit_restores_camera() {
        assert_forced_exit(ExitConditions { pet_died: true, ..Default::default() },
            ExitReason::PetDied);
    }

    #[test]
    fn pet_released_force_exit_restores_camera() {
        assert_forced_exit(ExitConditions { pet_released: true, ..Default::default() },
            ExitReason::PetReleased);
    }

    #[test]
    fn interior_and_vehicle_force_exit_restore_camera() {
        assert_forced_exit(ExitConditions { interior: true, ..Default::default() },
            ExitReason::EnteredInterior);
        assert_forced_exit(ExitConditions { vehicle: true, ..Default::default() },
            ExitReason::EnteredVehicle);
    }

    #[test]
    fn pause_menu_and_native_aim_force_exit_restore_camera() {
        assert_forced_exit(ExitConditions { pause_menu_open: true, ..Default::default() },
            ExitReason::PauseMenuOpen);
        assert_forced_exit(ExitConditions { native_first_person_aim: true, ..Default::default() },
            ExitReason::NativeFirstPersonAim);
    }

    #[test]
    fn unfocus_and_script_exception_force_exit_restore_camera() {
        assert_forced_exit(ExitConditions { window_unfocused: true, ..Default::default() },
            ExitReason::WindowUnfocused);
        assert_forced_exit(ExitConditions { script_exception: true, ..Default::default() },
            ExitReason::ScriptException);
    }

    #[test]
    fn force_exit_priority_follows_safety_order() {
        let all = ExitConditions {
            player_exit: true, protagonist_changed: true, companion_changed: true,
            pet_died: true, pet_released: true, interior: true, vehicle: true,
            pause_menu_open: true, native_first_person_aim: true, window_unfocused: true,
            script_exception: true,
        };
        assert_eq!(all.first_reason(), Some(ExitReason::ScriptException));
    }

    #[test]
    fn restore_timeout_disables_capability_until_reload() {
        let (mut ctrl, mut host) = active_controller();
        let timeout_frames = ctrl.cfg.exit_timeout_frames;
        for _ in 0..timeout_frames {
            host.restore_results.push_back(false);
        }
        let mut logs = Vec::new();
        logs.extend(ctrl.tick(&ExitConditions { player_exit: true, ..Default::default() }, &mut host));
        assert_eq!(ctrl.state, BirdViewState::Exiting);
        assert!(logs.is_empty());
        for _ in 1..timeout_frames {
            logs.extend(ctrl.tick(&ExitConditions::default(), &mut host));
        }
        assert_eq!(ctrl.state, BirdViewState::Closed);
        assert_eq!(logs, vec![
            "bird_view: restore failed reason=player_toggle".to_string(),
            format!("bird_view: exit reason=restore_timeout restored=0 frames={timeout_frames}"),
        ]);
        assert!(ctrl.disabled_until_reload);
        assert_eq!(host.view_mode, ViewMode::Default);
        assert_eq!(host.fov, 72.0);
        let denied = ctrl.available(&CapabilityTable::embedded(), "bird");
        assert_eq!(denied.reason, "disabled_until_reload");
        let logs = ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host);
        assert_eq!(logs[0],
            "capability: denied species=bird action=share_first_person_view reason=disabled_until_reload");
    }

    #[test]
    fn exiting_retries_restore_each_tick_until_confirmed() {
        let (mut ctrl, mut host) = active_controller();
        host.restore_results.push_back(false);
        host.restore_results.push_back(true);
        ctrl.tick(&ExitConditions { window_unfocused: true, ..Default::default() }, &mut host);
        assert_eq!(ctrl.state, BirdViewState::Exiting);
        assert_eq!(host.restore_calls, 1);
        let logs = ctrl.tick(&ExitConditions::default(), &mut host);
        assert_eq!(ctrl.state, BirdViewState::Closed);
        assert_eq!(logs, vec!["bird_view: exit reason=window_unfocused restored=1 frames=2"]);
        assert_eq!(host.restore_calls, 2);
        assert!(!ctrl.disabled_until_reload);
    }

    #[test]
    fn force_exit_works_outside_tick_and_closed_ignores_it() {
        let (mut ctrl, mut host) = active_controller();
        let logs = ctrl.force_exit(ExitReason::ScriptException, &mut host);
        assert_eq!(logs, vec!["bird_view: exit reason=script_exception restored=1 frames=1"]);
        assert!(ctrl.force_exit(ExitReason::PlayerToggle, &mut host).is_empty());
        let (mut ctrl, mut host) = active_controller();
        assert_eq!(ctrl.force_exit(ExitReason::Disable, &mut host),
            vec!["bird_view: exit reason=disable restored=1 frames=1"]);
    }

    #[test]
    fn cannot_enter_while_active_or_exiting() {
        let (mut ctrl, mut host) = active_controller();
        assert!(ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host).is_empty());
        assert_eq!(host.begin_calls, 1);
        host.restore_results.push_back(false);
        ctrl.tick(&ExitConditions { player_exit: true, ..Default::default() }, &mut host);
        assert_eq!(ctrl.state, BirdViewState::Exiting);
        assert!(ctrl.enter(&CapabilityTable::embedded(), &subject(), &mut host).is_empty());
    }
}
