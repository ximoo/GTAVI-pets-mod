//! Data-driven saddle-bag attach/storage policy with honest backend semantics and archive sync.
//!
//! Pure, offline-testable logic: capacity, allowed entry types and L/R attach points come from
//! `assets/mounts/*.json`, while the declarative native plan lives in `config/mount.json`.
//! Backend A is real inventory (only after verification); backend B honestly means "carried
//! entity attached to mount", never a car-trunk inventory claim. When neither backend is
//! confirmed the entry is blocked with zero native calls and no capacity number exposed.

use std::collections::BTreeMap;

use crate::features::capability::{self, Action, CapabilityState, Decision};
use crate::ports_assets::{AssetError, Json};

pub const SADDLEBAG_SCHEMA_VERSION: u32 = 1;
pub const EMBEDDED_MOUNTS_JSON: &str = include_str!("../../../../assets/mounts/pets.embedded.mounts.json");
pub const EMBEDDED_MOUNT_JSON: &str = include_str!("../../../../config/mount.json");

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    L,
    R,
}

impl Slot {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::L => "L",
            Self::R => "R",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "L" => Some(Self::L),
            "R" => Some(Self::R),
            _ => None,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::L => 0,
            Self::R => 1,
        }
    }

    pub fn from_index(i: usize) -> Option<Self> {
        match i {
            0 => Some(Self::L),
            1 => Some(Self::R),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// Neither real inventory nor carried-entity attach is confirmed: entry disabled.
    Blocked,
    /// Verified real inventory endpoint (backend A).
    Inventory,
    /// Verified carried-entity attach (backend B); UI must say "attached carried item".
    CarriedEntity,
}

impl Backend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Blocked => "none",
            Self::Inventory => "inventory",
            Self::CarriedEntity => "carried_entity",
        }
    }

    /// i18n display key; never a hardcoded UI string in code.
    pub fn display_key(self) -> &'static str {
        match self {
            Self::Blocked => "asset.pets.saddle_bag.disabled",
            Self::Inventory => "asset.pets.saddle_bag.inventory",
            Self::CarriedEntity => "asset.pets.saddle_bag.carried_entity",
        }
    }

    /// Only backend A may claim trunk-like inventory semantics.
    pub fn is_inventory_claim(self) -> bool {
        matches!(self, Self::Inventory)
    }
}

/// One saddle-bag entry decoded from `assets/mounts/*.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaddleBagPolicy {
    pub schema_version: u32,
    pub pack_id: String,
    pub entry_id: String,
    pub slots: Vec<Slot>,
    pub capacity_per_slot: usize,
    pub allowed_item_types: Vec<String>,
    pub attach_points: BTreeMap<Slot, String>,
    pub model_key: Option<String>,
    pub backend: String,
    pub t16_verified: bool,
    pub t15_verified: bool,
    pub signature_confirmed: bool,
}

impl SaddleBagPolicy {
    pub fn embedded() -> Self {
        MountManifest::embedded().bag
    }

    /// Effective backend; unverified declarations never become a live storage entry.
    pub fn backend(&self) -> Backend {
        if !self.t16_verified || !self.signature_confirmed || self.backend == "unverified" {
            return Backend::Blocked;
        }
        match self.backend.as_str() {
            "inventory" => Backend::Inventory,
            "carried_entity" => Backend::CarriedEntity,
            _ => Backend::Blocked,
        }
    }

    pub fn block_reason(&self) -> &'static str {
        if !self.signature_confirmed {
            "signature_unconfirmed"
        } else if !self.t16_verified || self.backend == "unverified" {
            "backend_unverified"
        } else {
            "backend_unknown"
        }
    }

    pub fn ui_display_key(&self) -> &'static str {
        self.backend().display_key()
    }

    /// No fake capacity number is exposed while storage is blocked.
    pub fn capacity_visible(&self) -> bool {
        self.backend() != Backend::Blocked
    }

    pub fn is_inventory_claim(&self) -> bool {
        self.backend().is_inventory_claim()
    }

    /// Data-driven `model=<m>` token for the attach log line (manifest key or attach point).
    pub fn model_for_slot(&self, slot: Slot) -> String {
        self.model_key.clone()
            .or_else(|| self.attach_points.get(&slot).cloned())
            .unwrap_or_default()
    }

    pub fn slot_supported(&self, slot: Slot) -> bool {
        self.slots.contains(&slot) && self.attach_points.contains_key(&slot)
    }

    pub fn item_type_allowed(&self, item_id: &str) -> bool {
        valid_item_id(item_id)
            && (self.allowed_item_types.is_empty()
                || self.allowed_item_types.iter().any(|t| item_id == t || item_id.starts_with(&format!("{t}:"))))
    }
}

/// Both declarative entries in one `assets/mounts/*.json` pack (tack + saddle bag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountManifest {
    pub schema_version: u32,
    pub pack_id: String,
    pub tack_verified: bool,
    pub bag: SaddleBagPolicy,
}

impl MountManifest {
    pub fn parse(mounts_json: &str, mount_cfg_json: &str) -> Result<Self, AssetError> {
        let root = Json::parse(mounts_json)?;
        if root.integer("schema_version") != Some(SADDLEBAG_SCHEMA_VERSION as i64) {
            return Err(AssetError::SchemaMismatch);
        }
        let pack_id = root.string("pack_id").ok_or(AssetError::SchemaMismatch)?.to_string();
        let entries = root.array("entries").ok_or(AssetError::SchemaMismatch)?;
        let tack = entries.iter()
            .find(|e| e.string("kind") == Some("mount_tack"))
            .ok_or(AssetError::SchemaMismatch)?;
        let bag = entries.iter()
            .find(|e| e.string("kind") == Some("saddle_bag"))
            .ok_or(AssetError::SchemaMismatch)?;
        let tack_constraints = tack.get("constraints").ok_or(AssetError::SchemaMismatch)?;
        let bag_constraints = bag.get("constraints").ok_or(AssetError::SchemaMismatch)?;

        let cfg_root = Json::parse(mount_cfg_json)?;
        let signature_confirmed = cfg_root.get("native_plan")
            .and_then(|p| p.boolean("signature_confirmed"))
            .ok_or(AssetError::SchemaMismatch)?;

        let declared_slots = bag_constraints.integer("slots")
            .or_else(|| tack_constraints.integer("slots"))
            .ok_or(AssetError::SchemaMismatch)?;
        let attach_json = bag_constraints.get("attach_points")
            .or_else(|| tack_constraints.get("attach_points"))
            .ok_or(AssetError::SchemaMismatch)?;
        let attach_obj = attach_json.as_object().ok_or(AssetError::SchemaMismatch)?;
        let mut attach_points = BTreeMap::new();
        for (k, v) in attach_obj {
            let slot = Slot::parse(k).ok_or(AssetError::SchemaMismatch)?;
            let point = v.as_str().filter(|s| !s.is_empty())
                .ok_or(AssetError::SchemaMismatch)?;
            attach_points.insert(slot, point.to_string());
        }
        // Manifest `slots` is a count (2 = L/R); keys in `attach_points` name the slots.
        if declared_slots != attach_points.len() as i64 || declared_slots <= 0 {
            return Err(AssetError::SchemaMismatch);
        }
        let slots: Vec<Slot> = attach_points.keys().copied().collect();
        let capacity_per_slot = usize::try_from(
            bag_constraints.integer("capacity_per_slot").ok_or(AssetError::SchemaMismatch)?
        ).map_err(|_| AssetError::SchemaMismatch)?;
        let allowed_item_types = bag_constraints.array("allowed_item_types")
            .ok_or(AssetError::SchemaMismatch)?
            .iter().map(|v| v.as_str().filter(|s| !s.is_empty())
                .map(str::to_string).ok_or(AssetError::SchemaMismatch))
            .collect::<Result<Vec<_>, _>>()?;
        let model_key = bag_constraints.get("model_key")
            .or_else(|| tack_constraints.get("model_key"))
            .and_then(Json::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let backend = bag_constraints.string("backend")
            .ok_or(AssetError::SchemaMismatch)?.to_string();
        let t16_verified = bag_constraints.boolean("t16_verified")
            .ok_or(AssetError::SchemaMismatch)?;
        let t15_verified = tack_constraints.boolean("t15_verified")
            .ok_or(AssetError::SchemaMismatch)?;
        if slots.is_empty() || capacity_per_slot == 0 || attach_points.is_empty() {
            return Err(AssetError::SchemaMismatch);
        }
        if slots.iter().any(|s| !attach_points.contains_key(s)) {
            return Err(AssetError::SchemaMismatch);
        }
        Ok(Self {
            schema_version: SADDLEBAG_SCHEMA_VERSION,
            pack_id: pack_id.clone(),
            tack_verified: t15_verified,
            bag: SaddleBagPolicy {
                schema_version: SADDLEBAG_SCHEMA_VERSION,
                pack_id: pack_id.clone(),
                entry_id: bag.string("id").ok_or(AssetError::SchemaMismatch)?.to_string(),
                slots,
                capacity_per_slot,
                allowed_item_types,
                attach_points,
                model_key,
                backend,
                t16_verified,
                t15_verified,
                signature_confirmed,
            },
        })
    }

    pub fn embedded() -> Self {
        Self::parse(EMBEDDED_MOUNTS_JSON, EMBEDDED_MOUNT_JSON)
            .expect("embedded mounts manifest must be valid")
    }
}

/// INI-safe item identifier charset (no `=`, `;` or `@` artefacts in `bonding.dat`).
pub fn valid_item_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// One stored saddle-bag entry; archive keeps stable item id plus entity reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaddleItem {
    pub slot: Slot,
    pub item_id: String,
    pub entity: (u64, u64),
}

/// `L:<item_id>@<a>,<b>;R:<item_id>@<a>,<b>` single-line `bonding.dat` field.
pub fn encode_items(items: &[SaddleItem]) -> String {
    items.iter().map(|i| format!(
        "{}:{}@{},{}", i.slot.as_str(), i.item_id, i.entity.0, i.entity.1
    )).collect::<Vec<_>>().join(";")
}

pub fn decode_items(raw: &str) -> Vec<SaddleItem> {
    let mut out = Vec::new();
    for part in raw.split(';').filter(|s| !s.is_empty()) {
        let Some((slot_str, rest)) = part.split_once(':') else { continue };
        let Some(slot) = Slot::parse(slot_str) else { continue };
        let Some((item_id, ent_str)) = rest.split_once('@') else { continue };
        if !valid_item_id(item_id) {
            continue;
        }
        let Some((a, b)) = ent_str.split_once(',') else { continue };
        let (Ok(ent_a), Ok(ent_b)) = (a.parse::<u64>(), b.parse::<u64>()) else { continue };
        out.push(SaddleItem { slot, item_id: item_id.to_string(), entity: (ent_a, ent_b) });
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaddleAttachOutcome {
    Attached { ent: (u64, u64) },
    PlanOnly { reason: &'static str },
    Failed { reason: &'static str },
}

/// Host-side attach/detach side effects injected into the pure controller.
pub trait SaddleBagHost {
    fn attach(
        &mut self,
        policy: &SaddleBagPolicy,
        slot: Slot,
        item_id: &str,
    ) -> SaddleAttachOutcome;
    fn detach(&mut self, policy: &SaddleBagPolicy, item: &SaddleItem) -> bool;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaddleBagState {
    pub items: Vec<SaddleItem>,
}

impl SaddleBagState {
    pub fn count(&self) -> usize { self.items.len() }

    pub fn slot_count(&self, slot: Slot) -> usize {
        self.items.iter().filter(|i| i.slot == slot).count()
    }

    pub fn has_item(&self, item_id: &str) -> bool {
        self.items.iter().any(|i| i.item_id == item_id)
    }

    pub fn to_field(&self) -> String { encode_items(&self.items) }

    /// Restore from `bonding.dat` while enforcing policy slot/capacity/uniqueness.
    pub fn restore_from_field(&mut self, raw: &str, policy: &SaddleBagPolicy) {
        self.items.clear();
        for item in decode_items(raw) {
            if !policy.slot_supported(item.slot)
                || !policy.item_type_allowed(&item.item_id)
                || self.has_item(&item.item_id)
                || self.slot_count(item.slot) >= policy.capacity_per_slot
            {
                continue;
            }
            self.items.push(item);
        }
    }
}

/// `saddlebag: saved uid=<uid> items=<n>`.
pub fn saved_log(uid: &str, items: usize) -> String {
    format!("saddlebag: saved uid={uid} items={items}")
}

#[derive(Clone, Debug)]
pub struct SaddleBagController {
    pub policy: SaddleBagPolicy,
    pub state: SaddleBagState,
}

impl SaddleBagController {
    pub fn with_policy(policy: SaddleBagPolicy) -> Self {
        Self { policy, state: SaddleBagState::default() }
    }

    pub fn embedded() -> Self {
        Self::with_policy(SaddleBagPolicy::embedded())
    }

    pub fn available<S: CapabilityState + ?Sized>(&self, caps: &S, species: &str) -> Decision {
        capability::allow(caps, species, Action::SaddleBag)
    }

    pub fn ui_display_key(&self) -> &'static str { self.policy.ui_display_key() }
    pub fn capacity_visible(&self) -> bool { self.policy.capacity_visible() }
    pub fn is_inventory_claim(&self) -> bool { self.policy.is_inventory_claim() }

    /// `saddlebag: attach slot=<L|R> model=<m> ent=<a,b>`.
    fn attach_log(&self, slot: Slot, ent: (u64, u64)) -> String {
        format!(
            "saddlebag: attach slot={} model={} ent={},{}",
            slot.as_str(), self.policy.model_for_slot(slot), ent.0, ent.1
        )
    }

    fn store_log(&self, item_id: &str, slot: Slot, backend: Backend, ok: bool) -> String {
        format!(
            "saddlebag: store item={} slot={} backend={} ok={}",
            item_id, slot.as_str(), backend.as_str(), ok as u8
        )
    }

    fn take_log(item_id: &str, ok: bool) -> String {
        format!("saddlebag: take item={} ok={}", item_id, ok as u8)
    }

    /// Store one item into `slot` through the verified backend; blocked entries call nothing.
    pub fn store<S, H>(
        &mut self,
        caps: &S,
        species: &str,
        uid: &str,
        item_id: &str,
        slot: Slot,
        host: &mut H,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: SaddleBagHost + ?Sized,
    {
        let cap = self.available(caps, species);
        if !cap.allowed {
            return vec![cap.log_line(species, Action::SaddleBag)];
        }
        let backend = self.policy.backend();
        if backend == Backend::Blocked {
            return vec![
                format!("saddlebag: blocked uid={} reason={}", uid, self.policy.block_reason()),
                self.store_log(item_id, slot, backend, false),
            ];
        }
        if !self.policy.slot_supported(slot) {
            return vec![self.store_log(item_id, slot, backend, false)];
        }
        if !self.policy.item_type_allowed(item_id) || self.state.has_item(item_id) {
            return vec![self.store_log(item_id, slot, backend, false)];
        }
        if self.state.slot_count(slot) >= self.policy.capacity_per_slot {
            return vec![self.store_log(item_id, slot, backend, false)];
        }
        match host.attach(&self.policy, slot, item_id) {
            SaddleAttachOutcome::Attached { ent } => {
                self.state.items.push(SaddleItem {
                    slot,
                    item_id: item_id.to_string(),
                    entity: ent,
                });
                vec![
                    self.attach_log(slot, ent),
                    self.store_log(item_id, slot, backend, true),
                    saved_log(uid, self.state.count()),
                ]
            }
            SaddleAttachOutcome::PlanOnly { reason } | SaddleAttachOutcome::Failed { reason } => {
                vec![
                    self.store_log(item_id, slot, backend, false),
                    format!("saddlebag: attach refused slot={} reason={}", slot.as_str(), reason),
                ]
            }
        }
    }

    /// Take one stored item out through the verified backend.
    pub fn take<S, H>(
        &mut self,
        caps: &S,
        species: &str,
        uid: &str,
        item_id: &str,
        host: &mut H,
    ) -> Vec<String>
    where
        S: CapabilityState + ?Sized,
        H: SaddleBagHost + ?Sized,
    {
        let cap = self.available(caps, species);
        if !cap.allowed {
            return vec![cap.log_line(species, Action::SaddleBag)];
        }
        let backend = self.policy.backend();
        if backend == Backend::Blocked {
            return vec![
                format!("saddlebag: blocked uid={} reason={}", uid, self.policy.block_reason()),
                Self::take_log(item_id, false),
            ];
        }
        let Some(pos) = self.state.items.iter().position(|i| i.item_id == item_id) else {
            return vec![Self::take_log(item_id, false)];
        };
        if !host.detach(&self.policy, &self.state.items[pos]) {
            return vec![Self::take_log(item_id, false)];
        }
        self.state.items.remove(pos);
        vec![Self::take_log(item_id, true), saved_log(uid, self.state.count())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    struct FakeSaddleHost {
        attach_ok: bool,
        detach_ok: bool,
        attach_calls: usize,
        detach_calls: usize,
        ent: (u64, u64),
    }

    impl FakeSaddleHost {
        fn ok() -> Self {
            Self { attach_ok: true, detach_ok: true, attach_calls: 0, detach_calls: 0, ent: (501, 601) }
        }
    }

    impl SaddleBagHost for FakeSaddleHost {
        fn attach(&mut self, _policy: &SaddleBagPolicy, _slot: Slot, _item_id: &str) -> SaddleAttachOutcome {
            self.attach_calls += 1;
            if self.attach_ok {
                SaddleAttachOutcome::Attached { ent: self.ent }
            } else {
                SaddleAttachOutcome::Failed { reason: "native_failed" }
            }
        }
        fn detach(&mut self, _policy: &SaddleBagPolicy, _item: &SaddleItem) -> bool {
            self.detach_calls += 1;
            self.detach_ok
        }
    }

    fn confirmed_policy(backend: &str) -> SaddleBagPolicy {
        let mounts = EMBEDDED_MOUNTS_JSON
            .replace("\"t16_verified\":false", "\"t16_verified\":true")
            .replace("\"backend\":\"unverified\"", &format!("\"backend\":\"{backend}\""));
        let cfg = EMBEDDED_MOUNT_JSON.replace("\"signature_confirmed\": false", "\"signature_confirmed\": true");
        MountManifest::parse(&mounts, &cfg).unwrap().bag
    }

    #[test]
    fn embedded_manifest_declares_two_slots_and_unverified_backend() {
        let m = MountManifest::embedded();
        assert_eq!(m.schema_version, 1);
        assert_eq!(m.bag.slots, [Slot::L, Slot::R]);
        assert_eq!(m.bag.capacity_per_slot, 1);
        assert!(!m.bag.t16_verified);
        assert!(!m.tack_verified);
        assert_eq!(m.bag.backend(), Backend::Blocked);
        assert!(!m.bag.capacity_visible());
        assert!(!m.bag.is_inventory_claim());
        assert_eq!(m.bag.ui_display_key(), "asset.pets.saddle_bag.disabled");
        assert_eq!(m.bag.attach_points.get(&Slot::L).map(String::as_str), Some("saddlebag_left"));
        assert_eq!(m.bag.attach_points.get(&Slot::R).map(String::as_str), Some("saddlebag_right"));
        assert_eq!(m.bag.model_for_slot(Slot::L), "saddlebag_left");
        assert!(m.bag.item_type_allowed("carried_entity:medkit"));
    }

    #[test]
    fn backend_b_honest_semantics_never_claims_inventory() {
        let p = confirmed_policy("carried_entity");
        assert_eq!(p.backend(), Backend::CarriedEntity);
        assert!(p.capacity_visible());
        assert!(!p.is_inventory_claim());
        assert_eq!(p.ui_display_key(), "asset.pets.saddle_bag.carried_entity");
        let a = confirmed_policy("inventory");
        assert_eq!(a.backend(), Backend::Inventory);
        assert!(a.is_inventory_claim());
        assert_eq!(a.ui_display_key(), "asset.pets.saddle_bag.inventory");
    }

    #[test]
    fn blocked_entry_calls_no_host_and_exposes_no_capacity() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::embedded();
        let mut host = FakeSaddleHost::ok();
        assert!(!ctrl.capacity_visible());
        let logs = ctrl.store(&caps, "horse", "h1", "prop.medkit", Slot::L, &mut host);
        assert_eq!(logs, vec![
            "saddlebag: blocked uid=h1 reason=signature_unconfirmed",
            "saddlebag: store item=prop.medkit slot=L backend=none ok=0",
        ]);
        assert_eq!(host.attach_calls, 0);
        assert_eq!(ctrl.state.count(), 0);
        assert!(ctrl.take(&caps, "horse", "h1", "prop.medkit", &mut host)
            .iter().any(|l| l == "saddlebag: take item=prop.medkit ok=0"));
        assert_eq!(host.detach_calls, 0);
    }

    #[test]
    fn non_saddlebag_species_denied_by_capability() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("carried_entity"));
        let mut host = FakeSaddleHost::ok();
        for species in ["dog", "cat", "bird", "unknown"] {
            assert_eq!(ctrl.store(&caps, species, "u", "prop.medkit", Slot::L, &mut host),
                vec![format!(
                    "capability: denied species={species} action=saddle_bag reason={}",
                    if species == "unknown" { "unknown_species" } else { "no_saddle_bag" }
                )]);
        }
        assert_eq!(host.attach_calls, 0);
    }

    #[test]
    fn attach_store_take_and_saved_log_sequence() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("carried_entity"));
        let mut host = FakeSaddleHost::ok();
        let logs = ctrl.store(&caps, "horse", "h1", "carried_entity:medkit", Slot::L, &mut host);
        assert_eq!(logs, vec![
            "saddlebag: attach slot=L model=saddlebag_left ent=501,601",
            "saddlebag: store item=carried_entity:medkit slot=L backend=carried_entity ok=1",
            "saddlebag: saved uid=h1 items=1",
        ]);
        assert_eq!(ctrl.state.to_field(), "L:carried_entity:medkit@501,601");
        let logs = ctrl.take(&caps, "horse", "h1", "carried_entity:medkit", &mut host);
        assert_eq!(logs, vec![
            "saddlebag: take item=carried_entity:medkit ok=1",
            "saddlebag: saved uid=h1 items=0",
        ]);
        assert_eq!(host.attach_calls, 1);
        assert_eq!(host.detach_calls, 1);
    }

    #[test]
    fn inventory_backend_logs_backend_inventory() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("inventory"));
        let mut host = FakeSaddleHost::ok();
        let logs = ctrl.store(&caps, "horse", "h2", "inventory_item:ammo", Slot::R, &mut host);
        assert_eq!(logs[1], "saddlebag: store item=inventory_item:ammo slot=R backend=inventory ok=1");
        assert_eq!(logs[2], "saddlebag: saved uid=h2 items=1");
        assert!(ctrl.is_inventory_claim());
    }

    #[test]
    fn slot_capacity_and_duplicate_item_are_enforced() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("carried_entity"));
        let mut host = FakeSaddleHost::ok();
        assert_eq!(ctrl.store(&caps, "horse", "h1", "carried_entity:a", Slot::L, &mut host).len(), 3);
        assert_eq!(ctrl.store(&caps, "horse", "h1", "carried_entity:b", Slot::L, &mut host),
            vec!["saddlebag: store item=carried_entity:b slot=L backend=carried_entity ok=0"]);
        assert_eq!(ctrl.store(&caps, "horse", "h1", "carried_entity:a", Slot::R, &mut host),
            vec!["saddlebag: store item=carried_entity:a slot=R backend=carried_entity ok=0"]);
        assert_eq!(ctrl.store(&caps, "horse", "h1", "carried_entity:c", Slot::R, &mut host).len(), 3);
        assert_eq!(ctrl.state.count(), 2);
        assert_eq!(host.attach_calls, 2);
    }

    #[test]
    fn native_failure_does_not_record_item() {
        let caps = CapabilityTable::embedded();
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("carried_entity"));
        let mut host = FakeSaddleHost::ok();
        host.attach_ok = false;
        let logs = ctrl.store(&caps, "horse", "h1", "carried_entity:a", Slot::L, &mut host);
        assert_eq!(logs, vec![
            "saddlebag: store item=carried_entity:a slot=L backend=carried_entity ok=0",
            "saddlebag: attach refused slot=L reason=native_failed",
        ]);
        assert_eq!(ctrl.state.count(), 0);
        assert!(ctrl.store(&caps, "horse", "h1", "carried_entity:a", Slot::L, &mut {
            let mut h = FakeSaddleHost::ok();
            h.attach_ok = true;
            h
        }).len() == 3);
        host.detach_ok = false;
        assert_eq!(ctrl.take(&caps, "horse", "h1", "carried_entity:a", &mut host),
            vec!["saddlebag: take item=carried_entity:a ok=0"]);
        assert_eq!(ctrl.state.count(), 1);
    }

    #[test]
    fn bonding_field_codec_round_trips_and_filters_illegal_entries() {
        let items = vec![
            SaddleItem { slot: Slot::L, item_id: "carried_entity:medkit".into(), entity: (11, 22) },
            SaddleItem { slot: Slot::R, item_id: "carried_entity:torch".into(), entity: (33, 44) },
        ];
        let field = encode_items(&items);
        assert_eq!(field, "L:carried_entity:medkit@11,22;R:carried_entity:torch@33,44");
        assert_eq!(decode_items(&field), items);
        let mut ctrl = SaddleBagController::with_policy(confirmed_policy("carried_entity"));
        ctrl.state.restore_from_field(
            "L:carried_entity:medkit@11,22;L:carried_entity:overflow@1,2;X:bad@1,2;L:bad id@1,2;R:carried_entity:torch@33,44",
            &ctrl.policy.clone(),
        );
        assert_eq!(ctrl.state.items, items);
        assert_eq!(ctrl.state.to_field(), field);
        assert_eq!(saved_log("h1", ctrl.state.count()), "saddlebag: saved uid=h1 items=2");
    }

    #[test]
    fn slot_helpers_and_manifest_validation() {
        assert_eq!(Slot::parse("L"), Some(Slot::L));
        assert_eq!(Slot::parse("R"), Some(Slot::R));
        assert_eq!(Slot::parse("M"), None);
        assert_eq!(Slot::from_index(0), Some(Slot::L));
        assert_eq!(Slot::from_index(2), None);
        assert_eq!(Slot::L.index(), 0);
        assert_eq!(MountManifest::parse("{}", "{}"), Err(AssetError::SchemaMismatch));
        let bad_mounts = EMBEDDED_MOUNTS_JSON.replace("\"slots\":2,\"t16_verified\"", "\"slots\":9,\"t16_verified\"");
        assert_eq!(MountManifest::parse(&bad_mounts, EMBEDDED_MOUNT_JSON), Err(AssetError::SchemaMismatch));
    }
}
