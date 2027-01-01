//! Single state root (`EngineState`) and the only state-transition function.
//!
//! Fields are private: outside `pets_core::api::PetsEngine` nothing can mutate domain state.
//! Every accepted `Command` transitions `EngineState` and produces one or more `Event`s;
//! a rejected `Command` leaves state and event sequence untouched.

use crate::api::{ApiVersion, Command, Event, PetsError, PetsResult};
use crate::features::capability::{CapabilitySpec, CapabilityTable};
use crate::ports::Ports;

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
 /// Versioned species capability matrix from `config/species.json` (§2.5 / ).
    capabilities: CapabilityTable,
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
            capabilities: CapabilityTable::embedded(),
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

    /// Load an externally validated capability table into the state root (e.g. from disk).
    pub fn set_capabilities(&mut self, table: CapabilityTable) {
        self.capabilities = table;
    }

    fn emit(events: &mut Vec<Event>, event: Event) {
        events.push(event);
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
mod tests {
    use super::{handle, EngineState, Lifecycle};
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
}
