//! Live host for §5.3 销赃带回. See `super` for the shared seam.
//!
//! Key edge (`ContrabandBring`, default key `Z`) runs one honest carry-back / fence hint attempt:
//! 1. capability gate (`can_carry_bag` via `Action::CarryBag`); a denied species triggers no
//!    native at all and logs `capability: denied ...`;
//! 2. the contraband item is observed from the live pet itself (`config/fence.json`
//!    `contraband.model_hashes` / `item_keys` resolved with `MISC::GET_HASH_KEY`, looked up with
//!    `OBJECT::GET_CLOSEST_OBJECT_OF_TYPE`, verified with `ENTITY::GET_ENTITY_MODEL`,
//!    `ENTITY::GET_ENTITY_COORDS` and `ENTITY::IS_ENTITY_DEAD`). While the whitelist is
//!    unconfirmed/empty nothing is queried and the empty-hand branch logs
//!    `interact: fence fail uid=<uid> reason=no_item`;
//! 3. the pure `features/fence::step` picks the item, emits `interact: contraband carried ...`,
//!    finds the nearest declared fence from the player position and applies the
//!    `hint_refresh_ms` throttle;
//! 4. `FenceHost::apply_hint` runs the confirmed MAP blip chain (`BLIP_ADD_FOR_COORDS` args=3,
//!    `SET_BLIP_COORDS` args=3) and logs `interact: fence hint nearest=<name> dist=<m> blip=<0|1>`.
//!    Without confirmed fence data the host never touches a native and honestly logs
//!    `interact: fence hint nearest=none dist=0 blip=0`.
//!
//! The sale itself is performed by the player through the native game flow; this chain holds no
//! currency endpoint (`_ADD_CASH` / `moneyAdd` are never referenced). `on_disable` is local-only:
//! an owned blip is remembered as `pending_clear` and removed by the following `tick`
//! (`MAP::REMOVE_BLIP` with the handle returned by `BLIP_ADD_FOR_COORDS`).
//!
//! The seam returns log lines only, so the user-facing i18n prompt is emitted as
//! `interact: fence text key=<key> text=<localized>` resolved from `config/fence.json`
//! `locales` in the active companion language (`pet_settings().lang_enum()`).

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_fence::{FenceHost, NativeInvoke};
use pets_abi::natives::{ENTITY, MAP, MISC, OBJECT};
use pets_core::api::legacy::capability::{self, Action};
use pets_core::api::legacy::clearance::{self, Vec3};
use pets_core::api::legacy::fence::{self, FenceConfig, FenceItem, FenceState};
use std::ffi::CString;

const NO_FENCE_HINT: &str = "interact: fence hint nearest=none dist=0 blip=0";

/// Localized user-facing prompt as one log line (`None` when the locale/key is unknown).
fn notice(cfg: &FenceConfig, lang: &str, key: &str, place: Option<&str>) -> Option<String> {
    cfg.message(lang, key, place)
        .map(|text| format!("interact: fence text key={} text={}", key, text))
}

/// Active companion language key (`zh` / `en` / `tr`), resolved from the live settings.
fn active_lang() -> &'static str {
    pets_core::api::legacy::i18n::lang_str(
        pets_core::api::legacy::pet::pet_settings().lang_enum(),
    )
}

/// Live controller for §5.3 销赃带回.
pub struct FenceLive {
    host: FenceHost,
    state: FenceState,
    /// Owned blip left over from `on_disable`; removed by the next `tick`.
    pending_clear: bool,
}

impl FenceLive {
    pub fn new() -> Self {
        Self::from_host(FenceHost::embedded())
    }

    fn from_host(host: FenceHost) -> Self {
        Self { host, state: FenceState::default(), pending_clear: false }
    }

    #[cfg(test)]
    fn with_config(cfg: FenceConfig, invoke: NativeInvoke) -> Self {
        Self::from_host(FenceHost::with_config(cfg, invoke))
    }

    /// World position of a live entity (`GET_ENTITY_COORDS` args=3: entity(2), bool(1)).
    fn coords(&self, ent: (u64, u64)) -> Option<Vec3> {
        if ent == (0, 0) {
            return None;
        }
        let r = self.host.invoke_native(ENTITY::GET_ENTITY_COORDS, &[ent.0, ent.1, 1])?;
        let v = r.vec3();
        (v.0.is_finite() && v.1.is_finite() && v.2.is_finite())
            .then(|| Vec3::make(v.0, v.1, v.2))
    }

    /// Declared contraband whitelist as `(model hash, declared key)`. Empty while the whitelist
    /// is unconfirmed, which keeps the empty-hand branch completely native-free.
    fn contraband_queries(&self) -> Vec<(u64, String)> {
        let cfg = &self.host.cfg;
        if !cfg.items_confirmed {
            return Vec::new();
        }
        let mut wanted: Vec<(u64, String)> = cfg
            .contraband_models
            .iter()
            .map(|hash| (*hash, String::new()))
            .collect();
        for key in &cfg.contraband_keys {
            let Ok(c) = CString::new(key.as_str()) else { continue };
            let ptr = c.as_ptr() as usize as u64;
            // MISC::GET_HASH_KEY args=1: char* pointer; ret=uint hash.
            let hash = self
                .host
                .invoke_native(MISC::GET_HASH_KEY, &[ptr])
                .map(|r| r.u64(0))
                .unwrap_or(0);
            if hash != 0 && !wanted.iter().any(|(h, k)| *h == hash && *k == *key) {
                wanted.push((hash, key.clone()));
            }
        }
        wanted
    }

    /// Read-only observation of whitelisted contraband objects near the live pet.
    fn observe(&self, pet: (u64, u64)) -> Vec<FenceItem> {
        let cfg = &self.host.cfg;
        let wanted = self.contraband_queries();
        if wanted.is_empty() {
            return Vec::new();
        }
        let Some(pet_pos) = self.coords(pet) else {
            return Vec::new();
        };
        let radius_m = cfg.pickup_distance_cm as f32 / fence::CM_PER_M;
        let mut items = Vec::new();
        for (hash, key) in wanted {
            // OBJECT::GET_CLOSEST_OBJECT_OF_TYPE args=7: vector3(2), float radius(1),
            // uint model(1), 3 bools; ret=entity.
            let mut cells = Vec::with_capacity(7);
            cells.push(
                pet_pos.x.to_bits() as u64 | ((pet_pos.y.to_bits() as u64) << 32),
            );
            cells.push(pet_pos.z.to_bits() as u64);
            cells.push(radius_m.to_bits() as u64);
            cells.push(hash);
            cells.extend_from_slice(&[0, 0, 0]);
            let Some(r) = self.host.invoke_native(OBJECT::GET_CLOSEST_OBJECT_OF_TYPE, &cells)
            else {
                continue;
            };
            let e = r.entity();
            let ent = (e.a, e.b);
            if ent == (0, 0) {
                continue;
            }
            // ENTITY::GET_ENTITY_MODEL args=2: entity(2); ret=uint model.
            let model = self
                .host
                .invoke_native(ENTITY::GET_ENTITY_MODEL, &[ent.0, ent.1])
                .map(|r| r.u64(0))
                .unwrap_or(0);
            if model != hash {
                continue;
            }
            let Some(pos) = self.coords(ent) else { continue };
            let dx = pos.x - pet_pos.x;
            let dy = pos.y - pet_pos.y;
            let dz = pos.z - pet_pos.z;
            let distance_cm = (dx * dx + dy * dy + dz * dz).sqrt() * fence::CM_PER_M;
            if !distance_cm.is_finite()
                || distance_cm < 0.0
                || distance_cm > cfg.pickup_distance_cm as f32
            {
                continue;
            }
            // ENTITY::IS_ENTITY_DEAD args=2: entity(2); ret=bool.
            let alive = self
                .host
                .invoke_native(ENTITY::IS_ENTITY_DEAD, &[ent.0, ent.1])
                .map(|r| !r.bool(0))
                .unwrap_or(false);
            if !alive {
                continue;
            }
            items.push(FenceItem {
                model: hash,
                key,
                ent,
                carriable: true,
                distance_cm: distance_cm as u64,
            });
        }
        items
    }

    /// Remove the blip this controller owns (if any) through the confirmed clear chain.
    fn release_blip(&mut self) -> Option<String> {
        if self.host.blip_handle() != 0 {
            Some(self.host.clear_hint(&mut self.state))
        } else {
            self.state.set_blip(false);
            None
        }
    }
}

impl LiveFeature for FenceLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        if !ctx.enabled {
            return Vec::new();
        }
        let cfg = self.host.cfg.clone();
        let lang = active_lang();
        // 1. Capability gate first: a denied species never triggers even a read-only native.
        let cap = capability::allow(ctx.caps, &ctx.species, Action::CarryBag);
        if !cap.allowed {
            let mut out = vec![
                clearance::capability_log(&cap, &ctx.species, Action::CarryBag),
                format!("interact: fence fail uid={} reason={}", ctx.uid, cap.reason),
            ];
            out.extend(notice(&cfg, lang, &cfg.text_keys.no_item, None));
            return out;
        }
        // 2. The carried item is observed on the live pet; no pet -> nothing to carry back.
        let Some(pet) = ctx.pet else {
            return vec![format!("interact: fence fail uid={} reason=no_pet", ctx.uid)];
        };
        let observed = self.observe(pet);
        if observed.is_empty() {
            self.state.clear_carried();
            let mut out = Vec::new();
            if let Some(line) = self.release_blip() {
                out.push(line);
            }
            out.push(format!("interact: fence fail uid={} reason=no_item", ctx.uid));
            out.extend(notice(&cfg, lang, &cfg.text_keys.no_item, None));
            return out;
        }
        // 3. Fence proximity is measured from the player ped. An unreadable player position is
        //    reported honestly as "no confirmed fence hint" instead of guessing a location.
        let Some(player_pos) = self.coords(ctx.player) else {
            let mut out = Vec::new();
            if let Some(line) = self.release_blip() {
                out.push(line);
            }
            out.push(NO_FENCE_HINT.to_string());
            out.extend(notice(&cfg, lang, &cfg.text_keys.no_fence, None));
            return out;
        };
        let decision = fence::step(
            ctx.caps,
            &cfg,
            &mut self.state,
            &ctx.species,
            &observed,
            player_pos,
            ctx.now_ms,
        );
        let mut out = decision.logs.clone();
        match decision.reason {
            "no_item" => {
                if let Some(line) = self.release_blip() {
                    out.push(line);
                }
                out.push(format!("interact: fence fail uid={} reason=no_item", ctx.uid));
                out.extend(notice(&cfg, lang, &cfg.text_keys.no_item, None));
            }
            "no_fence" => {
                if let Some(line) = self.release_blip() {
                    out.push(line);
                }
                out.push(NO_FENCE_HINT.to_string());
                out.extend(notice(&cfg, lang, &cfg.text_keys.no_fence, None));
            }
            _ => {
                if let Some(nearest) = decision.nearest.as_ref() {
                    if decision.blip_requested {
                        match self.host.apply_hint(&mut self.state, Some(nearest)) {
                            Some(line) => out.push(line),
                            None => out.push(NO_FENCE_HINT.to_string()),
                        }
                    } else {
                        // Inside `hint_refresh_ms`: reuse the owned blip, zero native calls.
                        out.push(fence::hint_log(nearest, self.state.last_blip));
                    }
                    let place = nearest.point.label(&cfg, lang);
                    out.extend(notice(&cfg, lang, &decision.text_key, Some(&place)));
                }
            }
        }
        out
    }

    fn tick(&mut self, _ctx: &LiveCtx<'_>) -> Vec<String> {
        if self.pending_clear {
            self.pending_clear = false;
            return vec![self.host.clear_hint(&mut self.state)];
        }
        Vec::new()
    }

    fn on_disable(&mut self) -> Vec<String> {
        // Local-only: never a native here. An owned blip is removed by the next tick.
        if self.host.blip_handle() != 0 || self.state.last_blip {
            self.pending_clear = true;
        }
        self.state = FenceState::default();
        Vec::new()
    }

    fn is_active(&self) -> bool {
        self.pending_clear || self.host.blip_handle() != 0 || self.state.last_blip
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_abi::natives::MAP::{BLIP_ADD_FOR_COORDS, REMOVE_BLIP, SET_BLIP_COORDS};
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::fence::EMBEDDED_FENCE_JSON;
    use pets_native::NativeResult;
    use std::cell::RefCell;

    const PET: (u64, u64) = (3, 4);
    const PLAYER: (u64, u64) = (5, 6);
    const ITEM: (u64, u64) = (9001, 9002);
    const MODEL: u64 = 111;
    const KEY_HASH: u64 = 0xABCD;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
        static ITEM_PRESENT: RefCell<bool> = const { RefCell::new(true) };
        static MODEL_RETURNED: RefCell<u64> = const { RefCell::new(MODEL) };
        static ITEM_DEAD: RefCell<bool> = const { RefCell::new(false) };
        static BLIP_HANDLE: RefCell<i32> = const { RefCell::new(1) };
        static PLAYER_X: RefCell<f32> = const { RefCell::new(0.0) };
    }

    fn pack(x: f32, y: f32, z: f32) -> [u64; 4] {
        [
            x.to_bits() as u64 | ((y.to_bits() as u64) << 32),
            z.to_bits() as u64,
            0,
            0,
        ]
    }

    fn out4(v: u64) -> Option<NativeResult> {
        Some(NativeResult::from_vise_returns(&[v, 0, 0, 0]))
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        match id {
            ENTITY::GET_ENTITY_COORDS => {
                let (x, y, z) = match (args[0], args[1]) {
                    (a, b) if (a, b) == ITEM => (1.5_f32, 0.0, 0.0),
                    (a, b) if (a, b) == PLAYER => (PLAYER_X.with(|v| *v.borrow()), 0.0, 0.0),
                    _ => (0.0, 0.0, 0.0),
                };
                Some(NativeResult::from_vise_returns(&pack(x, y, z)))
            }
            OBJECT::GET_CLOSEST_OBJECT_OF_TYPE => {
                if ITEM_PRESENT.with(|p| *p.borrow()) {
                    Some(NativeResult::from_vise_returns(&[ITEM.0, ITEM.1, 0, 0]))
                } else {
                    Some(NativeResult::from_vise_returns(&[0, 0, 0, 0]))
                }
            }
            ENTITY::GET_ENTITY_MODEL => {
                out4(MODEL_RETURNED.with(|m| *m.borrow()))
            }
            ENTITY::IS_ENTITY_DEAD => {
                out4(ITEM_DEAD.with(|d| *d.borrow()) as u64)
            }
            MISC::GET_HASH_KEY => out4(KEY_HASH),
            BLIP_ADD_FOR_COORDS => out4(BLIP_HANDLE.with(|h| *h.borrow()) as u64),
            SET_BLIP_COORDS => out4(1),
            _ => out4(1),
        }
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
        ITEM_PRESENT.with(|p| *p.borrow_mut() = true);
        MODEL_RETURNED.with(|m| *m.borrow_mut() = MODEL);
        ITEM_DEAD.with(|d| *d.borrow_mut() = false);
        BLIP_HANDLE.with(|h| *h.borrow_mut() = 1);
        PLAYER_X.with(|v| *v.borrow_mut() = 0.0);
    }

    fn recorded() -> Vec<(u64, Vec<u64>)> {
        RECORDED.with(|r| r.borrow().clone())
    }

    fn recorded_hashes() -> Vec<u64> {
        recorded().into_iter().map(|(id, _)| id).collect()
    }

    fn count(id: u64) -> usize {
        recorded_hashes().iter().filter(|h| **h == id).count()
    }

    fn ctx<'a>(
        caps: &'a CapabilityTable,
        pet: Option<(u64, u64)>,
        species: &str,
        now_ms: u64,
    ) -> LiveCtx<'a> {
        LiveCtx {
            now_ms,
            player: PLAYER,
            pet,
            species: species.to_string(),
            uid: "u1".to_string(),
            name: "Rex".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    fn disabled_ctx<'a>(caps: &'a CapabilityTable) -> LiveCtx<'a> {
        let mut c = ctx(caps, Some(PET), "dog", 2000);
        c.enabled = false;
        c
    }

    /// Whitelist confirmed, no confirmed fence coordinates.
    fn item_cfg() -> FenceConfig {
        let raw = EMBEDDED_FENCE_JSON
            .replace("\"items_confirmed\": false", "\"items_confirmed\": true")
            .replace("\"model_hashes\": []", "\"model_hashes\": [111]");
        FenceConfig::parse(&raw).unwrap()
    }

    /// Whitelist and one declared fence entry confirmed (1200 cm, -3400 cm).
    fn confirmed_cfg() -> FenceConfig {
        let raw = EMBEDDED_FENCE_JSON
            .replace("\"items_confirmed\": false", "\"items_confirmed\": true")
            .replace("\"model_hashes\": []", "\"model_hashes\": [111]")
            .replace("\"coordinates_confirmed\": false", "\"coordinates_confirmed\": true")
            .replace(
                "\"entries\": []",
                "\"entries\": [{\"name_key\": \"fence.place.a\", \"kind\": \"pawnshop\", \"coords_cm\": [1200, -3400, 0]}]",
            )
            .replace("\"blip_sprite\": 0", "\"blip_sprite\": 7");
        FenceConfig::parse(&raw).unwrap()
    }

    fn assert_notice(out: &[String], cfg: &FenceConfig, key: &str, place: Option<&str>) {
        let prefix = format!("interact: fence text key={} text=", key);
        let line = out
            .iter()
            .find(|l| l.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing i18n notice for {key} in {out:?}"));
        let text = line.strip_prefix(&prefix).unwrap();
        let allowed: Vec<String> = ["zh", "en", "tr"]
            .iter()
            .filter_map(|lang| cfg.message(lang, key, place))
            .collect();
        assert!(
            allowed.iter().any(|a| a == text),
            "notice text must come from configured locales, got {text:?}"
        );
    }

    #[test]
    fn notice_uses_configured_locales_for_each_language() {
        let cfg = FenceConfig::embedded();
        assert_eq!(
            notice(&cfg, "zh", &cfg.text_keys.no_fence, None).as_deref(),
            Some("interact: fence text key=fence.no_fence text=暂未确认附近销赃点")
        );
        assert_eq!(
            notice(&cfg, "en", &cfg.text_keys.no_fence, None).as_deref(),
            Some("interact: fence text key=fence.no_fence text=No confirmed fence location available")
        );
        assert_eq!(
            notice(&cfg, "tr", &cfg.text_keys.no_item, None).as_deref(),
            Some("interact: fence text key=fence.no_item text=Geri getirilecek eşya yok")
        );
        assert_eq!(
            notice(&cfg, "zh", &cfg.text_keys.carried_hint, Some("当铺")).as_deref(),
            Some("interact: fence text key=fence.carried_hint text=已带回可销赃物，前往 当铺 交易")
        );
        assert_eq!(notice(&cfg, "xx", &cfg.text_keys.no_fence, None), None);
    }

    #[test]
    fn full_chain_emits_design_lines_and_corrected_args() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = confirmed_cfg();
        let mut live = FenceLive::with_config(cfg.clone(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[0], "interact: contraband carried item=111 ent=9001,9002");
        assert_eq!(
            out[1],
            "interact: fence hint nearest=fence.place.a dist=36.1 blip=1"
        );
        assert_notice(&out, &cfg, "fence.carried_hint", Some("fence.place.a"));

        let calls = recorded();
        let hashes: Vec<u64> = calls.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            hashes,
            vec![
                ENTITY::GET_ENTITY_COORDS,
                OBJECT::GET_CLOSEST_OBJECT_OF_TYPE,
                ENTITY::GET_ENTITY_MODEL,
                ENTITY::GET_ENTITY_COORDS,
                ENTITY::IS_ENTITY_DEAD,
                ENTITY::GET_ENTITY_COORDS,
                BLIP_ADD_FOR_COORDS,
                SET_BLIP_COORDS,
            ]
        );
        let lens: Vec<usize> = calls.iter().map(|(_, a)| a.len()).collect();
        assert_eq!(lens, vec![3, 7, 2, 3, 2, 3, 3, 3]);

        // GET_CLOSEST_OBJECT_OF_TYPE: pet position, pickup radius (300 cm = 3 m), model hash.
        let closest = &calls[1].1;
        assert_eq!(closest[0], 0, "pet at origin (packed x|y)");
        assert_eq!(closest[2], 3.0_f32.to_bits() as u64);
        assert_eq!(closest[3], MODEL);
        // BLIP_ADD_FOR_COORDS: configured sprite + packed vector3 in metres.
        let packed = 12.0_f32.to_bits() as u64 | ((-34.0_f32).to_bits() as u64) << 32;
        assert_eq!(calls[6].1, vec![7, packed, 0]);
        assert_eq!(calls[7].1, vec![1, packed, 0], "SET uses the returned blip handle");
        assert!(live.is_active());
    }

    #[test]
    fn confirmed_item_without_confirmed_fences_is_honest_and_never_creates_blip() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = item_cfg();
        let mut live = FenceLive::with_config(cfg.clone(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[0], "interact: contraband carried item=111 ent=9001,9002");
        assert_eq!(out[1], "interact: fence hint nearest=none dist=0 blip=0");
        assert_notice(&out, &cfg, "fence.no_fence", None);
        let hashes = recorded_hashes();
        assert_eq!(
            hashes,
            vec![
                ENTITY::GET_ENTITY_COORDS,
                OBJECT::GET_CLOSEST_OBJECT_OF_TYPE,
                ENTITY::GET_ENTITY_MODEL,
                ENTITY::GET_ENTITY_COORDS,
                ENTITY::IS_ENTITY_DEAD,
                ENTITY::GET_ENTITY_COORDS,
            ]
        );
        assert!(!hashes.contains(&BLIP_ADD_FOR_COORDS));
        assert!(!hashes.contains(&SET_BLIP_COORDS));
        assert!(!hashes.contains(&REMOVE_BLIP));
        assert!(!live.is_active());
    }

    #[test]
    fn empty_hand_with_shipped_config_reports_no_item_with_zero_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = FenceConfig::embedded();
        let mut live = FenceLive::with_config(cfg.clone(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0], "interact: fence fail uid=u1 reason=no_item");
        assert_notice(&out, &cfg, "fence.no_item", None);
        assert!(recorded_hashes().is_empty(), "unconfirmed whitelist must be native-free");
        assert!(live.tick(&ctx(&caps, Some(PET), "dog", 1100)).is_empty());
        assert!(recorded_hashes().is_empty());
        assert!(!live.is_active());
    }

    #[test]
    fn confirmed_whitelist_without_object_reports_no_item_and_zero_blip_writes() {
        reset();
        ITEM_PRESENT.with(|p| *p.borrow_mut() = false);
        let caps = CapabilityTable::embedded();
        let cfg = item_cfg();
        let mut live = FenceLive::with_config(cfg.clone(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0], "interact: fence fail uid=u1 reason=no_item");
        assert_notice(&out, &cfg, "fence.no_item", None);
        let hashes = recorded_hashes();
        assert_eq!(
            hashes,
            vec![ENTITY::GET_ENTITY_COORDS, OBJECT::GET_CLOSEST_OBJECT_OF_TYPE]
        );
        assert!(!live.is_active());
    }

    #[test]
    fn dead_or_mismatched_object_is_never_picked_up() {
        for (dead, model) in [(true, MODEL), (false, 222)] {
            reset();
            ITEM_DEAD.with(|d| *d.borrow_mut() = dead);
            MODEL_RETURNED.with(|m| *m.borrow_mut() = model);
            let caps = CapabilityTable::embedded();
            let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
            let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
            assert_eq!(out[0], "interact: fence fail uid=u1 reason=no_item", "{out:?}");
            assert!(!recorded_hashes().contains(&BLIP_ADD_FOR_COORDS));
            assert!(!recorded_hashes().contains(&SET_BLIP_COORDS));
            assert!(!live.is_active());
        }
    }

    #[test]
    fn no_pet_reports_fail_without_any_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
        let out = live.on_action(&ctx(&caps, None, "dog", 1000));
        assert_eq!(out, vec!["interact: fence fail uid=u1 reason=no_pet".to_string()]);
        assert!(recorded_hashes().is_empty());
        assert!(!live.is_active());
    }

    #[test]
    fn capability_denied_species_calls_no_native() {
        reset();
        let caps = CapabilityTable::embedded();
        let cfg = confirmed_cfg();
        let mut live = FenceLive::with_config(cfg.clone(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "cat", 1000));
        assert_eq!(out.len(), 3, "{out:?}");
        assert_eq!(out[0], "capability: denied species=cat action=carry_bag reason=no_bag");
        assert_eq!(out[1], "interact: fence fail uid=u1 reason=no_bag");
        assert_notice(&out, &cfg, "fence.no_item", None);
        assert!(recorded_hashes().is_empty(), "denial must not call any native");
        assert!(!live.is_active());
    }

    #[test]
    fn key_based_contraband_is_resolved_through_get_hash_key() {
        reset();
        MODEL_RETURNED.with(|m| *m.borrow_mut() = KEY_HASH);
        let raw = EMBEDDED_FENCE_JSON
            .replace("\"items_confirmed\": false", "\"items_confirmed\": true")
            .replace("\"item_keys\": []", "\"item_keys\": [\"contraband.package\"]");
        let cfg = FenceConfig::parse(&raw).unwrap();
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(cfg, recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert_eq!(out[0], "interact: contraband carried item=43981 ent=9001,9002");
        assert_eq!(out[1], "interact: fence hint nearest=none dist=0 blip=0");
        let calls = recorded();
        assert_eq!(calls[0].0, MISC::GET_HASH_KEY);
        assert_eq!(calls[0].1.len(), 1, "GET_HASH_KEY takes one char* cell");
        assert_ne!(calls[0].1[0], 0);
        assert_eq!(calls[1].0, ENTITY::GET_ENTITY_COORDS);
        assert_eq!(calls[2].0, OBJECT::GET_CLOSEST_OBJECT_OF_TYPE);
    }

    #[test]
    fn native_failures_report_blip_0_and_never_claim_hint() {
        for fail in [BLIP_ADD_FOR_COORDS, SET_BLIP_COORDS] {
            reset();
            FAIL_AT.with(|f| *f.borrow_mut() = Some(fail));
            let caps = CapabilityTable::embedded();
            let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
            let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
            assert_eq!(out[0], "interact: contraband carried item=111 ent=9001,9002");
            assert_eq!(
                out[1],
                "interact: fence hint nearest=fence.place.a dist=36.1 blip=0"
            );
            assert!(!out.iter().any(|l| l.ends_with("blip=1")));
            assert!(!live.is_active());
            let hashes = recorded_hashes();
            if fail == BLIP_ADD_FOR_COORDS {
                assert_eq!(count(BLIP_ADD_FOR_COORDS), 1);
                assert_eq!(count(SET_BLIP_COORDS), 0, "chain stops at the failing call");
            } else {
                assert_eq!(count(BLIP_ADD_FOR_COORDS), 1);
                assert_eq!(count(SET_BLIP_COORDS), 1);
            }
            assert!(hashes.contains(&fail));
        }
    }

    #[test]
    fn zero_blip_handle_reports_blip_0_and_stays_inactive() {
        reset();
        BLIP_HANDLE.with(|h| *h.borrow_mut() = 0);
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert!(out[1].ends_with("blip=0"));
        assert_eq!(count(BLIP_ADD_FOR_COORDS), 1);
        assert_eq!(count(SET_BLIP_COORDS), 0);
        assert!(!live.is_active());
    }

    #[test]
    fn second_press_inside_refresh_reuses_blip_then_refreshes_after_interval() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
        let first = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert!(first[1].ends_with("blip=1"));
        assert_eq!(count(BLIP_ADD_FOR_COORDS), 1);
        assert_eq!(count(SET_BLIP_COORDS), 1);

        let second = live.on_action(&ctx(&caps, Some(PET), "dog", 1500));
        assert_eq!(second.len(), 2, "{second:?}");
        assert_eq!(
            second[0],
            "interact: fence hint nearest=fence.place.a dist=36.1 blip=1"
        );
        assert_eq!(count(BLIP_ADD_FOR_COORDS), 1, "throttled: no second blip");
        assert_eq!(count(SET_BLIP_COORDS), 1);

        let third = live.on_action(&ctx(&caps, Some(PET), "dog", 2500));
        assert!(third[0].ends_with("blip=1"));
        assert_eq!(count(BLIP_ADD_FOR_COORDS), 2);
        assert_eq!(count(SET_BLIP_COORDS), 2);
        assert!(live.is_active());
    }

    #[test]
    fn on_disable_is_native_free_and_next_tick_removes_the_blip() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
        let out = live.on_action(&ctx(&caps, Some(PET), "dog", 1000));
        assert!(out[1].ends_with("blip=1"));
        assert!(live.is_active());
        let before = recorded().len();

        let disabled = live.on_disable();
        assert!(disabled.is_empty(), "on_disable never logs a fake release");
        assert_eq!(recorded().len(), before, "on_disable must stay local-only");
        assert!(live.is_active(), "owned blip is still pending release");

        let cleared = live.tick(&disabled_ctx(&caps));
        assert_eq!(cleared, vec!["fence: hint cleared ok=1 reason=ready".to_string()]);
        let last = recorded().last().cloned().unwrap();
        assert_eq!(last.0, REMOVE_BLIP);
        assert_eq!(last.1, vec![1], "REMOVE_BLIP gets the created blip handle");
        assert_eq!(count(REMOVE_BLIP), 1);
        assert!(!live.is_active());

        let after = recorded().len();
        assert!(live.tick(&disabled_ctx(&caps)).is_empty());
        assert_eq!(recorded().len(), after, "release happens exactly once");
    }

    #[test]
    fn on_disable_without_owned_blip_stays_inert() {
        reset();
        let caps = CapabilityTable::embedded();
        let mut live = FenceLive::with_config(confirmed_cfg(), recorder);
        assert!(live.on_disable().is_empty());
        assert!(!live.is_active());
        assert!(live.tick(&disabled_ctx(&caps)).is_empty());
        assert!(recorded_hashes().is_empty());
    }
}
