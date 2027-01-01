//! Companion Pets F6 menu (`cp_menu.h` / `menu.cpp`).
//!
//! The menu rows, navigation, setting changes, action dispatch and the HUD snapshot the menu
//! fills in on every script tick. Everything the game or overlay touches goes through [`Host`];
//! the row text and layout follow `menu.cpp` line for line.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::breeds::{breed_label, breeds_for, species_key, Breed, Species};
use crate::hud::{HudDir, HudMode, HudSniff, HudStance, HudState};
use crate::i18n::{lang_str, lang_toggle, tr, Language};
use crate::input::{VK_DOWN, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP};
use crate::log;
use crate::looks;
use crate::persist::Settings;

/// `cp::Mode` (a subset of the user-facing states; mirrors `cp_pet.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Dismissed,
    Following,
    Staying,
    Coming,
    Attacking,
    Vehicle,
    Spawning,
    Carried,
    EnteringVehicle,
    Roaming,
}

/// The parts of `cp::PetState` the menu reads and lets the host update.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PetState {
    pub breed_idx: usize,
    pub name_idx: usize,
    pub mode: Mode,
}

/// `menu.cpp`'s row order (index into the menu lines, icons and cursor).
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Lang = 0,
    Species,
    Breed,
    Look,
    Name,
    Bond,
    Roster,
    Seat,
    Summon,
    Carry,
    Roam,
    Home,
    Sniff,
    Boot,
    Inv,
    Blip,
    Hud,
    HudPos,
    Veh,
    Atk,
    Help,
}

/// `RCount`.
pub const ROW_COUNT: usize = 21;

/// One-shot rename entry signal from the L1 name row to the composition root, which owns the
/// rename editor and the three-file transaction (`BondedPet.name` is the single truth).
static RENAME_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Consume a pending rename entry requested by the L1 name row.
pub fn take_rename_request() -> bool {
    RENAME_REQUESTED.swap(false, Ordering::AcqRel)
}

impl Row {
    /// Row for a cursor index; `None` for a row `menu.cpp` refuses as unknown.
    pub const fn from_index(i: usize) -> Option<Row> {
        Some(match i {
            0 => Row::Lang,
            1 => Row::Species,
            2 => Row::Breed,
            3 => Row::Look,
            4 => Row::Name,
            5 => Row::Bond,
            6 => Row::Roster,
            7 => Row::Seat,
            8 => Row::Summon,
            9 => Row::Carry,
            10 => Row::Roam,
            11 => Row::Home,
            12 => Row::Sniff,
            13 => Row::Boot,
            14 => Row::Inv,
            15 => Row::Blip,
            16 => Row::Hud,
            17 => Row::HudPos,
            18 => Row::Veh,
            19 => Row::Atk,
            20 => Row::Help,
            _ => return None,
        })
    }
}

/// `OverlayIcon` values shared with the overlay (`cp_overlay.h`).
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    None = 0,
    Paw = 1,
    Dog = 2,
    Cat = 3,
    Tag = 4,
    Summon = 5,
    Carry = 6,
    Human = 7,
    Shield = 8,
    Blip = 9,
    Hud = 10,
    Car = 11,
    Attack = 12,
    Help = 13,
    Lang = 14,
    Alligator = 15,
    Wildlife = 16,
}

/// `row_name`.
pub fn row_name(row: usize) -> &'static str {
    match Row::from_index(row) {
        Some(Row::Lang) => "lang",
        Some(Row::Species) => "species",
        Some(Row::Look) => "look",
        Some(Row::Breed) => "breed",
        Some(Row::Name) => "name",
        Some(Row::Bond) => "bond",
        Some(Row::Roster) => "roster",
        Some(Row::Seat) => "seat",
        Some(Row::Summon) => "summon",
        Some(Row::Carry) => "carry",
        Some(Row::Roam) => "roam",
        Some(Row::Home) => "home",
        Some(Row::Sniff) => "sniff",
        Some(Row::Boot) => "spawn_on_boot",
        Some(Row::Inv) => "invincible",
        Some(Row::Blip) => "blip",
        Some(Row::HudPos) => "hud_pos",
        Some(Row::Hud) => "hud",
        Some(Row::Veh) => "vehicle",
        Some(Row::Atk) => "attack",
        Some(Row::Help) => "help",
        None => "?",
    }
}

/// `species_icon`.
pub fn species_icon(sp: Species) -> Icon {
    if sp == Species::Cat {
        return Icon::Cat;
    }
    if sp == Species::Alligator {
        return Icon::Alligator;
    }
    if sp == Species::Wildlife {
        return Icon::Wildlife;
    }
    Icon::Dog
}

/// `species_label`.
pub fn species_label(lang: Language, sp: Species) -> &'static str {
    if sp == Species::Cat {
        return tr(lang, "species_cat");
    }
    if sp == Species::Alligator {
        return tr(lang, "species_alligator");
    }
    if sp == Species::Wildlife {
        return crate::wildlife::species_label(lang);
    }
    tr(lang, "species_dog")
}

/// `pet_breed`: the breed at `st.breed_idx` in the species list (wrapping).
pub fn pet_breed(st: &PetState, s: &Settings) -> &'static Breed {
    let list = breeds_for(s.species_enum());
    &list[st.breed_idx % list.len()]
}

/// `pet_name`: the free-form name from the active settings/roster cache (D4).
///
/// Preset name cycling was removed; `BondedPet.name` is the truth and `s.name` mirrors the
/// active companion's current name.
pub fn pet_name(_st: &PetState, s: &Settings) -> String {
    s.name.clone()
}

/// `pet_look_label`: `"3 / 10"` or `"- / 10"` for the current breed.
pub fn pet_look_label(st: &PetState, s: &Settings) -> String {
    let breed = pet_breed(st, s).id;
    looks::look_label(&s.looks, breed)
}

/// `drug_display`: Chinese display name for a drug key, the key itself otherwise (`cp_platform.cpp`).
pub fn drug_display(name: &str, zh: bool) -> String {
    if !zh {
        return name.to_string();
    }
    match name {
        "acid" => "致幻剂".to_string(),
        "cocaine" => "可卡因".to_string(),
        "weed" => "大麻".to_string(),
        "meth" => "冰毒".to_string(),
        "lean" => "止咳水".to_string(),
        _ => name.to_string(),
    }
}

/// `pet_sniff_info` outputs: phase 0 none, 1 searching, 2 on a scent, 3 found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SniffInfo {
    pub phase: i32,
    pub metres: f32,
    pub dir: i32,
    /// Drug key once there is a find.
    pub drug: Option<String>,
}

/// Mutable menu state (`g_open`, `g_cursor` and the throttled health/sniff caches that
/// `menu_draw` keeps in function statics).
#[derive(Clone, Debug)]
pub struct MenuState {
    pub open: bool,
    pub cursor: usize,
    hurt: bool,
    health: f32,
    health_at: u64,
    phase: i32,
    sniff_metres: f32,
    sniff_dir: i32,
    sniff_drug: Option<String>,
    sniff_at: u64,
}

impl Default for MenuState {
    fn default() -> Self {
        Self {
            open: false,
            cursor: 0,
            hurt: false,
            health: 1.0,
            health_at: 0,
            phase: 0,
            sniff_metres: 0.0,
            sniff_dir: 0,
            sniff_drug: None,
            sniff_at: 0,
        }
    }
}

impl MenuState {
    pub fn new() -> Self {
        Self::default()
    }
}

/// Everything the menu calls into: pet runtime state and actions, input edge consumption, the
/// clock and the overlay. Defaults are no-ops so a test or host only overrides what it needs.
pub trait Host {
    fn settings(&self) -> &Settings;
    fn settings_mut(&mut self) -> &mut Settings;
    fn pet_state(&self) -> &PetState;

    /// `config_get().show_hud`, used for `overlay_set_hud_enabled`.
    fn show_hud(&mut self) -> bool {
        crate::config::config_get().show_hud
    }
    /// `GetTickCount64`.
    fn now_ms(&mut self) -> u64 {
        0
    }
    /// `input_take(vk)` for the menu navigation keys.
    fn take_key(&mut self, vk: i32) -> bool {
        let _ = vk;
        false
    }
    fn show_menu(&mut self, on: bool) {
        let _ = on;
    }
    fn set_menu_lines(&mut self, lines: &[String], icons: &[i32], cursor: usize) {
        let _ = (lines, icons, cursor);
    }
    fn set_menu_words(&mut self, title: &str, on_word: &str, off_word: &str) {
        let _ = (title, on_word, off_word);
    }
    fn set_hud_state(&mut self, state: &HudState) {
        let _ = state;
    }
    fn set_hud_enabled(&mut self, on: bool) {
        let _ = on;
    }
    fn set_hud_pos(&mut self, pos: i32) {
        let _ = pos;
    }
    fn toast(&mut self, text: &str) {
        let _ = text;
    }
    /// `pet_dirty() = true`.
    fn mark_dirty(&mut self) {}
    fn pet_save_now(&mut self) {}
    fn pet_toggle_species(&mut self) {}
    fn pet_cycle_breed(&mut self, dir: i32) {
        let _ = dir;
    }
    /// Kept for 0.1.0 host trait implementors; no longer called by the menu (D4 removed the
    /// 16 preset names).
    fn pet_cycle_name(&mut self, dir: i32) {
        let _ = dir;
    }
    /// Opens the free-form rename editor on the active companion (design §3.4).
    fn request_rename(&mut self) {}
    fn pet_look_step(&mut self, dir: i32) {
        let _ = dir;
    }
    /// Bond level and progress of the active companion, `None` when there is none.
    fn pet_bond_state(&mut self) -> Option<(u8, u8)> {
        None
    }
    /// Roster count and capacity shown on the Roster row.
    fn pet_roster_info(&mut self) -> (usize, usize) {
        (0, 1)
    }
    /// Moves the roster selection left (-1) or right (1).
    fn pet_roster_step(&mut self, dir: i32) {
        let _ = dir;
    }
    /// Summons or dismisses the selected roster companion.
    fn pet_roster_activate(&mut self) {}
    /// i18n key of the current seat: `seat_auto`, `seat_front`, `seat_back`, `seat_bed`,
    /// `seat_deck` or `seat_none`.
    fn pet_seat_key(&mut self) -> &'static str {
        "seat_auto"
    }
    /// Cycles the seat choice left (-1) or right (1).
    fn pet_seat_step(&mut self, dir: i32) {
        let _ = dir;
    }
    fn pet_summon_or_dismiss(&mut self) {}
    fn pet_cmd_carry(&mut self) {}
    fn pet_cmd_roam(&mut self) {}
    fn pet_toggle_home(&mut self) {}
    fn pet_apply_invincible(&mut self) {}
    fn pet_at_home(&mut self) -> bool {
        false
    }
    fn pet_defend_state(&mut self) -> i32 {
        0
    }
    fn pet_lethal(&mut self) -> bool {
        false
    }
    fn pet_hurt(&mut self) -> bool {
        false
    }
    fn pet_health_fraction(&mut self) -> f32 {
        1.0
    }
    fn pet_sniff_info(&mut self) -> SniffInfo {
        SniffInfo::default()
    }
}

/// `menu_toggle`: flips the menu open/closed, drops navigation presses made before it opened (or
/// closed), shows or hides the overlay menu and logs.
pub fn menu_toggle(m: &mut MenuState, host: &mut dyn Host) {
    m.open = !m.open;
    for vk in [VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN] {
        let _ = host.take_key(vk);
    }
    host.show_menu(m.open);
    log(&format!("menu: {}", if m.open { "OPEN" } else { "closed" }));
}

/// `menu_open`.
pub fn menu_open(m: &MenuState) -> bool {
    m.open
}

/// `menu_tick`: navigation and actions while the menu is open.
pub fn menu_tick(m: &mut MenuState, host: &mut dyn Host) {
    if !m.open {
        return;
    }
    if host.take_key(VK_UP) {
        let next = (m.cursor + ROW_COUNT - 1) % ROW_COUNT;
        log(&format!("key Up (menu) row {} -> {}", m.cursor, next));
        m.cursor = next;
    }
    if host.take_key(VK_DOWN) {
        let next = (m.cursor + 1) % ROW_COUNT;
        log(&format!("key Down (menu) row {} -> {}", m.cursor, next));
        m.cursor = next;
    }
    let left = host.take_key(VK_LEFT);
    let right_key = host.take_key(VK_RIGHT);
    let enter = host.take_key(VK_RETURN);
    let right = right_key || enter;
    if left {
        log(&format!("key Left (menu) row={}", row_name(m.cursor)));
    }
    if right_key {
        log(&format!("key Right (menu) row={}", row_name(m.cursor)));
    }
    if enter {
        log(&format!("key Enter (menu) row={}", row_name(m.cursor)));
    }
    if !(left || right) {
        return;
    }

    match Row::from_index(m.cursor) {
        Some(Row::Lang) => {
            let next = lang_toggle(host.settings().lang_enum());
            host.settings_mut().set_lang(next);
            host.pet_save_now();
            log(&format!(
                "menu action: lang -> {} (saved)",
                lang_str(host.settings().lang_enum())
            ));
        }
        Some(Row::Species) => {
            let before = host.settings().species_enum();
            host.pet_toggle_species();
            host.mark_dirty();
            let after = host.settings().species_enum();
            log(&format!(
                "menu action: species {} -> {}",
                species_key(before),
                species_key(after)
            ));
        }
        Some(Row::Look) => {
            host.pet_look_step(if left { -1 } else { 1 });
        }
        Some(Row::Breed) => {
            let before = pet_breed(host.pet_state(), host.settings()).id;
            host.pet_cycle_breed(if left { -1 } else { 1 });
            host.mark_dirty();
            let after = pet_breed(host.pet_state(), host.settings()).id;
            log(&format!("menu action: breed {} -> {}", before, after));
        }
        Some(Row::Name) => {
            if enter {
                log("menu action: rename open");
                RENAME_REQUESTED.store(true, Ordering::Release);
                host.request_rename();
            } else {
                log("menu action: name read-only");
            }
        }
        Some(Row::Bond) => {
            if enter {
                let key = match host.pet_bond_state() {
                    Some((0, _)) | None => "tutorial_bond_1",
                    Some((1, _)) => "tutorial_bond_2",
                    Some(_) => "tutorial_bond_3",
                };
                let msg = tr(host.settings().lang_enum(), key).to_string();
                host.toast(&msg);
                log("menu action: bond tutorial");
            } else {
                log("menu action: bond read-only");
            }
        }
        Some(Row::Roster) => {
            if enter {
                log("menu action: roster summon/release");
                host.pet_roster_activate();
            } else {
                let dir = if left { -1 } else { 1 };
                log(&format!("menu action: roster step {dir}"));
                host.pet_roster_step(dir);
            }
        }
        Some(Row::Seat) => {
            let dir = if left { -1 } else { 1 };
            log(&format!("menu action: seat step {dir}"));
            host.pet_seat_step(dir);
        }
        Some(Row::Summon) => {
            if right {
                log("menu action: summon/release");
                host.pet_summon_or_dismiss();
            } else {
                log("menu action: summon ignored (Left)");
            }
        }
        Some(Row::Carry) => {
            if right {
                log("menu action: carry toggle");
                host.pet_cmd_carry();
            } else {
                log("menu action: carry ignored (Left)");
            }
        }
        Some(Row::Roam) => {
            if right {
                log("menu action: roam here");
                host.pet_cmd_roam();
            } else {
                log("menu action: roam ignored (Left)");
            }
        }
        Some(Row::Home) => {
            host.pet_toggle_home();
        }
        Some(Row::Sniff) => {
            let v = !host.settings().sniff;
            host.settings_mut().sniff = v;
            host.mark_dirty();
            log(&format!("menu action: sniff -> {}", i32::from(v)));
        }
        Some(Row::Boot) => {
            let v = !host.settings().spawn_on_boot;
            host.settings_mut().spawn_on_boot = v;
            host.mark_dirty();
            log(&format!("menu action: spawn_on_boot -> {}", i32::from(v)));
        }
        Some(Row::Inv) => {
            let v = !host.settings().invincible;
            host.settings_mut().invincible = v;
            host.pet_apply_invincible();
            host.mark_dirty();
            log(&format!("menu action: invincible -> {}", i32::from(v)));
        }
        Some(Row::Blip) => {
            let v = !host.settings().blip;
            host.settings_mut().blip = v;
            host.mark_dirty();
            log(&format!("menu action: blip -> {}", i32::from(v)));
        }
        Some(Row::HudPos) => {
            let p = {
                let s = host.settings_mut();
                s.hud_pos = (s.hud_pos + if left { 5 } else { 1 }) % 6;
                s.hud_pos
            };
            host.mark_dirty();
            log(&format!("menu action: hud_pos -> {}", p));
        }
        Some(Row::Hud) => {
            let v = !host.settings().hud;
            host.settings_mut().hud = v;
            host.mark_dirty();
            log(&format!("menu action: hud -> {}", i32::from(v)));
        }
        Some(Row::Veh) => {
            let v = !host.settings().vehicle_passenger;
            host.settings_mut().vehicle_passenger = v;
            host.mark_dirty();
            log(&format!("menu action: vehicle_passenger -> {}", i32::from(v)));
        }
        Some(Row::Atk) => {
            let v = !host.settings().attack_enabled;
            host.settings_mut().attack_enabled = v;
            host.mark_dirty();
            log(&format!("menu action: attack_enabled -> {}", i32::from(v)));
        }
        Some(Row::Help) => {
            log("menu action: help row (display only) — F6/Num0/Numpad1-9");
            let msg = tr(host.settings().lang_enum(), "help_keys").to_string();
            host.toast(&msg);
        }
        None => {
            log(&format!("menu action: refused unknown row {}", m.cursor));
        }
    }
}

/// `mode_label`: the status line for a pet state.
pub fn mode_label(lang: Language, st: &PetState) -> &'static str {
    let key = match st.mode {
        Mode::Following => "status_following",
        Mode::Staying => "status_staying",
        Mode::Coming => "status_coming",
        Mode::Roaming => "status_roaming",
        Mode::Attacking => "status_attacking",
        Mode::Vehicle | Mode::EnteringVehicle => "status_vehicle",
        Mode::Carried => "status_carried",
        Mode::Spawning => "status_spawning",
        Mode::Dismissed => "status_dismissed",
    };
    tr(lang, key)
}

/// `pos_key[8] = '0' + hud_pos`, as `menu.cpp` builds the i18n key.
fn hud_pos_key(pos: i32) -> String {
    let mut key = *b"hud_pos_0";
    key[8] = (b'0' as i32 + pos) as u8;
    String::from_utf8_lossy(&key).into_owned()
}

/// Replaces consecutive `%s` placeholders; extra arguments are dropped.
fn fmt_args(fmt: &str, args: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = fmt;
    for a in args {
        match rest.find("%s") {
            Some(p) => {
                out.push_str(&rest[..p]);
                out.push_str(a);
                rest = &rest[p + 2..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// `menu_draw`: fills the menu rows, hands them and the HUD snapshot to the overlay, and
/// refreshes the throttled health/sniff reads.
pub fn menu_draw(m: &mut MenuState, host: &mut dyn Host) {
    let lang = host.settings().lang_enum();
    let species = host.settings().species_enum();
    let mode = host.pet_state().mode;
    let b = pet_breed(host.pet_state(), host.settings());
    let on = tr(lang, "on");
    let off = tr(lang, "off");

    let mut lines: Vec<String> = vec![String::new(); ROW_COUNT];
    let mut icons = [0i32; ROW_COUNT];

    lines[Row::Lang as usize] = tr(lang, "lang_toggle").to_string();
    icons[Row::Lang as usize] = Icon::Lang as i32;
    lines[Row::Species as usize] = species_label(lang, species).to_string();
    icons[Row::Species as usize] = species_icon(species) as i32;
    lines[Row::Breed as usize] = format!("{}: {}", tr(lang, "breed"), breed_label(b, lang_str(lang)));
    icons[Row::Breed as usize] = Icon::Paw as i32;
    let look = if looks::looks_of(b.id).is_empty() {
        crate::wildlife::no_outfit_label(lang).to_string()
    } else {
        looks::look_label(&host.settings().looks, b.id)
    };
    lines[Row::Look as usize] = format!("{}: {}", tr(lang, "look"), look);
    icons[Row::Look as usize] = Icon::Paw as i32;
    lines[Row::Name as usize] = format!(
        "{}: {}",
        tr(lang, "name"),
        pet_name(host.pet_state(), host.settings())
    );
    icons[Row::Name as usize] = Icon::Tag as i32;
    let bond_line = match host.pet_bond_state() {
        None => format!("{}: {}", tr(lang, "bond_row"), tr(lang, "bond_level_0")),
        Some((level, xp)) => {
            let level = level.min(3);
            let level_key = format!("bond_level_{level}");
            let level_name = tr(lang, &level_key);
            let hits = crate::config::config_get().bond_hits_per_level;
            fmt_args(
                tr(lang, "bond_row_fmt"),
                &[&level.to_string(), level_name, &xp.to_string(), &hits.to_string()],
            )
        }
    };
    lines[Row::Bond as usize] = bond_line;
    icons[Row::Bond as usize] = Icon::Paw as i32;
    let (roster_count, roster_max) = host.pet_roster_info();
    lines[Row::Roster as usize] = if roster_count == 0 {
        format!("{}: {}", tr(lang, "roster"), tr(lang, "roster_empty"))
    } else {
        fmt_args(
            tr(lang, "roster_row_fmt"),
            &[&roster_count.to_string(), &roster_max.to_string()],
        )
    };
    icons[Row::Roster as usize] = Icon::Dog as i32;
    let seat_key = host.pet_seat_key();
    lines[Row::Seat as usize] = fmt_args(tr(lang, "seat_row_fmt"), &[tr(lang, seat_key)]);
    icons[Row::Seat as usize] = Icon::Car as i32;
    lines[Row::Summon as usize] = tr(
        lang,
        if mode == Mode::Dismissed { "adopt" } else { "release" },
    )
    .to_string();
    icons[Row::Summon as usize] = Icon::Summon as i32;
    lines[Row::Carry as usize] = tr(lang, "cmd_carry").to_string();
    icons[Row::Carry as usize] = Icon::Carry as i32;
    lines[Row::Roam as usize] = tr(lang, "cmd_roam").to_string();
    icons[Row::Roam as usize] = Icon::Paw as i32;
    let at_home = host.pet_at_home();
    lines[Row::Home as usize] = tr(lang, if at_home { "home_remove" } else { "home_add" }).to_string();
    icons[Row::Home as usize] = Icon::Paw as i32;
    lines[Row::Sniff as usize] = format!(
        "{}: {}",
        tr(lang, "opt_sniff"),
        if host.settings().sniff { on } else { off }
    );
    icons[Row::Sniff as usize] = Icon::Paw as i32;
    lines[Row::Boot as usize] = format!(
        "{}: {}",
        tr(lang, "opt_boot"),
        if host.settings().spawn_on_boot { on } else { off }
    );
    icons[Row::Boot as usize] = Icon::Summon as i32;
    lines[Row::Inv as usize] = format!(
        "{}: {}",
        tr(lang, "opt_invincible"),
        if host.settings().invincible { on } else { off }
    );
    icons[Row::Inv as usize] = Icon::Shield as i32;
    lines[Row::Blip as usize] = format!(
        "{}: {}",
        tr(lang, "opt_blip"),
        if host.settings().blip { on } else { off }
    );
    icons[Row::Blip as usize] = Icon::Blip as i32;
    lines[Row::Hud as usize] = format!(
        "{}: {}",
        tr(lang, "opt_hud"),
        if host.settings().hud { on } else { off }
    );
    icons[Row::Hud as usize] = Icon::Hud as i32;
    let pos_key = hud_pos_key(host.settings().hud_pos);
    lines[Row::HudPos as usize] = format!("{}: {}", tr(lang, "opt_hud_pos"), tr(lang, &pos_key));
    icons[Row::HudPos as usize] = Icon::Hud as i32;
    lines[Row::Veh as usize] = format!(
        "{}: {}",
        tr(lang, "opt_vehicle"),
        if host.settings().vehicle_passenger { on } else { off }
    );
    icons[Row::Veh as usize] = Icon::Car as i32;
    lines[Row::Atk as usize] = format!(
        "{}: {}",
        tr(lang, "opt_attack"),
        if host.settings().attack_enabled { on } else { off }
    );
    icons[Row::Atk as usize] = Icon::Attack as i32;
    lines[Row::Help as usize] = tr(lang, "help_keys").to_string();
    icons[Row::Help as usize] = Icon::Help as i32;

    // Only push full menu content while open so the overlay sizes from real rows.
    if m.open {
        host.set_menu_lines(&lines, &icons, m.cursor);
    }
    host.show_menu(m.open);

    let hud_ok = host.show_hud() && host.settings().hud;
    host.set_hud_enabled(hud_ok);
    let icon = species_icon(species);
    host.set_hud_pos(host.settings().hud_pos);
    host.set_menu_words(tr(lang, "hud_menu_title"), on, off);

    let mut hud = HudState::new();
    if mode != Mode::Dismissed {
        let nm = pet_name(host.pet_state(), host.settings());
        hud.present = true;
        hud.species_icon = icon as i32;
        hud.name = if !nm.is_empty() {
            nm
        } else {
            tr(lang, "hud_default_name").to_string()
        };
        let (hud_mode, mode_key) = match mode {
            Mode::Staying => (HudMode::Staying, "hud_staying"),
            Mode::Coming => (HudMode::Coming, "hud_coming"),
            Mode::Roaming => (HudMode::Roaming, "hud_roaming"),
            Mode::Attacking => (HudMode::Attacking, "hud_attacking"),
            Mode::Vehicle => (HudMode::Vehicle, "hud_vehicle"),
            Mode::EnteringVehicle => (HudMode::EnteringVehicle, "hud_entering"),
            Mode::Carried => (HudMode::Carried, "hud_carried"),
            Mode::Spawning => (HudMode::Spawning, "hud_spawning"),
            _ => (HudMode::Following, "hud_following"),
        };
        hud.mode = hud_mode;
        hud.mode_label = tr(lang, mode_key).to_string();
        let stance = host.pet_defend_state();
        let (hud_stance, stance_key) = if stance == 2 {
            (HudStance::AttacksOff, "hud_attacks_off")
        } else if stance == 1 {
            (HudStance::Passive, "hud_passive")
        } else {
            (HudStance::Defending, "hud_defending")
        };
        hud.stance = hud_stance;
        hud.stance_label = tr(lang, stance_key).to_string();
        hud.lethal = host.pet_lethal();
        hud.tackle_label = tr(lang, if hud.lethal { "hud_lethal" } else { "hud_hold" }).to_string();

        let now = host.now_ms();
        if now.saturating_sub(m.health_at) > 100 {
            m.health_at = now;
            m.hurt = host.pet_hurt();
            m.health = host.pet_health_fraction();
        }
        hud.hurt = m.hurt;
        hud.hurt_label = tr(lang, "hud_hurt").to_string();
        hud.health = m.health;

        if now.saturating_sub(m.sniff_at) > 300 {
            m.sniff_at = now;
            let info = host.pet_sniff_info();
            m.phase = info.phase;
            m.sniff_metres = info.metres;
            m.sniff_dir = info.dir;
            m.sniff_drug = info.drug;
        }
        if m.phase > 0 {
            let (sniff, sniff_key) = if m.phase == 1 {
                (HudSniff::Searching, "hud_searching")
            } else if m.phase == 3 {
                (HudSniff::Found, "hud_found")
            } else {
                (HudSniff::Going, "hud_scent")
            };
            hud.sniff = sniff;
            hud.sniff_label = tr(lang, sniff_key).to_string();
            hud.sniff_m = m.sniff_metres;
            hud.sniff_dir = if m.sniff_dir == 1 {
                HudDir::Behind
            } else if m.sniff_dir == 2 {
                HudDir::Left
            } else if m.sniff_dir == 3 {
                HudDir::Right
            } else {
                HudDir::Ahead
            };
            if let Some(drug) = m.sniff_drug.as_deref() {
                hud.drug = drug_display(drug, lang == Language::Zh);
            }
        }
    }
    host.set_hud_state(&hud);
}

// ---------------------------------------------------------------------------
// L1 dual-protagonist floating context interaction menu (skeleton + data assembly)
//
// Target is the compact floating context panel used for "give gun / give bag / let the
// other protagonist drive", NOT the bottom-right character-switch wheel. The pet avatar and
// its options are nested under the other protagonist entry; native actions are untouched.
// supplies only state/data assembly and logging; implements rendering and T10-A.
// ---------------------------------------------------------------------------

/// Other protagonist visible on screen. `None` means single-protagonist play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartnerCharacter {
    Lucia,
    Jason,
    None,
}

impl PartnerCharacter {
    pub fn as_str(self) -> &'static str {
        match self {
            PartnerCharacter::Lucia => "lucia",
            PartnerCharacter::Jason => "jason",
            PartnerCharacter::None => "none",
        }
    }
}

/// Avatar source for the nested pet row (native HUD icon or procedural breed emblem).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetAvatarSource {
    Native,
    Procedural,
}

impl PetAvatarSource {
    pub fn as_str(self) -> &'static str {
        match self {
            PetAvatarSource::Native => "native",
            PetAvatarSource::Procedural => "procedural",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PetAvatar {
    pub source: PetAvatarSource,
    pub name: String,
    pub uid: String,
}

/// Screen-projection anchor near the other protagonist's floating context entry.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub x: f32,
    pub y: f32,
    pub visible: bool,
}

/// One nested pet interaction option. `key` is the stable row id, `action` the dispatch target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetRow {
    pub key: &'static str,
    pub action: &'static str,
    pub nested_under_partner: bool,
}

/// Declarative pet option list nested under the other protagonist entry (§3.6).
pub const INTERACTION_PET_ROWS: &[PetRow] = &[
    PetRow { key: "summon", action: "pet_summon_or_release", nested_under_partner: true },
    PetRow { key: "follow", action: "pet_cmd_follow", nested_under_partner: true },
    PetRow { key: "stable", action: "pet_stable", nested_under_partner: true },
    PetRow { key: "play", action: "pet_play", nested_under_partner: true },
    PetRow { key: "handover_weapon", action: "interact_handover_weapon", nested_under_partner: true },
    PetRow { key: "carry_bag", action: "interact_carry_bag", nested_under_partner: true },
    PetRow { key: "contraband_bring", action: "interact_contraband_bring", nested_under_partner: true },
    PetRow { key: "rename", action: "pet_rename", nested_under_partner: true },
    PetRow { key: "outfit", action: "pet_outfit_preview", nested_under_partner: true },
    PetRow { key: "release", action: "pet_release", nested_under_partner: true },
];

/// Assembled L1 state. Pet ownership stays with the current player's `active_uid` (D7);
/// "under the other protagonist" is menu hierarchy and anchor position only.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionMenuState {
    pub partner_present: bool,
    pub partner_character: PartnerCharacter,
    pub pet_avatar: Option<PetAvatar>,
    pub pet_rows: Vec<PetRow>,
    pub anchor: Anchor,
}

/// Assemble the floating interaction menu data. Returns `None` when there is no active pet
/// (so single-protagonist play never shows an empty partner placeholder).
pub fn assemble_interaction_menu(
    partner_present: bool,
    partner_character: PartnerCharacter,
    pet_name: &str,
    uid: &str,
    avatar_source: PetAvatarSource,
    anchor: Anchor,
) -> Option<InteractionMenuState> {
    let partner = if partner_present {
        if partner_character == PartnerCharacter::None {
            return None;
        }
        partner_character
    } else {
        PartnerCharacter::None
    };
    if pet_name.is_empty() || uid.is_empty() {
        return None;
    }
    let pet_avatar = Some(PetAvatar {
        source: avatar_source,
        name: pet_name.to_string(),
        uid: uid.to_string(),
    });
    let pet_rows = INTERACTION_PET_ROWS
        .iter()
        .map(|r| PetRow { nested_under_partner: partner_present, ..*r })
        .collect();
    Some(InteractionMenuState {
        partner_present,
        partner_character: partner,
        pet_avatar,
        pet_rows,
        anchor: Anchor { visible: anchor.visible, ..anchor },
    })
}

/// Exact skeleton log line required by §3.6.
pub fn interaction_menu_open_log(state: &InteractionMenuState) -> String {
    let (pet, uid) = match &state.pet_avatar {
        Some(a) => (a.name.as_str(), a.uid.as_str()),
        None => ("none", "none"),
    };
    format!(
        "interact_menu: open partner_present={} partner={} pet={} uid={}",
        if state.partner_present { 1 } else { 0 },
        state.partner_character.as_str(),
        pet,
        uid
    )
}

pub fn interaction_menu_select_log(row: &PetRow) -> String {
    format!("interact_menu: select row={} action={}", row.key, row.action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::breeds::breed_next_available;
    use crate::looks::look_step;

    struct Fake {
        settings: Settings,
        state: PetState,
        calls: Vec<String>,
        dirty: usize,
        saved: usize,
        toasts: Vec<String>,
        menu_shown: Vec<bool>,
        menu_lines: Option<(Vec<String>, Vec<i32>, usize)>,
        menu_words: Option<(String, String, String)>,
        hud_states: Vec<HudState>,
        hud_enabled: Vec<bool>,
        hud_pos: Vec<i32>,
        pending: Vec<i32>,
        probed: Vec<i32>,
        now: u64,
        show_hud: bool,
        at_home: bool,
        defend_state: i32,
        lethal: bool,
        hurt: bool,
        health_fraction: f32,
        sniff: SniffInfo,
        sniff_calls: usize,
        hurt_calls: usize,
        bond: Option<(u8, u8)>,
        roster: (usize, usize),
        seat_key: &'static str,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                settings: Settings::default(),
                state: PetState {
                    breed_idx: 36,
                    name_idx: 0,
                    mode: Mode::Dismissed,
                },
                calls: Vec::new(),
                dirty: 0,
                saved: 0,
                toasts: Vec::new(),
                menu_shown: Vec::new(),
                menu_lines: None,
                menu_words: None,
                hud_states: Vec::new(),
                hud_enabled: Vec::new(),
                hud_pos: Vec::new(),
                pending: Vec::new(),
                probed: Vec::new(),
                now: 1000,
                show_hud: true,
                at_home: false,
                defend_state: 0,
                lethal: true,
                hurt: false,
                health_fraction: 1.0,
                sniff: SniffInfo::default(),
                sniff_calls: 0,
                hurt_calls: 0,
                bond: None,
                roster: (1, 1),
                seat_key: "seat_auto",
            }
        }

        fn press(&mut self, vk: i32) {
            self.pending.push(vk);
        }
    }

    impl Host for Fake {
        fn settings(&self) -> &Settings {
            &self.settings
        }
        fn settings_mut(&mut self) -> &mut Settings {
            &mut self.settings
        }
        fn pet_state(&self) -> &PetState {
            &self.state
        }
        fn show_hud(&mut self) -> bool {
            self.show_hud
        }
        fn now_ms(&mut self) -> u64 {
            self.now
        }
        fn take_key(&mut self, vk: i32) -> bool {
            self.probed.push(vk);
            if let Some(i) = self.pending.iter().position(|&k| k == vk) {
                self.pending.remove(i);
                true
            } else {
                false
            }
        }
        fn show_menu(&mut self, on: bool) {
            self.menu_shown.push(on);
        }
        fn set_menu_lines(&mut self, lines: &[String], icons: &[i32], cursor: usize) {
            self.menu_lines = Some((lines.to_vec(), icons.to_vec(), cursor));
        }
        fn set_menu_words(&mut self, title: &str, on_word: &str, off_word: &str) {
            self.menu_words = Some((title.to_string(), on_word.to_string(), off_word.to_string()));
        }
        fn set_hud_state(&mut self, state: &HudState) {
            self.hud_states.push(state.clone());
        }
        fn set_hud_enabled(&mut self, on: bool) {
            self.hud_enabled.push(on);
        }
        fn set_hud_pos(&mut self, pos: i32) {
            self.hud_pos.push(pos);
        }
        fn toast(&mut self, text: &str) {
            self.toasts.push(text.to_string());
        }
        fn mark_dirty(&mut self) {
            self.dirty += 1;
        }
        fn pet_save_now(&mut self) {
            self.saved += 1;
        }
        fn pet_toggle_species(&mut self) {
            self.calls.push("toggle_species".into());
            let next = match self.settings.species_enum() {
                Species::Dog => Species::Cat,
                Species::Cat => Species::Alligator,
                Species::Alligator => Species::Wildlife,
                Species::Wildlife => Species::Dog,
            };
            self.settings.set_species(next);
            self.state.breed_idx = 0;
            let _ = breed_next_available(next, &mut self.state.breed_idx, 0);
            let list = breeds_for(next);
            self.settings.breed_id = list[self.state.breed_idx % list.len()].id.to_string();
        }
        fn pet_cycle_breed(&mut self, dir: i32) {
            self.calls.push(format!("cycle_breed:{dir}"));
            let sp = self.settings.species_enum();
            if breed_next_available(sp, &mut self.state.breed_idx, dir) {
                let list = breeds_for(sp);
                self.settings.breed_id = list[self.state.breed_idx % list.len()].id.to_string();
            }
        }
        fn request_rename(&mut self) {
            self.calls.push("rename_open".into());
        }
        fn pet_bond_state(&mut self) -> Option<(u8, u8)> {
            self.bond
        }
        fn pet_roster_info(&mut self) -> (usize, usize) {
            self.roster
        }
        fn pet_roster_step(&mut self, dir: i32) {
            self.calls.push(format!("roster_step:{dir}"));
        }
        fn pet_roster_activate(&mut self) {
            self.calls.push("roster_activate".into());
        }
        fn pet_seat_key(&mut self) -> &'static str {
            self.seat_key
        }
        fn pet_seat_step(&mut self, dir: i32) {
            self.calls.push(format!("seat_step:{dir}"));
        }
        fn pet_look_step(&mut self, dir: i32) {
            self.calls.push(format!("look_step:{dir}"));
            let breed = pet_breed(&self.state, &self.settings).id;
            look_step(&mut self.settings.looks, breed, dir);
        }
        fn pet_summon_or_dismiss(&mut self) {
            self.calls.push("summon_or_dismiss".into());
        }
        fn pet_cmd_carry(&mut self) {
            self.calls.push("cmd_carry".into());
        }
        fn pet_cmd_roam(&mut self) {
            self.calls.push("cmd_roam".into());
        }
        fn pet_toggle_home(&mut self) {
            self.calls.push("toggle_home".into());
            self.at_home = !self.at_home;
        }
        fn pet_apply_invincible(&mut self) {
            self.calls
                .push(format!("apply_invincible:{}", self.settings.invincible));
        }
        fn pet_at_home(&mut self) -> bool {
            self.at_home
        }
        fn pet_defend_state(&mut self) -> i32 {
            self.defend_state
        }
        fn pet_lethal(&mut self) -> bool {
            self.lethal
        }
        fn pet_hurt(&mut self) -> bool {
            self.hurt_calls += 1;
            self.hurt
        }
        fn pet_health_fraction(&mut self) -> f32 {
            self.health_fraction
        }
        fn pet_sniff_info(&mut self) -> SniffInfo {
            self.sniff_calls += 1;
            self.sniff.clone()
        }
    }

    fn tick_key(m: &mut MenuState, f: &mut Fake, vk: i32) {
        f.press(vk);
        menu_tick(m, f);
    }

    #[test]
    fn toggle_flips_open_clears_nav_keys_and_calls_overlay() {
        let mut m = MenuState::new();
        let mut f = Fake::new();
        assert!(!menu_open(&m));
        menu_toggle(&mut m, &mut f);
        assert!(menu_open(&m));
        assert_eq!(f.menu_shown, vec![true]);
        assert_eq!(f.probed, vec![VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN]);
        f.probed.clear();
        menu_toggle(&mut m, &mut f);
        assert!(!menu_open(&m));
        assert_eq!(f.menu_shown, vec![true, false]);
        assert_eq!(f.probed, vec![VK_UP, VK_DOWN, VK_LEFT, VK_RIGHT, VK_RETURN]);
    }

    #[test]
    fn navigation_wraps_and_ignored_when_closed() {
        let mut m = MenuState::new();
        let mut f = Fake::new();
        f.press(VK_UP);
        menu_tick(&mut m, &mut f);
        assert_eq!(m.cursor, 0, "closed menu takes no keys");
        assert!(f.probed.is_empty());
        f.pending.clear();

        m.open = true;
        tick_key(&mut m, &mut f, VK_UP);
        assert_eq!(m.cursor, ROW_COUNT - 1);
        tick_key(&mut m, &mut f, VK_UP);
        assert_eq!(m.cursor, ROW_COUNT - 2);
        tick_key(&mut m, &mut f, VK_DOWN);
        assert_eq!(m.cursor, ROW_COUNT - 1);
        tick_key(&mut m, &mut f, VK_DOWN);
        assert_eq!(m.cursor, 0);

        // Up then Down in the same tick lands back on the start row.
        f.press(VK_UP);
        f.press(VK_DOWN);
        menu_tick(&mut m, &mut f);
        assert_eq!(m.cursor, 0);
    }

    #[test]
    fn toggle_rows_change_settings_and_mark_dirty() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();
        assert_eq!(f.settings.lang, "en");
        m.cursor = Row::Lang as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.settings.lang, "zh");
        assert_eq!(f.saved, 1);
        assert_eq!(f.dirty, 0, "language saves immediately, not via dirty");
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.settings.lang, "en");
        assert_eq!(f.saved, 2);

        let rows = [
            (Row::Sniff, "sniff"),
            (Row::Boot, "spawn_on_boot"),
            (Row::Inv, "invincible"),
            (Row::Blip, "blip"),
            (Row::Hud, "hud"),
            (Row::Veh, "vehicle_passenger"),
            (Row::Atk, "attack_enabled"),
        ];
        let mut expected_dirty = 0;
        for (row, name) in rows {
            m.cursor = row as usize;
            let before = f.settings.clone();
            tick_key(&mut m, &mut f, VK_RIGHT);
            expected_dirty += 1;
            assert_eq!(f.dirty, expected_dirty, "{name}");
            match row {
                Row::Sniff => assert!(!f.settings.sniff && before.sniff),
                Row::Boot => assert!(!f.settings.spawn_on_boot && before.spawn_on_boot),
                Row::Inv => {
                    assert!(!f.settings.invincible && before.invincible);
                    assert_eq!(f.calls.last().map(String::as_str), Some("apply_invincible:false"));
                }
                Row::Blip => assert!(!f.settings.blip && before.blip),
                Row::Hud => assert!(!f.settings.hud && before.hud),
                Row::Veh => assert!(!f.settings.vehicle_passenger && before.vehicle_passenger),
                Row::Atk => assert!(!f.settings.attack_enabled && before.attack_enabled),
                _ => unreachable!(),
            }
        }

        // Left also toggles option rows (only Summon/Carry/Roam ignore it).
        m.cursor = Row::Sniff as usize;
        tick_key(&mut m, &mut f, VK_LEFT);
        assert!(f.settings.sniff);

        // HUD position: right adds 1, left adds 5 (mod 6).
        m.cursor = Row::HudPos as usize;
        f.settings.hud_pos = 5;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.settings.hud_pos, 0);
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.settings.hud_pos, 5);
        f.settings.hud_pos = 1;
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.settings.hud_pos, 0);
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.settings.hud_pos, 1);
    }

    #[test]
    fn cycle_rows_pass_direction_and_update_state() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();

        // Look: no dirty mark here (pet.cpp's pet_look_step sets it).
        m.cursor = Row::Look as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("look_step:1"));
        assert_eq!(f.settings.looks, "crm_dog_shepherdgerman_m_00=14A6042A");
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.last().map(String::as_str), Some("look_step:-1"));
        assert_eq!(f.settings.looks, "crm_dog_shepherdgerman_m_00=FA08FA65");
        assert_eq!(f.dirty, 0);

        // Breed: right moves to the next breed, left back.
        m.cursor = Row::Breed as usize;
        let first = f.settings.breed_id.clone();
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("cycle_breed:1"));
        assert_ne!(f.settings.breed_id, first);
        let second = f.settings.breed_id.clone();
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.last().map(String::as_str), Some("cycle_breed:-1"));
        assert_eq!(f.settings.breed_id, first);
        assert_eq!(f.dirty, 2);
        assert_ne!(first, second);

        // Name: no 16 preset cycle; Enter opens the free-form rename editor, Left is read-only.
        m.cursor = Row::Name as usize;
        f.settings.name = "小黑".into();
        assert_eq!(pet_name(&f.state, &f.settings), "小黑");
        let calls_before = f.calls.len();
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.len(), calls_before, "left never cycles names");
        assert_eq!(f.settings.name, "小黑");
        assert_eq!(f.dirty, 2);
        tick_key(&mut m, &mut f, VK_RETURN);
        assert_eq!(f.calls.last().map(String::as_str), Some("rename_open"));
        assert_eq!(f.settings.name, "小黑");
        assert_eq!(f.dirty, 2);

        // Species: dog -> cat; breed_idx restarts at 0 and takes the first available cat.
        m.cursor = Row::Species as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("toggle_species"));
        assert_eq!(f.settings.species, "cat");
        assert_eq!(f.settings.breed_id, breeds_for(Species::Cat)[0].id);
        assert_eq!(f.dirty, 3);
    }

    #[test]
    fn action_rows_dispatch_and_left_is_ignored_where_cpp_ignores_it() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();
        let base = f.calls.len();

        for row in [Row::Summon, Row::Carry, Row::Roam] {
            m.cursor = row as usize;
            tick_key(&mut m, &mut f, VK_LEFT);
            assert_eq!(f.calls.len(), base, "left ignored for {}", row_name(row as usize));
        }

        m.cursor = Row::Summon as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("summon_or_dismiss"));
        tick_key(&mut m, &mut f, VK_RETURN);
        assert_eq!(f.calls.len(), base + 2, "Enter also takes the right path");

        m.cursor = Row::Carry as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("cmd_carry"));
        assert_eq!(f.calls.len(), base + 3);

        m.cursor = Row::Roam as usize;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("cmd_roam"));
        assert_eq!(f.calls.len(), base + 4);

        // Home toggles on either key.
        m.cursor = Row::Home as usize;
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.last().map(String::as_str), Some("toggle_home"));
        assert!(f.at_home);
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.len(), base + 6);
        assert!(!f.at_home);

        // Help only toasts the key list.
        m.cursor = Row::Help as usize;
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.len(), base + 6);
        assert_eq!(
            f.toasts.last().map(String::as_str),
            Some("F6 menu | E/X interact | Num0 summon | N1-9 commands | language: menu")
        );
        f.settings.lang = "zh".into();
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(
            f.toasts.last().map(String::as_str),
            Some("F6 菜单 | E/X 互动/羁绊 | 小键盘0 召唤/解散 | 小键盘1-9 指令 | 语言：菜单")
        );

        // Unknown row is refused and changes nothing.
        let before = f.dirty;
        let calls = f.calls.len();
        let toasts = f.toasts.len();
        m.cursor = 99;
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!((f.dirty, f.calls.len(), f.toasts.len()), (before, calls, toasts));
    }

    #[test]
    fn draw_builds_menu_lines_icons_words_and_enables_hud() {
        let mut m = MenuState::new();
        let mut f = Fake::new();
        f.settings.looks = "crm_dog_shepherdgerman_m_00=14A6042A".into();

        // Closed: full rows are not pushed, but show_menu(false) and HUD words still are.
        menu_draw(&mut m, &mut f);
        assert!(f.menu_lines.is_none());
        assert_eq!(f.menu_shown, vec![false]);
        assert_eq!(
            f.menu_words,
            Some(("COMPANION PETS".into(), "On".into(), "Off".into()))
        );
        assert_eq!(f.hud_enabled, vec![true]);
        assert_eq!(f.hud_pos, vec![5]);

        // Open: rows and icons in the C++ enum order.
        m.open = true;
        m.cursor = 3;
        menu_draw(&mut m, &mut f);
        assert_eq!(f.menu_shown, vec![false, true]);
        let (lines, icons, cursor) = f.menu_lines.clone().expect("menu lines pushed");
        assert_eq!(cursor, 3);
        assert_eq!(lines.len(), ROW_COUNT);
        assert_eq!(
            lines,
            vec![
                "Language: English".to_string(),
                "Dog".to_string(),
                "Breed: German Shepherd".to_string(),
                "Look: 1 / 10".to_string(),
                "Name: Chop".to_string(),
                "Bond: Unbonded".to_string(),
                "Companions: 1/1".to_string(),
                "Seat: Auto".to_string(),
                "Adopt / Summon".to_string(),
                "Pick up / put down".to_string(),
                "Roam here".to_string(),
                "Make this a home".to_string(),
                "Sniff out drugs: On".to_string(),
                "Spawn on boot: On".to_string(),
                "Invincibility: On".to_string(),
                "Map blip: On".to_string(),
                "Show HUD: On".to_string(),
                "HUD position: beside the minimap".to_string(),
                "Vehicle passenger: On".to_string(),
                "Attack command: On".to_string(),
                "F6 menu | E/X interact | Num0 summon | N1-9 commands | language: menu".to_string(),
            ]
        );
        assert_eq!(
            icons,
            vec![14, 2, 1, 1, 4, 1, 2, 11, 5, 6, 1, 1, 1, 5, 8, 9, 10, 10, 11, 12, 13]
        );

        // ShowHud=0 from the config turns the HUD off even when the setting is on.
        f.show_hud = false;
        menu_draw(&mut m, &mut f);
        assert_eq!(f.hud_enabled.last(), Some(&false));
        f.show_hud = true;
        f.settings.hud = false;
        menu_draw(&mut m, &mut f);
        assert_eq!(f.hud_enabled.last(), Some(&false));
        assert!(f.menu_lines.as_ref().unwrap().0[Row::Hud as usize].ends_with(": Off"));
    }

    #[test]
    fn seat_row_shows_all_seat_labels_and_dispatches_both_directions() {
        let mut m = MenuState::new();
        m.open = true;
        m.cursor = Row::Seat as usize;
        let mut f = Fake::new();

        f.seat_key = "seat_deck";
        menu_draw(&mut m, &mut f);
        assert_eq!(f.menu_lines.as_ref().unwrap().0[Row::Seat as usize], "Seat: Deck");
        f.seat_key = "seat_none";
        menu_draw(&mut m, &mut f);
        assert_eq!(f.menu_lines.as_ref().unwrap().0[Row::Seat as usize], "Seat: No seat");

        f.settings.lang = "zh".into();
        f.seat_key = "seat_deck";
        menu_draw(&mut m, &mut f);
        assert_eq!(f.menu_lines.as_ref().unwrap().0[Row::Seat as usize], "乘车位置：甲板");
        f.seat_key = "seat_none";
        menu_draw(&mut m, &mut f);
        assert_eq!(f.menu_lines.as_ref().unwrap().0[Row::Seat as usize], "乘车位置：不乘车");

        // Left and Right (Enter counts as Right) both step the seat through the host.
        tick_key(&mut m, &mut f, VK_RIGHT);
        assert_eq!(f.calls.last().map(String::as_str), Some("seat_step:1"));
        tick_key(&mut m, &mut f, VK_LEFT);
        assert_eq!(f.calls.last().map(String::as_str), Some("seat_step:-1"));
        tick_key(&mut m, &mut f, VK_RETURN);
        assert_eq!(f.calls.last().map(String::as_str), Some("seat_step:1"));
    }

    #[test]
    fn draw_localized_rows_and_dynamic_labels() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();
        f.settings.lang = "zh".into();
        f.settings.species = "cat".into();
        f.state.breed_idx = 1;
        f.state.mode = Mode::Following;
        f.settings.hud_pos = 3;
        f.settings.sniff = false;
        f.settings.blip = false;
        f.at_home = true;
        menu_draw(&mut m, &mut f);
        let (lines, icons, _) = f.menu_lines.clone().unwrap();
        assert_eq!(lines[Row::Lang as usize], "语言：中文");
        assert_eq!(lines[Row::Species as usize], "猫");
        assert_eq!(lines[Row::Breed as usize], "品种: 美国短毛猫");
        assert_eq!(lines[Row::Name as usize], "名字: Chop");
        assert_eq!(lines[Row::Summon as usize], "放生");
        assert_eq!(lines[Row::Home as usize], "取消这里的家");
        assert_eq!(lines[Row::Sniff as usize], "嗅探毒品: 关");
        assert_eq!(lines[Row::HudPos as usize], "HUD 位置: 右下");
        assert_eq!(lines[Row::Blip as usize], "地图标记: 关");
        assert_eq!(icons[Row::Species as usize], Icon::Cat as i32);

        // Dismissed pet: the row offers Adopt / Summon; alligator gets its own icon.
        f.state.mode = Mode::Dismissed;
        f.settings.species = "alligator".into();
        f.state.breed_idx = 0;
        f.settings.lang = "en".into();
        menu_draw(&mut m, &mut f);
        let (lines, icons, _) = f.menu_lines.clone().unwrap();
        assert_eq!(lines[Row::Summon as usize], "Adopt / Summon");
        assert_eq!(lines[Row::Species as usize], "Alligator");
        assert_eq!(lines[Row::Home as usize], "Remove this home");
        assert_eq!(icons[Row::Species as usize], Icon::Alligator as i32);
        assert_eq!(icons[Row::HudPos as usize], Icon::Hud as i32);
    }

    #[test]
    fn draw_fills_hud_snapshot_for_pet_states() {
        let mut m = MenuState::new();
        let mut f = Fake::new();
        f.settings.lang = "zh".into();
        f.settings.name = "小黑".into();
        f.state.mode = Mode::Following;
        f.defend_state = 2;
        f.lethal = false;
        f.hurt = true;
        f.health_fraction = 0.4;
        f.sniff = SniffInfo {
            phase: 3,
            metres: 12.5,
            dir: 2,
            drug: Some("weed".into()),
        };
        f.now = 1000;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert!(hud.present);
        assert_eq!(hud.species_icon, Icon::Dog as i32);
        assert_eq!(hud.name, "小黑");
        assert_eq!(hud.mode, HudMode::Following);
        assert_eq!(hud.mode_label, "跟随");
        assert_eq!(hud.stance, HudStance::AttacksOff);
        assert_eq!(hud.stance_label, "不攻击");
        assert!(!hud.lethal);
        assert_eq!(hud.tackle_label, "擒抱");
        assert!(hud.hurt);
        assert_eq!(hud.hurt_label, "受伤");
        assert_eq!(hud.health, 0.4);
        assert_eq!(hud.sniff, HudSniff::Found);
        assert_eq!(hud.sniff_label, "找到了");
        assert_eq!(hud.sniff_m, 12.5);
        assert_eq!(hud.sniff_dir, HudDir::Left);
        assert_eq!(hud.drug, "大麻");

        // English drug key stays as-is and modes map to their HUD labels.
        f.settings.lang = "en".into();
        f.defend_state = 1;
        f.lethal = true;
        f.sniff = SniffInfo {
            phase: 2,
            metres: 3.0,
            dir: 1,
            drug: Some("cocaine".into()),
        };
        f.now = 2000;
        f.state.mode = Mode::Carried;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert_eq!(hud.mode, HudMode::Carried);
        assert_eq!(hud.mode_label, "CARRIED");
        assert_eq!(hud.stance, HudStance::Passive);
        assert_eq!(hud.stance_label, "PASSIVE");
        assert_eq!(hud.tackle_label, "LETHAL");
        assert_eq!(hud.sniff, HudSniff::Going);
        assert_eq!(hud.sniff_label, "ON A SCENT");
        assert_eq!(hud.sniff_dir, HudDir::Behind);
        assert_eq!(hud.drug, "cocaine");

        let modes = [
            (Mode::Staying, HudMode::Staying, "STAYING"),
            (Mode::Coming, HudMode::Coming, "COMING"),
            (Mode::Roaming, HudMode::Roaming, "ROAMING"),
            (Mode::Attacking, HudMode::Attacking, "ATTACKING"),
            (Mode::Vehicle, HudMode::Vehicle, "IN VEHICLE"),
            (Mode::EnteringVehicle, HudMode::EnteringVehicle, "ENTERING VEHICLE"),
            (Mode::Spawning, HudMode::Spawning, "SPAWNING…"),
        ];
        for (mode, want_mode, want_label) in modes {
            f.state.mode = mode;
            f.now += 1000;
            menu_draw(&mut m, &mut f);
            let hud = f.hud_states.last().unwrap();
            assert_eq!(hud.mode, want_mode);
            assert_eq!(hud.mode_label, want_label);
        }

        // A dismissed pet: absent snapshot, no health/sniff reads.
        f.state.mode = Mode::Dismissed;
        let hurt_before = f.hurt_calls;
        let sniff_before = f.sniff_calls;
        f.now += 1000;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert!(!hud.present);
        assert_eq!(hud.health, 1.0);
        assert_eq!(hud.name, "");
        assert_eq!(hud.sniff, HudSniff::None);
        assert_eq!(f.hurt_calls, hurt_before);
        assert_eq!(f.sniff_calls, sniff_before);
    }

    #[test]
    fn draw_throttles_health_at_100ms_and_sniff_at_300ms() {
        let mut m = MenuState::new();
        let mut f = Fake::new();
        f.state.mode = Mode::Following;
        f.now = 1000;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert!(!hud.hurt);
        assert_eq!(hud.health, 1.0);
        assert_eq!((f.hurt_calls, f.sniff_calls), (1, 1));

        // Changed values but inside both windows: the cached values stay.
        f.hurt = true;
        f.health_fraction = 0.5;
        f.sniff = SniffInfo { phase: 1, metres: 5.0, dir: 3, drug: None };
        f.now = 1100; // 100 ms since read: not > 100
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert!(!hud.hurt);
        assert_eq!(hud.health, 1.0);
        assert_eq!(hud.sniff, HudSniff::None);
        assert_eq!((f.hurt_calls, f.sniff_calls), (1, 1));

        // 101 ms since the health read, 101 ms since the sniff read: health refreshes, sniff does not.
        f.now = 1101;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert!(hud.hurt);
        assert_eq!(hud.health, 0.5);
        assert_eq!(hud.sniff, HudSniff::None);
        assert_eq!((f.hurt_calls, f.sniff_calls), (2, 1));

        // 301 ms since the sniff read: sniff refreshes now.
        f.now = 1301;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert_eq!(hud.sniff, HudSniff::Searching);
        assert_eq!(hud.sniff_label, "SEARCHING");
        assert_eq!(hud.sniff_m, 5.0);
        assert_eq!(hud.sniff_dir, HudDir::Right);
        assert_eq!(hud.drug, "");
        assert!(f.sniff_calls >= 2);

        // Sniff goes quiet: the fresh snapshot has no scent at all.
        f.sniff = SniffInfo::default();
        f.now = 2000;
        menu_draw(&mut m, &mut f);
        let hud = f.hud_states.last().unwrap();
        assert_eq!(hud.sniff, HudSniff::None);
        assert_eq!(hud.sniff_m, 0.0);
        assert_eq!(hud.sniff_dir, HudDir::Ahead);
    }

    #[test]
    fn wildlife_species_rows_draw_without_outfits() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();
        f.settings.lang = "en".into();
        f.settings.species = "wildlife".into();
        f.settings.breed_id = crate::breeds::breed_default_wildlife().id.to_string();
        f.state.breed_idx = 0;
        f.state.mode = Mode::Following;
        menu_draw(&mut m, &mut f);
        let (lines, icons, _) = f.menu_lines.clone().unwrap();
        assert_eq!(lines[Row::Species as usize], "Wildlife");
        assert_eq!(icons[Row::Species as usize], Icon::Wildlife as i32);
        assert_eq!(lines[Row::Breed as usize], "Breed: American Black Bear");
        assert_eq!(lines[Row::Look as usize], "Look: none available");
        assert_eq!(icons[Row::Look as usize], Icon::Paw as i32);

        f.settings.lang = "zh".into();
        menu_draw(&mut m, &mut f);
        let (lines, _, _) = f.menu_lines.clone().unwrap();
        assert_eq!(lines[Row::Species as usize], "野生动物");
        assert_eq!(lines[Row::Look as usize], "外观: 无可用外观");
        assert_eq!(f.hud_states.last().unwrap().species_icon, Icon::Wildlife as i32);

        // Every row renders for a wildlife pet without panicking.
        for row in 0..ROW_COUNT {
            m.cursor = row;
            menu_draw(&mut m, &mut f);
        }
    }

    #[test]
    fn species_toggle_cycles_through_wildlife() {
        let mut m = MenuState::new();
        m.open = true;
        let mut f = Fake::new();
        f.settings.species = "alligator".into();
        m.cursor = Row::Species as usize;
        let expected = [
            ("wildlife", breeds_for(Species::Wildlife)[0].id),
            ("dog", breeds_for(Species::Dog)[0].id),
            ("cat", breeds_for(Species::Cat)[0].id),
            ("alligator", breeds_for(Species::Alligator)[0].id),
        ];
        for (species, breed) in expected {
            tick_key(&mut m, &mut f, VK_RIGHT);
            assert_eq!(f.settings.species, species);
            assert_eq!(f.settings.breed_id, breed);
        }
    }

    #[test]
    fn name_row_enter_signals_rename_entry_but_left_does_not() {
        let _ = take_rename_request();
        let mut m = MenuState::new();
        m.open = true;
        m.cursor = Row::Name as usize;
        let mut f = Fake::new();
        tick_key(&mut m, &mut f, VK_LEFT);
        assert!(!take_rename_request(), "left never opens the editor");
        tick_key(&mut m, &mut f, VK_RETURN);
        assert_eq!(f.calls.last().map(String::as_str), Some("rename_open"));
        assert!(take_rename_request(), "Enter signals the rename editor");
        assert!(!take_rename_request(), "signal is one-shot");
    }

    #[test]
    fn helpers_match_cpp_tables() {
        let names = [
            "lang", "species", "breed", "look", "name", "bond", "roster", "seat", "summon",
            "carry", "roam", "home", "sniff", "spawn_on_boot", "invincible", "blip", "hud",
            "hud_pos", "vehicle", "attack", "help",
        ];
        for (i, want) in names.iter().enumerate() {
            assert_eq!(row_name(i), *want);
            assert_eq!(Row::from_index(i), Some(Row::from_index(i).unwrap()));
            assert_eq!(Row::from_index(i).unwrap() as usize, i);
        }
        assert_eq!(row_name(ROW_COUNT), "?");
        assert_eq!(row_name(99), "?");
        assert_eq!(Row::from_index(ROW_COUNT), None);

        assert_eq!(species_icon(Species::Dog), Icon::Dog);
        assert_eq!(species_icon(Species::Cat), Icon::Cat);
        assert_eq!(species_icon(Species::Alligator), Icon::Alligator);
        assert_eq!(species_label(Language::En, Species::Dog), "Dog");
        assert_eq!(species_label(Language::En, Species::Cat), "Cat");
        assert_eq!(species_label(Language::En, Species::Alligator), "Alligator");
        assert_eq!(species_label(Language::Zh, Species::Alligator), "短吻鳄");
        assert_eq!(species_icon(Species::Wildlife), Icon::Wildlife);
        assert_eq!(Icon::Wildlife as i32, 16);
        assert_eq!(species_label(Language::En, Species::Wildlife), "Wildlife");
        assert_eq!(species_label(Language::Tr, Species::Wildlife), "Vahşi Hayvan");
        assert_eq!(species_label(Language::Zh, Species::Wildlife), "野生动物");

        let lang = Language::Zh;
        let st = |mode| PetState { breed_idx: 36, name_idx: 0, mode };
        assert_eq!(mode_label(lang, &st(Mode::Following)), "跟随中");
        assert_eq!(mode_label(lang, &st(Mode::Staying)), "等待中");
        assert_eq!(mode_label(lang, &st(Mode::Coming)), "过来了");
        assert_eq!(mode_label(lang, &st(Mode::Roaming)), "附近漫游");
        assert_eq!(mode_label(lang, &st(Mode::Attacking)), "攻击中");
        assert_eq!(mode_label(lang, &st(Mode::Vehicle)), "在车上");
        assert_eq!(mode_label(lang, &st(Mode::EnteringVehicle)), "在车上");
        assert_eq!(mode_label(lang, &st(Mode::Carried)), "被抱着");
        assert_eq!(mode_label(lang, &st(Mode::Spawning)), "召唤中…");
        assert_eq!(mode_label(lang, &st(Mode::Dismissed)), "已解散");

        assert_eq!(drug_display("acid", true), "致幻剂");
        assert_eq!(drug_display("cocaine", true), "可卡因");
        assert_eq!(drug_display("weed", true), "大麻");
        assert_eq!(drug_display("meth", true), "冰毒");
        assert_eq!(drug_display("lean", true), "止咳水");
        assert_eq!(drug_display("weed", false), "weed");
        assert_eq!(drug_display("other", true), "other");

        assert_eq!(hud_pos_key(0), "hud_pos_0");
        assert_eq!(hud_pos_key(5), "hud_pos_5");

        let mut s = Settings::default();
        s.looks = "crm_dog_shepherdgerman_m_00=14A6042A".into();
        let pst = PetState { breed_idx: 36, name_idx: 0, mode: Mode::Following };
        assert_eq!(pet_look_label(&pst, &s), "1 / 10");
        assert_eq!(pet_name(&pst, &s), "Chop");
        assert_eq!(pet_breed(&pst, &s).id, "crm_dog_shepherdgerman_m_00");
        s.name = "小黑".into();
        assert_eq!(pet_name(&PetState { name_idx: 16, ..pst }, &s), "小黑");
    }

    #[test]
    fn interaction_menu_skeleton_nests_under_other_protagonist() {
        let anchor = Anchor { x: 0.61, y: 0.42, visible: true };
        let st = assemble_interaction_menu(
            true,
            PartnerCharacter::Lucia,
            "Buddy",
            "uid-1",
            PetAvatarSource::Procedural,
            anchor,
        )
        .unwrap();
        assert!(st.partner_present);
        assert_eq!(st.partner_character, PartnerCharacter::Lucia);
        let avatar = st.pet_avatar.as_ref().unwrap();
        assert_eq!(avatar.name, "Buddy");
        assert_eq!(avatar.uid, "uid-1");
        assert_eq!(avatar.source, PetAvatarSource::Procedural);
        assert_eq!(st.anchor, anchor);
        assert_eq!(st.pet_rows.len(), INTERACTION_PET_ROWS.len());
        assert!(st.pet_rows.iter().all(|r| r.nested_under_partner));
        assert!(st.pet_rows.iter().any(|r| r.key == "summon"));
        assert!(st.pet_rows.iter().any(|r| r.key == "release"));
        assert_eq!(
            interaction_menu_open_log(&st),
            "interact_menu: open partner_present=1 partner=lucia pet=Buddy uid=uid-1"
        );
        assert_eq!(
            interaction_menu_select_log(&st.pet_rows[0]),
            "interact_menu: select row=summon action=pet_summon_or_release"
        );
    }

    #[test]
    fn interaction_menu_single_protagonist_has_no_empty_placeholder() {
        let st = assemble_interaction_menu(
            false,
            PartnerCharacter::None,
            "Chop",
            "uid-2",
            PetAvatarSource::Native,
            Anchor { x: 0.3, y: 0.5, visible: true },
        )
        .unwrap();
        assert!(!st.partner_present);
        assert_eq!(st.partner_character, PartnerCharacter::None);
        assert!(st.pet_avatar.is_some());
        assert!(st.pet_rows.iter().all(|r| !r.nested_under_partner));
        assert_eq!(
            interaction_menu_open_log(&st),
            "interact_menu: open partner_present=0 partner=none pet=Chop uid=uid-2"
        );
    }

    #[test]
    fn interaction_menu_without_active_pet_or_partner_name_is_none() {
        let anchor = Anchor::default();
        assert_eq!(
            assemble_interaction_menu(true, PartnerCharacter::None, "Chop", "uid-3", PetAvatarSource::Native, anchor),
            None,
            "present partner must be named"
        );
        assert_eq!(
            assemble_interaction_menu(true, PartnerCharacter::Jason, "", "uid-3", PetAvatarSource::Native, anchor),
            None,
            "no empty pet placeholder"
        );
        assert_eq!(
            assemble_interaction_menu(false, PartnerCharacter::None, "Chop", "", PetAvatarSource::Native, anchor),
            None
        );
    }
}
