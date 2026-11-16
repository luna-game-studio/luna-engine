//! `layout!`: a `#[repr(C)]` struct of scalars with its component name and the descriptor a
//! hot module registers it by.

luna_abi::layout! {
    /// Two numbers of a test.
    pub struct Pair = "t.layout::Pair" { wide: f64, narrow: f32, small: u32 }
}

#[test]
fn a_layout_is_a_repr_c_struct_with_its_name_and_descriptor() {
    let p = Pair {
        wide: 1.5,
        narrow: 2.0,
        small: 3,
    };
    assert_eq!(Pair::NAME, "t.layout::Pair");
    assert_eq!(size_of::<Pair>(), 16);
    let d: serde_json::Value = serde_json::from_str(&Pair::descriptor()).unwrap();
    let want = serde_json::json!({
        "name": "t.layout::Pair", "size": 16, "align": 8, "flags": [],
        "fields": [
            { "name": "wide", "offset": 0, "kind": "f64", "count": 1 },
            { "name": "narrow", "offset": 8, "kind": "f32", "count": 1 },
            { "name": "small", "offset": 12, "kind": "u32", "count": 1 },
        ],
    });
    assert_eq!(d, want);
    assert_eq!(p, Pair { ..p });
}
