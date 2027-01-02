//! VISE host adapters (§12.2 / §12.5 S2).
//!
//! Equivalent migration of the `impl <core::Host> for K9Host` blocks out of `pet_host.rs`,
//! plus the declarative asset / outfit catalog adapter over `AssetProvider` (§12.6).
//! No K9 behavior is rewritten here; every method body is carried over verbatim.

#![allow(unused_imports)] // Shared prelude for all adapter submodules.

pub(crate) use crate::pet_host::*;
pub(crate) use crate::{log_line, win};

pub(crate) use pets_abi::vise_str_view_t;
pub(crate) use pets_core::api::legacy::{
    config, hud, hud_vis, input, menu, natives, persist, pet, pet_blip, platform, vehicle, whistle,
};
pub(crate) use pets_core::api::legacy::config::Config;
pub(crate) use pets_core::api::legacy::hud::{HudState, ToastKind};
pub(crate) use pets_core::api::legacy::hud_vis::HudVis;
pub(crate) use pets_core::api::legacy::input::Input;
pub(crate) use pets_core::api::legacy::menu::MenuState;
pub(crate) use pets_core::api::legacy::natives::{NativeRet, K_GRAPPLE_BLOCK};
pub(crate) use pets_core::api::legacy::persist::Settings;
pub(crate) use pets_core::api::legacy::pet::{Entity, Ped, PromptSpec, SpawnKind, SpawnTick, Vector3, Vehicle};
pub(crate) use pets_core::api::legacy::platform::{Hwnd, Overlay, SpawnShim};
pub(crate) use pets_core::api::legacy::vehicle::VehicleClass;
pub(crate) use pets_core::api::legacy::whistle::WhistleState;

pub(crate) use std::ffi::c_void;
pub(crate) use std::mem;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::OnceLock;
pub(crate) use std::thread::JoinHandle;

pub mod vise_gameui;
pub mod vise_hud;
pub mod vise_interact_menu;
pub mod vise_input;
pub mod vise_menu;
pub mod vise_natives;
pub mod vise_outfits;
pub mod vise_pet;
pub mod vise_platform;
pub mod vise_preview;
pub mod vise_shapetest;
pub mod vise_keys;
pub mod vise_list_menu;
pub mod vise_mark;
pub mod vise_whistle;
pub mod vise_gamepad;
pub mod vise_camera;
pub mod vise_bag;
pub mod vise_fence;
pub mod vise_mount;
pub mod vise_saddlebag;
pub mod vise_weapon;
pub mod live;
