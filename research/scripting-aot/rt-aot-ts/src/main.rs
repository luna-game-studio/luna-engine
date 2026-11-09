//! Prototype B's output running with no JavaScript engine.

use rt_aot_ts::generated;

struct Aot(generated::Module);

impl bench::Script for Aot {
    fn systems(&mut self) -> Vec<bench::SysDesc> {
        generated::Module::systems()
    }

    fn chunk(&mut self, sys: usize, c: &bench::Chunk) -> f64 {
        self.0
            .run(sys, c)
            .unwrap_or_else(|e| panic!("the module faults: {e}"))
    }
}

fn main() {
    bench::main_for("aot-ts", &mut |_| {
        Some(Box::new(Aot(generated::Module::new())))
    });
}
