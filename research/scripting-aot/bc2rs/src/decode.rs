//! Decoding a function's bytecode into instructions, with the short forms (`get_loc0`,
//! `push_i8`, `if_false8`, `call1`, ...) folded into their general opcode.

use crate::ops::Op;

#[derive(Clone, Debug)]
pub struct Insn {
    pub pc: usize,
    pub next: usize,
    /// The general opcode's name.
    pub op: &'static str,
    /// The index, constant, argument count or pool index the opcode carries.
    pub a: i64,
    /// The atom the opcode carries.
    pub atom: u32,
    /// The absolute jump target.
    pub target: usize,
    /// Stack effect: values popped (arguments of calls included) and pushed.
    pub pop: usize,
    pub push: usize,
}

fn u16_at(c: &[u8], p: usize) -> u16 {
    u16::from_ne_bytes([c[p], c[p + 1]])
}

fn u32_at(c: &[u8], p: usize) -> u32 {
    u32::from_ne_bytes(c[p..p + 4].try_into().unwrap())
}

pub fn decode(code: &[u8], table: &[Op]) -> Result<Vec<Insn>, String> {
    let mut out = Vec::new();
    let mut pc = 0;
    while pc < code.len() {
        let byte = code[pc] as usize;
        let op = table
            .get(byte)
            .ok_or_else(|| format!("opcode {byte} at {pc} is not in the table"))?;
        let o = pc + 1;
        let mut i = Insn {
            pc,
            next: pc + op.size,
            op: op.name,
            a: 0,
            atom: 0,
            target: 0,
            pop: op.pop,
            push: op.push,
        };
        let short = |base: &str| {
            op.name
                .strip_prefix(base)
                .and_then(|d| d.parse::<i64>().ok())
        };
        match op.fmt {
            "none" => {}
            "none_int" => {
                i.a = if op.name == "push_minus1" {
                    -1
                } else {
                    short("push_").unwrap()
                };
                i.op = "push_i32";
            }
            "none_loc" | "none_arg" | "none_var_ref" => {
                if op.name == "get_loc0_loc1" {
                    i.op = "get_loc0_loc1";
                } else {
                    let (base, n) = op.name.split_at(op.name.len() - 1);
                    i.a = n.parse().unwrap();
                    i.op = match base {
                        "get_loc" => "get_loc",
                        "put_loc" => "put_loc",
                        "set_loc" => "set_loc",
                        "get_arg" => "get_arg",
                        "put_arg" => "put_arg",
                        "set_arg" => "set_arg",
                        "get_var_ref" => "get_var_ref",
                        "put_var_ref" => "put_var_ref",
                        "set_var_ref" => "set_var_ref",
                        _ => return Err(format!("unknown short opcode {}", op.name)),
                    };
                }
            }
            "npopx" => {
                i.a = short("call").unwrap();
                i.op = "call";
            }
            "u8" => i.a = code[o] as i64,
            "i8" => {
                i.a = code[o] as i8 as i64;
                i.op = "push_i32";
            }
            "loc8" | "const8" => {
                i.a = code[o] as i64;
                i.op = match op.name {
                    "get_loc8" => "get_loc",
                    "put_loc8" => "put_loc",
                    "set_loc8" => "set_loc",
                    "push_const8" => "push_const",
                    "fclosure8" => "fclosure",
                    n => n,
                };
            }
            "label8" => {
                i.target = (o as i64 + code[o] as i8 as i64) as usize;
                i.op = op.name.trim_end_matches('8');
            }
            "label16" => {
                i.target = (o as i64 + u16_at(code, o) as i16 as i64) as usize;
                i.op = "goto";
            }
            "u16" | "loc" | "arg" | "var_ref" => i.a = u16_at(code, o) as i64,
            "i16" => {
                i.a = u16_at(code, o) as i16 as i64;
                i.op = "push_i32";
            }
            "npop" | "npop_u16" => i.a = u16_at(code, o) as i64,
            "i32" | "u32" | "const" => i.a = u32_at(code, o) as i32 as i64,
            "label" => i.target = (o as i64 + u32_at(code, o) as i32 as i64) as usize,
            "atom" | "atom_u8" | "atom_u16" => {
                i.atom = u32_at(code, o);
                if op.fmt != "atom" {
                    i.a = if op.fmt == "atom_u8" {
                        code[o + 4] as i64
                    } else {
                        u16_at(code, o + 4) as i64
                    };
                }
            }
            "atom_label_u8" => {
                i.atom = u32_at(code, o);
                i.target = (o as i64 + 4 + u32_at(code, o + 4) as i32 as i64) as usize;
            }
            f => return Err(format!("operand format {f} of {} is not decoded", op.name)),
        }
        // Calls pop their arguments too.
        if matches!(op.fmt, "npop" | "npopx" | "npop_u16") {
            i.pop += i.a as usize;
        }
        out.push(i);
        pc += op.size;
    }
    Ok(out)
}
