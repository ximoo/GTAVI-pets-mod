//! Real world-space 3D preview ped host.
//!
//! Owns at most one preview `Ped` and only runs on the script tick thread. Spawn uses the
//! SDK-declared `VISE::_CREATE_PED` pseudo-native ("VISEPED1") plus its paired poll handle;
//! look switches use the documented `_REQUEST_MODEL_OUTFIT` / `_HAS_OUTFIT_REQUEST_LOADED` /
//! `_APPLY_INVENTORY_ITEM_TO_PED` / `_RELEASE_OUTFIT_REQUEST` chain. Focus loss and Back
//! always `Rollback` (delete preview only, never touch the real pet). All geometry,
//! rotation speed and lifetimes are read from `config/ui_layout.json`.

use pets_abi::natives::{
    CAMERA::GET_GAMEPLAY_CAM_COORD, CAMERA::GET_GAMEPLAY_CAM_ROT,
    ENTITY::DELETE_ENTITY, ENTITY::FREEZE_ENTITY_POSITION,
    ENTITY::GET_ENTITY_MODEL, ENTITY::SET_ENTITY_ALPHA, ENTITY::SET_ENTITY_AS_MISSION_ENTITY,
    ENTITY::SET_ENTITY_COLLISION, ENTITY::SET_ENTITY_HEADING, ENTITY::SET_ENTITY_VISIBLE,
    INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED, MISC::_HAS_OUTFIT_REQUEST_LOADED,
    MISC::_RELEASE_OUTFIT_REQUEST, MISC::GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD,
    PED::GET_CLOSEST_PED as PED_GET_CLOSEST_PED, STREAMING::HAS_MODEL_LOADED,
    STREAMING::REQUEST_MODEL, STREAMING::SET_MODEL_AS_NO_LONGER_NEEDED,
    VISE::_CREATE_PED, VISE::_REQUEST_MODEL_OUTFIT,
};
use pets_core::api::legacy::config::EMBEDDED_UI_LAYOUT_JSON;
use pets_core::api::legacy::natives::push_vec3;
use pets_core::api::legacy::pet::{Entity, Vector3};
use pets_core::api::legacy::ports_assets::Json;
use pets_native::NativeResult;

use crate::log_line;

/// Paired SDK poll pseudo-native for `VISE::_CREATE_PED`, derived from the named symbol.
const VISE_CREATE_PED_POLL: u64 = _CREATE_PED + 1;

/// Fixed-point scale for centimetre offsets declared in the layout manifest.
const UNIT_SCALE: f32 = 100.0;

/// 16-byte aligned scalar out-parameter cell for game natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct AlignedScalarCell(u64);

/// 16-byte aligned `Vector3` out-parameter cell for game natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct AlignedVec3Cell(Vector3);

/// 16-byte aligned `Entity` out-parameter cell for game natives.
#[repr(C, align(16))]
#[derive(Clone, Copy, Default)]
pub struct AlignedEntityCell(Entity);

/// Native invoker; production uses `crate::vise_native`, tests inject a recorder.
pub type NativeInvoke = fn(u64, &[u64]) -> NativeResult;

/// All preview geometry, rotation and lifecycle values from `config/ui_layout.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewConfig {
    pub forward_x100: i64,
    pub side_x100: i64,
    pub up_x100: i64,
    pub ground_z_offset_x100: i64,
    pub spawn_heading_deg: f32,
    pub yaw_speed_deg_per_s: f32,
    pub alpha: i32,
    pub collision: bool,
    pub frozen: bool,
    pub mission_entity: bool,
    pub spawn_timeout_frames: u64,
    pub visible_frames: u64,
    pub max_attempts: u32,
    pub closest_ped_radius_x100: f32,
}

impl PreviewConfig {
    pub fn parse(manifest_json: &str) -> Result<Self, &'static str> {
        let root = Json::parse(manifest_json).map_err(|_| "invalid ui layout json")?;
        let p = root
            .get("gameui")
            .and_then(|g| g.get("appearance"))
            .and_then(|a| a.get("preview"))
            .ok_or("missing gameui.appearance.preview")?;
        let integer = |k: &str| p.integer(k).ok_or("missing preview integer");
        Ok(Self {
            forward_x100: integer("anchor_forward_x100")?,
            side_x100: integer("anchor_side_x100")?,
            up_x100: integer("anchor_up_x100")?,
            ground_z_offset_x100: integer("ground_z_offset_x100")?,
            spawn_heading_deg: integer("spawn_heading_deg")? as f32,
            yaw_speed_deg_per_s: integer("yaw_speed_deg_per_s")? as f32,
            alpha: integer("alpha")? as i32,
            collision: integer("collision")? != 0,
            frozen: integer("frozen")? != 0,
            mission_entity: integer("mission_entity")? != 0,
            spawn_timeout_frames: integer("spawn_timeout_frames")? as u64,
            visible_frames: integer("visible_frames")? as u64,
            max_attempts: integer("max_attempts")? as u32,
            closest_ped_radius_x100: integer("closest_ped_radius_x100")? as f32,
        })
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_UI_LAYOUT_JSON).expect("embedded ui_layout.json preview must be valid")
    }

    pub fn anchor(&self, cam: Vector3, cam_rot: Vector3) -> Vector3 {
        let pitch = cam_rot.x.to_radians();
        let yaw = cam_rot.z.to_radians();
        let cp = pitch.cos();
        let forward = Vector3::make(cp * yaw.cos(), cp * yaw.sin(), pitch.sin());
        let right = Vector3::make(-yaw.sin(), yaw.cos(), 0.0);
        Vector3::make(
            cam.x + forward.x * self.forward_x100 as f32 / UNIT_SCALE
                + right.x * self.side_x100 as f32 / UNIT_SCALE,
            cam.y + forward.y * self.forward_x100 as f32 / UNIT_SCALE
                + right.y * self.side_x100 as f32 / UNIT_SCALE,
            cam.z + forward.z * self.forward_x100 as f32 / UNIT_SCALE
                + self.up_x100 as f32 / UNIT_SCALE
                + self.ground_z_offset_x100 as f32 / UNIT_SCALE,
        )
    }
}

/// One appearance category mapped to a declared native look of the active pet's breed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTarget {
    pub row_id: u32,
    pub category: String,
    pub model: u64,
    pub look: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewIntent {
    None,
    Show(PreviewTarget),
    Rollback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewPhase {
    Idle,
    Pending,
    Active,
    RollingBack,
}

/// Camera-derived world anchor for the preview ped, resolved against ground Z when available.
pub fn camera_anchor(cfg: &PreviewConfig, invoke: NativeInvoke) -> Vector3 {
    let cam = invoke(GET_GAMEPLAY_CAM_COORD, &[]).vec3();
    let rot = invoke(GET_GAMEPLAY_CAM_ROT, &[1]).vec3();
    let anchor = cfg.anchor(Vector3::make(cam.0, cam.1, cam.2), Vector3::make(rot.0, rot.1, rot.2));
    let mut gz = AlignedScalarCell(anchor.z.to_bits() as u64);
    let mut normal = AlignedVec3Cell::default();
    let mut cells = Vec::new();
    push_vec3(&mut cells, Vector3::make(anchor.x, anchor.y, anchor.z + UNIT_SCALE));
    cells.push(&mut gz.0 as *mut u64 as *mut f32 as u64);
    cells.push(&mut normal.0 as *mut Vector3 as u64);
    let r = invoke(GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD, &cells);
    // SAFETY: `gz` and `normal` are 16-byte-aligned stack values living across the call.
    let z = if r.bool(0) {
        f32::from_bits(gz.0 as u32) + cfg.ground_z_offset_x100 as f32 / UNIT_SCALE
    } else {
        anchor.z
    };
    Vector3::make(anchor.x, anchor.y, z)
}

/// Pack a camera/anchor vector into the two native cells used by the host ABI.
pub fn pack_vec3_cells(v: Vector3) -> [u64; 2] {
    let mut cells = Vec::new();
    push_vec3(&mut cells, v);
    [cells[0], cells[1]]
}

/// Argument cells for `VISE::_CREATE_PED` (u64 model, v3 pos, f32 heading in radians).
pub fn create_ped_args(model: u64, pos: Vector3, heading: f32) -> [u64; 4] {
    let p = pack_vec3_cells(pos);
    [model, p[0], p[1], (heading.to_bits() as u64)]
}

/// Argument cells for `PED::GET_CLOSEST_PED` (v3 pos, radius, flags, out-entity pointer).
pub fn closest_ped_args(pos: Vector3, radius: f32, out: &mut AlignedEntityCell) -> [u64; 10] {
    let p = pack_vec3_cells(pos);
    [
        p[0],
        p[1],
        radius.to_bits() as u64,
        1,
        1,
        &mut out.0 as *mut Entity as u64,
        0,
        0,
        u64::MAX,
        0,
    ]
}

/// Single-instance preview host. `real_pet` is passed in every tick so candidate resolution
/// never mistakes the live companion for the preview ped.
pub struct PreviewHost {
    pub cfg: PreviewConfig,
    pub(crate) state: PreviewState,
    pub entity: Option<Entity>,
    pub pending_ticket: Option<u64>,
    pub pending_model: Option<u64>,
    pub outfit_request: Option<(u64, u32)>,
    pub yaw: f32,
    pub frame: u64,
    pub pending_frames: u64,
    pub attempts: u32,
    pub shutdown_requested: bool,
    invoke: NativeInvoke,
}

impl Default for PreviewHost {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct PreviewState {
    phase: PreviewPhase,
    target: Option<PreviewTarget>,
}

impl PreviewHost {
    pub fn new() -> Self {
        Self::with_native(PreviewConfig::embedded(), crate::vise_native)
    }

    pub fn with_native(cfg: PreviewConfig, invoke: NativeInvoke) -> Self {
        Self {
            cfg,
            state: PreviewState { phase: PreviewPhase::Idle, target: None },
            entity: None,
            pending_ticket: None,
            pending_model: None,
            outfit_request: None,
            yaw: 0.0,
            frame: 0,
            pending_frames: 0,
            attempts: 0,
            shutdown_requested: false,
            invoke,
        }
    }

    /// Called from `vise_plugin_shutdown` (worker thread): only sets a flag.
    pub fn shutdown_deferred(&mut self) {
        self.shutdown_requested = true;
    }

    /// Script-tick cleanup on shutdown, or Back / focus loss rollback.
    pub fn rollback(&mut self) {
        self.destroy_entity("rollback");
        self.state.phase = PreviewPhase::Idle;
        self.state.target = None;
        self.pending_ticket = None;
        self.pending_model = None;
        self.outfit_request = None;
        self.frame = 0;
        self.pending_frames = 0;
        self.attempts = 0;
    }

    /// One script tick. `anchor` is computed from the gameplay camera by the caller.
    pub fn tick(&mut self, intent: PreviewIntent, anchor: Vector3, dt: f32, real_pet: Option<Entity>) {
        if self.shutdown_requested {
            self.rollback();
            return;
        }
        match intent {
            PreviewIntent::Rollback => self.rollback(),
            PreviewIntent::None => {
                match self.state.phase {
                    PreviewPhase::Active => self.tick_active(dt),
                    PreviewPhase::Pending => self.tick_pending(anchor, real_pet),
                    _ => {}
                }
            }
            PreviewIntent::Show(target) => {
                let same_model = self.state.target.as_ref().is_some_and(|t| t.model == target.model);
                let same_look = self.state.target.as_ref().is_some_and(|t| t.look == target.look);
                match self.state.phase {
                    PreviewPhase::Idle | PreviewPhase::RollingBack => {
                        self.state.target = Some(target);
                        self.state.phase = PreviewPhase::Pending;
                        self.yaw = self.cfg.spawn_heading_deg;
                        self.pending_frames = 0;
                        self.attempts = 0;
                        self.begin_spawn(anchor, real_pet);
                    }
                    PreviewPhase::Pending => {
                        self.state.target = Some(target.clone());
                        if self.pending_model != Some(target.model) {
                            if let Some(old) = self.pending_model.take() {
                                (self.invoke)(SET_MODEL_AS_NO_LONGER_NEEDED, &[old]);
                            }
                            self.pending_model = Some(target.model);
                            log_line(&format!(
                                "preview: pending model switched model=0x{:016X}", target.model
                            ));
                        }
                        self.tick_pending(anchor, real_pet);
                    }
                    PreviewPhase::Active => {
                        if !same_model {
                            self.destroy_entity("switch");
                            self.state.target = Some(target);
                            self.state.phase = PreviewPhase::Pending;
                            self.yaw = self.cfg.spawn_heading_deg;
                            self.pending_frames = 0;
                            self.attempts = 0;
                            self.begin_spawn(anchor, real_pet);
                        } else {
                            self.state.target = Some(target.clone());
                            if !same_look {
                                self.request_look(target.model, target.look);
                            }
                            self.tick_active(dt);
                        }
                    }
                }
            }
        }
    }

    fn begin_spawn(&mut self, anchor: Vector3, real_pet: Option<Entity>) {
        let Some(target) = self.state.target.clone() else { return };
        if self.pending_ticket.is_some() || self.entity.is_some() {
            return;
        }
        if self.attempts >= self.cfg.max_attempts {
            log_line("preview: rollback reason=spawn_attempts committed=0");
            self.rollback();
            return;
        }
        self.attempts = self.attempts.saturating_add(1);
        let invoke = self.invoke;
        invoke(REQUEST_MODEL, &[target.model]);
        let loaded = invoke(HAS_MODEL_LOADED, &[target.model]).bool(0);
        log_line(&format!(
            "preview: spawn queued model=0x{:016X} anchor=({:.2},{:.2},{:.2}) loaded={}",
            target.model, anchor.x, anchor.y, anchor.z, loaded as u8
        ));
        // VISE `ped_spawn.hpp` declares `_CREATE_PED` heading in radians.
        let args = create_ped_args(target.model, anchor, self.cfg.spawn_heading_deg.to_radians());
        let r = invoke(_CREATE_PED, &args);
        if r.u64(0) == 0 || r.u64(1) == 0 {
            log_line(&format!("preview: spawn failed model=0x{:016X} reason=ticket", target.model));
            return;
        }
        let ticket = r.u64(1);
        self.pending_ticket = Some(ticket);
        self.pending_model = Some(target.model);
        self.pending_frames = 0;
        self.poll_ticket(anchor, real_pet);
    }

    fn tick_pending(&mut self, anchor: Vector3, real_pet: Option<Entity>) {
        self.pending_frames = self.pending_frames.saturating_add(1);
        if self.pending_frames > self.cfg.spawn_timeout_frames {
            log_line("preview: rollback reason=spawn_timeout committed=0");
            self.rollback();
            return;
        }
        self.poll_ticket(anchor, real_pet);
    }

    fn poll_ticket(&mut self, anchor: Vector3, real_pet: Option<Entity>) {
        let (Some(ticket), Some(model)) = (self.pending_ticket, self.pending_model) else { return };
        let invoke = self.invoke;
        let poll = invoke(VISE_CREATE_PED_POLL, &[ticket]);
        let handle = poll.u32(0);
        // A zero poll handle gives no proof that the spawned ped exists; never fall back to
        // configuring an arbitrary nearby ped (which could be the live companion).
        if handle == 0 {
            return;
        }
        let mut out = AlignedEntityCell::default();
        let args = closest_ped_args(
            anchor,
            self.cfg.closest_ped_radius_x100 as f32 / UNIT_SCALE,
            &mut out,
        );
        let found = invoke(PED_GET_CLOSEST_PED, &args);
        let out = out.0;
        let handle_match = (out.a & 0xFFFF_FFFF) == handle as u64
            || (out.a >> 32) == handle as u64
            || (out.b & 0xFFFF_FFFF) == handle as u64;
        let is_real_pet = real_pet.is_some_and(|p| p.a == out.a && p.b == out.b);
        let model_ok = out.valid() && invoke(GET_ENTITY_MODEL, &[out.a, out.b]).u64(0) == model;
        if !found.bool(0) || !out.valid() || is_real_pet || !model_ok || !handle_match {
            return;
        }
        self.pending_ticket = None;
        self.pending_model = None;
        self.entity = Some(out);
        self.configure_entity(out);
        self.state.phase = PreviewPhase::Active;
        self.frame = 0;
        self.pending_frames = 0;
        self.attempts = 0;
        log_line(&format!(
            "preview: spawned e={:016X},{:016X} model=0x{:016X} handle={}",
            out.a, out.b, model, handle
        ));
    }

    fn configure_entity(&self, e: Entity) {
        let invoke = self.invoke;
        invoke(SET_ENTITY_VISIBLE, &[e.a, e.b, 1]);
        invoke(SET_ENTITY_ALPHA, &[e.a, e.b, self.cfg.alpha as u64, 1]);
        invoke(SET_ENTITY_COLLISION, &[e.a, e.b, self.cfg.collision as u64, 1, 1]);
        invoke(FREEZE_ENTITY_POSITION, &[e.a, e.b, self.cfg.frozen as u64]);
        invoke(SET_ENTITY_AS_MISSION_ENTITY, &[e.a, e.b, self.cfg.mission_entity as u64, 1]);
        invoke(SET_ENTITY_HEADING, &[e.a, e.b, (self.yaw.to_bits() as u64)]);
        log_line(&format!(
            "preview: configured alpha={} collision={} frozen={} mission={}",
            self.cfg.alpha,
            self.cfg.collision as u8,
            self.cfg.frozen as u8,
            self.cfg.mission_entity as u8
        ));
    }

    fn request_look(&mut self, model: u64, look: u32) {
        let invoke = self.invoke;
        let r = invoke(_REQUEST_MODEL_OUTFIT, &[model, look as u64]);
        if r.u64(0) == 0 && r.u64(1) == 0 {
            log_line(&format!("preview: outfit refused model=0x{model:016X} look=0x{look:08X}"));
            return;
        }
        self.outfit_request = Some((model, look));
        let loaded = invoke(_HAS_OUTFIT_REQUEST_LOADED, &[model, look as u64]).bool(0);
        if !loaded {
            return;
        }
        if let Some(e) = self.entity {
            invoke(
                _APPLY_INVENTORY_ITEM_TO_PED,
                &[e.a, e.b, model, look as u64, 0],
            );
            log_line(&format!("preview: look applied model=0x{model:016X} look=0x{look:08X}"));
        }
        self.release_outfit();
    }

    fn release_outfit(&mut self) {
        if let Some((model, look)) = self.outfit_request.take() {
            (self.invoke)(_RELEASE_OUTFIT_REQUEST, &[model, look as u64]);
        }
    }

    fn tick_active(&mut self, dt: f32) {
        let Some(e) = self.entity else { return };
        self.frame = self.frame.saturating_add(1);
        if self.cfg.visible_frames > 0 && self.frame > self.cfg.visible_frames {
            log_line("preview: rollback reason=lifetime committed=0");
            self.rollback();
            return;
        }
        self.yaw = (self.yaw + self.cfg.yaw_speed_deg_per_s * dt.max(0.0)) % 360.0;
        (self.invoke)(SET_ENTITY_HEADING, &[e.a, e.b, self.yaw.to_bits() as u64]);
        // Re-check pending outfit requests on subsequent ticks (cross-frame load).
        if let Some((model, look)) = self.outfit_request {
            if (self.invoke)(_HAS_OUTFIT_REQUEST_LOADED, &[model, look as u64]).bool(0) {
                (self.invoke)(_APPLY_INVENTORY_ITEM_TO_PED, &[e.a, e.b, model, look as u64, 0]);
                log_line(&format!("preview: look applied model=0x{model:016X} look=0x{look:08X}"));
                self.release_outfit();
            }
        }
        if let Some(target) = &self.state.target {
            log_line(&format!(
                "preview: focus row={} model=0x{:016X} yaw={:.1} e={:016X},{:016X}",
                target.row_id, target.model, self.yaw, e.a, e.b
            ));
        }
    }

    fn destroy_entity(&mut self, reason: &str) {
        self.release_outfit();
        if let Some(e) = self.entity.take() {
            let mut handle = AlignedEntityCell(e);
            (self.invoke)(DELETE_ENTITY, &[&mut handle.0 as *mut Entity as u64]);
            log_line(&format!(
                "preview: rollback deleted e={:016X},{:016X} committed=0 reason={reason}",
                e.a, e.b
            ));
        }
        // Release any requested streaming model even when no entity was confirmed (spawn timeout).
        if let Some(model) = self.pending_model.take() {
            (self.invoke)(SET_MODEL_AS_NO_LONGER_NEEDED, &[model]);
        }
        self.pending_ticket = None;
        self.state.phase = PreviewPhase::RollingBack;
    }

    /// Number of live preview entities currently owned by this host (0 or 1).
    pub fn live_count(&self) -> usize {
        usize::from(self.entity.is_some())
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static MODEL: RefCell<u64> = const { RefCell::new(11) };
        static CANDIDATE: RefCell<Entity> = const { RefCell::new(Entity::new(0x1000, 7)) };
        static POLL_HANDLE: RefCell<u32> = const { RefCell::new(7) };
    }

    fn target_model() -> u64 {
        MODEL.with(|m| *m.borrow())
    }

    fn fake(id: u64, args: &[u64]) -> NativeResult {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if id == GET_GAMEPLAY_CAM_COORD {
            let p = pack_vec3_cells(Vector3::make(0.0, 0.0, 2.0));
            return NativeResult::from_vise_returns(&[p[0], p[1], 0, 0]);
        }
        if id == GET_GAMEPLAY_CAM_ROT {
            return NativeResult::from_vise_returns(&[0, 0, 0, 0]);
        }
        if id == GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD {
            if let Some(&ptr) = args.get(2) {
                // SAFETY: `camera_anchor` passes a live writable `gz` out-pointer.
                unsafe { *(ptr as *mut f32) = 1.0 };
            }
            return NativeResult::from_vise_returns(&[1, 0, 0, 0]);
        }
        if id == _REQUEST_MODEL_OUTFIT {
            return NativeResult::from_vise_returns(&[1, 1, 0, 0]);
        }
        if id == HAS_MODEL_LOADED || id == _HAS_OUTFIT_REQUEST_LOADED {
            return NativeResult::from_vise_returns(&[1, 0, 0, 0]);
        }
        if id == _CREATE_PED {
            return NativeResult::from_vise_returns(&[1, 7, 0, 0]);
        }
        if id == VISE_CREATE_PED_POLL {
            let h = POLL_HANDLE.with(|v| *v.borrow());
            return NativeResult::from_vise_returns(&[h as u64, 0, 0, 0]);
        }
        if id == PED_GET_CLOSEST_PED {
            let candidate = CANDIDATE.with(|c| *c.borrow());
            if let Some(&ptr) = args.get(5) {
                // SAFETY: `closest_ped_args` passes a live writable 16-byte aligned `Entity` out-pointer.
                unsafe { *(ptr as *mut AlignedEntityCell) = AlignedEntityCell(candidate) };
            }
            return NativeResult::from_vise_returns(&[1, 0, 0, 0]);
        }
        if id == GET_ENTITY_MODEL {
            return NativeResult::from_vise_returns(&[target_model(), 0, 0, 0]);
        }
        NativeResult::default()
    }

    fn calls(id: u64) -> usize {
        RECORDED.with(|r| r.borrow().iter().filter(|(i, _)| *i == id).count())
    }

    fn clear() {
        RECORDED.with(|r| r.borrow_mut().clear());
        MODEL.with(|m| *m.borrow_mut() = 11);
        CANDIDATE.with(|c| *c.borrow_mut() = Entity::new(0x1000, 7));
        POLL_HANDLE.with(|h| *h.borrow_mut() = 7);
    }

    fn target(model: u64, look: u32) -> PreviewTarget {
        PreviewTarget { row_id: 1301, category: "harness".into(), model, look }
    }

    #[test]
    fn config_and_native_argument_packing_are_data_driven() {
        let c = PreviewConfig::embedded();
        assert_eq!(c.alpha, 180);
        assert_eq!(c.yaw_speed_deg_per_s, 45.0);
        assert_eq!(c.spawn_timeout_frames, 8);
        assert_eq!(create_ped_args(11, Vector3::make(1.0, 2.0, 3.0), 4.0)[0], 11);
        let mut e = AlignedEntityCell::default();
        let args = closest_ped_args(Vector3::make(1.0, 2.0, 3.0), 5.0, &mut e);
        assert_eq!(args[5], &mut e.0 as *mut Entity as u64);
        assert_eq!(args[2], (5.0f32).to_bits() as u64);
    }

    #[test]
    fn native_out_pointers_are_16_byte_aligned() {
        assert_eq!(std::mem::align_of::<AlignedScalarCell>(), 16);
        assert_eq!(std::mem::align_of::<AlignedVec3Cell>(), 16);
        assert_eq!(std::mem::align_of::<AlignedEntityCell>(), 16);
        assert_eq!(std::mem::size_of::<AlignedEntityCell>(), 16);
        let mut e = AlignedEntityCell::default();
        let args = closest_ped_args(Vector3::default(), 1.0, &mut e);
        assert_eq!(args[5] % 16, 0);
    }

    #[test]
    fn show_spawns_one_real_ped_via_named_create_ped_and_configures_it() {
        clear();
        MODEL.with(|m| *m.borrow_mut() = 11);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        assert_eq!(host.live_count(), 1);
        assert_eq!(calls(_CREATE_PED), 1);
        assert_eq!(calls(SET_ENTITY_ALPHA), 1);
        assert_eq!(calls(SET_ENTITY_COLLISION), 1);
        assert_eq!(calls(FREEZE_ENTITY_POSITION), 1);
        assert_eq!(calls(SET_ENTITY_AS_MISSION_ENTITY), 1);
        assert_eq!(host.state.phase, PreviewPhase::Active);
        host.tick(PreviewIntent::None, anchor, 1.0, None);
        assert_eq!(calls(SET_ENTITY_HEADING), 2);
    }

    #[test]
    fn rollback_and_shutdown_delete_only_preview_entity() {
        clear();
        MODEL.with(|m| *m.borrow_mut() = 11);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        let preview = host.entity.unwrap();
        let real_pet = Entity::new(0xDEAD, 0xBEEF);
        assert_ne!(preview.a, real_pet.a);
        host.tick(PreviewIntent::Rollback, anchor, 0.0, Some(real_pet));
        assert_eq!(host.live_count(), 0);
        assert_eq!(calls(DELETE_ENTITY), 1);
        assert_eq!(host.state.phase, PreviewPhase::Idle);

        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, Some(real_pet));
        host.shutdown_deferred();
        host.tick(PreviewIntent::None, anchor, 0.0, Some(real_pet));
        assert_eq!(host.live_count(), 0);
        assert_eq!(calls(DELETE_ENTITY), 2);
    }

    #[test]
    fn model_switch_deletes_old_before_spawning_new_single_instance() {
        clear();
        MODEL.with(|m| *m.borrow_mut() = 11);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        MODEL.with(|m| *m.borrow_mut() = 22);
        host.tick(PreviewIntent::Show(target(22, 2)), anchor, 0.0, None);
        assert_eq!(calls(DELETE_ENTITY), 1);
        assert_eq!(calls(_CREATE_PED), 2);
        assert_eq!(host.live_count(), 1);
    }

    #[test]
    fn look_change_uses_outfit_chain_and_releases_request() {
        clear();
        MODEL.with(|m| *m.borrow_mut() = 11);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        host.tick(PreviewIntent::Show(target(11, 3)), anchor, 0.0, None);
        assert_eq!(calls(_REQUEST_MODEL_OUTFIT), 1);
        assert_eq!(calls(_APPLY_INVENTORY_ITEM_TO_PED), 1);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(host.outfit_request.is_none());
    }

    #[test]
    fn real_pet_is_never_accepted_as_preview_candidate() {
        clear();
        let real = Entity::new(0x1000, 7);
        CANDIDATE.with(|c| *c.borrow_mut() = real);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, Some(real));
        assert_eq!(host.live_count(), 0);
        assert_eq!(host.entity, None);
        assert_eq!(calls(SET_ENTITY_ALPHA), 0);
        assert_eq!(calls(SET_ENTITY_COLLISION), 0);
        assert_eq!(calls(DELETE_ENTITY), 0);
    }

    #[test]
    fn zero_poll_handle_is_rejected_without_configuring_any_ped() {
        clear();
        POLL_HANDLE.with(|h| *h.borrow_mut() = 0);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        assert_eq!(host.live_count(), 0);
        assert_eq!(calls(PED_GET_CLOSEST_PED), 0);
        assert_eq!(calls(SET_ENTITY_ALPHA), 0);
        assert_eq!(calls(SET_ENTITY_COLLISION), 0);
        host.tick(PreviewIntent::Rollback, anchor, 0.0, None);
        assert_eq!(calls(DELETE_ENTITY), 0);
    }

    #[test]
    fn create_ped_receives_heading_in_radians() {
        clear();
        let mut cfg = PreviewConfig::embedded();
        cfg.spawn_heading_deg = 90.0;
        let mut host = PreviewHost::with_native(cfg, fake);
        host.tick(PreviewIntent::Show(target(11, 2)), Vector3::make(1.0, 2.0, 3.0), 0.0, None);
        let call = RECORDED.with(|r| r.borrow().iter().find(|(id, _)| *id == _CREATE_PED).cloned());
        let heading = f32::from_bits(call.unwrap().1[3] as u32);
        assert!((heading - std::f32::consts::FRAC_PI_2).abs() < 0.0001);
    }

    #[test]
    fn spawn_timeout_releases_streaming_model_and_pending_target_switch_updates_model() {
        clear();
        POLL_HANDLE.with(|h| *h.borrow_mut() = 0);
        let mut host = PreviewHost::with_native(PreviewConfig::embedded(), fake);
        let anchor = Vector3::make(1.0, 2.0, 3.0);
        host.tick(PreviewIntent::Show(target(11, 2)), anchor, 0.0, None);
        assert_eq!(host.pending_model, Some(11));
        host.tick(PreviewIntent::Show(target(22, 2)), anchor, 0.0, None);
        assert_eq!(host.pending_model, Some(22));
        for _ in 0..host.cfg.spawn_timeout_frames + 1 {
            host.tick(PreviewIntent::None, anchor, 0.0, None);
        }
        assert_eq!(host.live_count(), 0);
        assert_eq!(host.pending_model, None);
        assert_eq!(calls(SET_MODEL_AS_NO_LONGER_NEEDED), 2);
    }
}
