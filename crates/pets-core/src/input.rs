//! Companion Pets hotkeys (`cp_input.h` / `input.cpp`) and the runtime `KeyMap`.
//!
//! The 0.1.0 compile-time `KEYS` table is kept as the compatibility/default row source for
//! `pets-host`, while runtime dispatch is driven by [`KeyMap`]: `Action -> KeyBinding { vk, pad,
//! default_vk }`, loaded from `GTA-VI-PETs.ini [keys]` and atomically written on rebind.
//! Two-level reserved keys (absolute reserved + `E`/`PadX` native-coexistence exception),
//! single-consumption priority and long-press coexistence live here so `pets-core` stays pure
//! (no `unsafe`, no Win32).
//!

use pets_abi::limits::KEY_EVENT_QUEUE_MAX;

use crate::features::gamepad::{GamepadConfig, NavAction};
use crate::log;

/// A press waits this long for the script tick; older ones are dropped.
pub const K_PRESS_LIVES_MS: u64 = 1500;

// Win32 virtual-key codes used by input.cpp / menu.cpp / hud_vis.cpp.
pub const VK_BACK: i32 = 0x08;
pub const VK_TAB: i32 = 0x09;
pub const VK_RETURN: i32 = 0x0D;
pub const VK_ESCAPE: i32 = 0x1B;
pub const VK_SPACE: i32 = 0x20;
pub const VK_LEFT: i32 = 0x25;
pub const VK_UP: i32 = 0x26;
pub const VK_RIGHT: i32 = 0x27;
pub const VK_DOWN: i32 = 0x28;
pub const VK_INSERT: i32 = 0x2D;
pub const VK_DELETE: i32 = 0x2E;
pub const VK_E: i32 = 0x45; // hold to bond / revive
pub const VK_PAD_X: i32 = 0xC5; // gamepad X maps to the same hold as E
pub const VK_PAD_A: i32 = 0xC3; // gamepad confirm
pub const VK_PAD_B: i32 = 0xC4; // gamepad back
pub const VK_PAD_Y: i32 = 0xC6; // gamepad Y
pub const VK_PAD_LB: i32 = 0xC7;
pub const VK_PAD_RB: i32 = 0xC8;
pub const VK_PAD_LT: i32 = 0xC9;
pub const VK_PAD_RT: i32 = 0xCA;
pub const VK_PAD_DUP: i32 = 0xCB;
pub const VK_PAD_DDOWN: i32 = 0xCC;
pub const VK_PAD_DLEFT: i32 = 0xCD;
pub const VK_PAD_DRIGHT: i32 = 0xCE;

/// Every gamepad pseudo-VK declared in `config/gamepad.json` (`pad_vk`).
pub const PAD_VKS: &[i32] = &[
    VK_PAD_A, VK_PAD_B, VK_PAD_X, VK_PAD_Y, VK_PAD_LB, VK_PAD_RB, VK_PAD_LT, VK_PAD_RT,
    VK_PAD_DUP, VK_PAD_DDOWN, VK_PAD_DLEFT, VK_PAD_DRIGHT,
];
pub const VK_OEM_3: i32 = 0xC0; // backtick
pub const VK_V: i32 = 0x56; // the game's show-HUD key (read by hud_vis.cpp)
pub const VK_XBUTTON1: i32 = 0x05; // Mouse4
pub const VK_XBUTTON2: i32 = 0x06; // Mouse5
pub const VK_NUMPAD0: i32 = 0x60;
pub const VK_NUMPAD1: i32 = 0x61;
pub const VK_NUMPAD2: i32 = 0x62;
pub const VK_NUMPAD3: i32 = 0x63;
pub const VK_NUMPAD4: i32 = 0x64;
pub const VK_NUMPAD5: i32 = 0x65;
pub const VK_NUMPAD6: i32 = 0x66;
pub const VK_NUMPAD7: i32 = 0x67;
pub const VK_NUMPAD8: i32 = 0x68;
pub const VK_NUMPAD9: i32 = 0x69;
pub const VK_ADD: i32 = 0x6B;
pub const VK_SUBTRACT: i32 = 0x6D;
pub const VK_DECIMAL: i32 = 0x6E;
pub const VK_F1: i32 = 0x70;
pub const VK_F2: i32 = 0x71;
pub const VK_F3: i32 = 0x72;
pub const VK_F4: i32 = 0x73;
pub const VK_F5: i32 = 0x74;
pub const VK_F6: i32 = 0x75;
pub const VK_F7: i32 = 0x76;
pub const VK_F8: i32 = 0x77;
pub const VK_F9: i32 = 0x78; // VISE Menu toggle
pub const VK_F10: i32 = 0x79;
pub const VK_F11: i32 = 0x7A;
pub const VK_F12: i32 = 0x7B;

/// One row of the 0.1.0 `g_keys` compatibility table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyDef {
    pub vk: i32,
    pub name: &'static str,
}

/// `g_keys`, in the C++ order. Kept for `pets-host::is_tracked_vk` compatibility; runtime key
/// dispatch uses [`KeyMap`] instead of this compile-time array.
pub const KEYS: [KeyDef; 25] = [
    KeyDef { vk: VK_F6, name: "F6" }, // only F-key binding
    KeyDef { vk: VK_LEFT, name: "Left" },
    KeyDef { vk: VK_RIGHT, name: "Right" },
    KeyDef { vk: VK_UP, name: "Up" },
    KeyDef { vk: VK_DOWN, name: "Down" },
    KeyDef { vk: VK_RETURN, name: "Enter" },
    KeyDef { vk: VK_ESCAPE, name: "Esc" },
    KeyDef { vk: VK_NUMPAD0, name: "Num0" }, // summon / release (D2: release, no deletion)
    KeyDef { vk: VK_NUMPAD1, name: "Num1" },
    KeyDef { vk: VK_NUMPAD2, name: "Num2" },
    KeyDef { vk: VK_NUMPAD3, name: "Num3" },
    KeyDef { vk: VK_NUMPAD4, name: "Num4" },
    KeyDef { vk: VK_NUMPAD5, name: "Num5" },
    KeyDef { vk: VK_NUMPAD6, name: "Num6" },
    KeyDef { vk: VK_NUMPAD7, name: "Num7" },
    KeyDef { vk: VK_NUMPAD8, name: "Num8" },
    KeyDef { vk: VK_NUMPAD9, name: "Num9" }, // roam here
    KeyDef { vk: VK_XBUTTON2, name: "Mouse5" }, // attack the aimed / locked-on target
    KeyDef { vk: VK_XBUTTON1, name: "Mouse4" }, // follow: let go of the target
    KeyDef { vk: VK_ADD, name: "NumPlus" }, // search for drugs
    KeyDef { vk: VK_SUBTRACT, name: "NumMinus" }, // lethal tackles on/off
    KeyDef { vk: VK_DECIMAL, name: "NumDot" }, // dog-attack watcher on/off
    KeyDef { vk: VK_V, name: "V" },
    KeyDef { vk: VK_E, name: "E" },
    KeyDef { vk: VK_PAD_X, name: "PadX" },
];

/// Number of tracked keys in the 0.1.0 compatibility table.
pub const KEY_COUNT: usize = KEYS.len();

// ---------------------------------------------------------------------------
// Runtime Action -> KeyBinding map (data-driven from [keys] / keymap.json)
// ---------------------------------------------------------------------------

/// Every rebindable / declared PETs key action. `as_str` is the INI `[keys]` key name.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    MenuToggle,
    SummonOrDismiss,
    Follow,
    Sit,
    Come,
    Attack,
    AttackAimed,
    FollowRelease,
    Play,
    Feed,
    Pet,
    Carry,
    Search,
    ToggleLethal,
    WatchToggle,
    Roam,
    BondRevive,
    WildCalm,
    HudToggle,
    SettingsInsert,
    BirdViewToggle,
    MarkEnemy,
    MountRide,
    SaddleBag,
    HandoverWeapon,
    CarryBag,
    ContrabandBring,
}

impl Action {
    pub const ALL: [Action; 27] = [
        Action::MenuToggle,
        Action::SummonOrDismiss,
        Action::Follow,
        Action::Sit,
        Action::Come,
        Action::Attack,
        Action::AttackAimed,
        Action::FollowRelease,
        Action::Play,
        Action::Feed,
        Action::Pet,
        Action::Carry,
        Action::Search,
        Action::ToggleLethal,
        Action::WatchToggle,
        Action::Roam,
        Action::BondRevive,
        Action::WildCalm,
        Action::HudToggle,
        Action::SettingsInsert,
        Action::BirdViewToggle,
        Action::MarkEnemy,
        Action::MountRide,
        Action::SaddleBag,
        Action::HandoverWeapon,
        Action::CarryBag,
        Action::ContrabandBring,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Action::MenuToggle => "menu_toggle",
            Action::SummonOrDismiss => "summon_or_dismiss",
            Action::Follow => "follow",
            Action::Sit => "sit",
            Action::Come => "come",
            Action::Attack => "attack",
            Action::AttackAimed => "attack_aimed",
            Action::FollowRelease => "follow_release",
            Action::Play => "play",
            Action::Feed => "feed",
            Action::Pet => "pet",
            Action::Carry => "carry",
            Action::Search => "search",
            Action::ToggleLethal => "toggle_lethal",
            Action::WatchToggle => "watch_toggle",
            Action::Roam => "roam",
            Action::BondRevive => "bond_revive",
            Action::WildCalm => "wild_calm",
            Action::HudToggle => "hud_toggle",
            Action::SettingsInsert => "settings_insert",
            Action::BirdViewToggle => "bird_view_toggle",
            Action::MarkEnemy => "mark_enemy",
            Action::MountRide => "mount_ride",
            Action::SaddleBag => "saddle_bag",
            Action::HandoverWeapon => "handover_weapon",
            Action::CarryBag => "carry_bag",
            Action::ContrabandBring => "contraband_bring",
        }
    }

    pub fn from_name(name: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.as_str().eq_ignore_ascii_case(name))
    }

    /// L0 world shortcuts and interaction commands (no roster/settings semantics).
    pub const fn is_l0(self) -> bool {
        matches!(
            self,
            Action::SummonOrDismiss
                | Action::Follow
                | Action::Sit
                | Action::Come
                | Action::Attack
                | Action::AttackAimed
                | Action::FollowRelease
                | Action::Play
                | Action::Feed
                | Action::Pet
                | Action::Carry
                | Action::Search
                | Action::ToggleLethal
                | Action::WatchToggle
                | Action::Roam
                | Action::BondRevive
                | Action::WildCalm
                | Action::BirdViewToggle
                | Action::MarkEnemy
                | Action::MountRide
                | Action::SaddleBag
                | Action::HandoverWeapon
                | Action::CarryBag
                | Action::ContrabandBring
        )
    }

    /// Native-coexistence exception actions (`E` / `PadX`, long-press only).
    pub const fn is_coexist(self) -> bool {
        matches!(self, Action::BondRevive | Action::WildCalm)
    }
}

/// Runtime binding for one action: current VK, gamepad VK and the default VK.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub vk: i32,
    pub pad: i32,
    pub default_vk: i32,
}

impl KeyBinding {
    pub const fn new(vk: i32, pad: i32) -> Self {
        Self { vk, pad, default_vk: vk }
    }
}

/// Absolute reserved keys: never bound or consumed by PETs (`DESIGN-COMPANION §3.5`,
/// `IMPLEMENTATION-PLAN §3.4`). `E`/`PadX` are deliberately NOT here: they are the
/// native-coexistence exception in [`COEXIST_VKS`].
pub const DEFAULT_RESERVED_VKS: &[i32] = &[
    VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12,
    VK_OEM_3, VK_INSERT, VK_DELETE, VK_BACK, VK_TAB, VK_RETURN, VK_ESCAPE, VK_SPACE,
    VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN,
    b'Q' as i32, b'W' as i32, b'A' as i32, b'S' as i32, b'D' as i32,
    VK_PAD_A, VK_PAD_B,
];

/// Native coexistence exception keys (`E` / `PadX`): 0.1.0 `bond_revive` and §2.5
/// `wild_calm` default here, short press returns to native game interaction.
pub const COEXIST_VKS: &[i32] = &[VK_E, VK_PAD_X];

/// Navigation keys owned by the UI layers (not L0 gameplay).
pub const NAV_VKS: &[i32] = &[
    VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_RETURN, VK_ESCAPE, VK_BACK, VK_SPACE,
    VK_PAD_A, VK_PAD_B, VK_PAD_DUP, VK_PAD_DDOWN, VK_PAD_DLEFT, VK_PAD_DRIGHT,
];

/// Declarative default table, materialized into `GTA-VI-PETs.ini [keys]` on first load.
/// `M` avoids host F6 capture and F9 VISE Menu; `restore_legacy_f6()` opts back into 0.1.0.
pub const DEFAULT_BINDINGS: [(Action, i32, i32); 27] = [
    (Action::MenuToggle, b'M' as i32, 0),
    (Action::SummonOrDismiss, VK_NUMPAD0, 0),
    (Action::Follow, VK_NUMPAD1, 0),
    (Action::Sit, VK_NUMPAD2, 0),
    (Action::Come, VK_NUMPAD3, 0),
    (Action::Attack, VK_NUMPAD4, 0),
    (Action::AttackAimed, VK_XBUTTON2, 0),
    (Action::FollowRelease, VK_XBUTTON1, 0),
    (Action::Play, VK_NUMPAD5, 0),
    (Action::Feed, VK_NUMPAD6, 0),
    (Action::Pet, VK_NUMPAD7, 0),
    (Action::Carry, VK_NUMPAD8, 0),
    (Action::Search, VK_ADD, 0),
    (Action::ToggleLethal, VK_SUBTRACT, 0),
    (Action::WatchToggle, VK_DECIMAL, 0),
    (Action::Roam, VK_NUMPAD9, 0),
    (Action::BondRevive, VK_E, VK_PAD_X),
    (Action::WildCalm, VK_E, VK_PAD_X),
    (Action::HudToggle, VK_V, 0),
    (Action::SettingsInsert, 0, 0), // Insert is reserved, not bound to any action
    (Action::BirdViewToggle, b'B' as i32, 0),
    (Action::MarkEnemy, b'O' as i32, 0),
    (Action::MountRide, b'P' as i32, 0),
    (Action::SaddleBag, b'U' as i32, 0),
    (Action::HandoverWeapon, b'T' as i32, 0),
    (Action::CarryBag, b'Y' as i32, 0),
    (Action::ContrabandBring, b'Z' as i32, 0),
];

/// Rebinding rejection reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebindError {
    /// Key is in the absolute reserved table (or is a coexist key used by a non-coexist action).
    Reserved,
    /// Another action already owns this VK.
    Conflict(Action),
    /// Action or VK is invalid.
    Invalid,
}

impl RebindError {
    pub fn as_str(self) -> &'static str {
        match self {
            RebindError::Reserved => "reserved",
            RebindError::Conflict(_) => "conflict",
            RebindError::Invalid => "invalid",
        }
    }
}

/// Runtime key map with conflict detection and restore-defaults.
#[derive(Clone, Debug)]
pub struct KeyMap {
    bindings: [Option<KeyBinding>; 27],
    reserved: Vec<i32>,
    legacy_f6: bool,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self::with_gamepad(&GamepadConfig::embedded())
    }
}

impl KeyMap {
    /// Build the runtime map from the keyboard defaults plus the gamepad defaults declared in
    /// `config/gamepad.json`. The `pad` field of [`KeyBinding`] is the single gamepad truth:
    /// defaults are materialized here, rebinds go through [`Self::rebind_pad`].
    pub fn with_gamepad(cfg: &GamepadConfig) -> Self {
        let mut bindings = [None; 27];
        for (action, vk, _pad) in DEFAULT_BINDINGS {
            bindings[action as usize] = if vk == 0 {
                None
            } else {
                Some(KeyBinding::new(vk, 0))
            };
        }
        let mut km = Self { bindings, reserved: DEFAULT_RESERVED_VKS.to_vec(), legacy_f6: false };
        km.apply_gamepad_defaults(cfg);
        km
    }

    /// Single data-driven gamepad default algorithm:
    /// 1. coexist actions share `PadX`;
    /// 2. explicit `default_bindings` in `config/gamepad.json` (e.g. `menu_toggle` -> `LB`);
    /// 3. remaining L0 non-coexist actions take the first still-free hashed, non-navigation
    ///    button (never `PadX`) in config order.
    fn apply_gamepad_defaults(&mut self, cfg: &GamepadConfig) {
        let free: Vec<i32> = cfg
            .buttons
            .iter()
            .filter(|b| {
                NavAction::from_nav(&b.nav).is_none()
                    && b.pad_vk != VK_PAD_X
                    && !b.control_hashes.is_empty()
            })
            .map(|b| b.pad_vk)
            .collect();
        let mut used: Vec<i32> = Vec::new();
        for &action in &Action::ALL {
            let pad = if action.is_coexist() { VK_PAD_X } else { 0 };
            if let Some(b) = self.bindings[action as usize].as_mut() {
                b.pad = pad;
            }
            if pad != 0 && !used.contains(&pad) {
                used.push(pad);
            }
        }
        for (action_name, button) in &cfg.default_bindings {
            let (Some(action), Some(def)) = (Action::from_name(action_name), cfg.button(button))
            else {
                continue;
            };
            if self.bindings[action as usize].is_none()
                || used.contains(&def.pad_vk)
                || NAV_VKS.contains(&def.pad_vk)
            {
                continue;
            }
            if let Some(b) = self.bindings[action as usize].as_mut() {
                b.pad = def.pad_vk;
            }
            used.push(def.pad_vk);
        }
        let mut next = 0usize;
        for &action in &Action::ALL {
            if !action.is_l0() || action.is_coexist() {
                continue;
            }
            let Some(b) = self.bindings[action as usize].as_mut() else { continue };
            if b.pad != 0 {
                continue;
            }
            while next < free.len() && used.contains(&free[next]) {
                next += 1;
            }
            if next >= free.len() {
                break;
            }
            b.pad = free[next];
            used.push(free[next]);
            next += 1;
        }
    }

    /// Gamepad button currently bound to `action`, if any.
    pub fn pad(&self, action: Action) -> Option<i32> {
        self.binding(action).map(|b| b.pad).filter(|p| *p != 0)
    }

    pub fn binding(&self, action: Action) -> Option<KeyBinding> {
        self.bindings[action as usize]
    }

    pub fn vk(&self, action: Action) -> Option<i32> {
        self.binding(action).map(|b| b.vk)
    }

    pub fn reserved(&self) -> &[i32] {
        &self.reserved
    }

    pub fn legacy_f6(&self) -> bool {
        self.legacy_f6
    }

    /// True when `vk` is absolutely reserved for `action` (coexist exception and explicit
    /// `legacy_f6` opt-in are the only ways past this gate).
    pub fn is_reserved_for(&self, action: Action, vk: i32) -> bool {
        if vk <= 0 {
            return true;
        }
        if COEXIST_VKS.contains(&vk) {
            return !action.is_coexist();
        }
        if self.legacy_f6 && action == Action::MenuToggle && vk == VK_F6 {
            return false;
        }
        self.reserved.contains(&vk)
    }

    /// First action owning `vk`. For the coexist keys, `bond_revive` wins (same action family).
    pub fn action_for_vk(&self, vk: i32) -> Option<Action> {
        for &action in &Action::ALL {
            if self.vk(action) == Some(vk) {
                return Some(action);
            }
        }
        None
    }

    pub fn is_menu_nav(vk: i32) -> bool {
        NAV_VKS.contains(&vk)
    }

    /// All bound/default VKs the polling loop should sample (plus legacy nav keys for menu.rs).
    pub fn polled_vks(&self) -> Vec<i32> {
        let mut out = Vec::new();
        for &action in &Action::ALL {
            if let Some(b) = self.binding(action) {
                if b.vk != 0 && !out.contains(&b.vk) {
                    out.push(b.vk);
                }
                if b.pad != 0 && !out.contains(&b.pad) {
                    out.push(b.pad);
                }
            }
        }
        for &vk in NAV_VKS {
            if !out.contains(&vk) {
                out.push(vk);
            }
        }
        out
    }

    /// Rebind `action` to `vk`, enforcing the two-level reserved table and conflict detection.
    /// The `bond_revive`/`wild_calm` coexist pair may share the same coexist VK.
    pub fn rebind(&mut self, action: Action, vk: i32) -> Result<(), RebindError> {
        if !(1..=255).contains(&vk) {
            return Err(RebindError::Invalid);
        }
        if self.is_reserved_for(action, vk) {
            return Err(RebindError::Reserved);
        }
        if let Some(other) = self.action_for_vk(vk) {
            if other != action && !(action.is_coexist() && other.is_coexist() && COEXIST_VKS.contains(&vk)) {
                return Err(RebindError::Conflict(other));
            }
        }
        let default_vk = self.binding(action).map(|b| b.default_vk).unwrap_or(vk);
        // The gamepad half is rebound separately (`rebind_pad`): a keyboard rebind keeps it.
        let mut pad = self.binding(action).map(|b| b.pad).unwrap_or(0);
        if pad == 0 && COEXIST_VKS.contains(&vk) {
            pad = VK_PAD_X;
        }
        self.bindings[action as usize] = Some(KeyBinding { vk, pad, default_vk });
        Ok(())
    }

    /// First action whose gamepad button is `pad`, if any.
    pub fn action_for_pad(&self, pad: i32) -> Option<Action> {
        if pad == 0 {
            return None;
        }
        Action::ALL.iter().copied().find(|a| self.binding(*a).is_some_and(|b| b.pad == pad))
    }

    /// Rebind only the gamepad button of `action`; its keyboard VK is untouched. `0` unbinds.
    /// Reserved navigation buttons (`PadA`/`PadB`/D-Pad), `PadX` outside the coexist actions and
    /// a button already owned by another action are rejected (`DESIGN-COMPANION §3.7`).
    pub fn rebind_pad(&mut self, action: Action, pad: i32) -> Result<(), RebindError> {
        if pad != 0 && !PAD_VKS.contains(&pad) {
            return Err(RebindError::Invalid);
        }
        if pad != 0 {
            let coexist_pad = pad == VK_PAD_X;
            if (NAV_VKS.contains(&pad) || self.reserved.contains(&pad))
                && !(coexist_pad && action.is_coexist())
            {
                return Err(RebindError::Reserved);
            }
            if let Some(other) = self.action_for_pad(pad) {
                if other != action && !(action.is_coexist() && other.is_coexist() && coexist_pad) {
                    return Err(RebindError::Conflict(other));
                }
            }
        }
        let Some(binding) = self.bindings[action as usize] else {
            return Err(RebindError::Invalid);
        };
        self.bindings[action as usize] = Some(KeyBinding { pad, ..binding });
        Ok(())
    }

    /// Restore all defaults from [`DEFAULT_BINDINGS`], clearing the `legacy_f6` opt-in.
    pub fn restore_defaults(&mut self) {
        *self = Self::default();
    }

    /// Explicit one-key restore of the 0.1.0 F6 panel binding (opt-in past F6 reservation).
    /// Keeps the action's gamepad half untouched.
    pub fn restore_legacy_f6(&mut self) {
        self.legacy_f6 = true;
        let pad = self.bindings[Action::MenuToggle as usize].map(|b| b.pad).unwrap_or(0);
        self.bindings[Action::MenuToggle as usize] =
            Some(KeyBinding { vk: VK_F6, pad, default_vk: VK_F6 });
    }

    /// Load `[keys]` pairs (`action=vk[,pad]`, `reserved=...`, `legacy_f6=1`). Invalid entries
    /// are rejected without disabling the default binding.
    ///
    /// `legacy_f6` is applied **before** action bindings so a reloaded `menu_toggle=117` is not
 /// rejected by the F6 reservation ( restart fix). INI `reserved=` is ignored: the
 /// absolute reserved table is always a superset of [`DEFAULT_RESERVED_VKS`] ( fix).
    pub fn load_from_pairs<I, K, V>(&mut self, pairs: I) -> &mut Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let entries: Vec<(String, String)> = pairs
            .into_iter()
            .map(|(k, v)| (k.as_ref().trim().to_string(), v.as_ref().trim().to_string()))
            .collect();
        let legacy_f6 = entries.iter().any(|(k, v)| {
            k.eq_ignore_ascii_case("legacy_f6") && (v == "1" || v.eq_ignore_ascii_case("true"))
        });
        self.legacy_f6 = false;
        self.reserved = DEFAULT_RESERVED_VKS.to_vec();
        if legacy_f6 {
            self.restore_legacy_f6();
        }
        for (key, val) in &entries {
            // `reserved=` cannot shrink the absolute reserved table; `legacy_f6` was already applied.
            if key.eq_ignore_ascii_case("reserved") || key.eq_ignore_ascii_case("legacy_f6") {
                continue;
            }
            let Some(action) = Action::from_name(key) else { continue };
            let mut parts = val.split(',');
            let Some(vk) = parts.next().and_then(|s| s.trim().parse::<i32>().ok()) else {
                continue;
            };
            if let Err(e) = self.rebind(action, vk) {
                log(&format!(
                    "keymap: rejected action={} vk={} reason={}",
                    action.as_str(),
                    vk,
                    e.as_str()
                ));
            }
            // Optional gamepad half of a `[keys]` row: `action=vk,pad`.
            if let Some(pad) = parts.next().and_then(|s| s.trim().parse::<i32>().ok()) {
                if let Err(e) = self.rebind_pad(action, pad) {
                    log(&format!(
                        "keymap: rejected pad action={} pad={} reason={}",
                        action.as_str(),
                        pad,
                        e.as_str()
                    ));
                }
            }
        }
        self
    }

    /// `[keys]` section body written to `GTA-VI-PETs.ini`.
    pub fn to_ini_lines(&self) -> String {
        let mut out = String::from("[keys]\n");
        for &action in &Action::ALL {
            if let Some(b) = self.binding(action) {
                out.push_str(&format!("{}={}", action.as_str(), b.vk));
                if b.pad != 0 {
                    out.push_str(&format!(",{}", b.pad));
                }
                out.push('\n');
            }
        }
        if self.legacy_f6 {
            out.push_str("legacy_f6=1\n");
        }
        out
    }

    /// JSON view matching `config/schema/keymap.v1.json` (`actions` array, `reserved` object,
    /// no extra top-level properties; no VFS). `default_vk`/`default_pad` are the declared
    /// defaults from [`DEFAULT_BINDINGS`], while [`Self::to_ini_lines`] carries current bindings.
    pub fn to_json(&self) -> String {
        let defaults = KeyMap::default();
        let mut out = String::from("{\"schema_version\":1,\"reserved\":{\"absolute_vk\":[");
        for (i, vk) in self.reserved.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&vk.to_string());
        }
        out.push_str("],\"coexist_vk\":[");
        for (i, vk) in COEXIST_VKS.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&vk.to_string());
        }
        out.push_str("]},\"actions\":[");
        for (i, &(action, default_vk, _)) in DEFAULT_BINDINGS.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            // `settings_insert` is intentionally unbound; its reserved default VK is Insert,
            // keeping `default_vk >= 1` as required by keymap.v1.json.
            let default_vk = if default_vk == 0 { VK_INSERT } else { default_vk };
            out.push_str(&format!(
                "{{\"action\":\"{}\",\"default_vk\":{},\"default_pad\":{},\"coexist\":{}}}",
                action.as_str(),
                default_vk,
                defaults.pad(action).unwrap_or(0),
                action.is_coexist()
            ));
        }
        out.push_str("]}");
        out
    }
}

// ---------------------------------------------------------------------------
// Single-consumption priority and E / PadX long-press coexistence
// ---------------------------------------------------------------------------

/// Strict consumption priority: rebind capture > edit > dual-protagonist interaction menu >
/// settings page > L0. One key event in a frame is consumed by at most one layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConsumeLayer {
    RebindCapture,
    Edit,
    InteractMenu,
    SettingsPage,
    L0,
}

impl ConsumeLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            ConsumeLayer::RebindCapture => "rebind_capture",
            ConsumeLayer::Edit => "edit",
            ConsumeLayer::InteractMenu => "interact_menu",
            ConsumeLayer::SettingsPage => "settings_page",
            ConsumeLayer::L0 => "l0",
        }
    }
}

pub fn log_consumed(layer: ConsumeLayer, vk: i32) {
    log(&format!("input: consumed by={} vk={}", layer.as_str(), vk));
}

/// One key event queued from the VISE `register_key` callback (window thread only enqueues).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub vk: i32,
    pub down: bool,
    pub repeat: bool,
    pub mods: u32,
}

/// Which layers are active on this frame. `ui_menu_open` mirrors `host.is_menu_open` or
/// `vise_menu_ext_v1.is_menu_open` and blocks L0/L1.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayerState {
    pub rebind_capture: bool,
    pub editing: bool,
    pub interact_menu: bool,
    pub settings_page: bool,
    pub ui_menu_open: bool,
}

/// Resolve the single winning layer for `ev`, logging `input: consumed by=<layer> vk=<vk>`.
/// Returns `None` when the event belongs to the game (including short `E` / `PadX` presses and
/// any L0/L1 key while a native UI menu is open).
pub fn consume_layer(ev: KeyEvent, layers: &LayerState, keymap: &KeyMap) -> Option<ConsumeLayer> {
    if !ev.down || ev.repeat {
        return None;
    }
    // Native UI menu takes precedence over L0/L1; higher PETs layers (capture/edit/settings)
    // still own their own keyboard while active.
    if layers.ui_menu_open && !(layers.rebind_capture || layers.editing || layers.settings_page) {
        return None;
    }
    let order = [
        (layers.rebind_capture, ConsumeLayer::RebindCapture),
        (layers.editing, ConsumeLayer::Edit),
        (layers.interact_menu, ConsumeLayer::InteractMenu),
        (layers.settings_page, ConsumeLayer::SettingsPage),
        (true, ConsumeLayer::L0),
    ];
    for (active, layer) in order {
        if !active {
            continue;
        }
        let eligible = match layer {
            ConsumeLayer::RebindCapture | ConsumeLayer::Edit | ConsumeLayer::SettingsPage => true,
            // While the interaction menu owns the frame, no L0 key leaks through.
            ConsumeLayer::InteractMenu => true,
            // Coexist keys (E / PadX or rebound coexist actions) are never consumed here:
            // only `coexist_consume` on the script tick may claim them after a qualifying hold.
            // Compare both keyboard `b.vk` and gamepad `b.pad` so a padded binding resolves
            // through the exact same single-consumption priority as its keyboard half.
            ConsumeLayer::L0 => Action::ALL.iter().copied().any(|a| {
                a.is_l0()
                    && !a.is_coexist()
                    && keymap.binding(a).is_some_and(|b| b.vk == ev.vk || b.pad == ev.vk)
            }),
        };
        if eligible {
            log_consumed(layer, ev.vk);
            return Some(layer);
        }
    }
    None
}

/// All currently bound VKs owned by coexist actions (keyboard `E`, gamepad `PadX`, or the
/// actions' rebound equivalents). Used by the script-tick live path to evaluate every coexist
/// key without duplicating the keymap layout.
pub fn coexist_bound_vks(keymap: &KeyMap) -> Vec<i32> {
    let mut out = Vec::new();
    for &action in &Action::ALL {
        if !action.is_coexist() {
            continue;
        }
        if let Some(b) = keymap.binding(action) {
            if b.vk != 0 && !out.contains(&b.vk) {
                out.push(b.vk);
            }
            if b.pad != 0 && !out.contains(&b.pad) {
                out.push(b.pad);
            }
        }
    }
    out
}

/// Long-press coexistence for `E` / `PadX`: only consume once the hold meets the long-press
/// threshold with a pet or tamable target present; short presses return to native interaction.
pub fn coexist_consume(
    ev: KeyEvent,
    hold_ms: u64,
    threshold_ms: u64,
    target_present: bool,
    layers: &LayerState,
    keymap: &KeyMap,
) -> bool {
    if !ev.down || ev.repeat || !target_present || hold_ms < threshold_ms {
        return false;
    }
    if layers.ui_menu_open
        || layers.interact_menu
        || layers.settings_page
        || layers.editing
        || layers.rebind_capture
    {
        return false;
    }
    let coexists = Action::ALL.iter().copied().any(|action| {
        action.is_coexist()
            && keymap
                .binding(action)
                .is_some_and(|b| b.vk == ev.vk || b.pad == ev.vk)
    });
    if !coexists {
        return false;
    }
    log_consumed(ConsumeLayer::L0, ev.vk);
    true
}

// ---------------------------------------------------------------------------
// Runtime active keymap shared with K9Host::Input without touching pets-host
// ---------------------------------------------------------------------------

use std::sync::{Mutex, OnceLock};

static ACTIVE_KEYMAP: OnceLock<Mutex<KeyMap>> = OnceLock::new();

pub fn active_keymap_slot() -> &'static Mutex<KeyMap> {
    ACTIVE_KEYMAP.get_or_init(|| Mutex::new(KeyMap::default()))
}

/// Install the loaded `[keys]` map; `Input::new()` and subsequent polls read it.
pub fn set_active_keymap(keymap: KeyMap) {
    *active_keymap_slot().lock().unwrap_or_else(|e| e.into_inner()) = keymap;
}

pub fn active_keymap() -> KeyMap {
    active_keymap_slot().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[derive(Clone, Copy, Debug, Default)]
struct KeyState {
    down: bool,
    /// Set by the key thread, taken by the script tick; 0 = nothing new.
    pressed_at: u64,
    /// Timestamp of the press that is still held; 0 = released.
    down_since: u64,
}

/// Runtime key state: one entry per bound VK plus menu-navigation keys, and the VISE queue.
#[derive(Clone, Debug)]
pub struct Input {
    keys: Vec<(i32, KeyState)>,
    running: bool,
    keymap: KeyMap,
    queued: Vec<KeyEvent>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            running: false,
            keymap: active_keymap(),
            queued: Vec::new(),
        }
    }
}

impl Input {
    pub fn new() -> Self {
        Self::default()
    }

    /// Re-read the active keymap (e.g. after a rebind).
    pub fn sync_keymap(&mut self) {
        self.keymap = active_keymap();
    }

    pub fn keymap(&self) -> &KeyMap {
        &self.keymap
    }

    /// True while the key thread owns polling (`g_run`).
    pub fn running(&self) -> bool {
        self.running
    }

    fn state_mut(&mut self, vk: i32) -> &mut KeyState {
        if let Some(i) = self.keys.iter().position(|(k, _)| *k == vk) {
            return &mut self.keys[i].1;
        }
        self.keys.push((vk, KeyState::default()));
        &mut self.keys.last_mut().unwrap().1
    }

    fn state(&self, vk: i32) -> Option<&KeyState> {
        self.keys.iter().find(|(k, _)| *k == vk).map(|(_, s)| s)
    }

    /// `edge(vk)`: true once for a recorded press of `vk` younger than [`K_PRESS_LIVES_MS`].
    pub fn take(&mut self, vk: i32, now_ms: u64) -> bool {
        let Some(i) = self.keys.iter().position(|(k, _)| *k == vk) else {
            return false;
        };
        let at = std::mem::take(&mut self.keys[i].1.pressed_at);
        at != 0 && now_ms.wrapping_sub(at) < K_PRESS_LIVES_MS
    }

    /// Consume the edge for one `Action`: the keyboard VK and the gamepad pseudo-VK of the
    /// same binding are both sampled by [`Input::poll`]; consuming both on one call means one
    /// physical press fires exactly once and never leaves a stale edge for the next tick.
    /// Navigation buttons (`PadA`/`PadB`/D-Pad) are reserved and never drive an L0 action.
    pub fn take_action(&mut self, action: Action, now_ms: u64) -> bool {
        let Some(b) = self.keymap.binding(action) else {
            return false;
        };
        let key = b.vk != 0 && self.take(b.vk, now_ms);
        let pad = b.pad != 0 && !NAV_VKS.contains(&b.pad) && self.take(b.pad, now_ms);
        key || pad
    }

    /// How long `vk` has been held at `now_ms`; 0 when it is up or unknown.
    pub fn held_ms(&self, vk: i32, now_ms: u64) -> u64 {
        let Some(k) = self.state(vk) else { return 0 };
        if !k.down || k.down_since == 0 {
            return 0;
        }
        now_ms.saturating_sub(k.down_since)
    }

    pub fn held_ms_action(&self, action: Action, now_ms: u64) -> u64 {
        match self.keymap.vk(action) {
            Some(vk) => self.held_ms(vk, now_ms),
            None => 0,
        }
    }

    /// Longest hold of the configured coexist keys (default keyboard E, gamepad X).
    pub fn interact_held_ms(&self, now_ms: u64) -> u64 {
        let mut best = 0;
        for &action in &Action::ALL {
            if !action.is_coexist() {
                continue;
            }
            if let Some(b) = self.keymap.binding(action) {
                if b.vk != 0 {
                    best = best.max(self.held_ms(b.vk, now_ms));
                }
                if b.pad != 0 {
                    best = best.max(self.held_ms(b.pad, now_ms));
                }
            }
        }
        best
    }

    /// Clear held state for pad VKs after disconnect, pause, focus loss or pad-up edge so a
    /// gamepad hold timer cannot survive across an input interruption.
    pub fn clear_pad(&mut self, pad_vks: &[i32]) {
        for (vk, k) in &mut self.keys {
            if pad_vks.contains(vk) {
                k.down = false;
                k.pressed_at = 0;
                k.down_since = 0;
            }
        }
    }

    /// `input_discard`: drop presses recorded while the panel or phone app owned the keyboard.
    pub fn discard(&mut self) {
        for (_, k) in &mut self.keys {
            k.pressed_at = 0;
        }
        self.queued.clear();
    }

    /// Enqueue a VISE `register_key` event (window thread: never calls natives, never locks K9).
    pub fn push_event(&mut self, ev: KeyEvent) {
        if !ev.repeat && self.queued.len() < KEY_EVENT_QUEUE_MAX {
            self.queued.push(ev);
        }
    }

    pub fn drain_events(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.queued)
    }

    /// `poll`: sample every bound VK. Outside the game foreground every press and down flag is cleared.
    pub fn poll(&mut self, now_ms: u64, foreground: bool, key_down: &mut dyn FnMut(i32) -> bool) {
        self.sync_keymap();
        if !foreground {
            for (_, k) in &mut self.keys {
                k.down = false;
                k.pressed_at = 0;
                k.down_since = 0;
            }
            return;
        }
        for vk in self.keymap.polled_vks() {
            let d = key_down(vk);
            let k = self.state_mut(vk);
            if d && !k.down {
                k.pressed_at = now_ms;
                k.down_since = now_ms;
            } else if !d {
                k.down_since = 0;
            }
            k.down = d;
        }
    }
}

/// `input_held_ms`: how long `vk` has been held; 0 when up.
pub fn input_held_ms(input: &Input, vk: i32, now_ms: u64) -> u64 {
    input.held_ms(vk, now_ms)
}

/// Hold time of the interact keys (default E / gamepad X) for bonding and reviving.
pub fn input_interact_held_ms(input: &Input, now_ms: u64) -> u64 {
    input.interact_held_ms(now_ms)
}

/// What the input tick calls into: polling, timing, the menu, the pet commands and the watcher.
pub trait Host {
    /// `GetTickCount64`.
    fn now_ms(&mut self) -> u64 {
        0
    }
    /// Hotkeys only while the real game window is foreground.
    fn game_foreground(&mut self) -> bool {
        true
    }
    /// `GetAsyncKeyState(vk) & 0x8000`.
    fn key_down(&mut self, vk: i32) -> bool {
        let _ = vk;
        false
    }
    /// Start the 10 ms key-polling loop. False when no thread could be started; the script tick
    /// then polls itself.
    fn start_key_thread(&mut self) -> bool {
        false
    }
    fn menu_toggle(&mut self) {}
    fn menu_open(&mut self) -> bool {
        false
    }
    fn menu_tick(&mut self) {}
    fn pet_summon_or_dismiss(&mut self) {}
    fn pet_cmd_follow(&mut self) {}
    fn pet_cmd_sit(&mut self) {}
    fn pet_cmd_come(&mut self) {}
    fn pet_cmd_attack(&mut self, aimed_only: bool) {
        let _ = aimed_only;
    }
    fn pet_cmd_play(&mut self) {}
    fn pet_cmd_feed(&mut self) {}
    fn pet_cmd_pet(&mut self) {}
    fn pet_cmd_carry(&mut self) {}
    fn pet_cmd_search(&mut self) {}
    fn pet_toggle_lethal(&mut self) {}
    fn watch_toggle(&mut self) {}
    fn pet_cmd_roam(&mut self) {}
    /// §5.6 飞鸟第一人称共享视野 toggle.
    fn bird_view_toggle(&mut self) {}
    /// §5.6 / §2.5 标记敌人 in bird view / stealth mark.
    fn mark_enemy(&mut self) {}
    /// §5.7 上马 / 下马.
    fn mount_ride(&mut self) {}
    /// §5.7 马鞍包存取界面.
    fn saddle_bag(&mut self) {}
    /// §5.1 递枪.
    fn handover_weapon(&mut self) {}
    /// §5.2 拿包 / 卸包.
    fn carry_bag(&mut self) {}
    /// §5.3 销赃带回.
    fn contraband_bring(&mut self) {}
}

/// The key's log name (`note`), if it is in the 0.1.0 compatibility table.
pub fn key_name(vk: i32) -> Option<&'static str> {
    KEYS.iter().find(|k| k.vk == vk).map(|k| k.name)
}

/// `input_start`: start the key thread once; on failure keys are read by the script tick.
pub fn input_start(input: &mut Input, host: &mut dyn Host) {
    if input.running {
        return;
    }
    input.running = true;
    if !host.start_key_thread() {
        input.running = false;
        log("input: no key thread - keys are read by the script tick");
    }
}

/// `input_stop`.
pub fn input_stop(input: &mut Input) {
    input.running = false;
}

/// `input_take`: true once for each press of a key in the runtime map.
pub fn input_take(input: &mut Input, vk: i32, now_ms: u64) -> bool {
    input.take(vk, now_ms)
}

/// `input_discard`.
pub fn input_discard(input: &mut Input) {
    input.discard();
}

fn edge(input: &mut Input, host: &mut dyn Host, action: Action) -> bool {
    let now = host.now_ms();
    input.take_action(action, now)
}

fn note(name: &str) {
    log(&format!("key {name}")); // sync — must survive a hard crash before the next async flush
}

/// `input_tick`: edge-detect the runtime `KeyMap` and dispatch pet / menu / watcher actions in
/// 0.1.0 order. Reserved navigation keys are handled by the UI layers, not here.
pub fn input_tick(input: &mut Input, host: &mut dyn Host) {
    if !input.running {
        let now = host.now_ms();
        let fg = host.game_foreground();
        input.poll(now, fg, &mut |vk| host.key_down(vk));
    }
    if edge(input, host, Action::MenuToggle) {
        note(Action::MenuToggle.as_str());
        host.menu_toggle();
        log(&format!(
            "menu {} (overlay DrawTextW)",
            if host.menu_open() { "OPEN" } else { "closed" }
        ));
    }
    if edge(input, host, Action::SummonOrDismiss) {
        note(Action::SummonOrDismiss.as_str());
        host.pet_summon_or_dismiss();
    }
    if edge(input, host, Action::Follow) {
        note(Action::Follow.as_str());
        host.pet_cmd_follow();
    }
    if edge(input, host, Action::Sit) {
        note(Action::Sit.as_str());
        host.pet_cmd_sit();
    }
    if edge(input, host, Action::Come) {
        note(Action::Come.as_str());
        host.pet_cmd_come();
    }
    if edge(input, host, Action::Attack) {
        note(Action::Attack.as_str());
        host.pet_cmd_attack(false);
    }
    if edge(input, host, Action::AttackAimed) {
        note(Action::AttackAimed.as_str());
        host.pet_cmd_attack(true);
    }
    if edge(input, host, Action::FollowRelease) {
        note(Action::FollowRelease.as_str());
        host.pet_cmd_follow();
    }
    if edge(input, host, Action::Play) {
        note(Action::Play.as_str());
        host.pet_cmd_play();
    }
    if edge(input, host, Action::Feed) {
        note(Action::Feed.as_str());
        host.pet_cmd_feed();
    }
    if edge(input, host, Action::Pet) {
        note(Action::Pet.as_str());
        host.pet_cmd_pet();
    }
    if edge(input, host, Action::Carry) {
        note(Action::Carry.as_str());
        host.pet_cmd_carry();
    }
    if edge(input, host, Action::Search) {
        note(Action::Search.as_str());
        host.pet_cmd_search();
    }
    if edge(input, host, Action::ToggleLethal) {
        note(Action::ToggleLethal.as_str());
        host.pet_toggle_lethal();
    }
    if edge(input, host, Action::WatchToggle) {
        note(Action::WatchToggle.as_str());
        host.watch_toggle();
    }
    if edge(input, host, Action::Roam) {
        note(Action::Roam.as_str());
        host.pet_cmd_roam();
    }
    if edge(input, host, Action::BirdViewToggle) {
        note(Action::BirdViewToggle.as_str());
        host.bird_view_toggle();
    }
    if edge(input, host, Action::MarkEnemy) {
        note(Action::MarkEnemy.as_str());
        host.mark_enemy();
    }
    if edge(input, host, Action::MountRide) {
        note(Action::MountRide.as_str());
        host.mount_ride();
    }
    if edge(input, host, Action::SaddleBag) {
        note(Action::SaddleBag.as_str());
        host.saddle_bag();
    }
    if edge(input, host, Action::HandoverWeapon) {
        note(Action::HandoverWeapon.as_str());
        host.handover_weapon();
    }
    if edge(input, host, Action::CarryBag) {
        note(Action::CarryBag.as_str());
        host.carry_bag();
    }
    if edge(input, host, Action::ContrabandBring) {
        note(Action::ContrabandBring.as_str());
        host.contraband_bring();
    }
    host.menu_tick();
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        now: u64,
        foreground: bool,
        down: Vec<i32>,
        menu_open: bool,
        toggles: usize,
        calls: Vec<&'static str>,
        thread_ok: bool,
        start_threads: usize,
        key_probes: usize,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                now: 1000,
                foreground: true,
                down: Vec::new(),
                menu_open: false,
                toggles: 0,
                calls: Vec::new(),
                thread_ok: false,
                start_threads: 0,
                key_probes: 0,
            }
        }

        fn press(&mut self, input: &mut Input, _vk: i32, at: u64) {
            self.now = at;
            let fg = self.foreground;
            input.poll(at, fg, &mut |v| self.down.contains(&v));
        }
    }

    impl Host for Fake {
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn game_foreground(&mut self) -> bool {
            self.foreground
        }
        fn key_down(&mut self, vk: i32) -> bool {
            self.key_probes += 1;
            self.down.contains(&vk)
        }
        fn start_key_thread(&mut self) -> bool {
            self.start_threads += 1;
            self.thread_ok
        }
        fn menu_toggle(&mut self) {
            self.toggles += 1;
            self.menu_open = !self.menu_open;
            self.calls.push("menu_toggle");
        }
        fn menu_open(&mut self) -> bool {
            self.menu_open
        }
        fn menu_tick(&mut self) {
            self.calls.push("menu_tick");
        }
        fn pet_summon_or_dismiss(&mut self) {
            self.calls.push("summon_or_dismiss");
        }
        fn pet_cmd_follow(&mut self) {
            self.calls.push("cmd_follow");
        }
        fn pet_cmd_sit(&mut self) {
            self.calls.push("cmd_sit");
        }
        fn pet_cmd_come(&mut self) {
            self.calls.push("cmd_come");
        }
        fn pet_cmd_attack(&mut self, aimed_only: bool) {
            self.calls.push(if aimed_only { "cmd_attack_aimed" } else { "cmd_attack" });
        }
        fn pet_cmd_play(&mut self) {
            self.calls.push("cmd_play");
        }
        fn pet_cmd_feed(&mut self) {
            self.calls.push("cmd_feed");
        }
        fn pet_cmd_pet(&mut self) {
            self.calls.push("cmd_pet");
        }
        fn pet_cmd_carry(&mut self) {
            self.calls.push("cmd_carry");
        }
        fn pet_cmd_search(&mut self) {
            self.calls.push("cmd_search");
        }
        fn pet_toggle_lethal(&mut self) {
            self.calls.push("toggle_lethal");
        }
        fn watch_toggle(&mut self) {
            self.calls.push("watch_toggle");
        }
        fn pet_cmd_roam(&mut self) {
            self.calls.push("cmd_roam");
        }
        fn bird_view_toggle(&mut self) {
            self.calls.push("bird_view");
        }
        fn mark_enemy(&mut self) {
            self.calls.push("mark_enemy");
        }
        fn mount_ride(&mut self) {
            self.calls.push("mount_ride");
        }
        fn saddle_bag(&mut self) {
            self.calls.push("saddle_bag");
        }
        fn handover_weapon(&mut self) {
            self.calls.push("handover_weapon");
        }
        fn carry_bag(&mut self) {
            self.calls.push("carry_bag");
        }
        fn contraband_bring(&mut self) {
            self.calls.push("contraband_bring");
        }
    }

    #[test]
    fn key_table_matches_input_cpp() {
        let expected = [
            (VK_F6, "F6"),
            (VK_LEFT, "Left"),
            (VK_RIGHT, "Right"),
            (VK_UP, "Up"),
            (VK_DOWN, "Down"),
            (VK_RETURN, "Enter"),
            (VK_ESCAPE, "Esc"),
            (VK_NUMPAD0, "Num0"),
            (VK_NUMPAD1, "Num1"),
            (VK_NUMPAD2, "Num2"),
            (VK_NUMPAD3, "Num3"),
            (VK_NUMPAD4, "Num4"),
            (VK_NUMPAD5, "Num5"),
            (VK_NUMPAD6, "Num6"),
            (VK_NUMPAD7, "Num7"),
            (VK_NUMPAD8, "Num8"),
            (VK_NUMPAD9, "Num9"),
            (VK_XBUTTON2, "Mouse5"),
            (VK_XBUTTON1, "Mouse4"),
            (VK_ADD, "NumPlus"),
            (VK_SUBTRACT, "NumMinus"),
            (VK_DECIMAL, "NumDot"),
            (VK_V, "V"),
            (VK_E, "E"),
            (VK_PAD_X, "PadX"),
        ];
        assert_eq!(KEYS.len(), expected.len());
        assert_eq!(KEY_COUNT, 25);
        for (i, (vk, name)) in expected.iter().enumerate() {
            assert_eq!(KEYS[i].vk, *vk, "vk at {i}");
            assert_eq!(KEYS[i].name, *name, "name at {i}");
            assert_eq!(key_name(*vk), Some(*name), "name for {vk}");
        }
        assert_eq!(VK_F6, 0x75);
        assert_eq!(VK_V, b'V' as i32);
        assert_eq!(key_name(0x1234), None);
    }

    #[test]
    fn menu_toggle_defaults_to_m_and_esc_closes_only_when_open() {
        let mut input = Input::new();
        let mut f = Fake::new();
        let menu_vk = input.keymap().vk(Action::MenuToggle).unwrap();
        assert_eq!(menu_vk, b'M' as i32);
        assert_ne!(menu_vk, VK_F6);

        // Esc while closed is swallowed by the UI layer, not by input_tick.
        f.down = vec![VK_ESCAPE];
        f.press(&mut input, VK_ESCAPE, 1000);
        f.now = 1000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.toggles, 0);
        assert_eq!(f.calls, vec!["menu_tick"]);

        // M opens the menu and calls menu_tick at the end of the same tick.
        f.calls.clear();
        f.down = vec![menu_vk];
        f.press(&mut input, menu_vk, 1100);
        f.now = 1100;
        input_tick(&mut input, &mut f);
        assert_eq!(f.toggles, 1);
        assert!(f.menu_open);
        assert_eq!(f.calls, vec!["menu_toggle", "menu_tick"]);

        // Presses are consumed once.
        f.calls.clear();
        f.now = 1250;
        input_tick(&mut input, &mut f);
        assert_eq!(f.toggles, 1);
        assert_eq!(f.calls, vec!["menu_tick"]);
    }

    #[test]
    fn all_hotkeys_dispatch_in_cpp_order() {
        let mut input = Input::new();
        let mut f = Fake::new();
        let pressed = [
            Action::SummonOrDismiss,
            Action::Follow,
            Action::Sit,
            Action::Come,
            Action::Attack,
            Action::AttackAimed,
            Action::FollowRelease,
            Action::Play,
            Action::Feed,
            Action::Pet,
            Action::Carry,
            Action::Search,
            Action::ToggleLethal,
            Action::WatchToggle,
            Action::Roam,
        ];
        let vks: Vec<i32> = pressed.iter().map(|a| input.keymap().vk(*a).unwrap()).collect();
        // Give the keys to the host in reverse so the dispatch order comes from input_tick.
        f.down = vks.iter().rev().copied().collect();
        f.now = 5000;
        input_tick(&mut input, &mut f);
        assert_eq!(
            f.calls,
            vec![
                "summon_or_dismiss",
                "cmd_follow",
                "cmd_sit",
                "cmd_come",
                "cmd_attack",
                "cmd_attack_aimed",
                "cmd_follow",
                "cmd_play",
                "cmd_feed",
                "cmd_pet",
                "cmd_carry",
                "cmd_search",
                "toggle_lethal",
                "watch_toggle",
                "cmd_roam",
                "menu_tick",
            ]
        );

        // Keys still held: down is already true, so no new edges fire.
        f.calls.clear();
        f.now = 6000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);
    }

    #[test]
    fn enhanced_hotkeys_dispatch_once_per_press_in_order() {
        let mut input = Input::new();
        let mut f = Fake::new();
        let pressed = [
            Action::BirdViewToggle,
            Action::MarkEnemy,
            Action::MountRide,
            Action::SaddleBag,
            Action::HandoverWeapon,
            Action::CarryBag,
            Action::ContrabandBring,
        ];
        let vks: Vec<i32> = pressed.iter().map(|a| input.keymap().vk(*a).unwrap()).collect();
        f.down = vks.iter().rev().copied().collect();
        f.now = 5000;
        input_tick(&mut input, &mut f);
        assert_eq!(
            f.calls,
            vec![
                "bird_view",
                "mark_enemy",
                "mount_ride",
                "saddle_bag",
                "handover_weapon",
                "carry_bag",
                "contraband_bring",
                "menu_tick",
            ]
        );

        // Still held: no new edges.
        f.calls.clear();
        f.now = 6000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);
    }

    #[test]
    fn edge_is_once_per_press_and_lives_1500ms() {
        let mut input = Input::new();
        let mut f = Fake::new();
        f.down = vec![VK_NUMPAD1];
        f.press(&mut input, VK_NUMPAD1, 1000);
        assert!(input_take(&mut input, VK_NUMPAD1, 1000));
        assert!(!input_take(&mut input, VK_NUMPAD1, 1001), "edge taken once");
        assert!(!input_take(&mut input, VK_NUMPAD2, 1001), "unknown key never fires");

        // Released and pressed again: a fresh edge.
        f.down.clear();
        f.press(&mut input, VK_NUMPAD1, 1100);
        f.down = vec![VK_NUMPAD1];
        f.press(&mut input, VK_NUMPAD1, 1200);
        assert!(input_take(&mut input, VK_NUMPAD1, 1300));
        assert!(!input_take(&mut input, VK_NUMPAD1, 1301));

        // Exact lifetime boundary: younger than 1500 ms counts, 1500 ms does not.
        f.down.clear();
        f.press(&mut input, VK_NUMPAD1, 1900);
        f.down = vec![VK_NUMPAD1];
        f.press(&mut input, VK_NUMPAD1, 2000);
        assert!(input_take(&mut input, VK_NUMPAD1, 3499));
        f.down.clear();
        f.press(&mut input, VK_NUMPAD1, 3900);
        f.down = vec![VK_NUMPAD1];
        f.press(&mut input, VK_NUMPAD1, 4000);
        assert!(!input_take(&mut input, VK_NUMPAD1, 5500), "1500 ms old is dropped");
        assert!(!input_take(&mut input, VK_NUMPAD1, 5501));

        // Tick-level expiry: a press recorded long ago does not dispatch.
        f.calls.clear();
        f.down = vec![VK_NUMPAD2];
        f.press(&mut input, VK_NUMPAD2, 6000);
        f.now = 7500;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);
        f.down.clear();
        f.press(&mut input, VK_NUMPAD2, 7900);
        f.down = vec![VK_NUMPAD2];
        f.press(&mut input, VK_NUMPAD2, 8000);
        f.now = 9499;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick", "cmd_sit", "menu_tick"]);
    }

    #[test]
    fn foreground_loss_clears_presses_and_down() {
        let mut input = Input::new();
        let mut f = Fake::new();
        f.down = vec![VK_NUMPAD3];
        f.press(&mut input, VK_NUMPAD3, 1000);

        f.foreground = false;
        f.now = 1010;
        input.poll(1010, false, &mut |v| f.down.contains(&v));
        f.now = 1020;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);

        f.foreground = true;
        f.down = vec![VK_NUMPAD3];
        f.now = 1030;
        let fg = f.foreground;
        input.poll(1030, fg, &mut |v| f.down.contains(&v));
        f.now = 1040;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick", "cmd_come", "menu_tick"]);
    }

    #[test]
    fn discard_drops_pending_presses_without_clearing_hold() {
        let mut input = Input::new();
        let mut f = Fake::new();
        f.down = vec![VK_NUMPAD4];
        f.press(&mut input, VK_NUMPAD4, 1000);
        input_discard(&mut input);
        f.press(&mut input, VK_NUMPAD4, 1010);
        f.now = 1020;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);

        f.down.clear();
        f.press(&mut input, VK_NUMPAD4, 1030);
        f.down = vec![VK_NUMPAD4];
        f.press(&mut input, VK_NUMPAD4, 1040);
        f.now = 1040;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick", "cmd_attack", "menu_tick"]);
    }

    #[test]
    fn hold_time_tracks_e_and_gamepad_x() {
        let mut input = Input::new();
        let mut f = Fake::new();
        assert_eq!(input_held_ms(&input, VK_E, 1000), 0, "not held yet");

        f.down = vec![VK_E];
        f.press(&mut input, VK_E, 1000);
        assert_eq!(input_held_ms(&input, VK_E, 1000), 0);
        assert_eq!(input_held_ms(&input, VK_E, 1599), 599);
        assert_eq!(input_interact_held_ms(&input, 1600), 600);
        assert_eq!(input_held_ms(&input, VK_PAD_X, 1600), 0);

        f.down.clear();
        f.press(&mut input, VK_E, 1700);
        assert_eq!(input_held_ms(&input, VK_E, 1700), 0);
        assert_eq!(input_interact_held_ms(&input, 1750), 0);

        f.down = vec![VK_PAD_X];
        f.press(&mut input, VK_PAD_X, 2000);
        assert_eq!(input_held_ms(&input, VK_PAD_X, 2000), 0);
        assert_eq!(input_interact_held_ms(&input, 2500), 500);
        assert_eq!(input_held_ms(&input, VK_E, 2500), 0);

        f.foreground = false;
        f.now = 2600;
        input.poll(2600, false, &mut |v| f.down.contains(&v));
        assert_eq!(input_interact_held_ms(&input, 2600), 0);
        assert_eq!(input_held_ms(&input, 0x1234, 2600), 0, "unknown key");
    }

    #[test]
    fn start_thread_fallback_and_stop() {
        let mut input = Input::new();
        let mut f = Fake::new();
        input_start(&mut input, &mut f);
        assert!(!input.running());
        assert_eq!(f.start_threads, 1);

        f.down = vec![VK_NUMPAD1];
        f.now = 1100;
        let probes = f.key_probes;
        input_tick(&mut input, &mut f);
        assert!(f.key_probes > probes, "script tick polled the keys");
        assert_eq!(f.calls, vec!["cmd_follow", "menu_tick"]);

        let mut input2 = Input::new();
        f.thread_ok = true;
        input_start(&mut input2, &mut f);
        assert!(input2.running());
        assert_eq!(f.start_threads, 2);
        input_start(&mut input2, &mut f);
        assert_eq!(f.start_threads, 2);
        let probes = f.key_probes;
        f.down = vec![VK_NUMPAD1];
        f.now = 1200;
        input_tick(&mut input2, &mut f);
        assert_eq!(f.key_probes, probes, "tick does not poll when the thread runs");
        assert_eq!(f.calls, vec!["cmd_follow", "menu_tick", "menu_tick"]);

        input_stop(&mut input2);
        assert!(!input2.running());
        input_tick(&mut input2, &mut f);
        assert!(f.key_probes > probes, "fallback polling resumes after stop");
    }

    // -----------------------------------------------------------------------
 // : two-level reserved keys, rebind/conflict, consume priority, coexist
    // -----------------------------------------------------------------------

    fn ev(vk: i32) -> KeyEvent {
        KeyEvent { vk, down: true, repeat: false, mods: 0 }
    }

    #[test]
    fn reserved_absolute_keys_are_data_driven_and_blocked() {
        let mut km = KeyMap::default();
        for &vk in DEFAULT_RESERVED_VKS {
            assert!(km.is_reserved_for(Action::Follow, vk), "reserved vk={vk}");
            assert!(km.rebind(Action::Follow, vk) == Err(RebindError::Reserved), "vk={vk}");
        }
        assert_eq!(km.vk(Action::MenuToggle), Some(b'M' as i32));
        assert_eq!(km.vk(Action::SettingsInsert), None, "Insert/Delete unbound");
        assert_eq!(KM_F9, 120);
        assert_eq!(KM_INSERT, 45);
    }

    const KM_F9: i32 = VK_F9;
    const KM_INSERT: i32 = VK_INSERT;

    #[test]
    fn coexist_e_padx_defaults_and_long_press_only() {
        let mut km = KeyMap::default();
        let b = km.binding(Action::BondRevive).unwrap();
        assert_eq!(b.vk, VK_E);
        assert_eq!(b.pad, VK_PAD_X);
        let w = km.binding(Action::WildCalm).unwrap();
        assert_eq!(w.vk, VK_E);
        assert_eq!(w.pad, VK_PAD_X);
        // E reserved for non-coexist actions; coexist actions may share E.
        assert_eq!(km.rebind(Action::Follow, VK_E), Err(RebindError::Reserved));
        assert_eq!(km.rebind(Action::BondRevive, VK_E), Ok(()));
        assert_eq!(km.rebind(Action::WildCalm, VK_E), Ok(()));
        // Rebinding coexist action away from E is allowed (free key K).
        assert_eq!(km.rebind(Action::BondRevive, b'K' as i32), Ok(()));
        assert_eq!(km.vk(Action::BondRevive), Some(b'K' as i32));

        let km = KeyMap::default();
        let layers = LayerState::default();
        // Short press returns to native interaction.
        assert!(!coexist_consume(ev(VK_E), 200, 900, true, &layers, &km));
        // Long press with no target returns to native.
        assert!(!coexist_consume(ev(VK_E), 900, 900, false, &layers, &km));
        // Long press with target and no menu consumes.
        assert!(coexist_consume(ev(VK_E), 950, 900, true, &layers, &km));
        // Native UI menu suppresses coexistence.
        let ui = LayerState { ui_menu_open: true, ..Default::default() };
        assert!(!coexist_consume(ev(VK_E), 950, 900, true, &ui, &km));
        // Same for gamepad X.
        assert!(coexist_consume(ev(VK_PAD_X), 950, 900, true, &layers, &km));
    }

    #[test]
    fn rebind_conflict_detection_and_restore_defaults() {
        let mut km = KeyMap::default();
        assert_eq!(km.rebind(Action::Follow, b'K' as i32), Ok(()));
        assert_eq!(km.vk(Action::Follow), Some(b'K' as i32));
        assert_eq!(
            km.rebind(Action::Sit, b'K' as i32),
            Err(RebindError::Conflict(Action::Follow))
        );
        km.restore_defaults();
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert_eq!(km.vk(Action::Sit), Some(VK_NUMPAD2));
        assert_eq!(km.vk(Action::MenuToggle), Some(b'M' as i32));
        assert!(!km.legacy_f6());
    }

    #[test]
    fn legacy_f6_opt_in_is_explicit() {
        let mut km = KeyMap::default();
        assert_eq!(km.rebind(Action::MenuToggle, VK_F6), Err(RebindError::Reserved));
        km.restore_legacy_f6();
        assert!(km.legacy_f6());
        assert_eq!(km.vk(Action::MenuToggle), Some(VK_F6));
        assert_eq!(km.rebind(Action::MenuToggle, VK_F6), Ok(()));
        km.restore_defaults();
        assert_eq!(km.vk(Action::MenuToggle), Some(b'M' as i32));
        assert!(!km.legacy_f6());
    }

    #[test]
    fn keymap_ini_and_json_roundtrip() {
        let mut km = KeyMap::default();
        km.rebind(Action::Follow, b'K' as i32).unwrap();
        let text = km.to_ini_lines();
        assert!(text.starts_with("[keys]\n"));
        assert!(text.contains(&format!("bond_revive={}", VK_E)));
        assert!(text.contains(&format!("wild_calm={}", VK_E)));
        let mut loaded = KeyMap::default();
        loaded.load_from_pairs(
            text.lines()
                .skip(1)
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string())),
        );
        assert_eq!(loaded.vk(Action::Follow), Some(b'K' as i32));
        assert_eq!(loaded.vk(Action::BondRevive), Some(VK_E));
        assert_eq!(loaded.vk(Action::WildCalm), Some(VK_E));
        let json = loaded.to_json();
        assert!(json.contains("\"schema_version\":1,\"reserved\":{\"absolute_vk\":["));
        assert!(json.contains("\"coexist_vk\":[69,197]}"));
        assert!(json.contains(
            "{\"action\":\"bond_revive\",\"default_vk\":69,\"default_pad\":197,\"coexist\":true}"
        ));
        assert!(json.contains(
            "{\"action\":\"wild_calm\",\"default_vk\":69,\"default_pad\":197,\"coexist\":true}"
        ));
        assert!(!json.contains("\"legacy_f6\""));
    }

    #[test]
    fn legacy_f6_survives_ini_write_and_reload() {
        let mut km = KeyMap::default();
        km.restore_legacy_f6();
        assert!(km.legacy_f6());
        assert_eq!(km.vk(Action::MenuToggle), Some(VK_F6));
        let text = km.to_ini_lines();
        assert!(text.contains(&format!("{}={}", Action::MenuToggle.as_str(), VK_F6)));
        assert!(text.contains("legacy_f6=1"));
        let mut reloaded = KeyMap::default();
        reloaded.load_from_pairs(
            text.lines()
                .skip(1)
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string())),
        );
        assert!(reloaded.legacy_f6());
        assert_eq!(reloaded.vk(Action::MenuToggle), Some(VK_F6));
        // Also when `legacy_f6` appears after the actions (legacy INI order).
        let mut reversed = KeyMap::default();
        reversed.load_from_pairs([
            (Action::MenuToggle.as_str(), "117"),
            ("legacy_f6", "1"),
        ]);
        assert_eq!(reversed.vk(Action::MenuToggle), Some(VK_F6));
        // And when `legacy_f6=1` is present without an explicit `menu_toggle` row.
        let mut minimal = KeyMap::default();
        minimal.load_from_pairs([("legacy_f6", "1")]);
        assert_eq!(minimal.vk(Action::MenuToggle), Some(VK_F6));
    }

    #[test]
    fn ini_reserved_cannot_shrink_absolute_table_and_rebind_checks_vk_range() {
        let mut km = KeyMap::default();
        km.load_from_pairs([
            ("reserved", "1"),
            ("legacy_f6", "1"),
            (Action::SummonOrDismiss.as_str(), "117"),
            (Action::Follow.as_str(), "120"),
            (Action::Sit.as_str(), "45"),
            (Action::Come.as_str(), "81"),
        ]);
        for &vk in DEFAULT_RESERVED_VKS {
            assert!(km.reserved().contains(&vk), "absolute reserved vk={vk} lost");
        }
        // F6 is reserved except for the explicit MenuToggle legacy opt-in.
        assert_eq!(km.vk(Action::MenuToggle), Some(VK_F6));
        assert_eq!(km.rebind(Action::SummonOrDismiss, VK_F6), Err(RebindError::Reserved));
        assert_eq!(km.vk(Action::SummonOrDismiss), Some(VK_NUMPAD0));
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert_eq!(km.vk(Action::Sit), Some(VK_NUMPAD2));
        assert_eq!(km.vk(Action::Come), Some(VK_NUMPAD3));
        assert_eq!(km.rebind(Action::Follow, VK_F9), Err(RebindError::Reserved));
        assert_eq!(km.rebind(Action::Follow, VK_INSERT), Err(RebindError::Reserved));
        assert_eq!(km.rebind(Action::Follow, b'Q' as i32), Err(RebindError::Reserved));
        // VK codes are 8-bit; out-of-range values are Invalid, never silently accepted.
        assert_eq!(km.rebind(Action::Follow, 0), Err(RebindError::Invalid));
        assert_eq!(km.rebind(Action::Follow, -1), Err(RebindError::Invalid));
        assert_eq!(km.rebind(Action::Follow, 256), Err(RebindError::Invalid));
    }

    #[test]
    fn consume_priority_is_strict_single_winner() {
        let km = KeyMap::default();
        let all = LayerState {
            rebind_capture: true,
            editing: true,
            interact_menu: true,
            settings_page: true,
            ui_menu_open: false,
        };
        assert_eq!(
            consume_layer(ev(VK_NUMPAD1), &all, &km),
            Some(ConsumeLayer::RebindCapture)
        );
        let no_capture = LayerState { rebind_capture: false, ..all };
        assert_eq!(consume_layer(ev(VK_NUMPAD1), &no_capture, &km), Some(ConsumeLayer::Edit));
        let no_edit = LayerState { editing: false, settings_page: false, ..no_capture };
        assert_eq!(
            consume_layer(ev(VK_NUMPAD1), &no_edit, &km),
            Some(ConsumeLayer::InteractMenu)
        );
        let no_interact = LayerState { interact_menu: false, ..no_edit };
        assert_eq!(consume_layer(ev(VK_NUMPAD1), &no_interact, &km), Some(ConsumeLayer::L0));
        let settings_only = LayerState { settings_page: true, ..no_interact };
        assert_eq!(
            consume_layer(ev(VK_NUMPAD1), &settings_only, &km),
            Some(ConsumeLayer::SettingsPage)
        );
        let l0_only = no_interact;
        // Game-only keys are never consumed.
        assert_eq!(consume_layer(ev(b'G' as i32), &l0_only, &km), None);
        // Repeat and key-up events are never consumed.
        assert_eq!(
            consume_layer(KeyEvent { vk: VK_NUMPAD1, down: true, repeat: true, mods: 0 }, &l0_only, &km),
            None
        );
        assert_eq!(
            consume_layer(KeyEvent { vk: VK_NUMPAD1, down: false, repeat: false, mods: 0 }, &l0_only, &km),
            None
        );
    }

    #[test]
    fn menu_open_suppresses_l0_and_l1() {
        let km = KeyMap::default();
        let ui = LayerState { ui_menu_open: true, ..Default::default() };
        assert_eq!(consume_layer(ev(VK_NUMPAD1), &ui, &km), None);
        assert_eq!(consume_layer(ev(VK_E), &ui, &km), None);
        assert_eq!(consume_layer(ev(b'M' as i32), &ui, &km), None);
        // Settings/capture layers still own their keys while native menu is open.
        let settings = LayerState { settings_page: true, ui_menu_open: true, ..Default::default() };
        assert_eq!(consume_layer(ev(VK_NUMPAD1), &settings, &km), Some(ConsumeLayer::SettingsPage));
    }

    #[test]
    fn insert_delete_and_enter_a_single_consumption() {
        let km = KeyMap::default();
        // Insert / Delete are reserved and unbound: neither is L0 nor menu-toggle.
        assert_eq!(consume_layer(ev(VK_INSERT), &LayerState::default(), &km), None);
        assert_eq!(consume_layer(ev(VK_DELETE), &LayerState::default(), &km), None);
        assert_eq!(km.action_for_vk(VK_INSERT), None);
        assert_eq!(km.action_for_vk(VK_DELETE), None);
        // Enter / PadA are navigation keys, consumed once by the active UI layer.
        let settings = LayerState { settings_page: true, ..Default::default() };
        assert_eq!(consume_layer(ev(VK_RETURN), &settings, &km), Some(ConsumeLayer::SettingsPage));
        assert_eq!(consume_layer(ev(VK_PAD_A), &settings, &km), Some(ConsumeLayer::SettingsPage));
        let interact = LayerState { interact_menu: true, ..Default::default() };
        assert_eq!(consume_layer(ev(VK_RETURN), &interact, &km), Some(ConsumeLayer::InteractMenu));
        assert_eq!(consume_layer(ev(VK_PAD_A), &interact, &km), Some(ConsumeLayer::InteractMenu));
    }

    #[test]
    fn queued_vise_events_filter_repeat_and_drain_once() {
        let mut input = Input::new();
        input.push_event(ev(VK_NUMPAD1));
        input.push_event(KeyEvent { vk: VK_NUMPAD1, down: true, repeat: true, mods: 0 });
        assert_eq!(input.drain_events(), vec![ev(VK_NUMPAD1)]);
        assert!(input.drain_events().is_empty());
        for i in 0..KEY_EVENT_QUEUE_MAX + 4 {
            input.push_event(ev(VK_NUMPAD1 + i as i32));
        }
        assert_eq!(input.drain_events().len(), KEY_EVENT_QUEUE_MAX);
    }

    #[test]
    fn coexist_keys_are_excluded_from_consume_layer_l0() {
        let km = KeyMap::default();
        let l0 = LayerState::default();
        // Short E / PadX belong to native interaction, not to L0 consumption on key-down edge.
        assert_eq!(consume_layer(ev(VK_E), &l0, &km), None);
        assert_eq!(consume_layer(ev(VK_PAD_X), &l0, &km), None);
        assert_eq!(coexist_bound_vks(&km), vec![VK_E, VK_PAD_X]);
        // Higher PETs layers may still own the coexist key while active.
        let settings = LayerState { settings_page: true, ..Default::default() };
        assert_eq!(consume_layer(ev(VK_E), &settings, &km), Some(ConsumeLayer::SettingsPage));
        // A rebound coexist action follows the key into the coexist path, never raw L0.
        let mut rebound = KeyMap::default();
        rebound.rebind(Action::BondRevive, b'K' as i32).unwrap();
        assert_eq!(consume_layer(ev(b'K' as i32), &l0, &rebound), None);
        assert!(coexist_bound_vks(&rebound).contains(&(b'K' as i32)));
    }

    #[test]
    fn keymap_defaults_carry_the_single_gamepad_table_from_config() {
        let km = KeyMap::default();
        // config/gamepad.json default_bindings: menu_toggle -> LB; remaining hashed non-nav
        // buttons Y, RB go to the first L0 actions in Action order.
        assert_eq!(km.pad(Action::MenuToggle), Some(VK_PAD_LB));
        assert_eq!(km.pad(Action::SummonOrDismiss), Some(VK_PAD_Y));
        assert_eq!(km.pad(Action::Follow), Some(VK_PAD_RB));
        assert_eq!(km.pad(Action::Sit), None, "no hashed free button left");
        assert_eq!(km.pad(Action::BondRevive), Some(VK_PAD_X));
        assert_eq!(km.pad(Action::WildCalm), Some(VK_PAD_X));
        assert_eq!(km.action_for_pad(VK_PAD_LB), Some(Action::MenuToggle));
        assert_eq!(km.action_for_pad(VK_PAD_RB), Some(Action::Follow));
        // Every bound pad VK is polled alongside the keyboard VKs.
        let polled = km.polled_vks();
        assert!(polled.contains(&VK_PAD_LB));
        assert!(polled.contains(&VK_PAD_RB));
        assert!(polled.contains(&VK_PAD_X));
        // No default pad is ever a reserved navigation button.
        for &action in &Action::ALL {
            if let Some(pad) = km.pad(action) {
                assert!(!NAV_VKS.contains(&pad), "action {} pad {}", action.as_str(), pad);
            }
        }
        // rebind_pad still enforces the reserved/conflict rules on the unified map.
        let mut km = km;
        assert_eq!(km.rebind_pad(Action::Sit, VK_PAD_A), Err(RebindError::Reserved));
        assert_eq!(km.rebind_pad(Action::Sit, VK_PAD_DUP), Err(RebindError::Reserved));
        assert_eq!(km.rebind_pad(Action::Sit, VK_PAD_RB), Err(RebindError::Conflict(Action::Follow)));
        assert_eq!(km.rebind_pad(Action::Sit, VK_PAD_X), Err(RebindError::Conflict(Action::BondRevive)));
        assert_eq!(km.rebind_pad(Action::Sit, VK_PAD_LT), Ok(()));
        assert_eq!(km.pad(Action::Sit), Some(VK_PAD_LT));
    }

    #[test]
    fn keymap_parses_and_persists_the_gamepad_half_of_keys_rows() {
        let mut km = KeyMap::default();
        km.load_from_pairs([
            (Action::Follow.as_str(), format!("{},{}", VK_NUMPAD1, VK_PAD_RT)),
            (Action::Sit.as_str(), format!("{},{}", VK_NUMPAD2, VK_PAD_LT)),
        ]);
        assert_eq!(km.vk(Action::Follow), Some(VK_NUMPAD1));
        assert_eq!(km.binding(Action::Follow).unwrap().pad, VK_PAD_RT);
        assert_eq!(km.binding(Action::Sit).unwrap().pad, VK_PAD_LT);
        // Written back with the pad half and reloaded identically.
        let text = km.to_ini_lines();
        assert!(text.contains(&format!("follow={},{}", VK_NUMPAD1, VK_PAD_RT)));
        assert!(text.contains(&format!("sit={},{}", VK_NUMPAD2, VK_PAD_LT)));
        let mut reloaded = KeyMap::default();
        reloaded.load_from_pairs(
            text.lines().skip(1).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())),
        );
        assert_eq!(reloaded.binding(Action::Follow).unwrap().pad, VK_PAD_RT);
        assert_eq!(reloaded.binding(Action::Sit).unwrap().pad, VK_PAD_LT);
        assert_eq!(reloaded.binding(Action::BondRevive).unwrap().pad, VK_PAD_X);
        // The polled bindings include the pad half (K9Host pad bit follows it).
        assert!(reloaded.polled_vks().contains(&VK_PAD_RT));
    }

    #[test]
    fn keymap_pad_rebind_is_independent_validated_and_conflict_checked() {
        let mut km = KeyMap::default();
        assert_eq!(km.pad(Action::Follow), Some(VK_PAD_RB));
        // Keyboard rebind keeps the gamepad half untouched.
        km.rebind_pad(Action::Sit, VK_PAD_LT).unwrap();
        km.rebind(Action::Follow, b'K' as i32).unwrap();
        assert_eq!(km.vk(Action::Follow), Some(b'K' as i32));
        assert_eq!(km.binding(Action::Follow).unwrap().pad, VK_PAD_RB);
        assert_eq!(km.pad(Action::Sit), Some(VK_PAD_LT));
        // Reserved navigation buttons and unknown codes are refused.
        assert_eq!(km.rebind_pad(Action::Follow, VK_PAD_A), Err(RebindError::Reserved));
        assert_eq!(km.rebind_pad(Action::Follow, VK_PAD_B), Err(RebindError::Reserved));
        assert_eq!(km.rebind_pad(Action::Follow, VK_PAD_DUP), Err(RebindError::Reserved));
        // PadX belongs to the coexist pair; another action may not take it.
        assert_eq!(
            km.rebind_pad(Action::Follow, VK_PAD_X),
            Err(RebindError::Conflict(Action::BondRevive))
        );
        assert_eq!(km.rebind_pad(Action::Follow, 42), Err(RebindError::Invalid));
        assert_eq!(km.rebind_pad(Action::SettingsInsert, VK_PAD_RT), Err(RebindError::Invalid));
        // Conflict with another action's button; coexist actions may share PadX.
        assert_eq!(
            km.rebind_pad(Action::Come, VK_PAD_RB),
            Err(RebindError::Conflict(Action::Follow))
        );
        assert_eq!(km.action_for_pad(VK_PAD_RB), Some(Action::Follow));
        assert_eq!(km.rebind_pad(Action::BondRevive, VK_PAD_X), Ok(()));
        assert_eq!(km.rebind_pad(Action::WildCalm, VK_PAD_X), Ok(()));
        // 0 unbinds the pad half only; the keyboard VK stays.
        assert_eq!(km.rebind_pad(Action::Sit, 0), Ok(()));
        assert_eq!(km.binding(Action::Sit).unwrap().pad, 0);
        assert_eq!(km.vk(Action::Sit), Some(VK_NUMPAD2));
        // Pad bindings are polled and consumed like their keyboard half.
        let pad_ev = KeyEvent { vk: VK_PAD_RB, down: true, repeat: false, mods: 0 };
        assert_eq!(consume_layer(pad_ev, &LayerState::default(), &km), Some(ConsumeLayer::L0));
    }

    #[test]
    fn pad_edge_drives_take_action_once_and_fires_the_host_callback() {
        let mut input = Input::new();
        let mut f = Fake::new();
        let km = input.keymap().clone();
        let pad = km.pad(Action::Follow).expect("Follow has a default pad");
        assert_eq!(pad, VK_PAD_RB);
        // A single pad press: poll records one edge, take_action consumes it exactly once.
        f.down = vec![pad];
        f.now = 1000;
        let fg = f.foreground;
        input.poll(1000, fg, &mut |v| f.down.contains(&v));
        assert!(input.take_action(Action::Follow, 1000));
        assert!(!input.take_action(Action::Follow, 1001), "edge fires once per press");
        // Released: no new edge; held tick does not re-fire.
        f.down.clear();
        input.poll(1100, fg, &mut |v| f.down.contains(&v));
        assert!(!input.take_action(Action::Follow, 1100));
        // Full tick path: one press -> corresponding host callback once, not on hold, again after release.
        let mut input = Input::new();
        f.calls.clear();
        f.down = vec![pad];
        f.now = 2000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["cmd_follow", "menu_tick"]);
        f.calls.clear();
        f.now = 2100;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"], "still held: no repeat");
        f.calls.clear();
        f.down.clear();
        f.now = 2200;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);
        // Release + fresh press fires again exactly once.
        f.calls.clear();
        f.down = vec![pad];
        f.now = 2300;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["cmd_follow", "menu_tick"]);
        // Navigation pad VKs never drive an action by themselves.
        let mut input = Input::new();
        let mut f = Fake::new();
        f.down = vec![VK_PAD_DUP, VK_PAD_A, VK_PAD_B];
        f.now = 3000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["menu_tick"]);
        // Keyboard path is unchanged: the keyboard VK still fires the same action.
        let mut input = Input::new();
        let kb = input.keymap().vk(Action::Sit).unwrap();
        let mut f = Fake::new();
        f.down = vec![kb];
        f.now = 4000;
        input_tick(&mut input, &mut f);
        assert_eq!(f.calls, vec!["cmd_sit", "menu_tick"]);
    }
}
