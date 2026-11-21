//! Writes the module's manifest as JSON, which it embeds: where it is linked, no TOML is read.

fn main() {
    luna_data::build::json("luna.module");
}
