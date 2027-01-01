//! Stable domain API facade (`pets_core::api`, §12.3).
//!
//! All UI, menu, settings, interaction and save mutations enter through
//! [`PetsEngine::dispatch`] as a [`Command`], update [`EngineState`] and yield [`Event`]s.
//! Internal `pets-core` modules are not part of this contract; `gta-vi-pets` depends on
//! this facade only.

use std::fmt;
use std::path::Path;

pub use crate::config::{
    ui_layout, ui_layout_load, ui_layout_parse, Config, UiColors, UiGeometry, UiLayout,
    UiSettings, EMBEDDED_UI_LAYOUT_JSON,
};
pub use crate::i18n::{tr, Language};
pub use crate::set_logger;
pub use crate::state::{EngineState, Lifecycle};

/// Frozen 0.1.0 K9 core surface re-exported through the stable `api` facade (§12.2 / §12.5 S2).
///
/// Every implementation module is `pub(crate)` at the crate root; host adapters and the
/// composition root may reach the not-yet-migrated K9 state machine only through `api::legacy`.
/// New features must use `Command` → `EngineState` → `Event` and `Ports` above, never this module.
pub mod legacy {
    pub mod bonding { pub use crate::bonding::*; }
    pub mod breeds { pub use crate::breeds::*; }
    pub mod config { pub use crate::config::*; }
    pub mod hud { pub use crate::hud::*; }
    pub mod hud_vis { pub use crate::hud_vis::*; }
    pub mod i18n { pub use crate::i18n::*; }
    pub mod input { pub use crate::input::*; }
    pub mod looks { pub use crate::looks::*; }
    pub mod menu { pub use crate::menu::*; }
    pub mod natives { pub use crate::natives::*; }
    pub mod persist { pub use crate::persist::*; }
    pub mod pet { pub use crate::pet::*; }
    pub mod pet_blip { pub use crate::pet_blip::*; }
    pub mod platform { pub use crate::platform::*; }
    pub mod ports_assets { pub use crate::ports_assets::*; }
    pub mod vehicle { pub use crate::vehicle::*; }
    pub mod whistle { pub use crate::whistle::*; }
    pub mod wildlife { pub use crate::wildlife::*; }
    pub mod appearance { pub use crate::features::appearance::*; }
    pub mod assets { pub use crate::features::assets::*; }
    pub mod bag { pub use crate::features::bag::*; }
    pub mod birdview { pub use crate::features::birdview::*; }
    pub mod bond { pub use crate::features::bond::*; }
    pub mod capability { pub use crate::features::capability::*; }
    pub mod clearance { pub use crate::features::clearance::*; }
    pub mod fence { pub use crate::features::fence::*; }
    pub mod interact { pub use crate::features::interact::*; }
    pub mod interact_menu { pub use crate::features::interact_menu::*; }
    pub mod keymap { pub use crate::features::keymap::*; }
    pub mod mark { pub use crate::features::mark::*; }
    pub mod mount { pub use crate::features::mount::*; }
    pub mod release { pub use crate::features::release::*; }
    pub mod saddlebag { pub use crate::features::saddlebag::*; }
    pub mod rename { pub use crate::features::rename::*; }
    pub mod rename_ui { pub use crate::features::rename_ui::*; }
    pub mod settings { pub use crate::features::settings::*; }
    pub mod companion { pub use crate::features::companion::*; }
    pub mod mood { pub use crate::features::mood::*; }
    pub mod outfit { pub use crate::features::outfit::*; }
    pub mod play { pub use crate::features::play::*; }
    pub mod r#trait { pub use crate::features::r#trait::*; }
    pub mod gamepad { pub use crate::features::gamepad::*; }
}

/// Semantic API version; same-major / <=-minor is append-only compatible (§12.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ApiVersion {
    pub major: u16,
    pub minor: u16,
    pub patch: u16,
}

impl ApiVersion {
    /// Current Rust domain API version (protocol version, not a business limit).
    pub const CURRENT: Self = Self { major: 1, minor: 0, patch: 0 };

    pub fn is_compatible_with(self, current: Self) -> bool {
        self.major == current.major && self.minor <= current.minor
    }
}

impl fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Commands are the sole input that may mutate [`EngineState`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Command {
    Initialize { api_version: ApiVersion },
    SetEnabled { enabled: bool },
    Tick { dt_seconds: f32 },
    Shutdown,
}

impl Command {
    /// Stable name used by telemetry and dispatch logs.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Initialize { .. } => "Initialize",
            Self::SetEnabled { .. } => "SetEnabled",
            Self::Tick { .. } => "Tick",
            Self::Shutdown => "Shutdown",
        }
    }
}

/// Domain events emitted by state transitions; drive drawing, toasts, logs and persistence.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    Initialized { version: ApiVersion },
    EnabledChanged { enabled: bool },
    Ticked { dt_seconds: f32, elapsed_seconds: f64 },
    Shutdown { elapsed_seconds: f64 },
}

impl Event {
    /// Stable name used by telemetry and diagnostic logs.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Initialized { .. } => "Initialized",
            Self::EnabledChanged { .. } => "EnabledChanged",
            Self::Ticked { .. } => "Ticked",
            Self::Shutdown { .. } => "Shutdown",
        }
    }
}

/// Enumerated API errors; no panic crosses the API boundary.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PetsError {
    UnsupportedApiVersion { requested: ApiVersion, current: ApiVersion },
    InvalidStateTransition { from: Lifecycle, command: &'static str },
    InvalidTickDelta { dt_seconds: f32 },
    EngineShutdown,
}

impl fmt::Display for PetsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedApiVersion { requested, current } => {
                write!(f, "unsupported api version {requested} (current {current})")
            }
            Self::InvalidStateTransition { from, command } => {
                write!(f, "invalid transition {command} from {from:?}")
            }
            Self::InvalidTickDelta { dt_seconds } => write!(f, "invalid tick delta {dt_seconds}"),
            Self::EngineShutdown => f.write_str("engine is shut down"),
        }
    }
}

impl std::error::Error for PetsError {}

pub type PetsResult<T> = Result<T, PetsError>;

/// Port bundle contract implemented by the composition root (trait only; §12.2).
pub use crate::ports::{self, Ports};

/// Load INI configuration through the stable facade (read-only; no state mutation).
pub fn load_config(dir: &Path) -> Config {
    crate::config::config_load(dir)
}

/// Single gatekeeper for domain state: owns `EngineState` and injected `Ports`.
pub struct PetsEngine {
    ports: Box<dyn Ports>,
    state: EngineState,
}

impl PetsEngine {
    pub fn new(ports: Box<dyn Ports>) -> Self {
        Self {
            ports,
            state: EngineState::default(),
        }
    }

    pub fn version(&self) -> ApiVersion {
        ApiVersion::CURRENT
    }

    /// Read-only view of the state root; no public mutator exists outside `dispatch`.
    pub fn state(&self) -> &EngineState {
        &self.state
    }

    pub fn ports(&self) -> &dyn Ports {
        self.ports.as_ref()
    }

    /// Apply one command atomically and report the resulting events to telemetry/host.
    pub fn dispatch(&mut self, command: Command) -> PetsResult<Vec<Event>> {
        let command_name = command.name();
        let events = crate::state::handle(&mut self.state, command, self.ports.as_ref())?;
        if let Some(telemetry) = self.ports.telemetry() {
            for event in &events {
                telemetry.record(event.name(), command_name);
            }
        }
        if let Some(host) = self.ports.host() {
            for event in &events {
                host.log(&format!("api: event={} seq={}", event.name(), self.state.event_seq()));
            }
        }
        Ok(events)
    }

    /// Apply commands in order, stopping on the first error; earlier accepted commands remain.
    pub fn dispatch_all(
        &mut self,
        commands: impl IntoIterator<Item = Command>,
    ) -> PetsResult<Vec<Event>> {
        let mut all = Vec::new();
        for command in commands {
            all.extend(self.dispatch(command)?);
        }
        Ok(all)
    }
}

/// In-memory recording port bundle for offline contract tests (no host I/O, every call recorded).
#[cfg(test)]
pub(crate) mod test_support {
    use crate::model::{
        ActionId, AssetEntry, AssetError, AssetId, AssetKind, DrawImageSpec, DrawRectSpec,
        DrawTextSpec, GameUiRow, GameUiValue, KeyBinding, KeyEvent, MenuAction, MenuSpec,
        OutfitEntry, PortError, RowId, StorageError, ViewMode,
    };
    use crate::ports::{
        AssetProvider, CameraPort, ClockPort, DrawPort, GameUiPort, HostPort, KeyPort, MenuPort,
        OutfitCatalogPort, Ports, StoragePort, TelemetryPort,
    };
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct TestPorts {
        pub(crate) logs: Mutex<Vec<String>>,
        pub(crate) host_events: Mutex<Vec<(String, String)>>,
        pub(crate) notifications: Mutex<Vec<String>>,
        pub(crate) capabilities: BTreeMap<String, bool>,
        pub(crate) menu_open: bool,
        pub(crate) time_seconds: Mutex<f64>,
        pub(crate) files: Mutex<BTreeMap<String, Vec<u8>>>,
        pub(crate) draw_texts: Mutex<Vec<DrawTextSpec>>,
        pub(crate) draw_rects: Mutex<Vec<DrawRectSpec>>,
        pub(crate) draw_images: Mutex<Vec<DrawImageSpec>>,
        pub(crate) ui_open: bool,
        pub(crate) focused_row: Option<RowId>,
        pub(crate) ui_rows: Mutex<Vec<GameUiRow>>,
        pub(crate) key_queue: Mutex<VecDeque<KeyEvent>>,
        pub(crate) bindings: Vec<KeyBinding>,
        pub(crate) outfits: Vec<OutfitEntry>,
        pub(crate) assets: Vec<AssetEntry>,
        pub(crate) view_mode: Mutex<ViewMode>,
        pub(crate) fov: Mutex<f32>,
        pub(crate) menu: Mutex<Option<MenuSpec>>,
        pub(crate) menu_action: Option<MenuAction>,
        pub(crate) telemetry: Mutex<BTreeMap<String, u64>>,
    }

    impl HostPort for TestPorts {
        fn log(&self, line: &str) {
            self.logs.lock().unwrap().push(line.to_owned());
        }
        fn emit_event(&self, name: &str, payload_json: &str) {
            self.host_events
                .lock()
                .unwrap()
                .push((name.to_owned(), payload_json.to_owned()));
        }
        fn notify(&self, text: &str) {
            self.notifications.lock().unwrap().push(text.to_owned());
        }
        fn has_capability(&self, name: &str) -> bool {
            self.capabilities.get(name).copied().unwrap_or(false)
        }
        fn is_menu_open(&self) -> bool {
            self.menu_open
        }
    }

    impl ClockPort for TestPorts {
        fn now_seconds(&self) -> f64 {
            *self.time_seconds.lock().unwrap()
        }
        fn tick_dt_seconds(&self) -> f32 {
            let dt = *self.time_seconds.lock().unwrap();
            dt as f32
        }
    }

    impl StoragePort for TestPorts {
        fn exists(&self, path: &str) -> bool {
            self.files.lock().unwrap().contains_key(path)
        }
        fn read(&self, path: &str) -> Result<Vec<u8>, StorageError> {
            self.files
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or(StorageError::NotFound)
        }
        fn write_atomic(&self, path: &str, bytes: &[u8]) -> Result<(), StorageError> {
            self.files.lock().unwrap().insert(path.to_owned(), bytes.to_vec());
            Ok(())
        }
        fn remove(&self, path: &str) -> Result<(), StorageError> {
            self.files
                .lock()
                .unwrap()
                .remove(path)
                .map(|_| ())
                .ok_or(StorageError::NotFound)
        }
    }

    impl DrawPort for TestPorts {
        fn text(&mut self, spec: &DrawTextSpec) {
            self.draw_texts.lock().unwrap().push(spec.clone());
        }
        fn rect(&mut self, spec: &DrawRectSpec) {
            self.draw_rects.lock().unwrap().push(spec.clone());
        }
        fn image(&mut self, spec: &DrawImageSpec) {
            self.draw_images.lock().unwrap().push(spec.clone());
        }
    }

    impl GameUiPort for TestPorts {
        fn is_open(&self) -> bool {
            self.ui_open
        }
        fn focused_row(&self) -> Option<RowId> {
            self.focused_row
        }
        fn set_rows(&mut self, rows: &[GameUiRow]) -> Result<(), PortError> {
            *self.ui_rows.lock().unwrap() = rows.to_vec();
            Ok(())
        }
        fn row_value(&self, row: RowId) -> Option<GameUiValue> {
            self.ui_rows
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.id == row)
                .map(|r| r.value.clone())
        }
    }

    impl KeyPort for TestPorts {
        fn next_event(&mut self) -> Option<KeyEvent> {
            self.key_queue.lock().unwrap().pop_front()
        }
        fn bindings(&self) -> &[KeyBinding] {
            &self.bindings
        }
        fn resolve_action(&self, vk: u32, mods: u32) -> Option<ActionId> {
            self.bindings
                .iter()
                .find(|b| b.vk == vk && b.mods == mods)
                .map(|b| b.action.clone())
        }
    }

    impl OutfitCatalogPort for TestPorts {
        fn entries(&self, species: &str) -> Vec<OutfitEntry> {
            self.outfits.iter().filter(|e| e.species == species).cloned().collect()
        }
        fn find(&self, id: &AssetId) -> Option<OutfitEntry> {
            self.outfits.iter().find(|e| &e.id == id).cloned()
        }
    }

    impl AssetProvider for TestPorts {
        fn catalog(&self) -> &[AssetEntry] {
            &self.assets
        }
        fn resolve(&self, id: &str) -> Result<&AssetEntry, AssetError> {
            self.assets
                .iter()
                .find(|e| e.id == id)
                .ok_or(AssetError::UnknownNativeRef)
        }
        fn list(&self, kind: AssetKind, species: &str) -> Vec<&AssetEntry> {
            self.assets
                .iter()
                .filter(|e| e.kind == kind && e.species.iter().any(|s| s == species))
                .collect()
        }
        fn validate(&self) -> Vec<AssetError> {
            let mut seen = std::collections::BTreeSet::new();
            self.assets
                .iter()
                .filter_map(|e| (!seen.insert(e.id.as_str())).then_some(AssetError::DuplicateId))
                .collect()
        }
    }

    impl CameraPort for TestPorts {
        fn view_mode(&self) -> ViewMode {
            *self.view_mode.lock().unwrap()
        }
        fn set_view_mode(&mut self, mode: ViewMode) -> Result<(), PortError> {
            *self.view_mode.lock().unwrap() = mode;
            Ok(())
        }
        fn fov(&self) -> f32 {
            *self.fov.lock().unwrap()
        }
        fn set_fov(&mut self, fov: f32) -> Result<(), PortError> {
            if !fov.is_finite() || fov <= 0.0 {
                return Err(PortError::InvalidArgument);
            }
            *self.fov.lock().unwrap() = fov;
            Ok(())
        }
    }

    impl MenuPort for TestPorts {
        fn is_open(&self) -> bool {
            self.menu.lock().unwrap().is_some()
        }
        fn open(&mut self, spec: &MenuSpec) -> Result<(), PortError> {
            *self.menu.lock().unwrap() = Some(spec.clone());
            Ok(())
        }
        fn close(&mut self) {
            *self.menu.lock().unwrap() = None;
        }
        fn selected_action(&self) -> Option<MenuAction> {
            self.menu_action.clone()
        }
    }

    impl TelemetryPort for TestPorts {
        fn record(&self, event_name: &str, _command_name: &str) {
            *self.telemetry.lock().unwrap().entry(event_name.to_owned()).or_insert(0) += 1;
        }
        fn counter(&self, event_name: &str) -> u64 {
            self.telemetry.lock().unwrap().get(event_name).copied().unwrap_or(0)
        }
    }

    impl Ports for TestPorts {
        fn host(&self) -> Option<&dyn HostPort> { Some(self) }
        fn clock(&self) -> Option<&dyn ClockPort> { Some(self) }
        fn storage(&self) -> Option<&dyn StoragePort> { Some(self) }
        fn draw(&self) -> Option<&dyn DrawPort> { Some(self) }
        fn game_ui(&self) -> Option<&dyn GameUiPort> { Some(self) }
        fn keys(&self) -> Option<&dyn KeyPort> { Some(self) }
        fn outfits(&self) -> Option<&dyn OutfitCatalogPort> { Some(self) }
        fn assets(&self) -> Option<&dyn AssetProvider> { Some(self) }
        fn camera(&self) -> Option<&dyn CameraPort> { Some(self) }
        fn menu(&self) -> Option<&dyn MenuPort> { Some(self) }
        fn telemetry(&self) -> Option<&dyn TelemetryPort> { Some(self) }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::TestPorts;
    use super::{ApiVersion, Command, Config, Event, PetsEngine, PetsError};
    use crate::model::{AssetEntry, AssetError, AssetKind};
    use crate::state::Lifecycle;

    fn initialized_engine() -> PetsEngine {
        let mut engine = PetsEngine::new(Box::new(TestPorts::default()));
        engine.dispatch(Command::Initialize { api_version: ApiVersion::CURRENT }).unwrap();
        engine
    }

    #[test]
    fn api_version_is_append_only() {
        assert!(ApiVersion::CURRENT.is_compatible_with(ApiVersion::CURRENT));
        assert!(ApiVersion { major: 1, minor: 0, patch: 9 }.is_compatible_with(ApiVersion::CURRENT));
        assert!(!ApiVersion { major: 2, minor: 0, patch: 0 }.is_compatible_with(ApiVersion::CURRENT));
        assert_eq!(ApiVersion::CURRENT.to_string(), "1.0.0");
    }

    #[test]
    fn every_state_change_goes_through_command_and_event() {
        let mut engine = PetsEngine::new(Box::new(TestPorts::default()));
        assert_eq!(engine.state().lifecycle(), Lifecycle::Uninitialized);
        assert_eq!(engine.state().event_seq(), 0);

        let init = engine.dispatch(Command::Initialize { api_version: ApiVersion::CURRENT }).unwrap();
        assert_eq!(init.len(), 1);
        assert_eq!(init[0], Event::Initialized { version: ApiVersion::CURRENT });
        assert_eq!(engine.state().event_seq(), 1);

        let enable = engine.dispatch(Command::SetEnabled { enabled: true }).unwrap();
        assert_eq!(enable, vec![Event::EnabledChanged { enabled: true }]);
        assert!(engine.state().enabled());
        assert_eq!(engine.state().event_seq(), 2);

        // No state delta produces no event.
        assert!(engine.dispatch(Command::SetEnabled { enabled: true }).unwrap().is_empty());
        assert_eq!(engine.state().event_seq(), 2);

        let tick = engine.dispatch(Command::Tick { dt_seconds: 0.25 }).unwrap();
        assert_eq!(tick.len(), 1);
        assert_eq!(engine.state().elapsed_seconds(), 0.25);
        assert_eq!(engine.state().event_seq(), 3);
    }

    #[test]
    fn command_names_and_event_names_are_stable() {
        assert_eq!(Command::Shutdown.name(), "Shutdown");
        assert_eq!(Command::Tick { dt_seconds: 1.0 }.name(), "Tick");
        assert_eq!(Event::Shutdown { elapsed_seconds: 0.0 }.name(), "Shutdown");
        assert_eq!(Event::EnabledChanged { enabled: false }.name(), "EnabledChanged");
    }

    #[test]
    fn rejected_tick_delta_leaves_state_and_sequence_unchanged() {
        let mut engine = initialized_engine();
        let before = engine.state().clone();
        for dt in [f32::NAN, f32::INFINITY, -0.1] {
            let err = engine.dispatch(Command::Tick { dt_seconds: dt }).unwrap_err();
            assert!(matches!(err, PetsError::InvalidTickDelta { .. }));
            assert_eq!(engine.state(), &before);
        }
    }

    #[test]
    fn invalid_state_transitions_are_rejected_without_mutation() {
        let mut engine = PetsEngine::new(Box::new(TestPorts::default()));
        assert!(matches!(
            engine.dispatch(Command::SetEnabled { enabled: true }),
            Err(PetsError::InvalidStateTransition { .. })
        ));
        assert!(matches!(
            engine.dispatch(Command::Tick { dt_seconds: 1.0 }),
            Err(PetsError::InvalidStateTransition { .. })
        ));
        assert_eq!(engine.state().event_seq(), 0);
        assert!(matches!(
            engine.dispatch(Command::Initialize { api_version: ApiVersion::CURRENT }),
            Ok(_)
        ));
        assert!(matches!(
            engine.dispatch(Command::Initialize { api_version: ApiVersion::CURRENT }),
            Err(PetsError::InvalidStateTransition { .. })
        ));
        assert_eq!(engine.state().event_seq(), 1);
    }

    #[test]
    fn unsupported_version_is_rejected_without_mutation() {
        let mut engine = PetsEngine::new(Box::new(TestPorts::default()));
        let bad = ApiVersion { major: ApiVersion::CURRENT.major + 1, minor: 0, patch: 0 };
        let before = engine.state().clone();
        let err = engine.dispatch(Command::Initialize { api_version: bad }).unwrap_err();
        assert!(matches!(err, PetsError::UnsupportedApiVersion { requested, .. } if requested == bad));
        assert_eq!(engine.state(), &before);
        assert_eq!(engine.state().event_seq(), 0);
    }

    #[test]
    fn shutdown_is_terminal_and_disables_state() {
        let mut engine = initialized_engine();
        engine.dispatch(Command::SetEnabled { enabled: true }).unwrap();
        let shutdown = engine.dispatch(Command::Shutdown).unwrap();
        assert_eq!(shutdown, vec![Event::Shutdown { elapsed_seconds: 0.0 }]);
        assert_eq!(engine.state().lifecycle(), Lifecycle::Shutdown);
        assert!(!engine.state().enabled());
        assert_eq!(engine.dispatch(Command::SetEnabled { enabled: true }), Err(PetsError::EngineShutdown));
        assert_eq!(engine.dispatch(Command::Tick { dt_seconds: 1.0 }), Err(PetsError::EngineShutdown));
    }

    #[test]
    fn dispatch_all_stops_at_first_error() {
        let mut engine = initialized_engine();
        let err = engine.dispatch_all([
            Command::SetEnabled { enabled: true },
            Command::Tick { dt_seconds: -1.0 },
            Command::Shutdown,
        ]).unwrap_err();
        assert!(matches!(err, PetsError::InvalidTickDelta { .. }));
        assert!(engine.state().enabled());
        assert_eq!(engine.state().lifecycle(), Lifecycle::Initialized);
        assert_eq!(engine.state().event_seq(), 2);
    }

    #[test]
    fn telemetry_and_host_log_receive_one_record_per_emitted_event() {
        let mut engine = initialized_engine();
        engine.dispatch(Command::SetEnabled { enabled: true }).unwrap();
        engine.dispatch(Command::Tick { dt_seconds: 0.5 }).unwrap();
        engine.dispatch(Command::SetEnabled { enabled: true }).unwrap();
        let ports = engine.ports();
        let telemetry = ports.telemetry().expect("recording telemetry");
        assert_eq!(telemetry.counter("Initialized"), 1);
        assert_eq!(telemetry.counter("EnabledChanged"), 1);
        assert_eq!(telemetry.counter("Ticked"), 1);
        assert_eq!(telemetry.counter("Shutdown"), 0);
        assert_eq!(engine.version(), ApiVersion::CURRENT);
    }

    #[test]
    fn recording_host_port_captures_dispatch_logs() {
        let ports = TestPorts::default();
        let host = <TestPorts as crate::ports::Ports>::host(&ports).expect("recording host");
        host.log("api: probe");
        host.emit_event("pets.api.probe", "{}");
        host.notify("probe");
        assert_eq!(ports.logs.lock().unwrap().as_slice(), &["api: probe"]);
        assert_eq!(ports.host_events.lock().unwrap().len(), 1);
        assert_eq!(ports.notifications.lock().unwrap().as_slice(), &["probe"]);
    }

    #[test]
    fn api_reexports_config_and_asset_taxonomy_consistently() {
        let cfg = Config { disabled: false, ..Config::default() };
        assert!(!cfg.disabled);
        assert_eq!(AssetKind::Outfit.as_str(), "outfit");
        assert_eq!(AssetError::SchemaMismatch.as_str(), "schema_mismatch");
        let entry = AssetEntry {
            id: "pets.outfit.dog.harness.01".into(),
            kind: AssetKind::Outfit,
            species: vec!["dog".into()],
            display_key: "asset.pets.outfit.dog.harness.01".into(),
            native_refs: Default::default(),
            enabled: true,
        };
        assert_eq!(entry.kind, AssetKind::Outfit);
    }
}
