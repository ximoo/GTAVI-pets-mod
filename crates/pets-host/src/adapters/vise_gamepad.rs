//! VISE `PAD::*` script-tick polling adapter (§3.7).
//!
//! VISE C ABI has no gamepad callback. This adapter resolves every declared `PAD::*` native
//! through the build-time generated `pets_abi::natives` symbol table and invokes it only from
//! the script tick through `vise_host_api_v1::invoke_native` (never from `on_key`,
//! `register_hud` or `DllMain`).
//!
//! Confirmed argument layouts (1.0.2.1, `VISE docs/re-shards/hud-ui-camera-1.0.2.1.md:244-263`):
//! control queries take `(int pad/group, uint controlHash)` — the control group/index is the
//! FIRST cell (0, verified in-game by `leonida-map-tracker/native-overlay/src/pad_menu.h:209`
//! and `vise-menu/src/trainer.cpp:2509`) and the control action hash is the second
//! (`GET_CONTROL_NORMAL int,u32->f32`, `IS_CONTROL_PRESSED int,u32->b`).
//!
//! Two declared natives are deliberately not invoked:
//! - `PAD::IS_USING_KEYBOARD_AND_MOUSE` is a constant-0 stub in 1.0.2.1 (same re-shard
//!   `:32,263`), so the active device is derived from input activity instead (`features/gamepad`);
//! - `HUD::_UI_PROMPT_SET_CONTROL_ACTION(int promptHandle, uint controlHash)` needs a prompt
//!   handle created by the prompt register path, which the adapter does not own; calling it
//!   with a control hash as handle would be an ungrounded call.

use super::*;

use pets_core::api::legacy::gamepad::GamepadConfig;
use pets_core::api::ports::{GamepadPort, GamepadQuery};
use pets_native::NativeResult;
use pets_abi::VISE_OK;

/// Native invoker: production goes through `vise_host_api_v1::invoke_native`; tests inject a
/// deterministic recorder without calling the game.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

/// Canonical declared symbol -> authoritative generated 1.0.2.1 hash (28 `PAD::*` plus prompt).
/// No bare native hash literals appear in this file.
pub fn resolve_gamepad_native(symbol: &str) -> Option<u64> {
    match symbol {
        "PAD::DISABLE_CONTROL_ACTION" => Some(pets_abi::natives::PAD::DISABLE_CONTROL_ACTION),
        "PAD::ENABLE_CONTROL_ACTION" => Some(pets_abi::natives::PAD::ENABLE_CONTROL_ACTION),
        "PAD::GET_CONTROL_HOW_LONG_AGO" => Some(pets_abi::natives::PAD::GET_CONTROL_HOW_LONG_AGO),
        "PAD::GET_CONTROL_NORMAL" => Some(pets_abi::natives::PAD::GET_CONTROL_NORMAL),
        "PAD::GET_CONTROL_UNBOUND_NORMAL" => {
            Some(pets_abi::natives::PAD::GET_CONTROL_UNBOUND_NORMAL)
        }
        "PAD::GET_CONTROL_VALUE" => Some(pets_abi::natives::PAD::GET_CONTROL_VALUE),
        "PAD::IS_CONTROL_JUST_PRESSED" => Some(pets_abi::natives::PAD::IS_CONTROL_JUST_PRESSED),
        "PAD::IS_CONTROL_JUST_RELEASED" => Some(pets_abi::natives::PAD::IS_CONTROL_JUST_RELEASED),
        "PAD::IS_CONTROL_PRESSED" => Some(pets_abi::natives::PAD::IS_CONTROL_PRESSED),
        "PAD::IS_CONTROL_RELEASED" => Some(pets_abi::natives::PAD::IS_CONTROL_RELEASED),
        "PAD::IS_LOOK_INVERTED" => Some(pets_abi::natives::PAD::IS_LOOK_INVERTED),
        "PAD::IS_USING_KEYBOARD_AND_MOUSE" => {
            Some(pets_abi::natives::PAD::IS_USING_KEYBOARD_AND_MOUSE)
        }
        "PAD::SET_CONTROL_SHAKE" => Some(pets_abi::natives::PAD::SET_CONTROL_SHAKE),
        "PAD::SET_CONTROL_VALUE_NEXT_FRAME" => {
            Some(pets_abi::natives::PAD::SET_CONTROL_VALUE_NEXT_FRAME)
        }
        "PAD::SET_INPUT_EXCLUSIVE" => Some(pets_abi::natives::PAD::SET_INPUT_EXCLUSIVE),
        "PAD::STOP_CONTROL_SHAKE" => Some(pets_abi::natives::PAD::STOP_CONTROL_SHAKE),
        "PAD::_ADD_CONTROL_REQUEST" => Some(pets_abi::natives::PAD::_ADD_CONTROL_REQUEST),
        "PAD::_ADD_CONTROL_REQUEST_THIS_FRAME" => {
            Some(pets_abi::natives::PAD::_ADD_CONTROL_REQUEST_THIS_FRAME)
        }
        "PAD::_CLEAR_PAD_TRIGGER_EFFECT" => {
            Some(pets_abi::natives::PAD::_CLEAR_PAD_TRIGGER_EFFECT)
        }
        "PAD::_DEACTIVATE_CONTROL_REQUEST" => {
            Some(pets_abi::natives::PAD::_DEACTIVATE_CONTROL_REQUEST)
        }
        "PAD::_DEACTIVATE_CONTROL_TOGGLE" => {
            Some(pets_abi::natives::PAD::_DEACTIVATE_CONTROL_TOGGLE)
        }
        "PAD::_DEBOUNCE_CONTROL_ACTION" => Some(pets_abi::natives::PAD::_DEBOUNCE_CONTROL_ACTION),
        "PAD::_DOES_CONTROL_REQUEST_EXIST" => {
            Some(pets_abi::natives::PAD::_DOES_CONTROL_REQUEST_EXIST)
        }
        "PAD::_GET_GAMEPLAY_PRESET_LAYER" => {
            Some(pets_abi::natives::PAD::_GET_GAMEPLAY_PRESET_LAYER)
        }
        "PAD::_GET_INPUT_ACTION_FOR_SCRIPT" => {
            Some(pets_abi::natives::PAD::_GET_INPUT_ACTION_FOR_SCRIPT)
        }
        "PAD::_GET_INPUT_LAYER_PRESET" => Some(pets_abi::natives::PAD::_GET_INPUT_LAYER_PRESET),
        "PAD::_IS_MOTION_TRIGGER_SETTING_ENABLED" => {
            Some(pets_abi::natives::PAD::_IS_MOTION_TRIGGER_SETTING_ENABLED)
        }
        "PAD::_SET_PAD_TRIGGER_EFFECT" => Some(pets_abi::natives::PAD::_SET_PAD_TRIGGER_EFFECT),
        "HUD::_UI_PROMPT_SET_CONTROL_ACTION" => {
            Some(pets_abi::natives::HUD::_UI_PROMPT_SET_CONTROL_ACTION)
        }
        _ => None,
    }
}

/// One declared native call with authoritative hash and unconfirmed candidate cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GamepadCallPlan {
    pub symbol: String,
    pub hash: u64,
    pub cells: Vec<u64>,
}

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Host-side gamepad poller constructed on the script tick.
pub struct GamepadAdapter {
    pub cfg: GamepadConfig,
    invoke: NativeInvoke,
}

impl GamepadAdapter {
    pub fn embedded() -> Self {
        Self::with_config(GamepadConfig::embedded(), production_invoke)
    }

    /// Construct from a runtime-loaded `config/gamepad.json` (embedded fallback included).
    pub fn from_config(cfg: GamepadConfig) -> Self {
        Self::with_config(cfg, production_invoke)
    }

    pub fn with_config(cfg: GamepadConfig, invoke: NativeInvoke) -> Self {
        Self { cfg, invoke }
    }

    /// True only after both native argument slots and control action hashes are confirmed.
    pub fn ready(&self) -> bool {
        self.cfg.signature_confirmed && self.cfg.control_hashes_confirmed
    }

    fn call(&self, symbol: &str, cells: Vec<u64>) -> Option<NativeResult> {
        if !self.cfg.signature_confirmed {
            return None;
        }
        let hash = resolve_gamepad_native(symbol)?;
        (self.invoke)(hash, &cells)
    }

    fn control_hashes(&self, button: &str) -> Option<&[u32]> {
        if !self.cfg.control_hashes_confirmed {
            return None;
        }
        let def = self.cfg.button(button)?;
        (!def.control_hashes.is_empty()).then_some(def.control_hashes.as_slice())
    }

    /// Declarative call plan for diagnostics and T18 calibration; no native is invoked here.
    pub fn declared_plan(&self) -> Vec<GamepadCallPlan> {
        let sample = self
            .cfg
            .buttons
            .iter()
            .find(|b| !b.control_hashes.is_empty())
            .and_then(|b| b.control_hashes.first().copied());
        self.cfg
            .native_calls
            .iter()
            .filter_map(|symbol| {
                let hash = resolve_gamepad_native(symbol)?;
                let cells = match sample {
                    Some(control) if self.cfg.control_hashes_confirmed => {
                        vec![self.cfg.pad_index, control as u64]
                    }
                    _ => vec![self.cfg.pad_index],
                };
                Some(GamepadCallPlan { symbol: symbol.clone(), hash, cells })
            })
            .collect()
    }
}

impl GamepadPort for GamepadAdapter {
    /// `PAD::IS_USING_KEYBOARD_AND_MOUSE` is a constant-0 stub in 1.0.2.1, so it is not called and
    /// the poller derives the device from input activity instead.
    fn using_keyboard_and_mouse(&self) -> Option<bool> {
        None
    }

    fn control(&self, button: &str, query: GamepadQuery) -> Option<bool> {
        if !self.cfg.signature_confirmed {
            return None;
        }
        let symbol = self.cfg.query_native(query)?;
        let hashes = self.control_hashes(button)?;
        let mut answered = false;
        for &control in hashes {
            let cells = vec![self.cfg.pad_index, control as u64];
            if let Some(result) = self.call(symbol, cells) {
                answered = true;
                if result.bool(0) {
                    return Some(true);
                }
            }
        }
        answered.then_some(false)
    }

    fn axis(&self, axis: &str) -> Option<f32> {
        let symbol = self.cfg.query_native(GamepadQuery::Normal)?;
        let control = *self.cfg.axis_hashes.get(axis)?;
        if control == 0 {
            return None;
        }
        let result = self.call(symbol, vec![self.cfg.pad_index, control as u64])?;
        Some(result.f32(0))
    }

    /// No prompt handle is owned by the adapter, so the prompt control action is never set.
    fn set_prompt_action(&self, _button: &str, _action_key: &str) -> bool {
        false
    }
}

/// Emit one rising or falling pad edge to `K9Host::on_event` so `self.pad` bits and the
/// 80 ms poll pulse stay in sync with the `PAD::*` poller.
pub fn emit_host_pad_edge(h: &mut K9Host, vk: i32, down: bool) {
    if down {
        h.on_event(vk as u32, false, false);
    } else {
        h.on_event(vk as u32, true, true);
    }
}

/// Clear K9Host pad bits and per-VK `Input` hold timers on disconnect, pause or focus loss.
pub fn clear_host_pad(h: &mut K9Host, pad_vks: &[i32]) {
    h.input.clear_pad(pad_vks);
    h.keys.clear_pad(pad_vks);
    for &vk in pad_vks {
        emit_host_pad_edge(h, vk, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::gamepad::EMBEDDED_GAMEPAD_JSON;

    /// Embedded config with both confirmation flags forced off (the pre-calibration state).
    fn unconfirmed_cfg() -> GamepadConfig {
        let raw = EMBEDDED_GAMEPAD_JSON
            .replace("\"signature_confirmed\": true", "\"signature_confirmed\": false")
            .replace("\"control_hashes_confirmed\": true", "\"control_hashes_confirmed\": false");
        GamepadConfig::parse(&raw).expect("unconfirmed test config must parse")
    }

    fn confirmed_cfg() -> GamepadConfig {
        GamepadConfig::embedded()
    }

    #[test]
    fn resolver_maps_every_declared_pad_symbol_to_generated_hash() {
        let cfg = GamepadConfig::embedded();
        assert_eq!(cfg.native_calls.iter().filter(|n| n.starts_with("PAD::")).count(), 28);
        for name in &cfg.native_calls {
            assert!(resolve_gamepad_native(name).is_some(), "unresolved symbol {name}");
        }
        assert_eq!(
            resolve_gamepad_native("PAD::IS_CONTROL_PRESSED"),
            Some(pets_abi::natives::PAD::IS_CONTROL_PRESSED)
        );
        assert_eq!(
            resolve_gamepad_native("PAD::GET_CONTROL_NORMAL"),
            Some(pets_abi::natives::PAD::GET_CONTROL_NORMAL)
        );
        assert_eq!(
            resolve_gamepad_native("PAD::IS_USING_KEYBOARD_AND_MOUSE"),
            Some(pets_abi::natives::PAD::IS_USING_KEYBOARD_AND_MOUSE)
        );
        assert_eq!(
            resolve_gamepad_native("HUD::_UI_PROMPT_SET_CONTROL_ACTION"),
            Some(pets_abi::natives::HUD::_UI_PROMPT_SET_CONTROL_ACTION)
        );
        assert_eq!(resolve_gamepad_native("PAD::NO_SUCH_NATIVE"), None);
    }

    #[test]
    fn declared_plan_uses_authoritative_hashes_without_invoking() {
        let adapter = GamepadAdapter::embedded();
        assert!(adapter.ready());
        let plan = adapter.declared_plan();
        assert_eq!(plan.len(), GamepadConfig::embedded().native_calls.len());
        assert!(plan.iter().all(|c| resolve_gamepad_native(&c.symbol) == Some(c.hash)));
        // Control queries are planned as [pad index, control hash], never the reverse.
        let pressed = plan
            .iter()
            .find(|c| c.symbol == "PAD::IS_CONTROL_PRESSED")
            .expect("pressed plan entry");
        let cfg = GamepadConfig::embedded();
        assert_eq!(pressed.cells, vec![cfg.pad_index, cfg.button("A").unwrap().control_hashes[0] as u64]);
    }

    std::thread_local! {
        static RECORD: std::cell::RefCell<Vec<(u64, Vec<u64>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static PRESSED: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static AXIS_VALUE: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    }

    /// Records every invoked native and answers like the game on 1.0.2.1:
    /// control queries read the control group first and the control hash second.
    fn record(hash: u64, args: &[u64]) -> Option<NativeResult> {
        RECORD.with(|r| r.borrow_mut().push((hash, args.to_vec())));
        let control = args.get(1).copied().unwrap_or(0) as u32;
        let value: u64 = match hash {
            pets_abi::natives::PAD::IS_CONTROL_PRESSED
            | pets_abi::natives::PAD::IS_CONTROL_JUST_PRESSED
            | pets_abi::natives::PAD::IS_CONTROL_JUST_RELEASED
            | pets_abi::natives::PAD::IS_CONTROL_RELEASED => {
                PRESSED.with(|p| p.borrow().contains(&control)) as u64
            }
            pets_abi::natives::PAD::GET_CONTROL_NORMAL => AXIS_VALUE.with(|v| v.get()).to_bits() as u64,
            _ => 0,
        };
        Some(NativeResult::from_vise_returns(&[value, 0, 0, 0]))
    }

    fn take_calls() -> Vec<(u64, Vec<u64>)> {
        RECORD.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    fn press_only(controls: &[u32]) {
        PRESSED.with(|p| *p.borrow_mut() = controls.to_vec());
    }

    #[test]
    fn unconfirmed_flags_invoke_no_native() {
        take_calls();
        press_only(&[]);
        let adapter = GamepadAdapter::with_config(unconfirmed_cfg(), record);
        assert!(!adapter.ready());
        assert_eq!(GamepadPort::using_keyboard_and_mouse(&adapter), None);
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::Pressed), None);
        assert_eq!(GamepadPort::axis(&adapter, "LX"), None);
        assert!(!GamepadPort::set_prompt_action(&adapter, "A", "confirm"));
        assert!(take_calls().is_empty());
    }

    #[test]
    fn confirmed_flags_poll_pad_index_then_control_hash() {
        take_calls();
        press_only(&[]);
        AXIS_VALUE.with(|v| v.set(1.0));
        let adapter = GamepadAdapter::with_config(confirmed_cfg(), record);
        let cfg = GamepadConfig::embedded();
        assert!(adapter.ready());
        // Device native is a constant-0 stub on 1.0.2.1: never called, so no device answer.
        assert_eq!(GamepadPort::using_keyboard_and_mouse(&adapter), None);
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::Pressed), Some(false));
        let a_hashes = cfg.button("A").unwrap().control_hashes.clone();
        assert_eq!(a_hashes.len(), 3);
        let calls = take_calls();
        assert_eq!(calls.len(), a_hashes.len(), "every family hash is tried in order");
        for (i, (native, cells)) in calls.iter().enumerate() {
            assert_eq!(*native, pets_abi::natives::PAD::IS_CONTROL_PRESSED);
            assert_eq!(*cells, vec![cfg.pad_index, a_hashes[i] as u64], "cells are [pad index, control hash]");
        }
        // Axis: GET_CONTROL_NORMAL(pad index, control hash of INPUT_MOVE_LR).
        assert_eq!(GamepadPort::axis(&adapter, "LX"), Some(1.0));
        let calls = take_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, pets_abi::natives::PAD::GET_CONTROL_NORMAL);
        assert_eq!(calls[0].1, vec![cfg.pad_index, 0x4D8F_B4C1]);
        // LT/RT have no confirmed control hash and half-axes are never queried.
        assert_eq!(GamepadPort::control(&adapter, "LT", GamepadQuery::Pressed), None);
        assert_eq!(GamepadPort::axis(&adapter, "LT"), None);
        assert!(!GamepadPort::set_prompt_action(&adapter, "A", "confirm"));
        assert!(take_calls().is_empty(), "no ungrounded prompt or LT/RT native call");
    }

    #[test]
    fn control_accepts_any_control_family_and_short_circuits() {
        take_calls();
        // A pressed through the frontend family (INPUT_FRONTEND_ACCEPT, the last of the three).
        press_only(&[0xC7B5_340A]);
        let adapter = GamepadAdapter::with_config(confirmed_cfg(), record);
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::Pressed), Some(true));
        let calls = take_calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].1[1], 0x43DB_F61F);
        assert_eq!(calls[2].1[1], 0xC7B5_340A);
        // An earlier family hit stops the chain.
        press_only(&[0x43DB_F61F, 0xC7B5_340A]);
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::Pressed), Some(true));
        assert_eq!(take_calls().len(), 1);
        // Back through the script-pad family (INPUT_SCRIPT_RRIGHT).
        press_only(&[0x22A3_B800]);
        assert_eq!(GamepadPort::control(&adapter, "B", GamepadQuery::Pressed), Some(true));
        assert_eq!(take_calls().len(), 2);
    }

    #[test]
    fn unknown_button_and_symbol_are_rejected() {
        take_calls();
        press_only(&[]);
        let adapter = GamepadAdapter::with_config(confirmed_cfg(), record);
        assert_eq!(GamepadPort::control(&adapter, "NO_SUCH", GamepadQuery::Pressed), None);
        assert_eq!(GamepadPort::axis(&adapter, "NO_SUCH"), None);
        assert!(!GamepadPort::set_prompt_action(&adapter, "NO_SUCH", "x"));
        assert!(take_calls().is_empty());
    }
}
