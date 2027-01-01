//! GTA-VI-PETs — standalone companion-pet MOD packaged as a VISE ABI 1.10 `.asi` plugin.
//!
//! Exports `vise_plugin_init` / `vise_plugin_shutdown` (unmangled C symbols). All host
//! lifecycle, native dispatch, keyboard input, HUD drawing and pause-menu integration go
//! through `vise_host_api_v1` (including `invoke_native`; no ViceHook fiber-gated fallback).
//! There is no external F9-panel dependency and no private D3D11/DirectComposition window.

#![forbid(unsafe_op_in_unsafe_fn)]

mod companion;
mod gameui_page;
mod rename_ui;
mod settings;

use std::ffi::{c_void, OsString};
use std::os::windows::ffi::OsStringExt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use pets_abi::{
    vise_draw_api_v1, vise_handle_t, vise_host_api_v1, vise_pause_command_v1,
    vise_pause_entry_desc_v1, vise_plugin_info_v1, vise_status_t, vise_str_view_t,
    VISE_ERR_ABI_MISMATCH, VISE_ERR_INVALID_ARG, VISE_OK, VISE_PAUSE_ENTRY_DESC_ICON_SIZE,
    VISE_PAUSE_ENTRY_FLAG_NONE, VISE_PAUSE_ICON_DEFAULT,
};
use pets_core::api::legacy::{bond, bonding, hud, pet, rename::RenameOrigin};
use pets_host::adapters::{vise_gameui as gui, vise_interact_menu as menu_adapter};
use pets_host::{draw, log_line, win};

const NAME: &[u8] = b"GTA-VI-PETs";
const VERSION: &[u8] = b"0.1.0";
const AUTHOR: &[u8] = b"GTA-VI-PETs";

const DLL_PROCESS_ATTACH: u32 = 1;

static PLUGIN_HMODULE: AtomicUsize = AtomicUsize::new(0);
static PLUGIN_DIR: OnceLock<PathBuf> = OnceLock::new();
static PAUSE_ENTRY: AtomicU64 = AtomicU64::new(0);
static TICK_HANDLE: AtomicU64 = AtomicU64::new(0);
static KEY_HANDLE: AtomicU64 = AtomicU64::new(0);
static HUD_HANDLE: AtomicU64 = AtomicU64::new(0);
static PAUSE_HANDLE: AtomicU64 = AtomicU64::new(0);
/// Key edges waiting for the script tick; `register_key` may run on the window thread.
/// The fourth cell carries the `ToUnicodeW`-resolved UTF-8 character (if any).
static KEYS: Mutex<Vec<(u32, i32, u32, Option<char>)>> = Mutex::new(Vec::new());

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetKeyboardState(lp_key_state: *mut u8) -> i32;
    fn MapVirtualKeyW(u_code: u32, u_map_type: u32) -> u32;
    #[link_name = "ToUnicode"]
    fn ToUnicodeW(
        w_vk: u32,
        w_scan: u32,
        lp_key_state: *const u8,
        lpw_str: *mut u16,
        cch_str: i32,
        w_flags: u32,
    ) -> i32;
}

/// Resolve one key press to a UTF-16 character via `ToUnicodeW`, including dead keys
/// (retry with a neutral key state to obtain the base character), then to a Rust `char`.
/// No game natives or global mod state are touched: safe on the window thread.
fn unicode_key_char(vk: u32) -> Option<char> {
    let mut state = [0u8; 256];
    // SAFETY: `state` is a writable 256-byte key-state array.
    if unsafe { GetKeyboardState(state.as_mut_ptr()) } == 0 {
        return None;
    }
    // SAFETY: plain VK-to-scancode query.
    let scan = unsafe { MapVirtualKeyW(vk, 0) };
    let mut units = [0u16; 8];
    // SAFETY: `units` is a writable 8-unit UTF-16 buffer and `state` is a live 256-byte array.
    let mut n = unsafe { ToUnicodeW(vk, scan, state.as_ptr(), units.as_mut_ptr(), units.len() as i32, 0) };
    if n == -1 {
        let neutral = [0u8; 256];
        // SAFETY: `neutral` is a valid 256-byte key-state array and `units` is writable.
        n = unsafe { ToUnicodeW(vk, scan, neutral.as_ptr(), units.as_mut_ptr(), units.len() as i32, 0) };
    }
    if n <= 0 {
        return None;
    }
    String::from_utf16_lossy(&units[..(n as usize).min(units.len())]).chars().next()
}

/// Combine the Win32 character with the ASCII VK fallback for non-text keys.
fn key_char(vk: u32, down: i32, win_ch: Option<char>) -> Option<char> {
    if down == 0 {
        return None;
    }
    win_ch.or_else(|| {
        let layout = pets_core::api::legacy::interact_menu::layout();
        pets_core::api::legacy::interact_menu::printable_vk_char(layout, vk)
    })
}

/// Window-thread-safe enqueue of one key edge with its resolved character.
fn enqueue_key(vk: u32, down: i32, mods: u32, ch: Option<char>) {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    if keys.len() < pets_core::api::ui_layout().event_queue_max {
        keys.push((vk, down, mods, ch));
    }
}

/// VKs currently held down as seen by the edge dispatcher. Both the VISE `register_key`
/// callback and the tick-time `GetAsyncKeyState` sampler feed this table, so one physical
/// press is dispatched exactly once whichever source is alive.
static KEY_DOWN: Mutex<Vec<i32>> = Mutex::new(Vec::new());

fn key_state_is_down(vk: u32) -> bool {
    KEY_DOWN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|&k| k == vk as i32)
}

/// Record one physical edge and enqueue it only when it changes the held-key table.
fn emit_edge_once(vk: u32, down: bool, mods: u32, ch: Option<char>) {
    {
        let mut state = KEY_DOWN.lock().unwrap_or_else(|e| e.into_inner());
        let was_down = state.iter().any(|&k| k == vk as i32);
        if was_down == down {
            return;
        }
        if down {
            state.push(vk as i32);
        } else {
            state.retain(|&k| k != vk as i32);
        }
    }
    enqueue_key(vk, if down { 1 } else { 0 }, mods, ch);
}

/// Whether the foreground window is a visible window of this game process.
fn game_is_foreground() -> bool {
    // SAFETY: plain user32/kernel32 queries; `pid` is a live stack out-pointer.
    unsafe {
        let fg = win::GetForegroundWindow();
        if fg.is_null() || win::IsWindowVisible(fg) == 0 {
            return false;
        }
        let mut pid = 0u32;
        win::GetWindowThreadProcessId(fg, &mut pid);
        pid != 0 && pid == win::GetCurrentProcessId()
    }
}

/// VISE only forwards `register_key` edges when its in-process DX12 overlay is attached to
/// the game swapchain (the only place it subclasses the game window's WndProc). In
/// `frame_gen_compat = safe` VISE draws through its external D3D11 overlay and never sees
/// keyboard messages, so no edge reaches `on_key`. Sample the bound keys with
/// `GetAsyncKeyState` on the script tick and feed the same edge table instead.
fn poll_keyboard_edges() {
    let focused = game_is_foreground();
    let keymap = settings::keymap();
    let mut polled = keymap.polled_vks();
    polled.sort_unstable();
    polled.dedup();
    for vk in polled {
        // Virtual gamepad VKs are synthesized by the pad path, not keyboard keys.
        if vk <= 0 || companion::is_pad_vk(vk) {
            continue;
        }
        // SAFETY: plain user32 key-state query.
        let raw = unsafe { win::GetAsyncKeyState(vk) } as u16;
        // High bit: held now. Low bit: pressed since the previous call on this thread.
        let want_down = focused && (raw & 0x8000 != 0 || raw & 0x0001 != 0);
        if want_down == key_state_is_down(vk as u32) {
            continue;
        }
        static POLL_NOTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !POLL_NOTE.swap(true, Ordering::AcqRel) {
            log_line("input: keyboard polled on the script tick (register_key silent)");
        }
        let ch = if want_down { unicode_key_char(vk as u32) } else { None };
        emit_edge_once(vk as u32, want_down, 0, ch);
    }
}

/// Live-side effects of a committed rename over the three-file truth.
struct LiveRenameSink {
    flushed: bool,
}

impl bond::RenameSink for LiveRenameSink {
    fn flush_active_to_roster(&mut self) {
        if !self.flushed {
            pet::pet_with(|p| p.flush_active_to_roster());
            self.flushed = true;
        }
    }
    fn set_hud_name(&mut self, name: &str) {
        // The HUD snapshot is rebuilt each frame from `BondedPet.name`; mirror into the
        // live settings cache so HUD, menu, prompts and toasts all use the new name.
        pet::pet_with(|p| p.settings.name = name.to_string());
    }
    fn set_text_key(&mut self, name: &str) {
        // Only the native call computes the key hash; emit the canonical no-hash log once.
        if let Some(hash) = gui::text_key(name) {
            gui::text_set(hash, name);
        }
        let _ = pets_core::api::legacy::rename_ui::log_text_key(name);
    }
    fn toast(&mut self, text: &str) {
        pets_host::notify(text);
    }
}

/// Applies one rename transaction to `bonding.dat` + `pets.json` from the live global roster
/// (never reloading a stale disk snapshot) and refreshes the live roster.
fn commit_rename(
    dir: &Path,
    uid: &str,
    name: &str,
    sink: &mut dyn bond::RenameSink,
) -> Result<Vec<String>, String> {
    // Flush live active fields into the global roster before snapshotting it, so the
    // atomic rename writes live truth instead of overwriting it with a stale disk snapshot.
    sink.flush_active_to_roster();
    let (mut file, mut settings) = pet::pet_with(|p| (
        bonding::BondingFile { tuning: p.bond_cfg, roster: p.roster.clone() },
        p.settings.clone(),
    ));
    let mut hud_state = hud::HudState::new();
    hud_state.present = true;
    hud_state.name = pet::pet_name();
    let commit = bond::apply_rename(
        dir, &mut file, &mut settings, &mut hud_state, sink, uid, name,
    )
    .map_err(|err| err.reason().to_string())?;
    pet::pet_with(|p| {
        p.settings = settings.clone();
        if let Some(entry) = p.roster.find_mut(uid) {
            entry.name = commit.new_name.clone();
        }
        p.dirty = false;
    });
    Ok(commit.logs)
}

/// Applies one rename transaction to `bonding.dat` + `pets.json` and refreshes the live roster.
struct LiveRenameCommitter {
    dir: PathBuf,
}

impl rename_ui::RenameCommitter for LiveRenameCommitter {
    fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String> {
        commit_rename(&self.dir, uid, name, &mut LiveRenameSink { flushed: false })
    }
}

/// Open the free-form rename editor for any roster uid (active or stabled) on the script tick.
pub fn begin_rename(origin: RenameOrigin, uid: &str, current_name: &str) -> String {
    settings::set_editing(true);
    rename_ui::begin(origin, uid, current_name)
}

fn pack_handle(h: vise_handle_t) -> u64 {
    ((h.generation as u64) << 32) | h.id as u64
}

pub(crate) fn unpack_handle(v: u64) -> vise_handle_t {
    vise_handle_t { id: v as u32, generation: (v >> 32) as u32 }
}

/// Resolve the plugin's own directory on the heap, outside the loader lock.
/// `DllMain` only records the module handle: a 64 KiB stack buffer there causes
/// STATUS_STACK_OVERFLOW in `_alloca_probe` on runners whose mod-load thread has
/// a small stack.
fn plugins_dir() -> PathBuf {
    if let Some(dir) = PLUGIN_DIR.get() {
        return dir.clone();
    }
    let mut buf = vec![0u16; 1024];
    let hmodule = PLUGIN_HMODULE.load(Ordering::Acquire) as *mut c_void;
    // SAFETY: `buf` is a writable heap buffer of `buf.len()` u16 values; `hmodule` is
    // the handle recorded at DLL_PROCESS_ATTACH.
    let n = unsafe { win::GetModuleFileNameW(hmodule, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let used = n.min(buf.len());
    let path = PathBuf::from(OsString::from_wide(&buf[..used]));
    let dir = path.parent().map(PathBuf::from).unwrap_or_default();
    let _ = PLUGIN_DIR.set(dir.clone());
    dir
}

/// One-time, non-destructive migration of saved pet state and settings from the old
/// the legacy `companion-pets` layout into the standalone `GTA-VI-PETs` layout.
fn migrate_legacy(dir: &Path) {
    let new_ini = dir.join("GTA-VI-PETs.ini");
    let old_ini = dir.join("companion-pets.ini");
    if !new_ini.exists() && old_ini.is_file() {
        match fs::copy(&old_ini, &new_ini) {
            Ok(_) => log_line("migrate: companion-pets.ini -> GTA-VI-PETs.ini"),
            Err(e) => log_line(&format!("migrate: INI copy failed: {e}")),
        }
    }
    let new_data = dir.join("GTA-VI-PETs");
    let old_data = dir.join("companion-pets");
    if !new_data.exists() && old_data.is_dir() {
        if fs::create_dir_all(&new_data).is_ok() {
            for name in ["pets.json", "bonding.dat"] {
                let src = old_data.join(name);
                let dst = new_data.join(name);
                if src.is_file() && !dst.exists() {
                    match fs::copy(&src, &dst) {
                        Ok(_) => log_line(&format!("migrate: companion-pets/{name} -> GTA-VI-PETs/{name}")),
                        Err(e) => log_line(&format!("migrate: {name} copy failed: {e}")),
                    }
                }
            }
        }
    }
}

/// Register the pause-menu entry once VISE advertises the `pause_menu` capability.
/// Some runs report it only after the first script ticks, so init retries on the tick thread.
fn try_register_pause_entry(h: &vise_host_api_v1) -> bool {
    if PAUSE_HANDLE.load(Ordering::Acquire) != 0 || !pets_host::has_cap(pets_host::CAP_PAUSE_MENU) {
        return false;
    }
    let Some(register_pause_entry) = h.register_pause_entry else { return false };
    let desc = vise_pause_entry_desc_v1 {
        size: VISE_PAUSE_ENTRY_DESC_ICON_SIZE,
        flags: VISE_PAUSE_ENTRY_FLAG_NONE,
        label: vise_str_view_t::from_bytes(settings::title(settings::lang_zh()).as_bytes()),
        on_select: Some(on_pause_select),
        on_command: Some(on_pause_command),
        user: std::ptr::null_mut(),
        icon_kind: VISE_PAUSE_ICON_DEFAULT,
        icon_index: 0,
        icon_key: 0,
    };
    let mut handle = vise_handle_t::default();
    // SAFETY: the descriptor's label/function pointers are `'static`.
    if unsafe { register_pause_entry(h.ctx, &desc, &mut handle) } == VISE_OK {
        PAUSE_HANDLE.store(pack_handle(handle), Ordering::Release);
        pets_host::log_line("settings: pause entry registered on delayed capability refresh");
        true
    } else {
        false
    }
}

unsafe extern "system" fn on_tick(_user: *mut c_void, dt: f64) {
    let dt = dt.clamp(0.0, 0.25) as f32;
    if PAUSE_HANDLE.load(Ordering::Acquire) == 0 {
        static RETRIES: AtomicU32 = AtomicU32::new(0);
        if RETRIES.fetch_add(1, Ordering::AcqRel) < 600 {
            if let Some(h) = pets_host::host() {
                pets_host::init_host(h as *const vise_host_api_v1);
                try_register_pause_entry(h);
            }
        }
    }
    gameui_page::poll();
    poll_keyboard_edges();
    let mut keys = std::mem::take(&mut *KEYS.lock().unwrap_or_else(|e| e.into_inner()));
    // Rename editor has absolute input priority: every queued key is consumed while editing,
    // so no K9 hotkey, settings page or interaction menu can fire during text entry.
    if rename_ui::blocks_hotkeys() {
        let mut committer = LiveRenameCommitter { dir: plugins_dir() };
        rename_ui::consume_frame(&keys, &mut committer);
        settings::set_editing(rename_ui::editing());
        keys.clear();
    } else if settings::editing() {
        let (name, uid, _, _) = companion::active_pet_snapshot();
        begin_rename(RenameOrigin::L2Roster, &uid, &name);
        keys.clear();
    }
    for (vk, down, mods, _) in keys {
        let repeat = (mods & pets_abi::VISE_KEY_MOD_REPEAT) != 0;
        // Dedicated direct settings hotkey: the configured MenuToggle opens the PETs
        // settings page even when the host reserves F6 for cursor lock or omits the pause
        // capability. Esc still opens the native pause menu with our registered entry.
        let menu_vk = settings::keymap().vk(pets_core::api::legacy::input::Action::MenuToggle);
        if down != 0
            && !repeat
            && menu_vk == Some(vk as i32)
            && !gameui_page::gameui_active()
            && !settings::page_open()
            && !rename_ui::blocks_hotkeys()
        {
            if gameui_page::ensure_created() && gameui_page::gameui_active() {
                gameui_page::open();
            } else {
                settings::open_page();
            }
            pets_host::log_line("settings: opened via menu hotkey");
            continue;
        }
        if gameui_page::gameui_active() {
            gameui_page::on_key(vk, down, mods);
            continue;
        }
        if !settings::on_key(vk, down, mods) && !repeat && !settings::consume_back_edge(vk) {
            companion::on_key(vk, down != 0, down == 0);
        }
    }
    let ui_open = gameui_page::gameui_active() || settings::page_open() || pets_host::vise_menu_open();
    companion::tick(ui_open, settings::lang_zh(), dt);
}

unsafe extern "system" fn on_key(_user: *mut c_void, vk: u32, down: i32, mods: u32) {
    if down != 0 && (mods & pets_abi::VISE_KEY_MOD_REPEAT) == 0 {
        pets_host::log_line(&format!("input: key vk={vk} down={down} mods={mods}"));
    }
    let win_ch = unicode_key_char(vk);
    let ch = key_char(vk, down, win_ch);
    emit_edge_once(vk, down != 0, mods, ch);
}

unsafe extern "system" fn on_hud(_user: *mut c_void, api: *const vise_draw_api_v1) {
    if api.is_null() {
        return;
    }
    // SAFETY: the draw table is borrowed for the duration of this callback (vise.h:139).
    let api = unsafe { &*api };
    let (w, h) = (api.viewport_width, api.viewport_height);
    menu_adapter::set_viewport(w, h);
    let lang = if settings::lang_zh() {
        pets_core::api::Language::Zh
    } else {
        pets_core::api::Language::En
    };
    // `draw_editor` manages its own `with_api` scope; call it outside the outer scope so
    // its TLS reset cannot clear the draw table for subsequent panels.
    if rename_ui::draw_editor(api, lang) {
        return;
    }
    draw::with_api(api, || {
        if settings::page_open() {
            settings::draw_page();
        } else {
            companion::draw(w, h);
        }
        companion::draw_interaction(api, lang);
    });
}

unsafe extern "system" fn on_pause_select(_user: *mut c_void, entry: vise_handle_t) -> i32 {
    if entry.id == 0 {
        return 0;
    }
    PAUSE_ENTRY.store(pack_handle(entry), Ordering::Release);
    if gameui_page::ensure_created() && gameui_page::gameui_active() {
        gameui_page::open();
    } else {
        settings::open_page();
        if let Some(h) = pets_host::host() {
            if let Some(active) = h.set_pause_page_active {
                // SAFETY: `entry` is the live handle passed by VISE for this selection.
                let _ = unsafe { active(h.ctx, entry, 1) };
            }
        }
        pets_host::emit_event("pets.settings.open", "");
    }
    1
}

/// Whether either the self-drawn settings page or the native GameUI page owns pause input.
fn pause_settings_active() -> bool {
    settings::page_open() || gameui_page::gameui_active()
}

unsafe extern "system" fn on_pause_command(
    _user: *mut c_void,
    entry: vise_handle_t,
    command: *const vise_pause_command_v1,
) -> i32 {
    if entry.id == 0 {
        return 0;
    }
    PAUSE_ENTRY.store(pack_handle(entry), Ordering::Release);
    if !pause_settings_active() || command.is_null() {
        return 0;
    }
    // SAFETY: VISE borrows `command` for the duration of this synchronous callback.
    let kind = unsafe { (*command).kind };
    if kind != pets_abi::VISE_PAUSE_CMD_UNKNOWN {
        // Accept/A is handled by `register_key` while our page is up; pass anything else
        // back to VISE and the game so no pause soft-lock can develop.
        return 0;
    }
    // Back/B closes our settings page without unpausing or navigating the game's menus.
    if gameui_page::gameui_active() {
        gameui_page::cancel();
    } else {
        settings::close_page_ui();
    }
    1
}

/// VISE plugin entry (`VISE_PLUGIN_ENTRY`, vise.h:718).
#[no_mangle]
pub unsafe extern "system" fn vise_plugin_init(
    host: *const vise_host_api_v1,
    info: *mut vise_plugin_info_v1,
) -> vise_status_t {
    if host.is_null() || info.is_null() {
        return VISE_ERR_INVALID_ARG;
    }
    // SAFETY: VISE owns both pointers for the duration of the call.
    let host_ref = unsafe { &*host };
    pets_core::api::set_logger(log_line);
    let dir = plugins_dir();
    pets_host::open_log(&dir);
    settings::set_ini_path(&dir);
    migrate_legacy(&dir);
    let cfg = pets_core::api::load_config(&dir);
    log_line(&format!("api: version={} stable_facade=1", pets_core::api::ApiVersion::CURRENT));
    let assets = pets_host::assets::init(&dir, "0.1.0");
    log_line(&pets_host::assets::inject_capabilities(assets));
    log_line(&format!(
        "assets: wired catalog={} outfits={}",
        pets_core::api::ports::AssetProvider::catalog(assets).len(),
        pets_host::assets::outfit_catalog()
            .map(|v| pets_core::api::ports::OutfitCatalogPort::entries(&v, "").len())
            .unwrap_or_default()
    ));
    settings::load();
    gameui_page::probe();
    if !pets_host::init_host(host) {
        let msg = format!(
            "host ABI {}.{} rejected (need {}.{})",
            host_ref.abi_major, host_ref.abi_minor,
            pets_abi::VISE_ABI_MAJOR, pets_abi::VISE_ABI_MINOR
        );
        log_line(&msg);
        if let Some(log) = host_ref.log {
            let full = format!("[GTA-VI-PETs] {msg}");
            // SAFETY: `full` is a live UTF-8 buffer for the synchronous host log call.
            unsafe { log(host_ref.ctx, pets_abi::VISE_LOG_ERROR, vise_str_view_t::from_str(&full)) };
        }
        return VISE_ERR_ABI_MISMATCH;
    }
    log_line(&format!(
        "GTA-VI-PETs {} starting (host ABI {}.{})",
        String::from_utf8_lossy(VERSION),
        host_ref.abi_major,
        host_ref.abi_minor
    ));
    // SAFETY: `info` is a live writable struct supplied by VISE.
    let info = unsafe { &mut *info };
    info.size = std::mem::size_of::<vise_plugin_info_v1>() as u32;
    info.abi_major = pets_abi::VISE_ABI_MAJOR;
    info.abi_minor = host_ref.abi_minor.min(pets_abi::VISE_ABI_MINOR);
    info.name = vise_str_view_t::from_bytes(NAME);
    info.version = vise_str_view_t::from_bytes(VERSION);
    info.author = vise_str_view_t::from_bytes(AUTHOR);

    // `Disable=1` in GTA-VI-PETs.ini is an explicit kill switch: nothing is initialized.
    if cfg.disabled {
        log_line("kill switch: Disable=1 in GTA-VI-PETs.ini — companion init skipped");
        return VISE_OK;
    }
    companion::init(&dir);
    companion::set_enabled(settings::enabled());

    let h = pets_host::host().expect("host bound above");
    if pets_host::has_cap(pets_host::CAP_SCRIPT_TICK) {
        if let Some(register_tick) = h.register_tick {
            let mut handle = vise_handle_t::default();
            // SAFETY: `on_tick` runs on the script tick thread; no borrowed pointers.
            if unsafe { register_tick(h.ctx, on_tick, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                TICK_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    if pets_host::has_cap(pets_host::CAP_KEYBOARD) {
        if let Some(register_key) = h.register_key {
            let mut handle = vise_handle_t::default();
            // SAFETY: key callback only queues into `KEYS`, never calls natives or locks K9 state.
            if unsafe { register_key(h.ctx, on_key, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                KEY_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    if pets_host::has_cap(pets_host::CAP_OVERLAY_DRAW) {
        if let Some(register_hud) = h.register_hud {
            let mut handle = vise_handle_t::default();
            // SAFETY: HUD callback only draws within `draw::with_api`; no natives invoked.
            if unsafe { register_hud(h.ctx, on_hud, std::ptr::null_mut(), &mut handle) } == VISE_OK {
                HUD_HANDLE.store(pack_handle(handle), Ordering::Release);
            }
        }
    }
    try_register_pause_entry(h);
    log_line(&format!(
        "GTA-VI-PETs ready: caps={:#x} tick={} key={} hud={} pause={}",
        pets_host::caps(),
        TICK_HANDLE.load(Ordering::Relaxed) != 0,
        KEY_HANDLE.load(Ordering::Relaxed) != 0,
        HUD_HANDLE.load(Ordering::Relaxed) != 0,
        PAUSE_HANDLE.load(Ordering::Relaxed) != 0,
    ));
    VISE_OK
}

/// Optional VISE shutdown entry (`VISE_PLUGIN_SHUTDOWN`, vise.h:721).
#[no_mangle]
pub unsafe extern "system" fn vise_plugin_shutdown(_host: *const vise_host_api_v1) {
    gameui_page::shutdown_deferred();
    settings::close_page();
    if let Some(h) = pets_host::host() {
        let unreg = [
            (h.unregister_pause_entry, PAUSE_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_hud, HUD_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_key, KEY_HANDLE.swap(0, Ordering::AcqRel)),
            (h.unregister_tick, TICK_HANDLE.swap(0, Ordering::AcqRel)),
        ];
        for (f, packed) in unreg {
            if packed != 0 {
                if let Some(f) = f {
                    // SAFETY: handles were produced by the matching registration calls.
                    unsafe { let _ = f(h.ctx, unpack_handle(packed)); }
                }
            }
        }
    }
    PAUSE_ENTRY.store(0, Ordering::Release);
    companion::shutdown();
    log_line("GTA-VI-PETs shutdown");
    pets_host::shutdown_host();
}

#[no_mangle]
pub extern "system" fn DllMain(hmodule: *mut c_void, reason: u32, _reserved: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        PLUGIN_HMODULE.store(hmodule as usize, Ordering::Release);
        // SAFETY: standard loader bookkeeping; no locks, heap, I/O or large stack frames
        // under the loader lock. Path resolution happens later in `vise_plugin_init`.
        unsafe { let _ = win::DisableThreadLibraryCalls(hmodule); }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::{
        commit_rename, enqueue_key, key_char, on_pause_command, pause_settings_active, plugins_dir,
        rename_ui, settings, vise_handle_t, DllMain, DLL_PROCESS_ATTACH, KEYS, PLUGIN_DIR,
        PLUGIN_HMODULE,
    };
    use std::path::Path;
    use pets_core::api::legacy::bond;
    use pets_core::api::legacy::bonding::{self, BondTuning, BondedPet, Roster, RosterState};
    use pets_core::api::legacy::breeds::Species;
    use pets_core::api::legacy::input::{VK_RETURN, VK_SPACE};
    use pets_core::api::legacy::pet;
    use pets_core::api::legacy::rename::RenameOrigin;
    use std::sync::atomic::Ordering;

    /// Restores the process-global `Pet` singleton even when an assertion fails.
    struct PetGuard(pet::Pet);
    impl Drop for PetGuard {
        fn drop(&mut self) {
            pet::pet_with(|p| *p = self.0.clone());
        }
    }

    #[test]
    fn dllmain_does_not_resolve_paths_under_loader_lock() {
        let h = 0x1800_0000usize as *mut std::ffi::c_void;
        assert_eq!(DllMain(h, DLL_PROCESS_ATTACH, std::ptr::null_mut()), 1);
        assert_eq!(PLUGIN_HMODULE.load(Ordering::Acquire), h as usize);
        assert!(PLUGIN_DIR.get().is_none());
        let _ = plugins_dir();
    }

    #[test]
    fn composition_root_uses_only_the_stable_domain_facade() {
        let sources = [
            include_str!("lib.rs"),
            include_str!("companion.rs"),
            include_str!("settings.rs"),
            include_str!("gameui_page.rs"),
        ];
        let prefix = "pets_core::";
        let mut modules = Vec::new();
        for src in sources {
            // Scan production code only, excluding this test module's literals.
            let src = src.split("#[cfg(test)]").next().unwrap_or(src);
            for (at, _) in src.match_indices(prefix) {
                let tail = &src[at + prefix.len()..];
                let ident: String = tail
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                modules.push(ident);
            }
        }
        assert!(!modules.is_empty());
        assert!(
            modules.iter().all(|m| m == "api"),
            "composition root referenced internal domain modules: {modules:?}"
        );
    }

    #[test]
    fn pause_command_guard_allows_both_settings_layers() {
        settings::close_page();
        assert!(!pause_settings_active());
        settings::open_page();
        assert!(pause_settings_active(), "L1 pause page must reach the Back handler");
        let cmd = pets_abi::vise_pause_command_v1 {
            size: std::mem::size_of::<pets_abi::vise_pause_command_v1>() as u32,
            kind: pets_abi::VISE_PAUSE_CMD_UNKNOWN,
            event_rva: 0,
            router: std::ptr::null_mut(),
            event: std::ptr::null_mut(),
        };
        let entry = vise_handle_t { id: 7, generation: 1 };
        // SAFETY: synchronous test call with a live command struct and dummy entry handle.
        assert_eq!(unsafe { on_pause_command(std::ptr::null_mut(), entry, &cmd) }, 1);
        assert!(!settings::page_open(), "Back closed the L1 settings page");
        assert!(settings::consume_back_edge(pets_core::api::legacy::input::VK_ESCAPE as u32));
        let src = include_str!("lib.rs");
        assert!(
            src.contains("if !pause_settings_active() || command.is_null()"),
            "on_pause_command must not guard on L1 page_open alone"
        );
    }

    #[test]
    fn pe_exports_remain_exactly_the_three_vise_entry_points() {
        let src = include_str!("lib.rs");
        let mut exports = Vec::new();
        for line in src.lines() {
            if line.contains("#[no_mangle]") {
                continue;
            }
            if let Some(rest) = line.strip_prefix("pub unsafe extern \"system\" fn ") {
                exports.push(rest.split('(').next().unwrap_or("").trim().to_owned());
            } else if let Some(rest) = line.strip_prefix("pub extern \"system\" fn ") {
                exports.push(rest.split('(').next().unwrap_or("").trim().to_owned());
            }
        }
        exports.sort();
        assert_eq!(
            exports,
            vec!["DllMain", "vise_plugin_init", "vise_plugin_shutdown"]
        );
    }

    #[test]
    fn utf8_char_enqueues_and_rename_editor_consumes_it() {
        let _guard = rename_ui::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        rename_ui::reset_for_test();
        rename_ui::begin(RenameOrigin::L2Roster, "uid-c", "阿柴");
        enqueue_key(VK_SPACE as u32, 1, 0, Some('小'));
        enqueue_key(VK_SPACE as u32, 1, 0, Some('🐕'));
        enqueue_key(VK_RETURN as u32, 1, 0, None);
        let keys = std::mem::take(&mut *KEYS.lock().unwrap_or_else(|e| e.into_inner()));
        assert_eq!(keys[0].3, Some('小'));
        assert_eq!(keys[1].3, Some('🐕'));
        struct Rec(Vec<(String, String)>);
        impl rename_ui::RenameCommitter for Rec {
            fn commit(&mut self, uid: &str, name: &str) -> Result<Vec<String>, String> {
                self.0.push((uid.to_string(), name.to_string()));
                Ok(vec![])
            }
        }
        let mut rec = Rec(Vec::new());
        assert_eq!(rename_ui::consume_frame(&keys, &mut rec), 3);
        assert_eq!(rec.0, vec![("uid-c".into(), "阿柴小🐕".into())]);
        assert_eq!(key_char(VK_SPACE as u32, 1, Some('阿')), Some('阿'));
        assert_eq!(key_char(b'A' as u32, 1, None), Some('A'));
        assert_eq!(key_char(VK_SPACE as u32, 0, Some('阿')), None);
        rename_ui::reset_for_test();
    }

    #[test]
    fn live_rename_commit_preserves_unflushed_live_fields() {
        let _guard = settings::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _pet_guard = PetGuard(pet::pet_with(|p| p.clone()));
        let dir = std::env::temp_dir().join(format!("pets-live-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut roster = Roster::new(3);
        let mut entry = BondedPet::new_world_adopt(
            "uid-live".into(), "旧名".into(), Species::Dog, "breed-a".into(), 0, 0, 1,
        );
        entry.state = RosterState::Active;
        roster.add(entry, false).unwrap();
        roster.set_active("uid-live");
        let disk = bonding::BondingFile { tuning: BondTuning::default(), roster };
        bonding::bonding_save(&dir, &disk);
        let mut settings = pet::pet_settings();
        settings.name = "旧名".into();
        settings.active_uid = "uid-live".into();
        settings.hunger = 77.0;
        settings.affection = 88.0;
        let mut st = pet::pet_state();
        st.uid = "uid-live".into();
        st.bond_level = 3;
        st.bond_xp = 9;
        pet::pet_with(|p| {
            p.roster = disk.roster.clone();
            p.bond_cfg = disk.tuning.clone();
            p.st = st;
            p.settings = settings.clone();
            p.data_dir = Some(dir.clone());
            p.dirty = true;
        });
        /// Mirrors `LiveRenameSink::flush_active_to_roster` without native toast calls.
        struct FlushingSink;
        impl bond::RenameSink for FlushingSink {
            fn flush_active_to_roster(&mut self) {
                pet::pet_with(|p| p.flush_active_to_roster());
            }
            fn set_hud_name(&mut self, _name: &str) {}
            fn set_text_key(&mut self, _name: &str) {}
            fn toast(&mut self, _text: &str) {}
        }
        let logs = commit_rename(&dir, "uid-live", "雪球", &mut FlushingSink).unwrap();
        assert!(logs.iter().any(|l| l.contains("\"旧名\" -> \"雪球\"")));
        let saved = bonding::bonding_load(&dir, &settings, 3);
        let live = saved.roster.find("uid-live").unwrap();
        assert_eq!(live.name, "雪球");
        assert_eq!(live.bond_level, 3, "unflushed live bond_level must not be overwritten");
        assert_eq!(live.bond_xp, 9, "unflushed live bond_xp must not be overwritten");
        assert_eq!(live.hunger, 77.0, "unflushed live hunger must not be overwritten");
        assert_eq!(live.affection, 88.0, "unflushed live affection must not be overwritten");
        assert_eq!(pet::pet_settings().name, "雪球");
        assert!(!pet::pet_with(|p| p.dirty));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn startup_injects_catalog_capabilities_into_process_truth() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .unwrap();
        let paths = pets_host::assets::AssetPaths::new(
            project,
            &project.join("profiles").join("natives.1.0.2.1.json"),
        );
        let catalog = pets_host::assets::load_assets(&paths, "0.1.0");
        let line = pets_host::assets::inject_capabilities(&catalog);
        assert!(line.contains("matches_catalog=true"), "{line}");
        assert_eq!(pets_core::state::active_capabilities(), *catalog.capabilities());
    }

    #[test]
    fn text_key_log_has_single_canonical_no_hash_line() {
        let line = pets_core::api::legacy::rename_ui::log_text_key("小黑");
        assert_eq!(line, "gameui: text_key updated name=小黑");
        assert!(!line.contains("hash="));
        let prod = include_str!("lib.rs").split("#[cfg(test)]").next().unwrap_or_default();
        assert!(!prod.contains("hash="), "no fake hash log in composition root");
        assert!(!prod.contains("logs.push(pets_core::api::legacy::rename_ui::log_text_key"));
    }
}
