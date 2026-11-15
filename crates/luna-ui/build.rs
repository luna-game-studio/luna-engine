//! Embeds luna-ui's string tables as JSON, so no target parses TOML for them.

fn main() {
    luna_data::build::json("strings/en.strings.toml");
    luna_data::build::json("strings/zh-Hans.strings.toml");
}
