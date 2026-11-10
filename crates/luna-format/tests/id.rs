//! Asset ids: 50 bits written as 10 lower-case Crockford base 32 characters.

use std::cell::Cell;

use luna_format::AssetId;

#[test]
fn ids_print_as_ten_crockford_characters_and_parse_back() {
    let max = (1u64 << 50) - 1;
    for (bits, text) in [
        (0, "0000000000"),
        (1, "0000000001"),
        (31, "000000000z"),
        (32, "0000000010"),
        (max, "zzzzzzzzzz"),
    ] {
        let id = AssetId::from_bits(bits).unwrap();
        assert_eq!(id.to_string(), text);
        assert_eq!(AssetId::parse(text), Ok(id));
        assert_eq!(id.bits(), bits);
    }
    assert_eq!(
        AssetId::parse("7n6g68cgg2").unwrap().to_string(),
        "7n6g68cgg2"
    );
    assert_eq!(AssetId::from_bits(1 << 50), None, "above 50 bits");
    for bad in [
        "000000000",
        "00000000000",
        "000000000i",
        "000000000l",
        "000000000o",
        "000000000u",
        "000000000A",
        "7N6G68CGG2",
        "",
    ] {
        assert!(AssetId::parse(bad).is_err(), "{bad:?} is not an id");
    }
}

#[test]
fn a_new_id_is_redrawn_while_it_is_taken() {
    let tries = Cell::new(0);
    let id = AssetId::new_random(|bits| {
        tries.set(tries.get() + 1);
        assert_ne!(bits, 0, "0 marks no id and is never drawn");
        tries.get() < 4
    });
    assert_eq!(tries.get(), 4, "the first three draws were taken");
    assert!(id.bits() < 1 << 50);
    let other = AssetId::new_random(|_| false);
    assert_ne!(id, other, "draws differ");
}

#[test]
fn ids_fit_a_javascript_number() {
    for id in [
        AssetId::from_bits((1 << 50) - 1).unwrap(),
        AssetId::new_random(|_| false),
    ] {
        assert!(id.bits() < 1 << 53);
        let text = serde_json::to_string(&id.bits()).unwrap();
        let read: f64 = serde_json::from_str(&text).unwrap();
        assert_eq!(read as u64, id.bits());
        assert_eq!(read, id.bits() as f64);
    }
}
