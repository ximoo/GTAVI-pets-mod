//! Vehicle seating model for K9 companions: vehicle classes, seat candidates, truck-bed
//! anchors and attach validation. Pure logic; the host supplies bone positions and vehicles.

use crate::breeds::{species_key, PetSize, Species};
use crate::features::capability::{self, Action, CapabilityState};
use crate::features::clearance;

/// Vehicle classes we distinguish when seating the companion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleClass {
    Motorcycle,
    Sedan,
    Suv,
    Pickup,
    Truck,
    Van,
    Boat,
    Helicopter,
    Plane,
    Other,
}

impl VehicleClass {
    pub fn key(self) -> &'static str {
        match self {
            VehicleClass::Motorcycle => "motorcycle",
            VehicleClass::Sedan => "sedan",
            VehicleClass::Suv => "suv",
            VehicleClass::Pickup => "pickup",
            VehicleClass::Truck => "truck",
            VehicleClass::Van => "van",
            VehicleClass::Boat => "boat",
            VehicleClass::Helicopter => "helicopter",
            VehicleClass::Plane => "plane",
            VehicleClass::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim() {
            "motorcycle" => VehicleClass::Motorcycle,
            "sedan" => VehicleClass::Sedan,
            "suv" => VehicleClass::Suv,
            "pickup" => VehicleClass::Pickup,
            "truck" => VehicleClass::Truck,
            "van" => VehicleClass::Van,
            "boat" => VehicleClass::Boat,
            "helicopter" => VehicleClass::Helicopter,
            "plane" => VehicleClass::Plane,
            "other" => VehicleClass::Other,
            _ => return None,
        })
    }

    /// Classes whose cargo area can carry the pet.
    pub fn has_bed(self) -> bool {
        matches!(self, VehicleClass::Pickup | VehicleClass::Truck | VehicleClass::Van)
    }
}

/// Where the companion rides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeatKind {
    Auto,
    Front,
    Back,
    Bed,
    Deck,
    None,
}

impl SeatKind {
    pub fn key(self) -> &'static str {
        match self {
            SeatKind::Auto => "auto",
            SeatKind::Front => "front",
            SeatKind::Back => "back",
            SeatKind::Bed => "bed",
            SeatKind::Deck => "deck",
            SeatKind::None => "none",
        }
    }

    /// Legacy `pets.json` seat numbers: 0 front, 1 back, 2 bed.
    pub fn from_legacy(seat: i32) -> SeatKind {
        match seat {
            0 => SeatKind::Front,
            1 => SeatKind::Back,
            2 => SeatKind::Bed,
            _ => SeatKind::Auto,
        }
    }

    pub fn to_legacy(self) -> Option<i32> {
        match self {
            SeatKind::Front => Some(0),
            SeatKind::Back => Some(1),
            SeatKind::Bed => Some(2),
            _ => None,
        }
    }
}

/// Posture kept while attached in a cargo bed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BedMode {
    Stand,
    Sit,
}

impl BedMode {
    pub fn key(self) -> &'static str {
        match self {
            BedMode::Stand => "stand",
            BedMode::Sit => "sit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim() {
            "stand" => Some(BedMode::Stand),
            "sit" => Some(BedMode::Sit),
            _ => None,
        }
    }
}

/// A model row in the vehicle table; populated from in-game captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleModel {
    pub model: u64,
    pub class: VehicleClass,
    pub open_bed: bool,
}

/// Known model hashes. Empty until hashes are captured in game; fills are additive and the
/// skeleton heuristic below stays the fallback.
pub const VEHICLE_MODELS: &[VehicleModel] = &[];

pub fn model_lookup(model: u64) -> Option<&'static VehicleModel> {
    VEHICLE_MODELS.iter().find(|m| m.model == model)
}

/// Skeleton heuristic used when the model table has no entry.
pub fn classify_by_bones(is_boat: bool, has_any_seat: bool, has_rear_wheels: bool) -> VehicleClass {
    if is_boat {
        VehicleClass::Boat
    } else if has_any_seat {
        VehicleClass::Other
    } else if has_rear_wheels {
        VehicleClass::Truck
    } else {
        VehicleClass::Other
    }
}

/// Minimum vehicle-local distance between the rearmost seat bone and the rear axle centre for a
/// four-wheeled vehicle with seats to count as a pickup/truck with a cargo bed. Short sports cars
/// and ordinary sedans keep the rear axle close behind the seats; pickups and regular-cab trucks
/// leave a long bed behind the cabin. Heuristic until model-table hashes are captured in game.
pub const BED_REAR_OFFSET_MIN: f32 = 1.8;

/// Bone/skeleton facts collected from a vehicle entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BoneProbe {
    pub is_boat: bool,
    pub has_front_seat: bool,
    pub has_rear_seat: bool,
    /// Both rear wheel bones (`wheel_lr` and `wheel_rr`) exist.
    pub has_rear_wheels: bool,
    /// Vehicle-local distance along Y between the rear axle centre and the rearmost seat bone.
    pub seat_to_rear_axle: Option<f32>,
}

/// Classifies a vehicle from its skeleton; returns the class and whether it has an open bed.
///
/// A four-wheeled vehicle with a seat bone and a long rear overhang is a pickup (when it also has
/// a rear seat) or a regular-cab truck (front seat only). Without that overhang the seat layout
/// picks sedan vs motorcycle; the seatless rear-wheel case keeps the legacy truck reading.
pub fn classify_from_probe(p: &BoneProbe) -> (VehicleClass, bool) {
    if p.is_boat {
        return (VehicleClass::Boat, false);
    }
    let long_bed = p
        .seat_to_rear_axle
        .map_or(false, |d| d.is_finite() && d >= BED_REAR_OFFSET_MIN);
    let has_seat = p.has_rear_seat || p.has_front_seat;
    if p.has_rear_wheels && has_seat && long_bed {
        if p.has_rear_seat {
            return (VehicleClass::Pickup, true);
        }
        return (VehicleClass::Truck, true);
    }
    if p.has_rear_seat {
        return (VehicleClass::Sedan, false);
    }
    if p.has_front_seat {
        return (VehicleClass::Motorcycle, false);
    }
    if p.has_rear_wheels {
        return (VehicleClass::Truck, true);
    }
    (VehicleClass::Other, false)
}

/// Capability-matrix zone name for a vehicle seat candidate (no species branching).
pub fn ride_zone(class: VehicleClass, seat: SeatKind) -> Option<&'static str> {
    match seat {
        SeatKind::Bed if class.has_bed() => Some("TruckBed"),
        SeatKind::Front | SeatKind::Back
            if !matches!(class, VehicleClass::Boat | VehicleClass::Helicopter | VehicleClass::Plane) =>
        {
            Some("Cabin")
        }
        SeatKind::Deck => Some("Deck"),
        _ => None,
    }
}

/// Data-driven seat check through `capability::allow`, emitting the design log line.
pub fn ride_decision<S: CapabilityState + ?Sized>(
    state: &S,
    species: &str,
    class: VehicleClass,
    seat: SeatKind,
    logs: &mut Vec<String>,
) -> bool {
    let Some(zone) = ride_zone(class, seat) else {
        logs.push(format!("capability: denied species={species} action=ride reason=ride_not_allowed"));
        return false;
    };
    let decision = capability::allow(state, species, Action::Ride(zone));
    logs.push(clearance::capability_log(&decision, species, Action::Ride(zone)));
    decision.allowed
}

/// Ordered seat candidates gated by the capability matrix **before** any clearance probe.
/// Species with an empty `allowed_ride` (e.g. rides as a mount) never reach occupant landings.
pub fn seat_candidates_for<S: CapabilityState + ?Sized>(
    state: &S,
    species: &str,
    class: VehicleClass,
    auto: bool,
    legacy_seat: i32,
    open_bed: bool,
    allow_truck_bed: bool,
    logs: &mut Vec<String>,
) -> Vec<SeatKind> {
    let can_bed = open_bed && allow_truck_bed
        && ride_decision(state, species, class, SeatKind::Bed, logs);
    let ordered = seat_candidates(class, auto, legacy_seat, open_bed, can_bed);
    let mut out = Vec::new();
    for seat in ordered {
        if ride_decision(state, species, class, seat, logs) && !out.contains(&seat) {
            out.push(seat);
        }
    }
    out
}

/// Seat candidates gated by the single process-wide disk-loaded capability table.
pub fn seat_candidates_for_active(
    species: &str,
    class: VehicleClass,
    auto: bool,
    legacy_seat: i32,
    open_bed: bool,
    allow_truck_bed: bool,
    logs: &mut Vec<String>,
) -> Vec<SeatKind> {
    seat_candidates_for(
        &crate::state::active_capabilities(),
        species,
        class,
        auto,
        legacy_seat,
        open_bed,
        allow_truck_bed,
        logs,
    )
}

/// Whether the cargo bed may carry this companion, read from a supplied capability state
/// (pickup-bed exception: `allowed_ride` contains `TruckBed`).
pub fn bed_allowed_with<S: CapabilityState + ?Sized>(
    state: &S,
    class: VehicleClass,
    open_bed: bool,
    allow_truck_bed: bool,
    species: Species,
    _size: PetSize,
) -> bool {
    if !class.has_bed() || !open_bed || !allow_truck_bed {
        return false;
    }
    let mut logs = Vec::new();
    let ok = ride_decision(state, species_key(species), class, SeatKind::Bed, &mut logs);
    clearance::emit_logs(&logs);
    ok
}

/// Whether the cargo bed may carry this companion, consumed from the single shared
/// `config/species.json` table (never rebuilt per call).
pub fn bed_allowed(class: VehicleClass, open_bed: bool, allow_truck_bed: bool, species: Species, size: PetSize) -> bool {
    bed_allowed_with(&crate::state::active_capabilities(), class, open_bed, allow_truck_bed, species, size)
}

/// Ordered seat candidates for a vehicle. When `auto` is false, the legacy seat setting is tried
/// first and kept only if the class allows it; otherwise the automatic order is used.
pub fn seat_candidates(
    class: VehicleClass,
    auto: bool,
    legacy_seat: i32,
    open_bed: bool,
    can_bed: bool,
) -> Vec<SeatKind> {
    let natural: Vec<SeatKind> = match class {
        VehicleClass::Motorcycle => vec![SeatKind::Back, SeatKind::Front],
        VehicleClass::Sedan | VehicleClass::Suv | VehicleClass::Other => vec![SeatKind::Front, SeatKind::Back],
        VehicleClass::Pickup | VehicleClass::Truck | VehicleClass::Van => {
            if open_bed && can_bed {
                vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]
            } else {
                vec![SeatKind::Back, SeatKind::Front]
            }
        }
        VehicleClass::Boat => vec![SeatKind::Deck],
        VehicleClass::Helicopter | VehicleClass::Plane => vec![],
    };
    if auto {
        return natural;
    }
    let preferred = SeatKind::from_legacy(legacy_seat);
    if preferred != SeatKind::Auto && natural.contains(&preferred) {
        let mut out = vec![preferred];
        out.extend(natural.into_iter().filter(|s| *s != preferred));
        out
    } else {
        natural
    }
}

/// The first candidate, or `None` when the companion has to wait outside.
pub fn default_seat(candidates: &[SeatKind]) -> Option<SeatKind> {
    candidates.first().copied()
}

/// Cycles to the next candidate (`Num2` / menu Seat). With zero or one candidate the current
/// selection is returned unchanged.
pub fn next_seat(candidates: &[SeatKind], current: SeatKind) -> SeatKind {
    if candidates.len() <= 1 {
        return candidates.first().copied().unwrap_or(SeatKind::None);
    }
    match candidates.iter().position(|s| *s == current) {
        Some(i) => candidates[(i + 1) % candidates.len()],
        None => candidates[0],
    }
}

/// Wheel/chassis local points needed to place a companion in a cargo bed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelAnchors {
    pub wheel_l: Option<[f32; 3]>,
    pub wheel_r: Option<[f32; 3]>,
    pub chassis: [f32; 3],
}

/// Per-class bed shape in vehicle-local meters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BedShape {
    /// Extra inset from the rear overhang towards the front of the bed.
    pub bed_inset: f32,
    /// Distance from the rear axle centre to the tail of the vehicle.
    pub rear_overhang: f32,
    /// Height of the bed floor above the rear wheels.
    pub bed_floor: f32,
    /// Which way is towards the rear along local Y; -1 by default.
    pub axis_sign: f32,
}

impl Default for BedShape {
    fn default() -> Self {
        Self { bed_inset: 0.6, rear_overhang: 1.0, bed_floor: 0.85, axis_sign: -1.0 }
    }
}

/// Legacy `VehSeatOffsetX/Y/Z` overrides; zero means no override.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SeatOffsets {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Where to attach the companion; `rotation` stays zero so it faces along the vehicle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitchAnchor {
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
    /// True when the computed height was clamped into `BED_Z_MIN..=BED_Z_MAX`.
    pub clamped_z: bool,
}

pub const BED_Z_MIN: f32 = 0.5;
pub const BED_Z_MAX: f32 = 1.5;
/// Large dogs stand a little higher above the bed floor.
pub const LARGE_DOG_Z_LIFT: f32 = 0.05;

/// Computes the cargo-bed anchor from the rear-wheel local points.
pub fn bed_anchor(
    anchors: &WheelAnchors,
    shape: &BedShape,
    size: PetSize,
    overrides: &SeatOffsets,
) -> HitchAnchor {
    let (base_x, base_y, base_z) = match (anchors.wheel_l, anchors.wheel_r) {
        (Some(l), Some(r)) => ((l[0] + r[0]) * 0.5, (l[1] + r[1]) * 0.5, l[2].max(r[2])),
        (Some(l), None) => (l[0], l[1], l[2]),
        (None, Some(r)) => (r[0], r[1], r[2]),
        (None, None) => (anchors.chassis[0], anchors.chassis[1], anchors.chassis[2]),
    };
    let x = base_x + overrides.x;
    let y = base_y + shape.axis_sign * (shape.rear_overhang + shape.bed_inset) + overrides.y;
    let lift = match size {
        PetSize::Small => 0.0,
        PetSize::Large => LARGE_DOG_Z_LIFT,
    };
    let raw_z = base_z + shape.bed_floor + lift + overrides.z;
    let z = if raw_z.is_nan() {
        shape.bed_floor
    } else {
        raw_z.clamp(BED_Z_MIN, BED_Z_MAX)
    };
    let clamped_z = (z - raw_z).abs() > f32::EPSILON;
    HitchAnchor { offset: [x, y, z], rotation: [0.0, 0.0, 0.0], clamped_z }
}

/// Vehicle class re-check cadence while riding. Attach health itself is left to
/// `IS_ENTITY_ATTACHED` plus the ride-loose check, matching upstream.
pub const CLASS_RECHECK_MS: u32 = 2000;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::capability::CapabilityTable;

    #[test]
    fn class_keys_round_trip() {
        for c in [
            VehicleClass::Motorcycle,
            VehicleClass::Sedan,
            VehicleClass::Suv,
            VehicleClass::Pickup,
            VehicleClass::Truck,
            VehicleClass::Van,
            VehicleClass::Boat,
            VehicleClass::Helicopter,
            VehicleClass::Plane,
            VehicleClass::Other,
        ] {
            assert_eq!(VehicleClass::parse(c.key()), Some(c));
        }
        assert_eq!(VehicleClass::parse(" tank "), None);
        assert!(VehicleClass::Pickup.has_bed() && VehicleClass::Truck.has_bed() && VehicleClass::Van.has_bed());
        assert!(!VehicleClass::Sedan.has_bed() && !VehicleClass::Boat.has_bed() && !VehicleClass::Plane.has_bed());
    }

    #[test]
    fn model_table_lookup_is_empty_and_safe() {
        assert!(model_lookup(0).is_none());
        assert!(model_lookup(u64::MAX).is_none());
    }

    #[test]
    fn bones_heuristic() {
        assert_eq!(classify_by_bones(true, true, true), VehicleClass::Boat);
        assert_eq!(classify_by_bones(false, true, true), VehicleClass::Other);
        assert_eq!(classify_by_bones(false, false, true), VehicleClass::Truck);
        assert_eq!(classify_by_bones(false, false, false), VehicleClass::Other);
    }

    #[test]
    fn probe_classifies_pickup_regular_cab_sedan_sportscar_bike() {
        // Crew-cab pickup: front + rear seats, both rear wheels, long bed behind the rear seat.
        let pickup = BoneProbe {
            is_boat: false,
            has_front_seat: true,
            has_rear_seat: true,
            has_rear_wheels: true,
            seat_to_rear_axle: Some(2.0),
        };
        assert_eq!(classify_from_probe(&pickup), (VehicleClass::Pickup, true));

        // Regular-cab truck: front seat only, long rear overhang.
        let truck = BoneProbe {
            has_front_seat: true,
            has_rear_wheels: true,
            seat_to_rear_axle: Some(BED_REAR_OFFSET_MIN),
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&truck), (VehicleClass::Truck, true));

        // Sedan: rear seats but the rear axle sits close behind them.
        let sedan = BoneProbe {
            has_front_seat: true,
            has_rear_seat: true,
            has_rear_wheels: true,
            seat_to_rear_axle: Some(0.9),
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&sedan), (VehicleClass::Sedan, false));

        // Just under the bed threshold: still a cabin car, never a bed.
        let near = BoneProbe {
            has_front_seat: true,
            has_rear_seat: true,
            has_rear_wheels: true,
            seat_to_rear_axle: Some(BED_REAR_OFFSET_MIN - 0.01),
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&near), (VehicleClass::Sedan, false));

        // Two-seat sports car: no rear seat and no long overhang -> motorcycle seat layout.
        let sports = BoneProbe {
            has_front_seat: true,
            has_rear_wheels: true,
            seat_to_rear_axle: Some(1.5),
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&sports), (VehicleClass::Motorcycle, false));

        // Motorcycle: a single seat bone and no overhang measurement, or long but only one wheel.
        let bike = BoneProbe {
            has_front_seat: true,
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&bike), (VehicleClass::Motorcycle, false));

        // Boat always wins, even with seat/wheel bones that look like a car.
        let boat = BoneProbe {
            is_boat: true,
            ..pickup
        };
        assert_eq!(classify_from_probe(&boat), (VehicleClass::Boat, false));

        // No seat bones + rear wheels keeps the legacy truck reading.
        let seatless = BoneProbe {
            has_rear_wheels: true,
            ..BoneProbe::default()
        };
        assert_eq!(classify_from_probe(&seatless), (VehicleClass::Truck, true));

        // Nothing recognisable -> Other, no bed.
        assert_eq!(classify_from_probe(&BoneProbe::default()), (VehicleClass::Other, false));
    }

    #[test]
    fn seat_candidates_auto_by_class() {
        assert_eq!(seat_candidates(VehicleClass::Motorcycle, true, 0, false, false), vec![SeatKind::Back, SeatKind::Front]);
        assert_eq!(seat_candidates(VehicleClass::Sedan, true, 0, false, false), vec![SeatKind::Front, SeatKind::Back]);
        assert_eq!(seat_candidates(VehicleClass::Suv, true, 0, false, false), vec![SeatKind::Front, SeatKind::Back]);
        assert_eq!(seat_candidates(VehicleClass::Pickup, true, 0, true, true), vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]);
        assert_eq!(seat_candidates(VehicleClass::Pickup, true, 0, false, true), vec![SeatKind::Back, SeatKind::Front]);
        assert_eq!(seat_candidates(VehicleClass::Pickup, true, 0, true, false), vec![SeatKind::Back, SeatKind::Front]);
        assert_eq!(seat_candidates(VehicleClass::Truck, true, 0, true, true), vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]);
        assert_eq!(seat_candidates(VehicleClass::Van, true, 0, true, true), vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]);
        assert_eq!(seat_candidates(VehicleClass::Boat, true, 0, false, false), vec![SeatKind::Deck]);
        assert!(seat_candidates(VehicleClass::Helicopter, true, 0, false, false).is_empty());
        assert_eq!(default_seat(&seat_candidates(VehicleClass::Helicopter, true, 0, false, false)), None);
        assert_eq!(default_seat(&seat_candidates(VehicleClass::Pickup, true, 0, true, true)), Some(SeatKind::Bed));
    }

    #[test]
    fn plane_and_helicopter_have_no_seats() {
        for class in [VehicleClass::Helicopter, VehicleClass::Plane] {
            let auto = seat_candidates(class, true, 0, false, true);
            assert!(auto.is_empty(), "{} auto", class.key());
            assert_eq!(default_seat(&auto), None);
            let legacy = seat_candidates(class, false, 1, false, true);
            assert!(legacy.is_empty(), "{} legacy seat", class.key());
            assert!(!class.has_bed());
        }
    }

    #[test]
    fn legacy_seat_is_opened_first_when_allowed() {
        // seat=2 (bed) on a pickup with an open bed.
        assert_eq!(
            seat_candidates(VehicleClass::Pickup, false, 2, true, true),
            vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]
        );
        // seat=2 on a sedan is not allowed and falls back to the automatic order.
        assert_eq!(seat_candidates(VehicleClass::Sedan, false, 2, false, false), vec![SeatKind::Front, SeatKind::Back]);
        // seat=1 (back) on a sedan opens the back seat first.
        assert_eq!(seat_candidates(VehicleClass::Sedan, false, 1, false, false), vec![SeatKind::Back, SeatKind::Front]);
        // seat=0 (front) on a pickup puts the front seat first.
        assert_eq!(
            seat_candidates(VehicleClass::Pickup, false, 0, true, true),
            vec![SeatKind::Front, SeatKind::Bed, SeatKind::Back]
        );
        // Boat has only the deck; the legacy seat is ignored.
        assert_eq!(seat_candidates(VehicleClass::Boat, false, 2, false, false), vec![SeatKind::Deck]);
        // Out-of-range legacy values go automatic.
        assert_eq!(seat_candidates(VehicleClass::Sedan, false, 9, false, false), vec![SeatKind::Front, SeatKind::Back]);
    }

    #[test]
    fn seat_cycling_wraps_and_handles_single_candidates() {
        let sedan = vec![SeatKind::Front, SeatKind::Back];
        assert_eq!(next_seat(&sedan, SeatKind::Front), SeatKind::Back);
        assert_eq!(next_seat(&sedan, SeatKind::Back), SeatKind::Front);
        assert_eq!(next_seat(&sedan, SeatKind::Bed), SeatKind::Front);
        let boat = vec![SeatKind::Deck];
        assert_eq!(next_seat(&boat, SeatKind::Deck), SeatKind::Deck);
        assert_eq!(next_seat(&[], SeatKind::Auto), SeatKind::None);
        let pickup = vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back];
        assert_eq!(next_seat(&pickup, SeatKind::Bed), SeatKind::Front);
        assert_eq!(next_seat(&pickup, SeatKind::Front), SeatKind::Back);
        assert_eq!(next_seat(&pickup, SeatKind::Back), SeatKind::Bed);
    }

    #[test]
    fn legacy_seat_mapping_and_round_trip() {
        assert_eq!(SeatKind::from_legacy(0), SeatKind::Front);
        assert_eq!(SeatKind::from_legacy(1), SeatKind::Back);
        assert_eq!(SeatKind::from_legacy(2), SeatKind::Bed);
        assert_eq!(SeatKind::from_legacy(-1), SeatKind::Auto);
        assert_eq!(SeatKind::Front.to_legacy(), Some(0));
        assert_eq!(SeatKind::Back.to_legacy(), Some(1));
        assert_eq!(SeatKind::Bed.to_legacy(), Some(2));
        assert_eq!(SeatKind::Deck.to_legacy(), None);
        assert_eq!(SeatKind::Auto.to_legacy(), None);
    }

    #[test]
    fn bed_allowed_follows_class_bed_and_species() {
        for species in [Species::Dog, Species::Cat, Species::Alligator, Species::Wildlife] {
            for size in [PetSize::Small, PetSize::Large] {
                // Pets ride in the bed of an open pickup/truck/van when enabled, regardless of size.
                assert!(bed_allowed(VehicleClass::Pickup, true, true, species, size));
                assert!(bed_allowed(VehicleClass::Truck, true, true, species, size));
                assert!(bed_allowed(VehicleClass::Van, true, true, species, size));
                assert!(!bed_allowed(VehicleClass::Pickup, false, true, species, size));
                assert!(!bed_allowed(VehicleClass::Pickup, true, false, species, size));
                assert!(!bed_allowed(VehicleClass::Sedan, true, true, species, size));
                assert!(!bed_allowed(VehicleClass::Boat, true, true, species, size));
                assert!(!bed_allowed(VehicleClass::Helicopter, true, true, species, size));
                assert!(!bed_allowed(VehicleClass::Plane, true, true, species, size));
            }
        }
    }

    #[test]
    fn bed_anchor_uses_rear_wheels_and_axis() {
        let anchors = WheelAnchors {
            wheel_l: Some([-0.9, -1.6, 0.45]),
            wheel_r: Some([0.9, -1.6, 0.5]),
            chassis: [0.0, 0.0, 0.6],
        };
        let shape = BedShape::default();
        let a = bed_anchor(&anchors, &shape, PetSize::Small, &SeatOffsets::default());
        assert_eq!(a.offset[0], 0.0);
        assert!((a.offset[1] - (-1.6 - 1.6)).abs() < 1e-5);
        assert!((a.offset[2] - 1.35).abs() < 1e-5);
        assert!(!a.clamped_z);
        assert_eq!(a.rotation, [0.0, 0.0, 0.0]);

        let large = bed_anchor(&anchors, &shape, PetSize::Large, &SeatOffsets::default());
        assert!((large.offset[2] - 1.40).abs() < 1e-5);
    }

    #[test]
    fn bed_anchor_single_wheel_and_chassis_fallback() {
        let shape = BedShape::default();
        let one = WheelAnchors { wheel_l: Some([-1.0, -1.5, 0.4]), wheel_r: None, chassis: [0.0, 0.0, 0.6] };
        let a = bed_anchor(&one, &shape, PetSize::Small, &SeatOffsets::default());
        assert_eq!(a.offset[0], -1.0);
        assert!((a.offset[1] - (-3.1)).abs() < 1e-5);
        assert!((a.offset[2] - 1.25).abs() < 1e-5);

        let none = WheelAnchors { wheel_l: None, wheel_r: None, chassis: [0.1, 2.0, 0.7] };
        let a = bed_anchor(&none, &shape, PetSize::Small, &SeatOffsets::default());
        assert_eq!(a.offset[0], 0.1);
        assert!((a.offset[1] - (2.0 - 1.0 - 0.6)).abs() < 1e-5);
        assert_eq!(a.offset[2], BED_Z_MAX);
        assert!(a.clamped_z);
    }

    #[test]
    fn bed_anchor_clamps_height_and_applies_overrides() {
        let anchors = WheelAnchors { wheel_l: Some([0.0, 0.0, 5.0]), wheel_r: Some([0.0, 0.0, 5.0]), chassis: [0.0, 0.0, 0.0] };
        let shape = BedShape::default();
        let a = bed_anchor(&anchors, &shape, PetSize::Small, &SeatOffsets::default());
        assert_eq!(a.offset[2], BED_Z_MAX);
        assert!(a.clamped_z);

        let low = WheelAnchors { wheel_l: Some([0.0, 0.0, -5.0]), wheel_r: Some([0.0, 0.0, -5.0]), chassis: [0.0; 3] };
        let a = bed_anchor(&low, &shape, PetSize::Small, &SeatOffsets::default());
        assert_eq!(a.offset[2], BED_Z_MIN);
        assert!(a.clamped_z);

        let base = WheelAnchors { wheel_l: Some([-0.9, -1.6, 0.45]), wheel_r: Some([0.9, -1.6, 0.45]), chassis: [0.0; 3] };
        let with = bed_anchor(&base, &shape, PetSize::Small, &SeatOffsets { x: 0.2, y: -0.3, z: 0.1 });
        let plain = bed_anchor(&base, &shape, PetSize::Small, &SeatOffsets::default());
        assert!((with.offset[0] - plain.offset[0] - 0.2).abs() < 1e-5);
        assert!((with.offset[1] - plain.offset[1] + 0.3).abs() < 1e-5);
        assert!((with.offset[2] - plain.offset[2] - 0.1).abs() < 1e-5);
    }

    #[test]
    fn bed_anchor_custom_axis_sign_and_shape() {
        let anchors = WheelAnchors { wheel_l: Some([0.0, 2.0, 0.5]), wheel_r: Some([0.0, 2.0, 0.5]), chassis: [0.0; 3] };
        let shape = BedShape { bed_inset: 0.4, rear_overhang: 0.5, bed_floor: 0.7, axis_sign: 1.0 };
        let a = bed_anchor(&anchors, &shape, PetSize::Small, &SeatOffsets::default());
        assert!((a.offset[1] - (2.0 + 0.9)).abs() < 1e-5);
        assert!((a.offset[2] - 1.2).abs() < 1e-5);
    }

    #[test]
    fn bed_mode_round_trips() {
        assert_eq!(BedMode::parse("stand"), Some(BedMode::Stand));
        assert_eq!(BedMode::parse("sit"), Some(BedMode::Sit));
        assert_eq!(BedMode::parse("sit "), Some(BedMode::Sit));
        assert_eq!(BedMode::parse("crouch"), None);
        assert_eq!(BedMode::Stand.key(), "stand");
        assert_eq!(BedMode::Sit.key(), "sit");
    }

    #[test]
    fn cadence_constants_are_sane() {
        assert_eq!(CLASS_RECHECK_MS, 2000);
    }

    #[test]
    fn bed_allowed_uses_capability_matrix_with_bird_and_horse() {
        // Bird: pickup bed exception, Cabin forbidden.
        assert!(bed_allowed(VehicleClass::Pickup, true, true, Species::Dog, PetSize::Small));
        assert!(!bed_allowed(VehicleClass::Sedan, true, true, Species::Dog, PetSize::Small));
        let caps = CapabilityTable::embedded();
        let mut logs = Vec::new();
        assert!(ride_decision(&caps, "bird", VehicleClass::Pickup, SeatKind::Bed, &mut logs));
        assert!(!ride_decision(&caps, "bird", VehicleClass::Pickup, SeatKind::Front, &mut logs));
        assert!(!ride_decision(&caps, "horse", VehicleClass::Pickup, SeatKind::Bed, &mut logs));
        assert!(logs.contains(&"capability: allowed species=bird action=ride zone=TruckBed".to_string()));
        assert!(logs.contains(&"capability: denied species=bird action=ride reason=ride_not_allowed".to_string()));
        assert!(logs.contains(&"capability: denied species=horse action=ride reason=ride_not_allowed".to_string()));
    }

    #[test]
    fn seat_candidates_for_gates_by_capability_before_clearance() {
        let caps = CapabilityTable::embedded();
        let mut logs = Vec::new();
        let bird = seat_candidates_for(&caps, "bird", VehicleClass::Pickup, true, 2, true, true, &mut logs);
        assert_eq!(bird, vec![SeatKind::Bed]);
        assert_eq!(logs[0], "capability: allowed species=bird action=ride zone=TruckBed");
        assert!(logs.iter().any(|l| l.starts_with("capability: denied species=bird action=ride")));

        let mut logs = Vec::new();
        let dog = seat_candidates_for(&caps, "dog", VehicleClass::Pickup, true, 2, true, true, &mut logs);
        assert_eq!(dog, vec![SeatKind::Bed, SeatKind::Front, SeatKind::Back]);

        let mut logs = Vec::new();
        let horse = seat_candidates_for(&caps, "horse", VehicleClass::Pickup, true, 2, true, true, &mut logs);
        assert!(horse.is_empty(), "mount species never takes vehicle occupant landings");
    }

    #[test]
    fn config_override_changes_ride_candidates() {
        let mut caps = CapabilityTable::embedded();
        caps.species.get_mut("bird").unwrap().allowed_ride = vec!["Cabin".into()];
        let mut logs = Vec::new();
        assert_eq!(
            seat_candidates_for(&caps, "bird", VehicleClass::Pickup, true, 2, true, true, &mut logs),
            vec![SeatKind::Back, SeatKind::Front]
        );
        assert!(logs.iter().any(|l| l == "capability: allowed species=bird action=ride zone=Cabin"));
    }

    #[test]
    fn disk_config_table_changes_bed_allowed_behavior() {
        let dir = std::env::temp_dir().join(format!("pets-bed-{}", std::process::id()));
        let config_dir = dir.join("config");
        std::fs::create_dir_all(&config_dir).expect("temp config dir");
        let embedded = CapabilityTable::embedded();
        assert!(bed_allowed_with(&embedded, VehicleClass::Pickup, true, true, Species::Cat, PetSize::Small));

        let mut narrowed = embedded.clone();
        narrowed.species.get_mut("cat").unwrap().allowed_ride = vec!["Cabin".into()];
        let json = format!(
            "{{\"schema_version\":2,\"species\":{{{}}}}}",
            narrowed.species.iter().map(|(name, row)| format!(
                "\"{name}\":{{\"can_enter_interior\":{},\"allowed_ride\":[{}],\"can_carry_bag\":{},\"can_fetch_weapon\":{},\"can_stealth_mark\":{},\"can_share_first_person_view\":{},\"can_mount\":{},\"saddle_bag_slots\":{},\"can_attack\":{},\"can_wear_outfit\":{},\"recruit\":\"{}\"}}",
                row.can_enter_interior,
                row.allowed_ride.iter().map(|z| format!("\"{z}\"")).collect::<Vec<_>>().join(","),
                row.can_carry_bag, row.can_fetch_weapon, row.can_stealth_mark,
                row.can_share_first_person_view, row.can_mount, row.saddle_bag_slots,
                row.can_attack, row.can_wear_outfit, row.recruit,
            )).collect::<Vec<_>>().join(",")
        );
        std::fs::write(config_dir.join("species.json"), json).expect("write species config");
        let disk = crate::state::load_capabilities_from(&dir).expect("load species config");
        assert_eq!(disk, narrowed);
        assert!(!bed_allowed_with(&disk, VehicleClass::Pickup, true, true, Species::Cat, PetSize::Small));
        assert!(bed_allowed_with(&disk, VehicleClass::Pickup, true, true, Species::Dog, PetSize::Small));
        let mut narrowed_logs = Vec::new();
        assert_eq!(
            seat_candidates_for(&disk, "cat", VehicleClass::Pickup, true, 2, true, true, &mut narrowed_logs),
            vec![SeatKind::Back, SeatKind::Front]
        );
        assert_eq!(
            seat_candidates_for_active("cat", VehicleClass::Pickup, true, 2, true, true, &mut Vec::new()),
            seat_candidates_for(&crate::state::active_capabilities(), "cat",
                VehicleClass::Pickup, true, 2, true, true, &mut Vec::new())
        );
        let _ = std::fs::remove_file(config_dir.join("species.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
