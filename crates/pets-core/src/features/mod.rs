//! Feature modules (§12.2 / §12.5 S2).
//!
//! Each feature owns one concern and exposes pure, offline-testable logic plus its
//! `Command`/`Event` types. Host side effects are injected through `crate::ports`.
//! All modules are private to `pets-core`; external consumers use `pets_core::api`.

pub(crate) mod assets;
pub(crate) mod capability;
pub(crate) mod gameui;
pub(crate) mod gameui_page;
pub(crate) mod pet_types;
pub(crate) mod release;
pub(crate) mod settings;
