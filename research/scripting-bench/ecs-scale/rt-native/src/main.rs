//! The floor: the systems as Rust over luna-ecs typed queries. `PAR=1` runs them with
//! `par_for_each` on 12 threads.

fn main() {
    let par = std::env::var("PAR").as_deref() == Ok("1");
    let path = if par { "rust-par" } else { "rust" };
    ecs_host::main_for(path, ecs_host::Mode::Rust { par });
}
