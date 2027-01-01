//! Feature modules (§12.2 / §12.5 S2).
//!
//! Each feature owns one concern and exposes pure, offline-testable logic plus its
//! `Command`/`Event` types. Host side effects are injected through `crate::ports`.
//! All modules are private to `pets-core`; external consumers use `pets_core::api`.

pub(crate) mod appearance;
pub(crate) mod assets;
pub(crate) mod bag;
pub(crate) mod birdview;
pub(crate) mod bond;
pub(crate) mod capability;
pub(crate) mod clearance;
pub(crate) mod fence;
pub(crate) mod gameui;
pub(crate) mod gameui_page;
pub(crate) mod interact;
pub(crate) mod interact_menu;
pub(crate) mod keymap;
pub(crate) mod mark;
pub(crate) mod mount;
pub(crate) mod pet_types;
pub(crate) mod release;
pub(crate) mod saddlebag;
pub(crate) mod rename;
pub(crate) mod rename_ui;
pub(crate) mod settings;
pub(crate) mod companion;
pub(crate) mod mood;
pub(crate) mod outfit;
pub(crate) mod play;
pub(crate) mod r#trait;
pub(crate) mod gamepad;
