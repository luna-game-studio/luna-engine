//! Compiles the module's script part, typed against its Rust part, into the library.

fn main() {
    if let Err(why) = luna_js2rs::build("module.toml") {
        panic!("{why}");
    }
}
