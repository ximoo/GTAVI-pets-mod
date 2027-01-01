//! Pure focus-driven 3D preview state machine.
//!
//! The preview is a real world-space ped spawned and rotated by the host adapter. This
//! module owns only the intent/command contract: focus rows produce a `PreviewIntent`,
//! `transition` emits `Spawn` / `ApplyLook` / `Rotate` / `Destroy` commands, and every
//! `Rollback` or `Shutdown` destroys the single preview entity without touching the real pet.
//! Coordinates, rotation speed and lifecycle frame counts come from `config/ui_layout.json`;
//! labels come from `i18n.rs` keys.

#![allow(dead_code)]

use crate::breeds::breed_find;
use crate::config::EMBEDDED_UI_LAYOUT_JSON;
use crate::i18n::{tr, Language};
use crate::log;
use crate::looks::looks_of;
use crate::pet::Vector3;
use crate::ports_assets::Json;

/// Scale for fixed-point centimetre offsets declared in the layout manifest.
const UNIT_SCALE: f32 = 100.0;

/// All preview geometry, rotation and lifecycle numbers from `config/ui_layout.json`.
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
    pub label_key: String,
}

impl PreviewConfig {
    pub fn parse(manifest_json: &str) -> Result<Self, &'static str> {
        let root = Json::parse(manifest_json).map_err(|_| "invalid ui layout json")?;
        let appearance = root
            .get("gameui")
            .and_then(|g| g.get("appearance"))
            .and_then(|a| a.get("preview"))
            .ok_or("missing gameui.appearance.preview")?;
        let integer = |key: &str| appearance.integer(key).ok_or("missing preview integer");
        let string = |key: &str| appearance.string(key).ok_or("missing preview string");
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
            label_key: string("label_key")?.to_string(),
        })
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_UI_LAYOUT_JSON).expect("embedded ui_layout.json preview must be valid")
    }

    pub fn label(&self, lang: Language) -> String {
        tr(lang, &self.label_key).to_string()
    }

    /// World-space anchor in front of the gameplay camera, offset to the side so the
    /// native Settings panel does not cover the ped. `cam_rot` uses GTA pitch/roll/yaw degrees.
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

    /// Advance one tick's yaw, wrapping to `[0, 360)`.
    pub fn advance_yaw(&self, yaw: f32, dt: f32) -> f32 {
        let step = self.yaw_speed_deg_per_s * dt.max(0.0);
        (yaw + step) % 360.0
    }
}

/// What the focused appearance row asks the preview to display.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewTarget {
    pub row_id: u32,
    pub category: String,
    pub label: String,
    pub model: u64,
    pub look: u32,
}

impl PreviewTarget {
    /// Resolve a native look for the active pet's breed from a declared category index.
    /// The category is a declared UI label, not a named native outfit.
    pub fn from_breed(
        row_id: u32,
        category: &str,
        label: &str,
        breed_id: &str,
        category_index: usize,
        fallback_model: u64,
        fallback_look: u32,
    ) -> Self {
        let breed = breed_find(breed_id);
        let looks = looks_of(breed_id);
        let model = breed.map(|b| b.hash64).unwrap_or(fallback_model);
        let look = looks
            .get(category_index % looks.len().max(1))
            .copied()
            .unwrap_or(fallback_look);
        Self { row_id, category: category.to_string(), label: label.to_string(), model, look }
    }
}

/// Intent derived from the GameUI focus contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewIntent {
    None,
    Show(PreviewTarget),
    Rollback,
    Shutdown,
}

/// Pure lifecycle phase of the single preview entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewPhase {
    Idle,
    Pending,
    Active,
    RollingBack,
}

/// Host-side actions produced by [`PreviewState::transition`].
#[derive(Clone, Debug, PartialEq)]
pub enum PreviewCommand {
    Spawn { model: u64, look: u32, heading: f32 },
    ApplyLook { model: u64, look: u32 },
    Rotate { yaw: f32 },
    Destroy,
}

/// Single-instance preview state; `entity` holds the opaque two-cell native handle.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewState {
    pub phase: PreviewPhase,
    pub target: Option<PreviewTarget>,
    pub entity: Option<(u64, u64)>,
    pub yaw: f32,
    pub frame: u64,
    pub pending_frames: u64,
    pub attempts: u32,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            phase: PreviewPhase::Idle,
            target: None,
            entity: None,
            yaw: 0.0,
            frame: 0,
            pending_frames: 0,
            attempts: 0,
        }
    }
}

/// Map the GameUI focus contract (`kind`, `category`, `action`) into a preview intent.
/// Only `kind == "preview"` while the page is open spawns/holds a preview; focus loss to any
/// other row or tab, page close and Back all roll back so the single entity is deleted and
/// the real pet is never touched.
pub fn intent_from_focus(
    open: bool,
    kind: &str,
    row_id: u32,
    category: &str,
    label: &str,
    target: Option<PreviewTarget>,
) -> PreviewIntent {
    if !open || kind != "preview" {
        return PreviewIntent::Rollback;
    }
    match target {
        Some(mut t) => {
            t.row_id = row_id;
            if !category.is_empty() {
                t.category = category.to_string();
            }
            if !label.is_empty() {
                t.label = label.to_string();
            }
            PreviewIntent::Show(t)
        }
        None => PreviewIntent::Rollback,
    }
}

impl PreviewState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_entity(&self) -> bool {
        self.entity.is_some()
    }

    /// Acknowledge a successfully spawned preview ped.
    pub fn confirm_spawn(&mut self, entity: (u64, u64), cfg: &PreviewConfig) {
        self.entity = Some(entity);
        self.phase = PreviewPhase::Active;
        self.frame = 0;
        self.pending_frames = 0;
        self.attempts = 0;
        self.yaw = cfg.spawn_heading_deg;
        if let Some(t) = &self.target {
            log(&format!("preview: spawned e={:016X},{:016X} model=0x{:016X}", entity.0, entity.1, t.model));
        }
    }

    /// Force `Rollback` on shutdown / Back / focus loss; returns commands to execute.
    pub fn force_rollback(&mut self) -> Vec<PreviewCommand> {
        self.transition(PreviewIntent::Rollback, 0.0, &PreviewConfig::embedded())
    }

    /// Drive one script tick. Never emits any command that touches the real pet.
    pub fn transition(
        &mut self,
        intent: PreviewIntent,
        dt: f32,
        cfg: &PreviewConfig,
    ) -> Vec<PreviewCommand> {
        let mut cmds = Vec::new();
        match intent {
            PreviewIntent::Shutdown => {
                cmds.extend(self.destroy_current("shutdown"));
                self.phase = PreviewPhase::Idle;
                self.target = None;
            }
            PreviewIntent::Rollback => {
                cmds.extend(self.destroy_current("focus"));
                self.phase = PreviewPhase::Idle;
                self.target = None;
                self.frame = 0;
                self.pending_frames = 0;
                self.attempts = 0;
            }
            PreviewIntent::None => {
                if self.phase == PreviewPhase::Active {
                    cmds.extend(self.tick_active(dt, cfg));
                } else if self.phase == PreviewPhase::Pending {
                    cmds.extend(self.tick_pending(cfg));
                }
            }
            PreviewIntent::Show(target) => {
                match self.phase {
                    PreviewPhase::Idle | PreviewPhase::RollingBack => {
                        self.target = Some(target);
                        self.phase = PreviewPhase::Pending;
                        self.pending_frames = 0;
                        self.attempts = 0;
                        self.yaw = cfg.spawn_heading_deg;
                    }
                    PreviewPhase::Pending => {
                        self.target = Some(target);
                        cmds.extend(self.tick_pending(cfg));
                    }
                    PreviewPhase::Active => {
                        let same_model = self.target.as_ref().is_some_and(|t| t.model == target.model);
                        let same_look = self.target.as_ref().is_some_and(|t| t.look == target.look);
                        if !same_model {
                            // Single instance: delete the old preview before spawning the new one.
                            cmds.extend(self.destroy_current("switch"));
                            self.target = Some(target);
                            self.phase = PreviewPhase::Pending;
                            self.pending_frames = 0;
                            self.attempts = 0;
                            self.yaw = cfg.spawn_heading_deg;
                        } else {
                            self.target = Some(target.clone());
                            if !same_look {
                                cmds.push(PreviewCommand::ApplyLook { model: target.model, look: target.look });
                            }
                            cmds.extend(self.tick_active(dt, cfg));
                        }
                    }
                }
            }
        }
        cmds
    }

    fn tick_pending(&mut self, cfg: &PreviewConfig) -> Vec<PreviewCommand> {
        let mut cmds = Vec::new();
        self.pending_frames = self.pending_frames.saturating_add(1);
        if self.pending_frames > cfg.spawn_timeout_frames {
            cmds.extend(self.destroy_current("timeout"));
            self.phase = PreviewPhase::Idle;
            self.target = None;
            self.pending_frames = 0;
        }
        cmds
    }

    fn tick_active(&mut self, dt: f32, cfg: &PreviewConfig) -> Vec<PreviewCommand> {
        let mut cmds = Vec::new();
        self.frame = self.frame.saturating_add(1);
        if cfg.visible_frames > 0 && self.frame > cfg.visible_frames {
            cmds.extend(self.destroy_current("lifetime"));
            self.phase = PreviewPhase::Idle;
            self.target = None;
            return cmds;
        }
        self.yaw = cfg.advance_yaw(self.yaw, dt);
        cmds.push(PreviewCommand::Rotate { yaw: self.yaw });
        if let (Some(target), Some(entity)) = (&self.target, self.entity) {
            log(&format!(
                "preview: focus row={} model=0x{:016X} yaw={:.1} e={:016X},{:016X}",
                target.row_id, target.model, self.yaw, entity.0, entity.1
            ));
        }
        cmds
    }

    fn destroy_current(&mut self, reason: &str) -> Vec<PreviewCommand> {
        let mut cmds = Vec::new();
        if let Some(entity) = self.entity.take() {
            log(&format!(
                "preview: rollback deleted e={:016X},{:016X} committed=0 reason={reason}",
                entity.0, entity.1
            ));
            cmds.push(PreviewCommand::Destroy);
        }
        self.phase = PreviewPhase::RollingBack;
        cmds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> PreviewConfig {
        PreviewConfig::embedded()
    }

    fn target(model: u64, look: u32) -> PreviewTarget {
        PreviewTarget { row_id: 1301, category: "harness".into(), label: "Harness".into(), model, look }
    }

    #[test]
    fn embedded_config_drives_every_numeric_parameter() {
        let c = cfg();
        assert_eq!(c.forward_x100, 320);
        assert_eq!(c.side_x100, -110);
        assert_eq!(c.yaw_speed_deg_per_s, 45.0);
        assert_eq!(c.alpha, 180);
        assert!(!c.collision);
        assert!(c.frozen);
        assert!(c.mission_entity);
        assert_eq!(c.spawn_timeout_frames, 8);
        assert_eq!(c.visible_frames, 600);
        assert_eq!(c.label_key, "settings_appearance_preview");
        assert_eq!(c.label(Language::Zh), "3D 预览");
        assert_eq!(c.label(Language::En), "3D preview");
        let cam = Vector3::make(10.0, 20.0, 5.0);
        let rot = Vector3::make(0.0, 0.0, 0.0);
        let a = c.anchor(cam, rot);
        assert!((a.x - 13.2).abs() < 0.001);
        assert!((a.y - 18.9).abs() < 0.001);
        assert!((a.z - 5.0).abs() < 0.001);
        let turned = c.anchor(cam, Vector3::make(0.0, 0.0, 90.0));
        assert!((turned.x - 11.1).abs() < 0.001);
        assert!((turned.y - 23.2).abs() < 0.001);
        assert!((c.advance_yaw(350.0, 0.5) - 12.5).abs() < 0.001);
    }

    #[test]
    fn focus_routes_only_preview_kind_and_rolls_back_on_close() {
        let t = target(42, 7);
        assert_eq!(
            intent_from_focus(true, "preview", 1301, "harness", "Harness", Some(t.clone())),
            PreviewIntent::Show(t.clone())
        );
        assert_eq!(
            intent_from_focus(true, "rebind_capture", 1310, "", "", Some(t.clone())),
            PreviewIntent::Rollback
        );
        assert_eq!(
            intent_from_focus(true, "setting", 1100, "", "", Some(t.clone())),
            PreviewIntent::Rollback
        );
        assert_eq!(intent_from_focus(true, "preview", 1301, "", "", None), PreviewIntent::Rollback);
        assert_eq!(intent_from_focus(false, "preview", 1301, "", "", Some(t)), PreviewIntent::Rollback);
    }

    #[test]
    fn focus_leaving_preview_destroys_entity_and_never_commits() {
        let c = cfg();
        let mut st = PreviewState::new();
        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st.confirm_spawn((0xAA, 0xBB), &c);
        let intent = intent_from_focus(true, "rebind_capture", 1310, "", "", Some(target(11, 2)));
        assert_eq!(intent, PreviewIntent::Rollback);
        assert_eq!(st.transition(intent, 0.0, &c), vec![PreviewCommand::Destroy]);
        assert_eq!(st.phase, PreviewPhase::Idle);
        assert!(!st.has_entity());
        assert!(st.target.is_none());
    }

    #[test]
    fn show_spawns_single_entity_then_rotates() {
        let c = cfg();
        let mut st = PreviewState::new();
        let cmds = st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        assert_eq!(cmds, vec![]);
        assert_eq!(st.phase, PreviewPhase::Pending);
        assert!(!st.has_entity());
        st.confirm_spawn((0xAA, 0xBB), &c);
        assert_eq!(st.phase, PreviewPhase::Active);
        assert!(st.has_entity());
        let cmds = st.transition(PreviewIntent::None, 1.0, &c);
        assert_eq!(cmds, vec![PreviewCommand::Rotate { yaw: 45.0 }]);
        assert!((st.yaw - 45.0).abs() < 0.001);
    }

    #[test]
    fn look_change_applies_to_preview_only_and_keeps_same_entity() {
        let c = cfg();
        let mut st = PreviewState::new();
        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st.confirm_spawn((0xAA, 0xBB), &c);
        let cmds = st.transition(PreviewIntent::Show(target(11, 3)), 1.0, &c);
        assert_eq!(
            cmds,
            vec![PreviewCommand::ApplyLook { model: 11, look: 3 }, PreviewCommand::Rotate { yaw: 45.0 }]
        );
        assert_eq!(st.entity, Some((0xAA, 0xBB)));
    }

    #[test]
    fn model_change_deletes_old_preview_before_new_spawn() {
        let c = cfg();
        let mut st = PreviewState::new();
        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st.confirm_spawn((0xAA, 0xBB), &c);
        let cmds = st.transition(PreviewIntent::Show(target(22, 2)), 0.0, &c);
        assert_eq!(cmds, vec![PreviewCommand::Destroy]);
        assert_eq!(st.phase, PreviewPhase::Pending);
        assert!(!st.has_entity());
        assert_eq!(st.target.as_ref().map(|t| t.model), Some(22));
    }

    #[test]
    fn rollback_and_shutdown_delete_entity_and_never_commit() {
        let c = cfg();
        let mut st = PreviewState::new();
        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st.confirm_spawn((0xAA, 0xBB), &c);
        assert_eq!(st.transition(PreviewIntent::Rollback, 0.0, &c), vec![PreviewCommand::Destroy]);
        assert_eq!(st.phase, PreviewPhase::Idle);
        assert!(!st.has_entity());
        assert!(st.target.is_none());
        assert_eq!(st.force_rollback(), vec![]);

        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st.confirm_spawn((0xCC, 0xDD), &c);
        assert_eq!(st.transition(PreviewIntent::Shutdown, 0.0, &c), vec![PreviewCommand::Destroy]);
        assert_eq!(st.phase, PreviewPhase::Idle);
        assert!(!st.has_entity());
    }

    #[test]
    fn pending_timeout_and_active_lifetime_auto_rollback() {
        let c = cfg();
        let mut st = PreviewState::new();
        st.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        for _ in 0..c.spawn_timeout_frames {
            assert_eq!(st.transition(PreviewIntent::None, 0.0, &c), vec![]);
        }
        assert_eq!(st.transition(PreviewIntent::None, 0.0, &c), vec![]);
        assert_eq!(st.phase, PreviewPhase::Idle);

        let mut st2 = PreviewState::new();
        st2.transition(PreviewIntent::Show(target(11, 2)), 0.0, &c);
        st2.confirm_spawn((0xAA, 0xBB), &c);
        for _ in 0..c.visible_frames {
            let cmds = st2.transition(PreviewIntent::None, 0.0, &c);
            assert!(cmds.contains(&PreviewCommand::Rotate { yaw: 0.0 }));
        }
        assert_eq!(st2.transition(PreviewIntent::None, 0.0, &c), vec![PreviewCommand::Destroy]);
        assert_eq!(st2.phase, PreviewPhase::Idle);
    }

    #[test]
    fn target_resolves_model_and_native_look_from_breed_catalog() {
        let t = PreviewTarget::from_breed(1301, "harness", "Harness", "crm_dog_boxer_f_00", 1, 0, 0);
        let breed = breed_find("crm_dog_boxer_f_00").unwrap();
        assert_eq!(t.model, breed.hash64);
        assert_eq!(t.look, looks_of("crm_dog_boxer_f_00")[1]);
        let unknown = PreviewTarget::from_breed(1301, "collar", "Collar", "unknown_breed", 0, 99, 7);
        assert_eq!((unknown.model, unknown.look), (99, 7));
    }
}
