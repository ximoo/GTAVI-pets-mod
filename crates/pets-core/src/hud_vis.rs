//! When the HUD is shown, faded or hidden (`cp_hud_vis.h` / `hud_vis.cpp`).
//!
//! The game's own HUD (health, stamina and the minimap) cannot be read: no native says whether it
//! is up. So this follows the same triggers the player sees it react to:
//!   shown:  the show-HUD key (V), the player's health or stamina going down, aiming, combat, and
//!           the pet fighting, sniffing or hurt
//!   faded:  none of those for `K_QUIET_MS`
//!   hidden: loading screen, screen faded out, or the gameplay camera off for `K_CAMERA_OFF_MS`
//! The pause menu and map stop the script tick altogether; the overlay hides by itself then.

use crate::input::VK_V;
use crate::log;
use crate::menu::Mode;

/// Native reads ten times a second.
pub const K_READ_MS: u64 = 100;
/// Shown this long after the last trigger.
pub const K_QUIET_MS: u64 = 10_000;
/// The gameplay camera off this long = a cutscene, not a blink.
pub const K_CAMERA_OFF_MS: u64 = 500;

/// `IS_GAMEPLAY_CAM_RENDERING`.
pub const K_GAMEPLAY_CAM_RENDERING: u64 = 0xB7CB_1BED_799F_158E;
/// `IS_AIM_CAM_ACTIVE`.
pub const K_AIM_CAM_ACTIVE: u64 = 0x46F6_1F88_9670_BA90;
/// `_GET_PED_STAMINA`.
pub const K_PED_STAMINA: u64 = 0x76C5_574A_88A5_E358;

/// What the visibility tick reads and calls into: the clock, the `V` key edge, native queries,
/// pet state and `overlay_set_visibility`.
pub trait Host {
    /// `GetTickCount64`.
    fn now_ms(&mut self) -> u64 {
        0
    }
    /// `input_take(vk)` (only the show-HUD key is read here).
    fn take_key(&mut self, vk: i32) -> bool {
        let _ = vk;
        false
    }
    /// A query native with no arguments: 1 / 0, or -1 when the game does not have it or it faulted.
    fn ask(&mut self, native_id: u64) -> i32 {
        let _ = native_id;
        -1
    }
    /// `natives::in_game`: no loading screen, not faded out.
    fn in_game(&mut self) -> bool {
        true
    }
    /// `natives::player_ped().valid()`.
    fn player_valid(&mut self) -> bool {
        false
    }
    /// `natives::get_entity_health(player)`.
    fn player_health(&mut self) -> i32 {
        0
    }
    /// `stamina(player)`: the player's stamina, or a negative number when it cannot be read.
    fn player_stamina(&mut self) -> f32 {
        -1.0
    }
    /// `natives::is_ped_in_combat(player, Entity{})`.
    fn ped_in_combat(&mut self) -> bool {
        false
    }
    /// `pet_state().mode`.
    fn pet_mode(&mut self) -> Mode {
        Mode::Dismissed
    }
    /// `pet_sniff_info(...)`: true while the pet is looking for or has found drugs.
    fn pet_sniffing(&mut self) -> bool {
        false
    }
    /// `pet_hurt()`.
    fn pet_hurt(&mut self) -> bool {
        false
    }
    /// F7 feedback trigger: a companion play/trick/scene reaction is currently visible.
    fn companion_play_active(&mut self) -> bool {
        false
    }
    /// `overlay_set_visibility(v)`: 0 shown, 1 faded, 2 hidden.
    fn set_visibility(&mut self, v: i32) {
        let _ = v;
    }
}

/// The function statics of `hud_visibility_tick`.
#[derive(Clone, Debug)]
pub struct HudVis {
    pub read_at: u64,
    pub active_at: u64,
    pub camera_off_since: u64,
    pub last_health: i32,
    pub last_stamina: f32,
    pub hidden: bool,
    pub shown_as: i32,
    /// The trigger that brought the HUD back (for the log).
    pub why: &'static str,
}

impl Default for HudVis {
    fn default() -> Self {
        Self {
            read_at: 0,
            active_at: 0,
            camera_off_since: 0,
            last_health: -1,
            last_stamina: -1.0,
            hidden: false,
            shown_as: -1,
            why: "start",
        }
    }
}

impl HudVis {
    pub fn new() -> Self {
        Self::default()
    }
}

fn active(now: u64, active_at: &mut u64, why: &mut &'static str, reason: &'static str) {
    if now.saturating_sub(*active_at) > 1000 {
        *why = reason; // name the trigger that brought it back, not every repeat
    }
    *active_at = now;
}

/// `hud_visibility_tick`: decides shown / faded / hidden for the HUD and passes it to
/// `overlay_set_visibility`.
pub fn hud_visibility_tick(vis: &mut HudVis, host: &mut dyn Host) {
    let now = host.now_ms();
    if vis.active_at == 0 {
        vis.active_at = now; // shown when the game starts
    }
    if host.take_key(VK_V) {
        active(now, &mut vis.active_at, &mut vis.why, "V");
    }

    if now.saturating_sub(vis.read_at) >= K_READ_MS {
        vis.read_at = now;
        let player_valid = host.player_valid();
        let camera = host.ask(K_GAMEPLAY_CAM_RENDERING);
        if camera != 0 {
            vis.camera_off_since = 0;
        } else if vis.camera_off_since == 0 {
            vis.camera_off_since = now;
        }
        let loading = !host.in_game(); // loading screen, or not faded in
        let cutscene =
            vis.camera_off_since != 0 && now.saturating_sub(vis.camera_off_since) >= K_CAMERA_OFF_MS;
        let hide = loading || cutscene;
        if hide && !vis.hidden {
            vis.why = if loading {
                "loading or faded out"
            } else {
                "gameplay camera off"
            };
        }
        if !hide && vis.hidden {
            active(now, &mut vis.active_at, &mut vis.why, "back in play");
        }
        vis.hidden = hide;

        if player_valid && !vis.hidden {
            let health = host.player_health();
            if vis.last_health >= 0 && health < vis.last_health {
                active(now, &mut vis.active_at, &mut vis.why, "player health down");
            }
            vis.last_health = health;
            let st = host.player_stamina();
            if st >= 0.0 && vis.last_stamina >= 0.0 && st < vis.last_stamina - 0.5 {
                active(now, &mut vis.active_at, &mut vis.why, "player stamina down");
            }
            vis.last_stamina = st;
            if host.ask(K_AIM_CAM_ACTIVE) == 1 {
                active(now, &mut vis.active_at, &mut vis.why, "aiming");
            }
            if host.ped_in_combat() {
                active(now, &mut vis.active_at, &mut vis.why, "combat");
            }
            let mode = host.pet_mode();
            if mode == Mode::Attacking {
                active(now, &mut vis.active_at, &mut vis.why, "pet fighting");
            }
            if host.pet_sniffing() {
                active(now, &mut vis.active_at, &mut vis.why, "pet sniffing");
            }
            if host.pet_hurt() {
                active(now, &mut vis.active_at, &mut vis.why, "pet hurt");
            }
            if host.companion_play_active() {
                active(now, &mut vis.active_at, &mut vis.why, "companion play");
            }
        }
    }

    let v = if vis.hidden {
        2
    } else if now.saturating_sub(vis.active_at) < K_QUIET_MS {
        0
    } else {
        1
    };
    if v != vis.shown_as {
        const NAMES: [&str; 3] = ["shown", "faded", "hidden"];
        log(&format!(
            "hud: {} ({})",
            NAMES[v as usize],
            if v == 1 { "quiet for 10 s" } else { vis.why }
        ));
        vis.shown_as = v;
    }
    host.set_visibility(v);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        now: u64,
        v_presses: usize,
        take_key_probes: Vec<i32>,
        ask_calls: Vec<u64>,
        camera: i32,
        aim: i32,
        in_game: bool,
        player_valid: bool,
        health: i32,
        stamina: f32,
        combat: bool,
        mode: Mode,
        sniffing: bool,
        hurt: bool,
        vis: Vec<i32>,
        health_reads: usize,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                now: 1000,
                v_presses: 0,
                take_key_probes: Vec::new(),
                ask_calls: Vec::new(),
                camera: 1,
                aim: 0,
                in_game: true,
                player_valid: true,
                health: 200,
                stamina: 1.0,
                combat: false,
                mode: Mode::Dismissed,
                sniffing: false,
                hurt: false,
                vis: Vec::new(),
                health_reads: 0,
            }
        }
    }

    impl Host for Fake {
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn take_key(&mut self, vk: i32) -> bool {
            self.take_key_probes.push(vk);
            if vk == VK_V && self.v_presses > 0 {
                self.v_presses -= 1;
                true
            } else {
                false
            }
        }
        fn ask(&mut self, native_id: u64) -> i32 {
            self.ask_calls.push(native_id);
            match native_id {
                K_GAMEPLAY_CAM_RENDERING => self.camera,
                K_AIM_CAM_ACTIVE => self.aim,
                _ => -1,
            }
        }
        fn in_game(&mut self) -> bool {
            self.in_game
        }
        fn player_valid(&mut self) -> bool {
            self.player_valid
        }
        fn player_health(&mut self) -> i32 {
            self.health_reads += 1;
            self.health
        }
        fn player_stamina(&mut self) -> f32 {
            self.stamina
        }
        fn ped_in_combat(&mut self) -> bool {
            self.combat
        }
        fn pet_mode(&mut self) -> Mode {
            self.mode
        }
        fn pet_sniffing(&mut self) -> bool {
            self.sniffing
        }
        fn pet_hurt(&mut self) -> bool {
            self.hurt
        }
        fn set_visibility(&mut self, v: i32) {
            self.vis.push(v);
        }
    }

    fn tick(vis: &mut HudVis, f: &mut Fake, now: u64) -> i32 {
        f.now = now;
        hud_visibility_tick(vis, f);
        *f.vis.last().unwrap()
    }

    /// Runs a fresh session until the HUD has faded (quiet past `K_QUIET_MS`).
    fn faded() -> (HudVis, Fake) {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        assert_eq!(tick(&mut vis, &mut f, 1000), 0);
        assert_eq!(tick(&mut vis, &mut f, 1001 + K_QUIET_MS), 1);
        assert_eq!(vis.shown_as, 1);
        (vis, f)
    }

    #[test]
    fn shown_at_start_then_fades_after_ten_quiet_seconds() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        assert_eq!(vis.shown_as, -1);
        assert_eq!(tick(&mut vis, &mut f, 1000), 0);
        assert_eq!(vis.shown_as, 0);
        assert_eq!(vis.why, "start");
        assert_eq!(vis.active_at, 1000);

        // Just under ten seconds later: still shown.
        assert_eq!(tick(&mut vis, &mut f, 1000 + K_QUIET_MS - 1), 0);
        assert_eq!(vis.shown_as, 0);

        // At exactly ten seconds: faded.
        assert_eq!(tick(&mut vis, &mut f, 1000 + K_QUIET_MS), 1);
        assert_eq!(vis.shown_as, 1);
        assert_eq!(vis.why, "start", "no trigger named the fade");
        assert_eq!(f.vis, vec![0, 0, 1]);
    }

    #[test]
    fn v_key_brings_the_hud_back() {
        let (mut vis, mut f) = faded();
        f.v_presses = 1;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "V");
        assert_eq!(vis.active_at, 12_000);
        assert!(f.take_key_probes.contains(&VK_V));
        assert_eq!(f.take_key_probes.iter().filter(|&&k| k == VK_V).count(), 3);

        // The edge is consumed: the next tick keeps it shown without naming V again.
        assert_eq!(tick(&mut vis, &mut f, 12_100), 0);
        assert_eq!(vis.why, "V");
        assert_eq!(vis.active_at, 12_000);

        // Ten seconds after V: faded again.
        assert_eq!(tick(&mut vis, &mut f, 22_000), 1);
    }

    #[test]
    fn loading_hides_and_returns_to_play() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        f.in_game = false;
        assert_eq!(tick(&mut vis, &mut f, 1000), 2);
        assert!(vis.hidden);
        assert_eq!(vis.why, "loading or faded out");
        assert_eq!(vis.shown_as, 2);

        // Still loading: stays hidden, the reason is not overwritten.
        assert_eq!(tick(&mut vis, &mut f, 1500), 2);
        assert_eq!(vis.why, "loading or faded out");

        // Back in play after more than a second: the HUD comes back at once.
        f.in_game = true;
        assert_eq!(tick(&mut vis, &mut f, 3000), 0);
        assert!(!vis.hidden);
        assert_eq!(vis.why, "back in play");
        assert_eq!(vis.active_at, 3000);
        assert_eq!(f.vis, vec![2, 2, 0]);

        // A short blink (hidden < 1 s) does not rename the trigger.
        let mut vis2 = HudVis::new();
        let mut f2 = Fake::default();
        f2.in_game = false;
        assert_eq!(tick(&mut vis2, &mut f2, 1000), 2);
        f2.in_game = true;
        assert_eq!(tick(&mut vis2, &mut f2, 1100), 0);
        assert_eq!(vis2.why, "loading or faded out");
    }

    #[test]
    fn camera_off_must_last_500ms_and_a_blink_resets_it() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        f.camera = 0;
        assert_eq!(tick(&mut vis, &mut f, 1000), 0);
        assert_eq!(vis.camera_off_since, 1000);
        assert_eq!(tick(&mut vis, &mut f, 1100), 0);
        assert_eq!(tick(&mut vis, &mut f, 1400), 0);
        assert_eq!(tick(&mut vis, &mut f, 1499), 0);
        assert_eq!(tick(&mut vis, &mut f, 1500), 2);
        assert!(vis.hidden);
        assert_eq!(vis.why, "gameplay camera off");

        // Camera back on after more than a second: the HUD returns at once and names the trigger.
        f.camera = 1;
        assert_eq!(tick(&mut vis, &mut f, 2500), 0);
        assert!(!vis.hidden);
        assert_eq!(vis.why, "back in play");

        // A camera blink shorter than 500 ms never hides it.
        let mut vis2 = HudVis::new();
        let mut f2 = Fake::default();
        f2.camera = 0;
        assert_eq!(tick(&mut vis2, &mut f2, 1000), 0);
        assert_eq!(tick(&mut vis2, &mut f2, 1200), 0);
        f2.camera = 1;
        assert_eq!(tick(&mut vis2, &mut f2, 1300), 0);
        assert_eq!(vis2.camera_off_since, 0);
        f2.camera = 0;
        assert_eq!(tick(&mut vis2, &mut f2, 1400), 0);
        assert_eq!(tick(&mut vis2, &mut f2, 1500), 0, "clock restarted at 1400");
        assert_eq!(tick(&mut vis2, &mut f2, 1900), 2);
        assert!(f2.vis.contains(&2));
    }

    #[test]
    fn missing_native_counts_as_camera_on() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        f.camera = -1;
        for t in [1000, 1100, 1200, 2000, 5000] {
            assert_eq!(tick(&mut vis, &mut f, t), 0);
        }
        assert!(!vis.hidden);
        assert_eq!(vis.camera_off_since, 0);
    }

    #[test]
    fn player_health_stamina_aim_and_combat_bring_it_back() {
        // Health down.
        let (mut vis, mut f) = faded();
        f.health = 150;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "player health down");

        // Health up or the same does not trigger.
        let (mut vis, mut f) = faded();
        f.health = 200;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 1);
        assert_eq!(vis.why, "start");

        // Stamina must drop by more than 0.5.
        let (mut vis, mut f) = faded();
        f.stamina = 0.5;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 1, "drop of exactly 0.5 is not enough");
        let (mut vis, mut f) = faded();
        f.stamina = 0.49;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "player stamina down");

        // Unreadable stamina (negative) is ignored.
        let (mut vis, mut f) = faded();
        f.stamina = -1.0;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 1);

        // Aiming.
        let (mut vis, mut f) = faded();
        f.aim = 1;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "aiming");

        // Combat.
        let (mut vis, mut f) = faded();
        f.combat = true;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "combat");

        // The first trigger in a read names the return; later ones in the same read do not.
        let (mut vis, mut f) = faded();
        f.health = 100;
        f.combat = true;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "player health down");
    }

    #[test]
    fn pet_triggers_fighting_sniffing_and_hurt() {
        let (mut vis, mut f) = faded();
        f.mode = Mode::Attacking;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "pet fighting");

        let (mut vis, mut f) = faded();
        f.mode = Mode::Following;
        f.sniffing = true;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "pet sniffing");

        let (mut vis, mut f) = faded();
        f.hurt = true;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 0);
        assert_eq!(vis.why, "pet hurt");

        // Other modes are not a trigger.
        let (mut vis, mut f) = faded();
        f.mode = Mode::Roaming;
        assert_eq!(tick(&mut vis, &mut f, 12_000), 1);
    }

    #[test]
    fn hidden_skips_player_and_pet_reads() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        f.in_game = false;
        assert_eq!(tick(&mut vis, &mut f, 1000), 2);
        assert_eq!(f.health_reads, 0);

        // Health drops and the pet attacks while hidden: still hidden, reads skipped.
        f.health = 50;
        f.mode = Mode::Attacking;
        f.hurt = true;
        assert_eq!(tick(&mut vis, &mut f, 1200), 2);
        assert_eq!(f.health_reads, 0);
        assert_eq!(vis.last_health, -1);
        assert_eq!(vis.why, "loading or faded out");

        // Back in play: health is read once, and the drop is not retroactive (first reading).
        f.in_game = true;
        f.health = 200;
        assert_eq!(tick(&mut vis, &mut f, 1400), 0);
        assert_eq!(f.health_reads, 1);
        assert_eq!(vis.last_health, 200);

        // An invalid player skips the per-player triggers altogether.
        f.player_valid = false;
        assert_eq!(tick(&mut vis, &mut f, 1500), 0);
        assert_eq!(f.health_reads, 1);
    }

    #[test]
    fn native_reads_are_throttled_to_100ms() {
        let mut vis = HudVis::new();
        let mut f = Fake::default();
        assert_eq!(tick(&mut vis, &mut f, 1000), 0);
        assert_eq!(
            f.ask_calls,
            vec![K_GAMEPLAY_CAM_RENDERING, K_AIM_CAM_ACTIVE]
        );
        assert_eq!(f.health_reads, 1);

        // Inside the 100 ms window: no native reads, no health read.
        assert_eq!(tick(&mut vis, &mut f, 1050), 0);
        assert_eq!(tick(&mut vis, &mut f, 1099), 0);
        assert_eq!(f.ask_calls.len(), 2);
        assert_eq!(f.health_reads, 1);

        // At 100 ms since the last read: reads again.
        assert_eq!(tick(&mut vis, &mut f, 1100), 0);
        assert_eq!(
            f.ask_calls,
            vec![
                K_GAMEPLAY_CAM_RENDERING,
                K_AIM_CAM_ACTIVE,
                K_GAMEPLAY_CAM_RENDERING,
                K_AIM_CAM_ACTIVE
            ]
        );
        assert_eq!(f.health_reads, 2);
        assert_eq!(vis.read_at, 1100);
    }

    #[test]
    fn companion_play_reaction_keeps_hud_visible() {
        struct PlayFake {
            now: u64,
            play: bool,
            vis: Vec<i32>,
        }
        impl Host for PlayFake {
            fn now_ms(&mut self) -> u64 { self.now }
            fn player_valid(&mut self) -> bool { true }
            fn companion_play_active(&mut self) -> bool { self.play }
            fn set_visibility(&mut self, v: i32) { self.vis.push(v); }
        }
        let mut vis = HudVis::new();
        let mut f = PlayFake { now: 1000, play: false, vis: Vec::new() };
        hud_visibility_tick(&mut vis, &mut f);
        assert_eq!(vis.why, "start");
        assert_eq!(f.vis.last().copied(), Some(0));

        // Quiet period passes; a play reaction brings the HUD back.
        f.now = 1000 + K_QUIET_MS + K_READ_MS;
        f.play = true;
        hud_visibility_tick(&mut vis, &mut f);
        assert_eq!(vis.why, "companion play");
        assert_eq!(vis.active_at, f.now);
        assert_eq!(f.vis.last().copied(), Some(0));
    }
}
