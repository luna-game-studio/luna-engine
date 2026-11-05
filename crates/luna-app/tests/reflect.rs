use luna_app::reflect;
use luna_ecs::{Component, Entity, World, component};
use serde_json::json;

component! {
    pub struct Sample { pub pos: [f32; 2], pub hp: i16, pub alive: bool, pub target: Entity, pub big: u64 }
}

fn bytes_of<T: Component>(v: &T) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }.to_vec()
}

#[test]
fn reads_component_bytes_as_a_json_object_of_fields() {
    let mut world = World::new();
    let target = world.spawn_empty();
    let v = Sample {
        pos: [1.5, -2.0],
        hp: -7,
        alive: true,
        target,
        big: u64::MAX,
    };
    let got = reflect::read(&Sample::descriptor(), &bytes_of(&v)).unwrap();
    assert_eq!(
        got,
        json!({ "pos": [1.5, -2.0], "hp": -7, "alive": true, "target": target.to_bits(), "big": u64::MAX })
    );
}

component! {
    pub struct Small { pub a: u8, pub b: f32 }
}

#[test]
fn describes_a_component_descriptor_as_json() {
    assert_eq!(
        reflect::describe(&Small::descriptor()),
        json!({
            "name": "luna-app::Small", "size": 8, "align": 4,
            "fields": [
                { "name": "a", "offset": 0, "kind": "u8", "count": 1 },
                { "name": "b", "offset": 4, "kind": "f32", "count": 1 },
            ]
        })
    );
}

#[test]
fn writes_only_the_given_fields_into_component_bytes() {
    let desc = Sample::descriptor();
    let mut bytes = vec![0u8; desc.size as usize];
    reflect::write(
        &desc,
        &json!({ "pos": [3.0, 4.5], "alive": true, "big": 42 }),
        &mut bytes,
    )
    .unwrap();
    let v: Sample = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const Sample) };
    assert_eq!(v.pos, [3.0, 4.5]);
    assert_eq!(v.hp, 0);
    assert!(v.alive);
    assert_eq!(v.big, 42);
    assert_eq!(reflect::read(&desc, &bytes).unwrap()["target"], json!(0));
}

#[test]
fn write_rejects_values_that_do_not_fit_the_descriptor() {
    let desc = Sample::descriptor();
    let bytes = vec![0u8; desc.size as usize];
    let rejects =
        |v: serde_json::Value| reflect::write(&desc, &v, &mut bytes.clone()).unwrap_err().0;
    assert!(rejects(json!({ "nope": 1 })).contains("nope"));
    assert!(rejects(json!({ "hp": 40000 })).contains("hp"));
    assert!(rejects(json!({ "hp": 1.5 })).contains("hp"));
    assert!(rejects(json!({ "alive": 1 })).contains("alive"));
    assert!(rejects(json!({ "pos": [1.0] })).contains("pos"));
    assert!(rejects(json!({ "pos": 1.0 })).contains("pos"));
    assert!(rejects(json!([1, 2])).contains("object"));
    assert!(reflect::write(&desc, &json!({}), &mut bytes.clone()).is_ok());
}

#[test]
fn a_described_component_parses_back_to_the_same_descriptor() {
    let desc = Sample::descriptor();
    assert_eq!(
        reflect::parse_descriptor(&reflect::describe(&desc)).unwrap(),
        desc
    );
}

#[test]
fn a_descriptor_with_an_unknown_field_kind_is_rejected() {
    let v = json!({ "name": "x::X", "size": 4, "align": 4, "fields": [{ "name": "a", "offset": 0, "kind": "u128" }] });
    assert!(reflect::parse_descriptor(&v).is_err());
}
