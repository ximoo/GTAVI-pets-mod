//! VISE host adapter for mount establishment/dismount and the zero-attack hard constraint.
//!
//! Uses only named generated symbols from `pets_abi::natives`: carrier and animal-identification
//! natives for mount operations; `TASK_COMBAT_ANIMAL_*` symbols are resolved solely to **refuse**
//! them with zero native calls. The authoritative profile publishes hash/name/rva without argument
//! slots, so candidate cells are built declaratively from `config/mount.json` and no native is
//! invoked while `signature_confirmed` is false. No `HORSE`/`SADDLE` named native exists in the
//! verified profile; model keys, tack looks and attach points come from the declarative manifest.

use pets_abi::natives::ENTITY::{GET_IS_ANIMAL, _GET_IS_LARGE_ANIMAL};
use pets_abi::natives::PED::{GET_CARRIER_AS_MOUNT, _REMOVE_PED_FROM_MOUNT};
use pets_abi::natives::TASK::{TASK_COMBAT_ANIMAL_CHARGE_PED, TASK_COMBAT_ANIMAL_WARN};
use pets_abi::VISE_OK;
use pets_core::api::legacy::capability::{self, Action, CapabilityState};
use pets_core::api::legacy::clearance::Vec3;
use pets_core::api::legacy::mount::{
    EstablishOutcome, MountConfig, MountHost, MountSnapshot, MountSubject,
};
use pets_native::NativeResult;

/// Native invoker: `None` means VISE reported a non-OK status for that call.
pub type NativeInvoke = fn(u64, &[u64]) -> Option<NativeResult>;

pub const MOUNT_SYMBOL_ORDER: [&str; 4] = [
    "ENTITY::GET_IS_ANIMAL",
    "ENTITY::_GET_IS_LARGE_ANIMAL",
    "PED::GET_CARRIER_AS_MOUNT",
    "PED::_REMOVE_PED_FROM_MOUNT",
];

pub const FORBIDDEN_COMBAT_SYMBOLS: [&str; 2] = [
    "TASK::TASK_COMBAT_ANIMAL_CHARGE_PED",
    "TASK::TASK_COMBAT_ANIMAL_WARN",
];

/// Hashes exist only for explicit refusal; no executor path ever dispatches them.
pub const FORBIDDEN_COMBAT_HASHES: [u64; 2] = [
    TASK_COMBAT_ANIMAL_CHARGE_PED,
    TASK_COMBAT_ANIMAL_WARN,
];

fn production_invoke(id: u64, args: &[u64]) -> Option<NativeResult> {
    let (status, result) = crate::vise_native_status(id, args);
    (status == VISE_OK).then_some(result)
}

/// Named symbol -> authoritative generated hash; no bare hashes appear here.
pub fn resolve_mount_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "ENTITY::GET_IS_ANIMAL" => Some((MOUNT_SYMBOL_ORDER[0], GET_IS_ANIMAL)),
        "ENTITY::_GET_IS_LARGE_ANIMAL" => Some((MOUNT_SYMBOL_ORDER[1], _GET_IS_LARGE_ANIMAL)),
        "PED::GET_CARRIER_AS_MOUNT" => Some((MOUNT_SYMBOL_ORDER[2], GET_CARRIER_AS_MOUNT)),
        "PED::_REMOVE_PED_FROM_MOUNT" => Some((MOUNT_SYMBOL_ORDER[3], _REMOVE_PED_FROM_MOUNT)),
        _ => None,
    }
}

/// True only for combat-animal tasks that are forbidden for non-attacking species.
pub fn is_forbidden_combat_hash(hash: u64) -> bool {
    FORBIDDEN_COMBAT_HASHES.contains(&hash)
}

pub fn resolve_forbidden_combat_native(symbol: &str) -> Option<(&'static str, u64)> {
    match symbol {
        "TASK::TASK_COMBAT_ANIMAL_CHARGE_PED" => {
            Some((FORBIDDEN_COMBAT_SYMBOLS[0], TASK_COMBAT_ANIMAL_CHARGE_PED))
        }
        "TASK::TASK_COMBAT_ANIMAL_WARN" => {
            Some((FORBIDDEN_COMBAT_SYMBOLS[1], TASK_COMBAT_ANIMAL_WARN))
        }
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountCall {
    pub symbol: &'static str,
    pub hash: u64,
    pub cells: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountCallPlan {
    pub confirmed: bool,
    pub mount: Vec<MountCall>,
    pub dismount: Vec<MountCall>,
    pub status: Vec<MountCall>,
}

/// Declarative plan construction; returns `None` if config declares an unlisted symbol.
pub fn build_plan(
    cfg: &MountConfig,
    subject: &MountSubject,
    snapshot: &MountSnapshot,
) -> Option<MountCallPlan> {
    let pack = |declared: &[String], cells: Vec<u64>| -> Option<Vec<MountCall>> {
        declared.iter().map(|name| {
            let (symbol, hash) = resolve_mount_native(name)?;
            Some(MountCall { symbol, hash, cells: cells.clone() })
        }).collect()
    };
    let mount_cells = vec![
        subject.carrier.0,
        subject.carrier.1,
        subject.is_animal as u64,
        subject.is_large_animal as u64,
        snapshot.player.0,
        snapshot.player.1,
    ];
    let dismount_cells = vec![
        snapshot.player.0,
        snapshot.player.1,
        snapshot.carrier.0,
        snapshot.carrier.1,
    ];
    let status_cells = vec![subject.carrier.0, subject.carrier.1];
    Some(MountCallPlan {
        confirmed: cfg.signature_confirmed,
        mount: pack(&cfg.mount_calls, mount_cells)?,
        dismount: pack(&cfg.dismount_calls, dismount_cells)?,
        status: pack(&cfg.status_calls, status_cells)?,
    })
}

pub struct MountNativeHost {
    pub cfg: MountConfig,
    invoke: NativeInvoke,
    last_plan: Option<MountCallPlan>,
    last_reason: &'static str,
    player: (u64, u64),
    player_pos: Vec3,
    mounted: bool,
    carrier: (u64, u64),
}

impl MountNativeHost {
    pub fn embedded(player: (u64, u64), player_pos: Vec3) -> Self {
        Self::with_config(MountConfig::embedded(), player, player_pos, production_invoke)
    }

    pub fn with_config(
        cfg: MountConfig,
        player: (u64, u64),
        player_pos: Vec3,
        invoke: NativeInvoke,
    ) -> Self {
        Self {
            cfg,
            invoke,
            last_plan: None,
            last_reason: "none",
            player,
            player_pos,
            mounted: false,
            carrier: (0, 0),
        }
    }

    pub fn last_plan(&self) -> Option<&MountCallPlan> { self.last_plan.as_ref() }
    pub fn last_reason(&self) -> &'static str { self.last_reason }
    pub fn mounted(&self) -> bool { self.mounted }
    pub fn carrier(&self) -> (u64, u64) { self.carrier }

    /// Hard attack gate: refusal is logged through `capability::allow` and no combat native
    /// is ever dispatched. Returns the exact `capability: denied ...` log line when denied.
    pub fn combat_gate<S: CapabilityState + ?Sized>(
        &mut self,
        caps: &S,
        species: &str,
        symbol: &str,
    ) -> Option<String> {
        let forbidden_combat = resolve_forbidden_combat_native(symbol)
            .is_some_and(|(_, hash)| is_forbidden_combat_hash(hash));
        let decision = capability::allow(caps, species, Action::Attack);
        let is_mount = capability::allow(caps, species, Action::Mount).allowed;
        if decision.allowed && !(forbidden_combat && is_mount) {
            return None;
        }
        self.last_reason = "no_attack";
        Some(decision.log_line(species, Action::Attack))
    }
}

impl MountHost for MountNativeHost {
    fn snapshot(&mut self, subject: &MountSubject) -> MountSnapshot {
        MountSnapshot {
            player: self.player,
            player_pos: self.player_pos,
            carrier: subject.carrier,
        }
    }

    fn establish(&mut self, cfg: &MountConfig, subject: &MountSubject) -> EstablishOutcome {
        let snapshot = MountSnapshot {
            player: self.player,
            player_pos: self.player_pos,
            carrier: subject.carrier,
        };
        let Some(plan) = build_plan(cfg, subject, &snapshot) else {
            self.last_reason = "unknown_symbol";
            return EstablishOutcome::Failed { reason: "unknown_symbol" };
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            self.last_reason = "signature_unconfirmed";
            return EstablishOutcome::PlanOnly { reason: "signature_unconfirmed" };
        }
        let invoke = self.invoke;
        for call in &plan.mount {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return EstablishOutcome::Failed { reason: "native_call_failed" };
            };
            if !result.bool(0) {
                self.last_reason = "native_call_failed";
                return EstablishOutcome::Failed { reason: "native_call_failed" };
            }
        }
        self.mounted = true;
        self.carrier = subject.carrier;
        self.last_reason = "ready";
        EstablishOutcome::Active { carrier: subject.carrier }
    }

    fn remove_from_mount(&mut self, cfg: &MountConfig, snapshot: &MountSnapshot) -> bool {
        let subject = MountSubject {
            uid: String::new(),
            species: String::new(),
            carrier: snapshot.carrier,
            alive: true,
            is_animal: true,
            is_large_animal: true,
        };
        let Some(plan) = build_plan(cfg, &subject, snapshot) else {
            self.last_reason = "unknown_symbol";
            return false;
        };
        self.last_plan = Some(plan.clone());
        if !plan.confirmed {
            // Declaration mode: no native mount was ever established; local state is cleared.
            self.mounted = false;
            self.carrier = (0, 0);
            self.last_reason = "signature_unconfirmed";
            return true;
        }
        let invoke = self.invoke;
        for call in &plan.dismount {
            let Some(result) = invoke(call.hash, &call.cells) else {
                self.last_reason = "native_call_failed";
                return false;
            };
            if !result.bool(0) {
                self.last_reason = "native_call_failed";
                return false;
            }
        }
        self.mounted = false;
        self.carrier = (0, 0);
        self.last_reason = "dismounted";
        true
    }

    fn restore_player(&mut self, snapshot: &MountSnapshot) -> bool {
        self.player_pos = snapshot.player_pos;
        self.mounted = false;
        self.carrier = (0, 0);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static RECORDED: RefCell<Vec<(u64, Vec<u64>)>> = const { RefCell::new(Vec::new()) };
        static FAIL_AT: RefCell<Option<u64>> = const { RefCell::new(None) };
    }

    fn recorder(id: u64, args: &[u64]) -> Option<NativeResult> {
        RECORDED.with(|r| r.borrow_mut().push((id, args.to_vec())));
        if FAIL_AT.with(|f| *f.borrow()) == Some(id) {
            return None;
        }
        Some(NativeResult::from_vise_returns(&[1, 0, 0, 0]))
    }

    fn reset() {
        RECORDED.with(|r| r.borrow_mut().clear());
        FAIL_AT.with(|f| *f.borrow_mut() = None);
    }

    fn recorded_hashes() -> Vec<u64> {
        RECORDED.with(|r| r.borrow().iter().map(|(id, _)| *id).collect())
    }

    fn subject() -> MountSubject {
        MountSubject {
            uid: "horse-1".into(),
            species: "horse".into(),
            carrier: (11, 22),
            alive: true,
            is_animal: true,
            is_large_animal: true,
        }
    }

    fn snapshot() -> MountSnapshot {
        MountSnapshot {
            player: (100, 200),
            player_pos: Vec3::make(1.0, 2.0, 0.0),
            carrier: (11, 22),
        }
    }

    fn confirmed_cfg() -> MountConfig {
        let mut cfg = MountConfig::embedded();
        cfg.signature_confirmed = true;
        cfg
    }

    #[test]
    fn named_symbols_match_authoritative_profile_hashes() {
        assert_eq!(GET_CARRIER_AS_MOUNT, 0x697685707DB9A009);
        assert_eq!(_REMOVE_PED_FROM_MOUNT, 0x3AE77C56ACC848DE);
        assert_eq!(GET_IS_ANIMAL, 0x0BAB99D665EFF0E3);
        assert_eq!(_GET_IS_LARGE_ANIMAL, 0xCE42637BF7010096);
        assert_eq!(TASK_COMBAT_ANIMAL_CHARGE_PED, 0x30660C9711C55BEB);
        assert_eq!(TASK_COMBAT_ANIMAL_WARN, 0x8499F169069F0C2A);
        assert_eq!(resolve_mount_native("PED::GET_CARRIER_AS_MOUNT").unwrap().1, GET_CARRIER_AS_MOUNT);
        assert_eq!(resolve_mount_native("PED::_REMOVE_PED_FROM_MOUNT").unwrap().1, _REMOVE_PED_FROM_MOUNT);
        assert_eq!(resolve_mount_native("ENTITY::GET_IS_ANIMAL").unwrap().1, GET_IS_ANIMAL);
        assert_eq!(resolve_mount_native("ENTITY::_GET_IS_LARGE_ANIMAL").unwrap().1, _GET_IS_LARGE_ANIMAL);
        assert!(resolve_mount_native("TASK::TASK_COMBAT_ANIMAL_WARN").is_none());
        assert!(is_forbidden_combat_hash(TASK_COMBAT_ANIMAL_CHARGE_PED));
        assert!(is_forbidden_combat_hash(TASK_COMBAT_ANIMAL_WARN));
    }

    #[test]
    fn unconfirmed_signature_builds_plan_with_zero_native_calls() {
        reset();
        let mut host = MountNativeHost::with_config(
            MountConfig::embedded(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        let outcome = host.establish(&MountConfig::embedded(), &subject());
        assert_eq!(outcome, EstablishOutcome::PlanOnly { reason: "signature_unconfirmed" });
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_plan().unwrap().mount.len(), 3);
        assert_eq!(host.last_plan().unwrap().dismount.len(), 1);
        assert!(host.remove_from_mount(&MountConfig::embedded(), &snapshot()));
        assert!(recorded_hashes().is_empty());
        assert!(!host.mounted());
    }

    #[test]
    fn confirmed_establish_invokes_named_symbols_in_declaration_order() {
        reset();
        let cfg = confirmed_cfg();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()), EstablishOutcome::Active { carrier: (11, 22) });
        assert_eq!(recorded_hashes(), vec![
            GET_IS_ANIMAL, _GET_IS_LARGE_ANIMAL, GET_CARRIER_AS_MOUNT,
        ]);
        assert!(host.mounted());
        assert!(host.remove_from_mount(&cfg, &snapshot()));
        assert_eq!(recorded_hashes().last(), Some(&_REMOVE_PED_FROM_MOUNT));
        assert!(!host.mounted());
    }

    #[test]
    fn native_failure_reports_failed_without_mounting() {
        reset();
        FAIL_AT.with(|f| *f.borrow_mut() = Some(GET_CARRIER_AS_MOUNT));
        let cfg = confirmed_cfg();
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "native_call_failed" });
        assert!(!host.mounted());
        assert_eq!(recorded_hashes(), vec![GET_IS_ANIMAL, _GET_IS_LARGE_ANIMAL, GET_CARRIER_AS_MOUNT]);
    }

    #[test]
    fn combat_gate_denies_horse_with_zero_combat_native_calls() {
        reset();
        let caps = pets_core::api::legacy::capability::CapabilityRegistry::embedded();
        let mut host = MountNativeHost::embedded((100, 200), Vec3::make(1.0, 2.0, 0.0));
        for symbol in FORBIDDEN_COMBAT_SYMBOLS {
            assert_eq!(host.combat_gate(&caps, "horse", symbol),
                Some("capability: denied species=horse action=attack reason=no_attack".to_string()));
        }
        assert!(recorded_hashes().is_empty());
        assert_eq!(host.last_reason(), "no_attack");
        assert_eq!(host.combat_gate(&caps, "dog", FORBIDDEN_COMBAT_SYMBOLS[0]), None);
        assert!(recorded_hashes().is_empty());
    }

    #[test]
    fn undeclared_symbol_fails_without_native_calls() {
        reset();
        let mut cfg = confirmed_cfg();
        cfg.mount_calls.push("ENTITY::UNKNOWN_MOUNT".into());
        let mut host = MountNativeHost::with_config(
            cfg.clone(), (100, 200), Vec3::make(1.0, 2.0, 0.0), recorder,
        );
        assert_eq!(host.establish(&cfg, &subject()),
            EstablishOutcome::Failed { reason: "unknown_symbol" });
        assert!(recorded_hashes().is_empty());
    }
}
