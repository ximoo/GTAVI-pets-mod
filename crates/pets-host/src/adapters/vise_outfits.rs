//! `OutfitCatalogPort` adapter over the single `AssetProvider` catalogue (§12.6 / §5.5), plus
//! the cross-frame native outfit transaction host.
//!
//! `OutfitCatalog` / `PetOutfitProvider` is a *view* of `AssetEntry` rows, never a second
//! truth: `entries` / `find` derive `model::OutfitEntry` on demand from `AssetProvider`.
//! Confirm drives `_REQUEST_MODEL_OUTFIT` -> `_HAS_OUTFIT_REQUEST_LOADED` ->
//! `_APPLY_INVENTORY_ITEM_TO_PED` -> `flush_active_to_roster` + atomic save ->
//! `_RELEASE_OUTFIT_REQUEST` on a later frame, all via named `pets_abi::natives` symbols.

use std::path::PathBuf;

use pets_abi::natives::{
    INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED,
    MISC::{_HAS_OUTFIT_REQUEST_LOADED, _RELEASE_OUTFIT_REQUEST},
    VISE::_REQUEST_MODEL_OUTFIT,
};
use pets_abi::VISE_OK;
use pets_core::api::legacy::bonding;
use pets_core::api::legacy::outfit::{self, OutfitChoice, OutfitPhase, OutfitTransaction, OutfitSink};
use pets_core::api::legacy::ports_assets::{as_model_outfit, PetOutfitProvider};
use pets_core::api::legacy::persist;
use pets_core::api::legacy::pet::{self, Entity};
use pets_core::api::legacy::platform::K_LOOK_WAIT_FRAMES;
use pets_core::model::{AssetId, OutfitEntry};
use pets_core::ports::{AssetProvider, OutfitCatalogPort};
use pets_native::NativeResult;

use crate::log_line;

/// Authoritative named symbols for the four-step native chain (no bare hashes).
pub const OUTFIT_NATIVE_SYMBOLS: [&str; 4] = [
    "VISE::_REQUEST_MODEL_OUTFIT",
    "MISC::_HAS_OUTFIT_REQUEST_LOADED",
    "INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED",
    "MISC::_RELEASE_OUTFIT_REQUEST",
];

/// Resolve one declared symbol to its generated `pets_abi::natives` hash.
pub fn resolve_outfit_native(symbol: &str) -> Option<u64> {
    match symbol {
        "VISE::_REQUEST_MODEL_OUTFIT" => Some(_REQUEST_MODEL_OUTFIT),
        "MISC::_HAS_OUTFIT_REQUEST_LOADED" => Some(_HAS_OUTFIT_REQUEST_LOADED),
        "INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED" => Some(_APPLY_INVENTORY_ITEM_TO_PED),
        "MISC::_RELEASE_OUTFIT_REQUEST" => Some(_RELEASE_OUTFIT_REQUEST),
        _ => None,
    }
}

/// Zero-storage `OutfitCatalogPort` view over any `AssetProvider` (typically `AssetCatalog`).
pub struct OutfitCatalogAdapter<'a, T: AssetProvider + ?Sized> {
    catalog: &'a T,
}

impl<'a, T: AssetProvider + ?Sized> OutfitCatalogAdapter<'a, T> {
    pub fn new(catalog: &'a T) -> Self {
        // Boot wiring reaches this view from the single `AssetProvider`; emit the required
        // `outfit: catalog loaded native=<n> injected=<0>` line once at that point.
        emit(outfit::catalog_log_line(catalog));
        Self { catalog }
    }
}

impl<T: AssetProvider + ?Sized> OutfitCatalogPort for OutfitCatalogAdapter<'_, T> {
    fn entries(&self, species: &str) -> Vec<OutfitEntry> {
        self.catalog
            .outfit_catalog()
            .into_iter()
            .filter(|v| species.is_empty() || v.species.iter().any(|s| s == species))
            .filter_map(|v| as_model_outfit(v.entry))
            .collect()
    }

    fn find(&self, id: &AssetId) -> Option<OutfitEntry> {
        let view = self.catalog.resolve_outfit(id.as_str())?;
        as_model_outfit(view.entry)
    }
}

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

struct LiveOutfitSink;

impl OutfitSink for LiveOutfitSink {
    fn flush_active_to_roster(&mut self) {
        pet::pet_with(|p| p.flush_active_to_roster());
    }
}

fn emit(line: String) -> String {
    log_line(&line);
    line
}

/// Cross-frame host executor for one native look outfit transaction.
///
/// Refusals never reach the archive commit; every non-refused request is released on a frame
/// strictly later than `_APPLY_INVENTORY_ITEM_TO_PED`.
pub struct OutfitHost {
    pub tx: OutfitTransaction,
    dir: PathBuf,
    invoke: NativeInvoke,
    frame: u64,
    max_frames: u64,
    pending_release: Option<(String, (u64, u64), u64)>,
}

impl OutfitHost {
    pub fn new(dir: PathBuf, invoke: NativeInvoke) -> Self {
        Self {
            tx: OutfitTransaction::new(),
            dir,
            invoke,
            frame: 0,
            max_frames: K_LOOK_WAIT_FRAMES as u64,
            pending_release: None,
        }
    }

    /// Live host with the production VISE invoker and an explicit plugin directory.
    pub fn for_dir(dir: PathBuf) -> Self {
        Self::new(dir, production_invoke)
    }

    /// Test/constructor hook for a bounded wait; production uses `K_LOOK_WAIT_FRAMES`.
    pub fn with_limit(dir: PathBuf, invoke: NativeInvoke, max_frames: u64) -> Self {
        let mut host = Self::new(dir, invoke);
        host.max_frames = max_frames;
        host
    }

    pub fn production() -> Self {
        let dir = crate::log_dir().cloned().unwrap_or_default();
        Self::new(dir, production_invoke)
    }

    pub fn frame(&self) -> u64 { self.frame }

    /// True while a request is pending, a refusal still owes its release, or a save awaits
    /// its later-frame release.
    pub fn busy(&self) -> bool {
        !self.tx.is_idle() || self.pending_release.is_some()
    }

    /// Boot-time `outfit: catalog loaded native=<n> injected=<0>` line.
    pub fn catalog_log(&self, catalog: &dyn AssetProvider) -> String {
        emit(outfit::catalog_log_line(catalog))
    }

    /// Capability-gated confirm: non-dog species are denied before any native call or save.
    pub fn confirm<S: pets_core::api::legacy::capability::CapabilityState + ?Sized>(
        &mut self,
        state: &S,
        species: &str,
        uid: &str,
        choice: &OutfitChoice,
    ) -> Vec<String> {
        let mut logs: Vec<String> = outfit::gate_choice(state, species, choice)
            .into_iter().map(emit).collect();
        if !logs.is_empty() || !self.tx.is_idle() {
            return logs;
        }
        let line = match self.tx.begin(uid, choice.clone()) {
            Ok(line) => line,
            Err(_) => return logs,
        };
        logs.push(emit(line));
        let invoke = self.invoke;
        let Some(result) = invoke(_REQUEST_MODEL_OUTFIT, &[choice.model, choice.look as u64]) else {
            if let Some(line) = self.tx.request_failed() {
                logs.push(emit(line));
            }
            return logs;
        };
        let handle = (result.u64(0), result.u64(1));
        if let Some(line) = self.tx.accept_request(handle) {
            logs.push(emit(line));
        }
        logs
    }

    /// Advance the cross-frame chain by one frame. Returns the exact design log lines.
    pub fn tick(&mut self, ped: Entity) -> Vec<String> {
        self.frame = self.frame.saturating_add(1);
        let mut logs = Vec::new();
        self.flush_release(&mut logs);
        if self.tx.phase == OutfitPhase::Refused && self.pending_release.is_none() {
            self.tx.finish();
        }
        if self.tx.phase != OutfitPhase::Requested {
            return logs;
        }
        self.tx.tick();
        let Some(request) = self.tx.request else { return logs };
        if self.tx.frames > self.max_frames {
            if let Some(line) = self.tx.refuse("load_timeout") {
                logs.push(emit(line));
            }
            self.schedule_release(request);
            return logs;
        }
        let invoke = self.invoke;
        let Some(loaded) = invoke(_HAS_OUTFIT_REQUEST_LOADED, &[request.0, request.1]) else {
            if let Some(line) = self.tx.refuse("native_failed") {
                logs.push(emit(line));
            }
            self.schedule_release(request);
            return logs;
        };
        if !loaded.bool(0) {
            return logs;
        }
        if let Some(line) = self.tx.loaded() {
            logs.push(emit(line));
        }
        let Some(applied) = invoke(
            _APPLY_INVENTORY_ITEM_TO_PED,
            &[ped.a, ped.b, request.0, request.1, 0],
        ) else {
            if let Some(line) = self.tx.refuse("apply_failed") {
                logs.push(emit(line));
            }
            self.schedule_release(request);
            return logs;
        };
        if !applied.bool(0) {
            if let Some(line) = self.tx.refuse("apply_failed") {
                logs.push(emit(line));
            }
            self.schedule_release(request);
            return logs;
        }
        if let Some(line) = self.tx.applied() {
            logs.push(emit(line));
        }
        let uid = self.tx.uid.clone();
        let choice = self.tx.choice.clone();
        match (uid.as_str(), choice.as_ref()) {
            (uid, Some(choice)) if !uid.is_empty() => match self.commit(uid, choice) {
                Ok(commit) => {
                    let saved_line = commit.saved_log;
                    let state_line = self.tx.saved();
                    debug_assert_eq!(state_line.as_deref(), Some(saved_line.as_str()));
                    logs.push(emit(saved_line));
                }
                Err(reason) => {
                    if let Some(line) = self.tx.refuse(reason) {
                        logs.push(emit(line));
                    }
                }
            },
            _ => {
                if let Some(line) = self.tx.refuse("invalid_choice") {
                    logs.push(emit(line));
                }
            }
        }
        self.schedule_release(request);
        logs
    }

    /// Back / rollback / shutdown: drop the pending request without touching the real pet.
    /// A refusal that already cleared `tx.request` (`load_timeout` / `native_failed` /
    /// `apply_failed`) keeps its handle in `pending_release`; rollback must still release it
    /// exactly once instead of silently dropping it.
    pub fn rollback(&mut self) -> Vec<String> {
        let mut logs = Vec::new();
        let id = self.tx.choice.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        if let Some(handle) = self.tx.cancel() {
            let _ = (self.invoke)(_RELEASE_OUTFIT_REQUEST, &[handle.0, handle.1]);
            logs.push(emit(outfit::released_log(&id)));
        } else if let Some((pending_id, handle, _)) = self.pending_release.take() {
            let _ = (self.invoke)(_RELEASE_OUTFIT_REQUEST, &[handle.0, handle.1]);
            logs.push(emit(outfit::released_log(&pending_id)));
            self.tx.finish();
        }
        self.pending_release = None;
        logs
    }

    /// Local-only shutdown: drop any live request or scheduled release handle without
    /// invoking `_RELEASE_OUTFIT_REQUEST` (natives are only valid on the script tick thread).
    pub fn discard_local(&mut self) {
        let _ = self.tx.cancel();
        self.pending_release = None;
    }

    fn schedule_release(&mut self, request: (u64, u64)) {
        let id = self.tx.choice.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        // Strictly later frame than apply / refusal; never the same frame.
        self.pending_release = Some((id, request, self.frame));
    }

    fn flush_release(&mut self, logs: &mut Vec<String>) {
        let Some((_, _, after_frame)) = self.pending_release else { return };
        if self.frame <= after_frame {
            return;
        }
        let Some((id, request, _)) = self.pending_release.take() else { return };
        let _ = (self.invoke)(_RELEASE_OUTFIT_REQUEST, &[request.0, request.1]);
        if self.tx.phase == OutfitPhase::Saved {
            if let Some(line) = self.tx.released() {
                logs.push(emit(line));
            }
            self.tx.finish();
        } else {
            logs.push(emit(outfit::released_log(&id)));
            if self.tx.phase == OutfitPhase::Refused {
                self.tx.finish();
            }
        }
    }

    fn commit(&self, uid: &str, choice: &OutfitChoice) -> Result<outfit::OutfitCommit, &'static str> {
        if self.dir.as_os_str().is_empty() {
            return Err(outfit::OutfitCommitError::PersistFailed.reason());
        }
        // Live process: flush the active companion into the in-memory roster and commit from
        // that live snapshot (never overwrite newer live state with a stale disk read).
        // When no live roster entry exists (offline host), fall back to the archive files.
        let live = pet::pet_with(|p| {
            p.flush_active_to_roster();
            if p.roster.find(uid).is_some() {
                Some((p.bond_cfg, p.roster.clone(), p.settings.clone()))
            } else {
                None
            }
        });
        let (mut file, mut settings, live_commit) = match live {
            Some((tuning, roster, settings)) => (
                bonding::BondingFile { tuning, roster },
                settings,
                true,
            ),
            None => {
                let cfg = pets_core::api::load_config(&self.dir);
                let settings = persist::settings_load(&self.dir);
                let file = bonding::bonding_load(&self.dir, &settings, cfg.max_bonded.max(1) as usize);
                (file, settings, false)
            }
        };
        let commit = outfit::apply_outfit(
            &self.dir, &mut file, &mut settings, &mut LiveOutfitSink, uid, choice,
        ).map_err(|err| err.reason())?;
        if live_commit {
            pet::pet_with(|p| {
                p.settings = settings;
                if let Some(entry) = p.roster.find_mut(uid) {
                    entry.outfit_id = choice.id.clone();
                }
                p.dirty = true;
            });
        }
        Ok(commit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pets_core::api::legacy::assets::{embedded_whitelist, AssetCatalog, AssetsLimits, LoadInput};
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::assets::EMBEDDED_ROOT_MANIFEST;
    use std::cell::RefCell;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static MODE: RefCell<u32> = const { RefCell::new(0) };
        static FALSE_FRAMES: RefCell<u32> = const { RefCell::new(0) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pets-vise-outfit-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// MODE: 0 = happy path, 1 = refused request (16 zero bytes), 2 = apply returns false.
    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        let mode = MODE.with(|m| *m.borrow());
        if id == _REQUEST_MODEL_OUTFIT {
            return Some(NativeResult::from_vise_returns(
                if mode == 1 { &[0, 0, 0, 0] } else { &[0x1122, 0x3344, 0, 0] },
            ));
        }
        if id == _HAS_OUTFIT_REQUEST_LOADED {
            let remaining = FALSE_FRAMES.with(|f| {
                let mut f = f.borrow_mut();
                let hit = *f > 0;
                if hit { *f -= 1; }
                hit
            });
            return Some(NativeResult::from_vise_returns(&[u64::from(!remaining), 0, 0, 0]));
        }
        if id == _APPLY_INVENTORY_ITEM_TO_PED {
            return Some(NativeResult::from_vise_returns(
                &[u64::from(mode != 2), 0, 0, 0],
            ));
        }
        Some(NativeResult::default())
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        MODE.with(|m| *m.borrow_mut() = 0);
        FALSE_FRAMES.with(|f| *f.borrow_mut() = 0);
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn calls(id: u64) -> usize {
        RECORDED.with(|r| r.borrow().iter().filter(|(i, _)| *i == id).count())
    }

    fn hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(i, _)| *i).collect())
    }

    fn catalog() -> AssetCatalog {
        AssetCatalog::load(&LoadInput {
            root_manifest: EMBEDDED_ROOT_MANIFEST,
            mod_version: "0.1.0",
            capabilities: CapabilityTable::embedded(),
            limits: AssetsLimits::embedded(),
            whitelist: embedded_whitelist(),
            pack_reader: &|_| None,
        })
    }

    const FIRST_ID: &str = "pets.outfit.crm_dog_boxer_f_00.4C051B3F";

    fn choice() -> OutfitChoice {
        outfit::resolve_choice(&catalog(), FIRST_ID).unwrap()
    }

    fn seeded_dir(tag: &str) -> PathBuf {
        let dir = temp_dir(tag);
        let mut settings = persist::Settings::default();
        settings.active_uid = "uid-1".into();
        settings.breed_id = "crm_dog_boxer_f_00".into();
        let pet = pets_core::api::legacy::bonding::BondedPet::new_world_adopt(
            "uid-1".into(), "Rex".into(), pets_core::api::legacy::breeds::Species::Dog,
            "crm_dog_boxer_f_00".into(), 0x696AD784718503C1, 0x4C051B3F, 1000,
        );
        let mut roster = pets_core::api::legacy::bonding::Roster::new(3);
        roster.pets.push(pet);
        roster.active_uid = "uid-1".into();
        let file = pets_core::api::legacy::bonding::BondingFile {
            tuning: Default::default(),
            roster,
        };
        assert!(pets_core::api::legacy::persist::settings_save(&dir, &settings));
        assert!(pets_core::api::legacy::bonding::bonding_save(&dir, &file));
        dir
    }

    fn ped() -> Entity { Entity::new(0x1000, 7) }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(resolve_outfit_native("VISE::_REQUEST_MODEL_OUTFIT"), Some(_REQUEST_MODEL_OUTFIT));
        assert_eq!(resolve_outfit_native("MISC::_HAS_OUTFIT_REQUEST_LOADED"), Some(_HAS_OUTFIT_REQUEST_LOADED));
        assert_eq!(resolve_outfit_native("INVENTORY::_APPLY_INVENTORY_ITEM_TO_PED"), Some(_APPLY_INVENTORY_ITEM_TO_PED));
        assert_eq!(resolve_outfit_native("MISC::_RELEASE_OUTFIT_REQUEST"), Some(_RELEASE_OUTFIT_REQUEST));
        assert_eq!(resolve_outfit_native("MISC::_UNKNOWN_OUTFIT"), None);
        assert_eq!(OUTFIT_NATIVE_SYMBOLS.len(), 4);
        assert_eq!(_REQUEST_MODEL_OUTFIT, 0x564953454D4F5231);
        assert_eq!(_HAS_OUTFIT_REQUEST_LOADED, 0xFCB8DFE9665755DB);
        assert_eq!(_APPLY_INVENTORY_ITEM_TO_PED, 0x33E80177B03DA5B6);
        assert_eq!(_RELEASE_OUTFIT_REQUEST, 0x73D9CF64D8561193);
    }

    #[test]
    fn outfit_view_derives_from_single_asset_provider() {
        let c = catalog();
        let view = OutfitCatalogAdapter::new(&c);
        let for_dog = view.entries("dog");
        assert_eq!(for_dog.len(), 132);
        assert_eq!(for_dog.len(), AssetProvider::list(&c, pets_core::model::AssetKind::Outfit, "dog").len());
        let first = &for_dog[0];
        assert_eq!(view.find(&first.id), Some(first.clone()));
        assert_eq!(view.find(&"missing.outfit.id".to_string()), None);
    }

    #[test]
    fn catalog_log_reports_all_native_looks_and_no_injected() {
        let c = catalog();
        let host = OutfitHost::new(PathBuf::new(), recorder);
        assert_eq!(host.catalog_log(&c), "outfit: catalog loaded native=162 injected=0");
    }

    #[test]
    fn six_log_lines_and_four_native_calls_in_cross_frame_order() {
        reset();
        let dir = seeded_dir("happy");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let mut logs = vec![host.catalog_log(&catalog())];
        logs.extend(host.confirm(&caps, "dog", "uid-1", &picked));
        logs.extend(host.tick(ped()));
        logs.extend(host.tick(ped()));
        assert_eq!(logs, vec![
            "outfit: catalog loaded native=162 injected=0",
            "outfit: request id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F collection=none",
            "outfit: loaded id=pets.outfit.crm_dog_boxer_f_00.4C051B3F frames=1",
            "outfit: applied uid=uid-1 id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F outfit=0x000000000000112200003344",
            "outfit: saved uid=uid-1 id=pets.outfit.crm_dog_boxer_f_00.4C051B3F",
            "outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F",
        ]);
        assert_eq!(hashes(), vec![
            _REQUEST_MODEL_OUTFIT, _HAS_OUTFIT_REQUEST_LOADED,
            _APPLY_INVENTORY_ITEM_TO_PED, _RELEASE_OUTFIT_REQUEST,
        ]);
        assert_eq!(RECORDED.with(|r| r.borrow()[2].1.clone()), vec![0x1000, 7, 0x1122, 0x3344, 0]);
        assert!(host.tx.is_idle());
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, FIRST_ID);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_is_on_a_strictly_later_frame_than_apply() {
        reset();
        let dir = seeded_dir("frame");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        assert_eq!(host.tick(ped()).len(), 3); // loaded + applied + saved (no release)
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        assert_eq!(host.tx.phase, OutfitPhase::Saved);
        assert_eq!(host.tick(ped()), vec![
            "outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(host.tx.is_idle());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn waiting_frames_are_counted_before_loaded() {
        reset();
        FALSE_FRAMES.with(|f| *f.borrow_mut() = 3);
        let dir = seeded_dir("wait");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        assert!(host.tick(ped()).is_empty());
        assert!(host.tick(ped()).is_empty());
        assert!(host.tick(ped()).is_empty());
        assert_eq!(calls(_HAS_OUTFIT_REQUEST_LOADED), 3);
        let loaded = host.tick(ped());
        assert_eq!(loaded[0], "outfit: loaded id=pets.outfit.crm_dog_boxer_f_00.4C051B3F frames=4");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn zero_handle_refusal_logs_and_writes_nothing() {
        reset();
        MODE.with(|m| *m.borrow_mut() = 1);
        let dir = seeded_dir("refused");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let logs = host.confirm(&caps, "dog", "uid-1", &picked);
        assert_eq!(logs, vec![
            "outfit: request id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F collection=none",
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=request_refused",
        ]);
        assert!(host.tick(ped()).is_empty());
        assert_eq!(hashes(), vec![_REQUEST_MODEL_OUTFIT]);
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn capability_denial_blocks_all_native_calls_and_saves() {
        reset();
        let dir = seeded_dir("cap");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        assert_eq!(host.confirm(&caps, "cat", "uid-1", &picked), vec![
            "capability: denied species=cat action=wear_outfit reason=no_outfit_label",
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=no_outfit_label",
        ]);
        assert!(hashes().is_empty());
        assert!(host.tick(ped()).is_empty());
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_failure_refuses_and_releases_without_save() {
        reset();
        MODE.with(|m| *m.borrow_mut() = 2);
        let dir = seeded_dir("applyfail");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let first = host.tick(ped());
        assert_eq!(first[0], "outfit: loaded id=pets.outfit.crm_dog_boxer_f_00.4C051B3F frames=1");
        assert_eq!(first[1],
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=apply_failed");
        assert!(!first.iter().any(|l| l.starts_with("outfit: saved")));
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        let second = host.tick(ped());
        assert_eq!(second,
            vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_after_apply_failure_releases_scheduled_handle_exactly_once() {
        // Same frame: apply fails on frame 1 and schedules the release; rollback before the
        // next tick still releases that handle once (never zero, never twice).
        reset();
        MODE.with(|m| *m.borrow_mut() = 2);
        let dir = seeded_dir("rollback-same");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let first = host.tick(ped());
        assert!(first.iter().any(|l| l.contains("reason=apply_failed")));
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        let logs = host.rollback();
        assert_eq!(logs, vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(!host.busy());
        assert!(host.tick(ped()).is_empty());
        assert!(host.rollback().is_empty());
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        let _ = fs::remove_dir_all(&dir);

        // Next frame: the scheduled release flushes on tick 2, then rollback is a no-op.
        reset();
        MODE.with(|m| *m.borrow_mut() = 2);
        let dir = seeded_dir("rollback-next");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let first = host.tick(ped());
        assert!(first.iter().any(|l| l.contains("reason=apply_failed")));
        let second = host.tick(ped());
        assert_eq!(second, vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(host.rollback().is_empty());
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1, "no duplicate release");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_after_timeout_refusal_releases_scheduled_handle_exactly_once() {
        reset();
        FALSE_FRAMES.with(|f| *f.borrow_mut() = 1_000);
        let dir = seeded_dir("rollback-timeout");
        let mut host = OutfitHost::with_limit(dir.clone(), recorder, 2);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        assert!(host.tick(ped()).is_empty());
        assert!(host.tick(ped()).is_empty());
        let timed_out = host.tick(ped());
        assert!(timed_out.iter().any(|l| l.contains("reason=load_timeout")));
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        let logs = host.rollback();
        assert_eq!(logs, vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(!host.busy());
        let _ = host.rollback();
        assert!(host.tick(ped()).is_empty());
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1, "refusal path releases exactly once");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_status_failure_refuses_without_save_or_release() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(_REQUEST_MODEL_OUTFIT));
        let dir = seeded_dir("status");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let logs = host.confirm(&caps, "dog", "uid-1", &picked);
        assert_eq!(logs[1],
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=native_failed");
        assert!(host.tick(ped()).is_empty());
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_failure_refuses_without_saved_log_and_still_releases() {
        reset();
        let dir = seeded_dir("savefail");
        let bonding_path = dir.join("GTA-VI-PETs").join("bonding.dat");
        let mut ro = fs::metadata(&bonding_path).unwrap().permissions();
        ro.set_readonly(true);
        fs::set_permissions(&bonding_path, ro).unwrap();
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let first = host.tick(ped());
        assert!(first.iter().any(|l| l.contains("reason=save_failed")));
        assert!(!first.iter().any(|l| l.starts_with("outfit: saved")));
        let second = host.tick(ped());
        assert_eq!(second,
            vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rollback_releases_pending_request_without_applying() {
        reset();
        let dir = seeded_dir("rollback");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let logs = host.rollback();
        assert_eq!(logs,
            vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(hashes(), vec![_REQUEST_MODEL_OUTFIT, _RELEASE_OUTFIT_REQUEST]);
        assert!(host.tx.is_idle());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disable_and_shutdown_release_a_live_request_exactly_once() {
        // F4: the disable / shutdown path releases the in-flight request through
        // `_RELEASE_OUTFIT_REQUEST` once and marks the look result as failed (retry allowed).
        reset();
        let dir = seeded_dir("disable");
        let mut outfit = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = outfit.confirm(&caps, "dog", "uid-1", &picked);
        assert!(outfit.busy(), "request accepted and still live");
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);

        let mut ped_slot = Some(ped());
        let mut result: Option<(Entity, u32, bool)> = None;
        let logs = crate::pet_host::release_outfit_on_disable(&mut outfit, &mut ped_slot, &mut result);
        assert_eq!(logs,
            vec!["outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(hashes(), vec![_REQUEST_MODEL_OUTFIT, _RELEASE_OUTFIT_REQUEST]);
        assert!(!outfit.busy());
        assert!(ped_slot.is_none());
        assert_eq!(result, Some((ped(), picked.look, false)));

        // Calling it again (disable then shutdown) must not release a second time.
        let again = crate::pet_host::release_outfit_on_disable(&mut outfit, &mut ped_slot, &mut result);
        assert!(again.is_empty());
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn poll_timeout_refuses_logs_and_releases_on_a_later_frame_without_save() {
        reset();
        FALSE_FRAMES.with(|f| *f.borrow_mut() = 1_000);
        let dir = seeded_dir("timeout");
        let mut host = OutfitHost::with_limit(dir.clone(), recorder, 2);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        assert!(host.busy());
        assert!(host.tick(ped()).is_empty());
        assert!(host.tick(ped()).is_empty());
        let timed_out = host.tick(ped());
        assert_eq!(timed_out, vec![
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=load_timeout".to_string()]);
        assert_eq!(hashes(), vec![
            _REQUEST_MODEL_OUTFIT,
            _HAS_OUTFIT_REQUEST_LOADED, _HAS_OUTFIT_REQUEST_LOADED,
        ]);
        assert!(host.busy());
        assert_eq!(host.tick(ped()), vec![
            "outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert!(!host.busy());
        assert_eq!(calls(_APPLY_INVENTORY_ITEM_TO_PED), 0);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loaded_poll_native_failure_refuses_logs_and_releases_without_save() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(_HAS_OUTFIT_REQUEST_LOADED));
        let dir = seeded_dir("loadfail");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let first = host.tick(ped());
        assert_eq!(first, vec![
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=native_failed".to_string()]);
        assert_eq!(calls(_APPLY_INVENTORY_ITEM_TO_PED), 0);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 0);
        let second = host.tick(ped());
        assert_eq!(second, vec![
            "outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F".to_string()]);
        assert_eq!(calls(_RELEASE_OUTFIT_REQUEST), 1);
        assert!(!host.busy());
        let reloaded = bonding::bonding_load(&dir, &persist::Settings::default(), 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, "");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refused_request_returns_to_idle_on_next_tick_without_apply_or_release() {
        reset();
        MODE.with(|m| *m.borrow_mut() = 1);
        let dir = seeded_dir("idle");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = choice();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        assert!(host.busy());
        assert!(host.tick(ped()).is_empty());
        assert!(!host.busy());
        assert_eq!(hashes(), vec![_REQUEST_MODEL_OUTFIT]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_restores_committed_outfit_id_through_single_catalog() {
        reset();
        let dir = seeded_dir("restore");
        let mut host = OutfitHost::new(dir.clone(), recorder);
        let caps = CapabilityTable::embedded();
        let picked = outfit::resolve_choice(&catalog(),
            "pets.outfit.crm_dog_shepherdgerman_m_00.14A6042A").unwrap();
        let _ = host.confirm(&caps, "dog", "uid-1", &picked);
        let _ = host.tick(ped());
        let _ = host.tick(ped());
        let saved_id = bonding::bonding_load(&dir, &persist::Settings::default(), 3)
            .roster.find("uid-1").unwrap().outfit_id.clone();
        let (restored, warn) = outfit::restore_choice(&catalog(), &saved_id);
        assert_eq!(warn, None);
        assert_eq!(restored.unwrap().look, 0x14A6042A);
        let _ = fs::remove_dir_all(&dir);
    }
}
