//! K9 runtime host: bridges `pets-core` (pet state machine, menu, input, HUD visibility, platform)
//! to VISE `invoke_native` / HUD drawing, the win32 input/window queries and the plugin's tick.
//!
//! Every `pets-core` host trait is implemented on [`K9Host`]; the pet itself lives in the
//! `pets_core::api::legacy::pet` singleton and is mirrored here (`settings` + `menu_pet`) around each call.

use std::ffi::c_void;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::thread::JoinHandle;

use pets_core::api::legacy::config::{self, Config};
use pets_core::api::legacy::hud::{HudState, ToastKind};
use pets_core::api::legacy::hud_vis::{self, HudVis};
use pets_core::api::legacy::input::{self, Input};
use pets_core::api::legacy::menu::{self, MenuState};
use pets_core::api::legacy::natives::{self, NativeRet};
use pets_core::api::legacy::persist::{self, Settings};
use pets_core::api::legacy::pet::{self, Entity, Ped, PromptSpec, SpawnKind, SpawnTick, Vector3, Vehicle};
use pets_core::api::legacy::pet_blip::{self, PetBlip};
use pets_core::api::legacy::platform::{self, Hwnd, Overlay, SpawnShim};
use pets_core::api::legacy::vehicle::{self, VehicleClass};
use pets_core::api::legacy::whistle::WhistleState;

use crate::adapters::{vise_hud::{keycap_circle, keycap_rounded_rect}, vise_whistle::LivePetBlipOps};
use crate::log_line;
use crate::win;

/// VISE core's non-blocking ped spawn (4 args: `model`, `pos.xy`, `pos.z`, `heading` bits;
/// returns `[status, ticket_id]`).
pub(crate) const VISE_CREATE_PED: u64 = 0x5649_5345_5045_4431;
/// Cross-frame poll for a pending `VISE::_CREATE_PED` ticket (1 arg: `ticket_id`; returns u32 handle).
pub(crate) const VISE_CREATE_PED_POLL: u64 = 0x5649_5345_5045_4432;
pub(crate) const SET_ENTITY_VISIBLE: u64 = 0x37B2_7ED0_E86B_4B03;
pub(crate) const GET_CLOSEST_PED: u64 = 0x5880_7E9B_3CC5_4789;
pub(crate) const GET_ENTITY_MODEL: u64 = 0x6DEF_2C9A_2589_560C;
pub(crate) const BLIP_ADD_FOR_COORDS: u64 = 0x0969_2FFD_AAB2_62AC;
pub(crate) const SET_BLIP_COORDS: u64 = 0x1DC2_B631_B009_8B0A;
pub(crate) const REMOVE_BLIP: u64 = 0xB855_5AB5_0D3C_3625;
pub(crate) const BLIP_ADD_MODIFIER: u64 = 0x40E9_21D0_99D2_C9B5;
pub(crate) const BLIP_REMOVE_MODIFIER: u64 = 0xC287_3E90_4FA6_2842;
pub(crate) const GIVE_WEAPON_TO_PED_NAME: &[u8] = b"WEAPON::GIVE_WEAPON_TO_PED";

pub(crate) fn pack_vec3_xy(pos: Vector3) -> u64 {
    pos.x.to_bits() as u64 | ((pos.y.to_bits() as u64) << 32)
}

pub(crate) fn pack_vec3_z(pos: Vector3) -> u64 {
    pos.z.to_bits() as u64
}

/// 16-byte aligned stack cell for game out-pointers.
#[repr(C, align(16))]
pub(crate) struct AlignedCell(pub(crate) u64);

/// 16-byte aligned `Entity` out-parameter for `GET_CLOSEST_PED`.
#[repr(C, align(16))]
pub(crate) struct AlignedEntity(pets_abi::Entity);

/// In-flight `VISE::_CREATE_PED` ticket, owned by `K9Host` (no lock held across frames).
#[derive(Clone, Copy)]
pub(crate) struct PendingSpawn {
    pub(crate) ticket: u64,
    pub(crate) model: u64,
    pub(crate) pos: Vector3,
    pub(crate) at: u64,
}

/// PlayStation-style pseudo VK codes ViceHook forwards from the gamepad (settings.rs `PAD_*`).
pub(crate) const PAD_VK_LO: u32 = 0xC3;
pub(crate) const PAD_VK_HI: u32 = 0xD0;
/// A press captured by `on_keyboard` stays visible to the next poll for this long.
pub(crate) const PULSE_MS: u64 = 80;
/// Autosave interval while the settings are dirty.
pub(crate) const AUTOSAVE_MS: u64 = 30_000;
/// Largest plausible frame-to-frame displacement for the velocity estimate.
pub(crate) const VEL_SANITY: f32 = 150.0;
pub(crate) const VEL_WINDOW_MS: u64 = 500;

pub(crate) const SND_SYNC: u32 = 0x0000;
pub(crate) const SND_NODEFAULT: u32 = 0x0002;
pub(crate) const SND_MEMORY: u32 = 0x0004;

#[derive(Clone, Copy, Default)]
pub(crate) struct VelTrack {
    pub(crate) e: Entity,
    pub(crate) pos: Vector3,
    pub(crate) at: u64,
    pub(crate) vel: Vector3,
}

pub(crate) struct WindowSearch {
    pub(crate) pid: u32,
    pub(crate) best: Hwnd,
}

unsafe extern "system" fn enum_game_window(hwnd: Hwnd, lparam: isize) -> i32 {
    let search = unsafe { &mut *(lparam as *mut WindowSearch) };
    let mut pid = 0u32;
    // SAFETY: `hwnd` is a window handle from EnumWindows and `pid` is a valid out pointer.
    unsafe { win::GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid != search.pid {
        return 1;
    }
    // SAFETY: plain window-handle query.
    if unsafe { win::IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut rc = win::RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: `rc` is a valid RECT out pointer and `hwnd` is a live window handle.
    if unsafe { win::GetClientRect(hwnd, &mut rc) } == 0 {
        return 1;
    }
    if rc.right - rc.left >= platform::K_GAME_WINDOW_MIN_W
        && rc.bottom - rc.top >= platform::K_GAME_WINDOW_MIN_H
    {
        search.best = hwnd;
        return 0;
    }
    1
}

pub(crate) fn find_game_window() -> Hwnd {
    // SAFETY: plain value query.
    let pid = unsafe { win::GetCurrentProcessId() };
    let mut search = WindowSearch { pid, best: std::ptr::null_mut() };
    // SAFETY: the callback runs only inside this call and `search` outlives it; the LPARAM is a
    // pointer to the live `search` local.
    unsafe {
        let _ = win::EnumWindows(
            Some(enum_game_window),
            &mut search as *mut WindowSearch as isize,
        );
    }
    search.best
}

pub(crate) fn tick_count() -> u64 {
    // SAFETY: plain value query.
    unsafe { win::GetTickCount64() }
}

pub(crate) fn async_down(vk: i32) -> bool {
    // SAFETY: GetAsyncKeyState is a plain value query.
    unsafe { (win::GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
}

pub(crate) fn is_pad_vk(key: u32) -> bool {
    (PAD_VK_LO..=PAD_VK_HI).contains(&key)
}

pub(crate) fn is_tracked_vk(vk: i32) -> bool {
    input::KEYS.iter().any(|k| k.vk == vk)
}

pub(crate) fn key_is_down(vk: i32, pad: u32, pulse: &[(i32, u64)], now: u64) -> bool {
    if vk >= 0 && is_pad_vk(vk as u32) {
        let bit = 1u32 << (vk as u32 - PAD_VK_LO);
        return pad & bit != 0 || pulse.iter().any(|&(p, until)| p == vk && now <= until);
    }
    pulse.iter().any(|&(p, until)| p == vk && now <= until) || async_down(vk)
}

pub(crate) fn ptr_of<T>(p: *mut T) -> *const c_void {
    p as *const c_void
}

/// Invokes one native cell sequence through the `natives::Host` bridge (design §6.2 replacements).
pub(crate) fn invoke_native_cells(host: &mut dyn natives::Host, id: u64, cells: &[u64]) {
    host.native_init(id);
    for &c in cells {
        host.native_push64(c);
    }
    let _ = host.native_call();
}

pub(crate) fn map_mode(m: pet::Mode) -> menu::Mode {
    match m {
        pet::Mode::Dismissed => menu::Mode::Dismissed,
        pet::Mode::Following
        | pet::Mode::Bonding
        | pet::Mode::Downed
        | pet::Mode::Dead
        | pet::Mode::Lost
        | pet::Mode::Waiting => menu::Mode::Following,
        pet::Mode::Staying => menu::Mode::Staying,
        pet::Mode::Coming => menu::Mode::Coming,
        pet::Mode::Attacking => menu::Mode::Attacking,
        pet::Mode::Vehicle => menu::Mode::Vehicle,
        pet::Mode::Spawning => menu::Mode::Spawning,
        pet::Mode::Carried => menu::Mode::Carried,
        pet::Mode::EnteringVehicle => menu::Mode::EnteringVehicle,
        pet::Mode::Roaming => menu::Mode::Roaming,
    }
}

pub(crate) fn play_wav_sync(wav: &[u8]) {
    // SAFETY: `wav` is a complete PCM WAV owned by this thread for the duration of the
    // synchronous PlaySoundW call; the pointer type is winmm's `LPCWSTR` carrying the WAV bytes.
    let _ = unsafe {
        win::PlaySoundW(
            wav.as_ptr() as *const u16,
            std::ptr::null_mut(),
            SND_MEMORY | SND_SYNC | SND_NODEFAULT,
        )
    };
}

pub struct K9Host {
    pub(crate) plugins_dir: PathBuf,
    pub(crate) settings: Settings,
    pub(crate) menu_pet: menu::PetState,
    pub(crate) config: Config,
    pub(crate) overlay: Overlay,
    pub(crate) spawn: SpawnShim,
    pub(crate) input: Input,
    pub(crate) keys: Input,
    pub(crate) menu: MenuState,
    pub(crate) hud_vis: HudVis,
    pub(crate) whistle: WhistleState,
    pub(crate) whistle_thread: Option<JoinHandle<()>>,
    pub(crate) prompt: Option<PromptSpec>,
    pub(crate) pet_blip: PetBlip,
    pub(crate) pet_blip_ops: LivePetBlipOps,
    pub(crate) spawn_ticket: Option<PendingSpawn>,
    pub(crate) weapon_hash: u64,
    pub(crate) nat_id: u64,
    pub(crate) nat_buf: Vec<u64>,
    pub(crate) pad: u32,
    pub(crate) pulse: Vec<(i32, u64)>,
    pub(crate) boot_pending: bool,
    pub(crate) enabled: bool,
    pub(crate) last_save: u64,
    pub(crate) vel: VelTrack,
}

impl K9Host {
    pub fn new(plugins_dir: &Path, zh: bool) -> Self {
        platform::log_init(plugins_dir);
        pet::pet_set_data_dir(Some(plugins_dir.to_path_buf()));
        let cfg = config::config_load(plugins_dir);
        let mut s = persist::settings_load(plugins_dir);
        if s.lang != "zh" && s.lang != "en" {
            s.lang = if zh { "zh" } else { "en" }.to_string();
        }
        let mut host = Self {
            plugins_dir: plugins_dir.to_path_buf(),
            settings: s.clone(),
            menu_pet: menu::PetState::default(),
            config: cfg.clone(),
            overlay: Overlay::default(),
            spawn: SpawnShim::new(),
            input: Input::new(),
            keys: Input::new(),
            menu: MenuState::new(),
            hud_vis: HudVis::new(),
            whistle: WhistleState::new(),
            whistle_thread: None,
            prompt: None,
            pet_blip: PetBlip::default(),
            pet_blip_ops: LivePetBlipOps::default(),
            spawn_ticket: None,
            weapon_hash: 0,
            nat_id: 0,
            nat_buf: Vec::new(),
            pad: 0,
            pulse: Vec::new(),
            boot_pending: false,
            enabled: false,
            last_save: 0,
            vel: VelTrack::default(),
        };
        platform::overlay_start(&mut host.overlay);
        pet::pet_init(&mut host, pet::PetState::default(), s);
        pet::pet_apply_config(&mut host, &cfg);
        pet::pet_save_now();
        {
            let mut inp = mem::take(&mut host.input);
            input::input_start(&mut inp, &mut host);
            host.input = inp;
        }
        host.sync_from_pet();
        log_line(&format!(
            "companion: K9 ready (lang={} breed={} species={})",
            host.settings.lang, host.settings.breed_id, host.settings.species
        ));
        host
    }

    // --- F9 companion subpage ---

    /// Snapshot of the live K9 config (mirrors `companion-pets.ini`).
    pub fn pet_look_step_panel(&mut self, dir: i32) {
        self.sync_to_pet();
        pet::pet_look_step(dir);
        self.sync_from_pet();
    }

    pub fn pet_look_label(&self) -> String {
        pet::pet_look_label()
    }

    pub fn pet_look_position(&self) -> (i32, i32) {
        pet::pet_look_position()
    }

    pub fn config_snapshot(&self) -> Config {
        self.config.clone()
    }

    /// Writes one `Key=value` into `companion-pets.ini`, reloads it and applies it to the running
    /// pet, so the F9 companion subpage takes effect immediately.
    pub fn apply_config_key(&mut self, key: &str, value: &str) -> bool {
        if self.plugins_dir.as_os_str().is_empty() {
            return false;
        }
        let ok = config::config_write_key(&self.plugins_dir, key, value);
        if ok {
            let cfg = config::config_load(&self.plugins_dir);
            self.config = cfg.clone();
            pet::pet_apply_config(self, &cfg);
            self.sync_from_pet();
        }
        log_line(&format!("panel: companion config {key}={value} -> {ok}"));
        ok
    }

    // --- mirror sync (menu edits `self.settings`; the pet holds the authoritative copy) ---

    pub(crate) fn sync_to_pet(&mut self) {
        let s = self.settings.clone();
        let breed_idx = self.menu_pet.breed_idx;
        let name_idx = self.menu_pet.name_idx;
        pet::pet_with(|p| {
            p.settings = s;
            p.st.breed_idx = breed_idx;
            p.st.name_idx = name_idx;
        });
    }

    pub(crate) fn sync_from_pet(&mut self) {
        self.settings = pet::pet_settings();
        let st = pet::pet_state();
        self.menu_pet = menu::PetState {
            breed_idx: st.breed_idx,
            name_idx: st.name_idx,
            mode: map_mode(st.mode),
        };
    }

    // --- input helpers ---

    pub(crate) fn poll_main_input(&mut self) {
        let now = tick_count();
        let fg = platform::overlay_game_foreground(self);
        let pad = self.pad;
        let pulse = self.pulse.clone();
        self.input.poll(now, fg, &mut |vk| key_is_down(vk, pad, &pulse, now));
    }

    pub(crate) fn poll_aux_keys(&mut self) {
        let now = tick_count();
        let fg = platform::overlay_game_foreground(self);
        let pad = self.pad;
        let pulse = self.pulse.clone();
        self.keys.poll(now, fg, &mut |vk| key_is_down(vk, pad, &pulse, now));
    }

    // --- raw native bridge (`natives::Host` out-pointer hooks) ---

    pub(crate) fn raw_native(&self, id: u64, args: &[u64]) -> pets_native::NativeResult {
        crate::vise_native(id, args)
    }

    pub(crate) fn velocity_of(&mut self, e: Entity) -> Vector3 {
        let now = tick_count();
        let pos = natives::coords(self, e);
        let t = &mut self.vel;
        let same = t.e.valid() && t.e.a == e.a && t.e.b == e.b;
        let vel = if same && now > t.at && now - t.at <= VEL_WINDOW_MS {
            let dt = (now - t.at) as f32 / 1000.0;
            let v = Vector3::make(
                (pos.x - t.pos.x) / dt,
                (pos.y - t.pos.y) / dt,
                (pos.z - t.pos.z) / dt,
            );
            if v.x.abs() > VEL_SANITY || v.y.abs() > VEL_SANITY || v.z.abs() > VEL_SANITY {
                Vector3::default()
            } else {
                v
            }
        } else if same && now == t.at {
            t.vel
        } else {
            Vector3::default()
        };
        t.e = e;
        t.pos = pos;
        t.at = now;
        t.vel = vel;
        vel
    }

    pub(crate) fn class_of_vehicle(&mut self, veh: Vehicle) -> Option<VehicleClass> {
        if !veh.valid() {
            return None;
        }
        let model = natives::get_entity_model(self, veh);
        if let Some(m) = vehicle::model_lookup(model) {
            return Some(m.class);
        }
        let boat = natives::is_boat(self, veh);
        let h_pr = natives::joaat("seat_pside_r");
        let h_dr = natives::joaat("seat_dside_r");
        let h_pf = natives::joaat("seat_pside_f");
        let h_df = natives::joaat("seat_dside_f");
        let h_lr = natives::joaat("wheel_lr");
        let h_rr = natives::joaat("wheel_rr");
        let has_rear = natives::entity_bone_index_by_name(self, veh, h_pr) >= 0
            || natives::entity_bone_index_by_name(self, veh, h_dr) >= 0;
        let has_front = natives::entity_bone_index_by_name(self, veh, h_pf) >= 0
            || natives::entity_bone_index_by_name(self, veh, h_df) >= 0;
        let has_rear_wheels = natives::entity_bone_index_by_name(self, veh, h_lr) >= 0
            || natives::entity_bone_index_by_name(self, veh, h_rr) >= 0;
        let mut class = vehicle::classify_by_bones(boat, has_rear || has_front, has_rear_wheels);
        if class == VehicleClass::Other && !boat {
            if has_rear {
                class = VehicleClass::Sedan;
            } else if has_front {
                class = VehicleClass::Motorcycle;
            }
        }
        Some(class)
    }

    // --- lifecycle / per-frame ---

    pub fn menu_is_open(&self) -> bool {
        menu::menu_open(&self.menu)
    }

    pub fn on_enabled_change(&mut self, on: bool) {
        self.enabled = on;
        if on {
            self.boot_pending = true;
            self.poll_main_input();
            self.input.discard();
            self.poll_aux_keys();
            self.keys.discard();
            return;
        }
        if self.menu.open {
            let mut m = mem::take(&mut self.menu);
            menu::menu_toggle(&mut m, self);
            self.menu = m;
        }
        platform::overlay_show_menu(&mut self.overlay, false);
        platform::overlay_set_hud_enabled(&mut self.overlay, false);
        platform::overlay_set_hud_state(&mut self.overlay, &HudState::new());
        platform::overlay_set_visibility(&mut self.overlay, 2);
        self.overlay.menu_lines.clear();
        self.overlay.menu_cursor = 0;
        self.prompt = None;
        self.input.discard();
        self.keys.discard();
        self.clear_pet_blip();
    }

    pub fn tick(&mut self, ui_open: bool, _zh: bool, _dt: f32) {
        if !self.enabled {
            // §2.4: `enabled = 0` only stops spawn / interaction / ztick; it must never summon,
            // dismiss/release or overwrite any roster, individual field or key binding.
            self.clear_pet_blip();
            pet::pet_tick_kill_switch(self);
            return;
        }
        if ui_open {
            self.poll_main_input();
            self.input.discard();
            self.tick_pet_blip();
            return;
        }
        if self.boot_pending {
            self.boot_pending = false;
            let st = pet::pet_state();
            if st.mode == pet::Mode::Dismissed && !pet::pet_ops_locked() {
                self.sync_to_pet();
                pet::pet_boot_summon(self);
                self.sync_from_pet();
            }
        }
        self.sync_from_pet();
        {
            let mut inp = mem::take(&mut self.input);
            input::input_tick(&mut inp, self);
            self.input = inp;
        }
        self.sync_to_pet();
        pet::pet_tick(self);
        self.sync_from_pet();
        self.tick_pet_blip();
        {
            let mut m = mem::take(&mut self.menu);
            menu::menu_draw(&mut m, self);
            self.menu = m;
        }
        {
            let mut v = mem::take(&mut self.hud_vis);
            hud_vis::hud_visibility_tick(&mut v, self);
            self.hud_vis = v;
        }
        let now = tick_count();
        if self.last_save == 0 {
            self.last_save = now;
        }
        if pet::pet_dirty() || now.saturating_sub(self.last_save) > AUTOSAVE_MS {
            self.sync_to_pet();
            pet::pet_save_now();
            pet::pet_set_dirty(false);
            self.sync_from_pet();
            self.last_save = now;
        }
    }

    pub fn on_event(&mut self, key: u32, was_down: bool, is_up: bool) {
        let now = tick_count();
        self.pulse.retain(|&(_, until)| until >= now);
        if is_pad_vk(key) {
            let bit = 1u32 << (key - PAD_VK_LO);
            if is_up {
                self.pad &= !bit;
            } else {
                self.pad |= bit;
                if !was_down {
                    self.pulse.push((key as i32, now + PULSE_MS));
                }
            }
            return;
        }
        if is_tracked_vk(key as i32) && !was_down && !is_up {
            self.pulse.push((key as i32, now + PULSE_MS));
        }
    }

    pub fn draw(&mut self, w: f32, h: f32) {
        let mut ov = mem::take(&mut self.overlay);
        platform::overlay_paint(&mut ov, self, w, h);
        self.overlay = ov;
        if !self.hud_vis.hidden {
            self.paint_prompt(w, h);
        }
    }

    pub(crate) fn paint_prompt(&mut self, w: f32, h: f32) {
        let Some(p) = self.prompt.clone() else { return };
        if p.text.is_empty() || w < 2.0 || h < 2.0 {
            return;
        }
        const KEY_TOKEN: &str = "E / X";
        let u = h / 1440.0;
        let size = 22.0 * u;
        let pad = 20.0 * u;
        let bar_h = if p.progress_0_1000 > 0 { 8.0 * u } else { 0.0 };
        let gap = if bar_h > 0.0 { 8.0 * u } else { 0.0 };
        let body_h = size + pad * 2.0;
        let cap_h = size * 1.25;
        let cap_w = cap_h * 1.15;
        let cap_gap = 7.0 * u;
        let parts = p.text.split_once(KEY_TOKEN);
        let content_w = match parts {
            Some((pre, post)) => {
                let pre = pre.trim_end();
                let post = post.trim_start();
                let mut total = 0.0;
                if !pre.is_empty() {
                    total += platform::text_estimate(pre, size) + cap_gap;
                }
                total += cap_w + cap_gap + platform::text_estimate("/", size) + cap_gap + cap_h;
                if !post.is_empty() {
                    total += cap_gap + platform::text_estimate(post, size);
                }
                total
            }
            None => platform::text_estimate(&p.text, size),
        };
        let pw = (content_w + pad * 2.0).min(w - 16.0);
        let ph = body_h + gap + bar_h;
        let px = (w - pw) * 0.5;
        let py = (h * 0.80 - ph).max(0.0);
        let bg = platform::rgba(platform::theme::K_TOAST_BG, 0.88);
        <Self as platform::Host>::draw_rect(self, px / w, py / h, pw / w, body_h / h, bg);
        let accent = platform::rgba(platform::theme::K_CYAN, 0.95);
        <Self as platform::Host>::draw_rect(self, px / w, py / h, 3.0 * u / w, body_h / h, accent);
        let fg = platform::rgba(platform::theme::K_TEXT, 1.0);
        let ty = (py + pad) / h;
        match parts {
            None => {
                <Self as platform::Host>::draw_text_font(
                    self,
                    &p.text,
                    (px + pw * 0.5) / w,
                    ty,
                    size / h,
                    fg,
                    1,
                    0,
                );
            }
            Some((pre, post)) => {
                let pre = pre.trim_end();
                let post = post.trim_start();
                let mut x = px + (pw - content_w).max(0.0) * 0.5;
                let cy = py + (body_h - cap_h) * 0.5;
                if !pre.is_empty() {
                    <Self as platform::Host>::draw_text_font(
                        self,
                        pre,
                        x / w,
                        ty,
                        size / h,
                        fg,
                        0,
                        0,
                    );
                    x += platform::text_estimate(pre, size) + cap_gap;
                }
                self.paint_keycap(x, cy, cap_w, cap_h, "E", true, size, w, h);
                x += cap_w + cap_gap;
                let slash_w = platform::text_estimate("/", size);
                <Self as platform::Host>::draw_text_font(
                    self,
                    "/",
                    (x + slash_w * 0.5) / w,
                    ty,
                    size / h,
                    fg,
                    1,
                    0,
                );
                x += slash_w + cap_gap;
                self.paint_keycap(x, cy, cap_h, cap_h, "X", false, size, w, h);
                x += cap_h;
                if !post.is_empty() {
                    x += cap_gap;
                    <Self as platform::Host>::draw_text_font(
                        self,
                        post,
                        x / w,
                        ty,
                        size / h,
                        fg,
                        0,
                        0,
                    );
                }
            }
        }
        if bar_h > 0.0 {
            let track = platform::rgba(platform::theme::K_TRACK, 0.95);
            let fill = platform::rgba(platform::theme::K_CYAN, 0.95);
            let bx = px + pad;
            let bw = (pw - pad * 2.0).max(1.0);
            let by = py + body_h + gap;
            <Self as platform::Host>::draw_rect(self, bx / w, by / h, bw / w, bar_h / h, track);
            let frac = (p.progress_0_1000 as f32 / 1000.0).clamp(0.0, 1.0);
            if frac > 0.0 {
                <Self as platform::Host>::draw_rect(
                    self,
                    bx / w,
                    by / h,
                    bw * frac / w,
                    bar_h / h,
                    fill,
                );
            }
        }
    }

    /// One keycap glyph for the hold prompt: a keyboard key (rounded square, light cap) or a
    /// gamepad face button (round, cyan), with the character centred in dark ink.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_keycap(
        &mut self,
        x: f32,
        y: f32,
        cw: f32,
        ch: f32,
        label: &str,
        keyboard: bool,
        text_size: f32,
        w: f32,
        h: f32,
    ) {
        let ink = platform::rgba(platform::theme::K_TOAST_BG, 1.0);
        let key_bg = platform::rgba(0xE8EDF7, 1.0);
        let pad_bg = platform::rgba(platform::theme::K_CYAN, 1.0);
        let border = platform::rgba(platform::theme::K_TEXT, 0.55);
        let (outer, inner) = if keyboard {
            let r = ch * 0.22;
            (
                keycap_rounded_rect(x - 1.5, y - 1.5, cw + 3.0, ch + 3.0, r + 1.5),
                keycap_rounded_rect(x, y, cw, ch, r),
            )
        } else {
            let cx = x + cw * 0.5;
            let cy = y + ch * 0.5;
            let r = ch * 0.5;
            (keycap_circle(cx, cy, r + 1.5, 28), keycap_circle(cx, cy, r, 28))
        };
        let norm = |pts: &[f32]| -> Vec<f32> {
            pts.chunks_exact(2).flat_map(|p| [p[0] / w, p[1] / h]).collect()
        };
        <Self as platform::Host>::draw_poly(self, &norm(&outer), border);
        let fill = if keyboard { key_bg } else { pad_bg };
        <Self as platform::Host>::draw_poly(self, &norm(&inner), fill);
        let top = y + (ch - text_size * 0.92) * 0.5;
        <Self as platform::Host>::draw_text_font(
            self,
            label,
            (x + cw * 0.5) / w,
            top / h,
            (text_size * 0.88) / h,
            ink,
            1,
            1,
        );
    }

    /// Where the pet marker should be this tick: the companion's coordinates while it is out, or
    /// `None` when it is stowed, dismissed, gone or the map blip switch is off.
    pub(crate) fn pet_blip_target(&mut self) -> Option<Vector3> {
        let st = pet::pet_state();
        let s = pet::pet_settings();
        if !pet_blip::should_show(st.mode, st.ped.valid(), s.blip) {
            return None;
        }
        if !natives::does_exist(self, st.ped) {
            return None;
        }
        let pos = natives::coords(self, st.ped);
        if pet_blip::pos_valid(pos) {
            Some(pos)
        } else {
            None
        }
    }

    /// Follows the pet with the orange map marker (`MAP::BLIP_ADD_FOR_COORDS` /
    /// `MAP::SET_BLIP_COORDS` / `MAP::REMOVE_BLIP`), or removes it when the pet is not out.
    pub(crate) fn tick_pet_blip(&mut self) {
        let target = self.pet_blip_target();
        let now = tick_count();
        self.pet_blip.update(&mut self.pet_blip_ops, now, target);
    }

    pub(crate) fn clear_pet_blip(&mut self) {
        self.pet_blip.clear(&mut self.pet_blip_ops);
    }

    /// One poll step for an in-flight `VISE::_CREATE_PED` ticket. Always tries the 16-byte
    /// aligned `GET_CLOSEST_PED` on every frame, even when `_CREATE_PED_POLL` returns 0, matching
    /// `VISE/compat/vicehook/src/vicehook_dll.cpp` `spawnPed`: VISE's production
    /// `ped_spawn_poll_native` reads `ped_spawn_poll_handle`, but `ped_spawn_resolve_ticket` has
    /// no production caller, so the poll handle stays 0 and must be an optional filter only.
    /// Returns `Done` with the full `Entity{a,b}` once the candidate matches, or `Pending`.
    pub(crate) fn poll_spawn_ticket(&mut self, t: PendingSpawn) -> SpawnTick {
        let r = crate::vise_native(VISE_CREATE_PED_POLL, &[t.ticket]);
        let handle = r.u32(0);
        let mut out = AlignedEntity(pets_abi::Entity::default());
        let args = [
            pack_vec3_xy(t.pos),
            pack_vec3_z(t.pos),
            (10.0f32).to_bits() as u64,
            1u64,
            1u64,
            (&mut out.0 as *mut pets_abi::Entity) as usize as u64,
            0u64,
            0u64,
            u64::MAX,
            0u64,
        ];
        // SAFETY: `args[5]` points to `out`, a 16-byte aligned writable Entity that outlives
        // this synchronous native call; all other args are plain values.
        let (st, found) = crate::vise_native_status(GET_CLOSEST_PED, &args);
        let handle_match = (out.0.a & 0xFFFF_FFFF) == handle as u64
            || (out.0.a >> 32) == handle as u64
            || (out.0.b & 0xFFFF_FFFF) == handle as u64;
        let ped = Entity::new(out.0.a, out.0.b);
        let found_valid = st == pets_abi::VISE_OK && found.bool(0) && ped.valid();
        let model_ok = found_valid
            && crate::vise_native(GET_ENTITY_MODEL, &[ped.a, ped.b]).u64(0) == t.model;
        if spawn_match(handle, handle_match, found_valid, model_ok) {
            // Reveal the spawned ped using its complete 16-byte handle (`[a, b, 1]`).
            let _ = crate::vise_native_bool(SET_ENTITY_VISIBLE, &[ped.a, ped.b, 1]);
            self.spawn_ticket = None;
            platform::spawn_cancel(&mut self.spawn);
            log_line(&format!(
                "spawn: VISE::_CREATE_PED_POLL ticket={} ok a={:016X} b={:016X} model=0x{:016X} handle={}",
                t.ticket, ped.a, ped.b, t.model, handle
            ));
            return SpawnTick::Done(ped);
        }
        SpawnTick::Pending
    }

    /// Native-free cleanup for `vise_plugin_shutdown`. VISE `invoke_native` is only valid on the
    /// script tick thread (natives-abi-1.1.md §5.1/5.5), so this path resets `pet_blip` locally
    /// without `REMOVE_BLIP` and skips `menu::menu_toggle` (which polls input/overlay).
    pub fn shutdown_local(&mut self) {
        self.shutdown_impl(false);
    }

    /// TICK-thread cleanup; allowed to call `REMOVE_BLIP` and menu polling.
    pub fn shutdown(&mut self) {
        self.shutdown_impl(true);
    }

    pub(crate) fn shutdown_impl(&mut self, native_cleanup: bool) {
        // Cancel any ongoing SND_SYNC whistle playback before joining the whistle thread.
        // SAFETY: NULL sound / NULL module with flags=0 stops the current PlaySoundW playback.
        unsafe { let _ = win::PlaySoundW(std::ptr::null(), std::ptr::null_mut(), 0); }
        if let Some(t) = self.whistle_thread.take() {
            let _ = t.join();
        }
        self.sync_to_pet();
        pet::pet_save_now();
        self.sync_from_pet();
        if native_cleanup && self.menu.open {
            let mut m = mem::take(&mut self.menu);
            menu::menu_toggle(&mut m, self);
            self.menu = m;
        } else {
            self.menu.open = false;
        }
        if native_cleanup {
            self.clear_pet_blip();
        } else {
            self.pet_blip.reset_local();
            self.pet_blip_ops.last_colour = 0;
        }
        platform::overlay_show_menu(&mut self.overlay, false);
        input::input_stop(&mut self.input);
        platform::overlay_stop(&mut self.overlay);
        self.prompt = None;
        self.spawn_ticket = None;
    }
}

/// Whether a `GET_CLOSEST_PED` candidate is the requested pet. `handle` comes from
/// `VISE::_CREATE_PED_POLL` and is only an optional filter: when it is 0 (poll unavailable /
/// unresolved) acceptance relies solely on the game returning a valid ped of the same model,
/// as in ViceHook's `spawnPed` fallback loop.
pub(crate) fn spawn_match(handle: u32, handle_match: bool, found_valid: bool, model_ok: bool) -> bool {
    found_valid && model_ok && (handle == 0 || handle_match)
}

#[cfg(test)]
mod tests {
    use super::spawn_match;

    #[test]
    fn spawn_match_accepts_model_match_when_poll_handle_is_zero() {
        assert!(spawn_match(0, false, true, true));
        assert!(!spawn_match(0, false, false, true));
        assert!(!spawn_match(0, false, true, false));
    }

    #[test]
    fn spawn_match_requires_handle_match_when_poll_handle_is_nonzero() {
        assert!(spawn_match(0x1234, true, true, true));
        assert!(!spawn_match(0x1234, false, true, true));
        assert!(!spawn_match(0x1234, true, false, true));
        assert!(!spawn_match(0x1234, true, true, false));
    }
}

// ---------------------------------------------------------------------------
// Pet looks (`platform::LookHost`): upstream `spawn.cpp` `wear_look`/`look_tick` — the outfit
// request runs as a script task (`REQUEST_OUTFIT_FROM_PED` + the `kOutfitTask` token), is
// pinned with the engine's strong-handle helper, polled through the TLS block's handle table,
// then put on with `APPLY_INVENTORY_ITEM_TO_PED` and released.
// ---------------------------------------------------------------------------

/// PE identity of the build the hardcoded pin/unpin RVAs belong to (`game_scarlett_master.exe`
/// 1.0.2.1: TimeDateStamp `0x6AF783D4`, SizeOfImage `0x0B06D000`).
const LOOK_PE_TIMESTAMP: u32 = 0x6AF7_83D4;
const LOOK_PE_IMAGE_SIZE: u32 = 0x0B06_D000;
/// Engine `pin_task(holder, object)` / `unpin_task(holder, null)` RVAs in that image
/// (`vice-living/kerosene/src/spawn.cpp`, `archive-morph/morph.cpp`).
const LOOK_RVA_PIN: u64 = 0x0381_A110;
const LOOK_RVA_UNPIN: u64 = 0x0205_D410;
/// The fixed prologues those helpers start with (the `companion-pets-k9` `patterns.cpp` bytes
/// without their wildcard tail): checked at the RVAs before trusting them.
const LOOK_PIN_PREFIX: &str = "41 57 41 56 41 54 56 57 53 48 83 EC 38 48 89 D7 8B 05";
const LOOK_UNPIN_PREFIX: &str = "41 57 41 56 41 54 56 57 53 48 83 EC 28 83 39 00 48 89 CE";
/// The full patterns, scanned in the executable sections for any other build.
const LOOK_PIN_PATTERN: &str =
    "41 57 41 56 41 54 56 57 53 48 83 EC 38 48 89 D7 8B 05 ? ? ? ?";
const LOOK_UNPIN_PATTERN: &str =
    "41 57 41 56 41 54 56 57 53 48 83 EC 28 83 39 00 48 89 CE";
/// Largest section read for the pattern scan.
const LOOK_SCAN_MAX: usize = 64 * 1024 * 1024;

struct LookSection {
    addr: u64,
    size: u32,
}

struct LookPe {
    timestamp: u32,
    image_size: u32,
    machine: u16,
    magic: u16,
    exec_sections: Vec<LookSection>,
}

fn read_look_pe(base: u64) -> Result<LookPe, String> {
    let dos = pets_native::read_raw_bytes(base, 0x40)
        .ok_or_else(|| "DOS header unreadable".to_string())?;
    if &dos[0..2] != b"MZ" {
        return Err("no MZ signature".to_string());
    }
    let e_lfanew = u32::from_le_bytes([dos[0x3C], dos[0x3D], dos[0x3E], dos[0x3F]]) as u64;
    if !(0x40..=0x1000_0000).contains(&e_lfanew) {
        return Err(format!("e_lfanew 0x{e_lfanew:X}"));
    }
    let coff = pets_native::read_raw_bytes(base + e_lfanew, 24)
        .ok_or_else(|| "PE header unreadable".to_string())?;
    if &coff[0..4] != b"PE\0\0" {
        return Err("no PE signature".to_string());
    }
    let machine = u16::from_le_bytes([coff[4], coff[5]]);
    let num_sections = u16::from_le_bytes([coff[6], coff[7]]) as u64;
    let timestamp = u32::from_le_bytes([coff[8], coff[9], coff[10], coff[11]]);
    let size_opt = u16::from_le_bytes([coff[20], coff[21]]) as u64;
    if size_opt < 0x40 {
        return Err(format!("optional header size 0x{size_opt:X}"));
    }
    let opt = pets_native::read_raw_bytes(base + e_lfanew + 24, 0x40)
        .ok_or_else(|| "optional header unreadable".to_string())?;
    let magic = u16::from_le_bytes([opt[0], opt[1]]);
    let image_size = u32::from_le_bytes([opt[0x38], opt[0x39], opt[0x3A], opt[0x3B]]);
    let mut exec_sections = Vec::new();
    if magic == 0x020B && image_size >= 0x1000 {
        let count = num_sections.min(96);
        let sec_at = base + e_lfanew + 24 + size_opt;
        let raw = pets_native::read_raw_bytes(sec_at, (count * 40) as usize).unwrap_or_default();
        for i in 0..(raw.len() as u64 / 40) {
            let s = &raw[(i * 40) as usize..(i * 40 + 40) as usize];
            let vsize = u32::from_le_bytes([s[8], s[9], s[10], s[11]]);
            let va = u32::from_le_bytes([s[12], s[13], s[14], s[15]]);
            let chars = u32::from_le_bytes([s[36], s[37], s[38], s[39]]);
            if chars & 0x2000_0000 == 0 || vsize == 0 {
                continue;
            }
            if va.checked_add(vsize).map_or(true, |end| end > image_size) {
                continue;
            }
            exec_sections.push(LookSection { addr: base + va as u64, size: vsize });
        }
    }
    Ok(LookPe { timestamp, image_size, machine, magic, exec_sections })
}

struct LookRoute {
    base: u64,
    image_size: u64,
    pin: u64,
    unpin: u64,
    exec_sections: Vec<LookSection>,
}

impl LookRoute {
    fn in_image(&self, addr: u64) -> bool {
        addr >= self.base && addr - self.base < self.image_size
    }

    fn is_exec(&self, addr: u64) -> bool {
        self.exec_sections
            .iter()
            .any(|s| addr >= s.addr && addr - s.addr < s.size as u64)
    }
}

fn look_game_base() -> u64 {
    crate::game_base()
}

fn look_pattern_at(pattern: &str, addr: u64) -> bool {
    let Ok(pat) = pets_native::Pattern::parse(pattern) else {
        return false;
    };
    match pets_native::read_raw_bytes(addr, pat.len()) {
        Some(bytes) => pat.matches_at(&bytes, 0),
        None => false,
    }
}

fn scan_look_engine_patterns(pe: &LookPe) -> Result<(u64, u64), String> {
    let pin_pat = pets_native::Pattern::parse(LOOK_PIN_PATTERN).map_err(|e| e.to_string())?;
    let unpin_pat =
        pets_native::Pattern::parse(LOOK_UNPIN_PATTERN).map_err(|e| e.to_string())?;
    let mut pins: Vec<u64> = Vec::new();
    let mut unpins: Vec<u64> = Vec::new();
    for s in &pe.exec_sections {
        let len = (s.size as usize).min(LOOK_SCAN_MAX);
        if len < pin_pat.len() {
            continue;
        }
        let mut buf = vec![0u8; len];
        if pets_native::read_memory(s.addr, &mut buf).is_err() {
            continue;
        }
        for off in pin_pat.find_all(&buf, 16) {
            if pins.len() < 16 {
                pins.push(s.addr + off as u64);
            }
        }
        for off in unpin_pat.find_all(&buf, 16) {
            if unpins.len() < 16 {
                unpins.push(s.addr + off as u64);
            }
        }
    }
    if pins.len() == 1 && unpins.len() == 1 {
        Ok((pins[0], unpins[0]))
    } else {
        Err(format!(
            "pattern scan: {} pin matches, {} unpin matches (need 1 each)",
            pins.len(),
            unpins.len()
        ))
    }
}

fn resolve_look_route() -> Option<LookRoute> {
    let base = look_game_base();
    if base == 0 {
        log_line("k9: look: outfit task route unavailable: ViceHook getGameBase() missing");
        return None;
    }
    let pe = match read_look_pe(base) {
        Ok(pe) => pe,
        Err(why) => {
            log_line(&format!(
                "k9: look: outfit task route unavailable: PE at 0x{base:X}: {why}"
            ));
            return None;
        }
    };
    if pe.machine == 0x8664
        && pe.magic == 0x020B
        && pe.timestamp == LOOK_PE_TIMESTAMP
        && pe.image_size == LOOK_PE_IMAGE_SIZE
        && look_pattern_at(LOOK_PIN_PREFIX, base + LOOK_RVA_PIN)
        && look_pattern_at(LOOK_UNPIN_PREFIX, base + LOOK_RVA_UNPIN)
    {
        let pin = base + LOOK_RVA_PIN;
        let unpin = base + LOOK_RVA_UNPIN;
        log_line(&format!(
            "k9: look: outfit task route: base=0x{base:X} timestamp=0x{:08X} size=0x{:X} pin=0x{pin:X} unpin=0x{unpin:X} (rva)",
            pe.timestamp, pe.image_size
        ));
        return Some(LookRoute {
            base,
            image_size: pe.image_size as u64,
            pin,
            unpin,
            exec_sections: pe.exec_sections,
        });
    }
    match scan_look_engine_patterns(&pe) {
        Ok((pin, unpin)) => {
            log_line(&format!(
                "k9: look: outfit task route: base=0x{base:X} timestamp=0x{:08X} size=0x{:X} pin=0x{pin:X} unpin=0x{unpin:X} (pattern)",
                pe.timestamp, pe.image_size
            ));
            Some(LookRoute {
                base,
                image_size: pe.image_size as u64,
                pin,
                unpin,
                exec_sections: pe.exec_sections,
            })
        }
        Err(why) => {
            log_line(&format!(
                "k9: look: outfit task route unavailable: build 0x{:08X} size 0x{:X} is not the 1.0.2.1 image; {why}",
                pe.timestamp, pe.image_size
            ));
            None
        }
    }
}

fn look_route() -> Option<&'static LookRoute> {
    static ROUTE: OnceLock<Option<LookRoute>> = OnceLock::new();
    ROUTE.get_or_init(resolve_look_route).as_ref()
}

/// The script TLS slot found on this process (`spawn.cpp` `g_tls_slot`).
static LOOK_TLS_SLOT: OnceLock<i32> = OnceLock::new();

/// The calling thread's TEB `ThreadLocalStoragePointer` (`gs:[0x58]`).
#[cfg(all(windows, target_arch = "x86_64"))]
fn look_tls_array() -> u64 {
    let tls: u64;
    // SAFETY: reads the current thread's TEB TLS pointer array slot; no writes, no stack use.
    unsafe {
        core::arch::asm!(
            "mov {}, gs:[0x58]",
            out(reg) tls,
            options(nostack, preserves_flags, readonly)
        );
    }
    tls
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn look_tls_array() -> u64 {
    0
}

/// The game TLS block for `slot` on the current thread (fibers can move between OS threads at
/// a wait, so the array is read each time).
fn look_tls_block(tls_array: u64, slot: i32) -> u64 {
    if tls_array < 0x10000 || !(0..128).contains(&slot) {
        return 0;
    }
    pets_native::read_raw_u64(tls_array + slot as u64 * 8).unwrap_or(0)
}

/// `spawn.cpp` `program_via(slot)` plus the stricter pre-call checks from
/// `archive-morph/morph.cpp` (`script_program_getter`): the script context's vtable and its slot
/// 4 getter lie in the game image (the getter in an executable section) and the frame table at
/// `ctx + 0x40` is a sane, readable span. `strict = false` drops only the frame-table check and
/// is tried when no slot passes the strict probe.
fn look_program_via(route: &LookRoute, tls_array: u64, slot: i32, strict: bool) -> u64 {
    let blk = look_tls_block(tls_array, slot);
    if blk < 0x10000 {
        return 0;
    }
    let Some(ctx) = pets_native::read_raw_u64(blk + 0x1478) else {
        return 0;
    };
    if ctx < 0x10000 {
        return 0;
    }
    let Some(vtbl) = pets_native::read_raw_u64(ctx) else {
        return 0;
    };
    if !route.in_image(vtbl) || !route.in_image(vtbl + 0x20) {
        return 0;
    }
    let Some(getter) = pets_native::read_raw_u64(vtbl + 0x20) else {
        return 0;
    };
    if !route.is_exec(getter) {
        return 0;
    }
    if strict {
        let (Some(f0), Some(f1)) = (
            pets_native::read_raw_u64(ctx + 0x40),
            pets_native::read_raw_u64(ctx + 0x48),
        ) else {
            return 0;
        };
        if f0 % 8 != 0 || f1 < f0 {
            return 0;
        }
        let span = f1 - f0;
        if span > 64 * 0x1000 || span % 0x38 != 0 {
            return 0;
        }
        let mut frames = vec![0u8; (span + 0x38) as usize];
        if pets_native::read_memory(f0, &mut frames).is_err() {
            return 0;
        }
    }
    // SAFETY: `getter` lies in an executable section of the game image and was read from the
    // in-image script context vtable at +0x20; the call is the `uint64_t (*)(ctx)` program
    // accessor upstream `program_via` calls on the script fiber (stable Rust has no SEH, hence
    // the checks above).
    let prog = unsafe {
        let f: unsafe extern "system" fn(u64) -> u64 = mem::transmute(getter);
        f(ctx)
    };
    if prog < 0x10000 {
        return 0;
    }
    let Some(count) = pets_native::read_raw_u32(prog + 0x144) else {
        return 0;
    };
    let Some(tab) = pets_native::read_raw_u64(prog + 0x148) else {
        return 0;
    };
    if count == 0
        || count > 64
        || tab < 0x10000
        || pets_native::read_raw_bytes(tab, 24).is_none()
    {
        return 0;
    }
    prog
}

/// `script_program()` + `g_tls_slot`: the cached slot first, then slots 0..128.
fn look_find_program(route: &LookRoute) -> (u64, i32, u64) {
    let tls = look_tls_array();
    if tls < 0x10000 {
        return (0, -1, tls);
    }
    let cached = LOOK_TLS_SLOT.get().copied();
    if let Some(slot) = cached {
        let prog = look_program_via(route, tls, slot, true);
        if prog != 0 {
            return (prog, slot, tls);
        }
    }
    for strict in [true, false] {
        for slot in 0..128 {
            let prog = look_program_via(route, tls, slot, strict);
            if prog == 0 {
                continue;
            }
            let _ = LOOK_TLS_SLOT.set(slot);
            if cached != Some(slot) {
                log_line(&format!(
                    "k9: look: TLS script program slot {slot}{}",
                    if strict { "" } else { " (frame-table check skipped)" }
                ));
            }
            return (prog, slot, tls);
        }
    }
    (0, -1, tls)
}

struct LiveLookMem;

impl platform::LookMemory for LiveLookMem {
    fn rd32(&mut self, addr: u64) -> Option<u32> {
        pets_native::read_raw_u32(addr)
    }

    fn rd64(&mut self, addr: u64) -> Option<u64> {
        pets_native::read_raw_u64(addr)
    }
}

impl platform::LookHost for K9Host {
    fn look_ped_exists(&mut self, ped: Ped) -> bool {
        natives::does_exist(self, ped)
    }

    fn equipped_look(&mut self, ped: Ped) -> u32 {
        natives::equipped_look(self, ped)
    }

    fn request_look_outfit(
        &mut self,
        ped: Ped,
        look: u32,
    ) -> Result<(u64, u64), platform::LookWearError> {
        let Some(route) = look_route() else {
            return Err(platform::LookWearError::NoTaskToken);
        };
        let (prog, slot, tls) = look_find_program(route);
        if prog == 0 {
            log_line(&format!(
                "k9: look: no task token — no script program in TLS slots 0..127 (TLS=0x{tls:X})"
            ));
            return Err(platform::LookWearError::NoTaskToken);
        }
        let token = platform::scan_look_task_token(&mut LiveLookMem, prog, platform::K_OUTFIT_TASK)
            .unwrap_or(0);
        if token == 0 {
            log_line(&format!(
                "k9: look: no task token — type 0x{:016X} not in script program 0x{prog:X} (slot={slot})",
                platform::K_OUTFIT_TASK
            ));
            return Err(platform::LookWearError::NoTaskToken);
        }
        let r = self.raw_native(
            natives::REQUEST_OUTFIT_FROM_PED,
            &[ped.a, ped.b, look as u64, 0, token as u64],
        );
        let task = r.u64(0);
        log_line(&format!(
            "k9: look: REQUEST_OUTFIT_FROM_PED ped={:016X}:{:016X} look={:08X} token={} -> task=0x{:X}",
            ped.a, ped.b, look, token, task
        ));
        if task < 0x10000 || pets_native::read_raw_bytes(task, 0x40).is_none() {
            return Err(platform::LookWearError::CallFailed { fault: 0, task });
        }
        let mut holder = [0u64; 4];
        // SAFETY: `route.pin` is the engine `pin_task(holder, object)` helper — the RVA was
        // checked against the 1.0.2.1 PE identity and prologue, or the address matched the
        // published pattern in an executable section; `holder` is 4 writable cells and `task`
        // was just read as a live task object (upstream `wear_look`).
        unsafe {
            let f: unsafe extern "system" fn(*mut u64, *mut c_void) = mem::transmute(route.pin);
            f(holder.as_mut_ptr(), task as usize as *mut c_void);
        }
        let pin = holder[0] & 0xFFFF_FFFF;
        if pin == 0 {
            return Err(platform::LookWearError::PinFailed);
        }
        log_line(&format!("k9: look: pinned handle=0x{pin:08X}"));
        Ok((pin, task))
    }

    fn poll_look_outfit(&mut self, req: (u64, u64)) -> platform::LookOutfitPoll {
        let Some(_route) = look_route() else {
            return platform::LookOutfitPoll::Pending;
        };
        let slot = LOOK_TLS_SLOT.get().copied().unwrap_or(-1);
        let block = look_tls_block(look_tls_array(), slot);
        let at = platform::resolve_look_strong_handle(&mut LiveLookMem, block, req.0 as u32);
        if at < 0x10000 {
            return platform::LookOutfitPoll::Pending;
        }
        let Some(bytes) = pets_native::read_raw_bytes(at, 64) else {
            return platform::LookOutfitPoll::Pending;
        };
        let mut q = [0u64; 8];
        for (i, cell) in q.iter_mut().enumerate() {
            let mut raw = [0u8; 8];
            raw.copy_from_slice(&bytes[i * 8..i * 8 + 8]);
            *cell = u64::from_le_bytes(raw);
        }
        platform::decode_look_task(&q)
    }

    fn apply_look_outfit(&mut self, ped: Ped, outfit: (u64, u64)) -> bool {
        self.raw_native(
            natives::APPLY_INVENTORY_ITEM_TO_PED,
            &[ped.a, ped.b, outfit.0, outfit.1, 0],
        )
        .bool(0)
    }

    fn release_look_outfit(&mut self, outfit: (u64, u64)) {
        let _ = self.raw_native(natives::RELEASE_OUTFIT, &[outfit.0, outfit.1]);
    }

    fn unpin_look_outfit(&mut self, req: (u64, u64)) {
        let Some(route) = look_route() else {
            return;
        };
        let mut holder = [req.0, 0, 0, 0];
        // SAFETY: `route.unpin` is the engine `unpin_task(holder, null)` helper verified like
        // the pin; `holder[0]` is the pin handle returned by `pin_task`. Unpinning with the
        // saved handle is what upstream `look_done` does.
        unsafe {
            let f: unsafe extern "system" fn(*mut u64, *mut c_void) = mem::transmute(route.unpin);
            f(holder.as_mut_ptr(), std::ptr::null_mut());
        }
        log_line(&format!("k9: look: unpinned handle=0x{:08X}", req.0));
    }
}

impl platform::ViceHook for K9Host {
    fn native_init(&mut self, id: u64) {
        self.nat_id = id;
        self.nat_buf.clear();
    }

    fn native_push64(&mut self, cell: u64) {
        self.nat_buf.push(cell);
    }

    fn native_call(&mut self) -> Option<NativeRet> {
        let id = self.nat_id;
        let args = mem::take(&mut self.nat_buf);
        crate::vise_raw_native(id, &args)
    }

    fn native_exists(&mut self, id: u64) -> bool {
        crate::native_exists(id)
    }
}

// ---------------------------------------------------------------------------
// Pet blip (`pet_blip::PetBlipOps`): VISE native map blips, no ViceHook GetProcAddress
// ---------------------------------------------------------------------------

impl pet::Host for K9Host {
    fn now_ms(&mut self) -> u64 {
        tick_count()
    }

    fn lmb_down(&mut self) -> bool {
        async_down(1)
    }

    fn game_foreground(&mut self) -> bool {
        platform::overlay_game_foreground(self)
    }

    fn native_exists(&mut self, id: u64) -> bool {
        crate::native_exists(id)
    }

    fn spawn_request(
        &mut self,
        model: u64,
        pos: Vector3,
        heading: f32,
        kind: SpawnKind,
        label: &str,
    ) -> bool {
        let mut sh = mem::take(&mut self.spawn);
        let ok = platform::spawn_request(&mut sh, self, model, pos, heading, kind, label);
        self.spawn = sh;
        ok
    }

    fn spawn_tick(&mut self) -> SpawnTick {
        if let Some(t) = self.spawn_ticket {
            if tick_count().saturating_sub(t.at) > platform::K_SPAWN_TIMEOUT_MS {
                log_line(&format!("spawn: VISE::_CREATE_PED_POLL timeout ticket={}", t.ticket));
                self.spawn_ticket = None;
                platform::spawn_cancel(&mut self.spawn);
                return SpawnTick::Error;
            }
            return self.poll_spawn_ticket(t);
        }
        let Some((model, pos, heading)) = self.spawn.request_params() else {
            return SpawnTick::Pending;
        };
        if let Some(ped) = <Self as platform::Host>::spawn_ped(self, model, pos, heading) {
            platform::spawn_cancel(&mut self.spawn);
            return SpawnTick::Done(ped);
        }
        if self.spawn_ticket.is_some() {
            // Submission queued a VISE ticket; `poll_spawn_ticket` drives it on later frames.
            return SpawnTick::Pending;
        }
        platform::spawn_cancel(&mut self.spawn);
        SpawnTick::Error
    }

    fn spawn_busy(&mut self) -> bool {
        platform::spawn_busy(&self.spawn) || self.spawn_ticket.is_some()
    }

    fn spawn_cancel(&mut self) {
        platform::spawn_cancel(&mut self.spawn);
        self.spawn_ticket = None;
    }

    fn spawn_live_pinned(&mut self) -> bool {
        platform::spawn_live_pinned()
    }

    fn spawn_live_pin_handle(&mut self) -> u32 {
        platform::spawn_live_pin_handle()
    }

    fn spawn_unpin_live(&mut self) {
        platform::spawn_unpin_live();
    }

    fn give_weapon_tick(&mut self) {
        platform::give_weapon_tick();
    }

    fn give_weapon(&mut self, ped: Ped, weapon: u32) -> bool {
        platform::give_weapon(self, ped, weapon)
    }

    fn toast(&mut self, text: &str, kind: ToastKind, ms: i32) {
        let mut ov = mem::take(&mut self.overlay);
        platform::overlay_toast_kind(&mut ov, self, text, kind, ms);
        self.overlay = ov;
    }

    fn set_hud_enabled(&mut self, on: bool) {
        platform::overlay_set_hud_enabled(&mut self.overlay, on);
    }

    fn whistle(&mut self, volume: i32) {
        let mut w = mem::take(&mut self.whistle);
        let _ = w.whistle(volume, self);
        self.whistle = w;
    }

    fn watch_tick(&mut self) {
        platform::watch_tick();
    }

    fn look_tick(&mut self) {
        platform::look_tick(self);
    }

    fn look_busy(&mut self) -> bool {
        platform::look_busy()
    }

    fn wear_look(&mut self, ped: Ped, look: u32) -> bool {
        platform::wear_look(self, ped, look)
    }

    fn equipped_look(&mut self, ped: Ped) -> u32 {
        natives::equipped_look(self, ped)
    }

    fn player_ped(&mut self) -> Ped {
        natives::player_ped(self)
    }

    fn player_index(&mut self) -> i32 {
        natives::player_index(self)
    }

    fn does_exist(&mut self, e: Entity) -> bool {
        natives::does_exist(self, e)
    }

    fn is_dead(&mut self, e: Entity) -> bool {
        natives::is_dead(self, e)
    }

    fn damaged_by(&mut self, e: Entity, by: Entity) -> bool {
        natives::damaged_by(self, e, by)
    }

    fn in_game(&mut self) -> bool {
        natives::in_game(self)
    }

    fn coords(&mut self, e: Entity) -> Vector3 {
        natives::coords(self, e)
    }

    fn heading(&mut self, e: Entity) -> f32 {
        natives::heading(self, e)
    }

    fn offset_from(&mut self, e: Entity, off: Vector3) -> Vector3 {
        natives::offset_from(self, e, off)
    }

    fn set_mission(&mut self, e: Entity) {
        natives::set_mission(self, e);
    }

    fn set_invincible(&mut self, e: Entity, on: bool) {
        natives::set_invincible(self, e, on);
    }

    fn delete_entity(&mut self, e: Entity) {
        let mut e = e;
        natives::delete_entity(self, &mut e);
    }

    fn in_any_vehicle(&mut self, p: Ped) -> bool {
        natives::in_any_vehicle(self, p)
    }

    fn vehicle_using(&mut self, p: Ped) -> Vehicle {
        natives::vehicle_using(self, p)
    }

    fn set_blocking(&mut self, p: Ped, on: bool) {
        natives::set_blocking(self, p, on);
    }

    fn set_rel_group(&mut self, p: Ped, g: u32) {
        natives::set_rel_group(self, p, g);
    }

    fn set_rel_group_default(&mut self, p: Ped, g: u32) {
        natives::set_rel_group_default(self, p, g);
    }

    fn get_rel_group(&mut self, p: Ped) -> u32 {
        natives::get_rel_group(self, p)
    }

    fn set_rel_between(&mut self, rel: i32, a: u32, b: u32) {
        natives::set_rel_between(self, rel, a, b);
    }

    fn get_player_group(&mut self, player: i32) -> i32 {
        natives::get_player_group(self, player)
    }

    fn set_ped_as_group_member(&mut self, p: Ped, group: i32) {
        natives::set_ped_as_group_member(self, p, group);
    }

    // Design §6.2: three 0.1.0 GTA V `status=6` hashes do not exist in the 1.0.2.1 profile.
    // Replaced by generated `pets_abi::natives` names + relationship-group configuration.
    fn set_can_attack_friendly(&mut self, p: Ped, can: bool, _p2: bool) {
        invoke_native_cells(
            self,
            pets_abi::natives::PED::SET_PED_COMBAT_ATTRIBUTES,
            &[p.a, p.b, 1, if can { 1 } else { 0 }],
        );
        if !can {
            invoke_native_cells(
                self,
                pets_abi::natives::PLAYER::_ADD_NON_TARGETABLE_ENTITY,
                &[p.a, p.b],
            );
        }
    }

    fn set_ped_can_be_targetted_by_player(&mut self, p: Ped, _player: i32, on: bool) {
        invoke_native_cells(
            self,
            pets_abi::natives::ENTITY::SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP,
            &[p.a, p.b, if on { 1 } else { 0 }, natives::REL_PLAYER as u64],
        );
    }

    fn set_ped_can_be_targetted(&mut self, p: Ped, on: bool) {
        invoke_native_cells(
            self,
            pets_abi::natives::ENTITY::SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP,
            &[p.a, p.b, if on { 1 } else { 0 }, natives::REL_COMPANION as u64],
        );
    }

    /// Clears MOD-owned pet flags on release while keeping the ped alive in the world (D2).
    fn restore_wild_ai(&mut self, p: Ped) {
        if !p.valid() {
            return;
        }
        // Drop mission-entity pin (mirror `natives::set_mission` with both flags false).
        invoke_native_cells(
            self,
            pets_abi::natives::ENTITY::SET_ENTITY_AS_MISSION_ENTITY,
            &[p.a, p.b, 0, 0],
        );
        natives::remove_ped_from_group(self, p);
        natives::set_rel_group(self, p, 0);
        natives::set_rel_group_default(self, p, 0);
        natives::clear_ped_combat_group(self, p);
        natives::clear_tasks(self, p, true);
        natives::set_blocking(self, p, false);
        natives::set_invincible(self, p, false);
        // Restore native combat / targetability via the §6.2 replacements.
        self.set_can_attack_friendly(p, true, false);
        self.set_ped_can_be_targetted_by_player(p, 0, true);
        self.set_ped_can_be_targetted(p, true);
        natives::set_damage_from_group(self, p, true, 0);
        log_line(&format!(
            "k9: release: restored wild ai ent={},{} (entity_kept=1)",
            p.a, p.b
        ));
    }

    fn set_damage_from_group(&mut self, e: Entity, can: bool, group: u32) {
        natives::set_damage_from_group(self, e, can, group);
    }

    fn is_ped_in_combat(&mut self, p: Ped, target: Ped) -> bool {
        natives::is_ped_in_combat(self, p, target)
    }

    fn get_current_target_for_ped(&mut self, p: Ped) -> Entity {
        natives::get_current_target_for_ped(self, p)
    }

    fn get_melee_target_for_ped(&mut self, p: Ped) -> Ped {
        natives::get_melee_target_for_ped(self, p)
    }

    fn is_ped_responding_to_threat(&mut self, p: Ped) -> bool {
        natives::is_ped_responding_to_threat(self, p)
    }

    fn set_ped_owns_animal(&mut self, owner: Ped, animal: Ped, p2: i32) {
        natives::set_ped_owns_animal(self, owner, animal, p2);
    }

    fn clear_ped_combat_group(&mut self, p: Ped) {
        natives::clear_ped_combat_group(self, p);
    }

    fn set_move_rate(&mut self, p: Ped, r: f32) {
        natives::set_move_rate(self, p, r);
    }

    fn clear_tasks(&mut self, p: Ped, immediate: bool) {
        natives::clear_tasks(self, p, immediate);
    }

    fn task_follow(&mut self, p: Ped, t: Entity) {
        natives::task_follow(self, p, t);
    }

    fn task_go_to(&mut self, p: Ped, t: Entity) {
        natives::task_go_to(self, p, t);
    }

    fn task_go_to_entity(&mut self, p: Ped, t: Entity, stop_at: f32, speed: f32) {
        natives::task_go_to_entity(self, p, t, stop_at, speed);
    }

    fn task_go_to_coord(&mut self, p: Ped, at: Vector3, speed: f32) {
        natives::task_go_to_coord(self, p, at, speed);
    }

    fn task_stand(&mut self, p: Ped, ms: i32) {
        natives::task_stand(self, p, ms);
    }

    fn task_wander_in_area(
        &mut self,
        p: Ped,
        center: Vector3,
        radius: f32,
        min_len: f32,
        wait_s: f32,
    ) {
        natives::task_wander_in_area(self, p, center, radius, min_len, wait_s);
    }

    fn task_combat(&mut self, p: Ped, t: Entity, animal: bool) {
        natives::task_combat(self, p, t, animal);
    }

    fn task_leave_veh(&mut self, p: Ped, v: Vehicle, flags: i32) {
        natives::task_leave_veh(self, p, v, flags);
    }

    fn task_leave_any(&mut self, p: Ped) {
        natives::task_leave_any(self, p);
    }

    fn seat_free(&mut self, v: Vehicle, seat: i32) -> bool {
        natives::seat_free(self, v, seat)
    }

    fn is_ped_in_vehicle(&mut self, p: Ped, v: Vehicle, at_get_in: bool) -> bool {
        natives::is_ped_in_vehicle(self, p, v, at_get_in)
    }

    fn is_on_vehicle(&mut self, p: Ped) -> bool {
        natives::is_on_vehicle(self, p)
    }

    fn is_boat(&mut self, v: Vehicle) -> bool {
        natives::is_boat(self, v)
    }

    fn is_entity_a_ped(&mut self, e: Entity) -> bool {
        natives::is_entity_a_ped(self, e)
    }

    fn entity_bone_index_by_name(&mut self, e: Entity, name_hash: u32) -> i32 {
        natives::entity_bone_index_by_name(self, e, name_hash)
    }

    fn ped_bone_index(&mut self, p: Ped, bone_id: i32) -> i32 {
        natives::ped_bone_index(self, p, bone_id)
    }

    fn attach_to_entity(
        &mut self,
        child: Entity,
        parent: Entity,
        bone: i32,
        offset: Vector3,
        rot: Vector3,
        soft: bool,
        collision: bool,
        is_ped: bool,
    ) {
        natives::attach_to_entity(self, child, parent, bone, offset, rot, soft, collision, is_ped);
    }

    fn detach_entity(&mut self, e: Entity, dynamic: bool, collision: bool) {
        natives::detach_entity(self, e, dynamic, collision);
    }

    fn is_attached(&mut self, e: Entity) -> bool {
        natives::is_attached(self, e)
    }

    fn freeze_position(&mut self, e: Entity, on: bool) {
        natives::freeze_position(self, e, on);
    }

    fn set_collision(&mut self, e: Entity, enabled: bool, keep_physics: bool) {
        natives::set_collision(self, e, enabled, keep_physics);
    }

    fn set_coords(&mut self, e: Entity, pos: Vector3, clear_area: bool) {
        natives::set_coords(self, e, pos, clear_area);
    }

    fn set_coords_no_offset(&mut self, e: Entity, pos: Vector3) {
        natives::set_coords_no_offset(self, e, pos);
    }

    fn set_heading(&mut self, e: Entity, heading: f32) {
        natives::set_heading(self, e, heading);
    }

    fn get_ground_z(&mut self, coords: Vector3) -> Option<f32> {
        natives::get_ground_z(self, coords)
    }

    fn get_safe_coord(&mut self, coords: Vector3, on_ground: bool, flags: i32) -> Option<Vector3> {
        natives::get_safe_coord(self, coords, on_ground, flags)
    }

    fn request_anim_dict(&mut self, hash: i32) {
        natives::request_anim_dict(self, hash);
    }

    fn has_anim_dict_loaded(&mut self, hash: i32) -> bool {
        natives::has_anim_dict_loaded(self, hash)
    }

    fn remove_anim_dict(&mut self, hash: i32) {
        natives::remove_anim_dict(self, hash);
    }

    fn set_can_ragdoll(&mut self, p: Ped, on: bool) {
        natives::set_can_ragdoll(self, p, on);
    }

    fn world_pos_of_bone(&mut self, e: Entity, bone: i32) -> Vector3 {
        natives::world_pos_of_bone(self, e, bone)
    }

    fn offset_from_world(&mut self, e: Entity, world: Vector3) -> Vector3 {
        natives::offset_from_world(self, e, world)
    }

    fn set_no_collision_entity(&mut self, a: Entity, b: Entity, this_frame_only: bool) {
        natives::set_no_collision_entity(self, a, b, this_frame_only);
    }

    fn remove_all_no_collision_entities(&mut self, e: Entity) {
        natives::remove_all_no_collision_entities(self, e);
    }

    fn apply_damage_to_ped(&mut self, victim: Ped, damage: f32, armor: bool, source: Entity) {
        natives::apply_damage_to_ped(self, victim, damage, armor, source);
    }

    fn set_ped_combat_ability(&mut self, p: Ped, ability: i32) {
        natives::set_ped_combat_ability(self, p, ability);
    }

    fn set_ped_combat_attributes(&mut self, p: Ped, attr: i32, on: bool) {
        natives::set_ped_combat_attributes(self, p, attr, on);
    }

    fn get_entity_health(&mut self, e: Entity) -> i32 {
        natives::get_entity_health(self, e)
    }

    fn get_entity_max_health(&mut self, e: Entity) -> i32 {
        natives::get_entity_max_health(self, e)
    }

    fn set_entity_health(&mut self, e: Entity, health: i32) {
        natives::set_entity_health(self, e, health);
    }

    fn set_ai_melee_weapon_damage_modifier(&mut self, m: f32) {
        natives::set_ai_melee_weapon_damage_modifier(self, m);
    }

    fn free_aiming(&mut self, player: i32) -> bool {
        natives::free_aiming(self, player)
    }

    fn free_aiming_at(&mut self, player: i32, e: Entity) -> bool {
        natives::free_aiming_at(self, player, e)
    }

    fn free_aim_target(&mut self, player: i32) -> Option<Entity> {
        natives::free_aim_target(self, player)
    }

    fn player_target(&mut self, player: i32) -> Option<Entity> {
        natives::player_target(self, player)
    }

    fn task_knocked_out(&mut self, p: Ped, permanently: bool) {
        natives::task_knocked_out(self, p, permanently);
    }

    fn is_ragdoll(&mut self, p: Ped) -> bool {
        natives::is_ragdoll(self, p)
    }

    fn call_entity_raw(&mut self, native: u64, e: Entity) -> u64 {
        natives::call_entity_raw(self, native, e)
    }

    fn call_entity_entity(&mut self, native: u64, e: Entity) -> Entity {
        natives::call_entity_entity(self, native, e)
    }

    fn is_task_active(&mut self, p: Ped, task: i32) -> bool {
        natives::is_task_active(self, p, task)
    }

    fn ped_simulated(&mut self, p: Ped) -> bool {
        natives::ped_simulated(self, p)
    }

    fn task_grapple(&mut self, p: Ped, target: Ped) -> bool {
        natives::task_grapple(self, p, target)
    }

    fn nearby_peds(&mut self, p: Ped) -> Vec<Entity> {
        natives::nearby_peds(self, p)
    }

    fn relationship(&mut self, a: Ped, b: Ped) -> Option<u32> {
        natives::relationship(self, a, b)
    }

    fn start_scenario(&mut self, p: Ped, scenario: u32) {
        natives::start_scenario(self, p, scenario);
    }

    fn using_scenario(&mut self, p: Ped, scenario: u32) -> bool {
        natives::using_scenario(self, p, scenario)
    }

    fn set_leg_ik(&mut self, p: Ped, mode: i32) {
        natives::set_leg_ik(self, p, mode);
    }

    fn create_scenario_point_on(
        &mut self,
        on: Entity,
        scenario: u32,
        at: Vector3,
        heading: f32,
    ) -> Entity {
        natives::create_scenario_point_on(self, on, scenario, at, heading)
    }

    fn scenario_point_exists(&mut self, point: Entity) -> bool {
        natives::scenario_point_exists(self, point)
    }

    fn scenario_point_coords(&mut self, point: Entity) -> Vector3 {
        natives::scenario_point_coords(self, point)
    }

    fn delete_scenario_point(&mut self, point: Entity) {
        natives::delete_scenario_point(self, point);
    }

    fn use_scenario_point(&mut self, p: Ped, point: Entity) {
        natives::use_scenario_point(self, p, point);
    }

    fn leave_scenario_to(&mut self, p: Ped, towards: Vector3) -> bool {
        natives::leave_scenario_to(self, p, towards)
    }

    fn leave_scenario(&mut self, p: Ped) {
        natives::leave_scenario(self, p);
    }

    fn camera_heading(&mut self) -> f32 {
        natives::camera_heading(self)
    }

    fn task_bark(&mut self, p: Ped, at: Entity) {
        natives::task_bark(self, p, at);
    }

    fn stop_speaking(&mut self, p: Ped, stop: bool) {
        natives::stop_speaking(self, p, stop);
    }

    fn speech_playing(&mut self, p: Ped) -> bool {
        natives::speech_playing(self, p)
    }

    fn stop_speech(&mut self, p: Ped) {
        natives::stop_speech(self, p);
    }

    fn last_speech(&mut self, p: Ped) -> u32 {
        natives::last_speech(self, p)
    }

    fn task_turn_to(&mut self, p: Ped, at: Entity, ms: i32) {
        natives::task_turn_to(self, p, at, ms);
    }

    fn held_weapon(&mut self, p: Ped) -> u32 {
        natives::held_weapon(self, p)
    }

    fn held_weapon_entity(&mut self, p: Ped) -> Entity {
        natives::held_weapon_entity(self, p)
    }

    fn weapon_group(&mut self, weapon: u32) -> u32 {
        natives::weapon_group(self, weapon)
    }

    fn closest_object(&mut self, at: Vector3, radius: f32, model: u64) -> Entity {
        natives::closest_object(self, at, radius, model)
    }

    fn forward_vector(&mut self, e: Entity) -> Vector3 {
        natives::forward_vector(self, e)
    }

    fn interior_of(&mut self, e: Entity) -> i32 {
        natives::interior_of(self, e)
    }

    fn screen_pos(&mut self, at: Vector3) -> Option<(f32, f32)> {
        natives::screen_pos(self, at)
    }

    fn blip_add(&mut self, e: Entity) -> i32 {
        natives::blip_add(self, e)
    }

    fn blip_remove(&mut self, blip: i32) {
        let mut b = blip;
        natives::blip_remove(self, &mut b);
    }

    fn get_entity_model(&mut self, e: Entity) -> u64 {
        natives::get_entity_model(self, e)
    }

    fn request_collision_at_coord(&mut self, pos: Vector3) {
        natives::request_collision_at_coord(self, pos);
    }

    fn set_entity_visible(&mut self, e: Entity, on: bool) {
        natives::set_entity_visible(self, e, on);
    }

    fn reset_entity_alpha(&mut self, e: Entity) {
        natives::reset_entity_alpha(self, e);
    }

    fn objects_near(&mut self, at: Vector3, radius: f32) -> Option<Vec<Entity>> {
        natives::objects_near(self, at, radius)
    }

    fn interact_held_ms(&mut self) -> u64 {
        let now = tick_count();
        input::input_interact_held_ms(&self.input, now)
    }

    fn set_prompt(&mut self, prompt: Option<&PromptSpec>) {
        self.prompt = prompt.cloned();
    }

    fn is_ped_in_writhe(&mut self, p: Ped) -> bool {
        self.raw_native(natives::IS_PED_IN_WRITHE, &[p.a, p.b]).bool(0)
    }

    fn is_ped_fatally_injured(&mut self, p: Ped) -> bool {
        self.raw_native(natives::IS_PED_FATALLY_INJURED, &[p.a, p.b]).bool(0)
    }

    fn task_enter_veh(&mut self, p: Ped, v: Vehicle, seat: i32, _timeout_ms: i32) {
        natives::task_enter_veh(self, p, v, seat);
    }

    fn set_ped_into_vehicle(&mut self, p: Ped, v: Vehicle, seat: i32) {
        natives::set_ped_into_vehicle(self, p, v, seat);
    }

    fn entity_velocity(&mut self, e: Entity) -> Vector3 {
        self.velocity_of(e)
    }

    fn vehicle_class(&mut self, veh: Vehicle) -> Option<VehicleClass> {
        self.class_of_vehicle(veh)
    }
}
