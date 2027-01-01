//! VISE host adapter for the shared first-person bird view (design §2.5 / §5.6).
//!
//! Uses named generated symbols from `pets_abi::natives` exclusively. The authoritative
//! native profile publishes hash/name/rva without argument slots, so candidate cells are
//! built declaratively from `config/birdview.json` and no native is invoked while
//! `signature_confirmed` is false. Global post-processing / pause-menu state is never touched.

use pets_abi::natives::CAMERA::{
    ATTACH_CAM_TO_PED_BONE, CREATE_CAMERA, DESTROY_CAM, IS_FIRST_PERSON_AIM_CAM_ACTIVE,
    IS_FIRST_PERSON_CAMERA_ACTIVE, RENDER_SCRIPT_CAMS, SET_CAM_FOV,
    _IS_IN_FULL_FIRST_PERSON_MODE, _SET_VIEW_MODE_FIRST_PERSON,
    _STOP_RENDERING_SCRIPT_CAMS_USING_BLEND,
};
use pets_abi::natives::ENTITY::_GET_IS_BIRD;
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
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const ENTER_SYMBOL_ORDER: [&str; 4] = [
    "CAMERA::CREATE_CAMERA",
    "CAMERA::ATTACH_CAM_TO_PED_BONE",
    "CAMERA::SET_CAM_FOV",
    "CAMERA::RENDER_SCRIPT_CAMS",
];

pub const EXIT_SYMBOL_ORDER: [&str; 4] = [
    "CAMERA::_STOP_RENDERING_SCRIPT_CAMS_USING_BLEND",
    "CAMERA::_SET_VIEW_MODE_FIRST_PERSON",
    "CAMERA::SET_CAM_FOV",
    "CAMERA::DESTROY_CAM",
];

pub const STATUS_SYMBOL_ORDER: [&str; 4] = [
    "CAMERA::IS_FIRST_PERSON_CAMERA_ACTIVE",
    "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE",
    "CAMERA::_IS_IN_FULL_FIRST_PERSON_MODE",
    "ENTITY::_GET_IS_BIRD",
];

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash; no bare hashes appear outside tests.
pub fn resolve_camera_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "CAMERA::CREATE_CAMERA" => Some((ENTER_SYMBOL_ORDER[0], CREATE_CAMERA)),
        "CAMERA::ATTACH_CAM_TO_PED_BONE" => Some((ENTER_SYMBOL_ORDER[1], ATTACH_CAM_TO_PED_BONE)),
        "CAMERA::SET_CAM_FOV" => Some((ENTER_SYMBOL_ORDER[2], SET_CAM_FOV)),
        "CAMERA::RENDER_SCRIPT_CAMS" => Some((ENTER_SYMBOL_ORDER[3], RENDER_SCRIPT_CAMS)),
        "CAMERA::_STOP_RENDERING_SCRIPT_CAMS_USING_BLEND" => {
            Some((EXIT_SYMBOL_ORDER[0], _STOP_RENDERING_SCRIPT_CAMS_USING_BLEND))
        }
        "CAMERA::_SET_VIEW_MODE_FIRST_PERSON" => {
            Some((EXIT_SYMBOL_ORDER[1], _SET_VIEW_MODE_FIRST_PERSON))
        }
        "CAMERA::DESTROY_CAM" => Some((EXIT_SYMBOL_ORDER[3], DESTROY_CAM)),
        "CAMERA::IS_FIRST_PERSON_CAMERA_ACTIVE" => {
            Some((STATUS_SYMBOL_ORDER[0], IS_FIRST_PERSON_CAMERA_ACTIVE))
        }
        "CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE" => {
            Some((STATUS_SYMBOL_ORDER[1], IS_FIRST_PERSON_AIM_CAM_ACTIVE))
        }
        "CAMERA::_IS_IN_FULL_FIRST_PERSON_MODE" => {
            Some((STATUS_SYMBOL_ORDER[2], _IS_IN_FULL_FIRST_PERSON_MODE))
        }
        "ENTITY::_GET_IS_BIRD" => Some((STATUS_SYMBOL_ORDER[3], _GET_IS_BIRD)),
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

/// Build candidate call cells from config + subject + snapshot without calling any native.
/// Returns `None` if a declared symbol is not in the authoritative whitelist.
pub fn build_plan(
    cfg: &BirdViewConfig,
    subject: &BirdSubject,
    snapshot: &ViewSnapshot,
) -> Option<CameraCallPlan> {
    let pack = |declared: &[String], cells: Vec<u64>| -> Option<Vec<CameraCall>> {
        declared.iter().map(|name| {
            let (symbol, hash) = resolve_camera_native(name)?;
            Some(CameraCall { symbol, hash, cells: cells.clone() })
        }).collect()
    };
    let fov_bits = (cfg.bird_fov_deg as f32).to_bits() as u64;
    let enter_cells = vec![
        subject.ent.0,
        subject.ent.1,
        cfg.head_bone_index as u64,
        fov_bits,
        cfg.attach_offset_cm[0] as u64,
        cfg.attach_offset_cm[1] as u64,
        cfg.attach_offset_cm[2] as u64,
    ];
    let exit_cells = vec![
        snapshot.cam_handle.0,
        snapshot.cam_handle.1,
        snapshot.fov.to_bits() as u64,
        cfg.script_cam_blend_frames as u64,
    ];
    let status_cells = vec![subject.ent.0, subject.ent.1];
    Some(CameraCallPlan {
        confirmed: cfg.signature_confirmed,
        enter: pack(&cfg.enter_calls, enter_cells)?,
        exit: pack(&cfg.exit_calls, exit_cells)?,
        status: pack(&cfg.status_calls, status_cells)?,
    })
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

    pub fn status_plan(&mut self, subject: &BirdSubject) -> Option<Vec<CameraCall>> {
        let snapshot = ViewSnapshot {
            view_mode: self.view_mode,
            fov: self.fov,
            cam_handle: self.cam_handle,
            bird_fov: self.cfg.bird_fov_deg as f32,
        };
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
}

impl CameraPort for CameraHost {
    fn view_mode(&self) -> ViewMode {
        self.view_mode
    }

    fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError> {
        // Emergency camera release path; only touches the native script-cam render flag
        // when a camera was actually activated under a confirmed signature.
        if self.script_cams_active && self.cfg.signature_confirmed {
            let invoke = self.invoke;
            if invoke(RENDER_SCRIPT_CAMS, &[0, 0, 0, 0]).is_none() {
                return Err(PortError::Unavailable);
            }
            self.script_cams_active = false;
        }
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
        let mut cam = (0, 0);
        for (index, call) in plan.enter.iter().enumerate() {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_failed";
                return BeginOutcome::Failed { reason: "native_failed" };
            };
            if index == 0 && call.symbol == ENTER_SYMBOL_ORDER[0] {
                cam = (result.u64(0), result.u64(1));
            }
        }
        self.view_mode = ViewMode::FirstPerson;
        self.fov = cfg.bird_fov_deg as f32;
        self.cam_handle = cam;
        self.script_cams_active = true;
        self.last_reason = "ready";
        BeginOutcome::Active { cam }
    }

    fn restore(&mut self, cfg: &BirdViewConfig, snapshot: &ViewSnapshot) -> bool {
        let subject = self.last_subject.clone().unwrap_or(BirdSubject {
            uid: 0,
            species: String::new(),
            ent: snapshot.cam_handle,
            alive: false,
            is_bird: false,
        });
        let Some(plan) = build_plan(cfg, &subject, snapshot) else {
            self.last_reason = "unknown_symbol";
            return false;
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.view_mode = snapshot.view_mode;
            self.fov = snapshot.fov;
            self.cam_handle = snapshot.cam_handle;
            self.script_cams_active = false;
            self.last_reason = "signature_unconfirmed";
            return true;
        }

        let invoke = self.invoke;
        for call in &plan.exit {
            if invoke(call.hash, &call.cells).is_none() {
                self.last_reason = "native_failed";
                return false;
            }
        }
        self.view_mode = snapshot.view_mode;
        self.fov = snapshot.fov;
        self.cam_handle = snapshot.cam_handle;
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
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        if id == CREATE_CAMERA {
            return Some(NativeResult::from_vise_returns(&[4097, 8194, 0, 0]));
        }
        if id == _HAS_ENTITY_TAG {
            return Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]));
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn subject() -> BirdSubject {
        BirdSubject {
            uid: 7,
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
            cam_handle: (0, 0),
            bird_fov: 95.0,
        }
    }

    fn confirmed_cfg() -> BirdViewConfig {
        let mut cfg = BirdViewConfig::embedded();
        cfg.signature_confirmed = true;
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
        assert_eq!(RENDER_SCRIPT_CAMS, 0x1B6BD1B0CCD7EE98);
        assert_eq!(_SET_VIEW_MODE_FIRST_PERSON, 0xF800DCFF50A3EC2B);
        assert_eq!(_STOP_RENDERING_SCRIPT_CAMS_USING_BLEND, 0xEE35B42DB169C5D0);
        assert_eq!(IS_FIRST_PERSON_CAMERA_ACTIVE, 0xE391F2AC5DB3E2CB);
        assert_eq!(IS_FIRST_PERSON_AIM_CAM_ACTIVE, 0xB4913DED09CECB3A);
        assert_eq!(_IS_IN_FULL_FIRST_PERSON_MODE, 0x6BA55EF6A2A154F5);
        assert_eq!(_GET_IS_BIRD, 0x9ED3B6563CB95AB9);
        assert_eq!(resolve_camera_native("CAMERA::CREATE_CAMERA").unwrap().1, CREATE_CAMERA);
        assert_eq!(resolve_camera_native("ENTITY::_GET_IS_BIRD").unwrap().1, _GET_IS_BIRD);
        assert!(resolve_camera_native("HUD::PAUSE_MENU_POST_FX").is_none());
    }

    #[test]
    fn plan_follows_config_order_and_carries_candidate_cells() {
        let cfg = BirdViewConfig::embedded();
        let plan = build_plan(&cfg, &subject(), &snapshot()).unwrap();
        assert!(!plan.confirmed);
        assert_eq!(plan.enter.iter().map(|c| c.symbol).collect::<Vec<_>>(), ENTER_SYMBOL_ORDER);
        assert_eq!(plan.exit.iter().map(|c| c.symbol).collect::<Vec<_>>(), EXIT_SYMBOL_ORDER);
        assert_eq!(plan.status.iter().map(|c| c.symbol).collect::<Vec<_>>(), STATUS_SYMBOL_ORDER);
        assert_eq!(plan.enter[0].hash, CREATE_CAMERA);
        assert_eq!(plan.enter[0].cells[0], 11);
        assert_eq!(plan.enter[0].cells[1], 22);
        assert_eq!(plan.enter[0].cells[2], cfg.head_bone_index as u64);
        assert_eq!(plan.exit[3].hash, DESTROY_CAM);
        assert_eq!(plan.exit[0].cells[3], cfg.script_cam_blend_frames as u64);
        assert_eq!(plan.status[3].hash, _GET_IS_BIRD);
    }

    #[test]
    fn undeclared_symbol_rejects_whole_plan() {
        let mut cfg = BirdViewConfig::embedded();
        cfg.exit_calls[3] = "CAMERA::UNKNOWN_CAMERA".into();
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
        let mut host = host(BirdViewConfig::embedded(), MarkConfig::embedded());
        let outcome = host.begin(&host.cfg.clone(), &subject());
        assert_eq!(outcome, BeginOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert_eq!(host.last_reason(), "signature_unconfirmed");
        assert!(recorded_hashes().is_empty());
        assert!(!host.script_cams_active());
    }

    #[test]
    fn confirmed_begin_invokes_enter_symbols_in_order() {
        reset();
        let cfg = confirmed_cfg();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        let outcome = host.begin(&cfg, &subject());
        assert_eq!(outcome, BeginOutcome::Active { cam: (4097, 8194) });
        assert_eq!(recorded_hashes(), vec![
            CREATE_CAMERA, ATTACH_CAM_TO_PED_BONE, SET_CAM_FOV, RENDER_SCRIPT_CAMS,
        ]);
        assert_eq!(host.view_mode(), ViewMode::FirstPerson);
        assert_eq!(host.fov(), cfg.bird_fov_deg as f32);
        assert_eq!(host.cam_handle(), (4097, 8194));
        assert!(host.script_cams_active());
    }

    #[test]
    fn native_status_failure_in_begin_is_reported() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(ATTACH_CAM_TO_PED_BONE));
        let cfg = confirmed_cfg();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        assert_eq!(host.begin(&cfg, &subject()),
            BeginOutcome::Failed { reason: "native_failed" });
        assert_eq!(recorded_hashes(), vec![CREATE_CAMERA, ATTACH_CAM_TO_PED_BONE]);
        assert!(!host.script_cams_active());
    }

    #[test]
    fn restore_with_unconfirmed_signature_resets_local_state_without_natives() {
        reset();
        let mut host = host(BirdViewConfig::embedded(), MarkConfig::embedded());
        host.begin(&host.cfg.clone(), &subject());
        assert!(host.restore(&host.cfg.clone(), &snapshot()));
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn confirmed_restore_invokes_exit_symbols_in_order() {
        reset();
        let cfg = confirmed_cfg();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        host.begin(&cfg, &subject());
        RECORDED.with(|r| r.borrow_mut().clear());
        assert!(host.restore(&cfg, &snapshot()));
        assert_eq!(recorded_hashes(), vec![
            _STOP_RENDERING_SCRIPT_CAMS_USING_BLEND,
            _SET_VIEW_MODE_FIRST_PERSON,
            SET_CAM_FOV,
            DESTROY_CAM,
        ]);
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
        assert_eq!(host.cam_handle(), (0, 0));
        assert!(!host.script_cams_active());
    }

    #[test]
    fn restore_native_failure_returns_false_for_retry_and_timeout() {
        reset();
        let cfg = confirmed_cfg();
        let mut host = host(cfg.clone(), MarkConfig::embedded());
        host.begin(&cfg, &subject());
        FAIL_AT.with(|f| *f.borrow_mut() = Some(DESTROY_CAM));
        assert!(!host.restore(&cfg, &snapshot()));
        assert_eq!(host.last_reason(), "native_failed");
    }

    #[test]
    fn controller_and_host_default_to_safe_declarative_only_mode() {
        reset();
        let cfg = BirdViewConfig::embedded();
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
    fn mark_delegates_to_shared_chain_without_fake_blips() {
        reset();
        let mut cfg = MarkConfig::embedded();
        cfg.signature_confirmed = true;
        let mut host = host(BirdViewConfig::embedded(), cfg);
        let mut state = MarkState::default();
        let line = host.apply_mark("Mimi", &target(), 1000, &mut state);
        assert_eq!(line, "stealth: mark pet=Mimi target=4097,8194 ok=1");
        assert_eq!(recorded_hashes().len(), 4);
        assert!(state.is_tagged((4097, 8194)));
    }

    #[test]
    fn full_confirmed_session_enter_mark_and_forced_exit() {
        reset();
        let mut mark_cfg = MarkConfig::embedded();
        mark_cfg.signature_confirmed = true;
        let cfg = confirmed_cfg();
        let mut ctrl = BirdViewController::with_config(cfg.clone());
        let mut host = CameraHost::with_config(cfg, mark_cfg, recorder);
        host.set_view_mode(ViewMode::Default).unwrap();
        host.set_fov(72.0).unwrap();
        let cap = pets_core::api::legacy::capability::CapabilityTable::embedded();
        let enter = ctrl.enter(&cap, &subject(), &mut host);
        assert_eq!(enter[0], "bird_view: enter uid=7 species=bird cam=4097,8194 prev_view=default fov=72");
        let mark_lines = ctrl.mark(&cap, &MarkConfig::embedded(), "Mimi", &[target()], 1000, &mut host);
        assert_eq!(mark_lines, vec![
            "bird_view: mark target=4097,8194 ok=1 view=bird_fpv",
            "stealth: mark pet=Mimi target=4097,8194 ok=1",
        ]);
        let exit = ctrl.tick(&ExitConditions { protagonist_changed: true, ..Default::default() },
            &mut host);
        assert_eq!(exit, vec!["bird_view: exit reason=protagonist_changed restored=1 frames=1"]);
        assert_eq!(ctrl.state, pets_core::api::legacy::birdview::BirdViewState::Closed);
        assert_eq!(host.view_mode(), ViewMode::Default);
        assert_eq!(host.fov(), 72.0);
    }
}
