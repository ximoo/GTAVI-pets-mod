//! Pet (K9) map marker: an orange dot on the game's map and minimap while a companion is out,
//! through ViceHook's `mapMarker*` exports (`vicehook main.h`): `mapMarkerAdd`, `mapMarkerMove`,
//! `mapMarkerRemove` (0.10.0+) and `mapMarkerColour` (newer than 0.16.0).
//!
//! The pet state machine stays free of ViceHook: [`PetBlip`] is a small state machine driven by
//! every script tick with the pet's position (or `None` when it should not be shown) and a
//! [`PetBlipOps`] implementation the host supplies. The style is the companion dot
//! ([`VH_MARKER_FRIENDLY`]), recoloured orange with [`VH_MARKER_COLOUR_ORANGE`]; the objective dot
//! is retried when the game refuses the first style.

use crate::pet::{Mode, Vector3};

/// `BLIP_STYLE_FRIENDLY`: a small dot, the kind the friendly companions use on the map.
pub const VH_MARKER_FRIENDLY: u32 = 0xFAAB_68A9;
/// `BLIP_STYLE_OBJECTIVE`: a dot; the fallback style when the game refuses the friendly one.
pub const VH_MARKER_OBJECTIVE: u32 = 0x1857_A152;
/// `mapMarkerColour` modifier for orange (`main.h` 0.27.0).
pub const VH_MARKER_COLOUR_ORANGE: u32 = 0x5496_DDC0;

/// The pet marker's style.
pub const PET_BLIP_STYLE: u32 = VH_MARKER_FRIENDLY;
/// Style retried when `mapMarkerAdd` refuses [`PET_BLIP_STYLE`].
pub const PET_BLIP_FALLBACK_STYLE: u32 = VH_MARKER_OBJECTIVE;
/// The marker's colour modifier: orange, to tell the pet from the leads' dots.
pub const PET_BLIP_COLOUR: u32 = VH_MARKER_COLOUR_ORANGE;
/// How often the marker may be moved to follow the pet (ms).
pub const K_BLIP_UPDATE_MS: u64 = 250;
/// Consecutive refused marker creations before the route gives up for the session.
pub const K_BLIP_MAX_ADD_FAILURES: u32 = 8;

/// Whether the pet should carry a map marker: a live ped (not stowed, dismissed, spawning or dead)
/// and the map blip switch on.
pub fn should_show(mode: Mode, ped_valid: bool, blip_enabled: bool) -> bool {
    blip_enabled
        && ped_valid
        && !matches!(mode, Mode::Dismissed | Mode::Dead | Mode::Spawning)
}

/// A position fit to put on the map: finite and not the all-zero placeholder.
pub fn pos_valid(p: Vector3) -> bool {
    p.x.is_finite()
        && p.y.is_finite()
        && p.z.is_finite()
        && !(p.x == 0.0 && p.y == 0.0 && p.z == 0.0)
}

/// The ViceHook `mapMarker*` calls and the log, so [`PetBlip`] can be tested without the game.
pub trait PetBlipOps {
    /// `mapMarkerAdd`/`mapMarkerMove`/`mapMarkerRemove` are exported (ViceHook 0.10.0+).
    fn available(&mut self) -> bool;
    fn add(&mut self, pos: Vector3, style: u32) -> i32;
    fn move_marker(&mut self, id: i32, pos: Vector3) -> bool;
    fn remove(&mut self, id: i32) -> bool;
    /// `mapMarkerColour` is exported (ViceHook newer than 0.16.0).
    fn colour_available(&mut self) -> bool;
    fn colour(&mut self, id: i32, colour: u32) -> bool;
    fn log(&mut self, line: &str);
}

/// The script thread's side of the pet marker: keeps the one marker id ViceHook gave us and moves
/// it to the pet at most every [`K_BLIP_UPDATE_MS`]. Repeating `update` with a pet never adds a
/// second marker; `None` (stowed, dismissed, switch off, unload) removes it.
#[derive(Clone, Debug, Default)]
pub struct PetBlip {
    id: i32,
    style: u32,
    pos: Option<Vector3>,
    last_move_ms: u64,
    off: bool,
    add_failures: u32,
    last_try_ms: Option<u64>,
    logged_unavailable: bool,
    logged_colour: bool,
    logged_refused: bool,
    logged_move_lost: bool,
}

impl PetBlip {
    /// The marker id ViceHook returned, or 0 when no marker is up.
    pub fn id(&self) -> i32 {
        self.id
    }

    /// Whether a marker is up.
    pub fn shown(&self) -> bool {
        self.id != 0
    }

    /// The style the live marker was made with (0 when none).
    pub fn style(&self) -> u32 {
        self.style
    }

    /// Removes the marker, if one is up. Safe to call every tick and twice.
    pub fn clear(&mut self, ops: &mut dyn PetBlipOps) {
        let id = self.id;
        self.reset_local();
        if id != 0 {
            ops.remove(id);
            ops.log(&format!("pet blip: marker {id} removed"));
        }
    }

    /// Reset local marker bookkeeping without calling any native. Used during plugin shutdown
    /// (outside the script tick thread, where `invoke_native` is unavailable).
    pub fn reset_local(&mut self) {
        self.id = 0;
        self.style = 0;
        self.pos = None;
        self.last_move_ms = 0;
        self.last_try_ms = None;
    }

    fn apply_colour(&mut self, ops: &mut dyn PetBlipOps, id: i32) {
        if !ops.colour_available() {
            if !self.logged_colour {
                self.logged_colour = true;
                ops.log(
                    "pet blip: ViceHook has no mapMarkerColour (newer than 0.16.0): pet marker keeps its dot colour",
                );
            }
            return;
        }
        if !ops.colour(id, PET_BLIP_COLOUR) && !self.logged_colour {
            self.logged_colour = true;
            ops.log("pet blip: mapMarkerColour refused: pet marker keeps its dot colour");
        }
    }

    /// One script tick: shows the marker at `target` (moving it in step with the pet) or removes
    /// it when `target` is `None`.
    pub fn update(&mut self, ops: &mut dyn PetBlipOps, now_ms: u64, target: Option<Vector3>) {
        let Some(pos) = target.filter(|p| pos_valid(*p)) else {
            self.clear(ops);
            return;
        };
        if self.off {
            return;
        }
        if !ops.available() {
            self.clear(ops);
            if !self.logged_unavailable {
                self.logged_unavailable = true;
                ops.log(
                    "pet blip: ViceHook has no mapMarkerAdd/mapMarkerRemove (0.10.0 or newer needed): pet marker off",
                );
            }
            self.off = true;
            return;
        }
        if self.id == 0 {
            if let Some(t) = self.last_try_ms {
                if now_ms.saturating_sub(t) < K_BLIP_UPDATE_MS {
                    return;
                }
            }
            self.last_try_ms = Some(now_ms);
            let mut style = PET_BLIP_STYLE;
            let mut id = ops.add(pos, style);
            if id == 0 && style != PET_BLIP_FALLBACK_STYLE {
                style = PET_BLIP_FALLBACK_STYLE;
                id = ops.add(pos, style);
            }
            if id == 0 {
                self.add_failures += 1;
                if self.add_failures >= K_BLIP_MAX_ADD_FAILURES {
                    if !self.logged_refused {
                        self.logged_refused = true;
                        ops.log(
                            "pet blip: ViceHook mapMarkerAdd returned 0, pet marker off for this session",
                        );
                    }
                    self.off = true;
                }
                return;
            }
            self.add_failures = 0;
            self.id = id;
            self.style = style;
            self.pos = Some(pos);
            self.last_move_ms = now_ms;
            ops.log(&format!(
                "pet blip: marker {id} added (style=0x{style:08X}) at ({:.1}, {:.1}, {:.1})",
                pos.x, pos.y, pos.z
            ));
            self.apply_colour(ops, id);
            return;
        }
        if now_ms.saturating_sub(self.last_move_ms) < K_BLIP_UPDATE_MS {
            return;
        }
        if self.pos == Some(pos) {
            return;
        }
        self.last_move_ms = now_ms;
        if ops.move_marker(self.id, pos) {
            self.pos = Some(pos);
            return;
        }
        // The game no longer knows the marker (a plugin reload drops every marker): forget it and
        // make a new one on the next tick.
        let lost = self.id;
        self.id = 0;
        self.style = 0;
        self.pos = None;
        self.last_try_ms = None;
        if !self.logged_move_lost {
            self.logged_move_lost = true;
            ops.log(&format!("pet blip: marker {lost} move refused, adding it again"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeOps {
        available: bool,
        colour_available: bool,
        fail_adds: bool,
        fail_moves: bool,
        refuse_styles: Vec<u32>,
        next_id: i32,
        live: HashMap<i32, (Vector3, u32)>,
        added: Vec<(i32, Vector3, u32)>,
        removed: Vec<i32>,
        moved: Vec<(i32, Vector3)>,
        coloured: Vec<(i32, u32)>,
        logs: Vec<String>,
    }

    impl PetBlipOps for FakeOps {
        fn available(&mut self) -> bool {
            self.available
        }
        fn add(&mut self, pos: Vector3, style: u32) -> i32 {
            if !self.available || self.fail_adds || self.refuse_styles.contains(&style) {
                return 0;
            }
            if self.next_id == 0 {
                self.next_id = 100;
            }
            let id = self.next_id;
            self.next_id += 1;
            self.live.insert(id, (pos, style));
            self.added.push((id, pos, style));
            id
        }
        fn move_marker(&mut self, id: i32, pos: Vector3) -> bool {
            if self.fail_moves {
                self.live.remove(&id);
                return false;
            }
            if let Some(e) = self.live.get_mut(&id) {
                e.0 = pos;
                self.moved.push((id, pos));
                true
            } else {
                false
            }
        }
        fn remove(&mut self, id: i32) -> bool {
            self.removed.push(id);
            self.live.remove(&id).is_some()
        }
        fn colour_available(&mut self) -> bool {
            self.colour_available
        }
        fn colour(&mut self, id: i32, colour: u32) -> bool {
            if !self.colour_available || !self.live.contains_key(&id) {
                return false;
            }
            self.coloured.push((id, colour));
            true
        }
        fn log(&mut self, line: &str) {
            self.logs.push(line.to_string());
        }
    }

    impl FakeOps {
        fn ready() -> Self {
            Self { available: true, colour_available: true, ..Default::default() }
        }
    }

    fn p(x: f32, y: f32, z: f32) -> Vector3 {
        Vector3::make(x, y, z)
    }

    #[test]
    fn marker_is_created_orange_and_follows_the_pet_on_the_interval() {
        let mut ops = FakeOps::ready();
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        assert!(blip.shown());
        assert_eq!(blip.id(), 100);
        assert_eq!(blip.style(), PET_BLIP_STYLE);
        assert_eq!(ops.added, vec![(100, p(1.0, 2.0, 3.0), PET_BLIP_STYLE)]);
        assert_eq!(ops.coloured, vec![(100, PET_BLIP_COLOUR)]);
        assert_eq!(PET_BLIP_COLOUR, 0x5496_DDC0, "orange");
        assert!(ops.logs[0].contains("marker 100 added"));

        // Inside the interval the marker stays put even when the pet moved.
        blip.update(&mut ops, 100, Some(p(2.0, 2.0, 3.0)));
        assert!(ops.moved.is_empty());
        // Once the interval passed it is moved to the pet, same id, no new marker.
        blip.update(&mut ops, 250, Some(p(2.0, 2.0, 3.0)));
        assert_eq!(ops.moved, vec![(100, p(2.0, 2.0, 3.0))]);
        assert_eq!(ops.added.len(), 1);
        // Standing still: no move call.
        blip.update(&mut ops, 700, Some(p(2.0, 2.0, 3.0)));
        assert_eq!(ops.moved.len(), 1);
        // Moving again after the interval: the same marker follows.
        blip.update(&mut ops, 800, Some(p(5.0, 6.0, 7.0)));
        assert_eq!(ops.moved.last(), Some(&(100, p(5.0, 6.0, 7.0))));
        assert_eq!(ops.added.len(), 1);
        assert_eq!(ops.removed.len(), 0);
    }

    #[test]
    fn marker_is_removed_when_hidden_and_rebuilt_without_leaking() {
        let mut ops = FakeOps::ready();
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 1.0, 1.0)));
        assert_eq!(ops.live.len(), 1);

        // Stowed / dismissed / switch off: the marker goes away.
        blip.update(&mut ops, 100, None);
        assert!(!blip.shown());
        assert_eq!(blip.id(), 0);
        assert_eq!(ops.removed, vec![100]);
        assert!(ops.live.is_empty());
        assert!(ops.logs.last().unwrap().contains("marker 100 removed"));

        // Hidden again: no extra calls, no extra log.
        let logs = ops.logs.len();
        blip.update(&mut ops, 200, None);
        blip.clear(&mut ops);
        assert_eq!(ops.removed.len(), 1);
        assert_eq!(ops.logs.len(), logs);

        // Shown again: one new marker, and repeated ticks reuse its id.
        blip.update(&mut ops, 300, Some(p(1.0, 1.0, 1.0)));
        for t in 400..1200 {
            blip.update(&mut ops, t, Some(p(1.0, 1.0, 1.0)));
        }
        assert_eq!(ops.added.len(), 2);
        assert_eq!(blip.id(), 101);
        assert_eq!(ops.live.len(), 1, "one marker at a time");
        assert_eq!(ops.coloured.last(), Some(&(101, PET_BLIP_COLOUR)));

        // clear() twice removes only the live marker once.
        blip.clear(&mut ops);
        blip.clear(&mut ops);
        assert_eq!(ops.removed, vec![100, 101]);
    }

    #[test]
    fn reset_local_forgets_the_marker_without_calling_any_ops() {
        let mut ops = FakeOps::ready();
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        assert_eq!(blip.id(), 100);
        let ops_logs = ops.logs.len();
        blip.reset_local();
        assert!(!blip.shown());
        assert_eq!(blip.style(), 0);
        assert_eq!(blip.pos, None);
        assert_eq!(ops.removed.len(), 0, "no REMOVE_BLIP during shutdown");
        assert_eq!(ops.logs.len(), ops_logs);
    }

    #[test]
    fn should_show_gates_on_a_summoned_pet_and_the_blip_switch() {
        assert!(should_show(Mode::Following, true, true));
        assert!(should_show(Mode::Staying, true, true));
        assert!(should_show(Mode::Attacking, true, true));
        assert!(should_show(Mode::Downed, true, true), "a downed pet is worth finding");
        assert!(!should_show(Mode::Dismissed, true, true), "stowed");
        assert!(!should_show(Mode::Dead, true, true));
        assert!(!should_show(Mode::Spawning, true, true));
        assert!(!should_show(Mode::Following, false, true), "no live ped");
        assert!(!should_show(Mode::Following, true, false), "map blip switch off");

        assert!(pos_valid(p(1.0, 2.0, 3.0)));
        assert!(!pos_valid(p(0.0, 0.0, 0.0)));
        assert!(!pos_valid(p(f32::NAN, 0.0, 0.0)));
        assert!(!pos_valid(p(1.0, f32::INFINITY, 0.0)));
    }

    #[test]
    fn missing_procs_or_colour_degrade_silently_with_one_log() {
        // No mapMarker* exports at all: one log line, no retries, no marker.
        let mut ops = FakeOps::default();
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        blip.update(&mut ops, 1000, Some(p(1.0, 2.0, 3.0)));
        assert!(ops.added.is_empty());
        assert!(!blip.shown());
        assert_eq!(ops.logs.len(), 1);
        assert!(ops.logs[0].contains("mapMarkerAdd"));
        assert!(blip.off);

        // add/move/remove present, mapMarkerColour missing: the dot is still made and moved, the
        // colour is skipped with one log line.
        let mut ops = FakeOps { available: true, colour_available: false, ..Default::default() };
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        assert_eq!(ops.added.len(), 1);
        assert!(ops.coloured.is_empty());
        blip.update(&mut ops, 300, Some(p(4.0, 2.0, 3.0)));
        assert_eq!(ops.moved, vec![(100, p(4.0, 2.0, 3.0))]);
        let colour_logs: Vec<&String> =
            ops.logs.iter().filter(|l| l.contains("mapMarkerColour")).collect();
        assert_eq!(colour_logs.len(), 1);
    }

    #[test]
    fn refused_style_falls_back_to_the_objective_dot_and_gives_up_when_all_are_refused() {
        // The friendly dot refused: the objective dot is tried and the marker is live.
        let mut ops = FakeOps { refuse_styles: vec![VH_MARKER_FRIENDLY], ..FakeOps::ready() };
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        assert!(blip.shown());
        assert_eq!(blip.style(), VH_MARKER_OBJECTIVE);
        assert_eq!(ops.added, vec![(100, p(1.0, 2.0, 3.0), VH_MARKER_OBJECTIVE)]);
        assert_eq!(ops.coloured, vec![(100, PET_BLIP_COLOUR)]);

        // Both styles refused: retries are throttled to the interval and give up after 8.
        let mut ops = FakeOps {
            refuse_styles: vec![VH_MARKER_FRIENDLY, VH_MARKER_OBJECTIVE],
            ..FakeOps::ready()
        };
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        blip.update(&mut ops, 10, Some(p(1.0, 2.0, 3.0)));
        assert_eq!(ops.added.len(), 0, "refused adds are not recorded");
        assert!(ops.logs.is_empty(), "no log before the give-up");
        for i in 1..K_BLIP_MAX_ADD_FAILURES {
            blip.update(&mut ops, i as u64 * K_BLIP_UPDATE_MS, Some(p(1.0, 2.0, 3.0)));
        }
        assert_eq!(blip.add_failures, K_BLIP_MAX_ADD_FAILURES);
        assert!(blip.off);
        assert_eq!(ops.logs.iter().filter(|l| l.contains("returned 0")).count(), 1);
        // Further updates do nothing at all.
        blip.update(&mut ops, 10_000, Some(p(1.0, 2.0, 3.0)));
        assert_eq!(ops.logs.iter().filter(|l| l.contains("returned 0")).count(), 1);
        assert!(!blip.shown());
    }

    #[test]
    fn a_refused_move_forgets_the_marker_and_adds_it_again() {
        let mut ops = FakeOps::ready();
        let mut blip = PetBlip::default();
        blip.update(&mut ops, 0, Some(p(1.0, 2.0, 3.0)));
        assert_eq!(blip.id(), 100);

        // The game dropped our marker (plugin reload): move says no.
        ops.fail_moves = true;
        blip.update(&mut ops, 300, Some(p(2.0, 2.0, 3.0)));
        assert!(!blip.shown(), "the lost id is forgotten");
        assert!(ops.live.is_empty());
        assert!(ops.logs.iter().any(|l| l.contains("move refused")));

        // Next tick makes a fresh marker and puts the orange colour on it again.
        ops.fail_moves = false;
        blip.update(&mut ops, 400, Some(p(2.0, 2.0, 3.0)));
        assert_eq!(blip.id(), 101);
        assert_eq!(ops.live.len(), 1);
        assert_eq!(ops.added.len(), 2);
        assert_eq!(ops.coloured.last(), Some(&(101, PET_BLIP_COLOUR)));
        // The move loss is logged once, not on every later loss.
        ops.fail_moves = true;
        blip.update(&mut ops, 700, Some(p(3.0, 3.0, 3.0)));
        ops.fail_moves = false;
        blip.update(&mut ops, 800, Some(p(3.0, 3.0, 3.0)));
        ops.fail_moves = true;
        blip.update(&mut ops, 1100, Some(p(4.0, 4.0, 4.0)));
        assert_eq!(ops.logs.iter().filter(|l| l.contains("move refused")).count(), 1);
    }
}
