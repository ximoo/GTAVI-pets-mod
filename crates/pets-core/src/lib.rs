//! GTA-VI-PETs domain core: K9 pet state machine, breeds, bonding, vehicle beds, looks,
//! whistle, config/persistence and HUD/menu models. Pure logic, no `unsafe` and no FFI.
//!
//! Game natives and window/draw calls go through the `natives::Host` and `platform::Host`
//! traits, so the crate stays free of FFI and `unsafe`; the host crate supplies the bindings.

#![forbid(unsafe_code)]
#![forbid(unsafe_op_in_unsafe_fn)]

//! Stable domain facade (§12.2–§12.3): external consumers use `pets_core::api` only.
//! S2 tightens every non-facade module to `pub(crate)`; the frozen 0.1.0 K9 core
//! reaches host adapters exclusively through `pets_core::api::legacy`.
pub mod api;
pub mod model;
pub mod ports;
pub mod state;

pub(crate) mod bonding;
pub(crate) mod breeds;
pub(crate) mod config;
pub(crate) mod features;
pub(crate) mod hud;
pub(crate) mod hud_vis;
pub(crate) mod i18n;
pub(crate) mod input;
pub(crate) mod looks;
pub(crate) mod menu;
pub(crate) mod natives;
pub(crate) mod persist;
pub(crate) mod pet;
pub(crate) mod pet_blip;
pub(crate) mod platform;
pub(crate) mod ports_assets;
pub(crate) mod vehicle;
pub(crate) mod whistle;
pub(crate) mod wildlife;

use std::sync::Mutex;

static LOGGER: Mutex<Option<fn(&str)>> = Mutex::new(None);

/// Install the log sink; without one lines go to stderr.
pub fn set_logger(f: fn(&str)) {
    *LOGGER.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}

pub(crate) fn log(line: &str) {
    let sink = *LOGGER.lock().unwrap_or_else(|e| e.into_inner());
    match sink {
        Some(f) => f(line),
        None => eprintln!("{line}"),
    }
}
