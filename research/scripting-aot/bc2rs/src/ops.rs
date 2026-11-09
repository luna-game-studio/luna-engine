//! QuickJS-NG's opcode table, read from the `quickjs-opcode.h` that rquickjs-sys 0.14.0
//! vendors (QuickJS-NG at 3a50dc5, BC_VERSION 28), copied beside this crate. Final opcodes are
//! numbered by their `DEF` lines in order; `def` lines are compiler temporaries.

pub struct Op {
    pub name: &'static str,
    pub size: usize,
    pub pop: usize,
    pub push: usize,
    pub fmt: &'static str,
}

const HEADER: &str = include_str!("../quickjs-opcode.h");

/// The final opcodes, indexed by their byte.
pub fn table() -> Vec<Op> {
    HEADER
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("DEF("))
        .map(|rest| {
            let args: Vec<&'static str> = rest
                .split(')')
                .next()
                .unwrap()
                .split(',')
                .map(str::trim)
                .collect();
            Op {
                name: args[0],
                size: args[1].parse().unwrap(),
                pop: args[2].parse().unwrap(),
                push: args[3].parse().unwrap(),
                fmt: args[4],
            }
        })
        .collect()
}
