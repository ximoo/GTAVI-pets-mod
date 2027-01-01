//! §5.5 native-look outfit transaction, capability gate and archive commit.
//!
//! The outfit catalogue is a view over the single `AssetProvider` (never a second truth):
//! `OutfitChoice` is derived on demand from `PetOutfitProvider`, declared category labels stay
//! greyed until visual verification, and `Injected` sources remain disabled. The native
//! cross-frame chain is hosted outside this crate; here the pure phase machine, exact log
//! lines and the atomic `outfit_id` archive transaction live together so both can be tested
//! offline without a game process.

use std::path::Path;

use super::assets::AssetsLimits;
use super::bond::is_active_uid;
use super::capability::{self, Action, CapabilityState, Decision};
use crate::bonding::{bonding_save, BondingFile};
use crate::features::assets::EMBEDDED_PACKS;
use crate::log;
use crate::looks;
use crate::persist::{settings_save_active_view, Settings};
use crate::ports_assets::{OutfitCategory, OutfitView, PetOutfitProvider};

/// Declared provenance of one catalogue entry. Binary injection is reserved but disabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutfitSource {
    Native,
    Injected,
}

impl OutfitSource {
    pub fn from_key(s: &str) -> Self {
        if s == "injected" { Self::Injected } else { Self::Native }
    }

    pub fn key(self) -> &'static str {
        match self { Self::Native => "native", Self::Injected => "injected" }
    }
}

/// One resolved, native-backed outfit candidate. `greyed` holds until T5 visual verification
/// confirms that our declared category label matches the look's actual appearance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitChoice {
    pub id: String,
    pub model: u64,
    pub look: u32,
    pub collection: String,
    pub category: OutfitCategory,
    pub display_key: String,
    pub species: String,
    pub verified: bool,
    pub greyed: bool,
    pub source: OutfitSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutfitResolveError {
    NotFound,
    InvalidId,
    InjectedDisabled,
    NoNativeRefs,
}

impl OutfitResolveError {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::InvalidId => "invalid_id",
            Self::InjectedDisabled => "injected_disabled",
            Self::NoNativeRefs => "no_native_refs",
        }
    }
}

/// `outfit: catalog loaded native=<n> injected=<0>`
pub fn catalog_loaded_log(native: usize, injected: usize) -> String {
    format!("outfit: catalog loaded native={native} injected={injected}")
}

/// Count native outfit entries from `AssetProvider` (one truth) and emit the boot log line.
/// Injected entries are always zero because the source is disabled.
pub fn catalog_log_line<P: PetOutfitProvider + ?Sized>(provider: &P) -> String {
    let native = provider.outfit_catalog().iter()
        .filter(|v| source_of(v) == OutfitSource::Native
            && v.model_hash.is_some() && v.look.is_some())
        .count();
    catalog_loaded_log(native, 0)
}

fn source_of(v: &OutfitView<'_>) -> OutfitSource {
    v.meta.map(|m| OutfitSource::from_key(&m.source))
        .unwrap_or(OutfitSource::Native)
}

fn choice_of(view: OutfitView<'_>) -> Result<OutfitChoice, OutfitResolveError> {
    let source = source_of(&view);
    if source == OutfitSource::Injected {
        return Err(OutfitResolveError::InjectedDisabled);
    }
    let (Some(model), Some(look)) = (view.model_hash, view.look) else {
        return Err(OutfitResolveError::NoNativeRefs);
    };
    Ok(OutfitChoice {
        id: view.id.to_string(),
        model,
        look,
        collection: view.entry.native_refs.collection.clone().unwrap_or_else(|| "none".to_string()),
        category: view.category,
        display_key: view.display_key.to_string(),
        species: view.species.first().cloned().unwrap_or_default(),
        verified: view.verified,
        greyed: !view.verified,
        source,
    })
}

/// Resolve a stable `id` on demand from the single `AssetProvider` view.
pub fn resolve_choice<P: PetOutfitProvider + ?Sized>(
    provider: &P,
    id: &str,
) -> Result<OutfitChoice, OutfitResolveError> {
    if id.is_empty() || id.len() > AssetsLimits::embedded().max_id_len {
        return Err(OutfitResolveError::InvalidId);
    }
    let view = provider.resolve_outfit(id).ok_or(OutfitResolveError::NotFound)?;
    choice_of(view)
}

/// Resolve the catalog entry for one live `(model, look)` pair (the game asks for the look by
/// hash on the current pet model; the stable `outfit_id` and native refs come from the single
/// catalogue, never from a hand-built id).
pub fn resolve_look<P: PetOutfitProvider + ?Sized>(
    provider: &P,
    model: u64,
    look: u32,
) -> Result<OutfitChoice, OutfitResolveError> {
    if model == 0 || look == 0 {
        return Err(OutfitResolveError::NotFound);
    }
    let view = provider
        .outfit_catalog()
        .into_iter()
        .find(|v| v.model_hash == Some(model) && v.look == Some(look))
        .ok_or(OutfitResolveError::NotFound)?;
    choice_of(view)
}

/// `capability: denied species=<s> action=wear_outfit reason=no_outfit_label`
pub fn capability_gate<S: CapabilityState + ?Sized>(state: &S, species: &str) -> Decision {
    capability::allow(state, species, Action::WearOutfit)
}

/// Gate one candidate; returns exact log lines when denied (with no native call and no save).
pub fn gate_choice<S: CapabilityState + ?Sized>(
    state: &S,
    species: &str,
    choice: &OutfitChoice,
) -> Vec<String> {
    let decision = capability_gate(state, species);
    if decision.allowed {
        Vec::new()
    } else {
        vec![
            decision.log_line(species, Action::WearOutfit),
            refused_log(&choice.id, decision.reason),
        ]
    }
}

/// Restore a saved stable `outfit_id` after restart; unknown ids fall back to no outfit.
pub fn restore_choice<P: PetOutfitProvider + ?Sized>(
    provider: &P,
    saved_id: &str,
) -> (Option<OutfitChoice>, Option<String>) {
    if saved_id.is_empty() {
        return (None, None);
    }
    match resolve_choice(provider, saved_id) {
        Ok(choice) => (Some(choice), None),
        Err(_) => {
            let line = unknown_id_log(saved_id);
            (None, Some(line))
        }
    }
}

/// Format the 12-byte outfit request handle carried as two 64-bit cells.
pub fn request_hex(request: (u64, u64)) -> String {
    format!("0x{:016X}{:08X}", request.0, request.1)
}

pub fn request_log(id: &str, look: u32, collection: &str) -> String {
    format!("outfit: request id={id} look=0x{look:08X} collection={collection}")
}

pub fn refused_log(id: &str, reason: &str) -> String {
    format!("outfit: refused id={id} reason={reason}")
}

pub fn loaded_log(id: &str, frames: u64) -> String {
    format!("outfit: loaded id={id} frames={frames}")
}

pub fn applied_log(uid: &str, id: &str, look: u32, request: (u64, u64)) -> String {
    format!("outfit: applied uid={uid} id={id} look=0x{look:08X} outfit={}",
        request_hex(request))
}

pub fn saved_log(uid: &str, id: &str) -> String {
    format!("outfit: saved uid={uid} id={id}")
}

pub fn released_log(id: &str) -> String {
    format!("outfit: released id={id}")
}

pub fn unknown_id_log(id: &str) -> String {
    format!("outfit: unknown id={id} fallback=none")
}

/// Cross-frame transaction phases. `Saved` must precede `Released`; a refusal never reaches
/// `Applied` or `Saved` and therefore never writes an archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutfitPhase {
    Idle,
    Requested,
    Loaded,
    Applied,
    Saved,
    Released,
    Refused,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitTransaction {
    pub phase: OutfitPhase,
    pub uid: String,
    pub choice: Option<OutfitChoice>,
    pub request: Option<(u64, u64)>,
    pub frames: u64,
    pub reason: &'static str,
}

impl Default for OutfitTransaction {
    fn default() -> Self { Self::new() }
}

impl OutfitTransaction {
    pub fn new() -> Self {
        Self {
            phase: OutfitPhase::Idle,
            uid: String::new(),
            choice: None,
            request: None,
            frames: 0,
            reason: "none",
        }
    }

    pub fn is_idle(&self) -> bool { self.phase == OutfitPhase::Idle }

    /// Begin one transaction; returns the exact `outfit: request` line.
    pub fn begin(&mut self, uid: &str, choice: OutfitChoice) -> Result<String, &'static str> {
        if self.phase != OutfitPhase::Idle {
            return Err("busy");
        }
        let line = request_log(&choice.id, choice.look, &choice.collection);
        self.phase = OutfitPhase::Requested;
        self.uid = uid.to_string();
        self.choice = Some(choice);
        self.request = None;
        self.frames = 0;
        self.reason = "none";
        Ok(line)
    }

    /// Accept the 16-byte handle from `_REQUEST_MODEL_OUTFIT`; both cells zero is a refusal.
    pub fn accept_request(&mut self, handle: (u64, u64)) -> Option<String> {
        if self.phase != OutfitPhase::Requested {
            return None;
        }
        if handle == (0, 0) {
            return self.refuse("request_refused");
        }
        self.request = Some(handle);
        None
    }

    /// Native status failure for `_REQUEST_MODEL_OUTFIT`.
    pub fn request_failed(&mut self) -> Option<String> {
        (self.phase == OutfitPhase::Requested).then(|| self.refuse_required("native_failed"))
    }

    /// Advance one frame while waiting for the outfit request to stream in.
    pub fn tick(&mut self) {
        if self.phase == OutfitPhase::Requested {
            self.frames = self.frames.saturating_add(1);
        }
    }

    pub fn loaded(&mut self) -> Option<String> {
        if self.phase != OutfitPhase::Requested || self.request.is_none() {
            return None;
        }
        self.phase = OutfitPhase::Loaded;
        let id = self.choice.as_ref().map(|c| c.id.as_str()).unwrap_or_default();
        Some(loaded_log(id, self.frames))
    }

    pub fn applied(&mut self) -> Option<String> {
        if self.phase != OutfitPhase::Loaded {
            return None;
        }
        let (Some(choice), Some(request)) = (&self.choice, self.request) else { return None };
        self.phase = OutfitPhase::Applied;
        Some(applied_log(&self.uid, &choice.id, choice.look, request))
    }

    pub fn saved(&mut self) -> Option<String> {
        if self.phase != OutfitPhase::Applied {
            return None;
        }
        self.phase = OutfitPhase::Saved;
        let id = self.choice.as_ref().map(|c| c.id.as_str()).unwrap_or_default();
        Some(saved_log(&self.uid, id))
    }

    pub fn released(&mut self) -> Option<String> {
        if self.phase != OutfitPhase::Saved {
            return None;
        }
        self.phase = OutfitPhase::Released;
        let id = self.choice.as_ref().map(|c| c.id.as_str()).unwrap_or_default();
        Some(released_log(id))
    }

    /// Leave `Refused` / `Released` back to `Idle`; `Refused` must never have written a save.
    pub fn finish(&mut self) {
        if matches!(self.phase, OutfitPhase::Released | OutfitPhase::Refused) {
            *self = Self::new();
        }
    }

    /// Refuse an active transaction and drop its request handle (no archive write).
    pub fn refuse(&mut self, reason: &'static str) -> Option<String> {
        if self.choice.is_none() || self.phase == OutfitPhase::Idle {
            return None;
        }
        Some(self.refuse_required(reason))
    }

    fn refuse_required(&mut self, reason: &'static str) -> String {
        let id = self.choice.as_ref().map(|c| c.id.as_str()).unwrap_or_default();
        self.phase = OutfitPhase::Refused;
        self.request = None;
        self.reason = reason;
        refused_log(id, reason)
    }

    /// Cancel (Back / rollback) returns a live request handle that the host must release.
    pub fn cancel(&mut self) -> Option<(u64, u64)> {
        let handle = self.request.take();
        *self = Self::new();
        handle
    }
}

/// Live-side effects needed before mutating the active roster entry.
pub trait OutfitSink {
    fn flush_active_to_roster(&mut self);
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopSink;

impl OutfitSink for NoopSink {
    fn flush_active_to_roster(&mut self) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutfitCommitError {
    InvalidChoice,
    UnknownUid,
    PersistFailed,
}

impl OutfitCommitError {
    pub fn reason(self) -> &'static str {
        match self {
            Self::InvalidChoice => "invalid_choice",
            Self::UnknownUid => "unknown_uid",
            Self::PersistFailed => "save_failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitCommit {
    pub uid: String,
    pub old_id: String,
    pub id: String,
    pub active: bool,
    pub saved_log: String,
}

/// Commit one applied outfit to the archive truth (`bonding.dat` `outfit_id` plus the active
/// `pets.json` look cache), after `flush_active_to_roster()`. Both writes use tmp -> atomic
/// rename; a failure never produces a `outfit: saved` line.
pub fn apply_outfit(
    dir: &Path,
    bonding: &mut BondingFile,
    settings: &mut Settings,
    sink: &mut dyn OutfitSink,
    uid: &str,
    choice: &OutfitChoice,
) -> Result<OutfitCommit, OutfitCommitError> {
    if choice.source != OutfitSource::Native || choice.model == 0 || choice.look == 0 {
        return Err(OutfitCommitError::InvalidChoice);
    }
    if bonding.roster.find(uid).is_none() {
        return Err(OutfitCommitError::UnknownUid);
    }
    let active = is_active_uid(bonding, settings, uid);
    if active {
        sink.flush_active_to_roster();
    }
    let old_id = bonding.roster.find(uid)
        .map(|p| p.outfit_id.clone()).unwrap_or_default();
    if let Some(pet) = bonding.roster.find_mut(uid) {
        pet.outfit_id = choice.id.clone();
    }
    if active {
        let breed = bonding.roster.find(uid)
            .map(|p| if p.breed_id.is_empty() { settings.breed_id.clone() } else { p.breed_id.clone() })
            .unwrap_or_else(|| settings.breed_id.clone());
        looks::save_look(&mut settings.looks, &breed, choice.look);
    }
    let bonding_ok = bonding_save(dir, bonding);
    let settings_ok = !active || settings_save_active_view(dir, settings);
    if !bonding_ok || !settings_ok {
        log("outfit: persist failed reason=save_failed");
        return Err(OutfitCommitError::PersistFailed);
    }
    Ok(OutfitCommit {
        uid: uid.to_string(),
        old_id,
        id: choice.id.clone(),
        active,
        saved_log: saved_log(uid, &choice.id),
    })
}

/// Boot-time helper: emit the catalog line once for the embedded declarative packs.
pub fn embedded_catalog_line() -> String {
    let mut native = 0usize;
    for raw in EMBEDDED_PACKS {
        if let Ok(root) = crate::ports_assets::Json::parse(raw) {
            if let Some(entries) = root.array("entries") {
                for e in entries {
                    if e.string("kind") == Some("outfit")
                        && e.get("native_refs").and_then(|nr| nr.string("look_hash32")).is_some()
                    {
                        native = native.saturating_add(1);
                    }
                }
            }
        }
    }
    catalog_loaded_log(native, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::legacy::assets::{embedded_whitelist, AssetCatalog, AssetsLimits, LoadInput};
    use crate::api::legacy::capability::CapabilityTable;
    use crate::bonding::{bonding_load, BondingFile, BondedPet, Roster, RosterState};
    use crate::features::assets::EMBEDDED_ROOT_MANIFEST;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static TMP_SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pets-outfit-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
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
    const SHEPHERD_ID: &str = "pets.outfit.crm_dog_shepherdgerman_m_00.14A6042A";

    fn choice() -> OutfitChoice {
        resolve_choice(&catalog(), FIRST_ID).unwrap()
    }

    #[test]
    fn catalog_view_counts_all_162_native_looks_and_zero_injected() {
        let c = catalog();
        assert_eq!(catalog_log_line(&c), "outfit: catalog loaded native=162 injected=0");
        assert_eq!(embedded_catalog_line(), "outfit: catalog loaded native=162 injected=0");
        assert_eq!(c.outfit_catalog().len(), 162);
    }

    #[test]
    fn resolve_choice_derives_from_single_asset_provider_and_greys_unverified() {
        let c = catalog();
        let picked = resolve_choice(&c, FIRST_ID).unwrap();
        assert_eq!(picked.id, FIRST_ID);
        assert_eq!(picked.model, 0x696AD784718503C1);
        assert_eq!(picked.look, 0x4C051B3F);
        assert_eq!(picked.source, OutfitSource::Native);
        assert_eq!(picked.category, OutfitCategory::Custom);
        assert!(!picked.verified);
        assert!(picked.greyed);
        assert_eq!(picked.species, "dog");
        assert_eq!(picked.collection, "none");
        assert_eq!(resolve_choice(&c, SHEPHERD_ID).unwrap().look, 0x14A6042A);
    }

    #[test]
    fn resolve_look_finds_catalog_entry_by_model_and_look_hash() {
        let c = catalog();
        let by_look = resolve_look(&c, 0x696AD784718503C1, 0x4C051B3F).unwrap();
        assert_eq!(by_look, resolve_choice(&c, FIRST_ID).unwrap());
        let shepherd = resolve_look(&c, 0x1CFE14F55D98CE23, 0x14A6042A).unwrap();
        assert_eq!(shepherd.id, SHEPHERD_ID);
        assert_eq!(shepherd.model, 0x1CFE14F55D98CE23);
        assert_eq!(resolve_look(&c, 0x696AD784718503C1, 0x14A6042A).unwrap_err(),
            OutfitResolveError::NotFound);
        assert_eq!(resolve_look(&c, 0x696AD784718503C1, 0).unwrap_err(),
            OutfitResolveError::NotFound);
        assert_eq!(resolve_look(&c, 0, 0x4C051B3F).unwrap_err(),
            OutfitResolveError::NotFound);
    }

    #[test]
    fn resolve_choice_rejects_invalid_and_unknown_ids() {
        let c = catalog();
        assert_eq!(resolve_choice(&c, "").unwrap_err(), OutfitResolveError::InvalidId);
        assert_eq!(resolve_choice(&c, "missing").unwrap_err(), OutfitResolveError::NotFound);
        assert_eq!(OutfitResolveError::NotFound.as_str(), "not_found");
        assert_eq!(OutfitCommitError::PersistFailed.reason(), "save_failed");
    }

    #[test]
    fn capability_gate_denies_non_dog_species_with_exact_log_line() {
        let caps = CapabilityTable::embedded();
        let picked = choice();
        assert!(capability_gate(&caps, "dog").allowed);
        assert!(gate_choice(&caps, "dog", &picked).is_empty());
        let denied = gate_choice(&caps, "cat", &picked);
        assert_eq!(denied, vec![
            "capability: denied species=cat action=wear_outfit reason=no_outfit_label",
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=no_outfit_label",
        ]);
        assert_eq!(capability_gate(&caps, "horse").reason, "no_outfit_label");
        assert_eq!(capability_gate(&caps, "unknown").reason, "unknown_species");
    }

    #[test]
    fn exact_six_log_lines_in_transaction_order() {
        let mut tx = OutfitTransaction::new();
        let picked = choice();
        assert_eq!(catalog_loaded_log(162, 0), "outfit: catalog loaded native=162 injected=0");
        let mut logs = vec![catalog_loaded_log(162, 0)];
        assert_eq!(tx.begin("uid-1", picked.clone()).unwrap(),
            "outfit: request id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F collection=none");
        assert_eq!(tx.accept_request((0, 0)).as_deref(), Some(
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=request_refused"));
        tx.finish();
        assert!(tx.is_idle());
        assert_eq!(tx.phase, OutfitPhase::Idle);

        logs.push(tx.begin("uid-1", picked.clone()).unwrap());
        assert_eq!(tx.accept_request((0x1122, 0x3344)), None);
        tx.tick();
        tx.tick();
        logs.push(tx.loaded().unwrap());
        assert_eq!(logs[2],
            "outfit: loaded id=pets.outfit.crm_dog_boxer_f_00.4C051B3F frames=2");
        logs.push(tx.applied().unwrap());
        assert_eq!(logs[3],
            "outfit: applied uid=uid-1 id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F outfit=0x000000000000112200003344");
        logs.push(tx.saved().unwrap());
        assert_eq!(logs[4],
            "outfit: saved uid=uid-1 id=pets.outfit.crm_dog_boxer_f_00.4C051B3F");
        logs.push(tx.released().unwrap());
        assert_eq!(logs[5],
            "outfit: released id=pets.outfit.crm_dog_boxer_f_00.4C051B3F");
        assert_eq!(logs.len(), 6);
        assert_eq!(tx.phase, OutfitPhase::Released);
    }

    #[test]
    fn refused_transaction_never_reaches_applied_or_saved() {
        let mut tx = OutfitTransaction::new();
        let picked = choice();
        let _ = tx.begin("uid-1", picked);
        let line = tx.request_failed().unwrap();
        assert_eq!(line,
            "outfit: refused id=pets.outfit.crm_dog_boxer_f_00.4C051B3F reason=native_failed");
        assert_eq!(tx.phase, OutfitPhase::Refused);
        assert_eq!(tx.request, None);
        assert_eq!(tx.loaded(), None);
        assert_eq!(tx.applied(), None);
        assert_eq!(tx.saved(), None);
        assert_eq!(tx.released(), None);
        tx.finish();
        assert!(tx.is_idle());
    }

    #[test]
    fn begin_rejects_overlapping_transactions_and_cancel_returns_handle() {
        let mut tx = OutfitTransaction::new();
        let picked = choice();
        assert_eq!(tx.begin("uid-1", picked.clone()).as_deref(), Ok(
            "outfit: request id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F collection=none"));
        assert_eq!(tx.begin("uid-2", picked.clone()), Err("busy"));
        assert_eq!(tx.accept_request((0xAABB, 0xCCDD)), None);
        assert_eq!(tx.cancel(), Some((0xAABB, 0xCCDD)));
        assert!(tx.is_idle());
        assert_eq!(tx.begin("uid-2", picked).as_deref(), Ok(
            "outfit: request id=pets.outfit.crm_dog_boxer_f_00.4C051B3F look=0x4C051B3F collection=none"));
    }

    #[test]
    fn restore_choice_falls_back_honestly_on_unknown_id() {
        let c = catalog();
        assert_eq!(restore_choice(&c, ""), (None, None));
        let (Some(restored), None) = restore_choice(&c, FIRST_ID) else { panic!("expected restore") };
        assert_eq!(restored.id, FIRST_ID);
        assert_eq!(restored.look, 0x4C051B3F);
        let (none, Some(line)) = restore_choice(&c, "pets.outfit.removed") else { panic!("expected fallback") };
        assert!(none.is_none());
        assert_eq!(line, "outfit: unknown id=pets.outfit.removed fallback=none");
    }

    struct FlushCounter { flushes: usize }
    impl OutfitSink for FlushCounter {
        fn flush_active_to_roster(&mut self) { self.flushes += 1; }
    }

    fn sample_bonding() -> BondingFile {
        let mut pet = BondedPet::new_world_adopt(
            "uid-1".into(), "Rex".into(), crate::breeds::Species::Dog,
            "crm_dog_boxer_f_00".into(), 0x696AD784718503C1, 0x4C051B3F, 1000,
        );
        pet.uid = "uid-1".into();
        let mut roster = Roster::new(3);
        roster.pets.push(pet);
        roster.active_uid = "uid-1".into();
        BondingFile { tuning: Default::default(), roster }
    }

    #[test]
    fn apply_outfit_flushes_active_and_writes_both_atomic_truth_files() {
        let dir = temp_dir("commit");
        let mut file = sample_bonding();
        let mut settings = Settings::default();
        settings.active_uid = "uid-1".into();
        let mut sink = FlushCounter { flushes: 0 };
        let picked = resolve_choice(&catalog(), SHEPHERD_ID).unwrap();
        let commit = apply_outfit(&dir, &mut file, &mut settings, &mut sink, "uid-1", &picked).unwrap();
        assert_eq!(sink.flushes, 1);
        assert!(commit.active);
        assert_eq!(commit.saved_log,
            "outfit: saved uid=uid-1 id=pets.outfit.crm_dog_shepherdgerman_m_00.14A6042A");
        assert_eq!(file.roster.find("uid-1").unwrap().outfit_id, SHEPHERD_ID);

        let reloaded = bonding_load(&dir, &settings, 3);
        assert_eq!(reloaded.roster.find("uid-1").unwrap().outfit_id, SHEPHERD_ID);
        let text = fs::read_to_string(dir.join("GTA-VI-PETs").join("pets.json")).unwrap();
        assert!(text.contains(SHEPHERD_ID) || text.contains("14A6042A"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_outfit_rejects_unknown_uid_and_injected_choice_without_writes() {
        let dir = temp_dir("reject");
        let mut file = sample_bonding();
        let mut settings = Settings::default();
        let mut sink = FlushCounter { flushes: 0 };
        let picked = choice();
        assert_eq!(apply_outfit(&dir, &mut file, &mut settings, &mut sink, "missing", &picked)
            .unwrap_err(), OutfitCommitError::UnknownUid);
        let mut injected = picked.clone();
        injected.source = OutfitSource::Injected;
        assert_eq!(apply_outfit(&dir, &mut file, &mut settings, &mut sink, "uid-1", &injected)
            .unwrap_err(), OutfitCommitError::InvalidChoice);
        assert_eq!(sink.flushes, 0);
        assert_eq!(file.roster.find("uid-1").unwrap().outfit_id, "");
        assert!(!dir.join("GTA-VI-PETs").join("bonding.dat").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_outfit_to_stabled_entry_only_writes_bonding_dat() {
        let dir = temp_dir("stabled");
        let mut file = sample_bonding();
        file.roster.find_mut("uid-1").unwrap().state = RosterState::Stabled;
        file.roster.active_uid = String::new();
        let mut settings = Settings::default();
        settings.active_uid = String::new();
        let mut sink = FlushCounter { flushes: 0 };
        let picked = choice();
        let commit = apply_outfit(&dir, &mut file, &mut settings, &mut sink, "uid-1", &picked).unwrap();
        assert!(!commit.active);
        assert_eq!(sink.flushes, 0);
        assert_eq!(bonding_load(&dir, &settings, 3).roster.find("uid-1").unwrap().outfit_id,
            FIRST_ID);
        assert!(!dir.join("GTA-VI-PETs").join("pets.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn request_hex_preserves_both_handle_cells() {
        assert_eq!(request_hex((0, 0)), "0x000000000000000000000000");
        assert_eq!(request_hex((0xDEADBEEFCAFEBABE, 0x00112233)),
            "0xDEADBEEFCAFEBABE00112233");
    }
}
