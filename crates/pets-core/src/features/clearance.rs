//! Capsule clearance, ground-normal slope, detour and species-capability landing gates.
//!
//! Pure logic lives here; host-side native packing lives in `pets-host`'s shapetest adapter.
//! Thresholds and flags are read from the embedded declarative manifest (overridable at runtime
//! via [`ClearanceThresholds::load`]); every landing decision also goes through
//! `capability::allow(state, species, Action)` so `config/species.json` is the single truth for
//! species limits (bird interior ban / pickup-bed exception, horse mount-only, etc.).

use super::capability::{self, Action, CapabilityState, Decision};
use crate::ports_assets::Json;

/// Schema version of the embedded clearance threshold manifest.
pub const CLEARANCE_SCHEMA_VERSION: u32 = 1;

/// Declarative defaults; centimetre integers avoid float parsing in the compact JSON reader.
pub const EMBEDDED_CLEARANCE_JSON: &str = r#"{
  "schema_version": 1,
  "max_slope_deg": 45,
  "max_ground_delta_cm": 150,
  "radius_padding_cm": 10,
  "radius_min_cm": 25,
  "radius_max_cm": 60,
  "radius_fallback_cm": 35,
  "capsule_lift_cm": 25,
  "gap_cm": 15,
  "shape_flags": 15,
  "safe_coord_flags": 16,
  "probe_height_cm": 500,
  "los_lift_cm": 50,
  "detour_margin_cm": 35,
  "follow_offset_y_cm": -250,
  "stuck_offset_y_cm": 200,
  "dedupe_eps_cm": 50,
  "ring_radii_cm": [250, 350, 500],
  "ring_count": 8
}"#;

/// Conversion scale for centimetre-declared manifest values.
pub const CM_PER_M: f32 = 100.0;

/// Plain 3D position / normal, shared by the core feature and the host adapter.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub fn make(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    pub fn add(self, o: Self) -> Self {
        Self::make(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    pub fn sub(self, o: Self) -> Self {
        Self::make(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    pub fn scale(self, k: f32) -> Self {
        Self::make(self.x * k, self.y * k, self.z * k)
    }

    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }

    pub fn dist(self, o: Self) -> f32 {
        self.sub(o).len()
    }

    pub fn normalize(self) -> Self {
        let l = self.len();
        if l.is_finite() && l > f32::EPSILON {
            self.scale(1.0 / l)
        } else {
            Self::default()
        }
    }

    pub fn horizontal(self) -> Self {
        Self::make(self.x, self.y, 0.0)
    }
}

/// `GET_SHAPE_TEST_RESULT` payload. `entity` is an opaque `(a, b)` entity pair.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeHit {
    pub hit: bool,
    pub end_coord: Vec3,
    pub normal: Vec3,
    pub entity: (u64, u64),
}

/// A landing point that passed every clearance criterion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Accept {
    pub pos: Vec3,
    pub ground_z: f32,
    pub normal: Vec3,
    pub radius: f32,
}

/// Pure clearance verdict; `reason` matches the design log reasons verbatim.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Accept(Accept),
    Reject(&'static str, Option<ShapeHit>),
}

impl Verdict {
    pub fn reason(&self) -> &'static str {
        match self {
            Verdict::Accept(_) => "accepted",
            Verdict::Reject(r, _) => r,
        }
    }

    pub fn accepted(&self) -> Option<Accept> {
        match self {
            Verdict::Accept(a) => Some(*a),
            Verdict::Reject(_, _) => None,
        }
    }
}

/// Data-driven capsule/ground/detour thresholds (centimetres in manifest, metres here).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClearanceThresholds {
    pub max_slope_deg: f32,
    pub max_ground_delta: f32,
    pub radius_padding: f32,
    pub radius_min: f32,
    pub radius_max: f32,
    pub radius_fallback: f32,
    pub capsule_lift: f32,
    pub gap: f32,
    pub shape_flags: i32,
    pub safe_coord_flags: i32,
    pub probe_height: f32,
    pub los_lift: f32,
    pub detour_margin: f32,
    pub follow_offset_y: f32,
    pub stuck_offset_y: f32,
    pub dedupe_eps: f32,
    pub ring_radii: [f32; 3],
    pub ring_count: usize,
}

impl ClearanceThresholds {
    pub fn embedded() -> Self {
        Self::load(EMBEDDED_CLEARANCE_JSON).expect("embedded clearance manifest must be valid")
    }

    pub fn load(json: &str) -> Option<Self> {
        let root = Json::parse(json).ok()?;
        if root.integer("schema_version") != Some(i64::from(CLEARANCE_SCHEMA_VERSION)) {
            return None;
        }
        let cm = |k: &str| -> Option<f32> {
            Some(root.integer(k)? as f32 / CM_PER_M)
        };
        let radii = root.array("ring_radii_cm")?;
        if radii.len() != 3 {
            return None;
        }
        let mut ring_radii = [0.0; 3];
        for (i, v) in radii.iter().enumerate() {
            ring_radii[i] = v.as_i64()? as f32 / CM_PER_M;
        }
        let ring_count = usize::try_from(root.integer("ring_count")?).ok()?;
        let shape_flags = i32::try_from(root.integer("shape_flags")?).ok()?;
        let safe_coord_flags = i32::try_from(root.integer("safe_coord_flags")?).ok()?;
        let out = Self {
            max_slope_deg: root.integer("max_slope_deg")? as f32,
            max_ground_delta: cm("max_ground_delta_cm")?,
            radius_padding: cm("radius_padding_cm")?,
            radius_min: cm("radius_min_cm")?,
            radius_max: cm("radius_max_cm")?,
            radius_fallback: cm("radius_fallback_cm")?,
            capsule_lift: cm("capsule_lift_cm")?,
            gap: cm("gap_cm")?,
            shape_flags,
            safe_coord_flags,
            probe_height: cm("probe_height_cm")?,
            los_lift: cm("los_lift_cm")?,
            detour_margin: cm("detour_margin_cm")?,
            follow_offset_y: cm("follow_offset_y_cm")?,
            stuck_offset_y: cm("stuck_offset_y_cm")?,
            dedupe_eps: cm("dedupe_eps_cm")?,
            ring_radii,
            ring_count,
        };
        if out.max_slope_deg <= 0.0 || out.max_slope_deg > 90.0
            || out.radius_min <= 0.0 || out.radius_max < out.radius_min
            || out.gap < 0.0 || out.ring_count == 0
            || out.ring_radii.iter().any(|r| !r.is_finite() || *r <= 0.0)
        {
            return None;
        }
        Some(out)
    }

    pub fn log_line(&self) -> String {
        format!(
            "k9: clearance: config schema={} flags={} max_slope_deg={} gap={:.2} r=[{:.2},{:.2}]",
            CLEARANCE_SCHEMA_VERSION, self.shape_flags, self.max_slope_deg, self.gap,
            self.radius_min, self.radius_max
        )
    }
}

/// Host-collected native facts. `pets-core` stays `forbid(unsafe_code)`: out-pointer
/// buffers, 16-byte alignments and native packing belong to `pets-host`.
pub trait ClearanceProbe {
    fn has_collision_loaded(&mut self, at: Vec3) -> bool;
    fn get_safe_coord_for_ped(&mut self, at: Vec3, flags: i32) -> Option<Vec3>;
    fn get_ground_z_and_normal(&mut self, at: Vec3) -> Option<(f32, Vec3)>;
    fn get_approx_floor(&mut self, at: Vec3) -> Option<f32>;
    fn has_entity_clear_los(&mut self, entity: (u64, u64), to: Vec3) -> bool;
    fn get_model_dimensions(&mut self, model: u64) -> Option<(Vec3, Vec3)>;
    fn start_shape_test_capsule(
        &mut self,
        from: Vec3,
        to: Vec3,
        radius: f32,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32;
    fn get_shape_test_result(&mut self, handle: i32) -> Option<ShapeHit>;
    fn start_expensive_los(
        &mut self,
        from: Vec3,
        to: Vec3,
        flags: i32,
        ignore: (u64, u64),
        opts: i32,
    ) -> i32;
    fn set_coords_no_offset(&mut self, entity: (u64, u64), pos: Vec3);
    fn place_entity_on_ground(&mut self, entity: (u64, u64));
    fn set_ped_collision_avoidance_radius(&mut self, ped: (u64, u64), radius: f32);
    fn offset_from(&mut self, entity: (u64, u64), offset: Vec3) -> Vec3;
    fn coords(&mut self, entity: (u64, u64)) -> Vec3;
}

/// Forward collected criterion lines to the core logger.
pub fn emit_logs(logs: &[String]) {
    for line in logs {
        crate::log(line);
    }
}

/// `capability: allowed species=bird action=ride zone=TruckBed` and denied lines.
pub fn capability_log(decision: &Decision, species: &str, action: Action<'_>) -> String {
    if !decision.allowed {
        return decision.log_line(species, action);
    }
    match (action, &decision.zone) {
        (_, Some(zone)) => format!(
            "capability: allowed species={species} action={} zone={zone}",
            action.key()
        ),
        (_, None) => decision.log_line(species, action),
    }
}

/// Data-driven interior gate; logs `capability: denied species=<s> action=enter_interior reason=no_interior`
/// when the species may not enter interiors.
pub fn check_interior<S: CapabilityState + ?Sized>(
    state: &S,
    species: &str,
    logs: &mut Vec<String>,
) -> bool {
    let decision = capability::allow(state, species, Action::EnterInterior);
    logs.push(capability_log(&decision, species, Action::EnterInterior));
    decision.allowed
}

/// Data-driven ride-zone gate (e.g. `TruckBed` pickup exception, `Cabin`, or empty for mounts).
pub fn check_ride<S: CapabilityState + ?Sized>(
    state: &S,
    species: &str,
    zone: &str,
    logs: &mut Vec<String>,
) -> bool {
    let decision = capability::allow(state, species, Action::Ride(zone));
    logs.push(capability_log(&decision, species, Action::Ride(zone)));
    decision.allowed
}

/// `acos(clamp(normal.z, -1, 1))` in degrees; degenerate normals read as vertical (90 deg).
pub fn slope_deg(normal: Vec3) -> f32 {
    let n = normal.normalize();
    if n.len() <= f32::EPSILON {
        return 90.0;
    }
    n.z.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Capsule radius from model dimensions (`max(width, depth) * 0.5 + padding`, clamped).
pub fn capsule_radius(dims: Option<(Vec3, Vec3)>, cfg: &ClearanceThresholds) -> f32 {
    let Some((min, max)) = dims else {
        return cfg.radius_fallback;
    };
    let half = ((max.x - min.x).max(max.y - min.y) * 0.5 + cfg.radius_padding)
        .clamp(cfg.radius_min, cfg.radius_max);
    if half.is_finite() { half } else { cfg.radius_fallback }
}

/// Deterministic ring around `center` starting behind the player (-Y), de-duplicated by
/// `cfg.dedupe_eps`. Radii and point count come from the manifest.
pub fn candidate_ring(center: Vec3, cfg: &ClearanceThresholds) -> Vec<Vec3> {
    let mut out = Vec::new();
    let step = std::f32::consts::TAU / cfg.ring_count as f32;
    for &r in &cfg.ring_radii {
        for i in 0..cfg.ring_count {
            let angle = -std::f32::consts::FRAC_PI_2 + step * i as f32;
            let p = Vec3::make(center.x + angle.cos() * r, center.y + angle.sin() * r, center.z);
            if !out.iter().any(|q: &Vec3| q.dist(p) < cfg.dedupe_eps) {
                out.push(p);
            }
        }
    }
    out
}

/// `evaluate_clearance`: collision stream → safe coord → ground normal/slope
/// → model dimensions → capsule shapetest → result → LOS.
pub fn evaluate_clearance(
    probe: &mut dyn ClearanceProbe,
    pet: (u64, u64),
    pet_pos: Vec3,
    model: u64,
    target: Vec3,
    cfg: &ClearanceThresholds,
    logs: &mut Vec<String>,
) -> Verdict {
    if !probe.has_collision_loaded(target) {
        logs.push(format!("k9: clearance: collision_loaded=0 at=({:.2},{:.2},{:.2})",
            target.x, target.y, target.z));
        return Verdict::Reject("collision_not_loaded", None);
    }
    logs.push(format!("k9: clearance: collision_loaded=1 at=({:.2},{:.2},{:.2})",
        target.x, target.y, target.z));

    let Some(safe) = probe.get_safe_coord_for_ped(target, cfg.safe_coord_flags) else {
        return Verdict::Reject("safe_coord_failed", None);
    };
    let probe_at = Vec3::make(safe.x, safe.y, safe.z + cfg.probe_height);
    let Some((gz, normal)) = probe.get_ground_z_and_normal(probe_at) else {
        return Verdict::Reject("ground_probe_failed", None);
    };
    let slope = slope_deg(normal);
    logs.push(format!(
        "k9: clearance: slope={:.2} gz={:.2} normal=({:.2},{:.2},{:.2})",
        slope, gz, normal.x, normal.y, normal.z
    ));
    if slope > cfg.max_slope_deg {
        return Verdict::Reject("slope_exceeded", None);
    }
    if (safe.z - gz).abs() > cfg.max_ground_delta {
        return Verdict::Reject("ground_mismatch", None);
    }

    let dims = probe.get_model_dimensions(model);
    match dims {
        Some((min, max)) => logs.push(format!(
            "k9: clearance: dims model={} min=({:.2},{:.2},{:.2}) max=({:.2},{:.2},{:.2})",
            model, min.x, min.y, min.z, max.x, max.y, max.z
        )),
        None => logs.push(format!("k9: clearance: dims unavailable -> R={:.2}", cfg.radius_fallback)),
    }
    let radius = capsule_radius(dims, cfg);
    let lift = Vec3::make(0.0, 0.0, cfg.capsule_lift);
    let a = pet_pos.add(lift);
    let b = safe.add(lift);
    let handle = probe.start_shape_test_capsule(a, b, radius, cfg.shape_flags, pet, 0);
    logs.push(format!(
        "k9: clearance: capsule handle={} r={:.2} from=({:.2},{:.2},{:.2}) to=({:.2},{:.2},{:.2})",
        handle, radius, a.x, a.y, a.z, b.x, b.y, b.z
    ));
    let result = if handle > 0 {
        probe.get_shape_test_result(handle)
    } else {
        None
    };
    let Some(hit) = result else {
        return Verdict::Reject("shapetest_failed", None);
    };
    logs.push(format!(
        "k9: clearance: result hit={} end=({:.2},{:.2},{:.2}) n=({:.2},{:.2},{:.2}) ent=({}, {})",
        hit.hit as i32, hit.end_coord.x, hit.end_coord.y, hit.end_coord.z,
        hit.normal.x, hit.normal.y, hit.normal.z, hit.entity.0, hit.entity.1
    ));
    if hit.hit && hit.end_coord.dist(a) < a.dist(b) - cfg.gap {
        return Verdict::Reject("capsule_blocked", Some(hit));
    }
    if !probe.has_entity_clear_los(pet, safe.add(Vec3::make(0.0, 0.0, cfg.los_lift))) {
        let los_handle = probe.start_expensive_los(a, b, cfg.shape_flags, pet, 0);
        logs.push(format!("k9: clearance: los handle={} flags={}", los_handle, cfg.shape_flags));
        let los_hit = if los_handle > 0 { probe.get_shape_test_result(los_handle) } else { None };
        match los_hit {
            Some(h) => logs.push(format!(
                "k9: clearance: los result hit={} end=({:.2},{:.2},{:.2}) ent=({}, {})",
                h.hit as i32, h.end_coord.x, h.end_coord.y, h.end_coord.z, h.entity.0, h.entity.1
            )),
            None => logs.push("k9: clearance: los result unavailable".to_string()),
        }
        if los_hit.is_some_and(|h| h.hit) || los_handle <= 0 {
            // Distinguish the capsule blocker from the LOS probe hit; only attach a real LOS hit.
            return Verdict::Reject("los_blocked", los_hit.filter(|h| h.hit).or(Some(hit)));
        }
    }
    Verdict::Accept(Accept { pos: safe, ground_z: gz, normal, radius })
}

/// Tangential detour point around a capsule hit, choosing the tangent closer to the player.
pub fn detour_tangent_point(
    hit: &ShapeHit,
    toward_player: Vec3,
    radius: f32,
    margin: f32,
) -> Vec3 {
    let n = hit.normal.horizontal().normalize();
    let tangent = Vec3::make(-n.y, n.x, 0.0);
    let dir = toward_player.horizontal().normalize();
    let chosen = if tangent.dot(dir) >= tangent.scale(-1.0).dot(dir) {
        tangent
    } else {
        tangent.scale(-1.0)
    };
    hit.end_coord.add(chosen.scale(radius + margin))
}

/// Detour candidate with `GET_APPROX_FLOOR_FOR_POINT` Z correction.
pub fn detour_from_hit(
    probe: &mut dyn ClearanceProbe,
    pet_pos: Vec3,
    hit: &ShapeHit,
    player_pos: Vec3,
    radius: f32,
    cfg: &ClearanceThresholds,
) -> Vec3 {
    let mut p = detour_tangent_point(hit, player_pos.sub(pet_pos), radius, cfg.detour_margin);
    if let Some(floor) = probe.get_approx_floor(Vec3::make(p.x, p.y, p.z + cfg.probe_height)) {
        p.z = floor;
    }
    p
}

/// Outcome of the far-teleport clearance sequence; `Hold` never calls `set_coords_no_offset`.
#[derive(Clone, Debug, PartialEq)]
pub enum FarTeleportDecision {
    Teleported(Accept),
    Hold(&'static str),
}

/// Far-follow landing sequence: capability + interior gate first,
/// then candidate ring with `evaluate_clearance` before any coordinate write.
pub fn tick_far_teleport<S: CapabilityState + ?Sized>(
    probe: &mut dyn ClearanceProbe,
    state: &S,
    species: &str,
    player: (u64, u64),
    pet: (u64, u64),
    model: u64,
    player_interior: i32,
    pet_interior: i32,
    cfg: &ClearanceThresholds,
    logs: &mut Vec<String>,
) -> FarTeleportDecision {
    // Any non-zero interior id (including player and pet sharing the same interior) requires the
    // capability gate; species with can_enter_interior=false must never receive an interior landing.
    if (pet_interior != 0 || player_interior != 0) && !check_interior(state, species, logs) {
        logs.push("k9: clearance: far_teleport candidates=0 accepted=-1 reason=no_interior".into());
        return FarTeleportDecision::Hold("no_interior");
    }
    let player_pos = probe.coords(player);
    let pet_pos = probe.coords(pet);
    let primary = probe.offset_from(player, Vec3::make(0.0, cfg.follow_offset_y, 0.0));
    let mut candidates = vec![primary];
    candidates.extend(candidate_ring(player_pos, cfg));
    let mut last = "no_candidates";
    for (idx, target) in candidates.iter().enumerate() {
        match evaluate_clearance(probe, pet, pet_pos, model, *target, cfg, logs) {
            Verdict::Accept(a) => {
                logs.push(format!(
                    "k9: clearance: far_teleport candidates={} accepted={} reason=accepted",
                    candidates.len(), idx
                ));
                probe.set_coords_no_offset(pet, a.pos);
                probe.place_entity_on_ground(pet);
                probe.set_ped_collision_avoidance_radius(pet, a.radius);
                logs.push(format!("k9: clearance: placed_on_ground e=({}, {})", pet.0, pet.1));
                logs.push(format!("k9: clearance: avoidance_radius={:.2}", a.radius));
                return FarTeleportDecision::Teleported(a);
            }
            Verdict::Reject(reason, _) => last = reason,
        }
    }
    logs.push(format!(
        "k9: clearance: far_teleport candidates={} accepted=-1 reason={}",
        candidates.len(), last
    ));
    FarTeleportDecision::Hold(last)
}

/// Outcome of the stuck-follow clearance sequence.
#[derive(Clone, Debug, PartialEq)]
pub enum StuckDecision {
    Detour(Vec3),
    Reposition(Accept),
    Refollow,
    EnterLost(&'static str),
}

/// Stuck recovery: capsule probe before any detour, ring candidate
/// evaluation on count 2, clearance-gated reposition on count 3, no blind teleport.
pub fn tick_follow_stuck<S: CapabilityState + ?Sized>(
    probe: &mut dyn ClearanceProbe,
    state: &S,
    species: &str,
    player: (u64, u64),
    pet: (u64, u64),
    model: u64,
    stuck_count: u32,
    player_interior: i32,
    pet_interior: i32,
    cfg: &ClearanceThresholds,
    logs: &mut Vec<String>,
) -> StuckDecision {
    if stuck_count >= 4 {
        logs.push("k9: clearance: stuck#4 detour=(0.00,0.00,0.00) hit_ent=(0, 0) reason=lost".into());
        return StuckDecision::EnterLost("stuck_clearance");
    }
    if (pet_interior != 0 || player_interior != 0) && !check_interior(state, species, logs) {
        return StuckDecision::EnterLost("stuck_clearance");
    }
    let player_pos = probe.coords(player);
    let pet_pos = probe.coords(pet);
    let candidate = match stuck_count {
        1 => {
            let lift = Vec3::make(0.0, 0.0, cfg.capsule_lift);
            let a = pet_pos.add(lift);
            let b = player_pos.add(lift);
            let handle = probe.start_shape_test_capsule(a, b, cfg.radius_fallback, cfg.shape_flags, pet, 0);
            logs.push(format!(
                "k9: clearance: capsule handle={} r={:.2} from=({:.2},{:.2},{:.2}) to=({:.2},{:.2},{:.2})",
                handle, cfg.radius_fallback, a.x, a.y, a.z, b.x, b.y, b.z
            ));
            let hit = if handle > 0 { probe.get_shape_test_result(handle) } else { None };
            if let Some(h) = hit {
                logs.push(format!(
                    "k9: clearance: result hit={} end=({:.2},{:.2},{:.2}) n=({:.2},{:.2},{:.2}) ent=({}, {})",
                    h.hit as i32, h.end_coord.x, h.end_coord.y, h.end_coord.z,
                    h.normal.x, h.normal.y, h.normal.z, h.entity.0, h.entity.1
                ));
                if h.hit && h.end_coord.dist(a) < a.dist(b) - cfg.gap {
                    let point = detour_from_hit(probe, pet_pos, &h, player_pos, cfg.radius_fallback, cfg);
                    let verdict = evaluate_clearance(probe, pet, pet_pos, model, point, cfg, logs);
                    let ent = h.entity;
                    logs.push(format!(
                        "k9: clearance: stuck#1 detour=({:.2},{:.2},{:.2}) hit_ent=({}, {}) reason={}",
                        point.x, point.y, point.z, ent.0, ent.1, verdict.reason()
                    ));
                    return match verdict {
                        Verdict::Accept(_) => StuckDecision::Detour(point),
                        Verdict::Reject(reason, _) => {
                            logs.push(format!("k9: clearance: stuck#1 refollow reason={reason}"));
                            StuckDecision::Refollow
                        }
                    };
                }
            }
            logs.push("k9: clearance: stuck#1 refollow reason=capsule_clear".into());
            return StuckDecision::Refollow;
        }
        2 => {
            let ring = candidate_ring(player_pos, cfg);
            let mut found = None;
            for (idx, target) in ring.iter().enumerate() {
                if let Verdict::Accept(_) = evaluate_clearance(probe, pet, pet_pos, model, *target, cfg, logs) {
                    found = Some((idx, *target));
                    break;
                }
            }
            match found {
                Some((idx, p)) => {
                    logs.push(format!(
                        "k9: clearance: stuck#2 detour=({:.2},{:.2},{:.2}) hit_ent=(0, 0) reason=ring#{}",
                        p.x, p.y, p.z, idx
                    ));
                    return StuckDecision::Detour(p);
                }
                None => {
                    logs.push("k9: clearance: stuck#2 refollow reason=ring_rejected".into());
                    return StuckDecision::Refollow;
                }
            }
        }
        _ => probe.offset_from(player, Vec3::make(0.0, cfg.stuck_offset_y, 0.0)),
    };
    match evaluate_clearance(probe, pet, pet_pos, model, candidate, cfg, logs) {
        Verdict::Accept(a) => {
            logs.push(format!(
                "k9: clearance: stuck#3 detour=({:.2},{:.2},{:.2}) hit_ent=(0, 0) reason=accepted",
                a.pos.x, a.pos.y, a.pos.z
            ));
            probe.set_coords_no_offset(pet, a.pos);
            probe.place_entity_on_ground(pet);
            probe.set_ped_collision_avoidance_radius(pet, a.radius);
            logs.push(format!("k9: clearance: placed_on_ground e=({}, {})", pet.0, pet.1));
            logs.push(format!("k9: clearance: avoidance_radius={:.2}", a.radius));
            StuckDecision::Reposition(a)
        }
        Verdict::Reject(reason, hit) => {
            let ent = hit.map(|h| h.entity).unwrap_or((0, 0));
            logs.push(format!(
                "k9: clearance: stuck#3 detour=({:.2},{:.2},{:.2}) hit_ent=({}, {}) reason={}",
                candidate.x, candidate.y, candidate.z, ent.0, ent.1, reason
            ));
            StuckDecision::EnterLost("stuck_clearance")
        }
    }
}

/// Clearance-aware placement gate for a final drop (bag detach, dismount, exit vehicle).
/// Checks `EnterInterior` capability before probing; a denied species never gets a landing.
pub fn finalize_landing<S: CapabilityState + ?Sized>(
    probe: &mut dyn ClearanceProbe,
    state: &S,
    species: &str,
    target_interior: i32,
    pet: (u64, u64),
    pet_pos: Vec3,
    model: u64,
    target: Vec3,
    cfg: &ClearanceThresholds,
    logs: &mut Vec<String>,
) -> bool {
    if target_interior != 0 && !check_interior(state, species, logs) {
        logs.push("k9: clearance: landing rejected reason=no_interior".into());
        return false;
    }
    match evaluate_clearance(probe, pet, pet_pos, model, target, cfg, logs) {
        Verdict::Accept(a) => {
            probe.set_coords_no_offset(pet, a.pos);
            probe.place_entity_on_ground(pet);
            probe.set_ped_collision_avoidance_radius(pet, a.radius);
            logs.push(format!("k9: clearance: placed_on_ground e=({}, {})", pet.0, pet.1));
            logs.push(format!("k9: clearance: avoidance_radius={:.2}", a.radius));
            true
        }
        Verdict::Reject(reason, _) => {
            logs.push(format!("k9: clearance: landing rejected reason={reason}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::{Action, CapabilityTable};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Call {
        CollisionLoaded,
        SafeCoord,
        GroundNormal,
        ApproxFloor,
        Los,
        ExpensiveLos,
        Dims,
        Capsule,
        Result,
        SetCoords,
        PlaceOnGround,
        AvoidanceRadius,
        OffsetFrom,
        Coords,
    }

    struct FakeProbe {
        calls: Vec<Call>,
        loaded: bool,
        safe: Option<Vec3>,
        ground: Option<(f32, Vec3)>,
        floor: Option<f32>,
        los: bool,
        dims: Option<(Vec3, Vec3)>,
        capsule_handle: i32,
        expensive_handle: i32,
        hit: Option<ShapeHit>,
        los_hit: Option<ShapeHit>,
        hit_once: bool,
        offset: Vec3,
        coords_player: Vec3,
        coords_pet: Vec3,
        reject_until: usize,
        eval_count: usize,
    }

    impl FakeProbe {
        fn clear() -> Self {
            Self {
                calls: Vec::new(),
                loaded: true,
                safe: Some(Vec3::make(0.0, -2.5, 0.1)),
                ground: Some((0.1, Vec3::make(0.0, 0.0, 1.0))),
                floor: Some(0.2),
                los: true,
                dims: None,
                capsule_handle: 7,
                expensive_handle: 7,
                hit: Some(ShapeHit { hit: false, ..ShapeHit::default() }),
                los_hit: None,
                hit_once: false,
                offset: Vec3::make(0.0, -2.5, 0.1),
                coords_player: Vec3::make(0.0, 0.0, 0.0),
                coords_pet: Vec3::make(0.0, -3.0, 0.0),
                reject_until: 0,
                eval_count: 0,
            }
        }

        fn index(&self, c: Call) -> Option<usize> {
            self.calls.iter().position(|x| *x == c)
        }
    }

    impl ClearanceProbe for FakeProbe {
        fn has_collision_loaded(&mut self, _: Vec3) -> bool {
            self.calls.push(Call::CollisionLoaded);
            self.loaded
        }
        fn get_safe_coord_for_ped(&mut self, at: Vec3, _: i32) -> Option<Vec3> {
            self.calls.push(Call::SafeCoord);
            _ = at;
            if self.eval_count < self.reject_until {
                self.eval_count += 1;
                return None;
            }
            self.eval_count += 1;
            self.safe
        }
        fn get_ground_z_and_normal(&mut self, _: Vec3) -> Option<(f32, Vec3)> {
            self.calls.push(Call::GroundNormal);
            self.ground
        }
        fn get_approx_floor(&mut self, _: Vec3) -> Option<f32> {
            self.calls.push(Call::ApproxFloor);
            self.floor
        }
        fn has_entity_clear_los(&mut self, _: (u64, u64), _: Vec3) -> bool {
            self.calls.push(Call::Los);
            self.los
        }
        fn get_model_dimensions(&mut self, _: u64) -> Option<(Vec3, Vec3)> {
            self.calls.push(Call::Dims);
            self.dims
        }
        fn start_shape_test_capsule(&mut self, _: Vec3, _: Vec3, _: f32, _: i32, _: (u64, u64), _: i32) -> i32 {
            self.calls.push(Call::Capsule);
            self.capsule_handle
        }
        fn get_shape_test_result(&mut self, handle: i32) -> Option<ShapeHit> {
            self.calls.push(Call::Result);
            if self.los_hit.is_some() && handle == self.expensive_handle {
                return self.los_hit;
            }
            let hit = self.hit;
            if self.hit_once {
                self.hit_once = false;
                self.hit = Some(ShapeHit { hit: false, ..ShapeHit::default() });
            }
            hit
        }
        fn start_expensive_los(&mut self, _: Vec3, _: Vec3, _: i32, _: (u64, u64), _: i32) -> i32 {
            self.calls.push(Call::ExpensiveLos);
            self.expensive_handle
        }
        fn set_coords_no_offset(&mut self, _: (u64, u64), _: Vec3) {
            self.calls.push(Call::SetCoords);
        }
        fn place_entity_on_ground(&mut self, _: (u64, u64)) {
            self.calls.push(Call::PlaceOnGround);
        }
        fn set_ped_collision_avoidance_radius(&mut self, _: (u64, u64), _: f32) {
            self.calls.push(Call::AvoidanceRadius);
        }
        fn offset_from(&mut self, _: (u64, u64), _: Vec3) -> Vec3 {
            self.calls.push(Call::OffsetFrom);
            self.offset
        }
        fn coords(&mut self, e: (u64, u64)) -> Vec3 {
            self.calls.push(Call::Coords);
            if e.0 == 1 { self.coords_player } else { self.coords_pet }
        }
    }

    fn caps() -> CapabilityTable {
        CapabilityTable::embedded()
    }

    #[test]
    fn embedded_manifest_loads_design_defaults() {
        let c = ClearanceThresholds::embedded();
        assert_eq!(c.max_slope_deg, 45.0);
        assert_eq!(c.max_ground_delta, 1.5);
        assert_eq!(c.radius_fallback, 0.35);
        assert_eq!(c.gap, 0.15);
        assert_eq!(c.shape_flags, 15);
        assert_eq!(c.ring_radii, [2.5, 3.5, 5.0]);
        assert_eq!(c.ring_count, 8);
        assert_eq!(c.follow_offset_y, -2.5);
        assert!(c.log_line().contains("flags=15"));
    }

    #[test]
    fn manifest_rejects_bad_schema_and_bad_values() {
        assert_eq!(ClearanceThresholds::load(r#"{"schema_version":2}"#), None);
        let mut bad = EMBEDDED_CLEARANCE_JSON.replace("\"max_slope_deg\": 45", "\"max_slope_deg\": 120");
        assert_eq!(ClearanceThresholds::load(&bad), None);
        bad = EMBEDDED_CLEARANCE_JSON.replace("\"ring_count\": 8", "\"ring_count\": 0");
        assert_eq!(ClearanceThresholds::load(&bad), None);
        bad = EMBEDDED_CLEARANCE_JSON.replace("\"ring_radii_cm\": [250, 350, 500]", "\"ring_radii_cm\": [250]");
        assert_eq!(ClearanceThresholds::load(&bad), None);
    }

    #[test]
    fn slope_deg_handles_horizontal_45_vertical_and_degenerate() {
        assert!((slope_deg(Vec3::make(0.0, 0.0, 1.0)) - 0.0).abs() < 1e-4);
        assert!((slope_deg(Vec3::make(0.0, 1.0, 1.0)) - 45.0).abs() < 1e-3);
        assert!((slope_deg(Vec3::make(1.0, 0.0, 0.0)) - 90.0).abs() < 1e-3);
        assert_eq!(slope_deg(Vec3::default()), 90.0);
    }

    #[test]
    fn capsule_radius_uses_model_dims_and_clamps() {
        let c = ClearanceThresholds::embedded();
        assert_eq!(capsule_radius(None, &c), 0.35);
        let dims = Some((Vec3::make(-0.35, -0.45, 0.0), Vec3::make(0.35, 0.45, 1.0)));
        assert!((capsule_radius(dims, &c) - 0.55).abs() < 1e-4);
        let wide = Some((Vec3::make(-0.4, -0.6, 0.0), Vec3::make(0.4, 0.6, 1.0)));
        assert_eq!(capsule_radius(wide, &c), c.radius_max);
        let big = Some((Vec3::make(-2.0, -2.0, 0.0), Vec3::make(2.0, 2.0, 1.0)));
        assert_eq!(capsule_radius(big, &c), c.radius_max);
        let tiny = Some((Vec3::make(0.0, 0.0, 0.0), Vec3::make(0.01, 0.01, 0.1)));
        assert_eq!(capsule_radius(tiny, &c), c.radius_min);
    }

    #[test]
    fn candidate_ring_is_ordered_and_deduplicated() {
        let c = ClearanceThresholds::embedded();
        let ring = candidate_ring(Vec3::make(10.0, 20.0, 1.0), &c);
        assert_eq!(ring.len(), 24);
        assert_eq!(ring[0], Vec3::make(10.0, 17.5, 1.0));
        assert!(((ring[8].sub(Vec3::make(10.0, 20.0, 1.0))).len() - 3.5).abs() < 1e-3);
        assert!(((ring[16].sub(Vec3::make(10.0, 20.0, 1.0))).len() - 5.0).abs() < 1e-3);
        for a in 0..ring.len() {
            for b in (a + 1)..ring.len() {
                assert!(ring[a].dist(ring[b]) >= c.dedupe_eps);
            }
        }
    }

    #[test]
    fn detour_tangent_picks_side_closer_to_player() {
        let hit = ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, 0.0, 0.0),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (1, 2),
        };
        let p1 = detour_tangent_point(&hit, Vec3::make(1.0, 2.0, 0.0), 0.35, 0.35);
        let p2 = detour_tangent_point(&hit, Vec3::make(-1.0, 2.0, 0.0), 0.35, 0.35);
        assert!((p1.x - 0.7).abs() < 1e-4);
        assert!((p2.x + 0.7).abs() < 1e-4);
    }

    #[test]
    fn detour_from_hit_corrects_z_with_approx_floor() {
        let mut p = FakeProbe::clear();
        p.floor = Some(2.25);
        let hit = ShapeHit { hit: true, normal: Vec3::make(0.0, 1.0, 0.0), ..ShapeHit::default() };
        let c = ClearanceThresholds::embedded();
        let out = detour_from_hit(&mut p, Vec3::make(0.0, -1.0, 0.0), &hit,
            Vec3::make(0.0, 2.0, 0.0), c.radius_fallback, &c);
        assert_eq!(out.z, 2.25);
        assert_eq!(p.calls, vec![Call::ApproxFloor]);
    }

    #[test]
    fn capability_log_exact_design_lines() {
        let caps = caps();
        let denied = capability::allow(&caps, "bird", Action::EnterInterior);
        assert_eq!(capability_log(&denied, "bird", Action::EnterInterior),
            "capability: denied species=bird action=enter_interior reason=no_interior");
        let bed = capability::allow(&caps, "bird", Action::Ride("TruckBed"));
        assert_eq!(capability_log(&bed, "bird", Action::Ride("TruckBed")),
            "capability: allowed species=bird action=ride zone=TruckBed");
        let cabin = capability::allow(&caps, "bird", Action::Ride("Cabin"));
        assert_eq!(capability_log(&cabin, "bird", Action::Ride("Cabin")),
            "capability: denied species=bird action=ride reason=ride_not_allowed");
        let horse = capability::allow(&caps, "horse", Action::Attack);
        assert_eq!(capability_log(&horse, "horse", Action::Attack),
            "capability: denied species=horse action=attack reason=no_attack");
    }

    #[test]
    fn check_interior_and_ride_are_data_driven() {
        let caps = caps();
        let mut logs = Vec::new();
        assert!(!check_interior(&caps, "bird", &mut logs));
        assert!(check_ride(&caps, "bird", "TruckBed", &mut logs));
        assert!(!check_ride(&caps, "bird", "Cabin", &mut logs));
        assert!(!check_ride(&caps, "horse", "TruckBed", &mut logs));
        assert!(check_ride(&caps, "cat", "Cabin", &mut logs));
        assert!(check_ride(&caps, "dog", "TruckBed", &mut logs));
        assert!(logs.iter().any(|l| l == "capability: allowed species=bird action=ride zone=TruckBed"));
        assert!(logs.iter().any(|l| l == "capability: denied species=bird action=enter_interior reason=no_interior"));
    }

    #[test]
    fn evaluate_clearance_accepts_and_logs_all_criteria() {
        let mut p = FakeProbe::clear();
        p.dims = Some((Vec3::make(-0.35, -0.45, 0.0), Vec3::make(0.35, 0.45, 1.0)));
        let c = ClearanceThresholds::embedded();
        let mut logs = Vec::new();
        let v = evaluate_clearance(&mut p, (1, 2), Vec3::make(0.0, -3.0, 0.0), 99,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs);
        let a = v.accepted().expect("accept");
        assert!((a.radius - 0.55).abs() < 1e-4);
        assert_eq!(p.calls, vec![
            Call::CollisionLoaded, Call::SafeCoord, Call::GroundNormal, Call::Dims,
            Call::Capsule, Call::Result, Call::Los,
        ]);
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: dims model=99")));
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: collision_loaded=1")));
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: capsule handle=7")));
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: result hit=0")));
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: slope=0.00")));
    }

    #[test]
    fn evaluate_clearance_rejects_collision_not_loaded() {
        let mut p = FakeProbe::clear();
        p.loaded = false;
        let c = ClearanceThresholds::embedded();
        let mut logs = Vec::new();
        let v = evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs);
        assert_eq!(v, Verdict::Reject("collision_not_loaded", None));
        assert_eq!(p.calls, vec![Call::CollisionLoaded]);
    }

    #[test]
    fn evaluate_clearance_rejects_safe_coord_failed() {
        let mut p = FakeProbe::clear();
        p.safe = None;
        let c = ClearanceThresholds::embedded();
        let mut logs = Vec::new();
        let v = evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs);
        assert_eq!(v, Verdict::Reject("safe_coord_failed", None));
        assert_eq!(p.calls, vec![Call::CollisionLoaded, Call::SafeCoord]);
    }

    #[test]
    fn evaluate_clearance_rejects_ground_probe_failed_and_slope_and_mismatch() {
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.ground = None;
        let mut logs = Vec::new();
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs),
            Verdict::Reject("ground_probe_failed", None)
        );
        p = FakeProbe::clear();
        p.ground = Some((0.1, Vec3::make(0.0, 1.0, 0.2)));
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs),
            Verdict::Reject("slope_exceeded", None)
        );
        p = FakeProbe::clear();
        p.ground = Some((9.0, Vec3::make(0.0, 0.0, 1.0)));
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs),
            Verdict::Reject("ground_mismatch", None)
        );
    }

    #[test]
    fn evaluate_clearance_rejects_shapetest_failed_and_capsule_blocked_and_los() {
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.capsule_handle = 0;
        let mut logs = Vec::new();
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::default(), 0, Vec3::default(), &c, &mut logs),
            Verdict::Reject("shapetest_failed", None)
        );
        p = FakeProbe::clear();
        let blocker = ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.8, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (7, 8),
        };
        p.hit = Some(blocker);
        p.los = false;
        let v = evaluate_clearance(&mut p, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs);
        assert_eq!(v, Verdict::Reject("capsule_blocked", Some(blocker)));
        assert_eq!(p.index(Call::Los), None, "capsule takes priority over LOS");

        p = FakeProbe::clear();
        p.hit = Some(ShapeHit { hit: true, end_coord: Vec3::make(0.0, -2.48, 0.25), ..ShapeHit::default() });
        p.los = false;
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
                Vec3::make(0.0, -2.5, 0.1), &c, &mut logs),
            Verdict::Reject("los_blocked", p.hit)
        );
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: los handle=7 flags=15")));
    }

    #[test]
    fn expensive_los_confirmation_can_override_failed_fast_los() {
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.los = false;
        let mut logs = Vec::new();
        assert!(evaluate_clearance(&mut p, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs).accepted().is_some());
        assert_eq!(p.calls.last(), Some(&Call::Result));
        assert!(p.calls.contains(&Call::ExpensiveLos));
    }

    #[test]
    fn far_teleport_call_order_writes_coords_only_after_clearance() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        let d = tick_far_teleport(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 0, 0, &c, &mut logs);
        assert!(matches!(d, FarTeleportDecision::Teleported(_)));
        let i = |call| p.index(call).expect("call present");
        assert!(i(Call::CollisionLoaded) < i(Call::SafeCoord));
        assert!(i(Call::SafeCoord) < i(Call::GroundNormal));
        assert!(i(Call::GroundNormal) < i(Call::Dims));
        assert!(i(Call::Dims) < i(Call::Capsule));
        assert!(i(Call::Capsule) < i(Call::Result));
        assert!(i(Call::Result) < i(Call::Los));
        assert!(i(Call::Los) < i(Call::SetCoords));
        assert!(i(Call::SetCoords) < i(Call::PlaceOnGround));
        assert!(i(Call::PlaceOnGround) < i(Call::AvoidanceRadius));
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: far_teleport candidates=")));
        assert!(logs.iter().any(|l| l == "k9: clearance: placed_on_ground e=(3, 4)"));
    }

    #[test]
    fn far_teleport_blocked_capsule_never_writes_coords() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.hit = Some(ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.9, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (7, 8),
        });
        // Ring candidates are far from the blocking wall segment; only safe coord stays fixed.
        p.safe = Some(Vec3::make(0.0, -2.5, 0.1));
        p.offset = Vec3::make(0.0, -2.5, 0.1);
        let mut logs = Vec::new();
        let d = tick_far_teleport(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 0, 0, &c, &mut logs);
        assert!(matches!(d, FarTeleportDecision::Hold(_)));
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l.contains("accepted=-1")));
    }

    #[test]
    fn far_teleport_tries_ring_until_first_accept() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.reject_until = 2;
        // Reject first two evaluations, accept on the third candidate.
        let mut logs = Vec::new();
        let d = tick_far_teleport(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 0, 0, &c, &mut logs);
        assert!(matches!(d, FarTeleportDecision::Teleported(_)));
        assert!(logs.iter().any(|l| l == "k9: clearance: far_teleport candidates=25 accepted=2 reason=accepted"));
    }

    #[test]
    fn far_teleport_interior_denied_for_bird_with_no_native_calls() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        let d = tick_far_teleport(&mut p, &caps, "bird", (1, 2), (3, 4), 99, 10, -1, &c, &mut logs);
        assert_eq!(d, FarTeleportDecision::Hold("no_interior"));
        assert!(p.calls.is_empty());
        assert!(logs.iter().any(|l| l == "capability: denied species=bird action=enter_interior reason=no_interior"));
    }

    #[test]
    fn stuck_count_1_detours_from_hit_after_capsule_and_floor() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.hit_once = true;
        p.hit = Some(ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.8, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (7, 8),
        });
        let mut logs = Vec::new();
        let d = tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 1, 0, 0, &c, &mut logs);
        assert!(matches!(d, StuckDecision::Detour(_)));
        let i = |call| p.index(call).expect("call present");
        assert!(i(Call::Capsule) < i(Call::Result));
        assert!(i(Call::Result) < i(Call::ApproxFloor));
        assert!(i(Call::ApproxFloor) < i(Call::CollisionLoaded));
        assert!(i(Call::CollisionLoaded) < i(Call::Los));
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: stuck#1 detour=") && l.contains("hit_ent=(7, 8) reason=accepted")));
    }

    #[test]
    fn stuck_count_1_blocked_detour_rejects_without_blind_move() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.hit_once = true;
        p.hit = Some(ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.8, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (7, 8),
        });
        p.los = false;
        p.expensive_handle = 0;
        let mut logs = Vec::new();
        let d = tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 1, 0, 0, &c, &mut logs);
        assert_eq!(d, StuckDecision::Refollow);
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l.contains("reason=los_blocked")));
    }

    #[test]
    fn stuck_count_2_uses_clearance_ring_candidate() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        let d = tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 2, 0, 0, &c, &mut logs);
        assert!(matches!(d, StuckDecision::Detour(_)));
        assert!(p.index(Call::CollisionLoaded).is_some());
        assert!(p.index(Call::Capsule).is_some());
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: stuck#2 detour=")));
    }

    #[test]
    fn stuck_count_2_all_rejected_never_blind_walks() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        p.loaded = false;
        let mut logs = Vec::new();
        assert_eq!(
            tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 2, 0, 0, &c, &mut logs),
            StuckDecision::Refollow
        );
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l.contains("reason=ring_rejected")));
    }

    #[test]
    fn stuck_count_3_reposition_or_lost_and_4_always_lost() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        assert!(matches!(
            tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 3, 0, 0, &c, &mut logs),
            StuckDecision::Reposition(_)
        ));
        assert!(p.index(Call::SetCoords).is_some());
        assert!(p.index(Call::PlaceOnGround).is_some());
        assert!(p.index(Call::AvoidanceRadius).is_some());

        p = FakeProbe::clear();
        p.loaded = false;
        assert_eq!(
            tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 3, 0, 0, &c, &mut logs),
            StuckDecision::EnterLost("stuck_clearance")
        );
        assert_eq!(p.index(Call::SetCoords), None);

        p = FakeProbe::clear();
        assert_eq!(
            tick_follow_stuck(&mut p, &caps, "dog", (1, 2), (3, 4), 99, 4, 0, 0, &c, &mut logs),
            StuckDecision::EnterLost("stuck_clearance")
        );
        assert!(p.calls.is_empty());
    }

    #[test]
    fn finalize_landing_gates_drop_position() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        assert!(finalize_landing(&mut p, &caps, "dog", 0, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs));
        assert_eq!(p.index(Call::SetCoords), Some(7));
        p = FakeProbe::clear();
        p.loaded = false;
        assert!(!finalize_landing(&mut p, &caps, "dog", 0, (1, 2), Vec3::default(), 0,
            Vec3::default(), &c, &mut logs));
        assert_eq!(p.index(Call::SetCoords), None);
        assert!(logs.iter().any(|l| l == "k9: clearance: landing rejected reason=collision_not_loaded"));
    }

    #[test]
    fn far_teleport_denies_bird_when_player_and_pet_share_nonzero_interior() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        let d = tick_far_teleport(&mut p, &caps, "bird", (1, 2), (3, 4), 99, 10, 10, &c, &mut logs);
        assert_eq!(d, FarTeleportDecision::Hold("no_interior"));
        assert!(p.calls.is_empty());
        assert!(logs.iter().any(|l| l == "capability: denied species=bird action=enter_interior reason=no_interior"));
    }

    #[test]
    fn stuck_follow_denies_bird_when_player_and_pet_share_nonzero_interior() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        let d = tick_follow_stuck(&mut p, &caps, "bird", (1, 2), (3, 4), 99, 2, 10, 10, &c, &mut logs);
        assert_eq!(d, StuckDecision::EnterLost("stuck_clearance"));
        assert!(p.calls.is_empty());
        assert!(logs.iter().any(|l| l == "capability: denied species=bird action=enter_interior reason=no_interior"));
    }

    #[test]
    fn finalize_landing_denies_bird_inside_nonzero_interior() {
        let caps = caps();
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let mut logs = Vec::new();
        assert!(!finalize_landing(&mut p, &caps, "bird", 10, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs));
        assert!(p.calls.is_empty());
        assert!(logs.iter().any(|l| l == "capability: denied species=bird action=enter_interior reason=no_interior"));
        assert!(logs.iter().any(|l| l == "k9: clearance: landing rejected reason=no_interior"));
        assert!(finalize_landing(&mut p, &caps, "dog", 10, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
            Vec3::make(0.0, -2.5, 0.1), &c, &mut logs));
    }

    #[test]
    fn los_rejection_attaches_distinct_los_hit_not_capsule_hit() {
        let c = ClearanceThresholds::embedded();
        let mut p = FakeProbe::clear();
        let capsule = ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.49, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (7, 8),
        };
        let los = ShapeHit {
            hit: true,
            end_coord: Vec3::make(0.0, -2.1, 0.25),
            normal: Vec3::make(0.0, 1.0, 0.0),
            entity: (31, 32),
        };
        p.capsule_handle = 7;
        p.expensive_handle = 8;
        p.hit = Some(capsule);
        p.los_hit = Some(los);
        p.los = false;
        let mut logs = Vec::new();
        assert_eq!(
            evaluate_clearance(&mut p, (1, 2), Vec3::make(0.0, -3.0, 0.0), 0,
                Vec3::make(0.0, -2.5, 0.1), &c, &mut logs),
            Verdict::Reject("los_blocked", Some(los))
        );
        assert!(logs.iter().any(|l| l.starts_with("k9: clearance: los result hit=1")
            && l.contains("ent=(31, 32)")));
    }
}
