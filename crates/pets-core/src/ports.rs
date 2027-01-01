//! Port traits (ports-and-adapters boundary, §12.2 / §12.6).
//!
//! `pets-core` stays pure safe Rust: every host side effect is expressed as a trait here
//! and implemented in `pets-host::adapters` (or injected by the composition root).
//! An absent port is reported as `None` from [`Ports`] — never fabricates a substitute adapter.
//! No trait has a default "do nothing" body.

use crate::model::{
    ActionId, AssetEntry, AssetError, AssetId, AssetKind, DrawImageSpec, DrawRectSpec,
    DrawTextSpec, GameUiRow, GameUiValue, KeyBinding, KeyEvent, MenuAction, MenuSpec, OutfitEntry,
    PortError, RowId, StorageError, ViewMode,
};

/// Host-level capabilities, logging, host event bus and notifications.
pub trait HostPort {
    fn log(&self, line: &str);
    fn emit_event(&self, name: &str, payload_json: &str);
    fn notify(&self, text: &str);
    fn has_capability(&self, name: &str) -> bool;
    fn is_menu_open(&self) -> bool;
}

/// Monotonic wall time and script-tick delta source.
pub trait ClockPort {
    fn now_seconds(&self) -> f64;
    fn tick_dt_seconds(&self) -> f32;
}

/// Atomic save/configuration storage; only the engine may request writes.
pub trait StoragePort {
    fn exists(&self, path: &str) -> bool;
    fn read(&self, path: &str) -> Result<Vec<u8>, StorageError>;
    fn write_atomic(&self, path: &str, bytes: &[u8]) -> Result<(), StorageError>;
    fn remove(&self, path: &str) -> Result<(), StorageError>;
}

/// Overlay drawing (VISE `vise_draw_api_v1` adapter).
pub trait DrawPort {
    fn text(&mut self, spec: &DrawTextSpec);
    fn rect(&mut self, spec: &DrawRectSpec);
    fn image(&mut self, spec: &DrawImageSpec);
}

/// Native settings UI (VISE `vise_gameui_api_v1` adapter).
pub trait GameUiPort {
    fn is_open(&self) -> bool;
    fn focused_row(&self) -> Option<RowId>;
    fn set_rows(&mut self, rows: &[GameUiRow]) -> Result<(), PortError>;
    fn row_value(&self, row: RowId) -> Option<GameUiValue>;
}

/// Global `register_key` queue and data-driven key bindings.
pub trait KeyPort {
    fn next_event(&mut self) -> Option<KeyEvent>;
    fn bindings(&self) -> &[KeyBinding];
    fn resolve_action(&self, vk: u32, mods: u32) -> Option<ActionId>;
}

/// Outfit catalog view over the unified `AssetProvider` (§12.6, no second source of truth).
///
/// Returns owned `OutfitEntry` values built on demand from `AssetEntry` so an adapter can
/// implement this view without storing a second catalogue.
pub trait OutfitCatalogPort {
    fn entries(&self, species: &str) -> Vec<OutfitEntry>;
    fn find(&self, id: &AssetId) -> Option<OutfitEntry>;
}

/// Unified declarative asset catalog (§12.6 standard interface).
pub trait AssetProvider {
    fn catalog(&self) -> &[AssetEntry];
    fn resolve(&self, id: &str) -> Result<&AssetEntry, AssetError>;
    fn list(&self, kind: AssetKind, species: &str) -> Vec<&AssetEntry>;
    fn validate(&self) -> Vec<AssetError>;
}

/// Camera view/FOV control for shared first-person bird view .
pub trait CameraPort {
    fn view_mode(&self) -> ViewMode;
    fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError>;
    fn fov(&self) -> f32;
    fn set_fov(&mut self, fov: f32) -> Result<(), PortError>;
}

/// Floating interaction menu (L1 dual-protagonist panel / native context).
pub trait MenuPort {
    fn is_open(&self) -> bool;
    fn open(&mut self, spec: &MenuSpec) -> Result<(), PortError>;
    fn close(&mut self);
    fn selected_action(&self) -> Option<MenuAction>;
}

/// Event counters and structured telemetry emitted by the engine.
pub trait TelemetryPort {
    fn record(&self, event_name: &str, command_name: &str);
    fn counter(&self, event_name: &str) -> u64;
}

/// Which declared `PAD::*` query a gamepad poll asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadQuery {
    Pressed,
    JustPressed,
    JustReleased,
    Released,
    Normal,
    Value,
    HowLongAgo,
}

impl GamepadQuery {
    pub fn as_str(self) -> &'static str {
        match self {
            GamepadQuery::Pressed => "pressed",
            GamepadQuery::JustPressed => "just_pressed",
            GamepadQuery::JustReleased => "just_released",
            GamepadQuery::Released => "released",
            GamepadQuery::Normal => "normal",
            GamepadQuery::Value => "value",
            GamepadQuery::HowLongAgo => "how_long_ago",
        }
    }
}

/// Gamepad state polling over `PAD::*` natives, called only on the script tick.
///
/// VISE exposes no independent gamepad callback; the host adapter implements this port
/// by invoking named `pets_abi::natives::PAD::*` symbols with candidate cells declared in
/// `config/gamepad.json`. When `signature_confirmed` is false every query returns `None`
/// and no native is invoked (no fabricated input).
pub trait GamepadPort {
    /// Result of `PAD::IS_USING_KEYBOARD_AND_MOUSE`.
    fn using_keyboard_and_mouse(&self) -> Option<bool>;
    /// Poll one declared button with one of the `PAD::IS_CONTROL_*` / `GET_CONTROL_*` queries.
    fn control(&self, button: &str, query: GamepadQuery) -> Option<bool>;
    /// Normalized left-stick axis in `-1.0..=1.0`.
    fn axis(&self, axis: &str) -> Option<f32>;
    /// Sync the native prompt icon via `HUD::_UI_PROMPT_SET_CONTROL_ACTION`.
    fn set_prompt_action(&self, button: &str, action_key: &str) -> bool;
}

/// Port bundle injected into [`crate::api::PetsEngine`] at the composition root.
///
/// `None` means the corresponding adapter has not been wired yet; the engine never
/// fabricates a substitute adapter or performs hidden host I/O.
pub trait Ports {
    fn host(&self) -> Option<&dyn HostPort>;
    fn clock(&self) -> Option<&dyn ClockPort>;
    fn storage(&self) -> Option<&dyn StoragePort>;
    fn draw(&self) -> Option<&dyn DrawPort>;
    fn game_ui(&self) -> Option<&dyn GameUiPort>;
    fn keys(&self) -> Option<&dyn KeyPort>;
    fn outfits(&self) -> Option<&dyn OutfitCatalogPort>;
    fn assets(&self) -> Option<&dyn AssetProvider>;
    fn camera(&self) -> Option<&dyn CameraPort>;
    fn menu(&self) -> Option<&dyn MenuPort>;
    fn telemetry(&self) -> Option<&dyn TelemetryPort>;
}
