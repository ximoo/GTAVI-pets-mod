//! Gamepad full-chain normalization over script-tick `PAD::*` polling (§3.7).
//!
//! VISE C ABI exposes a keyboard-only global callback; there is no independent gamepad
//! callback. The host adapter therefore polls declared `PAD::*` natives on the script tick
//! only (never from `on_key`, `register_hud` or `DllMain`). This module owns the pure,
//! offline-testable half: data-driven thresholds from `config/gamepad.json`, device state,
//! per-key hold timing, single-consumption priority through [`input::consume_layer`],
//! L1/L2/3D-preview navigation, `E`/`PadX` coexist long-press timing and independent
//! gamepad rebinding with conflict detection.
//!
//! Authoritative control action hashes (build 1.0.2.1; the game's control names are joaat32 of
//! their `INPUT_*` names, `VISE scripts/lib/ui_kit_game.luau:18-30` and
//! `leonida-map-tracker/native-overlay/src/pad_menu.h:149-158` `controlHash`):
//! - buttons: the three control families VISE's own UI kit reads per pad button, in order
//!   game menu / script pad / frontend (`scripts/lib/ui_kit_game.luau:18-34` `READ` + `RAW`;
//!   `pad_menu.h:177-182` in-game-verified subsets `INPUT_SCRIPT_PAD_*`, `INPUT_FRONTEND_ACCEPT`,
//!   `INPUT_FRONTEND_CANCEL`, `INPUT_SCRIPT_RDOWN`, `INPUT_SCRIPT_RRIGHT`):
//!   A = INPUT_GAME_MENU_ACCEPT / INPUT_SCRIPT_RDOWN / INPUT_FRONTEND_ACCEPT,
//!   B = INPUT_GAME_MENU_CANCEL / INPUT_SCRIPT_RRIGHT / INPUT_FRONTEND_CANCEL,
//!   X = INPUT_GAME_MENU_OPTION / INPUT_SCRIPT_RLEFT / INPUT_FRONTEND_X,
//!   Y = (game menu extra) / INPUT_SCRIPT_RUP / INPUT_FRONTEND_Y,
//!   LB = INPUT_GAME_MENU_TAB_LEFT / INPUT_SCRIPT_LB / INPUT_FRONTEND_LB,
//!   RB = INPUT_GAME_MENU_TAB_RIGHT / INPUT_SCRIPT_RB / INPUT_FRONTEND_RB,
//!   DPAD_UP/DOWN/LEFT/RIGHT = INPUT_GAME_MENU_* / INPUT_SCRIPT_PAD_* / INPUT_FRONTEND_*.
//!   LT / RT carry no locally verified gameplay control name and are never queried.
//! - axes: LX/LY = INPUT_MOVE_LR / INPUT_MOVE_UD (joaat 0x4D8FB4C1 / 0xFDA83190, the game's
//!   "move" controls, `ui_kit_game.luau:70-71`; names `vise-menu/src/trainer.cpp:422`),
//!   RX/RY = INPUT_LOOK_LR / INPUT_LOOK_UD (`trainer.cpp:2506-2507`,
//!   `leonida-map-tracker/native-overlay/src/leonida_main.cpp:702`). LT/RT axes: none.
//!
//! `PAD::IS_USING_KEYBOARD_AND_MOUSE` is a constant-0 stub in 1.0.2.1
//! (`VISE docs/re-shards/hud-ui-camera-1.0.2.1.md:32,263`), so the active device is derived from
//! observed input instead: a keyboard event notes the keyboard, pressed control actions note the
//! gamepad; a keyboard event within `keyboard_attribution_ms` owns that tick's control reads.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use crate::input::{
    self, Action, ConsumeLayer, KeyEvent, KeyMap, LayerState, RebindError, VK_PAD_DDOWN,
    VK_PAD_DLEFT, VK_PAD_DRIGHT, VK_PAD_DUP, VK_PAD_X,
};
use crate::ports::GamepadQuery;
use crate::ports_assets::{AssetError, Json};

pub const GAMEPAD_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_GAMEPAD_JSON: &str = include_str!("../../../../config/gamepad.json");

const MILLI_SCALE: f32 = 1000.0;

/// One declared gamepad button: canonical name, pseudo-VK identity and declared control hashes.
/// `control_hashes` holds the control action hashes polled for this button in order (any hit
/// means pressed); it is empty when no authoritative name exists for the button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ButtonDef {
    pub button: String,
    pub pad_vk: i32,
    pub control_hash: u32,
    pub control_hashes: Vec<u32>,
    pub nav: String,
}

/// Data-driven gamepad contract loaded from `config/gamepad.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadConfig {
    pub schema_version: u32,
    pub device_native: String,
    pub keyboard_when_true: bool,
    pub pad_index: u64,
    pub buttons: Vec<ButtonDef>,
    pub axis_hashes: BTreeMap<String, u32>,
    pub query_natives: BTreeMap<String, String>,
    pub prompt_native: String,
    pub deadzone_milli: u64,
    pub sensitivity_milli: u64,
    pub max_axis_step_milli: u64,
    pub coexist_hold_ms: u64,
    pub keyboard_attribution_ms: u64,
    pub signature_confirmed: bool,
    pub control_hashes_confirmed: bool,
    pub native_calls: Vec<String>,
    /// Declared default gamepad bindings (`[keys]` pad half defaults): action name -> button
    /// name from `buttons`. The single default table; [`KeyMap`] materializes it.
    pub default_bindings: BTreeMap<String, String>,
}

impl GamepadConfig {
    pub fn parse(json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(json)?;
        if root.integer("schema_version") != Some(GAMEPAD_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let device = root.get("device").ok_or(AssetError::SchemaMismatch)?;
        let poll = root.get("poll").ok_or(AssetError::SchemaMismatch)?;
        let chain = root.get("native_chain").ok_or(AssetError::SchemaMismatch)?;
        let u64_field = |v: &Json, k: &str| -> Result<u64, AssetError> {
            let n = v.integer(k).ok_or(AssetError::SchemaMismatch)?;
            u64::try_from(n).map_err(|_| AssetError::SchemaMismatch)
        };
        let string_field = |v: &Json, k: &str| -> Result<String, AssetError> {
            v.string(k)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .ok_or(AssetError::SchemaMismatch)
        };
        let str_array = |v: &Json, k: &str| -> Result<Vec<String>, AssetError> {
            v.array(k)
                .ok_or(AssetError::SchemaMismatch)?
                .iter()
                .map(|item| {
                    item.as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .ok_or(AssetError::SchemaMismatch)
                })
                .collect()
        };

        let buttons = root
            .array("buttons")
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|b| {
                let control_hash = u64_field(b, "control_hash")?;
                let control_hash = u32::try_from(control_hash)
                    .map_err(|_| AssetError::SchemaMismatch)?;
                let control_hashes = match b.array("control_hashes") {
                    Some(list) => list
                        .iter()
                        .map(|item| {
                            let n = item.as_i64().ok_or(AssetError::SchemaMismatch)?;
                            u32::try_from(n).map_err(|_| AssetError::SchemaMismatch)
                        })
                        .collect::<Result<Vec<u32>, AssetError>>()?,
                    None if control_hash != 0 => vec![control_hash],
                    None => Vec::new(),
                };
                Ok(ButtonDef {
                    button: string_field(b, "button")?,
                    pad_vk: i32::try_from(u64_field(b, "pad_vk")?)
                        .map_err(|_| AssetError::SchemaMismatch)?,
                    control_hash,
                    control_hashes,
                    nav: string_field(b, "nav")?,
                })
            })
            .collect::<Result<Vec<_>, AssetError>>()?;

        let axis_hashes = root
            .get("axes")
            .and_then(Json::as_object)
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|(k, v)| {
                let hash = u32::try_from(u64_field(v, "control_hash")?)
                    .map_err(|_| AssetError::SchemaMismatch)?;
                Ok((k.clone(), hash))
            })
            .collect::<Result<BTreeMap<_, _>, AssetError>>()?;

        let query_natives = poll
            .get("query_natives")
            .and_then(Json::as_object)
            .ok_or(AssetError::SchemaMismatch)?
            .iter()
            .map(|(k, v)| {
                let s = v.as_str().filter(|s| !s.is_empty()).ok_or(AssetError::SchemaMismatch)?;
                Ok((k.clone(), s.to_string()))
            })
            .collect::<Result<BTreeMap<_, _>, AssetError>>()?;

        let default_bindings = match root.get("default_bindings") {
            Some(v) => v
                .as_object()
                .ok_or(AssetError::SchemaMismatch)?
                .iter()
                .map(|(action, button)| {
                    let b = button
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or(AssetError::SchemaMismatch)?;
                    Ok((action.clone(), b.to_string()))
                })
                .collect::<Result<BTreeMap<_, _>, AssetError>>()?,
            None => BTreeMap::new(),
        };

        let cfg = Self {
            schema_version: GAMEPAD_SCHEMA_VERSION,
            device_native: string_field(device, "using_keyboard_and_mouse_native")?,
            keyboard_when_true: device
                .boolean("keyboard_when_true")
                .ok_or(AssetError::SchemaMismatch)?,
            pad_index: u64_field(device, "pad_index")?,
            buttons,
            axis_hashes,
            query_natives,
            prompt_native: string_field(poll, "prompt_native")?,
            deadzone_milli: u64_field(poll, "deadzone_milli")?,
            sensitivity_milli: u64_field(poll, "sensitivity_milli")?,
            max_axis_step_milli: u64_field(poll, "max_axis_step_milli")?,
            coexist_hold_ms: u64_field(poll, "coexist_hold_ms")?,
            keyboard_attribution_ms: u64_field(poll, "keyboard_attribution_ms")?,
            signature_confirmed: chain
                .boolean("signature_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            control_hashes_confirmed: chain
                .boolean("control_hashes_confirmed")
                .ok_or(AssetError::SchemaMismatch)?,
            native_calls: str_array(chain, "calls")?,
            default_bindings,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn embedded() -> Self {
        static EMBEDDED: OnceLock<GamepadConfig> = OnceLock::new();
        EMBEDDED
            .get_or_init(|| {
                Self::parse(EMBEDDED_GAMEPAD_JSON).expect("embedded config/gamepad.json must be valid")
            })
            .clone()
    }

    pub fn validate(&self) -> Result<(), AssetError> {
        if self.deadzone_milli == 0
            || self.deadzone_milli >= MILLI_SCALE as u64
            || self.sensitivity_milli == 0
            || self.max_axis_step_milli == 0
            || self.coexist_hold_ms == 0
            || self.pad_index > 7
            || self.buttons.is_empty()
            || self.axis_hashes.is_empty()
            || self.native_calls.len() < 28
        {
            return Err(AssetError::SchemaMismatch);
        }
        for query in [
            GamepadQuery::Pressed,
            GamepadQuery::JustPressed,
            GamepadQuery::JustReleased,
            GamepadQuery::Released,
            GamepadQuery::Normal,
            GamepadQuery::Value,
            GamepadQuery::HowLongAgo,
        ] {
            if !self.query_natives.contains_key(query.as_str()) {
                return Err(AssetError::SchemaMismatch);
            }
        }
        let mut names = std::collections::BTreeSet::new();
        let mut vks = std::collections::BTreeSet::new();
        let mut hashed = 0usize;
        for b in &self.buttons {
            if !names.insert(b.button.as_str()) || !vks.insert(b.pad_vk) {
                return Err(AssetError::SchemaMismatch);
            }
            if b.control_hashes.iter().any(|h| *h == 0)
                || (b.control_hash != 0 && !b.control_hashes.contains(&b.control_hash))
            {
                return Err(AssetError::SchemaMismatch);
            }
            if !b.control_hashes.is_empty() {
                hashed += 1;
            }
        }
        if hashed == 0 || self.keyboard_attribution_ms == 0 {
            return Err(AssetError::SchemaMismatch);
        }
        if !self.native_calls.contains(&self.device_native)
            || !self.native_calls.contains(&self.prompt_native)
        {
            return Err(AssetError::SchemaMismatch);
        }
        let mut claimed = std::collections::BTreeSet::new();
        for (action_name, button) in &self.default_bindings {
            let Some(action) = Action::from_name(action_name) else {
                return Err(AssetError::SchemaMismatch);
            };
            let Some(def) = self.button(button) else { return Err(AssetError::SchemaMismatch) };
            // Default gamepad bindings: only L0 actions plus menu_toggle, only hashed
            // non-navigation buttons, never the coexist PadX or a button claimed twice.
            if !(action.is_l0() || action == Action::MenuToggle)
                || NavAction::from_nav(&def.nav).is_some()
                || def.control_hashes.is_empty()
                || def.pad_vk == VK_PAD_X
                || !claimed.insert(def.pad_vk)
            {
                return Err(AssetError::SchemaMismatch);
            }
        }
        Ok(())
    }

    pub fn button(&self, name: &str) -> Option<&ButtonDef> {
        self.buttons.iter().find(|b| b.button == name)
    }

    pub fn button_by_vk(&self, pad_vk: i32) -> Option<&ButtonDef> {
        self.buttons.iter().find(|b| b.pad_vk == pad_vk)
    }

    pub fn is_pad_vk(&self, vk: i32) -> bool {
        self.button_by_vk(vk).is_some()
    }

    pub fn nav_button(&self, nav: &str) -> Option<&ButtonDef> {
        self.buttons.iter().find(|b| b.nav == nav)
    }

    pub fn query_native(&self, query: GamepadQuery) -> Option<&str> {
        self.query_natives.get(query.as_str()).map(String::as_str)
    }

    pub fn load_log(&self) -> String {
        format!(
            "gamepad: loaded schema={} buttons={} signature_confirmed={} control_hashes_confirmed={}",
            self.schema_version,
            self.buttons.len(),
            self.signature_confirmed as u8,
            self.control_hashes_confirmed as u8
        )
    }
}

/// Active input device reported by `PAD::IS_USING_KEYBOARD_AND_MOUSE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    Keyboard,
    Gamepad,
}

impl Device {
    pub fn from_keyboard_mouse(using_km: bool, keyboard_when_true: bool) -> Self {
        if using_km == keyboard_when_true {
            Self::Keyboard
        } else {
            Self::Gamepad
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keyboard => "keyboard",
            Self::Gamepad => "gamepad",
        }
    }

    pub fn active(self) -> u8 {
        (self == Self::Gamepad) as u8
    }

    pub fn log_line(self) -> String {
        format!("input: device={} active={}", self.as_str(), self.active())
    }
}

impl Default for Device {
    fn default() -> Self {
        Self::Keyboard
    }
}

/// Menu layer owning the current gamepad navigation focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavLayer {
    L1,
    L2,
    Preview,
}

impl NavLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L1 => "l1",
            Self::L2 => "l2",
            Self::Preview => "preview",
        }
    }
}

/// Navigation action derived from a declared button's `nav` field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    Up,
    Down,
    Left,
    Right,
    Confirm,
    Back,
}

impl NavAction {
    pub fn from_nav(nav: &str) -> Option<Self> {
        match nav {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "confirm" => Some(Self::Confirm),
            "back" => Some(Self::Back),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::Confirm => "confirm",
            Self::Back => "back",
        }
    }
}

/// Per-key hold timing; `consumed` keeps a long-press coexist action from firing on
/// every subsequent tick while the button stays held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PadKeyState {
    pub down: bool,
    pub down_since_ms: u64,
    pub consumed: bool,
}

/// Runtime gamepad state owned by the composition root and updated on the script tick.
#[derive(Clone, Debug)]
pub struct GamepadState {
    pub device: Device,
    pub device_logged: bool,
    pub keys: BTreeMap<i32, PadKeyState>,
    pub focus: usize,
    pub layer: NavLayer,
    pub preview_yaw: f32,
    pub preview_pitch: f32,
    pub clear_count: usize,
    pub last_clear_reason: String,
    /// Timestamp of the last keyboard callback event; 0 = none seen yet.
    pub last_keyboard_ms: u64,
    /// Directional D-Pad pseudo-VK currently synthesized by the stick on the settings page
    /// (`0` = centered); edge-detected so one push moves one row.
    pub axis_nav_vk: i32,
}

impl Default for GamepadState {
    fn default() -> Self {
        Self {
            device: Device::Keyboard,
            device_logged: false,
            keys: BTreeMap::new(),
            focus: 0,
            layer: NavLayer::L1,
            preview_yaw: 0.0,
            preview_pitch: 0.0,
            clear_count: 0,
            last_clear_reason: String::new(),
            last_keyboard_ms: 0,
            axis_nav_vk: 0,
        }
    }
}

impl GamepadState {
    /// Note a VISE keyboard callback event so the gamepad poll attributes the tick to the keyboard.
    pub fn note_keyboard(&mut self, now_ms: u64) {
        self.last_keyboard_ms = now_ms;
    }

    /// True while a keyboard event arrived within `window_ms`; the game's control actions would
    /// otherwise report the keyboard's own binding as a pad button press.
    pub fn keyboard_recent(&self, now_ms: u64, window_ms: u64) -> bool {
        self.last_keyboard_ms != 0
            && now_ms >= self.last_keyboard_ms
            && now_ms - self.last_keyboard_ms <= window_ms
    }

    pub fn set_device(&mut self, device: Device) -> Option<String> {
        if self.device == device {
            return None;
        }
        self.device = device;
        Some(device.log_line())
    }

    pub fn first_device_log(&mut self) -> String {
        self.device_logged = true;
        self.device.log_line()
    }

    /// Returns true on the rising edge of one pad button.
    pub fn press(&mut self, vk: i32, now_ms: u64) -> bool {
        let k = self.keys.entry(vk).or_default();
        let rising = !k.down;
        k.down = true;
        if rising {
            k.down_since_ms = now_ms;
            k.consumed = false;
        }
        rising
    }

    /// Returns true when a held pad button transitions to up.
    pub fn release(&mut self, vk: i32) -> bool {
        let Some(k) = self.keys.get_mut(&vk) else { return false };
        let was = k.down;
        k.down = false;
        k.down_since_ms = 0;
        k.consumed = false;
        was
    }

    pub fn down_since_ms(&self, vk: i32) -> Option<u64> {
        self.keys.get(&vk).filter(|k| k.down).map(|k| k.down_since_ms)
    }

    pub fn held_ms(&self, vk: i32, now_ms: u64) -> u64 {
        self.down_since_ms(vk)
            .map(|since| now_ms.saturating_sub(since))
            .unwrap_or(0)
    }

    /// Clear every held button on disconnect, pause, focus loss or menu takeover;
    /// returns the released pad VKs so the host can emit pad-up edges.
    pub fn clear(&mut self, reason: &str) -> Vec<i32> {
        let released: Vec<i32> = self
            .keys
            .iter()
            .filter(|(_, k)| k.down)
            .map(|(vk, _)| *vk)
            .collect();
        for k in self.keys.values_mut() {
            *k = PadKeyState::default();
        }
        self.focus = 0;
        self.preview_yaw = 0.0;
        self.preview_pitch = 0.0;
        self.axis_nav_vk = 0;
        self.clear_count += 1;
        self.last_clear_reason = reason.to_string();
        released
    }

    /// Move focus for menu layers or rotate the 3D preview directly on the preview layer.
    pub fn nav_step(&mut self, action: NavAction, rows: usize) -> usize {
        if self.layer == NavLayer::Preview {
            let step = 1.0;
            match action {
                NavAction::Left => self.preview_yaw -= step,
                NavAction::Right => self.preview_yaw += step,
                NavAction::Up => self.preview_pitch -= step,
                NavAction::Down => self.preview_pitch += step,
                NavAction::Confirm | NavAction::Back => {}
            }
            return self.focus;
        }
        if rows == 0 {
            return self.focus;
        }
        match action {
            NavAction::Up | NavAction::Left => self.focus = (self.focus + rows - 1) % rows,
            NavAction::Down | NavAction::Right => self.focus = (self.focus + 1) % rows,
            NavAction::Confirm | NavAction::Back => {}
        }
        self.focus
    }

    pub fn nav_log(&self) -> String {
        format!("gamepad: nav layer={} focus={}", self.layer.as_str(), self.focus)
    }

    pub fn apply_axis(&mut self, dx: f32, dy: f32, cfg: &GamepadConfig) {
        let bound = cfg.max_axis_step_milli as f32 / MILLI_SCALE;
        self.preview_yaw = (self.preview_yaw + dx).clamp(-bound, bound);
        self.preview_pitch = (self.preview_pitch + dy).clamp(-bound, bound);
    }

    /// Long-press `E`/`PadX` coexistence: consume once per qualifying hold so short presses
    /// return to native interaction and a held PadX never re-triggers every script tick.
    pub fn coexist_once(
        &mut self,
        vk: i32,
        _now_ms: u64,
        hold_ms: u64,
        threshold_ms: u64,
        target_present: bool,
        layers: &LayerState,
        keymap: &KeyMap,
    ) -> bool {
        let Some(k) = self.keys.get_mut(&vk) else { return false };
        if !k.down || k.consumed {
            return false;
        }
        let ev = KeyEvent { vk, down: true, repeat: false, mods: 0 };
        if input::coexist_consume(ev, hold_ms, threshold_ms, target_present, layers, keymap) {
            k.consumed = true;
            return true;
        }
        false
    }
}

/// Raw stick value -> deadzoned, sensitivity-scaled, bounded per-tick rotation delta.
pub fn axis_delta(raw_x: f32, raw_y: f32, cfg: &GamepadConfig) -> (f32, f32) {
    let deadzone = cfg.deadzone_milli as f32 / MILLI_SCALE;
    let sensitivity = cfg.sensitivity_milli as f32 / MILLI_SCALE;
    let bound = cfg.max_axis_step_milli as f32 / MILLI_SCALE;
    let shape = |raw: f32| -> f32 {
        if !raw.is_finite() {
            return 0.0;
        }
        let a = raw.abs();
        if a <= deadzone {
            return 0.0;
        }
        let scaled = (a - deadzone) / (1.0 - deadzone) * sensitivity;
        scaled.min(bound).copysign(raw)
    };
    (shape(raw_x), shape(raw_y))
}

/// Thin view over the single runtime [`KeyMap`]'s gamepad half (`KeyBinding::pad`). There is
/// no second defaults or rebind table: defaults come from
/// [`KeyMap::with_gamepad`] (config/gamepad.json) and rebinds go through
/// [`KeyMap::rebind_pad`], keeping reserved keys, conflicts and logging in one place.
#[derive(Clone, Debug)]
pub struct PadBindings {
    pub km: KeyMap,
}

/// Rebinding rejection reason on the gamepad side (same rules as the keyboard half).
pub type PadRebindError = RebindError;

impl PadBindings {
    /// Wrap an existing runtime keymap (pads already unified in its `pad` field).
    pub fn from_keymap(km: KeyMap) -> Self {
        Self { km }
    }

    /// Data-driven defaults materialized into a [`KeyMap`] from `config/gamepad.json`.
    pub fn default_with_config(cfg: &GamepadConfig) -> Self {
        Self { km: KeyMap::with_gamepad(cfg) }
    }

    pub fn resolve_action(&self, pad_vk: i32) -> Option<Action> {
        self.action_for_pad(pad_vk)
    }

    /// First action whose gamepad button is `pad_vk` (delegates to the keymap truth).
    pub fn action_for_pad(&self, pad_vk: i32) -> Option<Action> {
        self.km.action_for_pad(pad_vk)
    }

    pub fn pad(&self, action: Action) -> Option<i32> {
        self.km.binding(action).map(|b| b.pad).filter(|p| *p != 0)
    }

    pub fn validate_rebind(
        &self,
        keymap: &KeyMap,
        action: Action,
        pad_vk: i32,
        cfg: &GamepadConfig,
    ) -> Result<(), PadRebindError> {
        let _ = keymap;
        if pad_vk != 0 && !cfg.is_pad_vk(pad_vk) {
            return Err(PadRebindError::Invalid);
        }
        let mut probe = self.km.clone();
        probe.rebind_pad(action, pad_vk)
    }

    /// Rebind one action's gamepad button without altering its keyboard VK.
    pub fn rebind(
        &mut self,
        keymap: &KeyMap,
        action: Action,
        pad_vk: i32,
        cfg: &GamepadConfig,
    ) -> Result<String, PadRebindError> {
        self.validate_rebind(keymap, action, pad_vk, cfg)?;
        self.km.rebind_pad(action, pad_vk)?;
        Ok(rebind_log(action, keymap.vk(action).unwrap_or_default(), pad_vk))
    }

    pub fn restore_defaults(cfg: &GamepadConfig) -> Self {
        Self::default_with_config(cfg)
    }

    pub fn to_ini_lines(&self) -> String {
        let mut out = String::from("[gamepad]\n");
        for &action in &Action::ALL {
            if let Some(pad) = self.pad(action) {
                out.push_str(&format!("{}={}\n", action.as_str(), pad));
            }
        }
        out
    }

    pub fn load_from_pairs<I, K, V>(
        &mut self,
        pairs: I,
        keymap: &KeyMap,
        cfg: &GamepadConfig,
    ) -> &mut Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        for (k, v) in pairs {
            let Some(action) = Action::from_name(k.as_ref().trim()) else { continue };
            let Ok(pad) = v.as_ref().trim().parse::<i32>() else { continue };
            if let Err(e) = self.rebind(keymap, action, pad, cfg) {
                crate::log(&format!(
                    "keymap: rejected pad action={} pad={} reason={}",
                    action.as_str(),
                    pad,
                    e.as_str()
                ));
            }
        }
        self
    }
}

/// Required log formats (§3.7).
pub fn poll_log(action: Action, pad_vk: i32, pressed: bool) -> String {
    format!(
        "gamepad: poll action={} pad={} pressed={}",
        action.as_str(),
        pad_vk,
        pressed as u8
    )
}

pub fn nav_log(layer: NavLayer, focus: usize) -> String {
    format!("gamepad: nav layer={} focus={}", layer.as_str(), focus)
}

pub fn rebind_log(action: Action, vk: i32, pad: i32) -> String {
    format!("keymap: rebound action={} vk={} pad={}", action.as_str(), vk, pad)
}

/// Stick direction -> the settings-page D-Pad pseudo-VK it drives; `None` inside the deadzone
/// or when no axis direction dominates.
pub fn stick_nav_vk(dx: f32, dy: f32) -> Option<i32> {
    let (ax, ay) = (dx.abs(), dy.abs());
    if ax == 0.0 && ay == 0.0 {
        return None;
    }
    if ax >= ay {
        Some(if dx < 0.0 { VK_PAD_DLEFT } else { VK_PAD_DRIGHT })
    } else {
        Some(if dy < 0.0 { VK_PAD_DUP } else { VK_PAD_DDOWN })
    }
}

/// Resolve one pad edge to its single consuming layer through the single [`KeyMap`] pad
/// bindings: higher layers use [`input::consume_layer`], L0 only owns non-coexist L0 actions
/// whose pad is never a reserved navigation button (`PadA`/`PadB`/D-Pad).
pub fn consume_pad_edge(
    pad_vk: i32,
    keymap: &KeyMap,
    layers: &LayerState,
) -> Option<(Action, ConsumeLayer)> {
    let action = keymap.action_for_pad(pad_vk)?;
    let ev = KeyEvent { vk: pad_vk, down: true, repeat: false, mods: 0 };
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
            ConsumeLayer::L0 => {
                if layers.ui_menu_open || input::NAV_VKS.contains(&pad_vk) {
                    false
                } else {
                    action.is_l0() && !action.is_coexist()
                }
            }
            _ => input::consume_layer(ev, layers, keymap) == Some(layer),
        };
        if eligible {
            return Some((action, layer));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{
        coexist_bound_vks, DEFAULT_RESERVED_VKS, VK_E, VK_PAD_A, VK_PAD_B, VK_PAD_DDOWN,
        VK_PAD_DUP,
    };
    use crate::ports::GamepadPort;

    struct FakePort {
        device: Option<bool>,
        pressed: bool,
        axis_x: Option<f32>,
        axis_y: Option<f32>,
        prompt: bool,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakePort {
        fn new() -> Self {
            Self {
                device: Some(false),
                pressed: false,
                axis_x: Some(0.0),
                axis_y: Some(0.0),
                prompt: true,
                calls: std::cell::RefCell::new(Vec::new()),
            }
        }
    }

    impl GamepadPort for FakePort {
        fn using_keyboard_and_mouse(&self) -> Option<bool> {
            self.calls.borrow_mut().push("device".into());
            self.device
        }
        fn control(&self, button: &str, query: GamepadQuery) -> Option<bool> {
            self.calls.borrow_mut().push(format!("{button}:{}", query.as_str()));
            Some(self.pressed)
        }
        fn axis(&self, axis: &str) -> Option<f32> {
            self.calls.borrow_mut().push(format!("axis:{axis}"));
            if axis == "LX" { self.axis_x } else { self.axis_y }
        }
        fn set_prompt_action(&self, button: &str, _action_key: &str) -> bool {
            self.calls.borrow_mut().push(format!("prompt:{button}"));
            self.prompt
        }
    }

    fn cfg() -> GamepadConfig {
        GamepadConfig::embedded()
    }

    #[test]
    fn embedded_config_parses_and_declares_all_pad_natives() {
        let c = cfg();
        assert_eq!(c.schema_version, GAMEPAD_SCHEMA_VERSION);
        assert_eq!(c.buttons.len(), 12);
        assert_eq!(c.native_calls.iter().filter(|n| n.starts_with("PAD::")).count(), 28);
        assert!(c.native_calls.contains(&"HUD::_UI_PROMPT_SET_CONTROL_ACTION".to_string()));
        assert!(c.signature_confirmed);
        assert!(c.control_hashes_confirmed);
        assert!(c.load_log().contains("signature_confirmed=1 control_hashes_confirmed=1"));
        assert_eq!(c.buttons.iter().filter(|b| !b.control_hashes.is_empty()).count(), 10);
        assert_eq!(c.buttons.iter().filter(|b| b.control_hashes.is_empty()).count(), 2);
        // Data-driven menu_toggle default: LB (first unassigned non-navigation hashed button).
        assert_eq!(c.default_bindings.get("menu_toggle").map(String::as_str), Some("LB"));
    }

    #[test]
    fn embedded_control_hashes_follow_vise_ui_kit_families() {
        let c = cfg();
        // VISE scripts/lib/ui_kit_game.luau:18-34 READ (game menu / script pad / frontend).
        assert_eq!(c.button("A").unwrap().control_hashes, vec![0x43DB_F61F, 0x3793_3367, 0xC7B5_340A]);
        assert_eq!(c.button("B").unwrap().control_hashes, vec![0x3085_88E6, 0x22A3_B800, 0x156F_7119]);
        assert_eq!(c.button("X").unwrap().control_hashes, vec![0xFBD7_B3E6, 0xA4DB_0458, 0x6DB8_C62F]);
        assert_eq!(c.button("Y").unwrap().control_hashes, vec![0xD596_CFB0, 0x771D_6E13, 0x7C01_62C0]);
        assert_eq!(c.button("LB").unwrap().control_hashes, vec![0xCBD5_B26E, 0xE624_C062, 0xE885_EF16]);
        assert_eq!(c.button("RB").unwrap().control_hashes, vec![0x110A_D1D2, 0x91E9_231C, 0x17BE_C168]);
        assert_eq!(c.button("DPAD_UP").unwrap().control_hashes, vec![0x911C_B09E, 0x0DC1_5ADD, 0x6319_DB71]);
        assert_eq!(c.button("DPAD_DOWN").unwrap().control_hashes, vec![0x4403_F97F, 0xB1DA_5574, 0x05CA_7C52]);
        assert_eq!(c.button("DPAD_LEFT").unwrap().control_hashes, vec![0xAD7F_CC5B, 0x1AF8_1D9E, 0xA65E_BAB4]);
        assert_eq!(c.button("DPAD_RIGHT").unwrap().control_hashes, vec![0x65F9_EC5B, 0x82A9_B758, 0xDEB3_4313]);
        // in-game verified accept/back names (pad_menu.h:181-182) are inside the lists.
        assert!(c.button("A").unwrap().control_hashes.contains(&0xC7B5_340A));
        assert!(c.button("B").unwrap().control_hashes.contains(&0x156F_7119));
        // LT/RT have no locally verified gameplay control name.
        assert!(c.button("LT").unwrap().control_hashes.is_empty());
        assert!(c.button("RT").unwrap().control_hashes.is_empty());
        // Axes: joaat of INPUT_MOVE_LR/UD (ui_kit_game.luau:70-71) and INPUT_LOOK_LR/UD.
        assert_eq!(c.axis_hashes.get("LX"), Some(&0x4D8F_B4C1));
        assert_eq!(c.axis_hashes.get("LY"), Some(&0xFDA8_3190));
        assert_eq!(c.axis_hashes.get("RX"), Some(&0xA987_235F));
        assert_eq!(c.axis_hashes.get("RY"), Some(&0xD204_7988));
        assert_eq!(c.axis_hashes.get("LT"), Some(&0));
        assert_eq!(c.axis_hashes.get("RT"), Some(&0));
    }

    #[test]
    fn keyboard_activity_window_blocks_pad_attribution() {
        let mut st = GamepadState::default();
        assert!(!st.keyboard_recent(500, 150));
        st.note_keyboard(1000);
        assert!(st.keyboard_recent(1100, 150));
        assert!(st.keyboard_recent(1150, 150));
        assert!(!st.keyboard_recent(1151, 150));
        st.note_keyboard(2000);
        assert!(st.keyboard_recent(2000, 150));
        assert!(!st.keyboard_recent(1999, 150), "timestamp ahead of now never qualifies");
        assert_eq!(st.last_keyboard_ms, 2000);
    }

    #[test]
    fn config_validation_rejects_bad_values_and_duplicates() {
        let base = EMBEDDED_GAMEPAD_JSON;
        let bad = base.replace("\"deadzone_milli\": 180", "\"deadzone_milli\": 0");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"sensitivity_milli\": 2400", "\"sensitivity_milli\": 0");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"schema_version\": 1", "\"schema_version\": 99");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"pad_vk\": 196", "\"pad_vk\": 195");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"PAD::DISABLE_CONTROL_ACTION\"", "\"PAD::UNKNOWN_NATIVE\"");
        assert!(GamepadConfig::parse(&bad).is_ok(), "declarative list is checked by adapter resolver");
        let bad = base.replace("\"keyboard_attribution_ms\": 150", "\"keyboard_attribution_ms\": 0");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"control_hashes\": [1138488863,", "\"control_hashes\": [0,");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"control_hash\": 1138488863,", "\"control_hash\": 7,");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        // Default gamepad bindings must name a hashed non-navigation button and an L0/menu action.
        let bad = base.replace("\"menu_toggle\": \"LB\"", "\"menu_toggle\": \"A\"");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"menu_toggle\": \"LB\"", "\"menu_toggle\": \"NO_SUCH\"");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
        let bad = base.replace("\"menu_toggle\": \"LB\"", "\"no_such_action\": \"LB\"");
        assert_eq!(GamepadConfig::parse(&bad), Err(AssetError::SchemaMismatch));
    }

    #[test]
    fn config_query_and_nav_lookups_are_data_driven() {
        let c = cfg();
        assert_eq!(c.query_native(GamepadQuery::JustPressed), Some("PAD::IS_CONTROL_JUST_PRESSED"));
        assert_eq!(c.query_native(GamepadQuery::Normal), Some("PAD::GET_CONTROL_NORMAL"));
        assert_eq!(c.nav_button("confirm").unwrap().button, "A");
        assert_eq!(c.nav_button("back").unwrap().button, "B");
        assert_eq!(c.nav_button("up").unwrap().pad_vk, VK_PAD_DUP);
        assert!(c.is_pad_vk(VK_PAD_X));
        assert!(!c.is_pad_vk(VK_E));
    }

    #[test]
    fn device_switch_emits_required_log_line() {
        let mut st = GamepadState::default();
        assert_eq!(st.first_device_log(), "input: device=keyboard active=0");
        assert_eq!(st.set_device(Device::Keyboard), None);
        assert_eq!(st.set_device(Device::Gamepad), Some("input: device=gamepad active=1".into()));
        assert_eq!(st.device.active(), 1);
        let fake = FakePort::new();
        let detected = Device::from_keyboard_mouse(fake.device.unwrap(), cfg().keyboard_when_true);
        assert_eq!(detected, Device::Gamepad);
    }

    #[test]
    fn axis_delta_applies_deadzone_sensitivity_and_clamp() {
        let mut c = cfg();
        assert_eq!(axis_delta(0.1, -0.1, &c), (0.0, 0.0));
        let (dx, dy) = axis_delta(0.5, -0.5, &c);
        assert!(dx > 0.0 && dy < 0.0);
        let (dx1, _) = axis_delta(0.5, 0.0, &c);
        let (dx2, _) = axis_delta(1.0, 0.0, &c);
        assert!(dx2 > dx1);
        assert!((dx2 - 1.0).abs() < f32::EPSILON, "bounded by max_axis_step_milli");
        assert_eq!(axis_delta(f32::NAN, f32::INFINITY, &c), (0.0, 0.0));
        c.sensitivity_milli = 5000;
        assert!(axis_delta(0.25, 0.0, &c).0 > 0.4, "higher sensitivity increases delta");
        assert!((axis_delta(0.4, 0.0, &c).0 - 1.0).abs() < 0.001);
    }

    #[test]
    fn pad_key_state_tracks_hold_time_and_release() {
        let mut st = GamepadState::default();
        assert_eq!(st.held_ms(VK_PAD_X, 5000), 0);
        assert!(st.press(VK_PAD_X, 1000));
        assert!(!st.press(VK_PAD_X, 1100));
        assert_eq!(st.held_ms(VK_PAD_X, 1900), 900);
        assert!(st.release(VK_PAD_X));
        assert!(!st.release(VK_PAD_X));
        assert_eq!(st.held_ms(VK_PAD_X, 5000), 0);
    }

    #[test]
    fn clear_releases_held_keys_and_records_reason() {
        let mut st = GamepadState::default();
        st.press(VK_PAD_X, 1000);
        st.press(VK_PAD_DUP, 1000);
        st.focus = 3;
        assert_eq!(st.clear("pause"), vec![VK_PAD_X, VK_PAD_DUP]);
        assert_eq!(st.held_ms(VK_PAD_X, 9000), 0);
        assert_eq!(st.focus, 0);
        assert_eq!(st.clear_count, 1);
        assert_eq!(st.last_clear_reason, "pause");
    }

    #[test]
    fn nav_step_wraps_focus_and_logs_layer() {
        let mut st = GamepadState::default();
        st.layer = NavLayer::L1;
        assert_eq!(st.nav_step(NavAction::Up, 4), 3);
        assert_eq!(st.nav_step(NavAction::Down, 4), 0);
        assert_eq!(st.nav_log(), "gamepad: nav layer=l1 focus=0");
        st.layer = NavLayer::L2;
        assert_eq!(st.nav_step(NavAction::Right, 3), 1);
        assert_eq!(st.nav_log(), "gamepad: nav layer=l2 focus=1");
        assert_eq!(nav_log(NavLayer::Preview, 2), "gamepad: nav layer=preview focus=2");
    }

    #[test]
    fn nav_step_preview_rotates_without_changing_focus() {
        let mut st = GamepadState::default();
        st.layer = NavLayer::Preview;
        st.focus = 4;
        st.nav_step(NavAction::Right, 6);
        st.nav_step(NavAction::Up, 6);
        assert_eq!(st.focus, 4);
        assert_eq!(st.preview_yaw, 1.0);
        assert_eq!(st.preview_pitch, -1.0);
    }

    #[test]
    fn pad_bindings_defaults_and_ini_roundtrip() {
        let c = cfg();
        let b = PadBindings::default_with_config(&c);
        assert_eq!(b.pad(Action::BondRevive), Some(VK_PAD_X));
        assert_eq!(b.pad(Action::WildCalm), Some(VK_PAD_X));
        assert!(b.pad(Action::Follow).is_some(), "hashed L0 actions get gamepad defaults");
        // Config default_bindings gives menu_toggle LB; Y and RB go to the first two L0
        // actions in Action order (SummonOrDismiss, Follow).
        assert_eq!(b.pad(Action::MenuToggle), Some(c.button("LB").unwrap().pad_vk));
        assert_eq!(b.pad(Action::SummonOrDismiss), Some(c.button("Y").unwrap().pad_vk));
        assert_eq!(b.pad(Action::Follow), Some(c.button("RB").unwrap().pad_vk));
        assert_eq!(b.pad(Action::Sit), None, "no more hashed free buttons");
        let unhashed: Vec<i32> = cfg()
            .buttons
            .iter()
            .filter(|d| d.control_hashes.is_empty())
            .map(|d| d.pad_vk)
            .collect();
        assert_eq!(unhashed.len(), 2);
        assert!(Action::ALL
            .iter()
            .filter_map(|a| b.pad(*a))
            .all(|vk| !unhashed.contains(&vk)));
        // No pad is a reserved navigation button.
        assert!(Action::ALL
            .iter()
            .filter_map(|a| b.pad(*a))
            .all(|vk| !input::NAV_VKS.contains(&vk)));
        // The pad field of KeyMap is the same truth the view reads.
        assert_eq!(b.km.pad(Action::Follow), b.pad(Action::Follow));
        let text = b.to_ini_lines();
        assert!(text.starts_with("[gamepad]\n"));
        let mut loaded = PadBindings::default_with_config(&c);
        loaded.load_from_pairs(
            text.lines().skip(1).filter_map(|l| l.split_once('=')),
            &KeyMap::default(),
            &c,
        );
        for &action in &Action::ALL {
            assert_eq!(loaded.pad(action), b.pad(action), "roundtrip {}", action.as_str());
        }
        // Defaults are materialized in KeyMap itself (single source for [keys] pad half).
        let km = KeyMap::with_gamepad(&c);
        assert_eq!(km.pad(Action::MenuToggle), b.pad(Action::MenuToggle));
        assert_eq!(km.pad(Action::Follow), b.pad(Action::Follow));
    }

    #[test]
    fn pad_rebind_enforces_reserved_nav_and_conflicts() {
        let c = cfg();
        let km = KeyMap::default();
        let mut b = PadBindings::default_with_config(&c);
        assert_eq!(
            b.rebind(&km, Action::Follow, VK_PAD_DUP, &c),
            Err(PadRebindError::Reserved)
        );
        assert_eq!(
            b.rebind(&km, Action::Follow, VK_PAD_B, &c),
            Err(PadRebindError::Reserved)
        );
        assert_eq!(b.rebind(&km, Action::Follow, 250, &c), Err(PadRebindError::Invalid));
        let taken = b.pad(Action::Follow).unwrap();
        assert_eq!(
            b.rebind(&km, Action::Sit, taken, &c),
            Err(PadRebindError::Conflict(Action::Follow))
        );
        for &vk in DEFAULT_RESERVED_VKS {
            if c.is_pad_vk(vk) {
                assert_eq!(b.rebind(&km, Action::Follow, vk, &c), Err(PadRebindError::Reserved));
            }
        }
    }

    #[test]
    fn pad_rebind_coexist_sharing_and_log_format() {
        let c = cfg();
        let km = KeyMap::default();
        let mut b = PadBindings::default_with_config(&c);
        let line = b.rebind(&km, Action::BondRevive, VK_PAD_X, &c).unwrap();
        assert_eq!(line, format!("keymap: rebound action=bond_revive vk={} pad={}", VK_E, VK_PAD_X));
        assert_eq!(b.rebind(&km, Action::WildCalm, VK_PAD_X, &c).unwrap(), line.replace("bond_revive", "wild_calm"));
        assert_eq!(b.pad(Action::Follow), PadBindings::restore_defaults(&c).pad(Action::Follow));
        // PadX stays unavailable to non-coexist actions through the shared KeyMap rules.
        assert_eq!(
            b.rebind(&km, Action::Follow, VK_PAD_X, &c),
            Err(PadRebindError::Conflict(Action::BondRevive))
        );
    }

    #[test]
    fn consume_pad_edge_uses_single_layer_priority() {
        let c = cfg();
        let km = KeyMap::with_gamepad(&c);
        let vk = km.pad(Action::Follow).unwrap();
        let all = LayerState {
            rebind_capture: true,
            editing: true,
            interact_menu: true,
            settings_page: true,
            ui_menu_open: false,
        };
        assert_eq!(consume_pad_edge(vk, &km, &all), Some((Action::Follow, ConsumeLayer::RebindCapture)));
        let no_cap = LayerState { rebind_capture: false, ..all };
        assert_eq!(consume_pad_edge(vk, &km, &no_cap), Some((Action::Follow, ConsumeLayer::Edit)));
        let no_edit = LayerState { editing: false, ..no_cap };
        assert_eq!(consume_pad_edge(vk, &km, &no_edit), Some((Action::Follow, ConsumeLayer::InteractMenu)));
        let no_interact = LayerState { interact_menu: false, ..no_edit };
        assert_eq!(consume_pad_edge(vk, &km, &no_interact), Some((Action::Follow, ConsumeLayer::SettingsPage)));
        let l0 = LayerState { settings_page: false, ..no_interact };
        assert_eq!(consume_pad_edge(vk, &km, &l0), Some((Action::Follow, ConsumeLayer::L0)));
    }

    #[test]
    fn consume_pad_edge_l0_excludes_coexist_and_unbound() {
        let c = cfg();
        let km = KeyMap::with_gamepad(&c);
        let l0 = LayerState::default();
        assert_eq!(consume_pad_edge(VK_PAD_X, &km, &l0), None);
        assert_eq!(consume_pad_edge(VK_PAD_DUP, &km, &l0), None);
        // Navigation keys are never owned by L0 even if a stale binding tried to claim them.
        assert_eq!(consume_pad_edge(VK_PAD_A, &km, &l0), None);
        assert_eq!(consume_pad_edge(VK_PAD_DDOWN, &km, &l0), None);
        let ui = LayerState { ui_menu_open: true, ..Default::default() };
        let vk = km.pad(Action::Follow).unwrap();
        assert_eq!(consume_pad_edge(vk, &km, &ui), None);
        assert_eq!(coexist_bound_vks(&km), vec![VK_E, VK_PAD_X]);
    }

    #[test]
    fn stick_direction_maps_to_dpad_navigation_vks() {
        assert_eq!(stick_nav_vk(0.0, 0.0), None);
        assert_eq!(stick_nav_vk(0.5, 0.0), Some(VK_PAD_DRIGHT));
        assert_eq!(stick_nav_vk(-0.5, 0.1), Some(VK_PAD_DLEFT));
        assert_eq!(stick_nav_vk(0.0, 0.8), Some(VK_PAD_DDOWN));
        assert_eq!(stick_nav_vk(0.1, -0.8), Some(VK_PAD_DUP));
    }

    #[test]
    fn coexist_long_press_consumes_once_until_release() {
        let c = cfg();
        let km = KeyMap::default();
        let b = PadBindings::default_with_config(&c);
        let mut st = GamepadState::default();
        let layers = LayerState::default();
        st.press(VK_PAD_X, 1000);
        assert!(!st.coexist_once(VK_PAD_X, 1200, 200, c.coexist_hold_ms, true, &layers, &km));
        assert!(st.coexist_once(VK_PAD_X, 1950, 950, c.coexist_hold_ms, true, &layers, &km));
        assert!(!st.coexist_once(VK_PAD_X, 2100, 1100, c.coexist_hold_ms, true, &layers, &km));
        assert!(!st.coexist_once(VK_PAD_X, 1950, 950, c.coexist_hold_ms, false, &layers, &km));
        st.release(VK_PAD_X);
        st.press(VK_PAD_X, 3000);
        assert!(st.coexist_once(VK_PAD_X, 4000, 1000, c.coexist_hold_ms, true, &layers, &km));
        assert_eq!(b.pad(Action::BondRevive), Some(VK_PAD_X));
    }

    #[test]
    fn poll_and_nav_log_formats_match_design() {
        assert_eq!(
            poll_log(Action::Follow, VK_PAD_X, true),
            "gamepad: poll action=follow pad=197 pressed=1"
        );
        assert_eq!(
            poll_log(Action::Follow, VK_PAD_X, false),
            "gamepad: poll action=follow pad=197 pressed=0"
        );
        assert_eq!(nav_log(NavLayer::Preview, 2), "gamepad: nav layer=preview focus=2");
    }

    #[test]
    fn fake_port_drives_device_axis_and_prompt_queries() {
        let fake = FakePort::new();
        let c = cfg();
        assert_eq!(
            Device::from_keyboard_mouse(fake.using_keyboard_and_mouse().unwrap(), c.keyboard_when_true),
            Device::Gamepad
        );
        let button = c.button("A").unwrap();
        assert_eq!(fake.control(&button.button, GamepadQuery::JustPressed), Some(false));
        assert_eq!(fake.axis("LX"), Some(0.0));
        assert!(fake.set_prompt_action(&button.button, "action.confirm"));
        let calls = fake.calls.borrow();
        assert!(calls.contains(&"A:just_pressed".to_string()));
        assert!(calls.contains(&"axis:LX".to_string()));
        assert!(calls.contains(&"prompt:A".to_string()));
    }
}
