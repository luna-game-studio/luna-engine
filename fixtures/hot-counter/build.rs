//! Lists the crate's doc files for it to embed, and writes its manifest's JSON form.

fn main() {
    luna_abi::docs::embed_files(&["docs"]);
    luna_data::build::json("luna.module");
}
