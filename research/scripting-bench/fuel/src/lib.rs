//! Fuel for wasm modules run by an engine that has none (the browser's WebAssembly engine):
//! the module is rewritten at load so it counts its own work. A new mutable `i64` global,
//! exported as `luna_fuel`, is decremented at every function entry and every loop header by the
//! static operator count of that function's or loop's own body (nested loops are charged at
//! their own headers), and the module traps with `unreachable` once it goes negative. The host
//! sets the global to the frame's budget and reads it after a trap to tell running out of fuel
//! from any other trap. The count is a static upper bound per pass, so it depends only on the
//! module and its input, never on time.

use wasm_encoder::reencode::{Error, Reencode, utils};
use wasm_encoder::{BlockType, ConstExpr, ExportKind, GlobalType, Instruction, ValType};
use wasmparser::{Operator, Parser, Payload, TypeRef};

/// The export name of the fuel global.
pub const FUEL_EXPORT: &str = "luna_fuel";
/// The fuel a freshly instantiated module starts with: effectively unlimited until the host
/// sets a budget.
pub const START_FUEL: i64 = i64::MAX / 2;

struct Fuel {
    global: u32,
}

/// Rewrites `wasm` to meter itself.
pub fn instrument(wasm: &[u8]) -> Result<Vec<u8>, String> {
    let mut imported = 0;
    let mut defined = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        match payload.map_err(|e| e.to_string())? {
            Payload::ImportSection(s) => {
                for import in s.into_imports() {
                    if matches!(import.map_err(|e| e.to_string())?.ty, TypeRef::Global(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::GlobalSection(s) => defined = s.count(),
            _ => {}
        }
    }
    let mut fuel = Fuel {
        global: imported + defined,
    };
    let mut module = wasm_encoder::Module::new();
    fuel.parse_core_module(&mut module, Parser::new(0), wasm)
        .map_err(|e| format!("{e:?}"))?;
    Ok(module.finish())
}

impl Fuel {
    fn charge(&self, f: &mut wasm_encoder::Function, cost: i64) {
        let g = self.global;
        f.instruction(&Instruction::GlobalGet(g));
        f.instruction(&Instruction::I64Const(cost));
        f.instruction(&Instruction::I64Sub);
        f.instruction(&Instruction::GlobalSet(g));
        f.instruction(&Instruction::GlobalGet(g));
        f.instruction(&Instruction::I64Const(0));
        f.instruction(&Instruction::I64LtS);
        f.instruction(&Instruction::If(BlockType::Empty));
        f.instruction(&Instruction::Unreachable);
        f.instruction(&Instruction::End);
    }
}

/// The cost of each metering region (0: the function body, then one per loop in order) and,
/// per operator, the region a `loop` operator opens (if any).
fn costs(ops: &[Operator]) -> (Vec<i64>, Vec<Option<usize>>) {
    let mut cost = vec![0i64];
    let mut opens = vec![None; ops.len()];
    // Enclosing blocks: Some(region) for a loop, None for other blocks.
    let mut blocks: Vec<Option<usize>> = Vec::new();
    let mut region = vec![0usize];
    for (i, op) in ops.iter().enumerate() {
        cost[*region.last().unwrap()] += 1;
        match op {
            Operator::Loop { .. } => {
                cost.push(0);
                let r = cost.len() - 1;
                opens[i] = Some(r);
                blocks.push(Some(r));
                region.push(r);
            }
            Operator::Block { .. }
            | Operator::If { .. }
            | Operator::TryTable { .. }
            | Operator::Try { .. } => blocks.push(None),
            Operator::End => {
                if let Some(Some(_)) = blocks.pop() {
                    region.pop();
                }
            }
            _ => {}
        }
    }
    (cost, opens)
}

impl Reencode for Fuel {
    type Error = std::convert::Infallible;

    fn parse_global_section(
        &mut self,
        globals: &mut wasm_encoder::GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_global_section(self, globals, section)?;
        globals.global(
            GlobalType {
                val_type: ValType::I64,
                mutable: true,
                shared: false,
            },
            &ConstExpr::i64_const(START_FUEL),
        );
        Ok(())
    }

    fn parse_export_section(
        &mut self,
        exports: &mut wasm_encoder::ExportSection,
        section: wasmparser::ExportSectionReader<'_>,
    ) -> Result<(), Error<Self::Error>> {
        utils::parse_export_section(self, exports, section)?;
        exports.export(FUEL_EXPORT, ExportKind::Global, self.global);
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        func: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error<Self::Error>> {
        let mut f = self.new_function_with_parsed_locals(&func)?;
        let mut reader = func.get_operators_reader()?;
        let mut ops = Vec::new();
        while !reader.eof() {
            ops.push(reader.read()?);
        }
        let (cost, opens) = costs(&ops);
        self.charge(&mut f, cost[0]);
        for (op, open) in ops.into_iter().zip(opens) {
            let insn = self.instruction(op)?;
            f.instruction(&insn);
            if let Some(r) = open {
                self.charge(&mut f, cost[r]);
            }
        }
        code.function(&f);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_is_charged_at_its_header_and_the_body_at_entry() {
        let ops = [
            Operator::I32Const { value: 1 },
            Operator::Loop {
                blockty: wasmparser::BlockType::Empty,
            },
            Operator::Nop,
            Operator::Nop,
            Operator::End,
            Operator::End,
        ];
        let (cost, opens) = costs(&ops);
        assert_eq!(cost, vec![3, 3]);
        assert_eq!(opens[1], Some(1));
    }
}
