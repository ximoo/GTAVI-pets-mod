//! VISE `PAD::*` script-tick polling adapter (§3.7).
//!
//! VISE C ABI has no gamepad callback. This adapter resolves every declared `PAD::*` native
//! through the build-time generated `pets_abi::natives` symbol table and invokes it only from
//! the script tick through `vise_host_api_v1::invoke_native` (never from `on_key`,
//! `register_hud` or `DllMain`). Candidate argument slots and control action hashes are
//! declared in `config/gamepad.json`; until `signature_confirmed` and
//! `control_hashes_confirmed` are calibrated, every query returns `None` and no native runs.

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

    fn control_cells(&self, button: &str) -> Option<Vec<u64>> {
        if !self.cfg.control_hashes_confirmed {
            return None;
        }
        let def = self.cfg.button(button)?;
        Some(vec![def.control_hash as u64, self.cfg.pad_index])
    }

    fn axis_cells(&self, axis: &str) -> Option<Vec<u64>> {
        if !self.cfg.control_hashes_confirmed {
            return None;
        }
        let hash = *self.cfg.axis_hashes.get(axis)?;
        Some(vec![hash as u64, self.cfg.pad_index])
    }

    /// Declarative call plan for diagnostics and T18 calibration; no native is invoked here.
    pub fn declared_plan(&self) -> Vec<GamepadCallPlan> {
        self.cfg
            .native_calls
            .iter()
            .filter_map(|symbol| {
                let hash = resolve_gamepad_native(symbol)?;
                let cells = if self.cfg.control_hashes_confirmed {
                    self.cfg
                        .buttons
                        .first()
                        .map(|b| vec![b.control_hash as u64, self.cfg.pad_index])
                        .unwrap_or_else(|| vec![self.cfg.pad_index])
                } else {
                    vec![self.cfg.pad_index]
                };
                Some(GamepadCallPlan { symbol: symbol.clone(), hash, cells })
            })
            .collect()
    }
}

impl GamepadPort for GamepadAdapter {
    fn using_keyboard_and_mouse(&self) -> Option<bool> {
        let result = self.call(&self.cfg.device_native, vec![self.cfg.pad_index])?;
        Some(result.bool(0))
    }

    fn control(&self, button: &str, query: GamepadQuery) -> Option<bool> {
        let symbol = self.cfg.query_native(query)?;
        let cells = self.control_cells(button)?;
        let result = self.call(symbol, cells)?;
        Some(result.bool(0))
    }

    fn axis(&self, axis: &str) -> Option<f32> {
        let symbol = self.cfg.query_native(GamepadQuery::Normal)?;
        let cells = self.axis_cells(axis)?;
        let result = self.call(symbol, cells)?;
        Some(result.f32(0))
    }

    fn set_prompt_action(&self, button: &str, _action_key: &str) -> bool {
        let Some(cells) = self.control_cells(button) else { return false };
        let Some(result) = self.call(&self.cfg.prompt_native, cells) else { return false };
        result.bool(0)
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

    fn confirmed_cfg() -> GamepadConfig {
        let raw = EMBEDDED_GAMEPAD_JSON
            .replace("\"signature_confirmed\": false", "\"signature_confirmed\": true")
            .replace("\"control_hashes_confirmed\": false", "\"control_hashes_confirmed\": true")
            .replace("\"control_hash\": 0", "\"control_hash\": 99");
        GamepadConfig::parse(&raw).expect("confirmed test config must parse")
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
        assert!(!adapter.ready());
        let plan = adapter.declared_plan();
        assert_eq!(plan.len(), GamepadConfig::embedded().native_calls.len());
        assert!(plan.iter().all(|c| resolve_gamepad_native(&c.symbol) == Some(c.hash)));
    }

    std::thread_local! {
        static RECORD: std::cell::RefCell<Vec<(u64, Vec<u64>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn record(hash: u64, args: &[u64]) -> Option<NativeResult> {
        RECORD.with(|r| r.borrow_mut().push((hash, args.to_vec())));
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn take_calls() -> Vec<(u64, Vec<u64>)> {
        RECORD.with(|r| std::mem::take(&mut *r.borrow_mut()))
    }

    #[test]
    fn unconfirmed_signature_invokes_no_native() {
        take_calls();
        let adapter = GamepadAdapter::with_config(GamepadConfig::embedded(), record);
        assert!(!adapter.ready());
        assert_eq!(GamepadPort::using_keyboard_and_mouse(&adapter), None);
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::JustPressed), None);
        assert_eq!(GamepadPort::axis(&adapter, "LX"), None);
        assert!(!GamepadPort::set_prompt_action(&adapter, "A", "confirm"));
        assert!(take_calls().is_empty());
    }

    #[test]
    fn confirmed_signature_invokes_named_natives_with_declared_cells() {
        take_calls();
        let adapter = GamepadAdapter::with_config(confirmed_cfg(), record);
        assert!(adapter.ready());
        assert_eq!(GamepadPort::using_keyboard_and_mouse(&adapter), Some(true));
        assert_eq!(GamepadPort::control(&adapter, "A", GamepadQuery::JustPressed), Some(true));
        assert_eq!(GamepadPort::axis(&adapter, "LX"), Some(f32::from_bits(1)));
        assert!(GamepadPort::set_prompt_action(&adapter, "A", "confirm"));
        let calls = take_calls();
        assert_eq!(calls.len(), 4);
        assert_eq!(calls[0].0, pets_abi::natives::PAD::IS_USING_KEYBOARD_AND_MOUSE);
        assert_eq!(calls[1].0, pets_abi::natives::PAD::IS_CONTROL_JUST_PRESSED);
        assert_eq!(calls[1].1, vec![99, 0]);
        assert_eq!(calls[2].0, pets_abi::natives::PAD::GET_CONTROL_NORMAL);
        assert_eq!(calls[3].0, pets_abi::natives::HUD::_UI_PROMPT_SET_CONTROL_ACTION);
    }

    #[test]
    fn unknown_button_and_symbol_are_rejected() {
        take_calls();
        let adapter = GamepadAdapter::with_config(confirmed_cfg(), record);
        assert_eq!(GamepadPort::control(&adapter, "NO_SUCH", GamepadQuery::Pressed), None);
        assert_eq!(GamepadPort::axis(&adapter, "NO_SUCH"), None);
        assert!(!GamepadPort::set_prompt_action(&adapter, "NO_SUCH", "x"));
        assert!(take_calls().is_empty());
    }
}
