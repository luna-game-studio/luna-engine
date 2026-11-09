//! `bc2rs gen <out.rs>`: loads the bench script on QuickJS-NG and writes the Rust module of its
//! systems. `bc2rs dump`: prints each system's `run` bytecode.
use bc2rs::{decode, ops, qjs};
use rquickjs::Function;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let js = tsjs::bench_js();
    let world = bench::build(bench::Scenario::Frame, 16);
    bench::with_world(&world, || {
        let q = rt_quickjs::Qjs::new(&js);
        match args.get(1).map(String::as_str) {
            Some("gen") => {
                let t = std::time::Instant::now();
                let code = bc2rs::generate(&q);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                std::fs::write(&args[2], &code).unwrap();
                println!(
                    "{{\"translator\":\"bc2rs\",\"ms\":{ms:.3},\"bytes\":{},\"lines\":{}}}",
                    code.len(),
                    code.lines().count()
                );
            }
            _ => dump(&q),
        }
    });
}

fn dump(q: &rt_quickjs::Qjs) {
    let table = ops::table();
    let systems = q.systems();
    q.ctx.with(|ctx| {
        let raw = ctx.as_raw().as_ptr();
        for (k, run) in q.runs.iter().enumerate() {
            let f: Function = run.clone().restore(&ctx).unwrap();
            let fun = unsafe { qjs::Function::read(raw, f.as_raw()) }.unwrap();
            println!(
                "== {} (args {}, locals {}, stack {})",
                systems[k].name, fun.arg_count, fun.var_count, fun.stack_size
            );
            for (i, cv) in fun.closure_vars.iter().enumerate() {
                println!(
                    "   var_ref {i}: {} const={} lexical={}",
                    cv.name, cv.is_const, cv.is_lexical
                );
            }
            for i in decode::decode(&fun.code, &table).unwrap() {
                let atom = if i.atom != 0 {
                    qjs::atom_name(raw, i.atom)
                } else {
                    String::new()
                };
                let to = if i.target != 0 {
                    format!("-> {}", i.target)
                } else {
                    String::new()
                };
                println!("   {:4} {:16} a={:<4} {atom} {to}", i.pc, i.op, i.a);
            }
        }
    });
}
