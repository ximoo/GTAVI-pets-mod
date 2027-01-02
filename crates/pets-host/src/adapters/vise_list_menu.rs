//! Native vertical list menu (the game's own selectable list: A on the highlighted row,
//! dots on the others, B at the bottom) used as the L1 partition interaction menu.
//!
//! Mirrors VISE's `scripts/lib/list_menu_helpers.luau` contract:
//! - `TASK::_TASK_CLEAR_LIST_MENU_ITEMS` empties the game list;
//! - per row `HUD::_CREATE_LOCALIZED_TEXT(0, label, 0)` → `HUD::_INSERT_LIST_MENU_ITEM(text, true, enabled, true, -1)`;
//! - `HUD::_SET_ENTITY_LIST_MENU_HIGHLIGHT(row)` selects a row;
//! - `HUD::_OPEN_LIST_MENU_AT_COORDS(0, 0, 0, 0, 0)` shows it mid-screen;
//! - `PAD::IS_CONTROL_PRESSED(0, INPUT_GAME_MENU_UP/DOWN/ACCEPT/CANCEL)` reads the buttons;
//! - `HUD::_UPDATE_LIST_MENU_ITEM_STATE(enabled, row)` greys / un-greys a row;
//! - `HUD::_CLOSE_LIST_MENU` closes it.
//!
//! Row words are our own UTF-8 strings lent through one of 12 rarely shown `INTERACT_*`
//! game labels (`VISE::_SET_TEXT_LABEL`) while the list is open and given back
//! (`VISE::_CLEAR_TEXT_LABEL`) when it closes. Natives are only called on the script tick.

use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use pets_abi::natives::{HUD, PAD, TASK, VISE};
use pets_abi::VISE_OK;

use crate::{has_cap, host, vise_native_status, CAP_NATIVES};

/// Most rows in one list (one lent label per row; the pool has 12 labels).
pub const MAX_ROWS: usize = pets_abi::limits::LIST_MENU_MAX_ROWS;
/// Longest words for one row, in bytes (UTF-8).
pub const MAX_WORDS: usize = pets_abi::limits::LIST_MENU_MAX_WORDS;

/// Game labels lent to rows of our own words, in order.
const LABEL_POOL: [&str; 12] = [
    "INTERACT_DEFUSE",
    "INTERACT_THREATEN",
    "INTERACT_INTIMIDATE",
    "INTERACT_LOOT",
    "INTERACT_ROB",
    "INTERACT_INSPECT",
    "INTERACT_SEARCH",
    "INTERACT_SELL",
    "INTERACT_GIVE",
    "INTERACT_HELP",
    "INTERACT_BUY",
    "INTERACT_DRINK",
];

/// Ticks before the highlight is written again, counting the press / open / pick tick.
const QUIET_AFTER_PRESS: i32 = 15;
const QUIET_AFTER_OPEN: i32 = 5;
const QUIET_AFTER_PICK: i32 = 10;

/// One outcome of [`update`]. Rows are 0-based here (menu order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListEvent {
    /// A on an enabled row; the list has been closed.
    Picked(usize),
    /// A on a greyed row; the list stays open.
    Blocked(usize),
    /// B; the list has been closed.
    Back(usize),
}

struct State {
    open: bool,
    row_count: usize,
    highlight: i32,
    enabled: Vec<bool>,
    sync_in: i32,
    lent: Vec<u32>,
    was_down: [bool; 4],
    cleaned: bool,
}

impl State {
    const fn new() -> Self {
        Self {
            open: false,
            row_count: 0,
            highlight: 0,
            enabled: Vec::new(),
            sync_in: -1,
            lent: Vec::new(),
            was_down: [false; 4],
            cleaned: false,
        }
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn natives_ready() -> bool {
    has_cap(CAP_NATIVES) && host().is_some()
}

fn joaat(s: &str) -> u32 {
    pets_core::api::legacy::pet::joaat(s)
}

fn controls() -> [u32; 4] {
    static C: OnceLock<[u32; 4]> = OnceLock::new();
    *C.get_or_init(|| {
        [
            joaat("INPUT_GAME_MENU_UP"),
            joaat("INPUT_GAME_MENU_DOWN"),
            joaat("INPUT_GAME_MENU_ACCEPT"),
            joaat("INPUT_GAME_MENU_CANCEL"),
        ]
    })
}

/// Why `words` cannot be used as a list row label.
pub fn words_error(words: &str) -> Option<&'static str> {
    if words.is_empty() {
        return Some("words are empty");
    }
    if words.len() > MAX_WORDS {
        return Some("words exceed 255 bytes");
    }
    if words.chars().any(|c| c.is_control()) {
        return Some("words have a control character");
    }
    None
}

/// x and y of a `Vector3` share one 64-bit native cell (bits(x) | bits(y) << 32).
fn vec3_xy(x: f32, y: f32) -> u64 {
    (x.to_bits() as u64) | ((y.to_bits() as u64) << 32)
}

fn ok_status(id: u64, args: &[u64]) -> bool {
    vise_native_status(id, args).0 == VISE_OK
}

fn status_and_bool(id: u64, args: &[u64]) -> (bool, bool) {
    let (st, r) = vise_native_status(id, args);
    (st == VISE_OK, st == VISE_OK && r.u64(0) != 0)
}

fn task_clear() -> bool {
    ok_status(TASK::_TASK_CLEAR_LIST_MENU_ITEMS, &[])
}

fn close_list_native() -> bool {
    ok_status(HUD::_CLOSE_LIST_MENU, &[])
}

fn set_highlight(row: i32) -> bool {
    ok_status(HUD::_SET_ENTITY_LIST_MENU_HIGHLIGHT, &[row as i64 as u64])
}

fn is_down(action: u32) -> bool {
    let (ok, down) = status_and_bool(PAD::IS_CONTROL_PRESSED, &[0, action as u64]);
    ok && down
}

fn give_labels_back(st: &mut State) {
    let lent: Vec<u32> = st.lent.drain(..).collect();
    if !natives_ready() {
        return;
    }
    for label in lent {
        let _ = ok_status(VISE::_CLEAR_TEXT_LABEL, &[label as u64]);
    }
}

/// Once, before anything else: words a previous run left on the pool's labels go back.
fn clean_up_once(st: &mut State) {
    if st.cleaned || !natives_ready() {
        return;
    }
    for name in LABEL_POOL {
        if !ok_status(VISE::_CLEAR_TEXT_LABEL, &[joaat(name) as u64]) {
            return;
        }
    }
    st.cleaned = true;
}

fn note_held_buttons(st: &mut State) {
    let c = controls();
    for i in 0..4 {
        st.was_down[i] = is_down(c[i]);
    }
}

fn presses(st: &mut State) -> [bool; 4] {
    let c = controls();
    let mut out = [false; 4];
    for i in 0..4 {
        let down = is_down(c[i]);
        out[i] = down && !st.was_down[i];
        st.was_down[i] = down;
    }
    out
}

fn close_locked(st: &mut State) {
    if st.open {
        if natives_ready() {
            let _ = close_list_native();
        }
        st.open = false;
        st.row_count = 0;
        st.sync_in = -1;
    }
    give_labels_back(st);
}

fn abandon(st: &mut State, why: &str) -> bool {
    if natives_ready() {
        let _ = task_clear();
    }
    give_labels_back(st);
    crate::log_line(&format!("list_menu: open failed reason={why}"));
    false
}

/// Close the game list if this module opened it and give lent labels back.
pub fn close() {
    let mut st = lock();
    close_locked(&mut st);
}

/// Shutdown path: forget local state without calling natives (unavailable off the tick).
pub fn close_local() {
    let mut st = lock();
    st.open = false;
    st.row_count = 0;
    st.sync_in = -1;
    st.enabled.clear();
    st.lent.clear();
    st.was_down = [false; 4];
}

pub fn is_open() -> bool {
    lock().open
}

/// Highlighted row (0-based) as the module follows it.
pub fn highlighted() -> usize {
    lock().highlight.max(0) as usize
}

/// Open the game list with these rows (`(words, enabled)`), starting at `highlight`.
pub fn open(rows: &[(String, bool)], highlight: usize) -> bool {
    let mut st = lock();
    let count = rows.len();
    if count == 0 || count > MAX_ROWS {
        crate::log_line(&format!("list_menu: open refused rows={count} max={MAX_ROWS}"));
        return false;
    }
    if highlight >= count {
        crate::log_line(&format!("list_menu: open refused highlight={highlight} rows={count}"));
        return false;
    }
    for (i, (words, _)) in rows.iter().enumerate() {
        if let Some(why) = words_error(words) {
            crate::log_line(&format!("list_menu: open refused row={i} reason={why}"));
            return false;
        }
    }
    clean_up_once(&mut st);
    if !natives_ready() {
        crate::log_line("list_menu: open failed reason=natives_unavailable");
        return false;
    }
    close_locked(&mut st);

    // Each row's label: a lent pool label carrying our words.
    let mut labels: Vec<u32> = Vec::with_capacity(count);
    let mut pool_index = 0usize;
    for (i, (words, _)) in rows.iter().enumerate() {
        let Ok(c_words) = CString::new(words.as_str()) else {
            return abandon(&mut st, &format!("row {i}: words contain NUL"));
        };
        let mut chosen: Option<u32> = None;
        while chosen.is_none() && pool_index < LABEL_POOL.len() {
            let candidate = joaat(LABEL_POOL[pool_index]);
            pool_index += 1;
            if labels.contains(&candidate) {
                continue;
            }
            let (ok, shown) = status_and_bool(
                VISE::_SET_TEXT_LABEL,
                &[candidate as u64, c_words.as_ptr() as usize as u64],
            );
            if !ok {
                return abandon(&mut st, "this VISE can't set text labels");
            }
            if shown {
                st.lent.push(candidate);
                chosen = Some(candidate);
            }
        }
        match chosen {
            Some(label) => labels.push(label),
            None => return abandon(&mut st, &format!("row {i}: no label left in the pool")),
        }
    }

    if !task_clear() {
        return abandon(&mut st, "list menu items could not be cleared");
    }
    for (i, (_, enabled)) in rows.iter().enumerate() {
        let label = labels[i];
        let (st_create, created) = vise_native_status(
            HUD::_CREATE_LOCALIZED_TEXT,
            &[0, label as u64, 0],
        );
        let text_handle = created.u64(0);
        if st_create != VISE_OK || text_handle == 0 {
            return abandon(&mut st, &format!("row {i}: the game made no text"));
        }
        let inserted = ok_status(
            HUD::_INSERT_LIST_MENU_ITEM,
            &[
                text_handle,
                1,
                u64::from(*enabled),
                1,
                (-1i32) as u32 as u64,
            ],
        );
        if !inserted {
            return abandon(&mut st, &format!("row {i}: list menu item was not inserted"));
        }
    }
    let _ = set_highlight(highlight as i32);
    // `HUD::_OPEN_LIST_MENU_AT_COORDS(v3, f32, i32)`: the vector spans two 64-bit cells
    // (x|y packed, z), then the float and the int cell — four cells in total.
    let (ok, _) = status_and_bool(
        HUD::_OPEN_LIST_MENU_AT_COORDS,
        &[vec3_xy(0.0, 0.0), 0.0f32.to_bits() as u64, 0.0f32.to_bits() as u64, 0],
    );
    if !ok {
        return abandon(&mut st, "list menu could not be opened");
    }
    st.open = true;
    st.row_count = count;
    st.highlight = highlight as i32;
    st.enabled = rows.iter().map(|(_, enabled)| *enabled).collect();
    note_held_buttons(&mut st);
    st.sync_in = QUIET_AFTER_OPEN;
    crate::log_line(&format!(
        "list_menu: open rows={count} highlight={highlight} labels={}",
        labels.len()
    ));
    true
}

/// Poll the buttons once per script tick while the list is open.
pub fn update() -> Option<ListEvent> {
    let mut st = lock();
    if !st.open || st.row_count == 0 {
        return None;
    }
    let c = controls();
    let pressed = presses(&mut st);
    let count = st.row_count as i32;
    if pressed[0] {
        st.highlight = (st.highlight - 1).rem_euclid(count);
        st.sync_in = QUIET_AFTER_PRESS;
    } else if pressed[1] {
        st.highlight = (st.highlight + 1) % count;
        st.sync_in = QUIET_AFTER_PRESS;
    }
    let row = st.highlight.clamp(0, count - 1) as usize;
    let mut event: Option<ListEvent> = None;
    if pressed[2] {
        if !st.enabled.get(row).copied().unwrap_or(false) {
            event = Some(ListEvent::Blocked(row));
            st.sync_in = QUIET_AFTER_PICK;
        } else {
            event = Some(ListEvent::Picked(row));
            close_locked(&mut st);
        }
    } else if pressed[3] {
        event = Some(ListEvent::Back(row));
        close_locked(&mut st);
    }
    if st.open && st.sync_in > 0 {
        st.sync_in -= 1;
        if st.sync_in == 0 {
            st.sync_in = -1;
            let _ = set_highlight(st.highlight);
        }
    }
    if let Some(ev) = event {
        crate::log_line(&format!(
            "list_menu: {} row={row} ctrl_accept={} ctrl_cancel={}",
            match ev {
                ListEvent::Picked(_) => "picked",
                ListEvent::Blocked(_) => "blocked",
                ListEvent::Back(_) => "back",
            },
            c[2],
            c[3],
        ));
    }
    event
}

/// Grey / un-grey row `row` (0-based) while the list is open.
pub fn set_enabled(row: usize, on: bool) -> bool {
    let mut st = lock();
    if !st.open || row >= st.row_count {
        return false;
    }
    let ok = ok_status(
        HUD::_UPDATE_LIST_MENU_ITEM_STATE,
        &[u64::from(on), row as i64 as u64],
    );
    if ok {
        st.enabled[row] = on;
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_validation_matches_the_luau_helper() {
        assert_eq!(words_error(""), Some("words are empty"));
        assert!(words_error("Follow me").is_none());
        assert!(words_error(&"x".repeat(255)).is_none());
        assert_eq!(words_error(&"x".repeat(256)), Some("words exceed 255 bytes"));
        assert_eq!(words_error("a\nb"), Some("words have a control character"));
    }

    #[test]
    fn control_hashes_are_the_game_menu_controls() {
        let c = controls();
        assert_eq!(c[0], joaat("INPUT_GAME_MENU_UP"));
        assert_eq!(c[1], joaat("INPUT_GAME_MENU_DOWN"));
        assert_eq!(c[2], joaat("INPUT_GAME_MENU_ACCEPT"));
        assert_eq!(c[3], joaat("INPUT_GAME_MENU_CANCEL"));
        assert_ne!(c[0], 0);
    }

    #[test]
    fn label_pool_is_twelve_distinct_labels() {
        let mut hashes: Vec<u32> = LABEL_POOL.iter().map(|n| joaat(n)).collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), LABEL_POOL.len());
        assert!(LABEL_POOL.len() >= MAX_ROWS);
    }
}
