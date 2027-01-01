//! Live host for §5.7 马鞍包. See `super` for the shared seam.
//!
//! Flow: key action → `capability::allow(caps, species, Action::SaddleBag)`. With no stored
//! items the action stores a nearby whitelisted carried item (backend B: the real item entity
//! is attached to the mount attach point by `SaddleBagNativeHost`); with a stored item the
//! action takes the first stored item out. The whitelist, scan radius, attach bone/offset and
//! flags all come from `config/mount.json`. An empty whitelist means "no item table" and fails
//! honestly with `saddlebag: store fail reason=no_item_table` and zero native calls. A blocked
//! backend (unverified `t16_verified` / `backend` in the mounts manifest) never dispatches a
//! native; backend A (`inventory`) never dispatches `_INVENTORY_TRANSFER_ITEM`. Successful
//! store/take persist `saddlebag: saved uid=<uid> items=<n>` into the roster `saddle_bag`
//! field of `bonding.dat`.

use super::{LiveCtx, LiveFeature};
use crate::adapters::vise_mount::MountProbe;
use crate::adapters::vise_saddlebag::{
    closest_object_of_type, production_invoke, NativeInvoke, SaddleBagNativeHost,
};
use pets_core::api::legacy::capability::{self, Action};
use pets_core::api::legacy::mount::MountConfig;
use pets_core::api::legacy::saddlebag::{
    Backend, SaddleBagController, SaddleBagPolicy, Slot,
};

/// Live controller for §5.7 马鞍包.
pub struct SaddleLive {
    cfg: MountConfig,
    invoke: NativeInvoke,
    ctrl: SaddleBagController,
    loaded_uid: String,
}

impl SaddleLive {
    pub fn new() -> Self {
        Self {
            cfg: MountConfig::embedded(),
            invoke: production_invoke,
            ctrl: SaddleBagController::embedded(),
            loaded_uid: String::new(),
        }
    }

    /// Test/override constructor with an explicit policy and invoker.
    pub fn with_config(cfg: MountConfig, policy: SaddleBagPolicy, invoke: NativeInvoke) -> Self {
        Self {
            cfg,
            invoke,
            ctrl: SaddleBagController::with_policy(policy),
            loaded_uid: String::new(),
        }
    }

    /// Load the roster `saddle_bag` field once per active uid.
    fn sync_state(&mut self, uid: &str) {
        if uid.is_empty() || self.loaded_uid == uid {
            return;
        }
        let raw = pets_core::api::legacy::pet::pet_with(|p| {
            p.roster
                .find(uid)
                .map(|b| b.saddle_bag.clone())
                .unwrap_or_default()
        });
        self.ctrl.state.restore_from_field(&raw, &self.ctrl.policy);
        self.loaded_uid = uid.to_string();
    }

    /// Write `field` into the roster entry and save `bonding.dat` right away.
    fn persist(&mut self, uid: &str, field: String) -> bool {
        let found = pets_core::api::legacy::pet::pet_with(|p| {
            let Some(entry) = p.roster.find_mut(uid) else {
                return false;
            };
            entry.saddle_bag = field;
            p.dirty = true;
            true
        });
        if found {
            pets_core::api::legacy::pet::pet_save_now();
        }
        found
    }

    fn store(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        // Whitespace/whitelist first: an empty table is an honest configuration failure.
        let models = self.cfg.saddlebag_model_hashes();
        if models.is_empty() {
            return vec!["saddlebag: store fail reason=no_item_table".to_string()];
        }
        let backend = self.ctrl.policy.backend();
        if backend == Backend::Blocked {
            return vec![
                format!(
                    "saddlebag: blocked uid={} reason={}",
                    ctx.uid,
                    self.ctrl.policy.block_reason()
                ),
                format!(
                    "saddlebag: store fail reason={}",
                    self.ctrl.policy.block_reason()
                ),
            ];
        }
        if backend == Backend::Inventory {
            // Backend A's inventory transfer is unverified (T16): never call it live.
            return vec![
                format!("saddlebag: blocked uid={} reason=inventory_transfer_unverified", ctx.uid),
                "saddlebag: store fail reason=inventory_transfer_unverified".to_string(),
            ];
        }
        if ctx.pet.is_none() || ctx.pet_pair() == (0, 0) {
            return vec!["saddlebag: store fail reason=no_carrier".to_string()];
        }
        let mut probe = MountProbe::new(self.invoke);
        let at = probe.coords_of(ctx.player);
        let mut found = None;
        for model in models {
            if let Some(ent) =
                closest_object_of_type(self.invoke, at, self.cfg.saddlebag_store_radius_cm, model)
            {
                found = Some((ent, model));
                break;
            }
        }
        let Some(((ia, ib), model)) = found else {
            return vec!["saddlebag: store fail reason=no_carried_item".to_string()];
        };
        let slot = self
            .ctrl
            .policy
            .slots
            .iter()
            .copied()
            .find(|s| {
                self.ctrl.policy.slot_supported(*s)
                    && self.ctrl.state.slot_count(*s) < self.ctrl.policy.capacity_per_slot
            });
        let Some(slot) = slot else {
            return vec!["saddlebag: store fail reason=slots_full".to_string()];
        };
        let item_id = format!("carried_entity:{model}");
        if !self.ctrl.policy.item_type_allowed(&item_id) || self.ctrl.state.has_item(&item_id) {
            return vec!["saddlebag: store fail reason=item_not_allowed".to_string()];
        }
        let mut host = SaddleBagNativeHost::with_config(self.cfg.clone(), ctx.pet_pair(), self.invoke)
            .with_item((ia, ib));
        let logs = self
            .ctrl
            .store(ctx.caps, &ctx.species, &ctx.uid, &item_id, slot, &mut host);
        if logs.iter().any(|l| l.starts_with("saddlebag: saved ")) {
            let field = self.ctrl.state.to_field();
            self.persist(&ctx.uid, field);
        }
        logs
    }

    fn take(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let Some(item) = self.ctrl.state.items.first().cloned() else {
            return vec!["saddlebag: take fail reason=no_item".to_string()];
        };
        if ctx.pet.is_none() || ctx.pet_pair() == (0, 0) {
            // Blocked backends still report through the controller before any carrier check.
            if self.ctrl.policy.backend() != Backend::Blocked {
                return vec!["saddlebag: take fail reason=no_carrier".to_string()];
            }
        }
        let mut host = SaddleBagNativeHost::with_config(self.cfg.clone(), ctx.pet_pair(), self.invoke)
            .with_item(item.entity);
        let logs = self
            .ctrl
            .take(ctx.caps, &ctx.species, &ctx.uid, &item.item_id, &mut host);
        if logs.iter().any(|l| l.starts_with("saddlebag: saved ")) {
            let field = self.ctrl.state.to_field();
            self.persist(&ctx.uid, field);
        }
        logs
    }
}

impl LiveFeature for SaddleLive {
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let decision = capability::allow(ctx.caps, &ctx.species, Action::SaddleBag);
        if !decision.allowed {
            return vec![decision.log_line(&ctx.species, Action::SaddleBag)];
        }
        self.sync_state(&ctx.uid);
        if self.ctrl.state.count() > 0 {
            self.take(ctx)
        } else {
            self.store(ctx)
        }
    }

    fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        self.sync_state(&ctx.uid);
        Vec::new()
    }

    fn on_disable(&mut self) -> Vec<String> {
        // Local bookkeeping only: nothing is held across frames and no native runs here.
        self.loaded_uid.clear();
        Vec::new()
    }

    fn is_active(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::live::LiveAction;
    use pets_core::api::legacy::capability::CapabilityTable;
    use pets_core::api::legacy::saddlebag::{EMBEDDED_MOUNTS_JSON, EMBEDDED_MOUNT_JSON, MountManifest};
    use pets_abi::natives::{ENTITY, OBJECT, TASK};
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static ITEM: RefCell<(u64, u64)> = const { RefCell::new((0, 0)) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        let ret = match id {
            OBJECT::GET_CLOSEST_OBJECT_OF_TYPE => ITEM.with(|i| *i.borrow()),
            _ => (1, 0),
        };
        Some(NativeResult::from_vise_returns(&[ret.0, ret.1, 0, 0]))
    }

    use pets_native::NativeResult;

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        ITEM.with(|i| *i.borrow_mut() = (0, 0));
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn recorded_calls(id: u64) -> Vec<Vec<u64>> {
        RECORDED.with(|r| {
            r.borrow()
                .iter()
                .filter(|(h, _)| *h == id)
                .map(|(_, c)| c.clone())
                .collect()
        })
    }

    fn caps() -> CapabilityTable {
        CapabilityTable::embedded()
    }

    fn confirmed_policy(backend: &str) -> SaddleBagPolicy {
        let mounts = EMBEDDED_MOUNTS_JSON
            .replace("\"t16_verified\":false", "\"t16_verified\":true")
            .replace("\"backend\":\"unverified\"", &format!("\"backend\":\"{backend}\""));
        MountManifest::parse(&mounts, EMBEDDED_MOUNT_JSON).unwrap().bag
    }

    fn cfg_with_whitelist(models: &[&str]) -> MountConfig {
        let list = models
            .iter()
            .map(|m| format!("\"{m}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let raw = EMBEDDED_MOUNT_JSON.replace(
            "\"item_whitelist\": []",
            &format!("\"item_whitelist\": [{list}]"),
        );
        MountConfig::parse(&raw).unwrap()
    }

    fn ctx<'a>(caps: &'a CapabilityTable, species: &str) -> LiveCtx<'a> {
        LiveCtx {
            now_ms: 0,
            player: (100, 200),
            pet: Some((11, 22)),
            species: species.to_string(),
            uid: "saddle-test-uid".to_string(),
            name: "Bucephalus".to_string(),
            ui_open: false,
            enabled: true,
            foreground: true,
            caps,
        }
    }

    #[test]
    fn non_saddlebag_species_denied_with_zero_native_calls() {
        reset();
        let caps = caps();
        for species in ["dog", "cat", "bird", "unknown"] {
            let mut live = SaddleLive::new();
            let logs = live.on_action(&ctx(&caps, species));
            let reason = if species == "unknown" { "unknown_species" } else { "no_saddle_bag" };
            assert_eq!(logs, vec![format!(
                "capability: denied species={species} action=saddle_bag reason={reason}"
            )]);
            assert!(recorded_hashes().is_empty());
            assert!(!live.is_active());
        }
    }

    #[test]
    fn embedded_empty_whitelist_fails_no_item_table_with_zero_native_calls() {
        reset();
        let caps = caps();
        let mut live = SaddleLive::new();
        let logs = live.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec!["saddlebag: store fail reason=no_item_table"]);
        assert!(recorded_hashes().is_empty());
        assert!(!live.is_active());
        assert_eq!(live.on_disable(), Vec::<String>::new());
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn unverified_backend_blocked_with_zero_native_calls() {
        reset();
        let caps = caps();
        let cfg = cfg_with_whitelist(&["12345"]);
        let mut live = SaddleLive::with_config(cfg, SaddleBagPolicy::embedded(), recorder);
        let logs = live.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec![
            "saddlebag: blocked uid=saddle-test-uid reason=backend_unverified",
            "saddlebag: store fail reason=backend_unverified",
        ]);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn backend_b_store_attaches_carried_entity_and_take_detaches() {
        reset();
        ITEM.with(|i| *i.borrow_mut() = (55, 66));
        let caps = caps();
        let cfg = cfg_with_whitelist(&["12345"]);
        let mut live = SaddleLive::with_config(cfg, confirmed_policy("carried_entity"), recorder);
        let c = ctx(&caps, "horse");
        let logs = live.on_action(&c);
        assert_eq!(logs, vec![
            "saddlebag: attach slot=L model=saddlebag_left ent=55,66".to_string(),
            "saddlebag: store item=carried_entity:12345 slot=L backend=carried_entity ok=1".to_string(),
            "saddlebag: saved uid=saddle-test-uid items=1".to_string(),
        ]);
        assert_eq!(recorded_hashes(), vec![
            ENTITY::GET_ENTITY_COORDS,
            OBJECT::GET_CLOSEST_OBJECT_OF_TYPE,
            ENTITY::_BLOCK_CARRIABLE_ATTACH_POINT,
            TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT,
            ENTITY::ATTACH_ENTITY_TO_ENTITY,
        ]);
        let closest = recorded_calls(OBJECT::GET_CLOSEST_OBJECT_OF_TYPE);
        assert_eq!(closest[0].len(), 7);
        assert_eq!(closest[0][2], 2.0_f32.to_bits() as u64, "store_radius_cm=200 -> 2.0 m");
        assert_eq!(closest[0][3], 12345);
        let attach = recorded_calls(ENTITY::ATTACH_ENTITY_TO_ENTITY);
        assert_eq!(attach[0].len(), 14);
        assert_eq!(&attach[0][..4], &[55, 66, 11, 22]);

        // Second press: state has one item → take path.
        RECORDED.with(|r| r.borrow_mut().clear());
        let logs = live.on_action(&c);
        assert_eq!(logs, vec![
            "saddlebag: take item=carried_entity:12345 ok=1".to_string(),
            "saddlebag: saved uid=saddle-test-uid items=0".to_string(),
        ]);
        assert_eq!(recorded_hashes(), vec![
            ENTITY::DETACH_ENTITY,
            ENTITY::_UNSET_CARRIABLE_ATTACH_POINT,
        ]);
        assert_eq!(recorded_calls(ENTITY::DETACH_ENTITY)[0], vec![55, 66, 0, 0]);
        assert_eq!(recorded_calls(ENTITY::_UNSET_CARRIABLE_ATTACH_POINT)[0].len(), 3);
        assert_eq!(live.ctrl.state.count(), 0);
    }

    #[test]
    fn missing_carried_item_fails_honestly_after_scan() {
        reset();
        let caps = caps();
        let cfg = cfg_with_whitelist(&["12345"]);
        let mut live = SaddleLive::with_config(cfg, confirmed_policy("carried_entity"), recorder);
        let logs = live.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec!["saddlebag: store fail reason=no_carried_item"]);
        assert_eq!(recorded_hashes(), vec![
            ENTITY::GET_ENTITY_COORDS,
            OBJECT::GET_CLOSEST_OBJECT_OF_TYPE,
        ]);
        assert_eq!(live.ctrl.state.count(), 0);
    }

    #[test]
    fn backend_a_inventory_never_dispatches_transfer_and_attach_failure_reports() {
        reset();
        ITEM.with(|i| *i.borrow_mut() = (55, 66));
        let caps = caps();
        let cfg = cfg_with_whitelist(&["12345"]);
        let mut inv = SaddleLive::with_config(cfg.clone(), confirmed_policy("inventory"), recorder);
        let logs = inv.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec![
            "saddlebag: blocked uid=saddle-test-uid reason=inventory_transfer_unverified",
            "saddlebag: store fail reason=inventory_transfer_unverified",
        ]);
        assert!(recorded_hashes().is_empty(), "backend A stays zero-call until T16");

        reset();
        ITEM.with(|i| *i.borrow_mut() = (55, 66));
        FAIL_AT.with(|f| *f.borrow_mut() = Some(TASK::TASK_PLACE_CARRIED_ENTITY_ON_MOUNT));
        let mut live = SaddleLive::with_config(cfg, confirmed_policy("carried_entity"), recorder);
        let logs = live.on_action(&ctx(&caps, "horse"));
        assert_eq!(logs, vec![
            "saddlebag: store item=carried_entity:12345 slot=L backend=carried_entity ok=0".to_string(),
            "saddlebag: attach refused slot=L reason=native_call_failed".to_string(),
        ]);
        assert_eq!(live.ctrl.state.count(), 0);
    }

    #[test]
    fn saddlebag_action_is_routed_through_live_ops() {
        reset();
        let caps = caps();
        let mut ops = super::super::LiveOps::new();
        let logs = ops.on_action(LiveAction::SaddleBag, &ctx(&caps, "dog"));
        assert_eq!(logs, vec!["capability: denied species=dog action=saddle_bag reason=no_saddle_bag"]);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn stored_field_round_trips_through_controller_state() {
        let policy = confirmed_policy("carried_entity");
        let mut live = SaddleLive::with_config(cfg_with_whitelist(&["12345"]), policy.clone(), recorder);
        live.ctrl.state.restore_from_field(
            "L:carried_entity:12345@55,66",
            &policy,
        );
        assert_eq!(live.ctrl.state.to_field(), "L:carried_entity:12345@55,66");
        assert_eq!(live.ctrl.state.count(), 1);
    }
}
