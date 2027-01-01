//! K9 runtime host: bridges `pets-core` (pet state machine, menu, input, HUD visibility, platform)
//! to VISE `invoke_native` / HUD drawing, the win32 input/window queries and the plugin's tick.
//!
//! Every `pets-core` host trait is implemented on [`K9Host`]; the pet itself lives in the
//! `pets_core::api::legacy::pet` singleton and is mirrored here (`settings` + `menu_pet`) around each call.

use std::ffi::c_void;
use std::mem;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use pets_core::api::legacy::config::{self, Config};
use pets_core::api::legacy::hud::{HudState, ToastKind};
use pets_core::api::legacy::hud_vis::{self, HudVis};
use pets_core::api::legacy::input::{self, Input};
use pets_core::api::legacy::menu::{self, MenuState};
use pets_core::api::legacy::natives::{self, NativeRet};
use pets_core::api::legacy::persist::{self, Settings};
use pets_core::api::legacy::outfit::{self, OutfitPhase};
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
    /// Live §5.5 outfit transaction host (`_REQUEST_MODEL_OUTFIT` chain), driven across frames.
    pub(crate) outfit: crate::adapters::vise_outfits::OutfitHost,
    /// Ped the in-flight outfit transaction applies to.
    pub(crate) outfit_ped: Option<Ped>,
    /// Outcome of the last live look request for the look tick: `(ped, look, applied)`.
    pub(crate) look_result: Option<(Ped, u32, bool)>,
    /// Set on disable: the next script tick releases a live request (natives stay on the tick).
    pub(crate) outfit_rollback_pending: bool,
    /// §5 live enhanced-interaction controllers (handover / bag / fence / bird / mark / mount /
    /// saddlebag). Driven from the script tick and the L0/L1 action entries only.
    pub(crate) live: crate::adapters::live::LiveOps,
}

impl K9Host {
    pub fn new(plugins_dir: &Path, zh: bool) -> Self {
        platform::log_init(plugins_dir);
        pet::pet_set_data_dir(Some(plugins_dir.to_path_buf()));
        let cfg = config::config_load(plugins_dir);
        let mut s = persist::settings_load(plugins_dir);
        // The plugin INI `[pets] language` (resolved to `zh` by `settings::load`, including the
        // `auto` system-UI fallback) is the user-facing source of truth; `pets.json`'s `lang`
        // is only the persisted copy, stale after an INI edit or a system-language change.
        let want_lang = if zh { "zh" } else { "en" };
        if s.lang != want_lang {
            s.lang = want_lang.to_string();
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
            outfit: crate::adapters::vise_outfits::OutfitHost::for_dir(plugins_dir.to_path_buf()),
            outfit_ped: None,
            look_result: None,
            outfit_rollback_pending: false,
            live: crate::adapters::live::LiveOps::new(),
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

    /// Propagate a runtime language switch (settings page Apply) to the live pet settings so
    /// pet-core toasts/strings follow the INI `[pets] language` without a game restart.
    pub fn apply_language(&mut self, zh: bool) {
        let want = if zh { "zh" } else { "en" };
        self.sync_from_pet();
        if self.settings.lang == want {
            return;
        }
        self.settings.lang = want.to_string();
        self.sync_to_pet();
        pet::pet_set_dirty(true);
        log_line(&format!("settings: language applied lang={want}"));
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
        // A live outfit request must still get its `_RELEASE_OUTFIT_REQUEST`; the tick performs
        // the release so the native call stays in script-tick context.
        self.outfit_rollback_pending = true;
        for line in self.live.on_disable() {
            log_line(&line);
        }
        self.clear_pet_blip();
    }

    pub fn tick(&mut self, ui_open: bool, _zh: bool, _dt: f32) {
        // Disable path: release a still-live outfit request once from the script tick context
        // (natives are only valid here), even while `enabled` is already false.
        if self.outfit_rollback_pending {
            self.outfit_rollback_pending = false;
            let _ = release_outfit_on_disable(
                &mut self.outfit,
                &mut self.outfit_ped,
                &mut self.look_result,
            );
        }
        // §5 live enhanced features: ticked even while disabled so a pending release/camera
        // restore always completes on the script tick instead of leaking.
        self.live_tick(ui_open);
        if !self.enabled {
            // §2.4: `enabled = 0` only stops spawn / interaction / ztick; it must never summon,
            // dismiss/release or overwrite any roster, individual field or key binding.
            self.clear_pet_blip();
            pet::pet_tick_kill_switch(self);
            return;
        }
        // Advance the §5.5 outfit request outside the pet lock (apply commits from/to the live
        // roster and saves atomically); never nested inside `pet::pet_tick`.
        self.look_outfit_advance();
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

    // --- §5 live enhanced interactions ---

    /// Snapshot of the live active pet for the enhanced-interaction controllers:
    /// `(entity, species, uid, name)`. Entity is `None` unless the pet ped is live.
    fn live_snapshot(&self) -> (Option<(u64, u64)>, String, String, String) {
        let st = pet::pet_state();
        let s = pet::pet_settings();
        let (species, uid, name) = pet::pet_with(|p| {
            let e = p.roster.active().cloned();
            (
                e.as_ref().map(|x| x.species.clone()).unwrap_or_else(|| s.species.clone()),
                e.as_ref().map(|x| x.uid.clone()).unwrap_or_else(|| st.uid.clone()),
                e.as_ref().map(|x| x.name.clone()).unwrap_or_else(|| s.name.clone()),
            )
        });
        let live = st.ped.valid()
            && st.mode != pet::Mode::Dismissed
            && st.mode != pet::Mode::Dead;
        let ped = live.then_some((st.ped.a, st.ped.b));
        (ped, species, uid, name)
    }

    /// Gather the per-tick live facts handed to every enhanced feature.
    pub(crate) fn live_ctx<'a>(
        &mut self,
        caps: &'a pets_core::api::legacy::capability::CapabilityTable,
        ui_open: bool,
    ) -> crate::adapters::live::LiveCtx<'a> {
        let now_ms = tick_count();
        let player = <Self as pet::Host>::player_ped(self);
        let (pet, species, uid, name) = self.live_snapshot();
        let foreground = platform::overlay_game_foreground(self);
        crate::adapters::live::LiveCtx {
            now_ms,
            player: (player.a, player.b),
            pet,
            species,
            uid,
            name,
            ui_open,
            enabled: self.enabled,
            foreground,
            caps,
        }
    }

    /// Route one key / L1 action edge to its owning enhanced feature.
    pub fn live_action(&mut self, action: crate::adapters::live::LiveAction) {
        let caps = pets_core::state::active_capabilities();
        let ctx = self.live_ctx(&caps, false);
        let lines = self.live.on_action(action, &ctx);
        for line in lines {
            log_line(&line);
        }
    }

    /// Script-tick step for all enhanced features.
    pub(crate) fn live_tick(&mut self, ui_open: bool) {
        let caps = pets_core::state::active_capabilities();
        let ctx = self.live_ctx(&caps, ui_open);
        let lines = self.live.tick(&ctx);
        for line in lines {
            log_line(&line);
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
    /// without `REMOVE_BLIP`, drops any live outfit request handle locally without
    /// `_RELEASE_OUTFIT_REQUEST`, and skips `menu::menu_toggle` (which polls input/overlay).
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
        // Shutdown path: disable requests are released by the script tick (natives are only
        // valid there). `shutdown_local` runs off that thread, so it must never invoke a
        // native: it drops the request handle locally instead.
        if native_cleanup {
            let _ = release_outfit_on_disable(
                &mut self.outfit,
                &mut self.outfit_ped,
                &mut self.look_result,
            );
        } else {
            let ped = self.outfit_ped.take();
            let look = self.outfit.tx.choice.as_ref().map(|c| c.look);
            let phase = self.outfit.tx.phase;
            self.outfit.discard_local();
            if let (Some(ped), Some(look)) = (ped, look) {
                if phase != OutfitPhase::Idle {
                    self.look_result = Some((ped, look, false));
                }
            }
        }
        self.outfit_rollback_pending = false;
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
    use super::*;
    use super::spawn_match;
    use crate::adapters::vise_outfits::OutfitHost;
    use pets_abi::natives::INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED;
    use pets_abi::natives::MISC::{_HAS_OUTFIT_REQUEST_LOADED, _RELEASE_OUTFIT_REQUEST};
    use pets_abi::natives::VISE::_REQUEST_MODEL_OUTFIT;
    use pets_core::api::legacy::assets::{
        embedded_whitelist, AssetCatalog, AssetsLimits, LoadInput, EMBEDDED_ROOT_MANIFEST,
    };
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::outfit::OutfitChoice;
    use pets_native::NativeResult;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static OUTFIT_CALLS: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        static OUTFIT_APPLY_OK: Cell<bool> = const { Cell::new(true) };
    }

    fn outfit_recorder(id: u64, _args: &[u64]) -> Option<NativeResult> {
        OUTFIT_CALLS.with(|c| c.borrow_mut().push(id));
        if id == _REQUEST_MODEL_OUTFIT {
            return Some(NativeResult::from_vise_returns(&[0x1122, 0x3344, 0, 0]));
        }
        if id == _HAS_OUTFIT_REQUEST_LOADED {
            return Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]));
        }
        if id == _APPLY_INVENTORY_ITEM_TO_PED {
            let ok = u64::from(OUTFIT_APPLY_OK.with(|v| v.get()));
            return Some(NativeResult::from_vise_returns(&[ok, 0, 0, 0]));
        }
        Some(NativeResult::default())
    }

    fn release_calls() -> usize {
        OUTFIT_CALLS.with(|c| c.borrow().iter().filter(|&&id| id == _RELEASE_OUTFIT_REQUEST).count())
    }

    fn outfit_choice() -> OutfitChoice {
        let catalog = AssetCatalog::load(&LoadInput {
            root_manifest: EMBEDDED_ROOT_MANIFEST,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: AssetsLimits::embedded(),
            whitelist: embedded_whitelist(),
            pack_reader: &|_| None,
        });
        outfit::resolve_choice(&catalog, "pets.outfit.crm_dog_boxer_f_00.4C051B3F").unwrap()
    }

    /// Minimal host for the native-free `shutdown_local` path: no `pet_init`/native bootstrap
    /// is run, only the fields `shutdown_impl(false)` touches are populated.
    fn test_host(outfit: OutfitHost, outfit_ped: Option<Ped>) -> K9Host {
        K9Host {
            plugins_dir: PathBuf::new(),
            settings: Settings::default(),
            menu_pet: menu::PetState::default(),
            config: Config::default(),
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
            enabled: true,
            last_save: 0,
            vel: VelTrack::default(),
            outfit,
            outfit_ped,
            look_result: None,
            outfit_rollback_pending: false,
            live: crate::adapters::live::LiveOps::new(),
        }
    }

    #[test]
    fn shutdown_local_drops_live_outfit_handle_without_native_release() {
        OUTFIT_CALLS.with(|c| c.borrow_mut().clear());
        let mut outfit = OutfitHost::new(PathBuf::new(), outfit_recorder);
        let caps = CapabilityTable::embedded();
        let picked = outfit_choice();
        let _ = outfit.confirm(&caps, "dog", "uid-1", &picked);
        assert!(outfit.busy(), "request accepted and still live");
        let mut host = test_host(outfit, Some(Ped::new(0x1000, 7)));
        host.shutdown_local();
        assert_eq!(release_calls(), 0, "shutdown_local must never invoke natives");
        assert!(!host.outfit.busy(), "live request handle is dropped locally");
        assert!(host.outfit_ped.is_none());
        assert!(!host.outfit_rollback_pending);
    }

    #[test]
    fn shutdown_local_drops_scheduled_release_handle_without_native_call() {
        OUTFIT_CALLS.with(|c| c.borrow_mut().clear());
        OUTFIT_APPLY_OK.with(|v| v.set(false));
        let mut outfit = OutfitHost::new(PathBuf::new(), outfit_recorder);
        let caps = CapabilityTable::embedded();
        let picked = outfit_choice();
        let _ = outfit.confirm(&caps, "dog", "uid-1", &picked);
        let logs = outfit.tick(Ped::new(0x1000, 7));
        assert!(logs.iter().any(|l| l.contains("reason=apply_failed")));
        assert!(outfit.busy(), "refusal scheduled a later-frame release");
        assert_eq!(release_calls(), 0);
        let mut host = test_host(outfit, Some(Ped::new(0x1000, 7)));
        host.shutdown_local();
        OUTFIT_APPLY_OK.with(|v| v.set(true));
        assert_eq!(release_calls(), 0, "scheduled handle is discarded without native call");
        assert!(!host.outfit.busy());
    }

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
// Pet looks (§5.5 native outfit transaction): `VISE::_REQUEST_MODEL_OUTFIT` ->
// `MISC::_HAS_OUTFIT_REQUEST_LOADED` -> `INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED` ->
// `MISC::_RELEASE_OUTFIT_REQUEST`, hosted by `OutfitHost` across frames. The old script
// task `REQUEST_OUTFIT_FROM_PED` + TLS pin/unpin route is no longer on the live path.
// ---------------------------------------------------------------------------

impl K9Host {
    fn look_species(&self) -> String {
        let s = self.settings.species.trim();
        if !s.is_empty() {
            return s.to_string();
        }
        pets_core::api::legacy::breeds::species_key(self.settings.species_enum()).to_string()
    }

    /// Request one live look swap through the §5.5 transaction with the current pet model.
    /// Returns `true` only when the request was accepted (a handle exists and the cross-frame
    /// chain will run); the applied/refused outcome is reported later through
    /// [`Host::look_wear_result`](pet::Host::look_wear_result), so acceptance is never
    /// mistaken for the real ped wearing the look.
    fn look_outfit_wear(&mut self, ped: Ped, look: u32) -> bool {
        if self.outfit.busy() || look == 0 {
            return false;
        }
        self.look_result = None;
        let model = crate::vise_native(
            pets_abi::natives::ENTITY::GET_ENTITY_MODEL,
            &[ped.a, ped.b],
        )
        .u64(0);
        let fallback_id = format!("pets.outfit.unresolved.{look:08X}");
        let Some(catalog) = crate::assets::catalog() else {
            log_line(&outfit::refused_log(&fallback_id, "catalog_unavailable"));
            self.look_result = Some((ped, look, false));
            return false;
        };
        let choice = match outfit::resolve_look(catalog, model, look) {
            Ok(choice) => choice,
            Err(err) => {
                log_line(&outfit::refused_log(&fallback_id, err.as_str()));
                self.look_result = Some((ped, look, false));
                return false;
            }
        };
        let caps = pets_core::state::active_capabilities();
        let species = self.look_species();
        let uid = self.settings.active_uid.clone();
        let _ = self.outfit.confirm(&caps, &species, &uid, &choice);
        let accepted = self.outfit.tx.phase == OutfitPhase::Requested
            && self.outfit.tx.request.is_some();
        if self.outfit.busy() {
            // Accepted requests are polled/applied/released on later frames; a refusal without
            // a request handle is returned to idle by the next `OutfitHost::tick`.
            self.outfit_ped = Some(ped);
        }
        if !accepted {
            self.look_result = Some((ped, look, false));
        }
        accepted
    }

    /// Cross-frame progress for the live outfit transaction (runs outside `pet::pet_tick`).
    fn look_outfit_advance(&mut self) {
        let Some(ped) = self.outfit_ped else { return };
        let before = self.outfit.tx.phase;
        let look = self.outfit.tx.choice.as_ref().map(|c| c.look);
        let _ = self.outfit.tick(ped);
        let after = self.outfit.tx.phase;
        if let Some(look) = look {
            let outcome = match (before, after) {
                // `outfit: applied` + `outfit: saved` happened on this frame.
                (_, OutfitPhase::Saved) => Some(true),
                // Refused: `outfit: refused ... reason=...` was logged by the transaction.
                (_, OutfitPhase::Refused) => Some(false),
                // The later-frame release ended the transaction; `Saved` before it means the
                // apply succeeded, `Refused` before it means it failed.
                (OutfitPhase::Saved, OutfitPhase::Idle) => Some(true),
                (OutfitPhase::Refused, OutfitPhase::Idle) => Some(false),
                _ => None,
            };
            if let Some(applied) = outcome {
                self.look_result = Some((ped, look, applied));
            }
        }
        if !self.outfit.busy() {
            self.outfit_ped = None;
        }
    }
}

/// Disable / shutdown path: release a live outfit request exactly once and tell the look tick
/// the request failed so it is retried after re-enable. A refused request has no handle left
/// (`cancel()` returns `None`) so nothing is released twice.
pub(crate) fn release_outfit_on_disable(
    outfit: &mut crate::adapters::vise_outfits::OutfitHost,
    outfit_ped: &mut Option<Ped>,
    look_result: &mut Option<(Ped, u32, bool)>,
) -> Vec<String> {
    let ped = outfit_ped.take();
    let look = outfit.tx.choice.as_ref().map(|c| c.look);
    let phase = outfit.tx.phase;
    let logs = outfit.rollback();
    if let (Some(ped), Some(look)) = (ped, look) {
        if phase != OutfitPhase::Idle {
            *look_result = Some((ped, look, false));
        }
    }
    logs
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
        // §5.5 cross-frame progress runs from `K9Host::tick` outside the pet lock; nothing is
        // driven from inside `pet::pet_tick` (the commit locks the live pet roster).
    }

    fn look_busy(&mut self) -> bool {
        self.outfit.busy()
    }

    fn wear_look(&mut self, ped: Ped, look: u32) -> bool {
        self.look_outfit_wear(ped, look)
    }

    fn look_wear_result(&mut self, ped: Ped, look: u32) -> Option<bool> {
        match self.look_result {
            Some((p, l, applied)) if p.a == ped.a && p.b == ped.b && l == look => {
                self.look_result = None;
                Some(applied)
            }
            _ => None,
        }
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
