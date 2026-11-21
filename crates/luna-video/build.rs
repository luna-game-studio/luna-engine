//! Embeds the crate's documentation and playback messages.

fn main() {
    luna_abi::docs::embed_files(&["docs"]);
    luna_data::build::json("strings/en.strings");
    luna_data::build::json("strings/zh-CN.strings");
}
