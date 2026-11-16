//! Compiles the module's TypeScript part, typed against its Rust part, into the library.

fn main() {
    if let Err(why) = luna_tsc::build("module.toml") {
        panic!("{why}");
    }
}
