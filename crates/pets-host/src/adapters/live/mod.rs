//! Live §5 enhanced-interaction hosts (§5.1 递枪 / §5.2 拿包 / §5.3 销赃带回 /
//! §5.6 飞鸟视野 + 标记 / §5.7 骑乘 + 马鞍包).
//!
//! One small uniform seam so the live runtime (`K9Host::tick` / input actions) can drive all
//! seven features without each one owning the script tick. Every feature lives in its own
//! module and receives a [`LiveCtx`] snapshot gathered once per tick; nothing here locks the
//! pet state machine, and every native call happens on the script tick only.

pub mod bag;
pub mod bird;
pub mod fence;
pub mod handover;
pub mod mark;
pub mod mount;
pub mod saddlebag;

pub use bag::BagLive;
pub use bird::BirdLive;
pub use fence::FenceLive;
pub use handover::HandoverLive;
pub use mark::MarkLive;
pub use mount::MountLive;
pub use saddlebag::SaddleLive;

use pets_core::api::legacy::capability::CapabilityTable;

/// Enhanced interaction actions that enter through the key map (§3.5 / §5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveAction {
    HandoverWeapon,
    CarryBag,
    ContrabandBring,
    BirdViewToggle,
    MarkEnemy,
    MountRide,
    SaddleBag,
}

impl LiveAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HandoverWeapon => "handover_weapon",
            Self::CarryBag => "carry_bag",
            Self::ContrabandBring => "contraband_bring",
            Self::BirdViewToggle => "bird_view_toggle",
            Self::MarkEnemy => "mark_enemy",
            Self::MountRide => "mount_ride",
            Self::SaddleBag => "saddle_bag",
        }
    }
}

/// Per-tick live facts. Copied out of the pet state machine before any feature runs, so the
/// features never borrow `K9Host` and can be driven independently.
#[derive(Clone, Debug)]
pub struct LiveCtx<'a> {
    pub now_ms: u64,
    /// Player control sub-handle pair.
    pub player: (u64, u64),
    /// Live pet entity, `None` while dismissed / not spawned.
    pub pet: Option<(u64, u64)>,
    /// Active pet species key (`dog`, `cat`, `bird`, `horse`, ...).
    pub species: String,
    /// Active roster uid (for logs).
    pub uid: String,
    /// Active pet display name (for logs).
    pub name: String,
    pub ui_open: bool,
    pub enabled: bool,
    pub foreground: bool,
    pub caps: &'a CapabilityTable,
}

impl LiveCtx<'_> {
    /// Live pet entity or `(0, 0)` when absent.
    pub fn pet_pair(&self) -> (u64, u64) {
        self.pet.unwrap_or((0, 0))
    }
}

/// Uniform feature seam: one key edge, one tick, one disable cleanup.
pub trait LiveFeature {
    /// A key/action edge routed here (L0 or L1 row). Returns log lines to emit.
    fn on_action(&mut self, ctx: &LiveCtx<'_>) -> Vec<String>;

    /// Script-tick step (cross-frame state machines, forced exits, pending releases).
    fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String>;

    /// Disable/shutdown: local state only — never a native call (shutdown is off-tick).
    fn on_disable(&mut self) -> Vec<String>;

    /// True while a cross-frame transaction is in flight.
    fn is_active(&self) -> bool;
}

/// Owns all seven live feature controllers.
pub struct LiveOps {
    pub handover: HandoverLive,
    pub bag: BagLive,
    pub fence: FenceLive,
    pub bird: BirdLive,
    pub mark: MarkLive,
    pub mount: MountLive,
    pub saddle: SaddleLive,
}

impl Default for LiveOps {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveOps {
    pub fn new() -> Self {
        Self {
            handover: HandoverLive::new(),
            bag: BagLive::new(),
            fence: FenceLive::new(),
            bird: BirdLive::new(),
            mark: MarkLive::new(),
            mount: MountLive::new(),
            saddle: SaddleLive::new(),
        }
    }

    /// Route one action edge to its owning feature.
    pub fn on_action(&mut self, action: LiveAction, ctx: &LiveCtx<'_>) -> Vec<String> {
        match action {
            LiveAction::HandoverWeapon => self.handover.on_action(ctx),
            LiveAction::CarryBag => self.bag.on_action(ctx),
            LiveAction::ContrabandBring => self.fence.on_action(ctx),
            LiveAction::BirdViewToggle => self.bird.on_action(ctx),
            LiveAction::MarkEnemy => self.mark.on_action(ctx),
            LiveAction::MountRide => self.mount.on_action(ctx),
            LiveAction::SaddleBag => self.saddle.on_action(ctx),
        }
    }

    /// Script-tick step for every feature, in a stable order.
    pub fn tick(&mut self, ctx: &LiveCtx<'_>) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.handover.tick(ctx));
        out.extend(self.bag.tick(ctx));
        out.extend(self.fence.tick(ctx));
        out.extend(self.bird.tick(ctx));
        out.extend(self.mark.tick(ctx));
        out.extend(self.mount.tick(ctx));
        out.extend(self.saddle.tick(ctx));
        out
    }

    /// Local-only cleanup on disable/shutdown.
    pub fn on_disable(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        out.extend(self.handover.on_disable());
        out.extend(self.bag.on_disable());
        out.extend(self.fence.on_disable());
        out.extend(self.bird.on_disable());
        out.extend(self.mark.on_disable());
        out.extend(self.mount.on_disable());
        out.extend(self.saddle.on_disable());
        out
    }

    /// True while any feature holds a cross-frame transaction or camera/release pending.
    pub fn any_active(&self) -> bool {
        self.handover.is_active()
            || self.bag.is_active()
            || self.fence.is_active()
            || self.bird.is_active()
            || self.mark.is_active()
            || self.mount.is_active()
            || self.saddle.is_active()
    }
}
