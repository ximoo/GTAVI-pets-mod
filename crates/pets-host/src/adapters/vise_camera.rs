//! VISE host adapter for the shared first-person bird view (design §2.5 / §5.6).
//!
//! Uses named generated symbols from `pets_abi::natives` exclusively. Every argument cell
//! list is built per symbol from the authoritative 1.0.2.1 signature (`args` / `params` of
//! the nativedb and the typed ViceHook SDK `natives.h`):
//!
//! - `CREATE_CAMERA(Hash, BOOL)` -> 2 cells
//! - `ATTACH_CAM_TO_PED_BONE(int, Entity, int, Vector3, BOOL)` -> 7 cells
//! - `SET_CAM_FOV(int, float)` -> 2 cells
//! - `RENDER_SCRIPT_CAMS(BOOL, BOOL, int, BOOL, BOOL, int)` -> 6 cells
//! - `STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP(BOOL, float, int, BOOL)` -> 4 cells
//! - `DESTROY_CAM(int, BOOL)` -> 2 cells
//!
//! Nonlinear tunables (FOV, bone index, blend frames, flags, camera type hash) come from
//! `config/birdview.json`. Global post-processing / pause-menu state is never touched.

use pets_abi::natives::CAMERA::{
    ATTACH_CAM_TO_PED_BONE, CREATE_CAMERA, DESTROY_CAM, GET_GAMEPLAY_CAM_FOV,
    IS_FIRST_PERSON_AIM_CAM_ACTIVE, RENDER_SCRIPT_CAMS, SET_CAM_FOV,
    STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP,
};
use pets_abi::natives::ENTITY::IS_ENTITY_DEAD;
use pets_abi::natives::ENTITY::_GET_IS_BIRD;
use pets_abi::natives::INTERIOR::GET_INTERIOR_FROM_ENTITY;
use pets_abi::natives::PED::IS_PED_IN_ANY_VEHICLE;
use pets_abi::VISE_OK;
use pets_core::api::legacy::birdview::{
    BeginOutcome, BirdSubject, BirdViewConfig, BirdViewHost, BirdViewController, CameraPort,
    ExitConditions, ViewSnapshot,
};
use pets_core::api::legacy::mark::{MarkConfig, MarkState, MarkTarget};
use pets_core::model::{PortError, ViewMode};
use pets_native::NativeResult;

use crate::adapters::vise_mark::MarkHost;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub use crate::adapters::vise_mark::NativeInvoke;

pub const ENTER_SYMBOL_ORDER: [&str; 4] = [
    "CAMERA::CREATE_CAMERA",
    "CAMERA::ATTACH_CAM_TO_PED_BONE",
    "CAMERA::SET_CAM_FOV",
    "CAMERA::RENDER_SCRIPT_CAMS",
];

pub const EXIT_SYMBOL_ORDER: [&str; 3] = [
    "CAMERA::STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP",
    "CAMERA::SET_CAM_FOV",
    "CAMERA::DESTROY_CAM",
];

pub const STATUS_SYMBOL_ORDER: [&str; 6] = [
    "CAMERA::GET_GAMEPLAY_CAM_FOV",
    "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE",
    "ENTITY::IS_ENTITY_DEAD",
    "ENTITY::_GET_IS_BIRD",
    "INTERIOR::GET_INTERIOR_FROM_ENTITY",
    "PED::IS_PED_IN_ANY_VEHICLE",
];

/// Which call group a symbol is being built for (`SET_CAM_FOV` carries the bird FOV on enter
/// and the restored FOV on exit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanPhase {
    Enter,
    Exit,
    Status,
}

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

fn bool_cell(v: bool) -> u64 {
    v as u64
}

/// Vector3 cells: `x,y` packed into cell 0, `z` in cell 1 (ViceHook SDK `types.h`).
fn vec3_cells(x: f32, y: f32, z: f32) -> [u64; 2] {
    [(x.to_bits() as u64) | ((y.to_bits() as u64) << 32), z.to_bits() as u64]
}

/// Named symbol -> authoritative generated hash; no bare hashes appear outside tests.
pub fn resolve_camera_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "CAMERA::CREATE_CAMERA" => Some(("CAMERA::CREATE_CAMERA", CREATE_CAMERA)),
        "CAMERA::ATTACH_CAM_TO_PED_BONE" => {
            Some(("CAMERA::ATTACH_CAM_TO_PED_BONE", ATTACH_CAM_TO_PED_BONE))
        }
        "CAMERA::SET_CAM_FOV" => Some(("CAMERA::SET_CAM_FOV", SET_CAM_FOV)),
        "CAMERA::RENDER_SCRIPT_CAMS" => Some(("CAMERA::RENDER_SCRIPT_CAMS", RENDER_SCRIPT_CAMS)),
        "CAMERA::STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP" => Some((
            "CAMERA::STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP",
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP,
        )),
        "CAMERA::DESTROY_CAM" => Some(("CAMERA::DESTROY_CAM", DESTROY_CAM)),
        "CAMERA::GET_GAMEPLAY_CAM_FOV" => {
            Some(("CAMERA::GET_GAMEPLAY_CAM_FOV", GET_GAMEPLAY_CAM_FOV))
        }
        "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE" => Some((
            "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE",
            IS_FIRST_PERSON_AIM_CAM_ACTIVE,
        )),
        "ENTITY::IS_ENTITY_DEAD" => Some(("ENTITY::IS_ENTITY_DEAD", IS_ENTITY_DEAD)),
        "ENTITY::_GET_IS_BIRD" => Some(("ENTITY::_GET_IS_BIRD", _GET_IS_BIRD)),
        "INTERIOR::GET_INTERIOR_FROM_ENTITY" => Some((
            "INTERIOR::GET_INTERIOR_FROM_ENTITY",
            GET_INTERIOR_FROM_ENTITY,
        )),
        "PED::IS_PED_IN_ANY_VEHICLE" => {
            Some(("PED::IS_PED_IN_ANY_VEHICLE", IS_PED_IN_ANY_VEHICLE))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraCallPlan {
    pub confirmed: bool,
    pub enter: Vec<CameraCall>,
    pub exit: Vec<CameraCall>,
    pub status: Vec<CameraCall>,
}

/// Cells of an entity-argument probe symbol (`entity` = 2 cells; `IS_PED_IN_ANY_VEHICLE`
/// additionally takes three BOOL cells).
pub fn entity_arg_cells(symbol: &str, ent: (u64, u64)) -> Option<Vec<u64>> {
    match symbol {
        "ENTITY::IS_ENTITY_DEAD" | "ENTITY::_GET_IS_BIRD" | "INTERIOR::GET_INTERIOR_FROM_ENTITY" => {
            Some(vec![ent.0, ent.1])
        }
        "PED::IS_PED_IN_ANY_VEHICLE" => Some(vec![ent.0, ent.1, 0, 0, 0]),
        _ => None,
    }
}

/// Argument cells for one symbol in the given phase, matching the authoritative VM arity.
/// `cam` is the camera handle used by attach / fov / destroy; `restore_fov` is applied by the
/// exit-phase `SET_CAM_FOV`.
pub fn symbol_cells(
    cfg: &BirdViewConfig,
    symbol: &str,
    phase: PlanPhase,
    subject: &BirdSubject,
    cam: (u64, u64),
    restore_fov: f32,
) -> Option<Vec<u64>> {
    let cam_id = cam.0 as u32 as u64;
    match symbol {
        "CAMERA::CREATE_CAMERA" => Some(vec![
            cfg.cam_type_hash & 0xFFFF_FFFF,
            bool_cell(cfg.cam_create_bool),
        ]),
        "CAMERA::ATTACH_CAM_TO_PED_BONE" => {
            let offset = vec3_cells(
                cfg.attach_offset_cm[0] as f32,
                cfg.attach_offset_cm[1] as f32,
                cfg.attach_offset_cm[2] as f32,
            );
            Some(vec![
                cam_id,
                subject.ent.0,
                subject.ent.1,
                cfg.head_bone_index as u64,
                offset[0],
                offset[1],
                bool_cell(cfg.attach_bool),
            ])
        }
        "CAMERA::SET_CAM_FOV" => {
            let fov = if phase == PlanPhase::Exit { restore_fov } else { cfg.bird_fov_deg as f32 };
            Some(vec![cam_id, fov.to_bits() as u64])
        }
        "CAMERA::RENDER_SCRIPT_CAMS" => Some(vec![
            1,
            bool_cell(cfg.render_ease),
            cfg.script_cam_blend_frames as u64,
            1,
            1,
            0,
        ]),
        "CAMERA::STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP" => Some(vec![
            1,
            (cfg.script_cam_blend_frames as f32).to_bits() as u64,
            0,
            1,
        ]),
        "CAMERA::DESTROY_CAM" => Some(vec![cam_id, 0]),
        "CAMERA::GET_GAMEPLAY_CAM_FOV" | "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE" => {
            Some(Vec::new())
        }
        _ => entity_arg_cells(symbol, subject.ent),
    }
}

fn build_calls(
    cfg: &BirdViewConfig,
    declared: &[String],
    phase: PlanPhase,
    subject: &BirdSubject,
    cam: (u64, u64),
    restore_fov: f32,
) -> Option<Vec<CameraCall>> {
    declared
        .iter()
        .map(|name| {
            let (symbol, hash) = resolve_camera_native(name)?;
            let cells = symbol_cells(cfg, symbol, phase, subject, cam, restore_fov)?;
            Some(CameraCall { symbol, hash, cells })
        })
        .collect()
}

/// Build candidate call cells from config + subject + snapshot without calling any native.
/// Returns `None` if a declared symbol is not in the authoritative whitelist.
pub fn build_plan(
    cfg: &BirdViewConfig,
    subject: &BirdSubject,
    snapshot: &ViewSnapshot,
) -> Option<CameraCallPlan> {
    let enter = build_calls(
        cfg, &cfg.enter_calls, PlanPhase::Enter, subject, snapshot.cam_handle, snapshot.fov,
    )?;
    let exit = build_calls(
        cfg, &cfg.exit_calls, PlanPhase::Exit, subject, snapshot.cam_handle, snapshot.fov,
    )?;
    let status = build_calls(
        cfg, &cfg.status_calls, PlanPhase::Status, subject, snapshot.cam_handle, snapshot.fov,
    )?;
    Some(CameraCallPlan { confirmed: cfg.signature_confirmed, enter, exit, status })
}

pub struct CameraHost {
    pub cfg: BirdViewConfig,
    invoke: NativeInvoke,
    mark: MarkHost,
    last_plan: Option<CameraCallPlan>,
    last_reason: &'static str,
    last_subject: Option<BirdSubject>,
    view_mode: ViewMode,
    fov: f32,
    cam_handle: (u64, u64),
    cam_created: bool,
    script_cams_active: bool,
}

impl CameraHost {
    pub fn embedded() -> Self {
        Self::with_config(
            BirdViewConfig::embedded(),
            MarkConfig::embedded(),
            production_invoke,
        )
    }

    pub fn with_config(
        cfg: BirdViewConfig,
        mark_cfg: MarkConfig,
        invoke: NativeInvoke,
    ) -> Self {
        Self {
            cfg,
            invoke,
            mark: MarkHost::with_config(mark_cfg, invoke),
            last_plan: None,
            last_reason: "none",
            last_subject: None,
            view_mode: ViewMode::Default,
            fov: 0.0,
            cam_handle: (0, 0),
            cam_created: false,
            script_cams_active: false,
        }
    }

    pub fn last_plan(&self) -> Option<&CameraCallPlan> {
        self.last_plan.as_ref()
    }

    pub fn last_reason(&self) -> &'static str {
        self.last_reason
    }

    pub fn script_cams_active(&self) -> bool {
        self.script_cams_active
    }

    pub fn signature_confirmed(&self) -> bool {
        self.cfg.signature_confirmed
    }

    pub fn status_plan(&mut self, subject: &BirdSubject) -> Option<Vec<CameraCall>> {
        let snapshot = self.snapshot_now();
        let plan = build_plan(&self.cfg, subject, &snapshot)?;
        self.last_plan = Some(plan.clone());
        Some(plan.status)
    }

    fn snapshot_now(&self) -> ViewSnapshot {
        ViewSnapshot {
            view_mode: self.view_mode,
            fov: self.fov,
            cam_handle: self.cam_handle,
            bird_fov: self.cfg.bird_fov_deg as f32,
        }
    }

    fn call(&self, symbol: &str, cells: &[u64]) -> Option<NativeResult> {
        let (_, hash) = resolve_camera_native(symbol)?;
        (self.invoke)(hash, cells)
    }

    /// `ENTITY::IS_ENTITY_DEAD(entity)`.
    pub fn probe_dead(&self, ent: (u64, u64)) -> Option<bool> {
        let cells = entity_arg_cells("ENTITY::IS_ENTITY_DEAD", ent)?;
        self.call("ENTITY::IS_ENTITY_DEAD", &cells).map(|r| r.bool(0))
    }

    /// `ENTITY::_GET_IS_BIRD(entity)`.
    pub fn probe_is_bird(&self, ent: (u64, u64)) -> Option<bool> {
        let cells = entity_arg_cells("ENTITY::_GET_IS_BIRD", ent)?;
        self.call("ENTITY::_GET_IS_BIRD", &cells).map(|r| r.bool(0))
    }

    /// `CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE()`.
    pub fn probe_aim_cam_active(&self) -> Option<bool> {
        self.call("CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE", &[])
            .map(|r| r.bool(0))
    }

    /// `INTERIOR::GET_INTERIOR_FROM_ENTITY(entity)`; 0 means "not inside an interior".
    pub fn probe_interior(&self, ent: (u64, u64)) -> Option<i32> {
        let cells = entity_arg_cells("INTERIOR::GET_INTERIOR_FROM_ENTITY", ent)?;
        self.call("INTERIOR::GET_INTERIOR_FROM_ENTITY", &cells)
            .map(|r| r.i32(0))
    }

    /// `PED::IS_PED_IN_ANY_VEHICLE(entity, false, false, false)`.
    pub fn probe_in_vehicle(&self, ent: (u64, u64)) -> Option<bool> {
        let cells = entity_arg_cells("PED::IS_PED_IN_ANY_VEHICLE", ent)?;
        self.call("PED::IS_PED_IN_ANY_VEHICLE", &cells).map(|r| r.bool(0))
    }

    /// Query `CAMERA::GET_GAMEPLAY_CAM_FOV()` and prime the local snapshot FOV from it.
    pub fn capture_gameplay_fov(&mut self) -> Option<f32> {
        let fov = self.call("CAMERA::GET_GAMEPLAY_CAM_FOV", &[])?.f32(0);
        if !fov.is_finite() || fov <= 0.0 {
            return None;
        }
        self.fov = fov;
        Some(fov)
    }

    /// Declarative-only snapshot FOV for the unconfirmed plan: no native may be called there.
    pub fn prime_declarative_fov(&mut self, fov_deg: f32) {
        if fov_deg.is_finite() && fov_deg > 0.0 {
            self.fov = fov_deg;
        }
    }

    fn reset_local(&mut self, snapshot: &ViewSnapshot) {
        self.view_mode = snapshot.view_mode;
        self.fov = snapshot.fov;
        self.cam_handle = snapshot.cam_handle;
    }
}

impl CameraPort for CameraHost {
    fn view_mode(&self) -> ViewMode {
        self.view_mode
    }

    fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError> {
        // Local bookkeeping only: the restore path performs every native call, and native
        // calls never belong to a failed-restore fallback.
        self.view_mode = mode;
        Ok(())
    }

    fn fov(&self) -> f32 {
        self.fov
    }

    fn set_fov(&mut self, fov: f32) -> Result<(), PortError> {
        if !fov.is_finite() || fov <= 0.0 {
            return Err(PortError::InvalidArgument);
        }
        self.fov = fov;
        Ok(())
    }

    fn cam_handle(&self) -> (u64, u64) {
        self.cam_handle
    }
}

impl BirdViewHost for CameraHost {
    fn begin(&mut self, cfg: &BirdViewConfig, subject: &BirdSubject) -> BeginOutcome {
        self.last_subject = Some(subject.clone());
        let snapshot = self.snapshot_now();
        let Some(plan) = build_plan(cfg, subject, &snapshot) else {
            self.last_reason = "unknown_symbol";
            return BeginOutcome::Failed { reason: "unknown_symbol" };
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return BeginOutcome::PlanOnly { reason: "signature_unconfirmed" };
        }

        let invoke = self.invoke;
        let mut cam = (0u64, 0u64);
        for (index, call) in plan.enter.iter().enumerate() {
            let cells = if index == 0 {
                call.cells.clone()
            } else {
                // attach / fov / render reference the handle returned by CREATE_CAMERA
                match symbol_cells(cfg, call.symbol, PlanPhase::Enter, subject, cam, snapshot.fov) {
                    Some(c) => c,
                    None => {
                        self.last_reason = "unknown_symbol";
                        return BeginOutcome::Failed { reason: "unknown_symbol" };
                    }
                }
            };
            let Some(result) = invoke(call.hash, &cells) else {
                self.last_reason = "native_failed";
                return BeginOutcome::Failed { reason: "native_failed" };
            };
            if index == 0 {
                if call.symbol != ENTER_SYMBOL_ORDER[0] {
                    self.last_reason = "unexpected_enter_order";
                    return BeginOutcome::Failed { reason: "unexpected_enter_order" };
                }
                cam = (result.u32(0) as u64, 0);
                if cam.0 == 0 {
                    self.last_reason = "cam_create_failed";
                    return BeginOutcome::Failed { reason: "cam_create_failed" };
                }
                self.cam_created = true;
                self.cam_handle = cam;
            }
        }
        if cam.0 == 0 {
            self.last_reason = "cam_create_failed";
            return BeginOutcome::Failed { reason: "cam_create_failed" };
        }
        self.view_mode = ViewMode::FirstPerson;
        self.fov = cfg.bird_fov_deg as f32;
        self.cam_handle = cam;
        self.script_cams_active = true;
        self.last_reason = "ready";
        BeginOutcome::Active { cam }
    }

    fn restore(&mut self, cfg: &BirdViewConfig, snapshot: &ViewSnapshot) -> bool {
        if !cfg.signature_confirmed {
            self.reset_local(snapshot);
            self.last_reason = "signature_unconfirmed";
            return true;
        }
        if !self.cam_created && !self.script_cams_active {
            // nothing was ever created/rendered: local reset only, zero natives
            self.reset_local(snapshot);
            self.last_reason = "nothing_to_restore";
            return true;
        }
        let Some(subject) = self.last_subject.clone() else {
            self.reset_local(snapshot);
            self.cam_created = false;
            self.script_cams_active = false;
            self.last_reason = "nothing_to_restore";
            return true;
        };
        let Some(calls) = build_calls(
            cfg, &cfg.exit_calls, PlanPhase::Exit, &subject, self.cam_handle, snapshot.fov,
        ) else {
            self.last_reason = "unknown_symbol";
            return false;
        };
        let invoke = self.invoke;
        for call in &calls {
            if invoke(call.hash, &call.cells).is_none() {
                self.last_reason = "native_failed";
                return false;
            }
        }
        self.reset_local(snapshot);
        self.cam_created = false;
        self.script_cams_active = false;
        self.last_reason = "ready";
        true
    }

    fn apply_mark(
        &mut self,
        pet_name: &str,
        target: &MarkTarget,
        now_ms: u64,
        state: &mut MarkState,
    ) -> String {
        self.mark.apply(pet_name, target, now_ms, state)
    }
}

/// Convenience factory for composition roots: declarative controller + host adapter.
pub fn configured_controller(cfg: BirdViewConfig, mark_cfg: MarkConfig) -> (BirdViewController, CameraHost) {
    (BirdViewController::with_config(cfg.clone()),
     CameraHost::with_config(cfg, mark_cfg, production_invoke))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_abi::natives::ENTITY::_HAS_ENTITY_TAG;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static CAM_HANDLE: RefCell<u32> = const { RefCell::new(4097) };
        static HAS_TAG_CALLS: RefCell<u32> = const { RefCell::new(0) };
        static GAMEPLAY_FOV_BITS: RefCell<u32> = const { RefCell::new(0) };
    }

    fn f32_bits(v: f32) -> u32 {
        v.to_bits()
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if id == CREATE_CAMERA {
            let cam = CAM_HANDLE.with(|c| *c.borrow());
            return Some(NativeResult::from_vise_returns(&[cam as u64, 0, 0, 0]));
        }
        if id == _HAS_ENTITY_TAG {
            let n = HAS_TAG_CALLS.with(|c| {
                let v = *c.borrow() + 1;
                *c.borrow_mut() = v;
                v
            });
            return Some(NativeResult::from_vise_returns(&[(n > 1) as u64, 0, 0, 0]));
        }
        if id == GET_GAMEPLAY_CAM_FOV {
            let bits = GAMEPLAY_FOV_BITS.with(|b| *b.borrow());
            return Some(NativeResult::from_vise_returns(&[bits as u64, 0, 0, 0]));
        }
        if id == IS_ENTITY_DEAD || id == IS_PED_IN_ANY_VEHICLE || id == IS_FIRST_PERSON_AIM_CAM_ACTIVE
        {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        if id == _GET_IS_BIRD {
            return Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]));
        }
        if id == GET_INTERIOR_FROM_ENTITY {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        CAM_HANDLE.with(|c| *c.borrow_mut() = 4097);
        HAS_TAG_CALLS.with(|c| *c.borrow_mut() = 0);
        GAMEPLAY_FOV_BITS.with(|b| *b.borrow_mut() = f32_bits(72.0));
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn recorded_calls() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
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

    fn snapshot() -> ViewSnapshot {
        ViewSnapshot {
            view_mode: ViewMode::Default,
            fov: 72.0,
            cam_handle: (4097, 0),
            bird_fov: 95.0,
        }
    }

    fn unconfirmed_cfg() -> BirdViewConfig {
        let mut cfg = BirdViewConfig::embedded();
        cfg.signature_confirmed = false;
        cfg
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

    fn host(cfg: BirdViewConfig, mark_cfg: MarkConfig) -> CameraHost {
        let mut host = CameraHost::with_config(cfg, mark_cfg, recorder);
        host.set_view_mode(ViewMode::Default).unwrap();
        host.set_fov(72.0).unwrap();
        host
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(CREATE_CAMERA, 0x15B993B9A8320786);
        assert_eq!(ATTACH_CAM_TO_PED_BONE, 0xB3FCDB35203E1B5B);
        assert_eq!(SET_CAM_FOV, 0x77262BD6D89991A6);
        assert_eq!(RENDER_SCRIPT_CAMS, 0x1B6BD1B0CCD7EE98);
        assert_eq!(STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, 0x30F1AEAC73838008);
        assert_eq!(DESTROY_CAM, 0x2802AEBAB1981F49);
        assert_eq!(GET_GAMEPLAY_CAM_FOV, 0x311391AF095691A5);
        assert_eq!(IS_FIRST_PERSON_AIM_CAM_ACTIVE, 0xB4913DED09CECB3A);
        assert_eq!(IS_ENTITY_DEAD, 0x18AFB44582A4E077);
        assert_eq!(_GET_IS_BIRD, 0x9ED3B6563CB95AB9);
        assert_eq!(GET_INTERIOR_FROM_ENTITY, 0xA89B909E4BE89767);
        assert_eq!(IS_PED_IN_ANY_VEHICLE, 0xE2DA35F466854298);
        for name in ENTER_SYMBOL_ORDER.iter().chain(EXIT_SYMBOL_ORDER.iter())
            .chain(STATUS_SYMBOL_ORDER.iter())
        {
            assert!(resolve_camera_native(name).is_some(), "{name} must resolve");
        }
        assert!(resolve_camera_native("HUD::PAUSE_MENU_POST_FX").is_none());
        assert!(resolve_camera_native("CAMERA::_STOP_RENDERING_SCRIPT_CAMS_USING_BLEND").is_none());
        assert!(resolve_camera_native("CAMERA::IS_FIRST_PERSON_CAMERA_ACTIVE").is_none());
    }

    #[test]
    fn plan_cells_match_authoritative_arity_per_symbol() {
        let cfg = BirdViewConfig::embedded();
        let plan = build_plan(&cfg, &subject(), &snapshot()).unwrap();
        assert!(plan.confirmed);
        assert_eq!(plan.enter.iter().map(|c| c.symbol).collect::<Vec<_>>(), ENTER_SYMBOL_ORDER);
        assert_eq!(plan.exit.iter().map(|c| c.symbol).collect::<Vec<_>>(), EXIT_SYMBOL_ORDER);
        assert_eq!(plan.status.iter().map(|c| c.symbol).collect::<Vec<_>>(), STATUS_SYMBOL_ORDER);

        // CREATE_CAMERA args=2 [Hash, BOOL]
        assert_eq!(plan.enter[0].hash, CREATE_CAMERA);
        assert_eq!(plan.enter[0].cells, vec![26_379_945, 1]);
        // ATTACH_CAM_TO_PED_BONE args=7 [int, entity, int, Vector3, BOOL]
        assert_eq!(plan.enter[1].cells.len(), 7);
        assert_eq!(
            plan.enter[1].cells,
            vec![4097, 11, 22, cfg.head_bone_index as u64, 0, 0, 1]
        );
        // SET_CAM_FOV args=2 [int, float]
        assert_eq!(plan.enter[2].cells, vec![4097, f32_bits(95.0) as u64]);
        // RENDER_SCRIPT_CAMS args=6 [BOOL, BOOL, int, BOOL, BOOL, int]
        assert_eq!(plan.enter[3].cells, vec![1, 1, 6, 1, 1, 0]);
        // STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP args=4 [BOOL, float, int, BOOL]
        assert_eq!(plan.exit[0].cells, vec![1, f32_bits(6.0) as u64, 0, 1]);
        // SET_CAM_FOV (exit) restores the snapshot FOV on our camera handle
        assert_eq!(plan.exit[1].cells, vec![4097, f32_bits(72.0) as u64]);
        // DESTROY_CAM args=2 [int, BOOL]
        assert_eq!(plan.exit[2].cells, vec![4097, 0]);
        // status probes
        assert!(plan.status[0].cells.is_empty());
        assert!(plan.status[1].cells.is_empty());
        assert_eq!(plan.status[2].cells, vec![11, 22]);
        assert_eq!(plan.status[3].cells, vec![11, 22]);
        assert_eq!(plan.status[4].cells, vec![11, 22]);
        assert_eq!(plan.status[5].cells, vec![11, 22, 0, 0, 0]);
    }

    #[test]
    fn undeclared_symbol_rejects_whole_plan() {
        let mut cfg = BirdViewConfig::embedded();
        cfg.exit_calls[2] = "CAMERA::UNKNOWN_CAMERA".into();
        assert!(build_plan(&cfg, &subject(), &snapshot()).is_none());
    }

    #[test]
    fn status_plan_is_declarative_without_invoking_natives() {
        reset();
        let mut host = host(BirdViewConfig::embedded(), MarkConfig::embedded());
        let status = host.status_plan(&subject()).unwrap();
        assert_eq!(status.len(), STATUS_SYMBOL_ORDER.len());
        assert!(recorded_hashes().is_empty());
        assert!(host.last_plan().is_some());
    }

    #[test]
    fn unconfirmed_signature_never_invokes_a_native() {
        reset();
        let mut host = host(unconfirmed_cfg(), MarkConfig::embedded());
        let outcome = host.begin(&host.cfg.clone(), &subject());
        assert_eq!(outcome, BeginOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert_eq!(host.last_reason(), "signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
        assert!(!host.script_cams_active());
    }

    #[test]
    fn confirmed_begin_invokes_enter_symbols_in_order_with_verified_cells() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        let outcome = host.begin(&cfg, &subject());
        assert_eq!(outcome, BeginOutcome::Active { cam: (4097, 0) });
        assert_eq!(recorded_hashes(), vec![
            CREATE_CAMERA, ATTACH_CAM_TO_PED_BONE, SET_CAM_FOV, RENDER_SCRIPT_CAMS,
        ]);
        let calls = recorded_calls();
        assert_eq!(calls[0].1, vec![26_379_945, 1]);
        assert_eq!(calls[1].1.len(), 7);
        assert_eq!(calls[1].1[0], 4097, "attach uses the created camera handle");
        assert_eq!(calls[1].1[1], 11);
        assert_eq!(calls[1].1[2], 22);
        assert_eq!(calls[2].1, vec![4097, f32_bits(95.0) as u64]);
        assert_eq!(calls[3].1, vec![1, 1, 6, 1, 1, 0]);
        assert_eq!(host.view_mode(), ViewMode::FirstPerson);
        assert_eq!(host.fov(), cfg.bird_fov_deg as f32);
        assert_eq!(host.cam_handle(), (4097, 0));
        assert!(host.script_cams_active());
    }

    #[test]
    fn create_camera_zero_aborts_enter_without_follow_up_calls() {
        reset();
        CAM_HANDLE.with(|c| *c.borrow_mut() = 0);
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        assert_eq!(host.begin(&cfg, &subject()), BeginOutcome::Failed { reason: "cam_create_failed" });
        assert_eq!(recorded_hashes(), vec![CREATE_CAMERA]);
        assert!(!host.script_cams_active());
        // restore sees nothing created/rendered: local reset only, zero further natives
        assert!(host.restore(&cfg, &snapshot()));
        assert_eq!(recorded_hashes(), vec![CREATE_CAMERA]);
        assert_eq!(host.last_reason(), "nothing_to_restore");
    }

    #[test]
    fn native_status_failure_in_begin_is_reported() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ATTACH_CAM_TO_PED_BONE));
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        assert_eq!(host.begin(&cfg, &subject()),
            BeginOutcome::Failed { reason: "native_failed" });
        assert_eq!(recorded_hashes(), vec![CREATE_CAMERA, ATTACH_CAM_TO_PED_BONE]);
        assert!(!host.script_cams_active());
    }

    #[test]
    fn restore_with_unconfirmed_signature_resets_local_state_without_natives() {
        reset();
        let mut host = host(unconfirmed_cfg(), MarkConfig::embedded());
        host.begin(&host.cfg.clone(), &subject());
        assert!(host.restore(&host.cfg.clone(), &snapshot()));
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn restore_without_begin_is_local_only() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        assert!(host.restore(&cfg, &snapshot()));
        assert_eq!(host.last_reason(), "nothing_to_restore");
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn confirmed_restore_invokes_exit_symbols_in_order() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        host.begin(&cfg, &subject());
        RECORDED.with(|r| r.borrow_mut().clear());
        assert!(host.restore(&cfg, &snapshot()));
        assert_eq!(recorded_hashes(), vec![
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP,
            SET_CAM_FOV,
            DESTROY_CAM,
        ]);
        let calls = recorded_calls();
        assert_eq!(calls[0].1, vec![1, f32_bits(6.0) as u64, 0, 1]);
        assert_eq!(calls[1].1, vec![4097, f32_bits(72.0) as u64]);
        assert_eq!(calls[2].1, vec![4097, 0]);
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
        assert_eq!(host.cam_handle(), snapshot().cam_handle);
        assert!(!host.script_cams_active());
    }

    #[test]
    fn restore_native_failure_returns_false_for_retry_and_timeout() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        host.begin(&cfg, &subject());
        FAIL_AT.with(|f| *f.borrow_mut() = Some(DESTROY_CAM));
        assert!(!host.restore(&cfg, &snapshot()));
        assert_eq!(host.last_reason(), "native_failed");
        assert!(host.script_cams_active(), "still pending: the caller retries until timeout");
    }

    #[test]
    fn unconfirmed_controller_falls_back_to_declarative_plan_only() {
        reset();
        let cfg = unconfirmed_cfg();
        let mut ctrl = BirdViewController::with_config(cfg.clone());
        let mut host = CameraHost::with_config(cfg, MarkConfig::embedded(), recorder);
        host.set_view_mode(ViewMode::Default).unwrap();
        host.set_fov(72.0).unwrap();
        let lines = ctrl.enter(
            &pets_core::api::legacy::capability::CapabilityTable::embedded(),
            &subject(), &mut host);
        assert_eq!(lines[1], "bird_view: exit reason=signature_unconfirmed restored=1 frames=1");
        assert_eq!(ctrl.state, pets_core::api::legacy::birdview::BirdViewState::Closed);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn probes_use_authoritative_cell_arities() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let host = CameraHost::with_config(cfg, MarkConfig::embedded(), recorder);
        assert_eq!(host.probe_dead((11, 22)), Some(false));
        assert_eq!(host.probe_is_bird((11, 22)), Some(true));
        assert_eq!(host.probe_aim_cam_active(), Some(false));
        assert_eq!(host.probe_interior((11, 22)), Some(0));
        assert_eq!(host.probe_in_vehicle((11, 22)), Some(false));
        let calls = recorded_calls();
        let find = |id: u64| calls.iter().find(|(h, _)| *h == id).unwrap().1.clone();
        assert_eq!(find(IS_ENTITY_DEAD), vec![11, 22]);
        assert_eq!(find(_GET_IS_BIRD), vec![11, 22]);
        assert!(find(IS_FIRST_PERSON_AIM_CAM_ACTIVE).is_empty());
        assert_eq!(find(GET_INTERIOR_FROM_ENTITY), vec![11, 22]);
        assert_eq!(find(IS_PED_IN_ANY_VEHICLE), vec![11, 22, 0, 0, 0]);
    }

    #[test]
    fn capture_gameplay_fov_primes_snapshot_from_native() {
        reset();
        GAMEPLAY_FOV_BITS.with(|b| *b.borrow_mut() = f32_bits(58.5));
        let cfg = BirdViewConfig::embedded();
        let mut host = CameraHost::with_config(cfg, MarkConfig::embedded(), recorder);
        assert_eq!(host.capture_gameplay_fov(), Some(58.5));
        assert_eq!(host.fov(), 58.5);
        assert_eq!(recorded_hashes(), vec![GET_GAMEPLAY_CAM_FOV]);
        assert!(recorded_calls()[0].1.is_empty());
        host.prime_declarative_fov(60.0);
        assert_eq!(host.fov(), 60.0);
    }

    #[test]
    fn mark_delegates_to_shared_chain_without_fake_blips() {
        reset();
        let mut cfg = MarkConfig::embedded();
        cfg.signature_confirmed = true;
        let mut host = host(BirdViewConfig::embedded(), cfg);
        let mut state = MarkState::default();
        let line = host.apply_mark("Mimi", &target(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=1");
        assert_eq!(recorded_hashes(), vec![
            _HAS_ENTITY_TAG,
            pets_abi::natives::ENTITY::_ADD_ENTITY_TAG,
            pets_abi::natives::PLAYER::_MARK_DISCOVERABLE_KNOWN,
            pets_abi::natives::PLAYER::_MARK_DISCOVERABLE_DISCOVERED,
            _HAS_ENTITY_TAG,
        ]);
        assert!(state.is_tagged((4097, 8194)));
    }

    #[test]
    fn full_confirmed_session_enter_mark_and_forced_exit() {
        reset();
        let cfg = BirdViewConfig::embedded();
        let mut ctrl = BirdViewController::with_config(cfg.clone());
        let mut host = CameraHost::with_config(cfg, MarkConfig::embedded(), recorder);
        host.set_view_mode(ViewMode::Default).unwrap();
        host.capture_gameplay_fov();
        let cap = pets_core::api::legacy::capability::CapabilityTable::embedded();
        let enter = ctrl.enter(&cap, &subject(), &mut host);
        assert_eq!(enter[0], "bird_view: enter uid=7 species=bird cam=4097,0 prev_view=default fov=72");
        // Mark chain stays unconfirmed in the shipped config: no write native is invoked.
        RECORDED.with(|r| r.borrow_mut().clear());
        let mark_lines = ctrl.mark(&cap, &MarkConfig::embedded(), "Mimi", &[target()], 1000, &mut host);
        assert_eq!(mark_lines, vec![
            "bird_view: mark target=4097,8194 ok=0 view=bird_fpv reason=signature_unconfirmed",
            "stealth: mark pet=Mimi target=4097,8194 ok=0 reason=signature_unconfirmed",
        ]);
        assert!(recorded_hashes().is_empty());
        let exit = ctrl.tick(&ExitConditions { protagonist_changed: true, ..Default::default() },
            &mut host);
        assert_eq!(exit, vec!["bird_view: exit reason=protagonist_changed restored=1 frames=1"]);
        assert_eq!(recorded_hashes(), vec![
            STOP_RENDERING_SCRIPT_CAMS_USING_CATCH_UP, SET_CAM_FOV, DESTROY_CAM,
        ]);
        assert_eq!(ctrl.state, pets_core::api::legacy::birdview::BirdViewState::Closed);
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
    }
}
