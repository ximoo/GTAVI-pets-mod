//! Single state root (`EngineState`) and the only state-transition function.
//!
//! Fields are private: outside `pets_core::api::PetsEngine` nothing can mutate domain state.
//! Every accepted `Command` transitions `EngineState` and produces one or more `Event`s;
//! a rejected `Command` leaves state and event sequence untouched.

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use crate::api::{ApiVersion, Command, Event, PetsError, PetsResult};
use crate::features::capability::{CapabilitySpec, CapabilityState, CapabilityTable};
use crate::ports::Ports;
use crate::log;

/// Lifecycle of the domain engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Lifecycle {
    Uninitialized,
    Initialized,
    Shutdown,
}

/// Single mutable state root for all domain features.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineState {
    lifecycle: Lifecycle,
    enabled: bool,
    elapsed_seconds: f64,
    event_seq: u64,
    /// Versioned species capability matrix from `config/species.json` (§2.5).
    capabilities: CapabilityTable,
}

/// Process-wide single capability table read by both `EngineState` and legacy vehicle paths.
static ACTIVE_CAPABILITIES: OnceLock<RwLock<CapabilityTable>> = OnceLock::new();

/// Load `config/species.json` from `dir`; returns `None` when missing or invalid.
pub fn load_capabilities_from(dir: &Path) -> Option<CapabilityTable> {
    CapabilityTable::load(&std::fs::read_to_string(dir.join("config").join("species.json")).ok()?).ok()
}

/// Runtime search directories for the external capability matrix (plugin directory first).
pub fn capability_search_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            if let Some(parent) = dir.parent() {
                dirs.push(parent.to_path_buf());
            }
        }
    }
    if let Ok(config_dir) = std::env::var("PETS_CONFIG_DIR") {
        let dir = PathBuf::from(config_dir);
        if !dir.as_os_str().is_empty() {
            dirs.insert(0, dir.clone());
            if let Some(parent) = dir.parent() {
                dirs.insert(1, parent.to_path_buf());
            }
        }
    }
    dirs.push(std::env::current_dir().unwrap_or_default());
    dirs
}

/// Candidate `species.json` paths in priority order: explicit path / env config dir / plugin dirs.
fn capability_candidates(explicit: Option<&Path>) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    let mut roots = Vec::new();
    if let Some(p) = explicit {
        roots.push(p.to_path_buf());
    }
    if let Ok(config_dir) = std::env::var("PETS_CONFIG_DIR") {
        let dir = PathBuf::from(config_dir);
        if !dir.as_os_str().is_empty() {
            roots.push(dir);
        }
    }
    roots.extend(capability_search_dirs());
    for root in roots {
        let candidate = if root.is_file() {
            root
        } else if root.file_name().is_some_and(|n| n == "config") {
            root.join("species.json")
        } else {
            root.join("config").join("species.json")
        };
        if !files.contains(&candidate) {
            files.push(candidate);
        }
    }
    files
}

fn load_capabilities_from_disk(explicit: Option<&Path>) -> CapabilityTable {
    for file in capability_candidates(explicit) {
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Ok(table) = CapabilityTable::load(&text) {
                log(&table.load_log());
                return table;
            }
        }
    }
    let embedded = CapabilityTable::embedded();
    log(&format!("species: config fallback embedded schema={} entries={}",
        embedded.schema_version, embedded.len()));
    embedded
}

fn active_slot() -> &'static RwLock<CapabilityTable> {
    ACTIVE_CAPABILITIES.get_or_init(|| RwLock::new(load_capabilities_from_disk(None)))
}

/// Snapshot of the single active capability table; never rebuilt per call.
pub fn active_capabilities() -> CapabilityTable {
    active_slot().read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Replace the single active capability table (used by composition startup / tests).
pub fn set_active_capabilities(table: CapabilityTable) {
    *active_slot().write().unwrap_or_else(|e| e.into_inner()) = table;
}

/// Reload the single process-wide capability table from `path` (file, `config/` dir or plugin root)
/// or from the configured/plugin search dirs when `path` is `None`. Repeatable and thread-safe;
/// `active_capabilities()` immediately reflects the new disk table.
pub fn set_active_capabilities_from_path(path: Option<&Path>) -> CapabilityTable {
    let table = load_capabilities_from_disk(path);
    set_active_capabilities(table.clone());
    table
}

impl Default for EngineState {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineState {
    /// Create an uninitialized state root. Callers must go through `PetsEngine`.
    pub(crate) fn new() -> Self {
        Self {
            lifecycle: Lifecycle::Uninitialized,
            enabled: false,
            elapsed_seconds: 0.0,
            event_seq: 0,
            capabilities: active_capabilities(),
        }
    }

    pub fn lifecycle(&self) -> Lifecycle {
        self.lifecycle
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn elapsed_seconds(&self) -> f64 {
        self.elapsed_seconds
    }

    /// Monotonic count of emitted events since engine creation.
    pub fn event_seq(&self) -> u64 {
        self.event_seq
    }

    /// Data-driven species capability row (`config/species.json` schema v2, §2.5).
    pub fn capabilities(&self, species: &str) -> Option<&CapabilitySpec> {
        self.capabilities.get(species)
    }

    /// The single capability table owned by the state root.
    pub fn capabilities_table(&self) -> &CapabilityTable {
        &self.capabilities
    }

    /// Load an externally validated capability table into the state root and the shared slot.
    pub fn set_capabilities(&mut self, table: CapabilityTable) {
        set_active_capabilities(table.clone());
        self.capabilities = table;
    }

    /// Inject the disk-loaded capability table (from `AssetCatalog::capabilities()`) so the
    /// state root, the asset catalog and legacy vehicle paths share one truth.
    pub fn inject_capabilities(&mut self, table: &CapabilityTable) {
        self.set_capabilities(table.clone());
    }

    fn emit(events: &mut Vec<Event>, event: Event) {
        events.push(event);
    }
}

/// `EngineState` is the capability view used by `features::capability::allow`, so every
/// landing gate reads the single injected `config/species.json` table.
impl CapabilityState for EngineState {
    fn capabilities(&self, species: &str) -> Option<&CapabilitySpec> {
        self.capabilities.get(species)
    }
}

/// Apply one command atomically: either state changes and events are produced, or nothing changes.
pub(crate) fn handle(
    state: &mut EngineState,
    command: Command,
    _ports: &dyn Ports,
) -> PetsResult<Vec<Event>> {
    if state.lifecycle == Lifecycle::Shutdown {
        return Err(PetsError::EngineShutdown);
    }

    let mut events = Vec::new();
    match command {
        Command::Initialize { api_version } => {
            if state.lifecycle != Lifecycle::Uninitialized {
                return Err(PetsError::InvalidStateTransition {
                    from: state.lifecycle,
                    command: "Initialize",
                });
            }
            let current = ApiVersion::CURRENT;
            if !api_version.is_compatible_with(current) {
                return Err(PetsError::UnsupportedApiVersion {
                    requested: api_version,
                    current,
                });
            }
            state.lifecycle = Lifecycle::Initialized;
            EngineState::emit(&mut events, Event::Initialized { version: api_version });
        }
        Command::SetEnabled { enabled } => {
            if state.lifecycle != Lifecycle::Initialized {
                return Err(PetsError::InvalidStateTransition {
                    from: state.lifecycle,
                    command: "SetEnabled",
                });
            }
            if state.enabled != enabled {
                state.enabled = enabled;
                EngineState::emit(&mut events, Event::EnabledChanged { enabled });
            }
        }
        Command::Tick { dt_seconds } => {
            if state.lifecycle != Lifecycle::Initialized {
                return Err(PetsError::InvalidStateTransition {
                    from: state.lifecycle,
                    command: "Tick",
                });
            }
            if !dt_seconds.is_finite() || dt_seconds < 0.0 {
                return Err(PetsError::InvalidTickDelta { dt_seconds });
            }
            state.elapsed_seconds += f64::from(dt_seconds);
            EngineState::emit(
                &mut events,
                Event::Ticked {
                    dt_seconds,
                    elapsed_seconds: state.elapsed_seconds,
                },
            );
        }
        Command::Shutdown => {
            state.lifecycle = Lifecycle::Shutdown;
            state.enabled = false;
            EngineState::emit(
                &mut events,
                Event::Shutdown {
                    elapsed_seconds: state.elapsed_seconds,
                },
            );
        }
    }

    state.event_seq += events.len() as u64;
    Ok(events)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{active_capabilities, handle, set_active_capabilities, set_active_capabilities_from_path, EngineState, Lifecycle};

    /// Serializes tests that mutate the process-wide capability table.
    pub(crate) static CAP_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use crate::features::capability::{self, CapabilityTable, EMBEDDED_SPECIES_JSON};
    use crate::ports_assets::Json;
    use crate::api::test_support::TestPorts;
    use crate::api::{ApiVersion, Command, Event, PetsEngine, PetsError};

    #[test]
    fn transitions_are_private_to_the_engine_api() {
        let mut state = EngineState::new();
        let ports = TestPorts::default();
        let events = handle(&mut state, Command::Initialize { api_version: ApiVersion::CURRENT }, &ports)
            .expect("initialize");
        assert_eq!(state.lifecycle(), Lifecycle::Initialized);
        assert_eq!(events, vec![Event::Initialized { version: ApiVersion::CURRENT }]);
        assert_eq!(state.event_seq(), 1);
    }

    #[test]
    fn rejected_command_never_mutates_state_or_event_sequence() {
        let mut engine = PetsEngine::new(Box::new(TestPorts::default()));
        let bad = ApiVersion { major: ApiVersion::CURRENT.major + 1, minor: 0, patch: 0 };
        let before = engine.state().clone();
        let err = engine.dispatch(Command::Initialize { api_version: bad }).unwrap_err();
        assert!(matches!(err, PetsError::UnsupportedApiVersion { .. }));
        assert_eq!(engine.state(), &before);
        assert_eq!(engine.state().event_seq(), 0);
    }

    #[test]
    fn engine_state_exposes_data_driven_capabilities() {
        let engine = PetsEngine::new(Box::new(TestPorts::default()));
        let horse = engine.state().capabilities("horse").expect("horse row");
        assert!(!horse.can_attack);
        assert!(horse.can_mount);
        assert!(engine.state().capabilities("unknown_species").is_none());
    }

    #[test]
    fn injected_disk_capability_table_is_single_truth_for_allow() {
        let _guard = CAP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut state = EngineState::new();
        let bird_denied = capability::allow(&state, "bird", capability::Action::EnterInterior);
        assert_eq!(bird_denied.log_line("bird", capability::Action::EnterInterior),
            "capability: denied species=bird action=enter_interior reason=no_interior");

        // Simulate `config/species.json` loaded from disk by AssetCatalog and injected here.
        let mut disk = CapabilityTable::embedded();
        disk.species.get_mut("bird").unwrap().can_enter_interior = true;
        disk.species.get_mut("bird").unwrap().allowed_ride = vec!["Cabin".into(), "TruckBed".into()];
        state.inject_capabilities(&disk);
        assert_eq!(state.capabilities_table(), &disk);
        assert!(capability::allow(&state, "bird", capability::Action::EnterInterior).allowed);
        assert!(capability::allow(&state, "bird", capability::Action::Ride("Cabin")).allowed);
        assert!(!capability::allow(&state, "horse", capability::Action::Attack).allowed);
        set_active_capabilities(CapabilityTable::embedded());
    }

    #[test]
    fn editing_disk_species_json_changes_active_capabilities_behavior() {
        let _guard = CAP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "pets-capabilities-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        let config_dir = dir.join("config");
        std::fs::create_dir_all(&config_dir).expect("create temp config dir");
        let species_file = config_dir.join("species.json");
        let write_variant = |horse_attack: bool, dog_attack: bool| {
            let mut root = Json::parse(EMBEDDED_SPECIES_JSON).expect("embedded species json");
            let Json::Obj(ref mut root_map) = root else { panic!("root object") };
            let Json::Obj(ref mut species) = root_map.get_mut("species").expect("species key") else { panic!("species map") };
            for (name, value) in [
                ("horse", horse_attack),
                ("dog", dog_attack),
            ] {
                let Json::Obj(ref mut row) = species.get_mut(name).expect("species row") else { panic!("species row type") };
                row.insert("can_attack".to_string(), Json::Bool(value));
            }
            std::fs::write(&species_file, root.canonical()).expect("write species.json");
        };
        let attack = |species: &str| {
            let caps = active_capabilities();
            capability::allow(&caps, species, capability::Action::Attack)
        };

        set_active_capabilities(CapabilityTable::embedded());
        assert!(!attack("horse").allowed);
        assert!(attack("dog").allowed);

        write_variant(true, false);
        let first = set_active_capabilities_from_path(Some(&config_dir));
        assert!(first.get("horse").unwrap().can_attack);
        assert!(attack("horse").allowed);
        assert!(!attack("dog").allowed);
        assert_eq!(attack("horse").log_line("horse", capability::Action::Attack),
            "capability: allowed species=horse action=attack reason=allowed");

        // Re-load after a second disk edit proves the slot is genuinely re-read, not a constant.
        write_variant(false, true);
        let second = set_active_capabilities_from_path(Some(&species_file));
        assert!(!second.get("horse").unwrap().can_attack);
        assert!(!attack("horse").allowed);
        assert!(attack("dog").allowed);

        set_active_capabilities(CapabilityTable::embedded());
        assert!(!attack("horse").allowed);
        assert!(attack("dog").allowed);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
