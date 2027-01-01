//! K9 Vehicle riding / seats / attach / teleport-to-vehicle (§12.5 S2 equivalent extraction from `pet.rs`).
//! Child module of `pet`: method bodies are carried over verbatim.

use super::*;

impl Pet {
    #[allow(dead_code)]
    pub(crate) fn ped_in_this_vehicle(&mut self, host: &mut dyn Host, p: Ped, v: Vehicle) -> bool {
        if !p.valid() || !v.valid() {
            return false;
        }
        host.is_ped_in_vehicle(p, v, false) || host.in_any_vehicle(p)
    }

    #[allow(dead_code)]
    pub(crate) fn find_free_seat(&mut self, host: &mut dyn Host, veh: Vehicle) -> i32 {
        for seat in 0..6 {
            let free = host.seat_free(veh, seat);
            logf!("veh seat_free seat={} -> {}", seat, free as i32);
            if free {
                return seat;
            }
        }
        -1
    }

    pub(crate) fn restore_pet_visibility(&mut self, host: &mut dyn Host) {
        if !self.alive(host) {
            return;
        }
        let ped = self.st.ped;
        host.set_entity_visible(ped, true);
        host.reset_entity_alpha(ped);
        host.set_collision(ped, true, true);
        host.freeze_position(ped, false);
        host.set_leg_ik(ped, 2);
        host.set_can_ragdoll(ped, true);
        if host.is_attached(ped) {
            host.detach_entity(ped, true, true);
        }
        // Upstream never clears the permanent `SET_ENTITY_NO_COLLISION_ENTITY(ped, veh, false)`
        // from the hitch, leaving the pet a ghost to that car once it is out. This build has
        // ENTITY::_REMOVE_ALL_NO_COLLISION_ENTITIES for that list.
        host.remove_all_no_collision_entities(ped);
    }
}

impl Pet {
    // -----------------------------------------------------------------------
    // Sitting
    // -----------------------------------------------------------------------

    pub(crate) fn sit_next_pose(&mut self, host: &mut dyn Host) -> bool {
        let breed = self.breed();
        loop {
            self.sit_pose += 1;
            if self.sit_pose >= K_SIT_POSES.len() as i32 {
                break;
            }
            let pose = K_SIT_POSES[self.sit_pose as usize];
            if pose.species != breed.species || (pose.small && breed.size != PetSize::Small) {
                continue;
            }
            let name = host.joaat(pose.name);
            if self.st.veh_hitch && host.does_exist(self.st.veh) {
                self.drop_ride_spot(host);
                self.ride_spot = host.create_scenario_point_on(self.st.veh, name, self.ride_point, 0.0);
                if !self.ride_spot.valid() || !host.scenario_point_exists(self.ride_spot) {
                    logf!("ride: no point for {} fault={}", pose.name, host.native_last_fault());
                    self.ride_spot = Entity::default();
                    continue;
                }
                let spc = host.scenario_point_coords(self.ride_spot);
                let is = host.offset_from_world(self.st.veh, spc);
                logf!(
                    "ride: point at ({:.2},{:.2},{:.2}), wanted ({:.2},{:.2},{:.2})",
                    is.x,
                    is.y,
                    is.z,
                    self.ride_point.x,
                    self.ride_point.y,
                    self.ride_point.z
                );
                if dist3(is, self.ride_point) > 0.5 {
                    logf!("ride: that is not in the vehicle, no sitting");
                    self.drop_ride_spot(host);
                    continue;
                }
                let ped = self.st.ped;
                host.use_scenario_point(ped, self.ride_spot);
            } else {
                let ped = self.st.ped;
                host.start_scenario(ped, name);
            }
            logf!("sit: trying {} fault={}", pose.name, host.native_last_fault());
            self.sit_at = self.script_ms;
            self.sit_checked = false;
            return true;
        }
        self.sit_pose = -1;
        false
    }

    pub(crate) fn sit_down(&mut self, host: &mut dyn Host) {
        self.sit_pose = -1;
        if !self.sit_next_pose(host) {
            let ped = self.st.ped;
            host.task_stand(ped, 600000);
        }
    }

    pub(crate) fn tick_sit(&mut self, host: &mut dyn Host) {
        if self.sit_pose < 0 {
            return;
        }
        if !self.alive(host) || (self.st.mode != Mode::Staying && !self.st.veh_hitch) {
            self.sit_pose = -1;
            return;
        }
        if self.sit_checked || self.script_ms - self.sit_at < K_SIT_CHECK_MS {
            return;
        }
        self.sit_checked = true;
        let pose = K_SIT_POSES[self.sit_pose as usize];
        let ph = host.joaat(pose.name);
        let ok = host.using_scenario(self.st.ped, ph);
        logf!("sit: {} {}", pose.name, if ok { "works" } else { "did not take" });
        if ok && self.st.veh_hitch {
            self.ride_check = 2;
            self.ride_check_at = self.script_ms + 1500;
            self.ride_told = false;
            self.ride_good = 0;
        }
        if !ok && !self.sit_next_pose(host) {
            let ped = self.st.ped;
            host.clear_tasks(ped, false);
            host.task_stand(ped, 600000);
        }
    }

    // -----------------------------------------------------------------------
    // Riding
    // -----------------------------------------------------------------------

    pub(crate) fn lowest_paw(&mut self, host: &mut dyn Host) -> Option<f32> {
        let mut any = false;
        let mut z = 0.0f32;
        for name in K_PAWS {
            let nh = host.joaat(name);
            let b = host.entity_bone_index_by_name(self.st.ped, nh);
            if b < 0 {
                continue;
            }
            let w = host.world_pos_of_bone(self.st.ped, b);
            let h = host.offset_from_world(self.st.veh, w).z;
            z = if any { z.min(h) } else { h };
            any = true;
        }
        if any {
            Some(z)
        } else {
            None
        }
    }

    pub(crate) fn drop_ride_spot(&mut self, host: &mut dyn Host) {
        if self.ride_spot.valid() {
            if self.alive(host) {
                let ped = self.st.ped;
                host.clear_tasks(ped, true);
            }
            if host.scenario_point_exists(self.ride_spot) {
                host.delete_scenario_point(self.ride_spot);
            }
        }
        self.ride_spot = Entity::default();
        self.ride_loose = 0;
        self.ride_free = false;
    }

    pub(crate) fn attach_riding(&mut self, host: &mut dyn Host) {
        host.attach_to_entity(
            self.st.ped,
            self.st.veh,
            self.ride_bone,
            self.ride_at,
            Vector3::make(0.0, 0.0, 0.0),
            true,
            false,
            true,
        );
    }

    pub(crate) fn ride_loose(&mut self, host: &mut dyn Host) -> bool {
        if self.sit_pose < 0 || !self.ride_spot.valid() || !host.does_exist(self.st.veh) {
            return false;
        }
        if self.ride_free {
            return true;
        }
        self.ride_loose += 1;
        if self.ride_loose <= 3 {
            self.attach_riding(host);
            logf!(
                "ride: the pose let go of the vehicle, attached again ({}) -> {}",
                self.ride_loose,
                host.is_attached(self.st.ped) as i32
            );
            return true;
        }
        logf!("ride: the pose holds it alone");
        self.ride_free = true;
        let ped = self.st.ped;
        host.freeze_position(ped, false);
        if self.sit_checked {
            self.ride_check = 2;
            self.ride_check_at = self.script_ms + 300;
        }
        true
    }

    pub(crate) fn no_sit_here(&mut self, host: &mut dyn Host) -> bool {
        let m = host.get_entity_model(self.st.veh);
        self.no_sit_models.contains(&m)
    }

    pub(crate) fn ride_sit(&mut self, host: &mut dyn Host) {
        let known_bad = self.no_sit_here(host);
        if !known_bad && self.ride_misses < 3 && self.ride_total < 8 {
            self.sit_down(host);
            return;
        }
        logf!(
            "ride: the pose does not hold here, standing instead{}",
            if known_bad { " (this vehicle)" } else { "" }
        );
        let ped = self.st.ped;
        host.task_stand(ped, 600000);
    }

    pub(crate) fn tick_ride(&mut self, host: &mut dyn Host) {
        if self.ride_check == 0 || self.script_ms < self.ride_check_at {
            return;
        }
        if matches!(self.st.seat_kind, SeatKind::Bed | SeatKind::Deck) {
            self.ride_check = 0;
            return;
        }
        if !self.alive(host) || !self.st.veh_hitch || !host.does_exist(self.st.veh) {
            self.ride_check = 0;
            return;
        }
        let paw = self.lowest_paw(host);
        if self.ride_check == 1 {
            self.ride_floor = match paw {
                Some(p) => p,
                None => self.ride_at.z - 0.43,
            };
            self.ride_floor_known = paw.is_some();
            let pc = host.coords(self.st.ped);
            self.ride_start = host.offset_from_world(self.st.veh, pc);
            self.ride_point = Vector3::make(self.ride_start.x, self.ride_start.y, self.ride_floor);
            self.ride_check = 0;
            logf!(
                "ride: attached at z={:.2}, floor at z={:.2}{}",
                self.ride_at.z,
                self.ride_floor,
                if self.ride_floor_known { "" } else { " (guessed)" }
            );
            self.ride_sit(host);
            return;
        }
        self.ride_check_at = self.script_ms + 1000;
        if !self.ride_floor_known {
            return;
        }
        let paw = paw.unwrap_or(0.0);
        let off = paw - self.ride_floor;
        let pc = host.coords(self.st.ped);
        let is = host.offset_from_world(self.st.veh, pc);
        let aside = ((is.x - self.ride_start.x).powi(2) + (is.y - self.ride_start.y).powi(2)).sqrt();
        let sits = self.sit_pose >= 0 && host.is_task_active(self.st.ped, K_TASK_POSING);
        if sits && off.abs() < 0.12 && aside < 0.4 {
            if self.ride_misses != 0 || !self.ride_told {
                logf!(
                    "ride: sits, paws {:.2} m off the floor, {:.2} m aside, attached={}",
                    off,
                    aside,
                    host.is_attached(self.st.ped) as i32
                );
            }
            self.ride_told = true;
            self.ride_sat_well = true;
            self.ride_misses = 0;
            self.ride_good += 1;
            if self.ride_good >= 10 {
                self.ride_total = 0;
            }
            return;
        }
        self.ride_good = 0;
        self.ride_misses += 1;
        self.ride_total += 1;
        logf!(
            "ride: sits={}, paws {:.2} m off the floor, {:.2} m aside ({}, {} in this ride)",
            sits as i32,
            off,
            aside,
            self.ride_misses,
            self.ride_total
        );
        if sits && off > 0.5 && !self.ride_sat_well && !self.no_sit_here(host) {
            let m = host.get_entity_model(self.st.veh);
            self.no_sit_models.push(m);
            logf!("ride: the vehicle pushes it up, it stands in this one");
        }
        let ped = self.st.ped;
        host.clear_tasks(ped, true);
        self.drop_ride_spot(host);
        host.freeze_position(ped, true);
        self.attach_riding(host);
        self.sit_pose = -1;
        self.ride_check = 0;
        if sits && off.abs() < 0.6 && aside < 0.4 {
            self.ride_point.z -= off;
        }
        self.ride_sit(host);
    }

    // -----------------------------------------------------------------------
    // Vehicles
    // -----------------------------------------------------------------------

    pub(crate) fn bone_local(&mut self, host: &mut dyn Host, veh: Vehicle, bone: i32) -> Vector3 {
        let world = host.world_pos_of_bone(veh, bone);
        host.offset_from_world(veh, world)
    }

    pub(crate) fn probe_vehicle_bones(&mut self, host: &mut dyn Host, veh: Vehicle) -> BoneProbe {
        let is_boat = host.is_boat(veh);
        let h_pr = host.joaat("seat_pside_r");
        let h_dr = host.joaat("seat_dside_r");
        let h_pf = host.joaat("seat_pside_f");
        let h_df = host.joaat("seat_dside_f");
        let h_lr = host.joaat("wheel_lr");
        let h_rr = host.joaat("wheel_rr");
        let b_pr = host.entity_bone_index_by_name(veh, h_pr);
        let b_dr = host.entity_bone_index_by_name(veh, h_dr);
        let b_pf = host.entity_bone_index_by_name(veh, h_pf);
        let b_df = host.entity_bone_index_by_name(veh, h_df);
        let b_lr = host.entity_bone_index_by_name(veh, h_lr);
        let b_rr = host.entity_bone_index_by_name(veh, h_rr);
        let has_rear_seat = b_pr >= 0 || b_dr >= 0;
        let has_front_seat = b_pf >= 0 || b_df >= 0;
        let has_rear_wheels = b_lr >= 0 && b_rr >= 0;
        let mut seat_to_rear_axle = None;
        if has_rear_wheels {
            let l = self.bone_local(host, veh, b_lr);
            let r = self.bone_local(host, veh, b_rr);
            let axle_y = (l.y + r.y) * 0.5;
            let seat_bone = if b_pr >= 0 {
                b_pr
            } else if b_dr >= 0 {
                b_dr
            } else if b_pf >= 0 {
                b_pf
            } else {
                b_df
            };
            if seat_bone >= 0 {
                let seat_y = self.bone_local(host, veh, seat_bone).y;
                let d = (seat_y - axle_y).abs();
                if d.is_finite() {
                    seat_to_rear_axle = Some(d);
                }
            }
        }
        BoneProbe {
            is_boat,
            has_front_seat,
            has_rear_seat,
            has_rear_wheels,
            seat_to_rear_axle,
        }
    }

    pub(crate) fn resolve_vehicle_class(&mut self, host: &mut dyn Host, veh: Vehicle) -> (VehicleClass, bool) {
        let model = host.get_entity_model(veh);
        if let Some(m) = model_lookup(model) {
            return (m.class, m.open_bed);
        }
        let probe = self.probe_vehicle_bones(host, veh);
        let (mut class, mut open_bed) = classify_from_probe(&probe);
        if let Some(hc) = host.vehicle_class(veh) {
            match hc {
                VehicleClass::Pickup | VehicleClass::Truck | VehicleClass::Van => {
                    class = hc;
                    open_bed = true;
                }
                VehicleClass::Boat | VehicleClass::Helicopter | VehicleClass::Plane => {
                    class = hc;
                    open_bed = false;
                }
                VehicleClass::Suv => {
                    if !matches!(
                        class,
                        VehicleClass::Pickup | VehicleClass::Truck | VehicleClass::Van
                    ) {
                        class = VehicleClass::Suv;
                        open_bed = false;
                    }
                }
                VehicleClass::Sedan | VehicleClass::Motorcycle | VehicleClass::Other => {
                    // The host's bone-only guess has no bed concept, so a bed-capable probe
                    // reading wins; otherwise the host class stands.
                    if class == VehicleClass::Other {
                        class = hc;
                        open_bed = false;
                    }
                }
            }
        }
        (class, open_bed)
    }

    /// Where a pet that leaves a ride is set down: `dist` metres behind a player on foot
    /// (upstream `leave_vehicle` uses 1.8), or `dist` metres out from the vehicle's left flank
    /// when the player is still inside it, so the pet never lands in the cabin.
    pub(crate) fn beside_pos(&mut self, host: &mut dyn Host, veh: Vehicle, dist: f32) -> Option<(Vector3, f32)> {
        let player = host.player_ped();
        if player.valid() && !host.in_any_vehicle(player) {
            let pos = host.offset_from(player, Vector3::make(0.0, -dist, 0.0));
            return Some((pos, host.heading(player)));
        }
        if veh.valid() && host.does_exist(veh) {
            let pos = host.offset_from(veh, Vector3::make(-dist, 0.0, 0.0));
            return Some((pos, host.heading(veh)));
        }
        if player.valid() {
            let pos = host.offset_from(player, Vector3::make(0.0, -dist, 0.0));
            return Some((pos, host.heading(player)));
        }
        None
    }

    pub(crate) fn place_pet_beside(&mut self, host: &mut dyn Host, veh: Vehicle, dist: f32) {
        if !self.alive(host) {
            return;
        }
        let Some((mut pos, heading)) = self.beside_pos(host, veh, dist) else {
            return;
        };
        if let Some(gz) = host.get_ground_z(Vector3::make(pos.x, pos.y, pos.z + 3.0)) {
            pos.z = gz + 0.1;
        }
        let ped = self.st.ped;
        host.set_coords(ped, pos, false);
        host.set_heading(ped, heading);
    }

    pub(crate) fn wait_outside_vehicle(&mut self, host: &mut dyn Host, veh: Vehicle, why: &str) {
        if self.veh_waiting {
            return;
        }
        logf!("veh: wait outside ({})", why);
        if self.allow_escort_hide && self.escort_hide_pet(host, veh) {
            return;
        }
        self.veh_waiting = true;
        self.st.follow_state = FollowState::WaitingNoSeat;
        self.st.mode = Mode::Waiting;
        self.st.status = tr(self.lang(), "status_vehicle_wait").to_string();
        self.st.veh = veh;
        self.st.veh_hitch = false;
        self.st.in_vehicle = false;
        self.st.last_veh_try = host.now_ms();
        let nm = self.display_name();
        let text = fmt_args(tr(self.lang(), "vehicle_wait_fmt"), &[&nm]);
        self.toast(host, &text);
        if self.alive(host) {
            let ped = self.st.ped;
            // A pet that is still sitting in a seat (the exit task timed out) would stand in the
            // cabin with collision on; upstream leave_vehicle warps it out beside the player in
            // that case, so do the same before it waits.
            if host.in_any_vehicle(ped) {
                host.clear_tasks(ped, true);
                self.restore_pet_visibility(host);
                self.place_pet_beside(host, veh, self.cfg.veh_exit_offset);
            }
            host.clear_tasks(ped, false);
            host.task_stand(ped, -1);
        }
    }

    pub(crate) fn reset_vehicle_state(&mut self) {
        self.st.in_vehicle = false;
        self.st.veh_hitch = false;
        self.st.veh_escort = false;
        self.st.veh_attempts = 0;
        self.st.veh = Vehicle::default();
        self.st.veh_seat = -1;
        self.st.seat_kind = SeatKind::Auto;
        self.veh_real_seat_done = false;
        self.veh_attempted = Vehicle::default();
        self.veh_leave_stage = 0;
        self.veh_leaving = Vehicle::default();
        self.veh_waiting = false;
        self.veh_class_at = 0;
    }

    pub(crate) fn hitch_to_vehicle(&mut self, host: &mut dyn Host, veh: Vehicle) -> bool {
        let seat = self.st.seat_kind;
        let small = self.breed().size == PetSize::Small;
        let overrides = SeatOffsets {
            x: finite_or_zero(self.cfg.veh_seat_offset_x),
            y: finite_or_zero(self.cfg.veh_seat_offset_y),
            z: finite_or_zero(self.cfg.veh_seat_offset_z),
        };
        let mut ox = if small { 0.22f32 } else { 0.30f32 };
        let mut oy = 0.05f32;
        let mut oz = if small { 0.42f32 } else { 0.55f32 };
        let bone: i32;
        let mut bone_name: &'static str = "root";

        let h_chassis = host.joaat("chassis");
        let h_body = host.joaat("bodyshell");
        let mut chassis_bone = host.entity_bone_index_by_name(veh, h_chassis);
        if chassis_bone < 0 {
            chassis_bone = host.entity_bone_index_by_name(veh, h_body);
        }
        if chassis_bone < 0 {
            chassis_bone = 0;
        }

        match seat {
            SeatKind::Bed => {
                let h_lr = host.joaat("wheel_lr");
                let h_rr = host.joaat("wheel_rr");
                let b_lr = host.entity_bone_index_by_name(veh, h_lr);
                let b_rr = host.entity_bone_index_by_name(veh, h_rr);
                let wheel_l = if b_lr >= 0 {
                    let w = host.world_pos_of_bone(veh, b_lr);
                    let l = host.offset_from_world(veh, w);
                    Some([l.x, l.y, l.z])
                } else {
                    None
                };
                let wheel_r = if b_rr >= 0 {
                    let w = host.world_pos_of_bone(veh, b_rr);
                    let l = host.offset_from_world(veh, w);
                    Some([l.x, l.y, l.z])
                } else {
                    None
                };
                let cw = host.world_pos_of_bone(veh, chassis_bone);
                let cl = host.offset_from_world(veh, cw);
                let anchors = WheelAnchors {
                    wheel_l,
                    wheel_r,
                    chassis: [cl.x, cl.y, cl.z],
                };
                let shape = BedShape::default();
                let anchor = bed_anchor(&anchors, &shape, self.breed().size, &overrides);
                ox = anchor.offset[0];
                oy = anchor.offset[1];
                oz = anchor.offset[2];
                bone = chassis_bone;
                bone_name = "bed";
                logf!(
                    "veh hitch: bed anchor=({:.2},{:.2},{:.2}) rot=({:.1},{:.1},{:.1}) clamped={} chassis={}",
                    ox,
                    oy,
                    oz,
                    anchor.rotation[0],
                    anchor.rotation[1],
                    anchor.rotation[2],
                    anchor.clamped_z as i32,
                    bone
                );
            }
            SeatKind::Deck => {
                let h_lr = host.joaat("wheel_lr");
                let b_lr = host.entity_bone_index_by_name(veh, h_lr);
                let mut w = Vector3::make(0.0, -1.4, 0.0);
                if b_lr >= 0 {
                    let wp = host.world_pos_of_bone(veh, b_lr);
                    w = host.offset_from_world(veh, wp);
                }
                ox = overrides.x;
                oy = w.y + overrides.y;
                oz = w.z + 0.95 + overrides.z;
                bone = chassis_bone;
                bone_name = "deck";
                logf!("veh hitch: deck offset=({:.2},{:.2},{:.2})", ox, oy, oz);
            }
            _ => {
                let place = match seat {
                    SeatKind::Back => 1,
                    _ => 0,
                };
                let tries: [&'static str; 5] = [
                    if place == 1 { "seat_pside_r" } else { "seat_pside_f" },
                    if place == 1 { "seat_dside_r" } else { "seat_dside_f" },
                    "seat_pside_f",
                    "chassis",
                    "bodyshell",
                ];
                let mut seat_bone: i32 = -1;
                let mut seat_name: Option<&'static str> = None;
                let mut seat_hash: u32 = 0;
                let mut cab_chassis = chassis_bone;
                for &t in tries.iter() {
                    let hash = host.joaat(t);
                    let b = host.entity_bone_index_by_name(veh, hash);
                    if b < 0 {
                        continue;
                    }
                    if seat_name.is_none() && t.starts_with('s') {
                        seat_bone = b;
                        seat_name = Some(t);
                        seat_hash = hash;
                    }
                    if t.starts_with('c') || t.starts_with('b') {
                        cab_chassis = b;
                    }
                }
                if seat_bone >= 0 {
                    let world = host.world_pos_of_bone(veh, seat_bone);
                    let local = host.offset_from_world(veh, world);
                    let inward = if small { 0.18f32 } else { 0.28f32 };
                    let lift = if small { 0.12f32 } else { 0.22f32 };
                    let mut pulled_x = local.x * 0.15;
                    if local.x > 0.05 {
                        pulled_x = 0.08f32.max(local.x - inward);
                    } else if local.x < -0.05 {
                        pulled_x = (-0.08f32).min(local.x + inward);
                    }
                    ox = pulled_x;
                    oy = local.y + if small { 0.02 } else { 0.05 };
                    oz = local.z + lift;
                    bone = cab_chassis;
                    bone_name = seat_name.unwrap_or("root");
                    logf!(
                        "veh hitch: seat bone={} hash=0x{:08X} index={} local=({:.2},{:.2},{:.2})",
                        bone_name,
                        seat_hash,
                        seat_bone,
                        local.x,
                        local.y,
                        local.z
                    );
                } else {
                    bone = cab_chassis;
                    logf!("veh hitch: seat bone missing — fallback cabin offset");
                }
                if overrides.x != 0.0 {
                    ox = overrides.x;
                }
                if overrides.y != 0.0 {
                    oy = overrides.y;
                }
                if overrides.z != 0.0 {
                    oz = overrides.z;
                }
            }
        }

        let ped = self.st.ped;
        logf!(
            "veh hitch: ATTACH seat={} bone={} attach_index={} offset=({:.3},{:.3},{:.3})",
            seat.key(),
            bone_name,
            bone,
            ox,
            oy,
            oz
        );
        host.clear_tasks(ped, true);
        self.drop_ride_spot(host);
        host.set_blocking(ped, true);
        host.set_can_ragdoll(ped, false);
        host.set_collision(ped, false, true);
        // Upstream keeps this pair for the whole ride; the exit paths clear it again with
        // `_REMOVE_ALL_NO_COLLISION_ENTITIES`, so the pet is not a ghost to this car afterwards.
        host.set_no_collision_entity(ped, veh, false);
        host.attach_to_entity(
            ped,
            veh,
            bone,
            Vector3::make(ox, oy, oz),
            Vector3::make(0.0, 0.0, 0.0),
            true,
            false,
            true,
        );
        host.freeze_position(ped, true);
        let cargo = matches!(seat, SeatKind::Bed | SeatKind::Deck);
        host.set_leg_ik(ped, if cargo { 2 } else { 0 });
        self.ride_at = Vector3::make(ox, oy, oz);
        self.ride_bone = bone;
        self.sit_pose = -1;
        if cargo {
            self.ride_check = 0;
        } else {
            self.ride_check = 1;
            self.ride_check_at = self.script_ms + 500;
        }
        if !host.is_attached(ped) {
            self.restore_pet_visibility(host);
            return false;
        }
        self.st.veh_hitch = true;
        self.st.veh_escort = false;
        self.st.in_vehicle = false;
        self.st.mode = Mode::Vehicle;
        self.st.veh = veh;
        self.st.veh_seat = match seat {
            SeatKind::Front => 0,
            SeatKind::Back => 1,
            SeatKind::Bed => 2,
            _ => -1,
        };
        self.st.seat_kind = seat;
        self.veh_class_at = host.now_ms() + CLASS_RECHECK_MS as u64;
        self.veh_waiting = false;
        self.st.follow_state = FollowState::Idle;
        self.st.status = tr(self.lang(), "status_vehicle").to_string();
        self.status_toast(host);
        true
    }

    /// Legacy escort-hide path: disabled by default, kept only for diagnostic opt-in.
    pub(crate) fn escort_hide_pet(&mut self, host: &mut dyn Host, veh: Vehicle) -> bool {
        if !self.allow_escort_hide {
            logf!("veh escort: hidden escort disabled — pet stays visible");
            return false;
        }
        logf!("veh escort: hide pet until player exits (seat/warp/hitch failed)");
        let ped = self.st.ped;
        host.clear_tasks(ped, true);
        host.set_entity_visible(ped, false);
        host.set_collision(ped, false, true);
        host.freeze_position(ped, true);
        host.set_blocking(ped, true);
        self.st.veh_escort = true;
        self.st.veh_hitch = false;
        self.st.in_vehicle = false;
        self.st.mode = Mode::Vehicle;
        self.st.veh = veh;
        self.st.status = tr(self.lang(), "status_vehicle").to_string();
        true
    }

    pub(crate) fn seat_is_free(&mut self, host: &mut dyn Host, veh: Vehicle, kind: SeatKind) -> bool {
        let index = match kind {
            SeatKind::Front => Some(K_SEAT_INDEX_FRONT),
            SeatKind::Back => Some(K_SEAT_INDEX_BACK),
            _ => None,
        };
        match index {
            Some(i) => {
                let free = host.seat_free(veh, i);
                logf!("veh: seat {} free={}", i, free as i32);
                free
            }
            None => true,
        }
    }

    pub(crate) fn free_seat_candidates(
        &mut self,
        host: &mut dyn Host,
        veh: Vehicle,
        cands: &[SeatKind],
    ) -> Vec<SeatKind> {
        cands
            .iter()
            .copied()
            .filter(|k| self.seat_is_free(host, veh, *k))
            .collect()
    }

    pub(crate) fn try_enter_vehicle(&mut self, host: &mut dyn Host, veh: Vehicle) {
        if !self.alive(host) || !veh.valid() {
            logf!(
                "veh enter abort: alive={} veh.valid={}",
                self.alive(host) as i32,
                veh.valid() as i32
            );
            return;
        }
        if self.st.carried {
            self.drop_carry(host, "enter vehicle");
        }
        if self.st.veh_hitch || self.st.veh_escort || self.st.in_vehicle {
            return;
        }
        let now = host.now_ms();
        self.st.last_veh_try = now;
        let (class, open_bed) = self.resolve_vehicle_class(host, veh);
        self.st.veh_class = class;
        self.st.veh_open_bed = open_bed;
        self.st.veh = veh;
        self.veh_waiting = false;
        let caps = crate::state::active_capabilities();
        let mut cap_logs = Vec::new();
        let can_bed = class.has_bed() && open_bed && self.cfg.allow_truck_bed
            && crate::vehicle::ride_zone(class, SeatKind::Bed).is_some_and(|zone| {
                clearance::check_ride(&caps, crate::breeds::species_key(self.species()), zone, &mut cap_logs)
            });
        clearance::emit_logs(&cap_logs);
        let auto = self.cfg.vehicle_seat_auto && self.settings.seat_auto;
        let cands = seat_candidates(class, auto, self.settings.seat, open_bed, can_bed);
        if cands.is_empty() {
            self.wait_outside_vehicle(host, veh, "no seat candidates");
            return;
        }
        if class.has_bed() && open_bed && self.cfg.allow_truck_bed && !can_bed {
            let nm = self.display_name();
            let text = fmt_args(tr(self.lang(), "bed_too_narrow_fmt"), &[&nm]);
            self.toast(host, &text);
            logf!("veh enter: bed refused for size/species — fallback cabin");
        }
        let free = self.free_seat_candidates(host, veh, &cands);
        if free.is_empty() {
            self.wait_outside_vehicle(host, veh, "seats taken");
            return;
        }
        let chosen = if self.st.seat_kind != SeatKind::Auto && free.contains(&self.st.seat_kind) {
            self.st.seat_kind
        } else {
            default_seat(&free).unwrap_or(SeatKind::None)
        };
        self.st.seat_kind = chosen;
        logf!(
            "veh enter: class={} open_bed={} auto={} chosen={} cands={:?} free={:?}",
            class.key(),
            open_bed as i32,
            auto as i32,
            chosen.key(),
            cands,
            free
        );
        match chosen {
            SeatKind::Front | SeatKind::Back => {
                let seat_index = if chosen == SeatKind::Front {
                    K_SEAT_INDEX_FRONT
                } else {
                    K_SEAT_INDEX_BACK
                };
                if !self.veh_real_seat_done || !same_entity(self.veh_attempted, veh) {
                    self.veh_attempted = veh;
                    self.veh_real_seat_done = false;
                    self.veh_enter_at = now;
                    let ped = self.st.ped;
                    host.task_enter_veh(ped, veh, seat_index, K_REAL_SEAT_WAIT_MS as i32);
                    self.st.mode = Mode::EnteringVehicle;
                    self.st.in_vehicle = false;
                    self.st.status = tr(self.lang(), "status_entering_vehicle").to_string();
                    return;
                }
                if !self.hitch_to_vehicle(host, veh) {
                    self.wait_outside_vehicle(host, veh, "hitch failed");
                }
            }
            SeatKind::Bed | SeatKind::Deck => {
                if !self.hitch_to_vehicle(host, veh) {
                    self.wait_outside_vehicle(host, veh, "hitch failed");
                }
            }
            _ => self.wait_outside_vehicle(host, veh, "no seat"),
        }
    }

    pub(crate) fn leave_vehicle(&mut self, host: &mut dyn Host) {
        self.ride_misses = 0;
        self.ride_total = 0;
        self.ride_sat_well = false;
        self.sit_pose = -1;
        self.drop_ride_spot(host);
        let had_escort = self.st.veh_escort;
        if !self.alive(host) && !had_escort && !self.st.veh_hitch {
            self.reset_vehicle_state();
            return;
        }
        let ped = self.st.ped;
        let mut veh = self.st.veh;
        if !veh.valid() {
            veh = host.vehicle_using(ped);
        }
        let alive = self.alive(host);
        let still_in = alive && host.in_any_vehicle(ped);
        logf!(
            "veh leave: hitch={} escort={} in_vehicle={} vin={} seat={}",
            self.st.veh_hitch as i32,
            had_escort as i32,
            self.st.in_vehicle as i32,
            still_in as i32,
            self.st.seat_kind.key()
        );
        if self.st.veh_hitch || had_escort {
            // Upstream leave_vehicle: clear the pose at once, restore visibility/collision and
            // stand the pet on the ground behind the player (heading the player's way). Detaching
            // it in place left it inside the cabin, where the follow task had to path it out
            // through the car body or it stayed behind.
            if self.alive(host) {
                host.clear_tasks(ped, true);
                self.restore_pet_visibility(host);
                host.set_blocking(ped, true);
                self.place_pet_beside(host, veh, self.cfg.veh_exit_offset);
            } else if host.is_attached(ped) {
                host.detach_entity(ped, false, true);
            }
            self.reset_vehicle_state();
            self.apply_follow(host);
            return;
        }
        if !still_in {
            // Not actually seated: nothing to wait for, go straight back to following.
            self.reset_vehicle_state();
            self.apply_follow(host);
            return;
        }
        if veh.valid() {
            host.task_leave_veh(ped, veh, 0);
        } else {
            host.task_leave_any(ped);
        }
        self.reset_vehicle_state();
        self.st.mode = Mode::Vehicle;
        self.st.veh = veh;
        self.veh_leaving = veh;
        self.veh_leave_at = host.now_ms();
        self.veh_leave_stage = 1;
    }

    /// Polls a real-seat exit. Stage 1 waits for `TASK_LEAVE_VEHICLE`; stage 2 falls back to
    /// `task_leave_any` once; stage 3 gives up and shows the pet waiting outside. Returns true
    /// while the leave sequence owns the pet so `tick_vehicle` stays out of the way.
    pub(crate) fn tick_vehicle_leave(&mut self, host: &mut dyn Host) -> bool {
        let stage = self.veh_leave_stage;
        if stage <= 0 {
            return false;
        }
        let ped = self.st.ped;
        let alive = self.alive(host);
        if !alive {
            self.veh_leave_stage = 0;
            self.veh_leaving = Vehicle::default();
            self.reset_vehicle_state();
            return true;
        }
        if !host.in_any_vehicle(ped) {
            logf!("veh leave: done (stage {})", stage);
            self.veh_leave_stage = 0;
            self.veh_leaving = Vehicle::default();
            self.reset_vehicle_state();
            self.apply_follow(host);
            return true;
        }
        let now = host.now_ms();
        match stage {
            1 => {
                if now.saturating_sub(self.veh_leave_at) >= K_VEH_LEAVE_WAIT_MS {
                    logf!("veh leave: seat did not release — task_leave_any fallback");
                    host.task_leave_any(ped);
                    self.veh_leave_stage = 2;
                    self.veh_leave_at = now;
                }
            }
            2 => {
                if now.saturating_sub(self.veh_leave_at) >= K_VEH_LEAVE_RETRY_MS {
                    logf!("veh leave: still inside after fallback — waiting outside");
                    let veh = if self.veh_leaving.valid() {
                        self.veh_leaving
                    } else {
                        self.st.veh
                    };
                    self.veh_leave_stage = 3;
                    self.veh_waiting = false;
                    self.st.in_vehicle = false;
                    self.st.veh_escort = false;
                    self.wait_outside_vehicle(host, veh, "leave timed out");
                }
            }
            _ => {
                let player = host.player_ped();
                let pin = player.valid() && host.in_any_vehicle(player);
                let pveh = if pin {
                    host.vehicle_using(player)
                } else {
                    Vehicle::default()
                };
                if pin && pveh.valid() && same_entity(pveh, self.veh_leaving) {
                    logf!("veh leave: still inside while player aboard — resuming ride");
                    let veh = self.veh_leaving;
                    self.veh_leave_stage = 0;
                    self.veh_leaving = Vehicle::default();
                    self.veh_waiting = false;
                    self.st.in_vehicle = true;
                    self.st.mode = Mode::Vehicle;
                    self.st.veh = veh;
                    self.st.follow_state = FollowState::Idle;
                    self.st.status = tr(self.lang(), "status_vehicle").to_string();
                } else if pin {
                    // Player moved to another vehicle; drop the abandoned exit so the normal
                    // vehicle-change logic can run again.
                    self.veh_leave_stage = 0;
                    self.veh_leaving = Vehicle::default();
                    self.veh_waiting = false;
                }
            }
        }
        true
    }

    /// The attach dropped while the player is still aboard. Upstream `pet.cpp` tick_vehicle
    /// counts the miss and re-hitches at once; only a failed hitch takes the pet out of the
    /// ride. A pose that holds the pet without the attach is `ride_loose`'s job.
    pub(crate) fn handle_attach_lost(&mut self, host: &mut dyn Host, veh: Vehicle) {
        let ped = self.st.ped;
        let mut v = veh;
        if !v.valid() {
            v = self.st.veh;
        }
        self.ride_misses = self.ride_misses.saturating_add(1);
        self.ride_total = self.ride_total.saturating_add(1);
        logf!(
            "veh hitch: lost attach — re-hitch ({}, {} in this ride)",
            self.ride_misses,
            self.ride_total
        );
        if host.is_attached(ped) {
            host.detach_entity(ped, false, true);
        }
        host.freeze_position(ped, false);
        host.set_can_ragdoll(ped, true);
        host.remove_all_no_collision_entities(ped);
        if self.alive(host) && v.valid() && host.does_exist(v) && self.hitch_to_vehicle(host, v) {
            return;
        }
        self.abandon_ride(host, v, "attach lost");
    }

    /// Ends a hitch with no ride left to keep: restore the pet, set it down beside the player or
    /// vehicle and let it wait outside. Standing inside the cabin with collision back on was the
    /// clipping the 0.8.34 log showed after "attach lost" (163.02).
    pub(crate) fn abandon_ride(&mut self, host: &mut dyn Host, veh: Vehicle, why: &str) {
        let ped = self.st.ped;
        if self.alive(host) {
            host.clear_tasks(ped, true);
            self.restore_pet_visibility(host);
            host.set_blocking(ped, true);
            self.place_pet_beside(host, veh, self.cfg.veh_exit_offset);
        }
        self.reset_vehicle_state();
        self.st.veh_hitch = false;
        self.st.in_vehicle = false;
        self.st.veh_escort = false;
        self.st.last_veh_try = host.now_ms();
        self.wait_outside_vehicle(host, veh, why);
    }

    /// Periodic vehicle check while hitched. Upstream only tests `IS_ENTITY_ATTACHED` (handled
    /// in `tick_vehicle` through `ride_loose`) and never inspects the pet's root position. The
    /// old drift check compared `world_pos_of_bone(ped, 0)` with the attach offset, but bone 0
    /// is the skeleton root, not the entity origin, so as soon as `sit_pose` dropped to -1 (pose
    /// gave up, pet standing) it reported drift every 500 ms (0.8.34 log 162.01, 162.52, 163.02:
    /// expected (0.35,0.60,0.56) vs actual (0.35,-0.40,0.48)), re-hitched a healthy pet twice and
    /// then "waited outside" with the pet still in the cabin. Only the class recheck remains.
    pub(crate) fn validate_attach(&mut self, host: &mut dyn Host, now: u64) {
        if now < self.veh_class_at {
            return;
        }
        self.veh_class_at = now + CLASS_RECHECK_MS as u64;
        let veh = self.st.veh;
        if !veh.valid() || !host.does_exist(veh) {
            self.abandon_ride(host, veh, "vehicle gone");
            return;
        }
        let (class, _open) = self.resolve_vehicle_class(host, veh);
        if class != self.st.veh_class {
            logf!("veh: class changed {} -> {}", self.st.veh_class.key(), class.key());
            self.st.veh_class = class;
            self.abandon_ride(host, veh, "class changed");
        }
    }

    pub(crate) fn tick_vehicle(&mut self, host: &mut dyn Host) {
        if self.veh_leave_stage > 0 && self.tick_vehicle_leave(host) {
            return;
        }
        if !self.alive(host) {
            return;
        }
        if matches!(
            self.st.mode,
            Mode::Staying
                | Mode::Attacking
                | Mode::Roaming
                | Mode::Carried
                | Mode::Downed
                | Mode::Dead
                | Mode::Lost
        ) {
            return;
        }
        if !self.settings.vehicle_passenger {
            if self.st.veh_hitch
                || self.st.veh_escort
                || self.st.in_vehicle
                || self.st.mode == Mode::Vehicle
                || self.st.mode == Mode::EnteringVehicle
            {
                logf!("veh: passenger disabled — leaving");
                self.leave_vehicle(host);
            }
            return;
        }
        let player = host.player_ped();
        if !player.valid() {
            return;
        }
        if self.species() == Species::Alligator {
            if self.st.veh_hitch
                || self.st.veh_escort
                || self.st.in_vehicle
                || self.st.mode == Mode::Vehicle
                || self.st.mode == Mode::EnteringVehicle
            {
                self.leave_vehicle(host);
            }
            return;
        }

        let pin = host.in_any_vehicle(player);
        let vin = host.in_any_vehicle(self.st.ped);
        let mut pveh = Vehicle::default();
        if pin {
            pveh = host.vehicle_using(player);
        }
        let now = host.now_ms();

        if pin
            && (self.st.veh_hitch
                || self.st.in_vehicle
                || self.st.mode == Mode::Vehicle
                || self.st.mode == Mode::EnteringVehicle)
            && pveh.valid()
            && self.st.veh.valid()
            && !same_entity(pveh, self.st.veh)
        {
            logf!("veh: player changed vehicles - pet comes along");
            self.leave_vehicle(host);
            return;
        }

        if (self.st.veh_hitch || self.st.veh_escort) && self.st.veh.valid() {
            if host.is_boat(self.st.veh) && !pin {
                let on = host.is_on_vehicle(player)
                    && dist3(host.coords(player), host.coords(self.st.veh)) < 30.0;
                if self.veh_boat_told != on as i32 {
                    logf!(
                        "veh: boat, player {}",
                        if on { "still on deck - pet stays aboard" } else { "not on deck" }
                    );
                }
                self.veh_boat_told = on as i32;
                if on {
                    self.aboard_at = self.script_ms;
                    if !host.is_attached(self.st.ped) {
                        self.ride_loose(host);
                    }
                }
                if on || self.script_ms - self.aboard_at < 2500 {
                    return;
                }
                self.leave_vehicle(host);
                return;
            }
            if pin {
                self.aboard_at = self.script_ms;
                self.st.mode = Mode::Vehicle;
                if self.st.veh_hitch {
                    if !host.is_attached(self.st.ped) && !self.ride_loose(host) {
                        let v = if pveh.valid() { pveh } else { self.st.veh };
                        self.handle_attach_lost(host, v);
                        return;
                    }
                    self.validate_attach(host, now);
                }
                return;
            }
        }

        if self.st.mode == Mode::EnteringVehicle {
            let veh = if pveh.valid() { pveh } else { self.st.veh };
            if !pin {
                logf!("veh enter cancelled — player left vehicle");
                self.reset_vehicle_state();
                self.apply_follow(host);
                return;
            }
            if host.is_ped_in_vehicle(self.st.ped, veh, false) || vin {
                logf!("veh enter success (real seat) seat={}", self.st.seat_kind.key());
                self.st.in_vehicle = true;
                self.st.veh_attempts = 0;
                self.st.mode = Mode::Vehicle;
                self.st.veh = veh;
                self.veh_real_seat_done = true;
                self.veh_attempted = veh;
                self.st.status = tr(self.lang(), "status_vehicle").to_string();
                return;
            }
            if now - self.veh_enter_at >= K_REAL_SEAT_WAIT_MS {
                logf!("veh enter: real seat timed out — visible hitch");
                self.veh_real_seat_done = true;
                if !self.hitch_to_vehicle(host, veh) {
                    self.wait_outside_vehicle(host, veh, "hitch failed");
                }
            }
            return;
        }

        if pin && self.st.in_vehicle && !vin && !self.st.veh_hitch && !self.st.veh_escort {
            // The real seat was lost (pet bounced out while the player is still aboard): fall back
            // to the visible hitch on the same vehicle instead of idling as "in vehicle".
            logf!("veh: real seat lost — falling back to visible hitch");
            self.st.in_vehicle = false;
            self.st.veh_attempts = 0;
        }

        if pin && !vin && !self.st.veh_hitch && !self.st.veh_escort {
            if !pveh.valid() {
                logf!("veh: player in vehicle but GET_VEHICLE_PED_IS_USING invalid");
                return;
            }
            if self.veh_waiting && same_entity(self.st.veh, pveh) {
                self.st.status = tr(self.lang(), "status_vehicle_wait").to_string();
                self.st.mode = Mode::Waiting;
                self.st.follow_state = FollowState::WaitingNoSeat;
                return;
            }
            logf!(
                "veh: player IN vehicle a={:016X} b={:016X} — seating pet",
                pveh.a,
                pveh.b
            );
            self.try_enter_vehicle(host, pveh);
            return;
        }

        if !pin
            && (vin
                || self.st.in_vehicle
                || self.st.veh_hitch
                || self.st.veh_escort
                || self.st.mode == Mode::Vehicle
                || self.st.mode == Mode::EnteringVehicle)
        {
            logf!(
                "veh: player OUT — pet leaving (vin={} in_vehicle={} hitch={} escort={})",
                vin as i32,
                self.st.in_vehicle as i32,
                self.st.veh_hitch as i32,
                self.st.veh_escort as i32
            );
            self.leave_vehicle(host);
            return;
        }

        if !pin
            && self.veh_waiting
            && self.st.mode == Mode::Waiting
            && self.st.follow_state == FollowState::WaitingNoSeat
        {
            self.reset_vehicle_state();
            self.apply_follow(host);
            return;
        }

        if pin && vin {
            self.st.mode = Mode::Vehicle;
            self.st.in_vehicle = true;
            self.st.veh_attempts = 0;
            let ped = self.st.ped;
            host.set_blocking(ped, true);
        }
    }

}
