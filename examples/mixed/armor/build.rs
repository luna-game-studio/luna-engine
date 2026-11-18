//! Compiles the module's script part, typed against its Rust part, into the library.

fn main() {
    if let Err(why) = luna_tsc::build("armor.luna") {
        panic!("{why}");
    }
}
