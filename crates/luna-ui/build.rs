//! Lists the crate's doc files for it to embed, and embeds luna-ui's string tables as JSON, so
//! no target parses TOML for them.

fn main() {
    luna_abi::docs::embed_files(&["docs", "docs/ui_import"]);
    luna_data::build::json("strings/en.strings.toml");
    luna_data::build::json("strings/zh-CN.strings.toml");
}
