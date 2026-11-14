//! Environment probes' captures: which probe holds which slot of the probe array, and which face
//! of which probe the next frame draws. One face a frame over all probes, so a capture costs one
//! small view a frame however many probes there are.

use glam::Vec3;
use luna_ecs::Entity;

use crate::Probe;

/// How many probes hold a capture at once: the probe array has six layers for each.
pub(crate) const PROBE_SLOTS: usize = 8;

/// A slot of the probe array and the probe holding it.
#[derive(Clone, Copy)]
struct Slot {
    probe: Entity,
    /// Whether all six faces of a capture are in, prefiltered.
    captured: bool,
    /// Where the last capture started from; none before the first.
    from: Option<Vec3>,
}

/// The face a frame draws: of the probe holding `slot`, captured from `centre`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Face {
    pub probe: Entity,
    pub slot: usize,
    /// 0 to 5: +X, -X, +Y, -Y, +Z, -Z.
    pub face: u32,
    pub centre: Vec3,
}

#[derive(Default)]
pub(crate) struct Captures {
    slots: [Option<Slot>; PROBE_SLOTS],
    /// The capture under way: its slot and the face it draws next.
    current: Option<(usize, u32)>,
    /// The slot whose capture finished last, which the next search starts after, so probes that
    /// capture over and over take turns.
    last: usize,
}

impl Captures {
    /// Frees the slots of probes that are gone, gives free slots to the probes without one, in
    /// the order given, and says which face this frame draws, if any. `probes` are each probe's
    /// entity, centre and `update`.
    pub fn plan(&mut self, probes: &[(Entity, Vec3, u32)]) -> Option<Face> {
        for slot in &mut self.slots {
            if slot.is_some_and(|s| !probes.iter().any(|p| p.0 == s.probe)) {
                *slot = None;
            }
        }
        if self.current.is_some_and(|(i, _)| self.slots[i].is_none()) {
            self.current = None;
        }
        for &(probe, ..) in probes {
            if self.slot_of(probe).is_some() {
                continue;
            }
            let Some(free) = self.slots.iter_mut().find(|s| s.is_none()) else {
                break;
            };
            *free = Some(Slot {
                probe,
                captured: false,
                from: None,
            });
        }
        if self.current.is_none() {
            let due = |s: &Slot| {
                let (_, centre, update) = *probes.iter().find(|p| p.0 == s.probe).unwrap();
                match update {
                    Probe::ONCE => s.from.is_none(),
                    Probe::EVERY_FRAME => true,
                    _ => s.from != Some(centre),
                }
            };
            let next = (1..=PROBE_SLOTS)
                .map(|k| (self.last + k) % PROBE_SLOTS)
                .find(|&i| self.slots[i].as_ref().is_some_and(due))?;
            let slot = self.slots[next].as_mut().unwrap();
            slot.from = probes.iter().find(|p| p.0 == slot.probe).map(|p| p.1);
            self.current = Some((next, 0));
        }
        let (slot, face) = self.current?;
        let s = self.slots[slot].unwrap();
        Some(Face {
            probe: s.probe,
            slot,
            face,
            centre: s.from.unwrap(),
        })
    }

    /// After a frame drew `face`: the capture goes on to the next face, and after the sixth the
    /// slot holds it.
    pub fn drawn(&mut self, face: Face) {
        if face.face + 1 < 6 {
            self.current = Some((face.slot, face.face + 1));
            return;
        }
        self.current = None;
        self.last = face.slot;
        if let Some(s) = &mut self.slots[face.slot] {
            s.captured = true;
        }
    }

    fn slot_of(&self, probe: Entity) -> Option<usize> {
        (self.slots.iter()).position(|s| s.is_some_and(|s| s.probe == probe))
    }

    /// The first of `probe`'s six layers in the probe array, once it holds a capture.
    pub fn layer(&self, probe: Entity) -> Option<u32> {
        let slot = self.slot_of(probe)?;
        self.slots[slot]
            .is_some_and(|s| s.captured)
            .then_some(6 * slot as u32)
    }

    /// Whether `probe` holds a slot.
    pub fn holds(&self, probe: Entity) -> bool {
        self.slot_of(probe).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(i: u32) -> Entity {
        Entity::from_bits(u64::from(i) + (1 << 32)).unwrap()
    }

    /// Runs frames until no face is drawn, at most `limit`; returns the faces drawn.
    fn run(c: &mut Captures, probes: &[(Entity, Vec3, u32)], limit: usize) -> Vec<Face> {
        let mut faces = vec![];
        for _ in 0..limit {
            let Some(face) = c.plan(probes) else { break };
            c.drawn(face);
            faces.push(face);
        }
        faces
    }

    #[test]
    fn a_new_probe_is_drawn_one_face_a_frame_and_holds_its_capture_after_the_sixth() {
        let mut c = Captures::default();
        let probes = [(entity(1), Vec3::ONE, Probe::WHEN_MOVED)];
        for face in 0..6 {
            assert_eq!(c.layer(entity(1)), None, "no capture before the sixth face");
            let f = c.plan(&probes).unwrap();
            assert_eq!((f.face, f.centre), (face, Vec3::ONE));
            c.drawn(f);
        }
        assert_eq!(c.layer(entity(1)), Some(0));
        assert_eq!(c.plan(&probes), None, "a still probe is not drawn again");
    }

    #[test]
    fn each_update_policy_captures_again_when_it_says() {
        for (update, after_moving, still) in [
            (Probe::ONCE, 0, 0),
            (Probe::WHEN_MOVED, 6, 0),
            (Probe::EVERY_FRAME, 12, 12),
        ] {
            let mut c = Captures::default();
            let at = |x: f32| [(entity(1), Vec3::new(x, 0.0, 0.0), update)];
            assert_eq!(
                run(&mut c, &at(0.0), 6).len(),
                6,
                "{update}: the first capture"
            );
            assert_eq!(
                run(&mut c, &at(0.0), 12).len(),
                still,
                "{update}: standing still"
            );
            let moved = run(&mut c, &at(1.0), 12);
            assert_eq!(moved.len(), after_moving, "{update}: after moving");
            assert!(
                moved.iter().all(|f| f.centre.x == 1.0),
                "{update}: from where it is"
            );
        }
    }

    #[test]
    fn probes_past_the_slots_wait_for_one_and_probes_that_capture_every_frame_take_turns() {
        let mut c = Captures::default();
        let mut probes: Vec<_> = (0..PROBE_SLOTS as u32 + 1)
            .map(|i| (entity(i), Vec3::ZERO, Probe::EVERY_FRAME))
            .collect();
        let faces = run(&mut c, &probes, 6 * PROBE_SLOTS);
        let drawn = |e| faces.iter().filter(|f| f.probe == e).count();
        assert!(
            (0..PROBE_SLOTS as u32).all(|i| drawn(entity(i)) == 6),
            "each in turn"
        );
        assert!(!c.holds(entity(PROBE_SLOTS as u32)), "the last has no slot");
        assert_eq!(drawn(entity(PROBE_SLOTS as u32)), 0);
        // One goes, and the one waiting takes its slot and is captured.
        probes.remove(3);
        let faces = run(&mut c, &probes, 6 * PROBE_SLOTS);
        assert!(c.holds(entity(PROBE_SLOTS as u32)));
        assert!(faces.iter().any(|f| f.probe == entity(PROBE_SLOTS as u32)));
        assert_eq!(c.layer(entity(PROBE_SLOTS as u32)), Some(18));
    }
}
