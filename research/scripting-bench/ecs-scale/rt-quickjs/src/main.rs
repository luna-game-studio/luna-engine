//! QuickJS-NG natively. `PAR=1` runs chunks on 12 threads, one QuickJS runtime per thread.

use ecs_host::{Mode, Script};

fn make() -> Box<dyn Script> {
    Box::new(ecs_rt_quickjs::Qjs::new())
}

fn main() {
    if std::env::var("PAR").as_deref() == Ok("1") {
        ecs_host::main_for("quickjs-par", Mode::ScriptPar(make));
    } else {
        ecs_host::main_for("quickjs", Mode::Script(Box::leak(make())));
    }
}
