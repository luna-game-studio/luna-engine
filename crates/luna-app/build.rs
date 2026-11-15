//! Lists the crate's doc files for it to embed.

fn main() {
    luna_abi::docs::embed_files(&["docs", "../luna-abi/docs"]);
}
