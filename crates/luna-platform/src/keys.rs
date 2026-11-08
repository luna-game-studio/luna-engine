use serde::Deserialize;
use serde::de::IntoDeserializer;
use serde::de::value::Error as ValueError;
use winit::keyboard::{Key, KeyCode, NamedKey};

/// Parses a logical key name: a `NamedKey` variant such as `"Enter"` or `"ArrowLeft"`, or a
/// single character such as `"a"` or `"`"`.
pub fn parse_key(name: &str) -> Option<Key> {
    if let Ok(named) =
        NamedKey::deserialize(IntoDeserializer::<ValueError>::into_deserializer(name))
    {
        return Some(Key::Named(named));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(_), None) => Some(Key::Character(name.into())),
        _ => None,
    }
}

/// The name [`parse_key`] reads back.
pub fn key_name(key: &Key) -> String {
    match key {
        Key::Named(n) => format!("{n:?}"),
        Key::Character(c) => c.to_string(),
        Key::Unidentified(_) => "Unidentified".into(),
        Key::Dead(c) => format!("Dead{}", c.map(String::from).unwrap_or_default()),
    }
}

/// Parses a physical key code name such as `"KeyW"`, `"Space"` or `"ArrowLeft"`.
pub fn parse_key_code(name: &str) -> Option<KeyCode> {
    KeyCode::deserialize(IntoDeserializer::<ValueError>::into_deserializer(name)).ok()
}

/// Logical keys as plain strings in JSON (`"a"`, `"Enter"`).
pub(crate) mod key_serde {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    use winit::keyboard::Key;

    pub fn serialize<S: Serializer>(key: &Key, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::key_name(key))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        let name = String::deserialize(d)?;
        super::parse_key(&name).ok_or_else(|| D::Error::custom(format!("unknown key `{name}`")))
    }
}
