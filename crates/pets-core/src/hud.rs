//! HUD state and timing (`cp_hud.h` / `hud_model.cpp`). No Win32 or GDI+ here: the script tick
//! fills a [`HudState`], the overlay thread folds it into a [`HudAnim`], and the painter draws
//! from that.

/// `cp::HudMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HudMode {
    #[default]
    Following,
    Staying,
    Coming,
    Roaming,
    Attacking,
    Vehicle,
    EnteringVehicle,
    Carried,
    Spawning,
}

/// `cp::HudStance`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HudStance {
    #[default]
    Defending,
    Passive,
    AttacksOff,
}

/// `cp::HudSniff`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HudSniff {
    #[default]
    None,
    Searching,
    Going,
    Found,
}

/// `cp::HudDir`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HudDir {
    #[default]
    Ahead,
    Behind,
    Left,
    Right,
}

/// `cp::ToastKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToastKind {
    #[default]
    Normal,
    Danger,
    Drugs,
}

/// `cp::HudState`: one snapshot from the script tick.
#[derive(Clone, Debug, PartialEq)]
pub struct HudState {
    /// false = no pet out: only messages are shown.
    pub present: bool,
    /// OverlayIcon value.
    pub species_icon: i32,
    pub mode: HudMode,
    pub stance: HudStance,
    pub lethal: bool,
    pub hurt: bool,
    /// 0..1.
    pub health: f32,
    pub sniff: HudSniff,
    pub sniff_m: f32,
    pub sniff_dir: HudDir,
    /// UTF-8, already translated. Caps labels come capitalised from i18n: never uppercase in code.
    pub name: String,
    pub mode_label: String,
    pub stance_label: String,
    pub tackle_label: String,
    pub hurt_label: String,
    pub sniff_label: String,
    pub drug: String,
    /// Secondary status line (bonding / downed / lost / waiting); empty when there is none.
    pub status_label: String,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            present: false,
            species_icon: 0,
            mode: HudMode::Following,
            stance: HudStance::Defending,
            lethal: false,
            hurt: false,
            health: 1.0,
            sniff: HudSniff::None,
            sniff_m: 0.0,
            sniff_dir: HudDir::Ahead,
            name: String::new(),
            mode_label: String::new(),
            stance_label: String::new(),
            tackle_label: String::new(),
            hurt_label: String::new(),
            sniff_label: String::new(),
            drug: String::new(),
            status_label: String::new(),
        }
    }
}

impl HudState {
    /// A fresh snapshot with the C++ defaults (`health = 1`, no pet present).
    pub fn new() -> Self {
        Self::default()
    }
}

/// F7 feedback hook: writes a translated companion status into the secondary status line
/// without adding fields to the frozen `HudState` layout. Urgent higher-priority status labels
/// are preserved unless `allow_override` is true. Returns true when the label changed.
pub fn hud_apply_companion_feedback(hud: &mut HudState, label: &str, allow_override: bool) -> bool {
    if !allow_override && !hud.status_label.is_empty() {
        return false;
    }
    if hud.status_label == label {
        return false;
    }
    hud.status_label = label.to_owned();
    true
}

/// `cp::kHudFlashMs`: a chip shows its word this long after it changed.
pub const K_HUD_FLASH_MS: u32 = 2200;
/// `cp::kHudHitMs`: the health bar stays this long after a hit.
pub const K_HUD_HIT_MS: u32 = 5000;
/// `cp::kHudBarFadeMs`: bar fade in or out.
pub const K_HUD_BAR_FADE_MS: u32 = 600;
/// `cp::kHudFadedOpacity`.
pub const K_HUD_FADED_OPACITY: f32 = 0.45;
/// `cp::kHudLeft`: the game's bars start at x=47.
pub const K_HUD_LEFT: f32 = 47.0;
/// `cp::kHudTop`: the game's bars end near y=142.
pub const K_HUD_TOP: f32 = 157.0;

/// `cp::HudAnim`: overlay-thread animation state.
#[derive(Clone, Debug, PartialEq)]
pub struct HudAnim {
    pub shown: HudState,
    /// Only one chip shows its word at a time: the one that changed last.
    pub mode_flash_until: u64,
    pub stance_flash_until: u64,
    pub tackle_flash_until: u64,
    pub hurt_flash_until: u64,
    pub hit_until: u64,
    pub bar_alpha: f32,
    pub last_health: f32,
    /// The first snapshot, and a pet that has just appeared, never flash.
    pub primed: bool,
}

impl Default for HudAnim {
    fn default() -> Self {
        Self {
            shown: HudState::new(),
            mode_flash_until: 0,
            stance_flash_until: 0,
            tackle_flash_until: 0,
            hurt_flash_until: 0,
            hit_until: 0,
            bar_alpha: 0.0,
            last_health: 1.0,
            primed: false,
        }
    }
}

enum Flash {
    Mode,
    Stance,
    Tackle,
    Hurt,
}

fn clean_health(v: f32, keep: f32) -> f32 {
    if v.is_nan() {
        return keep;
    }
    if v < 0.0 {
        0.0
    } else if v > 1.0 {
        1.0
    } else {
        v
    }
}

fn same_shown(a: &HudState, b: &HudState) -> bool {
    a.present == b.present
        && a.species_icon == b.species_icon
        && a.mode == b.mode
        && a.stance == b.stance
        && a.lethal == b.lethal
        && a.hurt == b.hurt
        && (a.health - b.health).abs() < 0.002
        && a.sniff == b.sniff
        && a.sniff_m.round() as i64 == b.sniff_m.round() as i64
        && a.sniff_dir == b.sniff_dir
        && a.name == b.name
        && a.mode_label == b.mode_label
        && a.stance_label == b.stance_label
        && a.tackle_label == b.tackle_label
        && a.hurt_label == b.hurt_label
        && a.sniff_label == b.sniff_label
        && a.drug == b.drug
        && a.status_label == b.status_label
}

fn flash_only(a: &mut HudAnim, which: Flash, until: u64) {
    a.mode_flash_until = 0;
    a.stance_flash_until = 0;
    a.tackle_flash_until = 0;
    a.hurt_flash_until = 0;
    match which {
        Flash::Mode => a.mode_flash_until = until,
        Flash::Stance => a.stance_flash_until = until,
        Flash::Tackle => a.tackle_flash_until = until,
        Flash::Hurt => a.hurt_flash_until = until,
    }
}

/// `cp::hud_anim_apply`: folds a new snapshot in. True if anything visible changed.
pub fn hud_anim_apply(a: &mut HudAnim, next_in: &HudState, now_ms: u64) -> bool {
    let mut next = next_in.clone();
    next.health = clean_health(next.health, if a.primed { a.shown.health } else { 1.0 });

    if !a.primed || !next.present || !a.shown.present {
        let changed = !a.primed || !same_shown(&a.shown, &next);
        a.shown = next.clone();
        a.last_health = next.health;
        a.primed = true;
        a.mode_flash_until = 0;
        a.stance_flash_until = 0;
        a.tackle_flash_until = 0;
        a.hurt_flash_until = 0;
        a.hit_until = 0;
        return changed;
    }

    let was = &a.shown;
    let changed = !same_shown(was, &next);
    let until = now_ms.wrapping_add(K_HUD_FLASH_MS as u64);
    let sniffing = next.sniff != HudSniff::None;
    let sniffed = was.sniff != HudSniff::None;
    // The doing chip is the scent chip while sniffing, so a mode change behind it is not shown.
    let doing = sniffing != sniffed
        || if sniffing {
            next.sniff != was.sniff
        } else {
            next.mode != was.mode
        };
    // Later lines win when several change at once: the tackle setting matters most.
    let hurt_started = next.hurt && !was.hurt;
    let stance_changed = next.stance != was.stance;
    let lethal_changed = next.lethal != was.lethal;
    if hurt_started {
        flash_only(a, Flash::Hurt, until);
    }
    if doing {
        flash_only(a, Flash::Mode, until);
    }
    if stance_changed {
        flash_only(a, Flash::Stance, until);
    }
    if lethal_changed {
        flash_only(a, Flash::Tackle, until);
    }

    if !next_in.health.is_nan() && next.health < a.last_health - 0.01 {
        a.hit_until = now_ms.wrapping_add(K_HUD_HIT_MS as u64);
    }
    a.last_health = next.health;
    a.shown = next;
    changed
}

/// `cp::hud_flash_live`: true while a chip word is still showing.
pub fn hud_flash_live(a: &HudAnim, now_ms: u64) -> bool {
    now_ms < a.mode_flash_until
        || now_ms < a.stance_flash_until
        || now_ms < a.tackle_flash_until
        || now_ms < a.hurt_flash_until
}

/// `cp::hud_flash_bits`: which chips show their word right now.
pub fn hud_flash_bits(a: &HudAnim, now_ms: u64) -> i32 {
    (if now_ms < a.mode_flash_until { 1 } else { 0 })
        | (if now_ms < a.stance_flash_until { 2 } else { 0 })
        | (if now_ms < a.tackle_flash_until { 4 } else { 0 })
        | (if now_ms < a.hurt_flash_until { 8 } else { 0 })
}

/// `cp::hud_bar_wanted`.
pub fn hud_bar_wanted(a: &HudAnim, now_ms: u64) -> bool {
    a.shown.present && (a.shown.health < 0.999 || now_ms < a.hit_until)
}

/// `cp::hud_anim_tick`: advances the fades. True while something still moves or a timer runs.
pub fn hud_anim_tick(a: &mut HudAnim, now_ms: u64, dt_ms: u32) -> bool {
    let target = if hud_bar_wanted(a, now_ms) { 1.0 } else { 0.0 };
    let step = dt_ms as f32 / K_HUD_BAR_FADE_MS as f32;
    if a.bar_alpha < target {
        a.bar_alpha = if a.bar_alpha + step > target {
            target
        } else {
            a.bar_alpha + step
        };
    } else if a.bar_alpha > target {
        a.bar_alpha = if a.bar_alpha - step < target {
            target
        } else {
            a.bar_alpha - step
        };
    }
    if !a.shown.present {
        return a.bar_alpha != target;
    }
    // A hurt pet's bar pulses, so it keeps moving.
    a.bar_alpha != target || hud_flash_live(a, now_ms) || now_ms < a.hit_until || a.shown.hurt
}

/// `cp::hud_panel_opacity`: visibility 0 shown, 1 faded, 2 hidden.
pub fn hud_panel_opacity(visibility: i32, a: &HudAnim, toast_live: bool, now_ms: u64) -> f32 {
    if visibility >= 2 {
        return 0.0;
    }
    if visibility <= 0 {
        return 1.0;
    }
    if toast_live || hud_flash_live(a, now_ms) || now_ms < a.hit_until {
        1.0
    } else {
        K_HUD_FADED_OPACITY
    }
}

/// `cp::hud_pos_right`: content hugs the right edge.
pub fn hud_pos_right(pos: i32) -> bool {
    pos == 2 || pos == 3
}

/// `cp::hud_pos_bottom`: content hugs the bottom edge.
pub fn hud_pos_bottom(pos: i32) -> bool {
    pos == 3 || pos == 4 || pos == 5
}

/// `cp::HudRect`: relative to the game client, always inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct HudRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// `cp::hud_place`: positions 0..=5 as in the menu's "HUD position"; `u` = pixels per HUD unit.
pub fn hud_place(pos: i32, client_w: i32, client_h: i32, w: i32, h: i32, u: f32, menu: bool) -> HudRect {
    const EDGE: i32 = 4; // never touch the client's border
    let mut r = HudRect { x: 0, y: 0, w: 0, h: 0 };
    r.w = if w > client_w - 2 * EDGE {
        if client_w - 2 * EDGE > 16 {
            client_w - 2 * EDGE
        } else {
            16
        }
    } else {
        w
    };
    r.h = if h > client_h - 2 * EDGE {
        if client_h - 2 * EDGE > 16 {
            client_h - 2 * EDGE
        } else {
            16
        }
    } else {
        h
    };
    let left = (K_HUD_LEFT * u + 0.5) as i32;
    let top = (K_HUD_TOP * u + 0.5) as i32;
    let pos = if menu { 0 } else { pos };
    match pos {
        1 => {
            r.x = (client_w - r.w) / 2;
            r.y = (24.0 * u) as i32;
        }
        2 => {
            // under the money counter
            r.x = client_w - left - r.w;
            r.y = (110.0 * u) as i32;
        }
        3 => {
            r.x = client_w - left - r.w;
            r.y = client_h - left - r.h;
        }
        4 => {
            r.x = left;
            r.y = client_h - left - r.h;
        }
        5 => {
            // measured at 2560x1440: the map ends at x=445 (its icons at 465) and y=1402
            r.x = (client_h as i64 * 490 / 1440) as i32;
            r.y = (client_h as i64 * 1402 / 1440) as i32 - r.h;
        }
        _ => {
            r.x = left;
            r.y = top;
        }
    }
    if r.x + r.w > client_w - EDGE {
        r.x = client_w - EDGE - r.w;
    }
    if r.y + r.h > client_h - EDGE {
        r.y = client_h - EDGE - r.h;
    }
    if r.x < EDGE {
        r.x = EDGE;
    }
    if r.y < EDGE {
        r.y = EDGE;
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_pet() -> HudState {
        HudState {
            present: true,
            species_icon: 1,
            mode: HudMode::Following,
            stance: HudStance::Defending,
            lethal: true,
            hurt: false,
            health: 1.0,
            sniff: HudSniff::None,
            sniff_m: 0.0,
            sniff_dir: HudDir::Ahead,
            name: "Rex".into(),
            mode_label: "FOLLOWING".into(),
            stance_label: "DEFENDING".into(),
            tackle_label: "LETHAL".into(),
            hurt_label: "HURT".into(),
            sniff_label: "SEARCHING".into(),
            drug: String::new(),
            status_label: String::new(),
        }
    }

    #[test]
    fn defaults_and_health_clean() {
        let s = HudState::new();
        assert!(!s.present);
        assert_eq!(s.health, 1.0);
        assert_eq!(s.mode, HudMode::Following);
        assert_eq!(s.stance, HudStance::Defending);
        assert_eq!(s.sniff, HudSniff::None);
        assert_eq!(s.sniff_dir, HudDir::Ahead);

        assert_eq!(clean_health(f32::NAN, 0.7), 0.7);
        assert_eq!(clean_health(-1.0, 0.7), 0.0);
        assert_eq!(clean_health(2.0, 0.7), 1.0);
        assert_eq!(clean_health(0.4, 0.7), 0.4);
        assert_eq!(clean_health(f32::NEG_INFINITY, 1.0), 0.0);
        assert_eq!(clean_health(f32::INFINITY, 1.0), 1.0);
    }

    #[test]
    fn same_shown_epsilon_and_rounding() {
        let a = shown_pet();
        let mut b = a.clone();
        assert!(same_shown(&a, &b));
        b.health = 1.0 - 0.001;
        assert!(same_shown(&a, &b));
        b.health = 1.0 - 0.003;
        assert!(!same_shown(&a, &b));
        b.health = a.health;
        b.sniff_m = 1.4;
        let mut a2 = a.clone();
        a2.sniff_m = 0.6;
        assert!(same_shown(&a2, &b));
        b.sniff_m = 1.6;
        assert!(!same_shown(&a2, &b));
        b.sniff_m = 0.6;
        b.name = "Max".into();
        assert!(!same_shown(&a, &b));
    }

    #[test]
    fn apply_primes_silently_then_flags_changes() {
        let mut anim = HudAnim::default();
        let base = shown_pet();
        let mut first = base.clone();
        first.health = f32::NAN;
        assert!(hud_anim_apply(&mut anim, &first, 1000));
        assert!(anim.primed);
        assert_eq!(anim.shown.health, 1.0);
        assert_eq!(anim.last_health, 1.0);
        assert_eq!(hud_flash_bits(&anim, 1000), 0);
        assert_eq!(anim.hit_until, 0);

        // Same snapshot again: no change, no flashes.
        assert!(!hud_anim_apply(&mut anim, &base, 2000));
        assert_eq!(hud_flash_bits(&anim, 2000), 0);

        // Pet leaves: always reported changed, anim cleared.
        let mut gone = base.clone();
        gone.present = false;
        assert!(hud_anim_apply(&mut anim, &gone, 3000));
        assert!(!anim.shown.present);
        assert_eq!(anim.hit_until, 0);
        assert!(!hud_anim_apply(&mut anim, &gone, 3100));
    }

    #[test]
    fn apply_flashes_and_hit() {
        let mut anim = HudAnim::default();
        let base = shown_pet();
        hud_anim_apply(&mut anim, &base, 1000);

        // Hurt + stance + lethal all change at once: tackle flash wins.
        let mut next = base.clone();
        next.hurt = true;
        next.stance = HudStance::Passive;
        next.lethal = false;
        assert!(hud_anim_apply(&mut anim, &next, 2000));
        assert_eq!(anim.hurt_flash_until, 0);
        assert_eq!(anim.stance_flash_until, 0);
        assert_eq!(anim.mode_flash_until, 0);
        assert_eq!(anim.tackle_flash_until, 2000 + K_HUD_FLASH_MS as u64);
        assert_eq!(hud_flash_bits(&anim, 2000), 4);
        assert_eq!(hud_flash_bits(&anim, 2000 + 2199), 4);
        assert_eq!(hud_flash_bits(&anim, 2000 + 2200), 0);
        assert!(hud_flash_live(&anim, 4199));
        assert!(!hud_flash_live(&anim, 4200));

        // Mode change alone flashes the doing chip.
        let mut next2 = next.clone();
        next2.mode = HudMode::Staying;
        hud_anim_apply(&mut anim, &next2, 10_000);
        assert_eq!(hud_flash_bits(&anim, 10_000), 1);

        // Sniffing change uses the scent chip instead of the mode chip.
        let mut next3 = next2.clone();
        next3.sniff = HudSniff::Searching;
        next3.mode = HudMode::Attacking;
        hud_anim_apply(&mut anim, &next3, 20_000);
        assert_eq!(hud_flash_bits(&anim, 20_000), 1);
        let mut next4 = next3.clone();
        next4.sniff = HudSniff::Found;
        hud_anim_apply(&mut anim, &next4, 30_000);
        assert_eq!(hud_flash_bits(&anim, 30_000), 1);

        // Health drops: hit timer, and the drop clamps.
        let mut next5 = next4.clone();
        next5.health = 0.5;
        anim.last_health = 1.0;
        hud_anim_apply(&mut anim, &next5, 40_000);
        assert_eq!(anim.hit_until, 40_000 + K_HUD_HIT_MS as u64);
        assert_eq!(anim.shown.health, 0.5);

        // NaN health keeps what was shown and does not count as a hit.
        let mut next6 = next5.clone();
        next6.health = f32::NAN;
        let before = anim.hit_until;
        hud_anim_apply(&mut anim, &next6, 50_000);
        assert_eq!(anim.shown.health, 0.5);
        assert_eq!(anim.hit_until, before);
    }

    #[test]
    fn tick_fades_and_reports_motion() {
        let mut anim = HudAnim::default();
        let base = shown_pet();
        hud_anim_apply(&mut anim, &base, 1000);
        assert!(!hud_bar_wanted(&anim, 1000));
        assert_eq!(hud_anim_tick(&mut anim, 1000, 600), false);
        assert_eq!(anim.bar_alpha, 0.0);

        let mut hurt = base.clone();
        hurt.health = 0.5;
        hud_anim_apply(&mut anim, &hurt, 2000);
        assert!(hud_bar_wanted(&anim, 2000));
        assert_eq!(hud_anim_tick(&mut anim, 2000, 300), true);
        assert!((anim.bar_alpha - 0.5).abs() < 1e-6);
        assert_eq!(hud_anim_tick(&mut anim, 2000, 300), true);
        assert_eq!(anim.bar_alpha, 1.0);
        // Still hurt: pulse keeps repainting.
        assert_eq!(hud_anim_tick(&mut anim, 2000, 300), true);

        hurt.hurt = false;
        hurt.health = 1.0;
        anim.hit_until = 0;
        anim.mode_flash_until = 0;
        anim.stance_flash_until = 0;
        anim.tackle_flash_until = 0;
        anim.hurt_flash_until = 0;
        hud_anim_apply(&mut anim, &hurt, 3000);
        let mut stopped = false;
        for _ in 0..10 {
            if !hud_anim_tick(&mut anim, 20_000, 100) {
                stopped = true;
                break;
            }
        }
        assert!(stopped);
        assert_eq!(anim.bar_alpha, 0.0);
        assert!(!hud_anim_tick(&mut anim, 20_000, 100));
    }

    #[test]
    fn panel_opacity_and_edges() {
        let mut anim = HudAnim::default();
        assert_eq!(hud_panel_opacity(0, &anim, false, 0), 1.0);
        assert_eq!(hud_panel_opacity(2, &anim, false, 0), 0.0);
        assert_eq!(hud_panel_opacity(1, &anim, false, 0), K_HUD_FADED_OPACITY);
        assert_eq!(hud_panel_opacity(1, &anim, true, 0), 1.0);
        anim.hit_until = 500;
        assert_eq!(hud_panel_opacity(1, &anim, false, 499), 1.0);
        assert_eq!(hud_panel_opacity(1, &anim, false, 500), K_HUD_FADED_OPACITY);

        assert!(hud_pos_right(2) && hud_pos_right(3));
        assert!(!hud_pos_right(0) && !hud_pos_right(1) && !hud_pos_right(4) && !hud_pos_right(5));
        assert!(hud_pos_bottom(3) && hud_pos_bottom(4) && hud_pos_bottom(5));
        assert!(!hud_pos_bottom(0) && !hud_pos_bottom(1) && !hud_pos_bottom(2));
    }

    #[test]
    fn place_positions_match_cpp() {
        let r0 = hud_place(0, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r0.x, r0.y, r0.w, r0.h), (47, 157, 200, 60));
        let r1 = hud_place(1, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r1.x, r1.y), (1180, 24));
        let r2 = hud_place(2, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r2.x, r2.y), (2313, 110));
        let r3 = hud_place(3, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r3.x, r3.y), (2313, 1333));
        let r4 = hud_place(4, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r4.x, r4.y), (47, 1333));
        let r5 = hud_place(5, 2560, 1440, 200, 60, 1.0, false);
        assert_eq!((r5.x, r5.y), (490, 1402 - 60));

        // Menu forces position 0.
        let rm = hud_place(3, 2560, 1440, 200, 60, 1.0, true);
        assert_eq!((rm.x, rm.y), (47, 157));

        // Oversized content is clamped inside the client border.
        let big = hud_place(0, 100, 100, 500, 500, 1.0, false);
        assert_eq!(big.w, 92);
        assert_eq!(big.h, 92);
        assert_eq!((big.x, big.y), (4, 4));

        // Tiny client keeps the 16 px minimum, pushed to the edge.
        let tiny = hud_place(0, 10, 10, 50, 50, 1.0, false);
        assert_eq!((tiny.w, tiny.h), (16, 16));

        // Scaling unit rounds and shifts.
        let scaled = hud_place(0, 1920, 1080, 100, 30, 0.75, false);
        assert_eq!((scaled.x, scaled.y), ((47.0 * 0.75 + 0.5) as i32, (157.0 * 0.75 + 0.5) as i32));
    }

    #[test]
    fn companion_feedback_sets_status_line_and_preserves_urgent_labels() {
        let mut hud = HudState::new();
        assert!(hud_apply_companion_feedback(&mut hud, "Following", false));
        assert_eq!(hud.status_label, "Following");
        assert!(!hud_apply_companion_feedback(&mut hud, "Following", false));
        assert!(!hud_apply_companion_feedback(&mut hud, "Petted", false));
        assert_eq!(hud.status_label, "Following");
        assert!(hud_apply_companion_feedback(&mut hud, "Petted", true));
        assert_eq!(hud.status_label, "Petted");
    }
}
