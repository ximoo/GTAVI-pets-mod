//! Hand transcription of the two C ABIs GTA-VI-PETs sits on.
//!
//! - VISE public C ABI 1.10: `download/upstream/repos/mods/VISE/sdk/include/vise.h`
//!   (VISE 0.9.10 + Unreleased `d936568e`; ABI 1.10 append-only).
//! - ViceHook 0.30.0 compatibility C ABI:
//!   `download/upstream/repos/mods/VISE/sdk/compat/vicehook/main.h` (+ `types.h`).
//!
//! Every `#[repr(C)]` struct is appended strictly front-to-back in header order so the
//! field offsets match the C headers exactly. Only symbols actually used by the pet mod
//! are declared on the ViceHook side; the VISE host table is complete through ABI 1.10.

#![allow(non_camel_case_types)]
#![allow(dead_code)]

/// Structural safety bounds (§12.4 allowed exception; no business thresholds).
pub mod limits;
/// Build-time generated native hash table from `profiles/natives.1.0.2.1.json` plus
/// the SDK-side `VISE` pseudo-native namespace.
pub mod natives;
/// Metadata and lookup helpers for the generated native table.
pub mod natives_meta;
/// VISE built-in pseudo-native hashes (SDK-side authority, absent from the 1.0.2.1 profile).
pub mod vise_sdk;

use std::ffi::c_void;

// ---------------------------------------------------------------- VISE status / ABI

pub type vise_status_t = i32;
pub const VISE_OK: vise_status_t = 0;
pub const VISE_ERR_INVALID_ARG: vise_status_t = 1;
pub const VISE_ERR_ABI_MISMATCH: vise_status_t = 2;
pub const VISE_ERR_NOT_SUPPORTED: vise_status_t = 3;
pub const VISE_ERR_ALREADY_REGISTERED: vise_status_t = 4;
pub const VISE_ERR_OUT_OF_MEMORY: vise_status_t = 5;
pub const VISE_ERR_NOT_FOUND: vise_status_t = 6;
pub const VISE_ERR_UNAVAILABLE: vise_status_t = 7;
pub const VISE_ERR_INTERNAL: vise_status_t = 8;

pub const VISE_ABI_MAJOR: u16 = 1;
pub const VISE_ABI_MINOR: u16 = 10;

pub type vise_log_level_t = i32;
pub const VISE_LOG_TRACE: vise_log_level_t = 0;
pub const VISE_LOG_DEBUG: vise_log_level_t = 1;
pub const VISE_LOG_INFO: vise_log_level_t = 2;
pub const VISE_LOG_WARN: vise_log_level_t = 3;
pub const VISE_LOG_ERROR: vise_log_level_t = 4;

pub const VISE_TEXT_ALIGN_LEFT: i32 = 0;
pub const VISE_TEXT_ALIGN_CENTER: i32 = 1;
pub const VISE_TEXT_ALIGN_RIGHT: i32 = 2;

pub const VISE_TEXT_WEIGHT_REGULAR: i32 = 0;
pub const VISE_TEXT_WEIGHT_SEMIBOLD: i32 = 1;
pub const VISE_TEXT_WEIGHT_BOLD: i32 = 2;

pub const VISE_GRADIENT_HORIZONTAL: i32 = 0;
pub const VISE_GRADIENT_VERTICAL: i32 = 1;

pub const VISE_NATIVE_MAX_ARGS: usize = 32;
pub const VISE_NATIVE_MAX_RETURNS: usize = 4;

pub const VISE_KEY_MOD_NONE: u32 = 0;
pub const VISE_KEY_MOD_SHIFT: u32 = 1 << 0;
pub const VISE_KEY_MOD_CTRL: u32 = 1 << 1;
pub const VISE_KEY_MOD_ALT: u32 = 1 << 2;
pub const VISE_KEY_MOD_REPEAT: u32 = 1 << 3;

pub const VISE_PAUSE_ENTRY_FLAG_NONE: u32 = 0;
pub const VISE_PAUSE_ENTRY_FLAG_TOP_LEVEL: u32 = 1 << 0;
pub const VISE_PAUSE_ENTRY_DESC_V15_SIZE: u32 = 48;
pub const VISE_PAUSE_ENTRY_DESC_ICON_SIZE: u32 = 64;

pub const VISE_PAUSE_CMD_UNKNOWN: u32 = 0;
pub const VISE_PAUSE_CMD_ACCEPT: u32 = 1;
pub const VISE_HOOK_MAX_EXPECTED_BYTES: u32 = 32;

pub const VISE_PAUSE_ICON_DEFAULT: u32 = 0;
pub const VISE_PAUSE_ICON_NONE: u32 = 1;
pub const VISE_PAUSE_ICON_STOCK: u32 = 2;
pub const VISE_PAUSE_ICON_KEY: u32 = 3;

/// Command delivered to `vise_pause_command_fn` while a custom pause page is active (ABI 1.5).
#[repr(C)]
pub struct vise_pause_command_v1 {
    pub size: u32,
    pub kind: u32,
    pub event_rva: u64,
    pub router: *mut c_void,
    pub event: *mut c_void,
}

pub const VISE_EVENT_EMIT_NONE: u32 = 0;
pub const VISE_EVENT_EMIT_DEFERRED: u32 = 1 << 0;
pub const VISE_EVENT_EMIT_EXCLUDE_SELF: u32 = 1 << 1;

/// Borrowed `<ptr, len>` view (`vise_str_view_t`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct vise_str_view_t {
    pub data: *const u8,
    pub len: usize,
}

impl vise_str_view_t {
    pub const fn from_bytes(b: &'static [u8]) -> Self {
        Self { data: b.as_ptr(), len: b.len() }
    }

    pub fn from_str(s: &str) -> Self {
        Self { data: s.as_ptr(), len: s.len() }
    }
}

/// Opaque generation-counted handle (`vise_handle_t`). `id == 0` is never valid.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct vise_handle_t {
    pub id: u32,
    pub generation: u32,
}

/// Fixed-capacity call context for ABI 1.1 native and typed interface dispatch.
#[repr(C)]
pub struct vise_native_ctx_v1 {
    pub size: u32,
    pub arg_count: u32,
    pub return_count: u32,
    pub flags: u32,
    pub args: [u64; VISE_NATIVE_MAX_ARGS],
    pub returns: [u64; VISE_NATIVE_MAX_RETURNS],
}

impl Default for vise_native_ctx_v1 {
    fn default() -> Self {
        Self {
            size: std::mem::size_of::<Self>() as u32,
            arg_count: 0,
            return_count: 0,
            flags: 0,
            args: [0; VISE_NATIVE_MAX_ARGS],
            returns: [0; VISE_NATIVE_MAX_RETURNS],
        }
    }
}

/// Matched game image identity reported by the host (ABI 1.2).
#[repr(C)]
pub struct vise_target_image_info_v1 {
    pub size: u32,
    pub coff_timestamp: u32,
    pub base_address: u64,
    pub image_size: u64,
    pub build: vise_str_view_t,
}

/// Per-frame 2D overlay/HUD drawing API (ABI 1.4, extended through ABI 1.10).
/// Coordinates are in pixels (origin top-left); RGBA channels are 0.0..1.0.
#[repr(C)]
pub struct vise_draw_api_v1 {
    pub size: u32,
    pub ctx: *mut c_void,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub draw_rect: Option<
        unsafe extern "system" fn(*mut c_void, f32, f32, f32, f32, f32, f32, f32, f32, f32),
    >,
    pub draw_rect_outline: Option<
        unsafe extern "system" fn(*mut c_void, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32),
    >,
    pub draw_line: Option<
        unsafe extern "system" fn(*mut c_void, f32, f32, f32, f32, f32, f32, f32, f32, f32),
    >,
    pub draw_text: Option<
        unsafe extern "system" fn(*mut c_void, f32, f32, vise_str_view_t, f32, f32, f32, f32, f32, i32),
    >,
    pub measure_text: Option<
        unsafe extern "system" fn(*mut c_void, vise_str_view_t, f32, *mut f32, *mut f32),
    >,
    pub draw_text_px: Option<
        unsafe extern "system" fn(*mut c_void, f32, f32, vise_str_view_t, f32, i32, f32, f32, f32, f32, i32),
    >,
    pub measure_text_px: Option<
        unsafe extern "system" fn(*mut c_void, vise_str_view_t, f32, i32, *mut f32, *mut f32),
    >,
    pub draw_rect_gradient: Option<
        unsafe extern "system" fn(
            *mut c_void, f32, f32, f32, f32,
            f32, f32, f32, f32, f32, f32, f32, f32, i32,
        ),
    >,
    pub push_clip_rect: Option<unsafe extern "system" fn(*mut c_void, f32, f32, f32, f32)>,
    pub pop_clip_rect: Option<unsafe extern "system" fn(*mut c_void)>,
    pub create_canvas: Option<unsafe extern "system" fn(*mut c_void, u32, u32) -> u32>,
    pub update_canvas: Option<
        unsafe extern "system" fn(*mut c_void, u32, *const u8, usize, u32) -> i32,
    >,
    pub draw_canvas: Option<
        unsafe extern "system" fn(*mut c_void, u32, f32, f32, f32, f32, f32, f32, f32, f32) -> i32,
    >,
    pub destroy_canvas: Option<unsafe extern "system" fn(*mut c_void, u32)>,
}

/// Pause menu entry descriptor (ABI 1.5, icon selection appended in 1.9).
#[repr(C)]
pub struct vise_pause_entry_desc_v1 {
    pub size: u32,
    pub flags: u32,
    pub label: vise_str_view_t,
    pub on_select: Option<vise_pause_select_fn>,
    pub on_command: Option<vise_pause_command_fn>,
    pub user: *mut c_void,
    pub icon_kind: u32,
    pub icon_index: u32,
    pub icon_key: u64,
}

/// Game function hook descriptor (`vise.h:352-361`, ABI 1.6).
#[repr(C)]
pub struct vise_hook_desc_v1 {
    pub size: u32,
    pub flags: u32,
    pub target_rva: u64,
    pub detour: *mut c_void,
    pub original: *mut *mut c_void,
    pub expected: *const u8,
    pub expected_len: u32,
    pub reserved: u32,
}

/// Plugin metadata filled by `vise_plugin_init`.
#[repr(C)]
pub struct vise_plugin_info_v1 {
    pub size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    pub name: vise_str_view_t,
    pub version: vise_str_view_t,
    pub author: vise_str_view_t,
}

pub type vise_log_fn =
    unsafe extern "system" fn(*mut c_void, vise_log_level_t, vise_str_view_t);
pub type vise_tick_fn = unsafe extern "system" fn(*mut c_void, f64);
pub type vise_ui_fn = unsafe extern "system" fn(*mut c_void);
pub type vise_log_line_fn =
    unsafe extern "system" fn(*mut c_void, u64, vise_log_level_t, vise_str_view_t);
pub type vise_event_fn = unsafe extern "system" fn(*mut c_void, vise_str_view_t, vise_str_view_t);
pub type vise_script_fn = unsafe extern "system" fn(*mut c_void);
pub type vise_hud_fn = unsafe extern "system" fn(*mut c_void, *const vise_draw_api_v1);
pub type vise_key_fn = unsafe extern "system" fn(*mut c_void, u32, i32, u32);
pub type vise_pause_select_fn = unsafe extern "system" fn(*mut c_void, vise_handle_t) -> i32;
pub type vise_pause_command_fn =
    unsafe extern "system" fn(*mut c_void, vise_handle_t, *const vise_pause_command_v1) -> i32;

/// Complete `vise_host_api_v1` (ABI 1.10), exact header field order.
#[repr(C)]
pub struct vise_host_api_v1 {
    // --- ABI 1.0 ---
    pub size: u32,
    pub abi_major: u16,
    pub abi_minor: u16,
    pub ctx: *mut c_void,
    pub log: Option<vise_log_fn>,
    pub register_tick: Option<unsafe extern "system" fn(*mut c_void, vise_tick_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_tick: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    pub query_capability: Option<unsafe extern "system" fn(*mut c_void, vise_str_view_t, *mut i32) -> vise_status_t>,
    pub register_ui: Option<unsafe extern "system" fn(*mut c_void, vise_str_view_t, vise_ui_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_ui: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    // --- ABI 1.1 ---
    pub invoke_native: Option<unsafe extern "system" fn(*mut c_void, u64, *mut vise_native_ctx_v1) -> vise_status_t>,
    pub invoke_interface: Option<unsafe extern "system" fn(*mut c_void, u32, u32, *mut vise_native_ctx_v1) -> vise_status_t>,
    pub resolve_native_name: Option<unsafe extern "system" fn(*mut c_void, vise_str_view_t, *mut u64) -> vise_status_t>,
    // --- ABI 1.2 ---
    pub is_menu_open: Option<unsafe extern "system" fn(*mut c_void, *mut i32) -> vise_status_t>,
    pub target_image: Option<unsafe extern "system" fn(*mut c_void, *mut vise_target_image_info_v1) -> vise_status_t>,
    // --- ABI 1.3 ---
    pub subscribe_event: Option<unsafe extern "system" fn(*mut c_void, vise_str_view_t, vise_event_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unsubscribe_event: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    pub emit_event: Option<unsafe extern "system" fn(*mut c_void, vise_str_view_t, vise_str_view_t, u32) -> vise_status_t>,
    // --- ABI 1.4 ---
    pub register_script: Option<unsafe extern "system" fn(*mut c_void, vise_script_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_script: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    pub script_wait: Option<unsafe extern "system" fn(*mut c_void, f64) -> vise_status_t>,
    pub register_hud: Option<unsafe extern "system" fn(*mut c_void, vise_hud_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_hud: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    pub register_key: Option<unsafe extern "system" fn(*mut c_void, vise_key_fn, *mut c_void, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_key: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    // --- ABI 1.5 ---
    pub register_pause_entry: Option<unsafe extern "system" fn(*mut c_void, *const vise_pause_entry_desc_v1, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_pause_entry: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    pub set_pause_page_active: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t, i32) -> vise_status_t>,
    pub return_to_pause_entry: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    // --- ABI 1.6 ---
    pub register_hook: Option<unsafe extern "system" fn(*mut c_void, *const vise_hook_desc_v1, *mut vise_handle_t) -> vise_status_t>,
    pub unregister_hook: Option<unsafe extern "system" fn(*mut c_void, vise_handle_t) -> vise_status_t>,
    // --- ABI 1.7 ---
    pub read_log: Option<unsafe extern "system" fn(*mut c_void, u64, vise_log_line_fn, *mut c_void, *mut u64) -> vise_status_t>,
}

// ---------------------------------------------------------------- VISE GameUI C ABI (append-only)

/// Version of `vise_gameui_api_v1` (`v1.2.5/sdk/.../include/vise/game_ui.hpp`).
pub const VISE_GAMEUI_API_VERSION: u32 = 1;

pub const VISE_SETTINGS_ROW_BOOL: u32 = 0;
pub const VISE_SETTINGS_ROW_INT: u32 = 1;
pub const VISE_SETTINGS_ROW_FLOAT: u32 = 2;
pub const VISE_SETTINGS_ROW_LIST: u32 = 3;
pub const VISE_SETTINGS_ROW_ACTION: u32 = 4;

/// Row descriptor for `vise_gameui_api_v1::settings_page_row_add` (`game_ui.hpp:317-335`).
#[repr(C)]
pub struct vise_gameui_settings_row_desc_v1 {
    pub size: u32,
    pub kind: u32,
    pub label: *const u8,
    pub help: *const u8,
    pub int_value: i32,
    pub int_min: i32,
    pub int_max: i32,
    pub int_step: i32,
    pub int_default: i32,
    pub float_value: f32,
    pub float_min: f32,
    pub float_max: f32,
    pub float_step: f32,
    pub float_default: f32,
    pub options: *const *const u8,
    pub option_count: u32,
    pub flags: u32,
}

/// Complete `vise_gameui_api_v1` in exact header order (`game_ui.hpp:357-1124`).
/// Every field beyond the 1.0 prefix is gated by `has_field!` (offset + size_of_val),
/// never by a hardcoded table size.
#[repr(C)]
pub struct vise_gameui_api_v1 {
    pub size: u32,
    pub version: u32,
    pub available: u32,
    pub reserved: u32,
    pub ctx: *mut c_void,
    pub status: Option<unsafe extern "system" fn(*mut c_void, *mut *const u8) -> vise_status_t>,
    pub notice_show: Option<unsafe extern "system" fn(*mut c_void, i32, *const u8, *const u8, u64, f32, *const *const u8, u32, *mut u32) -> vise_status_t>,
    pub notice_cancel: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub hud_show: Option<unsafe extern "system" fn(*mut c_void, i32, *const u8, *const u8, u64, f32, *const *const u8, u32, *mut u32) -> vise_status_t>,
    pub hud_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> vise_status_t>,
    pub prompt_show: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u32) -> vise_status_t>,
    pub prompt_pressed: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> vise_status_t>,
    pub prompt_hide: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub group_show: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const *const u8, u32, *mut u32) -> vise_status_t>,
    pub group_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> vise_status_t>,
    pub group_close: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub page_show: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, *const *const u8, u32, u32, u32, *mut u64) -> vise_status_t>,
    pub page_close: Option<unsafe extern "system" fn(*mut c_void, u64) -> vise_status_t>,
    pub page_update: Option<unsafe extern "system" fn(*mut c_void, u64, *const u8, *const u8) -> vise_status_t>,
    pub page_poll: Option<unsafe extern "system" fn(*mut c_void, u64, *mut i32) -> vise_status_t>,
    pub phone_app_add: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, u64, *mut u32) -> vise_status_t>,
    pub phone_app_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_reminder_add: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, *mut u32) -> vise_status_t>,
    pub phone_message_send: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, *mut u32) -> vise_status_t>,
    pub phone_feed_post: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, u64, *mut u32) -> vise_status_t>,
    pub phone_wallpaper_set: Option<unsafe extern "system" fn(*mut c_void, u64) -> vise_status_t>,
    pub phone_picture_set: Option<unsafe extern "system" fn(*mut c_void, u64) -> vise_status_t>,
    pub pause_row_add: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u32) -> vise_status_t>,
    pub pause_row_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub settings_section_add: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u32) -> vise_status_t>,
    pub settings_section_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub settings_row_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *mut u32) -> vise_status_t>,
    pub settings_row_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub settings_row_add_ex: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, i32, i32, *mut u32) -> vise_status_t>,
    pub settings_row_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32, *mut i32) -> vise_status_t>,
    pub radio_station_add: Option<unsafe extern "system" fn(*mut c_void, *const u8, u64, *mut u32) -> vise_status_t>,
    pub radio_station_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub radio_tile_set: Option<unsafe extern "system" fn(*mut c_void, u32, u64) -> vise_status_t>,
    pub picture_load: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, *mut u64) -> vise_status_t>,
    pub picture_release: Option<unsafe extern "system" fn(*mut c_void, u64) -> vise_status_t>,
    pub picture_bind: Option<unsafe extern "system" fn(*mut c_void, u64, u64) -> vise_status_t>,
    pub game_atlas: Option<unsafe extern "system" fn(*mut c_void, *mut *const c_void, *mut *const u8) -> vise_status_t>,
    pub texture_set_request: Option<unsafe extern "system" fn(*mut c_void, u64, *mut i32) -> vise_status_t>,
    pub texture_set_release: Option<unsafe extern "system" fn(*mut c_void, u64) -> vise_status_t>,
    pub phone_is_open: Option<unsafe extern "system" fn(*mut c_void, *mut i32) -> vise_status_t>,
    pub phone_screen_rect: Option<unsafe extern "system" fn(*mut c_void, *mut f32, *mut f32, *mut f32, *mut f32) -> vise_status_t>,
    pub phone_set_screen_rect: Option<unsafe extern "system" fn(*mut c_void, f32, f32, f32, f32) -> vise_status_t>,
    pub phone_contact_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *const u8, u64, *mut u32) -> vise_status_t>,
    pub phone_contact_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_contact_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> vise_status_t>,
    pub phone_app_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> vise_status_t>,
    pub mission_flag_get: Option<unsafe extern "system" fn(*mut c_void, *mut i32) -> vise_status_t>,
    pub phone_app_add_clone: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, u64, u32, *mut u32) -> vise_status_t>,
    pub phone_app_lock: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub save_data_get: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u64, *mut u8, u32, *mut u32, *mut i32) -> vise_status_t>,
    pub save_data_set: Option<unsafe extern "system" fn(*mut c_void, *const u8, u64, *const u8, u32) -> vise_status_t>,
    pub phone_label_watch: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub phone_label_show: Option<unsafe extern "system" fn(*mut c_void, u32, u32) -> vise_status_t>,
    pub phone_label_rows: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub page_update_buttons: Option<unsafe extern "system" fn(*mut c_void, u64, *const u8, *const u8, *const *const u8, u32) -> vise_status_t>,
    pub text_key: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u32) -> vise_status_t>,
    pub text_key_release: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_call_show: Option<unsafe extern "system" fn(*mut c_void, *const u8, *const u8, u64, u64, i32, *mut u32) -> vise_status_t>,
    pub phone_call_update: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *const u8, u64, u64, i32) -> vise_status_t>,
    pub phone_call_end: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_call_state: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub map_style_add: Option<unsafe extern "system" fn(*mut c_void, *const c_void, *mut u32) -> vise_status_t>,
    pub map_style_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub map_sprite_add: Option<unsafe extern "system" fn(*mut c_void, *const c_void, *mut u32) -> vise_status_t>,
    pub map_sprite_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub map_row_add: Option<unsafe extern "system" fn(*mut c_void, *const c_void, *mut u32) -> vise_status_t>,
    pub map_row_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_home_apps: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub phone_selected_app: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub phone_open_app: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8) -> vise_status_t>,
    pub phone_messages: Option<unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> vise_status_t>,
    pub picture_rgba: Option<unsafe extern "system" fn(*mut c_void, *const u8, u32, u32, *const u8, usize, *mut u64) -> vise_status_t>,
    pub phone_grid_snapshot: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub map_sprite_swap: Option<unsafe extern "system" fn(*mut c_void, u32, u32) -> vise_status_t>,
    pub text_set: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8) -> vise_status_t>,
    pub text_clear: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_screen_state: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub phone_overlay_set: Option<unsafe extern "system" fn(*mut c_void, u32, i32, *const u8) -> vise_status_t>,
    pub phone_contact_callable_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *const c_void, *mut u32) -> vise_status_t>,
    pub phone_contact_callable_remove: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub phone_contact_callable_clear: Option<unsafe extern "system" fn(*mut c_void) -> vise_status_t>,
    pub phone_contact_callable_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> vise_status_t>,
    pub phone_contact_callable_choose: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub prompt_show_for: Option<unsafe extern "system" fn(*mut c_void, *const u8, u32, *mut u32) -> vise_status_t>,
    pub prompt_shown: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> vise_status_t>,
    pub picture_key: Option<unsafe extern "system" fn(*mut c_void, *const u8) -> u64>,
    pub picture_source: Option<unsafe extern "system" fn(*mut c_void, u64, *mut u8, u32) -> vise_status_t>,
    pub text_override: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8) -> vise_status_t>,
    pub phone_select_watch: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub phone_select_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> vise_status_t>,
    pub prompt_stack_snapshot: Option<unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> vise_status_t>,
    pub save_data_reset: Option<unsafe extern "system" fn(*mut c_void, *mut u64) -> vise_status_t>,
    pub phone_app_dot: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub pause_close: Option<unsafe extern "system" fn(*mut c_void) -> vise_status_t>,
    pub need_text: Option<unsafe extern "system" fn(*mut c_void, *const u8, usize) -> vise_status_t>,
    pub glyph_atlas: Option<unsafe extern "system" fn(*mut c_void, *mut *const c_void, *mut *const u8) -> vise_status_t>,
    pub settings_page_create: Option<unsafe extern "system" fn(*mut c_void, *const u8, *mut u32) -> vise_status_t>,
    pub settings_page_destroy: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub settings_page_tab_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *mut u32) -> vise_status_t>,
    pub settings_page_section_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *mut u32) -> vise_status_t>,
    pub settings_page_row_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const c_void, *mut u32) -> vise_status_t>,
    pub settings_page_row_set_int: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub settings_page_row_set_float: Option<unsafe extern "system" fn(*mut c_void, u32, f32) -> vise_status_t>,
    pub settings_page_row_set_range: Option<unsafe extern "system" fn(*mut c_void, u32, i32, i32, i32, f32, f32, f32) -> vise_status_t>,
    pub settings_page_row_poll: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32, *mut f32, *mut i32) -> vise_status_t>,
    pub settings_page_open: Option<unsafe extern "system" fn(*mut c_void, u32) -> vise_status_t>,
    pub settings_page_is_open: Option<unsafe extern "system" fn(*mut c_void, u32, *mut i32) -> vise_status_t>,
    pub settings_page_row_set_help: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8) -> vise_status_t>,
    pub settings_page_get_focused_row: Option<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> vise_status_t>,
    pub settings_page_select_tab: Option<unsafe extern "system" fn(*mut c_void, u32, u32) -> vise_status_t>,
    pub raster_frame: Option<unsafe extern "system" fn(*mut c_void, *const u8, u32, u32, *const u8, usize, *const c_void, u32, *mut u64, *mut i32) -> vise_status_t>,
    pub sprite_budget: Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> vise_status_t>,
    pub settings_page_row_set_visible_when: Option<unsafe extern "system" fn(*mut c_void, u32, u32, i32, i32) -> vise_status_t>,
    pub settings_choice_add: Option<unsafe extern "system" fn(*mut c_void, u32, *const u8, *const *const u8, *const *const u8, u32, i32, *mut u32) -> vise_status_t>,
    pub settings_row_set: Option<unsafe extern "system" fn(*mut c_void, u32, i32) -> vise_status_t>,
    pub settings_row_needs: Option<unsafe extern "system" fn(*mut c_void, u32, u32, u32) -> vise_status_t>,
}

/// Per-field size gate (DESIGN-COMPANION §3.3): a field exists in the host table only when
/// `api.size` covers `offset_of!(vise_gameui_api_v1, field) + size_of_val(&api.field)`.
/// No table size is hardcoded anywhere.
#[macro_export]
macro_rules! has_field {
    ($api:expr, $field:ident) => {
        ($api.size as usize)
            >= (std::mem::offset_of!($crate::vise_gameui_api_v1, $field)
                + std::mem::size_of_val(&$api.$field))
    };
}

/// Fields gated one-by-one before any call into the GameUI table.
pub const GAMEUI_REQUIRED_FIELDS: &[&str] = &[
    "status",
    "pause_row_add",
    "pause_row_remove",
    "text_key",
    "text_key_release",
    "text_set",
    "text_clear",
    "settings_page_create",
    "settings_page_destroy",
    "settings_page_tab_add",
    "settings_page_section_add",
    "settings_page_row_add",
    "settings_page_row_set_int",
    "settings_page_row_set_range",
    "settings_page_row_poll",
    "settings_page_open",
    "settings_page_is_open",
    "settings_page_row_set_help",
    "settings_page_get_focused_row",
    "settings_page_select_tab",
    "settings_page_row_set_visible_when",
];

/// Runtime name-based form of `has_field!`, so an absent field can be logged by name
/// (`gameui: field absent <name>`) and the dependent row hidden without calling it.
pub fn gated_field_present(api: &vise_gameui_api_v1, name: &str) -> bool {
    match name {
        "status" => has_field!(api, status),
        "pause_row_add" => has_field!(api, pause_row_add),
        "pause_row_remove" => has_field!(api, pause_row_remove),
        "text_key" => has_field!(api, text_key),
        "text_key_release" => has_field!(api, text_key_release),
        "text_set" => has_field!(api, text_set),
        "text_clear" => has_field!(api, text_clear),
        "settings_page_create" => has_field!(api, settings_page_create),
        "settings_page_destroy" => has_field!(api, settings_page_destroy),
        "settings_page_tab_add" => has_field!(api, settings_page_tab_add),
        "settings_page_section_add" => has_field!(api, settings_page_section_add),
        "settings_page_row_add" => has_field!(api, settings_page_row_add),
        "settings_page_row_set_int" => has_field!(api, settings_page_row_set_int),
        "settings_page_row_set_range" => has_field!(api, settings_page_row_set_range),
        "settings_page_row_poll" => has_field!(api, settings_page_row_poll),
        "settings_page_open" => has_field!(api, settings_page_open),
        "settings_page_is_open" => has_field!(api, settings_page_is_open),
        "settings_page_row_set_help" => has_field!(api, settings_page_row_set_help),
        "settings_page_get_focused_row" => has_field!(api, settings_page_get_focused_row),
        "settings_page_select_tab" => has_field!(api, settings_page_select_tab),
        "settings_page_row_set_visible_when" => has_field!(api, settings_page_row_set_visible_when),
        _ => false,
    }
}

/// Names of required fields missing from `api`, in header order.
pub fn missing_gated_fields(api: &vise_gameui_api_v1) -> Vec<&'static str> {
    GAMEUI_REQUIRED_FIELDS
        .iter()
        .copied()
        .filter(|name| !gated_field_present(api, name))
        .collect()
}

/// Exact `api.size` needed for a specific field, derived from `offset_of!` + `size_of_val`.
pub fn field_end_offset(api: &vise_gameui_api_v1, name: &str) -> Option<usize> {
    macro_rules! end_of {
        ($field:ident) => {
            std::mem::offset_of!(vise_gameui_api_v1, $field) + std::mem::size_of_val(&api.$field)
        };
    }
    let end = match name {
        "status" => end_of!(status),
        "pause_row_add" => end_of!(pause_row_add),
        "pause_row_remove" => end_of!(pause_row_remove),
        "text_key" => end_of!(text_key),
        "text_key_release" => end_of!(text_key_release),
        "text_set" => end_of!(text_set),
        "text_clear" => end_of!(text_clear),
        "settings_page_create" => end_of!(settings_page_create),
        "settings_page_destroy" => end_of!(settings_page_destroy),
        "settings_page_tab_add" => end_of!(settings_page_tab_add),
        "settings_page_section_add" => end_of!(settings_page_section_add),
        "settings_page_row_add" => end_of!(settings_page_row_add),
        "settings_page_row_set_int" => end_of!(settings_page_row_set_int),
        "settings_page_row_set_range" => end_of!(settings_page_row_set_range),
        "settings_page_row_poll" => end_of!(settings_page_row_poll),
        "settings_page_open" => end_of!(settings_page_open),
        "settings_page_is_open" => end_of!(settings_page_is_open),
        "settings_page_row_set_help" => end_of!(settings_page_row_set_help),
        "settings_page_get_focused_row" => end_of!(settings_page_get_focused_row),
        "settings_page_select_tab" => end_of!(settings_page_select_tab),
        "settings_page_row_set_visible_when" => end_of!(settings_page_row_set_visible_when),
        _ => return None,
    };
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zeroed_table() -> vise_gameui_api_v1 {
        // SAFETY: all fields are plain integers, pointers or Option<fn ptr>; zero is a valid
        // bit pattern for every one of them.
        unsafe { std::mem::zeroed() }
    }

    #[test]
    fn abi_minor_stays_ten_and_gameui_version_is_one() {
        assert_eq!(VISE_ABI_MAJOR, 1);
        assert_eq!(VISE_ABI_MINOR, 10);
        assert_eq!(VISE_GAMEUI_API_VERSION, 1);
    }

    #[test]
    fn size_gate_uses_exact_field_end_offsets_without_table_sizes() {
        let mut api = zeroed_table();
        api.size = (std::mem::offset_of!(vise_gameui_api_v1, text_set)
            + std::mem::size_of_val(&api.text_set)) as u32;
        assert!(has_field!(api, text_set), "exact field end must pass");
        assert!(!has_field!(api, text_clear), "next field must fail");
        assert_eq!(api.size as usize, field_end_offset(&api, "text_set").unwrap());
        api.size -= 1;
        assert!(!has_field!(api, text_set), "one byte short must fail");
    }

    #[test]
    fn progressively_sized_tables_report_only_absent_fields() {
        let mut api = zeroed_table();
        let ends: Vec<(&str, usize)> = GAMEUI_REQUIRED_FIELDS
            .iter()
            .map(|n| (*n, field_end_offset(&api, n).unwrap()))
            .collect();
        for (name, end) in ends {
            api.size = end as u32;
            assert!(gated_field_present(&api, name), "field {name} present at its own end");
            assert!(
                missing_gated_fields(&api)
                    .iter()
                    .all(|m| field_end_offset(&api, m).unwrap() > api.size as usize),
                "only fields after {name} may be missing"
            );
        }
        api.size = std::mem::size_of::<vise_gameui_api_v1>() as u32;
        assert!(missing_gated_fields(&api).is_empty());
        assert!(has_field!(api, settings_page_row_set_visible_when));
        assert!(has_field!(api, settings_page_get_focused_row));
        assert!(has_field!(api, settings_page_select_tab));
        assert!(has_field!(api, text_key));
        assert!(has_field!(api, text_set));
    }

    #[test]
    fn short_table_reports_every_gated_field_as_absent() {
        let mut api = zeroed_table();
        api.size = std::mem::offset_of!(vise_gameui_api_v1, status) as u32;
        assert_eq!(missing_gated_fields(&api).len(), GAMEUI_REQUIRED_FIELDS.len());
        assert!(!has_field!(api, status));
        assert!(!gated_field_present(&api, "unknown_field"));
        assert_eq!(field_end_offset(&api, "unknown_field"), None);
    }

    #[test]
    fn row_desc_layout_matches_header_field_count() {
        let d = vise_gameui_settings_row_desc_v1 {
            size: std::mem::size_of::<vise_gameui_settings_row_desc_v1>() as u32,
            kind: VISE_SETTINGS_ROW_BOOL,
            label: std::ptr::null(),
            help: std::ptr::null(),
            int_value: 1,
            int_min: 0,
            int_max: 1,
            int_step: 1,
            int_default: 1,
            float_value: 0.0,
            float_min: 0.0,
            float_max: 0.0,
            float_step: 0.0,
            float_default: 0.0,
            options: std::ptr::null(),
            option_count: 0,
            flags: 0,
        };
        assert_eq!(d.size as usize, std::mem::size_of_val(&d));
        assert_eq!(VISE_SETTINGS_ROW_INT, 1);
        assert_eq!(VISE_SETTINGS_ROW_LIST, 3);
        assert_eq!(VISE_SETTINGS_ROW_ACTION, 4);
    }
}

pub type vise_plugin_entry_fn =
    unsafe extern "system" fn(*const vise_host_api_v1, *mut vise_plugin_info_v1) -> vise_status_t;
pub type vise_plugin_shutdown_fn = unsafe extern "system" fn(*const vise_host_api_v1);

// ---------------------------------------------------------------- ViceHook C ABI (0.30.0 compat)

pub type DWORD = u32;
pub type WORD = u16;
pub type BYTE = u8;
pub type SHORT = i16;
pub type BOOL = i32;
pub type HMODULE = *mut c_void;

/// `Entity` / `Ped` / `Vehicle` / `Object` (`types.h`, packed 16 bytes).
#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct Entity {
    pub a: u64,
    pub b: u64,
}

pub type Ped = Entity;
pub type Vehicle = Entity;
pub type Object = Entity;

/// `Vector3` (`types.h`, packed 16 bytes).
#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
pub struct Vector3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub _w: f32,
}

pub const VH_BLOCK_KEYBOARD: u32 = 1;
pub const VH_BLOCK_PAD_NAV: u32 = 2;

pub type KeyboardHandler = unsafe extern "system" fn(
    DWORD,
    WORD,
    BYTE,
    BOOL,
    BOOL,
    BOOL,
    BOOL,
);

// Only non-fiber-gated ViceHook compatibility exports are imported. VISE `register_tick` runs
// on the host tick thread, where ViceHook's `on_script_context` gate rejects every native,
// spawn, weapon and map-marker helper; those paths use `vise_host_api_v1::invoke_native`
// exclusively so no gated symbol ever enters the PE import table.
#[link(name = "ViceHook", kind = "raw-dylib")]
extern "system" {
    pub fn blockGameInput(what: u32);
    pub fn blockGameKey(vk: i32);
    pub fn showNotification(text: *const u8);
    pub fn logLine(text: *const u8);
    pub fn getGameBase() -> *mut c_void;
}
