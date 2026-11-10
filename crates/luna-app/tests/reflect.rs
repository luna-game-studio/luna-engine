use luna_app::reflect;
use luna_ecs::{Component, Entity, Registry, component};
use serde_json::json;

component! {
    pub struct Sample { pub pos: [f32; 2], pub hp: i16, pub alive: bool, pub target: Entity, pub big: u64 }
}

fn bytes_of<T: Component>(v: &T) -> Vec<u8> {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }.to_vec()
}

#[test]
fn reads_component_bytes_as_a_json_object_of_fields() {
    let mut registry = Registry::new();
    let target = registry.spawn_empty();
    let v = Sample {
        pos: [1.5, -2.0],
        hp: -7,
        alive: true,
        target,
        big: u64::MAX,
    };
    let got = reflect::read(&registry, &Sample::descriptor(), &bytes_of(&v)).unwrap();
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
    let mut registry = Registry::new();
    let desc = Sample::descriptor();
    let mut bytes = vec![0u8; desc.size as usize];
    reflect::write(
        &mut registry,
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
    assert_eq!(
        reflect::read(&registry, &desc, &bytes).unwrap()["target"],
        json!(0)
    );
}

#[test]
fn write_rejects_values_that_do_not_fit_the_descriptor() {
    let mut registry = Registry::new();
    let desc = Sample::descriptor();
    let bytes = vec![0u8; desc.size as usize];
    let mut rejects = |v: serde_json::Value| {
        reflect::write(&mut registry, &desc, &v, &mut bytes.clone())
            .unwrap_err()
            .0
    };
    assert!(rejects(json!({ "nope": 1 })).contains("nope"));
    assert!(rejects(json!({ "hp": 40000 })).contains("hp"));
    assert!(rejects(json!({ "hp": 1.5 })).contains("hp"));
    assert!(rejects(json!({ "alive": 1 })).contains("alive"));
    assert!(rejects(json!({ "pos": [1.0] })).contains("pos"));
    assert!(rejects(json!({ "pos": 1.0 })).contains("pos"));
    assert!(rejects(json!([1, 2])).contains("object"));
    let mut registry = Registry::new();
    assert!(reflect::write(&mut registry, &desc, &json!({}), &mut bytes.clone()).is_ok());
}

#[test]
fn a_described_component_parses_back_to_the_same_descriptor() {
    let desc = Sample::descriptor();
    assert_eq!(
        reflect::parse_descriptor(&reflect::describe(&desc)).unwrap(),
        desc
    );
}

component! {
    pub struct Tuned { pub gain: f32, pub on: bool }
    flags: OUTPUT | ROLLBACK
}

impl Default for Tuned {
    fn default() -> Self {
        Tuned {
            gain: 0.5,
            on: true,
        }
    }
}

#[test]
fn a_descriptor_describes_its_default_as_field_values_and_its_flags_by_name() {
    let v = reflect::describe(&Tuned::descriptor());
    assert_eq!(v["default"], json!({ "gain": 0.5, "on": true }));
    assert_eq!(v["flags"], json!(["output", "rollback"]));
    assert_eq!(reflect::parse_descriptor(&v).unwrap(), Tuned::descriptor());
}

#[test]
fn a_parsed_default_fills_missing_fields_with_zeros() {
    let v = json!({ "name": "x::Gain", "size": 8, "align": 4,
        "fields": [{ "name": "a", "offset": 0, "kind": "f32" }, { "name": "b", "offset": 4, "kind": "u32" }],
        "default": { "b": 3 } });
    let d = reflect::parse_descriptor(&v).unwrap();
    assert_eq!(d.default, [0f32.to_ne_bytes(), 3u32.to_ne_bytes()].concat());
}

#[test]
fn a_descriptor_with_an_unknown_flag_is_rejected() {
    let v = json!({ "name": "x::X", "size": 4, "align": 4, "flags": ["sticky"] });
    assert!(
        reflect::parse_descriptor(&v)
            .unwrap_err()
            .0
            .contains("sticky")
    );
}

#[test]
fn a_descriptor_with_an_unknown_field_kind_is_rejected() {
    let v = json!({ "name": "x::X", "size": 4, "align": 4, "fields": [{ "name": "a", "offset": 0, "kind": "u128" }] });
    assert!(reflect::parse_descriptor(&v).is_err());
}

component! {
    pub struct Hinted {
        #[unit(m/s)] pub speed: f32,
        #[values(static = 0, kinematic = 1, dynamic = 2)] pub motion: u32,
        #[flags(contacts = 1, no_triggers = 2)] pub events: u32,
        #[color(linear)] pub tint: [f32; 3],
        #[color(srgb)] pub paint: [f32; 4],
        #[symbol] pub name: u32,
    }
}

#[test]
fn a_descriptor_describes_its_field_hints_and_parses_them_back() {
    let v = reflect::describe(&Hinted::descriptor());
    let fields = v["fields"].as_array().unwrap();
    let hints: Vec<_> = fields.iter().map(|f| f["hint"].clone()).collect();
    assert_eq!(
        hints,
        [
            json!({ "unit": "m/s" }),
            json!({ "values": { "static": 0, "kinematic": 1, "dynamic": 2 } }),
            json!({ "flags": { "contacts": 1, "no_triggers": 2 } }),
            json!({ "color": "linear" }),
            json!({ "color": "srgb" }),
            json!({ "symbol": true }),
        ]
    );
    assert_eq!(reflect::parse_descriptor(&v).unwrap(), Hinted::descriptor());
    assert!(
        reflect::describe(&Small::descriptor())["fields"][0]
            .get("hint")
            .is_none()
    );
}

#[test]
fn a_descriptor_with_an_unknown_hint_is_rejected_naming_it() {
    for (hint, named) in [
        (json!({ "unit": "furlong" }), "furlong"),
        (json!({ "colour": "linear" }), "colour"),
        (json!({ "color": "cmyk" }), "cmyk"),
        (json!({ "values": { "a": -1 } }), "values"),
    ] {
        let v = json!({ "name": "x::X", "size": 4, "align": 4,
            "fields": [{ "name": "a", "offset": 0, "kind": "u32", "hint": hint }] });
        let e = reflect::parse_descriptor(&v).unwrap_err().0;
        assert!(e.contains(named), "{e}");
    }
}

#[test]
fn reflection_shows_symbol_fields_as_strings_and_takes_them_back() {
    let mut registry = Registry::new();
    let desc = Hinted::descriptor();
    let mut bytes = desc.default_bytes();
    let name = |w: &Registry, b: &[u8]| reflect::read(w, &desc, b).unwrap()["name"].clone();
    reflect::write(
        &mut registry,
        &desc,
        &json!({ "name": "crate_2" }),
        &mut bytes,
    )
    .unwrap();
    let crate_2 = registry.symbol("crate_2").unwrap().0;
    assert_eq!(bytes[40..44], crate_2.to_ne_bytes());
    assert_eq!(name(&registry, &bytes), json!("crate_2"));

    let lid = registry.intern("lid").0;
    reflect::write(&mut registry, &desc, &json!({ "name": lid }), &mut bytes).unwrap();
    assert_eq!(
        name(&registry, &bytes),
        json!("lid"),
        "numbers are still taken"
    );
    reflect::write(&mut registry, &desc, &json!({ "name": 9999 }), &mut bytes).unwrap();
    assert_eq!(
        name(&registry, &bytes),
        json!(9999),
        "an unknown symbol reads as its number"
    );
}

#[test]
fn enum_fields_read_as_names_and_accept_numbers() {
    let mut registry = Registry::new();
    let desc = Hinted::descriptor();
    let mut bytes = desc.default_bytes();
    let mut motion = |v: serde_json::Value| {
        reflect::write(&mut registry, &desc, &json!({ "motion": v }), &mut bytes)?;
        Ok::<_, reflect::ReflectError>(
            reflect::read(&registry, &desc, &bytes).unwrap()["motion"].clone(),
        )
    };
    assert_eq!(motion(json!("kinematic")).unwrap(), json!("kinematic"));
    assert_eq!(motion(json!(2)).unwrap(), json!("dynamic"));
    assert_eq!(
        motion(json!(7)).unwrap(),
        json!(7),
        "a number without a name reads as itself"
    );
    let e = motion(json!("flying")).unwrap_err().0;
    assert!(
        e.contains("flying") && e.contains("static, kinematic, dynamic"),
        "{e}"
    );
}
