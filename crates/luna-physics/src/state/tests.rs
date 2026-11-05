use super::*;
use crate::math::Vec3A;

#[test]
fn a_validating_read_reports_the_first_mismatch_and_keeps_the_recorded_value() {
    let mut rec = StateRecorder::new();
    let out: &mut dyn StreamOut = &mut rec;
    out.write(&1.0f32);
    out.write(&Vec3A::new(1.0, 2.0, 3.0));
    out.write(&7u32);

    rec.set_validating(true);
    let inp: &mut dyn StreamIn = &mut rec;
    let mut a = 1.0f32;
    let mut v = Vec3A::new(1.0, 2.5, 3.0);
    let mut c = 8u32;
    inp.read(&mut a);
    inp.read(&mut v);
    inp.read(&mut c);
    assert!(inp.is_eof() && !inp.is_failed());
    assert_eq!(v, Vec3A::new(1.0, 2.0, 3.0));
    assert_eq!(c, 7);
    let m = rec.first_mismatch().expect("mismatch");
    assert_eq!(m.offset, 8);
    assert_eq!(m.current, 2.5f32.to_le_bytes());
    assert_eq!(m.recorded, 2.0f32.to_le_bytes());

    rec.rewind();
    assert!(rec.first_mismatch().is_none());
}

#[test]
fn state_flags_combine() {
    let s = StateRecorderState::BODIES | StateRecorderState::CONTACTS;
    assert!(s.contains(StateRecorderState::BODIES));
    assert!(!s.contains(StateRecorderState::GLOBAL));
    assert_eq!(
        !s,
        StateRecorderState::GLOBAL | StateRecorderState::CONSTRAINTS
    );
    assert_eq!(
        s & StateRecorderState::CONTACTS,
        StateRecorderState::CONTACTS
    );
    assert_eq!(StateRecorderState::ALL ^ s, !s);
}
