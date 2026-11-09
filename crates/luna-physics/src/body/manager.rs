use std::sync::Arc;

use crate::body::{Body, BodyId, MotionProperties};
use crate::math::Vec3A;

/// Told when bodies wake up or fall asleep. Called from the thread that changes the active body
/// list (the step runs these changes serially).
pub trait BodyActivationListener: Send + Sync {
    fn on_body_activated(&self, id: BodyId, user_data: u64);
    fn on_body_deactivated(&self, id: BodyId, user_data: u64);
}

impl std::fmt::Debug for dyn BodyActivationListener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BodyActivationListener")
    }
}

/// Owns the bodies, hands out ids and keeps the active body list.
///
/// Slots live in one `Vec` reserved to `max_bodies` up front. Freed slots go on a LIFO free list
/// and keep their generation, which is bumped every time the slot gets a new body.
#[derive(Debug)]
pub struct BodyManager {
    bodies: Vec<Option<Body>>,
    generations: Vec<u32>,
    free: Vec<u32>,
    max_bodies: u32,
    num_bodies: u32,
    active: Vec<BodyId>,
    /// Awake soft bodies; their active index is their position in this list.
    active_soft: Vec<BodyId>,
    /// Ids the next bodies given an id by `add_body` take, the last one first.
    planned: Vec<BodyId>,
    pub(crate) activation_listener: Option<Arc<dyn BodyActivationListener>>,
}

impl BodyManager {
    pub fn new(max_bodies: u32) -> Self {
        assert!(max_bodies < 1 << 30, "body indices must fit in 30 bits");
        Self {
            bodies: Vec::with_capacity(max_bodies as usize),
            generations: Vec::with_capacity(max_bodies as usize),
            free: Vec::new(),
            max_bodies,
            num_bodies: 0,
            active: Vec::with_capacity(max_bodies as usize),
            active_soft: Vec::new(),
            planned: Vec::new(),
            activation_listener: None,
        }
    }

    pub fn max_bodies(&self) -> u32 {
        self.max_bodies
    }

    /// Number of bodies that have an id.
    pub fn num_bodies(&self) -> u32 {
        self.num_bodies
    }

    /// The body with this id, `None` when it was destroyed (or the slot was reused).
    pub fn get(&self, id: BodyId) -> Option<&Body> {
        self.bodies
            .get(id.index() as usize)?
            .as_ref()
            .filter(|b| b.id == id)
    }

    pub fn get_mut(&mut self, id: BodyId) -> Option<&mut Body> {
        self.bodies
            .get_mut(id.index() as usize)?
            .as_mut()
            .filter(|b| b.id == id)
    }

    /// The body in slot `index`, whatever its generation.
    pub fn get_by_index(&self, index: u32) -> Option<&Body> {
        self.bodies.get(index as usize)?.as_ref()
    }

    /// All bodies that have an id.
    pub fn iter(&self) -> impl Iterator<Item = &Body> {
        self.bodies.iter().flatten()
    }

    /// Two different bodies by slot index, both mutable.
    pub(crate) fn pair_by_index_mut(&mut self, a: u32, b: u32) -> (&mut Body, &mut Body) {
        assert_ne!(a, b, "a body cannot touch itself");
        let (a, b) = (a as usize, b as usize);
        let (lo, hi) = (a.min(b), a.max(b));
        let (left, right) = self.bodies.split_at_mut(hi);
        let (lo_body, hi_body) = (
            left[lo].as_mut().expect("body exists"),
            right[0].as_mut().expect("body exists"),
        );
        if a < b {
            (lo_body, hi_body)
        } else {
            (hi_body, lo_body)
        }
    }

    /// Gives `body` the next id; hands the body back when it already has one or all slots are taken.
    #[allow(clippy::result_large_err)] // the body is handed back on failure
    pub fn add_body(&mut self, mut body: Body) -> Result<BodyId, Body> {
        if body.id.is_valid() {
            return Err(body);
        }
        if let Some(id) = self.planned.pop() {
            match self.add_body_with_id(body, id) {
                Ok(id) => return Ok(id),
                Err(b) => body = b,
            }
        }
        let index = match self.free.pop() {
            Some(i) => i,
            None if self.bodies.len() < self.max_bodies as usize => {
                self.bodies.push(None);
                self.generations.push(0);
                self.bodies.len() as u32 - 1
            }
            None => return Err(body),
        };
        let generation = &mut self.generations[index as usize];
        *generation = generation.wrapping_add(1).max(1);
        body.id = BodyId::new(index, *generation);
        let id = body.id;
        self.bodies[index as usize] = Some(body);
        self.num_bodies += 1;
        Ok(id)
    }

    /// Makes the next bodies `add_body` gives an id take `ids`, in order (replacing ids planned
    /// before); a planned id whose slot is taken or out of range is skipped for the next free
    /// one. Code that creates bodies inside (characters, ragdolls) gets chosen ids this way.
    pub fn plan_ids(&mut self, ids: &[BodyId]) {
        self.planned = ids.iter().rev().copied().collect();
    }

    /// Gives `body` exactly `id`; fails when the slot is taken or beyond `max_bodies`. Later
    /// ids for this slot continue from `id`'s generation.
    #[allow(clippy::result_large_err)] // the body is handed back on failure
    pub fn add_body_with_id(&mut self, mut body: Body, id: BodyId) -> Result<BodyId, Body> {
        let index = id.index() as usize;
        if body.id.is_valid() || !id.is_valid() || index >= self.max_bodies as usize {
            return Err(body);
        }
        if index < self.bodies.len() {
            if self.bodies[index].is_some() {
                return Err(body);
            }
            self.free.retain(|&i| i as usize != index);
        } else {
            while self.bodies.len() < index {
                self.free.push(self.bodies.len() as u32);
                self.bodies.push(None);
                self.generations.push(0);
            }
            self.bodies.push(None);
            self.generations.push(0);
        }
        self.generations[index] = id.generation();
        body.id = id;
        self.bodies[index] = Some(body);
        self.num_bodies += 1;
        Ok(id)
    }

    /// Takes the body out and clears its id. It must not be active or in the broadphase.
    pub fn remove_body(&mut self, id: BodyId) -> Option<Body> {
        let body = self.get(id)?;
        assert!(
            !body.is_active() && !body.is_in_broad_phase(),
            "remove the body from the broadphase first"
        );
        let mut body = self.bodies[id.index() as usize].take()?;
        self.free.push(id.index());
        self.num_bodies -= 1;
        body.id = BodyId::INVALID;
        Some(body)
    }

    /// Kinematic and dynamic rigid bodies that are awake (order changes as bodies
    /// (de)activate).
    pub fn active_bodies(&self) -> &[BodyId] {
        &self.active
    }

    /// Soft bodies that are awake (order changes as bodies (de)activate).
    pub fn active_soft_bodies(&self) -> &[BodyId] {
        &self.active_soft
    }

    /// Wakes the bodies and restarts their sleep timers (also of bodies already awake); static,
    /// unknown and not-added bodies are skipped.
    pub fn activate_bodies(&mut self, ids: &[BodyId]) {
        for &id in ids {
            let Some(body) = self
                .bodies
                .get_mut(id.index() as usize)
                .and_then(|b| b.as_mut())
            else {
                continue;
            };
            if body.id != id || body.is_static() || !body.is_in_broad_phase() {
                continue;
            }
            body.reset_sleep_timer();
            let user_data = body.user_data();
            let active = if body.is_soft_body() {
                &mut self.active_soft
            } else {
                &mut self.active
            };
            let mp = body
                .motion_properties_mut()
                .expect("movable bodies have motion properties");
            if mp.index_in_active_bodies == MotionProperties::INACTIVE {
                mp.index_in_active_bodies = active.len() as u32;
                active.push(id);
                if let Some(l) = &self.activation_listener {
                    l.on_body_activated(id, user_data);
                }
            }
        }
    }

    /// Puts the bodies to sleep, which also zeroes their velocities.
    pub fn deactivate_bodies(&mut self, ids: &[BodyId]) {
        for &id in ids {
            let Some(body) = self.get_mut(id) else {
                continue;
            };
            let user_data = body.user_data();
            let soft = body.is_soft_body();
            let Some(mp) = body.motion_properties_mut() else {
                continue;
            };
            let index = mp.index_in_active_bodies;
            if index == MotionProperties::INACTIVE {
                continue;
            }
            mp.index_in_active_bodies = MotionProperties::INACTIVE;
            mp.island_index = MotionProperties::INACTIVE;
            mp.linear_velocity = Vec3A::ZERO;
            mp.angular_velocity = Vec3A::ZERO;
            let active = if soft {
                &mut self.active_soft
            } else {
                &mut self.active
            };
            active.swap_remove(index as usize);
            if let Some(&moved) = active.get(index as usize) {
                let mp = self
                    .get_mut(moved)
                    .and_then(|b| b.motion_properties_mut())
                    .expect("active bodies have motion properties");
                mp.index_in_active_bodies = index;
            }
            if let Some(l) = &self.activation_listener {
                l.on_body_deactivated(id, user_data);
            }
        }
    }

    /// Adds a body to or removes it from the active list without touching its velocities or
    /// sleep timer and without telling the activation listener (restoring a saved state).
    pub(crate) fn set_active_state(&mut self, id: BodyId, active: bool) {
        let Some(body) = self.get(id) else {
            return;
        };
        if body.is_active() == active || body.is_static() || !body.is_in_broad_phase() {
            return;
        }
        let soft = body.is_soft_body();
        let active_list = if soft {
            &mut self.active_soft
        } else {
            &mut self.active
        };
        if active {
            let index = active_list.len() as u32;
            active_list.push(id);
            let mp = self.get_mut(id).and_then(|b| b.motion_properties_mut());
            mp.expect("movable bodies have motion properties")
                .index_in_active_bodies = index;
            return;
        }
        let mp = self
            .get_mut(id)
            .and_then(|b| b.motion_properties_mut())
            .expect("movable bodies have motion properties");
        let index = mp.index_in_active_bodies;
        mp.index_in_active_bodies = MotionProperties::INACTIVE;
        mp.island_index = MotionProperties::INACTIVE;
        let active_list = if soft {
            &mut self.active_soft
        } else {
            &mut self.active
        };
        active_list.swap_remove(index as usize);
        if let Some(&moved) = active_list.get(index as usize) {
            self.get_mut(moved)
                .and_then(|b| b.motion_properties_mut())
                .expect("active bodies have motion properties")
                .index_in_active_bodies = index;
        }
    }

    /// The body slots and the active list at once, for the step's parallel phases.
    pub(crate) fn slots_and_active(&mut self) -> (&mut [Option<Body>], &[BodyId]) {
        (&mut self.bodies, &self.active)
    }

    pub(crate) fn slots_mut(&mut self) -> &mut [Option<Body>] {
        &mut self.bodies
    }
}
